// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useRef } from "react";

import {
  BootScreen,
  FullscreenSync,
  GlassRepaintSync,
  ThemeSync,
  ToastHost,
  Topbar,
} from "./components/Chrome";
import { CommandPalette } from "./components/CommandPalette";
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
  // App 是 Topbar / 当前页的父节点：这里不能再订阅整个 snapshot，
  // 否则下载进度、引擎状态、聊天落盘都会把整棵 UI 重新渲染一遍。
  const reduceMotion = useApp((state) => state.snapshot?.settings.reduceMotion ?? false);
  const page = useApp((state) => state.page);

  useEffect(() => {
    void init();
  }, [init]);

  // The boot script in index.html only replaces the page with its error view
  // while React has not mounted; tell it the UI is alive now.
  useEffect(() => {
    window.__minaMounted = true;
  }, []);

  useEffect(() => {
    document.documentElement.classList.toggle("reduce-motion", reduceMotion);
  }, [reduceMotion]);

  // 对话页是切换成本最高的一页（消息 Markdown、输入框镜像层、Welcome SVG
  // 滤镜）；挂载后常驻，切走只是隐藏，回来时不再重建整棵 DOM。
  const chatMountedRef = useRef(false);
  if (page === "chat") chatMountedRef.current = true;

  // 隐藏层里的输入框不能继续持有键盘焦点，否则快捷键切走后键入仍会落进
  // 看不见的页面。
  useEffect(() => {
    const focused = document.activeElement;
    if (
      focused instanceof HTMLElement &&
      focused.closest('.page-layer[data-active="false"]')
    ) {
      focused.blur();
    }
  }, [page]);

  // 全局快捷键：⌘K 命令面板、⌘N 新对话、⌘, 设置、⌘1 返回对话。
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

  if (loading || !hasSnapshot) {
    return (
      <>
        <ThemeSync />
        <BootScreen />
      </>
    );
  }

  return (
    <div className="relative flex h-screen min-h-0 bg-canvas text-ink">
      <ThemeSync />
      <div className="flex min-w-0 flex-1 flex-col overflow-hidden bg-canvas">
        <Topbar />
        <div className="flex min-h-0 flex-1">
          <main className="relative min-h-0 flex-1 overflow-hidden">
            {chatMountedRef.current ? (
              <div
                className="page-layer"
                data-active={page === "chat" ? "true" : "false"}
                aria-hidden={page === "chat" ? undefined : true}
                inert={page === "chat" ? undefined : true}
              >
                <ChatPage />
              </div>
            ) : null}
            {page === "resources" ? (
              <div className="page-layer" data-active="true">
                <ResourcesPage />
              </div>
            ) : null}
            {page === "settings" ? (
              <div className="page-layer" data-active="true">
                <SettingsPage />
              </div>
            ) : null}
            {reduceMotion ? null : (
              <div key={page} className="page-switch-veil" aria-hidden="true" />
            )}
          </main>
        </div>
      </div>
      <FullscreenSync />
      <GlassRepaintSync />
      <ToastHost />
      <CommandPalette />
    </div>
  );
}
