// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useCallback,
  useEffect,
  useRef,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { motion } from "motion/react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useTranslation } from "react-i18next";

import { Button, Callout, Reveal, Segmented, Spinner, cx } from "midou-ui";

import appIcon from "../assets/app-icon.png";
import { api, errorMessage } from "../lib/api";
import { useApp } from "../store";

export function Topbar() {
  const { t } = useTranslation();
  const page = useApp((state) => state.page);
  const chatMode = useApp((state) => state.chatMode);
  const sidebarOpen = useApp((state) => state.sidebarOpen);
  const setSidebarOpen = useApp((state) => state.setSidebarOpen);
  const startNewChat = useApp((state) => state.startNewChat);
  const activeWorkspaceId = useApp((state) => state.activeWorkspaceId);
  const setPage = useApp((state) => state.setPage);
  // 只订阅原始字符串：流式分片不再逐帧带动顶栏重渲染。
  const streamingKey = useApp((state) =>
    Object.values(state.streaming)
      .map((stream) => stream.threadId)
      .sort()
      .join("\0"),
  );
  const acpPermissions = useApp((state) => state.acpPermissions);
  const activeThreadId = useApp(
    (state) => state.snapshot?.chat.activeThreadId ?? null,
  );
  const threadTitle = useApp((state) => {
    const chat = state.snapshot?.chat;
    const id = chat?.activeThreadId;
    return chat?.threads.find((thread) => thread.id === id)?.title?.trim() ?? "";
  });
  const streamingIds = streamingKey ? streamingKey.split("\0") : [];
  // 后台会话等待权限确认优先于 running 决定徽章颜色；当前会话自己的请求有
  // 弹窗，不占徽章。
  const pendingElsewhere = acpPermissions.some(
    (item) => item.threadId !== activeThreadId,
  );
  const showSidebarBadge = sidebarOpen
    ? pendingElsewhere || streamingIds.some((id) => id !== activeThreadId)
    : pendingElsewhere || streamingIds.length > 0;
  const fullscreenMode = useApp((state) => state.fullscreenMode);
  const fullscreen = fullscreenMode !== "none";
  const lastFocusedAtRef = useRef<number>(
    typeof document !== "undefined" && document.hasFocus()
      ? -1000
      : Number.POSITIVE_INFINITY,
  );

  useEffect(() => {
    const onFocus = () => {
      lastFocusedAtRef.current = performance.now();
    };
    const onBlur = () => {
      lastFocusedAtRef.current = Number.POSITIVE_INFINITY;
    };
    window.addEventListener("focus", onFocus);
    window.addEventListener("blur", onBlur);
    let unlisten: Promise<() => void> | null = null;
    if (typeof window !== "undefined" && "__TAURI_INTERNALS__" in window) {
      unlisten = getCurrentWindow().onFocusChanged(({ payload }) => {
        if (payload) onFocus();
        else onBlur();
      });
    }
    return () => {
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("blur", onBlur);
      void unlisten?.then((off) => off()).catch(() => undefined);
    };
  }, []);

  const handleHeaderMouseDown = (event: ReactMouseEvent<HTMLElement>) => {
    if (fullscreen || event.button !== 0) return;
    if (!("__TAURI_INTERNALS__" in window)) return;
    const target = event.target as HTMLElement | null;
    if (
      target?.closest(
        'button, a, input, select, textarea, [role="button"], [role="tab"], .no-drag',
      )
    ) {
      return;
    }
    if (
      !document.hasFocus() ||
      performance.now() - lastFocusedAtRef.current < 140
    ) {
      return;
    }
    if (event.detail === 2) {
      void getCurrentWindow().toggleMaximize();
      return;
    }
    if (event.detail === 1) {
      event.preventDefault();
      void getCurrentWindow().startDragging();
    }
  };

  return (
    <header
      onMouseDown={handleHeaderMouseDown}
      className={cx(
        // 玻璃工具栏质感：canvas 80% + backdrop 模糊，描边 --line；全屏态也
        // 保留 pl-[84px]，避免 macOS 悬浮显现的红绿灯盖住左簇按钮。
        "flex h-[52px] shrink-0 items-center gap-3 border-b border-line bg-[color-mix(in_oklab,var(--canvas)_80%,transparent)] pl-[84px] pr-4 backdrop-blur-lg",
      )}
    >
      {/* 对话页专属左簇：侧边栏折叠/展开、新建对话、Mina/code 切换与对话标题。 */}
      {page === "chat" ? (
        <div className="flex min-w-0 flex-1 items-center gap-1">
          <span className="relative inline-flex shrink-0">
            <Button
              variant="ghost"
              size="iconSm"
              icon="sidebar"
              active={sidebarOpen}
              aria-label={
                sidebarOpen
                  ? t("chat.collapseSidebar")
                  : t("chat.expandSidebar")
              }
              aria-pressed={sidebarOpen}
              onClick={() => setSidebarOpen(!sidebarOpen)}
            />
            {showSidebarBadge ? (
              <span
                aria-hidden="true"
                className={cx(
                  "pointer-events-none absolute right-[2px] top-[2px] z-10 flex h-[8px] w-[8px] rounded-full ring-[1.5px] ring-surface",
                  pendingElsewhere ? "bg-warn" : "bg-accent-fill",
                )}
              >
                <span
                  className={cx(
                    "animate-pulse-ring absolute inset-0 rounded-full",
                    pendingElsewhere ? "bg-warn/65" : "bg-accent-fill/65",
                  )}
                />
              </span>
            ) : null}
          </span>
          <Button
            variant="ghost"
            size="iconSm"
            icon="compose"
            aria-label={t("chat.newChatAction")}
            className="shrink-0"
            onClick={() =>
              void startNewChat(
                chatMode === "omp" ? activeWorkspaceId : null,
                chatMode,
              )
            }
          />
          <Segmented
            size="sm"
            className="ml-1 shrink-0"
            value={chatMode}
            options={[
              { value: "mina", label: t("chat.agentMina") },
              { value: "omp", label: t("chat.agentOmp") },
            ]}
            onChange={(next) => void useApp.getState().switchChatMode(next)}
          />
          {threadTitle ? (
            <span className="ml-2 min-w-0 truncate text-[13px] font-semibold tracking-[-0.01em] text-ink">
              {threadTitle}
            </span>
          ) : null}
        </div>
      ) : null}
      <div className="ml-auto flex shrink-0 items-center gap-3">
        <Segmented
          size="sm"
          value={page}
          options={[
            { value: "chat", label: t("common.chat"), icon: "chat" },
            { value: "resources", label: t("resources.label"), icon: "folder" },
            { value: "settings", label: t("common.settings"), icon: "settings" },
          ]}
          onChange={(next) => setPage(next)}
        />
      </div>
    </header>
  );
}

/// 同步窗口全屏状态。系统原生全屏（绿灯、⌃⌘F）不经过应用事件，只能靠窗口
/// 尺寸与焦点变化回查后端查询；这里在每拍前后各补一次，覆盖动画窗口期。
export function FullscreenSync() {
  const isTauri =
    typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
  const setFullscreenMode = useApp((state) => state.setFullscreenMode);

  useEffect(() => {
    if (!isTauri) return;
    let cancelled = false;
    const timers: number[] = [];
    const appWindow = getCurrentWindow();

    const sync = async () => {
      try {
        const next = await api.fullscreenMode();
        if (!cancelled) setFullscreenMode(next);
      } catch {
        // Ignore transient query errors during window teardown.
      }
    };

    const scheduleSync = () => {
      if (cancelled) return;
      void sync();
      for (const timer of timers) window.clearTimeout(timer);
      timers.length = 0;
      timers.push(
        window.setTimeout(() => void sync(), 180),
        window.setTimeout(() => void sync(), 550),
      );
    };

    void sync();
    const unlistenResize = appWindow.onResized(scheduleSync);
    const unlistenFocus = appWindow.onFocusChanged(scheduleSync);
    window.addEventListener("resize", scheduleSync);

    return () => {
      cancelled = true;
      for (const timer of timers) window.clearTimeout(timer);
      window.removeEventListener("resize", scheduleSync);
      void unlistenResize.then((unlisten) => unlisten()).catch(() => undefined);
      void unlistenFocus.then((unlisten) => unlisten()).catch(() => undefined);
    };
  }, [isTauri, setFullscreenMode]);

  return null;
}

export function BootScreen() {
  const { t } = useTranslation();
  const fatal = useApp((state) => state.fatal);
  const reduceMotion = useApp(
    (state) => state.snapshot?.settings.reduceMotion ?? false,
  );
  return (
    <div className="flex h-screen select-none flex-col items-center justify-center gap-4 bg-canvas text-ink antialiased">
      <Reveal>
        <div className="relative flex h-14 w-14 items-center justify-center">
          <motion.span
            animate={reduceMotion ? undefined : { y: [0, -4, 0] }}
            transition={
              reduceMotion
                ? undefined
                : { duration: 3.8, repeat: Infinity, ease: "easeInOut" }
            }
            className="relative inline-flex"
          >
            <img
              src={appIcon}
              alt="MINA"
              draggable={false}
              className="h-14 w-14 scale-[1.2] object-contain"
            />
          </motion.span>
        </div>
      </Reveal>
      {fatal ? (
        <Reveal direction="up" delay={0.08} className="max-w-[460px]">
          <Callout
            tone="bad"
            icon="alertCircle"
            title={t("common.bootFatal")}
            description={fatal}
            action={
              <Button
                size="sm"
                variant="secondary"
                onClick={() => window.location.reload()}
              >
                {t("common.retry")}
              </Button>
            }
          />
        </Reveal>
      ) : (
        <Reveal direction="up" delay={0.08}>
          <div className="flex items-center gap-2 text-[12.5px] text-ink3">
            <Spinner size={13} />
            {t("common.bootLoading")}
          </div>
        </Reveal>
      )}
    </div>
  );
}

/// useCallback 稳定引用：调用方会把它传给 memo 组件，每次渲染重建会让
/// 下游 memo 失效。
export function useOpenPath() {
  return useCallback(async (path: string) => {
    try {
      await api.openPath(path);
    } catch (error) {
      useApp.getState().toast("error", errorMessage(error));
    }
  }, []);
}
