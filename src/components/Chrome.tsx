// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useTranslation } from "react-i18next";

import { api, errorMessage } from "../lib/api";
import { cx } from "../lib/format";
import { useApp } from "../store";
import type { PageId } from "../lib/types";
import { applyAccent } from "../lib/accent";
import type { IconName } from "./Icon";
import { Icon } from "./Icon";
import { AppMark, Button, Segmented, Spinner } from "./ui";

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
    <>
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
          <PageSwitch page={page} onChange={setPage} />
        </div>
      </header>
    </>
  );
}

/// 顶栏右侧的页面切换：概览、对话、设置同属一组，样式完全一致。选中指示
/// 是一枚在按钮下方滑动的暖色药丸（测量按钮实际位置后 transform 平移），
/// 切换页面时指示块带着弹簧缓动滑过去，而不是原地换底色。
function PageSwitch({
  page,
  onChange,
}: {
  page: PageId;
  onChange: (page: PageId) => void;
}) {
  const { t } = useTranslation();
  const options: Array<{ id: PageId; label: string; icon: IconName; title?: string }> = [
    { id: "chat", label: t("common.chat"), icon: "chat" },
    { id: "resources", label: t("resources.label"), icon: "folder" },
    {
      id: "settings",
      label: t("common.settings"),
      icon: "settings",
      title: t("common.settingsTooltip"),
    },
  ];
  const groupRef = useRef<HTMLDivElement | null>(null);
  const buttonsRef = useRef<Partial<Record<PageId, HTMLButtonElement | null>>>({});
  const [thumb, setThumb] = useState<{
    x: number;
    y: number;
    w: number;
    h: number;
  } | null>(null);

  useLayoutEffect(() => {
    const measure = () => {
      const group = groupRef.current;
      const button = buttonsRef.current[page];
      if (!group || !button) return;
      const groupBox = group.getBoundingClientRect();
      const buttonBox = button.getBoundingClientRect();
      setThumb({
        x: buttonBox.left - groupBox.left,
        y: buttonBox.top - groupBox.top,
        w: buttonBox.width,
        h: buttonBox.height,
      });
    };
    measure();
    const observer = new ResizeObserver(measure);
    if (groupRef.current) observer.observe(groupRef.current);
    window.addEventListener("resize", measure);
    return () => {
      observer.disconnect();
      window.removeEventListener("resize", measure);
    };
  }, [page, t]);

  return (
    <div
      ref={groupRef}
      role="tablist"
      aria-label={t("common.pageSwitch")}
      className="topbar-cluster page-switch relative flex h-[32px] shrink-0 items-center rounded-full p-[3px]"
    >
      {thumb ? (
        <span
          aria-hidden="true"
          className="page-switch-thumb absolute left-0 top-0 rounded-full"
          style={{
            width: thumb.w,
            height: thumb.h,
            transform: `translate(${thumb.x}px, ${thumb.y}px)`,
          }}
        />
      ) : null}
      {options.map((option) => {
        const active = page === option.id;
        return (
          <button
            key={option.id}
            ref={(node) => {
              buttonsRef.current[option.id] = node;
            }}
            type="button"
            role="tab"
            aria-selected={active}
            data-icon={option.id}
            data-active={active ? "true" : "false"}
            title={option.title}
            onClick={() => onChange(option.id)}
            className={cx(
              "page-tab relative z-10 flex h-[26px] items-center gap-1.5 rounded-full px-3 text-[11.5px] font-medium transition-colors duration-[250ms]",
              active ? "text-ink" : "text-ink3 hover:text-ink2",
            )}
          >
            <Icon
              name={option.icon}
              size={12.5}
              className={cx(
                "page-tab-icon shrink-0 transition-colors duration-[250ms]",
                active ? "text-accent" : "opacity-75",
              )}
            />
            {option.label}
          </button>
        );
      })}
    </div>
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

/// WKWebView 会把 backdrop-filter 的结果缓成瓦片：切换 Space / 显示器后回到
/// 窗口，第一帧可能拼出旧瓦片（中间撕裂），等下一次重绘才恢复。回到前台时
/// 把遮罩模糊半径微调一次，强制重建 backdrop 图层，省掉那段修复期。只在有
/// 全屏遮罩时动作，平时切窗口没有额外开销。
export function GlassRepaintSync() {
  const isTauri =
    typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

  useEffect(() => {
    let cancelled = false;
    let followup = 0;
    let last = Number.NEGATIVE_INFINITY;

    const repaint = () => {
      if (cancelled) return;
      if (!document.querySelector(".glass-scrim, .glass-scrim-soft")) return;
      const root = document.documentElement;
      root.classList.add("glass-repaint");
      // 逼一次样式计算，确保新半径进入本帧提交。
      void root.offsetWidth;
      requestAnimationFrame(() => {
        requestAnimationFrame(() => root.classList.remove("glass-repaint"));
      });
    };

    const schedule = () => {
      if (cancelled) return;
      // 回焦 / 结束遮挡 / scale 变化经常同时到达，合并成一次。
      if (performance.now() - last < 120) return;
      last = performance.now();
      repaint();
      // 第一帧仍可能拿到窗口服务器缓存的旧画面，补一次。
      window.clearTimeout(followup);
      followup = window.setTimeout(repaint, 240);
    };

    const onVisibility = () => {
      if (document.visibilityState === "visible") schedule();
    };
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("focus", schedule);

    const unlisten: Array<Promise<() => void>> = [];
    if (isTauri) {
      const appWindow = getCurrentWindow();
      unlisten.push(
        appWindow.onFocusChanged(({ payload }) => {
          if (payload) schedule();
        }),
      );
      unlisten.push(appWindow.onResized(schedule));
      unlisten.push(appWindow.onMoved(schedule));
      unlisten.push(appWindow.onScaleChanged(schedule));
    }

    return () => {
      cancelled = true;
      window.clearTimeout(followup);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("focus", schedule);
      for (const pending of unlisten) {
        void pending.then((off) => off()).catch(() => undefined);
      }
    };
  }, [isTauri]);

  return null;
}

export function ThemeSync() {
  const appearance = useApp((state) => state.snapshot?.settings.appearance ?? "system");
  const preset = useApp((state) => state.snapshot?.settings.accentPreset ?? "violet");
  const seed = useApp((state) => state.snapshot?.settings.accentSeed ?? null);
  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const dark =
        appearance === "dark" || (appearance === "system" && media.matches);
      document.documentElement.classList.toggle("dark", dark);
      applyAccent(preset, seed, dark);
    };
    apply();
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [appearance, preset, seed]);
  return null;
}

export function BootScreen() {
  const { t } = useTranslation();
  const fatal = useApp((state) => state.fatal);
  return (
    <div className="flex h-screen flex-col items-center justify-center gap-4 bg-shell text-ink animate-fade-in">
      <div className="relative flex h-14 w-14 items-center justify-center">
        <AppMark size={54} className="animate-float-slow relative" />
      </div>
      {fatal ? (
        <div className="max-w-[460px] text-center animate-fade-up">
          <div className="text-[14px] font-semibold">{t("common.bootFatal")}</div>
          <p className="mt-1.5 text-[12.5px] leading-5 text-ink3">{fatal}</p>
          <Button
            size="sm"
            variant="secondary"
            className="mt-4"
            onClick={() => window.location.reload()}
          >
            {t("common.retry")}
          </Button>
        </div>
      ) : (
        <div className="flex items-center gap-2 text-[12.5px] text-ink3 animate-fade-up">
          <Spinner size={13} />
          {t("common.bootLoading")}
        </div>
      )}
    </div>
  );
}

export { ToastHost } from "./ToastHost";

export function useOpenPath() {
  return async (path: string) => {
    try {
      await api.openPath(path);
    } catch (error) {
      useApp.getState().toast("error", errorMessage(error));
    }
  };
}
