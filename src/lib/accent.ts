// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { ACCENT_PRESETS, type AccentTheme } from "midou-ui";

/// 历史强调色预设 → midou-ui 七套主题色的迁移映射。
/// 旧版本支持自定义 seed 配色（accentSeed 对比度推导）；迁移到 midou-ui 后
/// 那套私有色彩系统已移除：旧值在读取时映射，用户下次通过 AccentPicker
/// 换色会直接写入 midou 的 id，旧值自然淘汰。
const LEGACY_ACCENTS: Record<string, AccentTheme> = {
  peach: "ember",
  rose: "rose",
  teal: "emerald",
  indigo: "cobalt",
  violet: "violet",
  custom: "violet",
};

/// 把持久化的 accentPreset 解析为 midou-ui 主题色：
/// midou id 直接通过，旧值走映射表，未知值回落到品牌默认 violet。
export function resolveAccentTheme(
  preset: string | null | undefined,
): AccentTheme {
  if (!preset) return "violet";
  const known = ACCENT_PRESETS.find((item) => item.id === preset);
  if (known) return known.id;
  return LEGACY_ACCENTS[preset] ?? "violet";
}