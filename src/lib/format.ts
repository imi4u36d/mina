// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import i18n from "../i18n";

export function bytes(value: number | null | undefined, digits = 1): string {
  if (!value || value <= 0) return "—";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let size = value;
  let index = 0;
  while (size >= 1000 && index < units.length - 1) {
    size /= 1000;
    index += 1;
  }
  const fixed = index === 0 ? 0 : digits;
  return `${size.toFixed(fixed)} ${units[index]}`;
}

export function gb(value: number | null | undefined): string {
  if (!value) return "—";
  return `${(value / 1024 ** 3).toFixed(0)} GB`;
}

export function number(value: number | null | undefined, digits = 0): string {
  if (value === null || value === undefined || Number.isNaN(value)) return "—";
  return value.toFixed(digits);
}

/** 原生 Format.compact：≥100 取整、≥10 一位、其余两位小数。 */
export function compact(value: number | null | undefined): string {
  if (value === null || value === undefined || Number.isNaN(value) || value <= 0) {
    return "—";
  }
  if (value >= 100) return value.toFixed(0);
  if (value >= 10) return value.toFixed(1);
  return value.toFixed(2);
}

/** tok/s 读数：上千缩写为 K，避免 2879 这种四位数把 KPI 挤宽。 */
export function rate(value: number | null | undefined): string {
  if (value === null || value === undefined || Number.isNaN(value) || value <= 0) {
    return "—";
  }
  if (value >= 10000) return `${(value / 1000).toFixed(0)}K`;
  if (value >= 1000) return `${(value / 1000).toFixed(1)}K`;
  return compact(value);
}

const TOKEN_UNITS = ["", "K", "M", "B"] as const;

/** 12.3K / 692.8M / 1.4B：逐 token 读数按量级进位（原生 Format.tokens）。 */
export function tokens(value: number | null | undefined): string {
  if (value === null || value === undefined || Number.isNaN(value) || value <= 0) {
    return "0";
  }
  let size = value;
  let index = 0;
  while (size >= 999.95 && index < TOKEN_UNITS.length - 1) {
    size /= 1000;
    index += 1;
  }
  if (index === 0) return String(Math.round(size));
  return `${size.toFixed(1)}${TOKEN_UNITS[index]}`;
}

/** 131072 → 131K，只用于上下文窗口这种整千读数（原生 Format.tokensShort）。 */
export function tokensShort(value: number | null | undefined): string {
  if (value === null || value === undefined || Number.isNaN(value) || value <= 0) {
    return "—";
  }
  let size = value;
  let index = 0;
  while (size >= 999.5 && index < TOKEN_UNITS.length - 1) {
    size /= 1000;
    index += 1;
  }
  return `${Math.round(size)}${TOKEN_UNITS[index]}`;
}

/** 内存按二进制 GiB 报，和活动监视器一致（原生 Format.memory）。 */
export function memory(value: number | null | undefined): string {
  if (!value || value <= 0) return "—";
  const gib = value / 1024 ** 3;
  if (gib >= 1) return `${gib.toFixed(1)} GB`;
  const mib = value / 1024 ** 2;
  if (mib >= 1) return `${mib.toFixed(1)} MB`;
  return `${(value / 1024).toFixed(1)} KB`;
}

export function percent(value: number | null | undefined, digits = 0): string {
  if (value === null || value === undefined) return "—";
  return `${(value * 100).toFixed(digits)}%`;
}

export function relativeTime(seconds: number | null | undefined): string {
  if (!seconds) return "";
  const delta = Date.now() / 1000 - seconds;
  if (delta < 60) return i18n.t("app.justNow");
  if (delta < 3600) return `${Math.floor(delta / 60)}m`;
  const date = new Date(seconds * 1000);
  const now = new Date();
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate();
  if (sameDay) {
    return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  }
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  const isYesterday =
    date.getFullYear() === yesterday.getFullYear() &&
    date.getMonth() === yesterday.getMonth() &&
    date.getDate() === yesterday.getDate();
  if (isYesterday) {
    return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  }
  if (delta < 30 * 86400) {
    return `${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
  }
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

export function clock(seconds: number | null | undefined): string {
  if (!seconds) return "";
  const date = new Date(seconds * 1000);
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}:${String(date.getSeconds()).padStart(2, "0")}`;
}

export function duration(seconds: number | null | undefined): string {
  if (seconds === null || seconds === undefined) return "—";
  if (seconds < 1) return `${Math.round(seconds * 1000)} ms`;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  const total = Math.round(seconds);
  const minutes = Math.floor(total / 60);
  const rem = total % 60;
  return `${minutes}m ${rem}s`;
}

export function uptime(startedAt: number | null | undefined): string {
  if (!startedAt) return "";
  const delta = Math.max(0, Date.now() / 1000 - startedAt);
  if (delta < 60) return `${Math.floor(delta)}s`;
  if (delta < 3600) return `${Math.floor(delta / 60)}m`;
  return `${Math.floor(delta / 3600)}h ${Math.floor((delta % 3600) / 60)}m`;
}

export function shortModel(model: string | null | undefined): string {
  if (!model) return i18n.t("app.noModel");
  const base = model.split(":")[0];
  if (!base.includes("/") && base.includes("--")) {
    return base.split("--").slice(1).join("--");
  }
  const parts = base.split("/");
  return parts.length > 1 ? `${parts[parts.length - 2]}/${parts[parts.length - 1]}` : base;
}

export function displayModel(model: string | null | undefined): string {
  if (!model) return i18n.t("app.noModel");
  const base = model.split(":")[0];
  const variant = model.includes(":") ? model.split(":").slice(1).join(":") : "";
  const name = base.includes("/")
    ? base.split("/").filter(Boolean).pop() ?? base
    : base.includes("--")
      ? base.split("--").slice(1).join("--")
      : base;
  return variant ? `${name}:${variant}` : name;
}

/// 只需要身份的地方（如消息头）用的模型基本名：去掉仓库前缀与量化/变体尾缀，
/// 只留家族与规模。如 `ISTA-DASLab/Qwen4-35B-A3B-GSQ-RQO-IQ3_S` → `Qwen4-35B-A3B`。
/// 匹配不到规模模式就原样返回 displayModel 的名字，不误伤没有尾缀的模型（如 `phi-4`）。
export function basicModel(model: string | null | undefined): string {
  const name = displayModel(model);
  const match = name.match(/^(.*?-\d+(?:\.\d+)?[Bb](?:-A\d+[Bb])?)(?:[-_.].*)?$/);
  return match ? match[1] : name;
}

export function modelQuant(model: string | null | undefined): string | null {
  if (!model) return null;
  const upper = model.toUpperCase();
  const candidates = [
    "UD-Q4_K_M",
    "UD-Q4_K_XL",
    "UD-Q2_K_XL",
    "UD-IQ3_XXS",
    "Q4_K_M",
    "Q4_K_S",
    "Q5_K_M",
    "Q6_K",
    "Q8_0",
    "IQ3_S",
    "Q2_0",
    "BF16",
    "FP16",
  ];
  for (const token of candidates) {
    if (upper.includes(token)) return token;
  }
  for (const token of ["8-BIT", "6-BIT", "4-BIT", "3-BIT", "2-BIT", "8BIT", "4BIT"]) {
    if (upper.includes(token)) return token.replace("BIT", "-bit");
  }
  return null;
}

export function repoFromModel(model: string | null | undefined): string | null {
  if (!model) return null;
  if (model.includes("/")) return model;
  const parts = model.split("--");
  if (parts.length >= 2) return `${parts[0]}/${parts.slice(1).join("--")}`;
  return null;
}

export function variantFromModel(model: string | null | undefined): string | null {
  if (!model) return null;
  const index = model.indexOf(":");
  return index >= 0 ? model.slice(index + 1) : null;
}

export function dateKey(seconds: number): string {
  const date = new Date(seconds * 1000);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

export function todayKey(): string {
  return dateKey(Date.now() / 1000);
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const area = document.createElement("textarea");
    area.value = text;
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try {
      ok = document.execCommand("copy");
    } catch {
      ok = false;
    }
    area.remove();
    return ok;
  }
}

export function cx(...values: Array<string | false | null | undefined>): string {
  return values.filter(Boolean).join(" ");
}

export function stateLabel(state: string): string {
  switch (state) {
    case "stopped":
      return i18n.t("app.stateStopped");
    case "starting":
      return i18n.t("app.stateStarting");
    case "loading":
      return i18n.t("app.stateLoading");
    case "ready":
      return i18n.t("app.stateRunning");
    case "unreachable":
      return i18n.t("app.stateUnreachable");
    case "failed":
      return i18n.t("app.stateFailed");
    default:
      return state;
  }
}

/// Hide text-protocol tool calls (and result references leaked from the model's
/// pretraining data) while a round is still streaming, and in messages
/// persisted before the parser learned a dialect. The backend strips them from
/// new messages after the round, but until then (or for old history) the raw
/// `<tool_call>…</tool_call>` would otherwise sit in the transcript.
export function maskToolMarkup(text: string): string {
  let out = text;
  // Complete Hermes/Qwen blocks.
  out = out.replace(/<tool_call>[\s\S]*?<\/tool_call>/g, "");
  // An unfinished block: the closing tag has not arrived yet.
  const open = out.lastIndexOf("<tool_call>");
  if (open >= 0 && out.indexOf("</tool_call>", open) < 0) {
    out = out.slice(0, open);
  }
  // Qwen4's result side. A response echoed into the answer (or faked by the
  // model) is wire format, never prose.
  out = out.replace(/<tool_response>[\s\S]*?<\/tool_response>/g, "");
  const response = out.indexOf("<tool_response>");
  if (response >= 0) out = out.slice(0, response);
  // Qwen4 sometimes appends a result reference from its pretraining data:
  // `[utools:tools_result_<hex>]`. It is not a call this app can make.
  out = out.replace(/\[utools:tools_result_[0-9a-f]+\]/gi, "");
  // The unfinished tail of that reference while it is still streaming, or
  // when the reply was cut off before the closing `]`.
  out = out.replace(/\[utools:tools_result_[0-9a-f]*$/i, "");
  // Complete ```tool fences, then an unfinished one.
  out = out.replace(/```tool(?:_call)?[^\n]*\n[\s\S]*?```/g, "");
  const fence = out.lastIndexOf("```tool");
  if (fence >= 0 && out.indexOf("```", fence + 3) < 0) {
    out = out.slice(0, fence);
  }
  // Mistral / Llama / Inkling markers are trailing wire formats.
  for (const marker of ["[TOOL_CALLS]", "<|python_tag|>", "<|message_model|>"]) {
    const at = out.indexOf(marker);
    if (at >= 0) out = out.slice(0, at);
  }
  // A marker split across two deltas: drop the unfinished tail until the next
  // token completes it. Only a tail of 4+ marker chars is wire format; shorter
  // tails ("<t", "<|", "``", "```") are ordinary prose or a closed Markdown
  // span/fence and must survive on both streaming and persisted text.
  for (const marker of TOOL_MARKERS) {
    for (let length = Math.min(marker.length - 1, out.length); length >= 4; length -= 1) {
      if (out.endsWith(marker.slice(0, length))) {
        return out.slice(0, out.length - length);
      }
    }
  }
  return out;
}

const TOOL_MARKERS = [
  "<tool_call>",
  "<tool_response>",
  "```tool",
  "[TOOL_CALLS]",
  "<|python_tag|>",
  "<|message_model|>",
  "[utools:tools_result_",
];
