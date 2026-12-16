// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import i18n from "../i18n";
/// 模型家族：从仓库 id、引擎给出的提示和标签里认出来的权重来源。
///
/// 关键词和识别顺序与 native 的 ModelFamily 保持一致，
/// 模型库、模型广场和原生版才会把同一个仓库显示成同一个家族。
export type ModelFamilyId =
  | "qwen"
  | "mimo"
  | "deepseek"
  | "llama"
  | "mistral"
  | "gemma"
  | "phi"
  | "gpt"
  | "nemotron"
  | "granite"
  | "glm"
  | "kimi"
  | "flux"
  | "liquid"
  | "minimax"
  | "other";

export interface ModelFamily {
  id: ModelFamilyId;
  name: string;
  /// index.css 里按浅色 / 夜间分别定义的家族色。
  colorVar: string;
}

const families: Record<ModelFamilyId, ModelFamily> = {
  qwen: { id: "qwen", name: "Qwen", colorVar: "--family-qwen" },
  mimo: { id: "mimo", name: "Xiaomi MiMo", colorVar: "--family-mimo" },
  deepseek: { id: "deepseek", name: "DeepSeek", colorVar: "--family-deepseek" },
  llama: { id: "llama", name: "Llama", colorVar: "--family-llama" },
  mistral: { id: "mistral", name: "Mistral", colorVar: "--family-mistral" },
  gemma: { id: "gemma", name: "Gemma", colorVar: "--family-gemma" },
  phi: { id: "phi", name: "Phi", colorVar: "--family-phi" },
  gpt: { id: "gpt", name: "GPT", colorVar: "--family-gpt" },
  nemotron: { id: "nemotron", name: "Nemotron", colorVar: "--family-nemotron" },
  granite: { id: "granite", name: "Granite", colorVar: "--family-granite" },
  glm: { id: "glm", name: "GLM", colorVar: "--family-glm" },
  kimi: { id: "kimi", name: "Kimi", colorVar: "--family-kimi" },
  flux: { id: "flux", name: "FLUX", colorVar: "--family-flux" },
  liquid: { id: "liquid", name: "Liquid", colorVar: "--family-liquid" },
  minimax: { id: "minimax", name: "MiniMax", colorVar: "--family-minimax" },
  other: { id: "other", get name() { return i18n.t("app.familyOther"); }, colorVar: "--family-other" },
};

/// 精确品牌词先于泛化词：`MiMo-V2.6-Qwen-9B` 属于小米，不应落到 Qwen。
const detectionOrder: ModelFamilyId[] = [
  "mimo",
  "qwen",
  "deepseek",
  "llama",
  "mistral",
  "gemma",
  "phi",
  "gpt",
  "nemotron",
  "granite",
  "glm",
  "kimi",
  "flux",
  "liquid",
  "minimax",
];

const keywords: Record<ModelFamilyId, string[]> = {
  qwen: ["qwen"],
  mimo: ["mimo"],
  deepseek: ["deepseek"],
  llama: ["llama", "meta-llama"],
  mistral: ["mistral", "mixtral", "devstral"],
  gemma: ["gemma"],
  phi: ["microsoft/phi", "phi-"],
  gpt: ["gpt-oss", "openai/gpt", "gpt4", "chatgpt"],
  nemotron: ["nemotron"],
  granite: ["granite"],
  glm: ["glm", "chatglm"],
  kimi: ["kimi", "moonshot"],
  flux: ["flux"],
  liquid: ["liquidai", "lfm"],
  minimax: ["minimax"],
  other: [],
};

/// 按 id 优先、提示词和标签最后兜底的顺序识别家族。
export function resolveFamily(
  id: string,
  hint?: string | null,
  tags?: readonly string[] | null,
): ModelFamily {
  const haystack = [id, hint ?? "", ...(tags ?? [])].join(" ").toLowerCase();
  for (const family of detectionOrder) {
    if (keywords[family].some((keyword) => haystack.includes(keyword))) {
      return families[family];
    }
  }
  return families.other;
}
