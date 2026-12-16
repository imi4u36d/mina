// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import i18n from "../i18n";
import type { Settings } from "./types";

export type ThinkingLevel = "off" | "low" | "medium" | "high" | "xhigh";

export interface ThinkingLevelMeta {
  id: ThinkingLevel;
  index: number;
  label: string;
  detail: string;
}

export const THINKING_LEVELS: readonly ThinkingLevelMeta[] = [
  { id: "off", index: 0, get label() { return i18n.t("app.thinkOff"); }, get detail() { return i18n.t("app.thinkOffDetail"); } },
  { id: "low", index: 1, get label() { return i18n.t("app.thinkLow"); }, get detail() { return i18n.t("app.thinkLowDetail"); } },
  { id: "medium", index: 2, get label() { return i18n.t("app.thinkMedium"); }, get detail() { return i18n.t("app.thinkMediumDetail"); } },
  { id: "high", index: 3, get label() { return i18n.t("app.thinkHigh"); }, get detail() { return i18n.t("app.thinkHighDetail"); } },
  { id: "xhigh", index: 4, get label() { return i18n.t("app.thinkXhigh"); }, get detail() { return i18n.t("app.thinkXhighDetail"); } },
];

export const THINKING_MAX_INDEX = 4;

export function thinkingLevelFromSettings(
  mode: Settings["thinkingMode"] | string,
  effort: Settings["reasoningEffort"] | string,
): ThinkingLevel {
  if (mode === "off") return "off";
  if (
    effort === "low" ||
    effort === "medium" ||
    effort === "high" ||
    effort === "xhigh"
  ) {
    return effort;
  }
  return "medium";
}

export function thinkingLevelToSettings(level: ThinkingLevel): {
  mode: Settings["thinkingMode"];
  effort?: Settings["reasoningEffort"];
} {
  if (level === "off") return { mode: "off" };
  return { mode: "on", effort: level };
}

export function thinkingLevelIndex(level: ThinkingLevel): number {
  const found = THINKING_LEVELS.find((item) => item.id === level);
  return found ? found.index : 2;
}

export function thinkingLevelFromIndex(index: number): ThinkingLevel {
  const clamped = Math.max(0, Math.min(THINKING_MAX_INDEX, Math.round(index)));
  return THINKING_LEVELS[clamped].id;
}
