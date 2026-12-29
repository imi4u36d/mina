// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// 本地图片附件：Tauri asset 协议直读 + data URL 兜底 + 视口懒加载 + 3 并发解码队列。

import { useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import { Icon, cx } from "midou-ui";

import { api } from "../lib/api";

// 只有 asset 协议范围外的附件才需要 data URL；缓存这份兜底，别缓存正常加载的图。
const imageCache = new Map<string, string>();

// ——— 并发加载门控 ———
// 资源目录切页时观察器会在同一帧把视口内约 24 张图全部 armed，WebKit 并发读盘解码
// 几十张 ~2 MB PNG 会导致明显停顿。限 3 张并发、加载完成才放下一张，解码流水线化；
// 图片仍按进入视口的顺序逐张浮现。
const MAX_CONCURRENT_LOADS = 3;
let loadsInFlight = 0;
// 队列项返回 false 表示组件已在排队期间卸载/换路径、不消费槽位，槽位继续顺延。
const loadQueue: Array<() => boolean> = [];

function acquireLoadSlot(whenFree: () => boolean): void {
  if (loadsInFlight < MAX_CONCURRENT_LOADS) {
    loadsInFlight++;
    whenFree();
    return;
  }
  loadQueue.push(whenFree);
}

function releaseLoadSlot(): void {
  for (;;) {
    const next = loadQueue.shift();
    if (!next) {
      loadsInFlight--;
      return;
    }
    if (next()) return; // 槽位被这张图消费
  }
}

export function LocalImage({
  path,
  alt,
  className,
  placeholderClassName,
  eager,
  lazyRoot,
}: {
  path: string;
  alt?: string;
  className?: string;
  placeholderClassName?: string;
  /** 挂载即挂 src 读取，不推迟：槽位无固定尺寸、依赖内在宽高的单图 / 弹层预览。 */
  eager?: boolean;
  /** 懒加载观察器的滚动容器（如资源目录的 overflow-y-auto 视口）；缺省用视口。 */
  lazyRoot?: HTMLElement | null;
}) {
  const { t } = useTranslation();
  const [fallback, setFallback] = useState<{ path: string; url: string } | null>(() => {
    const cached = imageCache.get(path);
    return cached ? { path, url: cached } : null;
  });
  const [assetFailed, setAssetFailed] = useState(false);
  const [failed, setFailed] = useState(false);
  const cached = fallback?.path === path ? fallback.url : null;

  const imgRef = useRef<HTMLImageElement>(null);
  const [armedPath, setArmedPath] = useState<string | null>(null);
  const armed = eager || armedPath === path;
  // 加载门控槽位：非 null 即本实例持有（排队中或加载在途）。
  const slotRef = useRef<{ cancelled: boolean; inflight: boolean } | null>(null);
  const showImg = !failed && (!assetFailed || Boolean(cached));

  useEffect(() => {
    setFallback((current) => {
      if (current?.path === path) return current;
      const data = imageCache.get(path);
      return data ? { path, url: data } : null;
    });
    setAssetFailed(false);
    setFailed(false);
    return () => {
      const slot = slotRef.current;
      if (!slot) return;
      slot.cancelled = true;
      slotRef.current = null;
      if (slot.inflight) releaseLoadSlot();
    };
  }, [path]);

  useEffect(() => {
    if (armed || !showImg) return;
    const node = imgRef.current;
    if (!node) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        if (slotRef.current) return;
        const slot = { cancelled: false, inflight: false };
        slotRef.current = slot;
        acquireLoadSlot(() => {
          if (slot.cancelled) return false;
          slot.inflight = true;
          setArmedPath(path);
          return true;
        });
      },
      { root: lazyRoot ?? null, rootMargin: "600px 0px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [armed, path, showImg, lazyRoot]);

  // asset 协议拒绝（scope 外的用户附件）时才发一次 IPC，别在 onError 里重复发。
  useEffect(() => {
    if (!assetFailed) return;
    let cancelled = false;
    api
      .imageDataUrl(path)
      .then((data) => {
        if (cancelled) return;
        if (!data) {
          setFailed(true);
          return;
        }
        imageCache.set(path, data);
        setFallback({ path, url: data });
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
    };
  }, [assetFailed, path]);

  const placeholderClass = placeholderClassName ?? className ?? "h-24 w-24 rounded-lg";

  if (failed) {
    return (
      <div
        className={cx(
          "flex items-center justify-center bg-well text-ink3",
          placeholderClass,
        )}
      >
        <Icon name="image" size={18} />
      </div>
    );
  }
  if (assetFailed && !cached) {
    return <div className={cx("animate-pulse bg-well", placeholderClass)} />;
  }
  return (
    <img
      ref={imgRef}
      src={armed ? (cached ?? convertFileSrc(path)) : undefined}
      alt={armed ? (alt ?? t("common.attachment")) : ""}
      className={className}
      loading="lazy"
      decoding="async"
      draggable={false}
      onLoad={() => {
        const slot = slotRef.current;
        if (!slot || slot.cancelled || !slot.inflight) return;
        slotRef.current = null;
        releaseLoadSlot();
      }}
      onError={() => {
        const slot = slotRef.current;
        if (slot && !slot.cancelled && slot.inflight) {
          slotRef.current = null;
          releaseLoadSlot();
        }
        if (cached) setFailed(true);
        else setAssetFailed(true);
      }}
    />
  );
}
