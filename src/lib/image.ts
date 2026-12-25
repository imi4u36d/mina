// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";

import { api } from "./api";

/// 本地图片缓存：asset 协议被拒（scope 外的用户附件）后走一次 IPC 取
/// data URL；缓存命中后再次访问立即显示。
const imageCache = new Map<string, string>();

export interface LocalImageState {
  /// 给 <img src> 的地址；IPC 回退进行中或失败时为 null。
  src: string | null;
  /// asset 协议与 IPC 回退都失败——渲染错误占位。
  failed: boolean;
  /// IPC 回退进行中——渲染加载占位。
  pending: boolean;
  /// 挂到 <img onError>：asset 协议失败时触发一次 IPC 回退。
  handleImageError: () => void;
}

interface InternalState {
  path: string | null;
  src: string | null;
  failed: boolean;
  pending: boolean;
}

function initialState(path: string | null | undefined): InternalState {
  if (!path) return { path: null, src: null, failed: false, pending: false };
  const cached = imageCache.get(path);
  return { path, src: cached ?? convertFileSrc(path), failed: false, pending: false };
}

/// Tauri 本地图片加载 hook（原 ui.tsx 的 LocalImage 组件）：asset 协议优先，
/// 失败时回落一次 IPC data URL。不再提供组件化回退 UI——调用点按状态自行
/// 渲染 <img> / Skeleton / 错误占位（只用 midou-ui 组件与语义 token）。
export function useLocalImage(path: string | null | undefined): LocalImageState {
  const [state, setState] = useState<InternalState>(() => initialState(path));
  const stateRef = useRef(state);
  stateRef.current = state;

  useEffect(() => {
    setState(initialState(path));
  }, [path]);

  const handleImageError = useCallback(() => {
    const target = path;
    if (!target) return;
    const current = stateRef.current;
    if (current.path !== target) return;
    // 缓存的 data URL 自己也失败：没有更多回退可走，直接判失败。
    if (current.src?.startsWith("data:")) {
      setState({ path: target, src: null, failed: true, pending: false });
      return;
    }
    if (current.pending || current.failed) return;
    setState({ ...current, pending: true });
    api
      .imageDataUrl(target)
      .then((url) => {
        imageCache.set(target, url);
        setState((entry) =>
          entry.path === target
            ? { path: target, src: url, failed: false, pending: false }
            : entry,
        );
      })
      .catch(() => {
        setState((entry) =>
          entry.path === target
            ? { path: target, src: null, failed: true, pending: false }
            : entry,
        );
      });
  }, [path]);

  return {
    src: state.src,
    failed: state.failed,
    pending: state.pending,
    handleImageError,
  };
}