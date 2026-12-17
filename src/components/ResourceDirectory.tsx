// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import { api, errorMessage } from "../lib/api";
import { cx, relativeTime } from "../lib/format";
import { useApp } from "../store";
import type { ChatSnapshot } from "../lib/types";
import { Icon } from "./Icon";
import { LocalImage, usePresence } from "./ui";

/// 对话里生成的一张图片或一段视频。路径就是键：同一条消息被搬进别的会话、
/// 或旧消息迁移出重复路径时，目录里只出现一次。
export interface ResourceItem {
  path: string;
  kind: "image" | "video";
  note: string | null;
  model: string | null;
  createdAt: number | null;
  threadId: string;
  threadTitle: string;
}

type ResourceFilter = "all" | "image" | "video";

/// 从全部会话里收集生成物：用户贴进来的附件在 userImagePaths，不算生成，
/// 这里只读 imagePath(s) 与 videoPath。新→旧排列，没有时间的排最后。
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
      const add = (path: string | null, kind: "image" | "video", note: string | null) => {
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
  return [...found.values()].sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0));
}

/// 顶栏右上角的资源目录：把各会话里生成过的图片与视频收在一处，
/// 点开即用一个网格浏览，点条目用系统默认应用打开原文件。
export function ResourceDirectory() {
  const { t } = useTranslation();
  const chat = useApp((state) => state.snapshot?.chat ?? null);
  const toast = useApp((state) => state.toast);
  const [open, setOpen] = useState(false);
  const [filter, setFilter] = useState<ResourceFilter>("all");
  const [anchor, setAnchor] = useState<{ top: number; right: number } | null>(null);
  const wrapperRef = useRef<HTMLDivElement | null>(null);
  const buttonRef = useRef<HTMLButtonElement | null>(null);
  const { mounted, state } = usePresence(open, 140);

  const items = useMemo(() => collectResources(chat), [chat]);
  const imageCount = useMemo(
    () => items.reduce((count, item) => count + (item.kind === "image" ? 1 : 0), 0),
    [items],
  );
  const videoCount = items.length - imageCount;
  const visible = filter === "all" ? items : items.filter((item) => item.kind === filter);

  // 顶栏所在的列开了 overflow-hidden，absolute 面板会被裁掉；面板照
  // ChatHistoryPanel 的做法用 fixed 定位，锚点按按钮实际位置在绘制前量出。
  useLayoutEffect(() => {
    if (!open) return;
    const measure = () => {
      const rect = buttonRef.current?.getBoundingClientRect();
      if (!rect) return;
      setAnchor({
        top: rect.bottom + 8,
        right: Math.max(12, window.innerWidth - rect.right),
      });
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (target && !wrapperRef.current?.contains(target)) setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const openFile = async (path: string) => {
    try {
      await api.openPath(path);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const tabs: Array<{ id: ResourceFilter; label: string; count: number }> = [
    { id: "all", label: t("common.resourcesAll"), count: items.length },
    { id: "image", label: t("common.resourcesImages"), count: imageCount },
    { id: "video", label: t("common.resourcesVideos"), count: videoCount },
  ];

  return (
    <div ref={wrapperRef} className="relative flex shrink-0 items-center">
      <button
        ref={buttonRef}
        type="button"
        onClick={() => setOpen((value) => !value)}
        title={t("common.resourcesTooltip")}
        aria-haspopup="dialog"
        aria-expanded={open}
        className={cx(
          "topbar-cluster flex h-[32px] items-center gap-1.5 rounded-full px-3 text-[11.5px] font-medium transition-colors duration-200",
          open ? "bg-well text-ink" : "text-ink3 hover:text-ink2",
        )}
      >
        <Icon name="folder" size={12.5} className="opacity-80" />
        <span>{t("common.resources")}</span>
        {items.length > 0 ? (
          <span
            className={cx(
              "rounded-full px-1.5 font-mono text-[10px] leading-[15px] text-ink3",
              open ? "bg-surface" : "bg-well",
            )}
          >
            {items.length}
          </span>
        ) : null}
      </button>
      {mounted && anchor ? (
        <div
          role="dialog"
          aria-label={t("common.resourcesTitle")}
          style={{ top: anchor.top, right: anchor.right }}
          className={cx(
            // no-drag：面板在 header 的 DOM 里，空白处按下不能变成拖窗口。
            "glass-panel no-drag fixed z-[60] flex w-[460px] max-w-[calc(100vw-24px)] flex-col overflow-hidden rounded-[16px]",
            state === "closing" ? "animate-popover-out pointer-events-none" : "animate-popover-in",
          )}
        >
          <div className="flex items-center gap-2 border-b border-line px-3.5 py-2.5">
            <Icon name="folder" size={14} className="shrink-0 text-ink3" />
            <span className="text-[12.5px] font-semibold text-ink">
              {t("common.resourcesTitle")}
            </span>
            <div className="ml-auto flex items-center gap-1.5">
              <div className="flex items-center gap-0.5 rounded-full bg-well p-[3px]">
                {tabs.map((tab) => (
                  <button
                    key={tab.id}
                    type="button"
                    onClick={() => setFilter(tab.id)}
                    className={cx(
                      "rounded-full px-2 py-[3px] text-[10.5px] font-medium transition-colors duration-150",
                      filter === tab.id
                        ? "bg-surface text-ink"
                        : "text-ink3 hover:text-ink2",
                    )}
                  >
                    {tab.label}
                    {tab.count > 0 ? (
                      <span className="ml-1 font-mono text-[9.5px] opacity-65">
                        {tab.count}
                      </span>
                    ) : null}
                  </button>
                ))}
              </div>
              <button
                type="button"
                onClick={() => setOpen(false)}
                title={t("common.close")}
                className="flex h-[22px] w-[22px] items-center justify-center rounded-full text-ink3 transition-colors duration-150 hover:bg-well hover:text-ink2"
              >
                <Icon name="close" size={11} />
              </button>
            </div>
          </div>
          <div className="max-h-[520px] overflow-y-auto overscroll-contain p-3">
            {visible.length === 0 ? (
              <div className="flex flex-col items-center gap-2.5 py-14 text-center">
                <Icon
                  name={filter === "video" ? "film" : "image"}
                  size={22}
                  className="text-ink3/50"
                />
                <span className="text-[12px] text-ink3">
                  {filter === "all"
                    ? t("common.resourcesEmpty")
                    : t("common.resourcesEmptyKind", {
                        kind:
                          filter === "image"
                            ? t("common.resourcesImages")
                            : t("common.resourcesVideos"),
                      })}
                </span>
              </div>
            ) : (
              <div className="grid grid-cols-2 gap-2.5">
                {visible.map((item) => (
                  <ResourceCard key={item.path} item={item} onOpen={openFile} />
                ))}
              </div>
            )}
          </div>
        </div>
      ) : null}
    </div>
  );
}

function ResourceCard({
  item,
  onOpen,
}: {
  item: ResourceItem;
  onOpen: (path: string) => void;
}) {
  const { t } = useTranslation();
  const fileName = item.path.split("/").pop() ?? item.path;
  const kindLabel =
    item.kind === "image" ? t("common.resourcesImages") : t("common.resourcesVideos");
  return (
    <button
      type="button"
      onClick={() => onOpen(item.path)}
      title={[fileName, item.threadTitle || "…", item.note].filter(Boolean).join(" · ")}
      className="group overflow-hidden rounded-[10px] border border-line bg-surface text-left transition-[border-color,box-shadow] duration-150 hover:border-line-strong hover:shadow-[0_2px_8px_rgba(0,0,0,0.08)]"
    >
      <div className="relative h-[118px] overflow-hidden bg-well">
        {item.kind === "image" ? (
          <LocalImage
            path={item.path}
            className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.04]"
          />
        ) : (
          <>
            <video
              src={convertFileSrc(item.path)}
              preload="metadata"
              muted
              playsInline
              className="h-full w-full object-cover"
            />
            <span className="pointer-events-none absolute inset-0 flex items-center justify-center">
              <span className="flex h-8 w-8 items-center justify-center rounded-full bg-black/45 text-white backdrop-blur-sm transition-transform duration-150 group-hover:scale-110">
                <Icon name="play" size={12} className="ml-0.5" />
              </span>
            </span>
          </>
        )}
        <span className="pointer-events-none absolute left-1.5 top-1.5 inline-flex items-center gap-1 rounded-full bg-black/45 px-1.5 py-[2px] font-mono text-[9px] text-white backdrop-blur-sm">
          <Icon name={item.kind === "image" ? "image" : "film"} size={9} />
          {kindLabel}
        </span>
      </div>
      <div className="px-2 py-1.5">
        <div className="truncate font-mono text-[10px] text-ink2">{fileName}</div>
        <div className="mt-0.5 flex items-baseline gap-1.5 text-[9.5px] text-ink3">
          <span className="min-w-0 flex-1 truncate">{item.threadTitle || "…"}</span>
          {item.createdAt ? (
            <span className="shrink-0 font-mono">{relativeTime(item.createdAt)}</span>
          ) : null}
        </div>
      </div>
    </button>
  );
}