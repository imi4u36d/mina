// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// 资源目录页：把全部对话里生成过的图片与视频收在一处查询与管理。
/// 数据只从 snapshot.chat 派生（imagePath(s)/videoPath；用户粘贴的附件在
/// userImagePaths，不算生成），所以删除文件与改会话历史由后端一次做完。
///
/// 性能约定：本页只在激活时挂载（离开即卸载，释放视频元素）；缩略图走
/// useLocalImage 的 asset 协议 + loading="lazy"；视频进入视口附近才设 src；
/// 卡片加 content-visibility 让视口外的 DOM 跳过渲染；查询与排序全部 memo。
///
/// 视觉全部来自 midou-ui 组件与语义 token（Card/Grid/Segmented/Select/
/// SearchInput/Switch/Empty/Modal/IconButton/Skeleton）。18+ 徽标与打码遮罩
/// 保持截图 harness 依赖的 DOM 契约：徽标是文本恰为 "18+" 的 <span>，遮罩是
/// 带 backdrop-blur-xl 的 span[aria-hidden]——改类名会让 render.mjs 断言失效。

import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import {
  Button,
  Card,
  Empty,
  Grid,
  Icon,
  IconButton,
  Modal,
  SearchInput,
  Segmented,
  Select,
  Skeleton,
  Switch,
} from "midou-ui";

import { useOpenPath } from "../components/Chrome";
import { api, errorMessage } from "../lib/api";
import { relativeTime } from "../lib/format";
import { useLocalImage } from "../lib/image";
import { useApp } from "../store";
import type { ChatSnapshot } from "../lib/types";

type ResourceKind = "image" | "video";
type KindFilter = "all" | ResourceKind;
type SortOrder = "newest" | "oldest" | "name";

export interface ResourceItem {
  path: string;
  kind: ResourceKind;
  note: string | null;
  model: string | null;
  createdAt: number | null;
  threadId: string;
  threadTitle: string;
}

function fileName(path: string): string {
  return path.split("/").pop() ?? path;
}

function collectResources(chat: ChatSnapshot | null): ResourceItem[] {
  if (!chat) return [];
  const found = new Map<string, ResourceItem>();
  for (const thread of chat.threads) {
    for (const message of thread.messages) {
      const imagePaths = message.imagePaths.length
        ? message.imagePaths
        : message.imagePath
          ? [message.imagePath]
          : [];
      const add = (path: string | null, kind: ResourceKind, note: string | null) => {
        if (!path || found.has(path)) return;
        found.set(path, {
          path,
          kind,
          note,
          model: message.imageModel ?? message.model,
          createdAt: message.createdAt,
          threadId: thread.id,
          threadTitle: thread.title,
        });
      };
      for (const path of imagePaths) add(path, "image", message.imageNote);
      add(message.videoPath, "video", message.videoNote);
    }
  }
  // collect 即新→旧；排序选项在此基础上再排。
  return [...found.values()].sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0));
}

/// 视口附近才挂载视频：几百个 mp4 不会同时发起 metadata 请求。
function useNearView<T extends HTMLElement>(rootMargin = "240px") {
  const ref = useRef<T | null>(null);
  const [near, setNear] = useState(false);
  useEffect(() => {
    const node = ref.current;
    if (!node || near) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) setNear(true);
      },
      { rootMargin },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [near, rootMargin]);
  return { ref, near };
}

export function ResourcesPage() {
  const { t } = useTranslation();
  const chat = useApp((state) => state.snapshot?.chat ?? null);
  const toast = useApp((state) => state.toast);
  const settings = useApp((state) => state.snapshot?.settings ?? null);
  const updateSettings = useApp((state) => state.updateSettings);
  const open = useOpenPath();
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<KindFilter>("all");
  const [sort, setSort] = useState<SortOrder>("newest");
  // 删除确认从卡片内联按钮改为 midou Modal：目标与开合分开存，关闭动画
  // 期间内容不塌成空壳；deleting 期间锁住关闭，和旧版「忙时不可取消」一致。
  const [confirmTarget, setConfirmTarget] = useState<ResourceItem | null>(null);
  const [confirmOpen, setConfirmOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);
  // 标记表由 store 持有：启动取一次，后端标记/删除变更时推 adult://flags
  // 事件更新，后台检查晚于聊天事件完成也不会漏标。
  const flags = useApp((state) => state.adultFlags);
  // 开关缺失（旧快照）时跟随后端默认：开启。
  const mosaic = settings?.mosaicAdult ?? true;

  const items = useMemo(() => collectResources(chat), [chat]);
  const imageCount = useMemo(
    () => items.reduce((count, item) => count + (item.kind === "image" ? 1 : 0), 0),
    [items],
  );
  const videoCount = items.length - imageCount;

  const visible = useMemo(() => {
    const needle = query.trim().toLowerCase();
    let list = kind === "all" ? items : items.filter((item) => item.kind === kind);
    if (needle) {
      list = list.filter((item) =>
        [fileName(item.path), item.threadTitle, item.note, item.model].some(
          (value) => value?.toLowerCase().includes(needle),
        ),
      );
    }
    if (sort === "oldest") list = [...list].reverse();
    if (sort === "name") {
      list = [...list].sort((a, b) => fileName(a.path).localeCompare(fileName(b.path)));
    }
    return list;
  }, [items, query, kind, sort]);

  const reveal = (path: string) => {
    void api.revealPath(path).catch((error) => toast("error", errorMessage(error)));
  };

  const requestDelete = (item: ResourceItem) => {
    setConfirmTarget(item);
    setConfirmOpen(true);
  };

  const remove = async (item: ResourceItem) => {
    setDeleting(true);
    try {
      const snapshot = await api.deleteMedia(item.path);
      useApp.getState().applyChat(snapshot);
      toast("success", t("resources.deleted"));
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setDeleting(false);
      setConfirmOpen(false);
    }
  };

  const kindTabs: Array<{ value: KindFilter; label: string; count: number }> = [
    { value: "all", label: t("resources.all"), count: items.length },
    { value: "image", label: t("resources.images"), count: imageCount },
    { value: "video", label: t("resources.videos"), count: videoCount },
  ];

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2.5 px-6 py-3">
        <div className="flex items-center gap-2">
          <Icon name="folder" size={15} className="shrink-0 text-ink3" />
          <h1 className="text-[13px] font-semibold text-ink">{t("resources.title")}</h1>
          <span className="font-mono text-[10.5px] text-ink3">
            {t("resources.count", { count: items.length })}
          </span>
        </div>
        <div className="ml-auto flex flex-wrap items-center gap-2.5">
          <SearchInput
            value={query}
            onChange={setQuery}
            size="sm"
            placeholder={t("resources.search")}
            clearLabel={t("common.clearSearch")}
            containerClassName="w-60"
          />
          <div
            className="flex items-center gap-1.5 text-[11px] text-ink3"
            title={t("resources.mosaicHint")}
          >
            <span>{t("resources.mosaic")}</span>
            <Switch
              checked={mosaic}
              onChange={(value) => void updateSettings({ mosaicAdult: value })}
              label={t("resources.mosaic")}
            />
          </div>
          <Segmented
            value={kind}
            onChange={setKind}
            size="sm"
            options={kindTabs.map((tab) => ({
              value: tab.value,
              label: (
                <span className="inline-flex items-baseline gap-1">
                  {tab.label}
                  {tab.count > 0 ? (
                    <span className="font-mono text-[9.5px] opacity-65">{tab.count}</span>
                  ) : null}
                </span>
              ),
            }))}
          />
          <Select
            value={sort}
            onChange={setSort}
            size="sm"
            menuWidth={140}
            options={[
              { value: "newest", label: t("resources.sortNewest") },
              { value: "oldest", label: t("resources.sortOldest") },
              { value: "name", label: t("resources.sortName") },
            ]}
          />
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-6 py-4">
        {visible.length === 0 ? (
          <Empty
            icon={kind === "video" ? "film" : "image"}
            title={
              items.length === 0 ? t("resources.empty") : t("resources.emptyFiltered")
            }
          />
        ) : (
          <Grid cols="auto" minItemWidth={180} gap="sm">
            {visible.map((item) => (
              <ResourceCard
                key={item.path}
                item={item}
                adult={Boolean(flags[item.path])}
                mosaic={mosaic}
                onOpen={open}
                onReveal={reveal}
                onRequestDelete={requestDelete}
              />
            ))}
          </Grid>
        )}
      </div>
      <Modal
        open={confirmOpen}
        onClose={() => {
          if (!deleting) setConfirmOpen(false);
        }}
        title={t("resources.delete")}
        closeLabel={t("common.close")}
        footer={
          <>
            <Button
              variant="secondary"
              size="sm"
              disabled={deleting}
              onClick={() => setConfirmOpen(false)}
            >
              {t("resources.deleteCancel")}
            </Button>
            <Button
              variant="danger"
              size="sm"
              loading={deleting}
              onClick={() => {
                if (confirmTarget) void remove(confirmTarget);
              }}
            >
              {t("resources.deleteConfirm")}
            </Button>
          </>
        }
      >
        {confirmTarget ? (
          <div className="flex flex-col gap-1.5">
            <span className="break-all font-mono text-[12px] text-ink2">
              {fileName(confirmTarget.path)}
            </span>
            <span className="text-[12px] text-ink3">
              {confirmTarget.threadTitle || "…"}
            </span>
            <span className="text-[11.5px] text-ink3">{t("resources.deleteHint")}</span>
          </div>
        ) : null}
      </Modal>
    </div>
  );
}

function ResourceCard({
  item,
  adult,
  mosaic,
  onOpen,
  onReveal,
  onRequestDelete,
}: {
  item: ResourceItem;
  adult: boolean;
  mosaic: boolean;
  onOpen: (path: string) => void;
  onReveal: (path: string) => void;
  onRequestDelete: (item: ResourceItem) => void;
}) {
  const { t } = useTranslation();
  const { ref, near } = useNearView<HTMLDivElement>();
  // 视频卡片不查图片缓存：useLocalImage 收 null 即闲置。
  const image = useLocalImage(item.kind === "image" ? item.path : null);
  const kindLabel = item.kind === "image" ? t("resources.images") : t("resources.videos");

  return (
    <Card
      variant="interactive"
      padding="none"
      className="group relative overflow-hidden"
      style={{ contentVisibility: "auto", containIntrinsicSize: "210px" }}
    >
      <button
        type="button"
        onClick={() => onOpen(item.path)}
        title={[fileName(item.path), item.threadTitle || "…", item.note]
          .filter(Boolean)
          .join(" · ")}
        className="block w-full text-left"
      >
        <div ref={ref} className="relative h-[130px] overflow-hidden bg-well">
          {item.kind === "image" ? (
            image.failed ? (
              <div className="flex h-full w-full items-center justify-center rounded bg-well">
                <Icon name="image" size={18} className="text-ink3" />
              </div>
            ) : image.pending || !image.src ? (
              <Skeleton variant="rect" width="100%" height="100%" />
            ) : (
              <img
                src={image.src}
                alt={fileName(item.path)}
                loading="lazy"
                decoding="async"
                draggable={false}
                onError={image.handleImageError}
                className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.04]"
              />
            )
          ) : near ? (
            <>
              <video
                src={convertFileSrc(item.path)}
                preload="metadata"
                muted
                playsInline
                className="h-full w-full object-cover"
              />
              <span className="pointer-events-none absolute inset-0 flex items-center justify-center">
                <span className="flex h-8 w-8 items-center justify-center rounded-full bg-ink/45 text-canvas backdrop-blur-sm">
                  <Icon name="play" size={12} className="ml-0.5" />
                </span>
              </span>
            </>
          ) : (
            <span className="flex h-full w-full items-center justify-center text-ink3/50">
              <Icon name="film" size={18} />
            </span>
          )}
          {adult && mosaic ? (
            // 打码遮罩：backdrop-blur 模糊其下内容，图片与视频卡片共用；
            // 徽标在 DOM 里排在遮罩之后，压在遮罩上层保持可读。
            // harness 契约：span[aria-hidden].backdrop-blur-xl，勿改。
            <span
              aria-hidden
              className="pointer-events-none absolute inset-0 backdrop-blur-xl"
            />
          ) : null}
          <span className="pointer-events-none absolute left-1.5 top-1.5 flex items-center gap-1">
            <span className="inline-flex items-center gap-1 rounded-full bg-ink/45 px-1.5 py-[2px] font-mono text-[9px] text-canvas backdrop-blur-sm">
              <Icon name={item.kind === "image" ? "image" : "film"} size={9} />
              {kindLabel}
            </span>
            {adult ? (
              // harness 契约：文本恰为 "18+" 的 span，勿包其它节点。
              <span
                title={t("resources.adultHint")}
                className="rounded-full bg-bad px-1.5 py-[2px] font-mono text-[9px] font-semibold text-canvas"
              >
                18+
              </span>
            ) : null}
          </span>
        </div>
        <div className="px-2.5 py-2">
          <div className="truncate font-mono text-[10.5px] text-ink2">
            {fileName(item.path)}
          </div>
          <div className="mt-0.5 flex items-baseline gap-1.5 text-[9.5px] text-ink3">
            <span className="min-w-0 flex-1 truncate">{item.threadTitle || "…"}</span>
            {item.createdAt ? (
              <span className="shrink-0 font-mono">{relativeTime(item.createdAt)}</span>
            ) : null}
          </div>
        </div>
      </button>
      <div className="absolute right-1.5 top-1.5 flex items-center gap-1 opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover:opacity-100">
        <IconButton
          icon="folder"
          label={t("resources.reveal")}
          size="iconXs"
          variant="secondary"
          onClick={() => onReveal(item.path)}
        />
        <IconButton
          icon="trash"
          label={t("resources.delete")}
          size="iconXs"
          variant="danger"
          onClick={() => onRequestDelete(item)}
        />
      </div>
    </Card>
  );
}