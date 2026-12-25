// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useCallback,
  useEffect,
  useRef,
  type MouseEvent as ReactMouseEvent,
} from "react";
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
  const setPage = useApp((state) => state.setPage);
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
        // 伪顶部栏：透明占位槽——只给红绿灯让位、承载窗口拖拽与页签切换，
        // 无背景无横线；侧边栏与舞台同色延伸到它，和顶部融为一体。
        "flex h-[52px] shrink-0 items-center gap-3 pr-4",
        fullscreen ? "pl-6" : "pl-[84px]",
      )}
    >
      {page === "chat" ? (
        <Segmented
          size="sm"
          className="shrink-0"
          value={chatMode}
          options={[
            { value: "mina", label: t("chat.agentMina") },
            { value: "omp", label: t("chat.agentOmp") },
          ]}
          onChange={(next) => void useApp.getState().switchChatMode(next)}
        />
      ) : null}
      <div className="ml-auto flex shrink-0 items-center gap-3">
        {/* 页面切换：midou Segmented 的共享 layoutId 弹簧指示器取代旧版
            手工测量的滑动 thumb；图标口径与旧版一致（chat/folder/settings）。 */}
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
  return (
    <div className="flex h-screen flex-col items-center justify-center gap-4 bg-canvas text-ink">
      <img
        src={appIcon}
        alt="MINA"
        draggable={false}
        className="h-14 w-14 scale-[1.2] object-contain"
      />
      {fatal ? (
        <Reveal direction="up" className="max-w-[460px]">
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
        <Reveal direction="up" delay={0.06}>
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
