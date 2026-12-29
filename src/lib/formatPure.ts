// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// 无 i18n / 浏览器依赖的纯函数，供 node --test 直接单测；format.ts 原样再导出。

/// Fast-path probe covering the leading 4-char signatures of every tool markup
/// dialect (and partial tails >= 4 chars), so ordinary streaming prose skips
/// all regex replacement passes in O(1) per incremental delta.
const TOOL_MARKUP_HINT = /<too|```t|\[TOO|<\|py|<\|me|\[uto/i;

const TOOL_MARKERS = [
  "<tool_call>",
  "<tool_response>",
  "```tool",
  "[TOOL_CALLS]",
  "<|python_tag|>",
  "<|message_model|>",
  "[utools:tools_result_",
];

export function hasToolMarkupHint(text: string): boolean {
  return text.length > 0 && TOOL_MARKUP_HINT.test(text);
}

/// Hide text-protocol tool calls (and result references leaked from the model's
/// pretraining data) while a round is still streaming, and in messages
/// persisted before the parser learned a dialect.
export function maskToolMarkup(text: string): string {
  if (!text || !TOOL_MARKUP_HINT.test(text)) return text;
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

// 与 Rust 侧 src-tauri/src/attachments.rs 扩展名表保持同步。
const IMAGE_EXTS: Record<string, true> = {
  png: true, jpg: true, jpeg: true, webp: true, gif: true,
};
const CODE_EXTS: Record<string, true> = {
  rs: true, ts: true, tsx: true, js: true, jsx: true, mjs: true, cjs: true,
  py: true, go: true, swift: true, sh: true, bash: true, zsh: true,
  c: true, h: true, cpp: true, hpp: true, cc: true, cxx: true,
  java: true, kt: true, kts: true, rb: true, php: true, cs: true, sql: true,
  html: true, css: true, scss: true, less: true, vue: true, svelte: true,
  json: true, jsonc: true, yaml: true, yml: true, toml: true, ini: true,
  xml: true, proto: true, graphql: true,
};
const FILE_EXTS: Record<string, true> = {
  txt: true, md: true, markdown: true, log: true, csv: true, tsv: true,
  tex: true, org: true, rst: true, adoc: true,
};

export type FormatAttachmentKind = "image" | "file" | "code";

/// 附件正文内联上限，对应 Rust 侧 `attachments::MAX_TEXT_BYTES`。
export const MAX_ATTACHMENT_TEXT_BYTES = 512 * 1024;

export function attachmentExt(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}

/// 按扩展名分类附件；音频/视频/二进制返回 null。
export function attachmentKindOf(name: string): FormatAttachmentKind | null {
  const ext = attachmentExt(name);
  if (!ext) return null;
  if (ext in IMAGE_EXTS) return "image";
  if (ext in CODE_EXTS) return "code";
  if (ext in FILE_EXTS) return "file";
  return null;
}
