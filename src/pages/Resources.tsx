// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// 资源目录页：把全部对话里生成过的图片与视频收在一处查询与管理。
/// 数据只从 snapshot.chat 派生（imagePath(s)/videoPath；用户粘贴的附件在
/// userImagePaths，不算生成），所以删除文件与改会话历史由后端一次做完。
///
/// 性能约定：本页只在激活时挂载（离开即卸载，释放视频元素）；缩略图走
/// LocalImage 的 asset 协议 + loading="lazy"；视频进入视口附近才设 src；
/// 卡片加 content-visibility 让视口外的 DOM 跳过渲染；查询与排序全部 memo。

import { useEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import { Icon } from "../components/Icon";
import { LocalImage, Select, Switch } from "../components/ui";
import { api, errorMessage } from "../lib/api";
import { cx, relativeTime } from "../lib/format";
import { useApp } from "../store";
import type { AdultFlag, ChatSnapshot } from "../lib/types";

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
  const [query, setQuery] = useState("");
  const [kind, setKind] = useState<KindFilter>("all");
  const [sort, setSort] = useState<SortOrder>("newest");
  // 标记表进页取一次：本页只在激活时挂载，生成都发生在对话页；页内删除会随
  // 快照把卡片摘掉，本地这份表不会因此变脏。取失败按空表处理（不打码也不报错）。
  const [flags, setFlags] = useState<Record<string, AdultFlag>>({});
  useEffect(() => {
    let cancelled = false;
    api
      .adultFlags()
      .then((map) => {
        if (!cancelled) setFlags(map);
      })
      .catch(() => setFlags({}));
    return () => {
      cancelled = true;
    };
  }, []);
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

  const open = (path: string) => {
    void api.openPath(path).catch((error) => toast("error", errorMessage(error)));
  };
  const reveal = (path: string) => {
    void api.revealPath(path).catch((error) => toast("error", errorMessage(error)));
  };

  const tabs: Array<{ id: KindFilter; label: string; count: number }> = [
    { id: "all", label: t("resources.all"), count: items.length },
    { id: "image", label: t("resources.images"), count: imageCount },
    { id: "video", label: t("resources.videos"), count: videoCount },
  ];

  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex shrink-0 flex-wrap items-center gap-2.5 border-b border-line px-6 py-3">
        <div className="flex items-center gap-2">
          <Icon name="folder" size={15} className="shrink-0 text-ink3" />
          <h1 className="text-[13px] font-semibold text-ink">{t("resources.title")}</h1>
          <span className="font-mono text-[10.5px] text-ink3">
            {t("resources.count", { count: items.length })}
          </span>
        </div>
        <div className="ml-auto flex flex-wrap items-center gap-2.5">
          <div className="flex h-[30px] w-[240px] items-center gap-1.5 rounded-full border border-line-strong/75 bg-well px-2.5 transition-[border-color] duration-150 focus-within:border-accent-line">
            <Icon name="search" size={12} className="shrink-0 text-ink3" />
            <input
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder={t("resources.search")}
              className="min-w-0 flex-1 bg-transparent text-[12px] text-ink outline-none placeholder:text-ink3"
            />
            {query ? (
              <button
                type="button"
                onClick={() => setQuery("")}
                title={t("common.clearSearch")}
                className="flex h-[16px] w-[16px] shrink-0 items-center justify-center rounded-full text-ink3 hover:text-ink2"
              >
                <Icon name="close" size={9} />
              </button>
            ) : null}
          </div>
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
          <div className="flex items-center gap-0.5 rounded-full bg-well p-[3px]">
            {tabs.map((tab) => (
              <button
                key={tab.id}
                type="button"
                onClick={() => setKind(tab.id)}
                className={cx(
                  "rounded-full px-2.5 py-[3px] text-[11px] font-medium transition-colors duration-150",
                  kind === tab.id ? "bg-surface text-ink" : "text-ink3 hover:text-ink2",
                )}
              >
                {tab.label}
                {tab.count > 0 ? (
                  <span className="ml-1 font-mono text-[9.5px] opacity-65">{tab.count}</span>
                ) : null}
              </button>
            ))}
          </div>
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
          <div className="flex flex-col items-center gap-2.5 py-20 text-center">
            <Icon
              name={kind === "video" ? "film" : "image"}
              size={24}
              className="text-ink3/50"
            />
            <span className="text-[12.5px] text-ink3">
              {items.length === 0
                ? t("resources.empty")
                : t("resources.emptyFiltered")}
            </span>
          </div>
        ) : (
          <div className="grid gap-3 [grid-template-columns:repeat(auto-fill,minmax(180px,1fr))]">
            {visible.map((item) => (
              <ResourceCard
                key={item.path}
                item={item}
                adult={Boolean(flags[item.path])}
                mosaic={mosaic}
                onOpen={open}
                onReveal={reveal}
              />
            ))}
          </div>
        )}
      </div>
    </div>
  );
}

function ResourceCard({
  item,
  adult,
  mosaic,
  onOpen,
  onReveal,
}: {
  item: ResourceItem;
  adult: boolean;
  mosaic: boolean;
  onOpen: (path: string) => void;
  onReveal: (path: string) => void;
}) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);
  const { ref, near } = useNearView<HTMLDivElement>();
  const kindLabel = item.kind === "image" ? t("resources.images") : t("resources.videos");

  const remove = async () => {
    setBusy(true);
    try {
      const snapshot = await api.deleteMedia(item.path);
      useApp.getState().applyChat(snapshot);
      toast("success", t("resources.deleted"));
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setBusy(false);
      setConfirming(false);
    }
  };

  return (
    <div
      className="group relative overflow-hidden rounded-[12px] border border-line bg-surface transition-[border-color,box-shadow] duration-150 hover:border-line-strong hover:shadow-[0_2px_8px_rgba(0,0,0,0.08)]"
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
            <LocalImage
              path={item.path}
              className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.04]"
            />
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
                <span className="flex h-8 w-8 items-center justify-center rounded-full bg-black/45 text-white backdrop-blur-sm">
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
            <span
              aria-hidden
              className="pointer-events-none absolute inset-0 backdrop-blur-xl"
            />
          ) : null}
          <span className="pointer-events-none absolute left-1.5 top-1.5 flex items-center gap-1">
            <span className="inline-flex items-center gap-1 rounded-full bg-black/45 px-1.5 py-[2px] font-mono text-[9px] text-white backdrop-blur-sm">
              <Icon name={item.kind === "image" ? "image" : "film"} size={9} />
              {kindLabel}
            </span>
            {adult ? (
              <span
                title={t("resources.adultHint")}
                className="rounded-full bg-bad px-1.5 py-[2px] font-mono text-[9px] font-semibold text-white"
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
      <div
        className={cx(
          "absolute right-1.5 top-1.5 flex items-center gap-1 transition-opacity duration-150",
          confirming ? "opacity-100" : "opacity-0 group-hover:opacity-100",
        )}
      >
        {confirming ? (
          <>
            <button
              type="button"
              disabled={busy}
              onClick={() => void remove()}
              className="rounded-full bg-bad px-2.5 py-1 text-[10px] font-medium text-white disabled:opacity-60"
            >
              {t("resources.deleteConfirm")}
            </button>
            <button
              type="button"
              disabled={busy}
              onClick={() => setConfirming(false)}
              className="rounded-full bg-black/55 px-2.5 py-1 text-[10px] font-medium text-white backdrop-blur-sm disabled:opacity-60"
            >
              {t("resources.deleteCancel")}
            </button>
          </>
        ) : (
          <>
            <button
              type="button"
              title={t("resources.reveal")}
              onClick={() => onReveal(item.path)}
              className="flex h-[24px] w-[24px] items-center justify-center rounded-full bg-black/45 text-white backdrop-blur-sm hover:bg-black/65"
            >
              <Icon name="folder" size={11} />
            </button>
            <button
              type="button"
              title={t("resources.delete")}
              onClick={() => setConfirming(true)}
              className="flex h-[24px] w-[24px] items-center justify-center rounded-full bg-black/45 text-white backdrop-blur-sm hover:bg-bad"
            >
              <Icon name="trash" size={11} />
            </button>
          </>
        )}
      </div>
    </div>
  );
}