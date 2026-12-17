// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// 输入框拖放的纯逻辑：落点分类与附件配额。不依赖 React / DOM，
// `npm run test:web`（node --test）直接覆盖，见 drop.test.ts。

/// 拖放落点分类：图片文件进附件，其余文件落盘后路径进正文；纯文本只在
/// 没有文件时插入光标处（文件优先于文字）。
export function classifyDrop<T extends { type: string }>(
  files: readonly T[],
  rawText: string,
): { images: T[]; others: T[]; text: string | null } {
  const images = files.filter((file) => file.type.startsWith("image/"));
  const others = files.filter((file) => !file.type.startsWith("image/"));
  return { images, others, text: files.length === 0 ? rawText : null };
}

/// 附件配额：按当前数量算剩余空位并截断头部；truncated 是被截掉的数量，
/// 调用方据此提示上限，不静默丢弃。
export function takeAttachmentQuota<T>(
  items: readonly T[],
  currentCount: number,
  max: number,
): { taken: T[]; truncated: number } {
  const slots = Math.max(0, max - currentCount);
  return {
    taken: items.slice(0, slots),
    truncated: Math.max(0, items.length - slots),
  };
}