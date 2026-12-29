// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useRef } from "react";
import { motion } from "motion/react";
import { MidouProvider, Toaster, cx } from "midou-ui";

import { BootScreen, FullscreenSync, Topbar } from "./components/Chrome";
import { CommandPalette } from "./components/CommandPalette";
import { resolveAccentTheme } from "./lib/accent";
import type { PageId } from "./lib/types";
import { useApp } from "./store";
import { ChatPage } from "./pages/Chat";
import { ResourcesPage } from "./pages/Resources";
import { SettingsPage } from "./pages/Settings";

declare global {
  interface Window {
    __minaMounted?: boolean;
  }
}

export default function App() {
  const init = useApp((state) => state.init);
  const loading = useApp((state) => state.loading);
  const hasSnapshot = useApp((state) => state.snapshot !== null);
  // App 是 Topbar / 当前页的父节点：只订阅主题需要的三个原始字段，
  // 不能订阅整个 snapshot，否则下载进度、引擎状态、聊天落盘都会把整棵
  // UI 重新渲染一遍。
  const appearance = useApp(
    (state) => state.snapshot?.settings.appearance ?? "system",
  );
  const accentPreset = useApp(
    (state) => state.snapshot?.settings.accentPreset ?? "violet",
  );
  const reduceMotion = useApp(
    (state) => state.snapshot?.settings.reduceMotion ?? false,
  );
  const updateSettings = useApp((state) => state.updateSettings);
  const page = useApp((state) => state.page);

  useEffect(() => {
    void init();
  }, [init]);

  // The boot script in index.html only replaces the page with its error view
  // while React has not mounted; tell it the UI is alive now.
  useEffect(() => {
    window.__minaMounted = true;
  }, []);

  // 对话页是切换成本最高的一页（消息 Markdown、输入框自适应层、Welcome
  // 动画）；挂载后常驻，切走只是隐藏，回来时不再重建整棵 DOM。
  const chatMountedRef = useRef(false);
  if (page === "chat") chatMountedRef.current = true;

  // 隐藏层里的输入框不能继续持有键盘焦点，否则快捷键切走后键入仍会落进
  // 看不见的页面。
  useEffect(() => {
    const focused = document.activeElement;
    if (
      focused instanceof HTMLElement &&
      focused.closest('[data-page-layer][data-active="false"]')
    ) {
      focused.blur();
    }
  }, [page]);

  // 全局快捷键：⌘K 命令面板、⌘N 新对话、⌘, 设置、⌘B 折叠/展开对话侧边栏
  // （仅对话页）、⌘1/⌘2 切页。
  useEffect(() => {
    const numberPages: Record<string, PageId> = {
      Digit1: "chat",
      Digit2: "resources",
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (!event.metaKey || event.shiftKey) return;
      const state = useApp.getState();

      if (event.ctrlKey || event.altKey) return;

      if (event.code === "KeyK") {
        event.preventDefault();
        state.setCommandPaletteOpen(!state.commandPaletteOpen);
        return;
      }
      if (event.code === "Comma") {
        event.preventDefault();
        state.setCommandPaletteOpen(false);
        state.setPage("settings");
        return;
      }
      if (event.code === "KeyN") {
        event.preventDefault();
        state.setCommandPaletteOpen(false);
        void state.startNewChat();
        return;
      }
      if (event.code === "KeyB") {
        if (state.page !== "chat") return;
        event.preventDefault();
        state.setCommandPaletteOpen(false);
        state.setSidebarOpen(!state.sidebarOpen);
        return;
      }
      const targetPage = numberPages[event.code];
      if (targetPage) {
        event.preventDefault();
        state.setCommandPaletteOpen(false);
        state.setPage(targetPage);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // tauri.conf.json 关掉了 Tauri 原生拖放拦截（dragDropEnabled: false），HTML5
  // 拖放改由输入框自己处理；WebKit 的默认行为会把拖入的文件当页面导航打开，
  // 所以只吞文件类拖放的 dragover/drop。文字 / 链接拖放保留浏览器原生行为，
  // 设置页输入框、搜索框等地方的拖入不受影响。
  useEffect(() => {
    const swallowFiles = (event: DragEvent) => {
      if (event.dataTransfer?.types.includes("Files")) event.preventDefault();
    };
    window.addEventListener("dragover", swallowFiles);
    window.addEventListener("drop", swallowFiles);
    return () => {
      window.removeEventListener("dragover", swallowFiles);
      window.removeEventListener("drop", swallowFiles);
    };
  }, []);

  return (
    // 主题全权交给 midou-ui：accent/mode/reducedMotion 由 settings 受控，
    // 默认品牌色为紫罗兰 violet；MidouProvider 把 .dark / data-accent /
    // .reduce-motion 同步到 <html>。
    <MidouProvider
      accent={resolveAccentTheme(accentPreset)}
      onAccentChange={(accent) => void updateSettings({ accentPreset: accent })}
      mode={appearance}
      onModeChange={(mode) => void updateSettings({ appearance: mode })}
      reducedMotion={reduceMotion}
      onReducedMotionChange={(reduced) =>
        void updateSettings({ reduceMotion: reduced })
      }
    >
      {loading || !hasSnapshot ? (
        <BootScreen />
      ) : (
        <div className="relative flex h-screen min-h-0 select-none bg-canvas text-ink antialiased">
          <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-canvas">
            <Topbar />
            <div className="flex min-h-0 flex-1">
              <main className="relative min-h-0 flex-1 overflow-hidden">
                {chatMountedRef.current ? (
                  <div
                    data-page-layer
                    data-active={page === "chat" ? "true" : "false"}
                    aria-hidden={page === "chat" ? undefined : true}
                    inert={page === "chat" ? undefined : true}
                    className={pageLayer(page === "chat")}
                  >
                    <ChatPage />
                  </div>
                ) : null}
                {page === "resources" ? (
                  <div
                    data-page-layer
                    data-active="true"
                    className={pageLayer(true)}
                  >
                    <ResourcesPage />
                  </div>
                ) : null}
                {page === "settings" ? (
                  <div
                    data-page-layer
                    data-active="true"
                    className={pageLayer(true)}
                  >
                    <SettingsPage />
                  </div>
                ) : null}
                {reduceMotion ? null : (
                  <motion.div
                    key={page}
                    aria-hidden="true"
                    initial={{ opacity: 1 }}
                    animate={{ opacity: 0 }}
                    transition={{ duration: 0.18, ease: "easeOut" }}
                    className="pointer-events-none absolute inset-0 z-[2] bg-canvas"
                  />
                )}
              </main>
            </div>
          </div>
          <FullscreenSync />
          <CommandPalette />
        </div>
      )}
      <Toaster position="top-center" />
    </MidouProvider>
  );
}

/// 常驻页层：当前页完整可见可交互；非当前页保留约 0.001 的透明度并暂停
/// 全部动画——看不见但布局与 DOM 都在，切回对话页无需重建消息、也不重新
/// 排版。页面淡入由上面的纯色遮罩完成，页面本身不参与 opacity 动画
/// （WKWebView 对整页透明度动画会逐帧合成大面积模糊层）。
function pageLayer(active: boolean): string {
  return cx(
    "absolute inset-0",
    active
      ? "z-[1] opacity-100"
      : "pointer-events-none z-0 opacity-[0.001] " +
          "[&[data-active=false]_*]:[animation-play-state:paused]! " +
          "[&[data-active=false]_*::before]:[animation-play-state:paused]! " +
          "[&[data-active=false]_*::after]:[animation-play-state:paused]!",
  );
}
