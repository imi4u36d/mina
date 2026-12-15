// Model & reasoning catalog: one source of truth for what a model can do.
// Levels follow Pi's models.md contract:
//   - non-reasoning models expose only "off"
//   - reasoning models expose off/low/medium/high by default
//   - minimal/xhigh/max are opt-in: they exist only when the model (or the
//     live RPC answer) explicitly provides them
//   - a null value in thinkingLevelMap hides that level
// The runtime answer from get_available_thinking_levels always wins, because
// it is what Pi will actually accept for the current model.

export const THINKING_LEVEL_ORDER = [
  "off",
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
  "max",
];

export const THINKING_LEVEL_META = {
  off: { label: "关闭", short: "关", detail: "直接作答，不进行额外推理" },
  minimal: { label: "极简", short: "极", detail: "最少推理，快速给出结果" },
  low: { label: "低", short: "低", detail: "轻量推理，响应更快" },
  medium: { label: "中", short: "中", detail: "平衡速度与推理质量" },
  high: { label: "高", short: "高", detail: "深度推理，适合复杂问题" },
  xhigh: { label: "超高", short: "超高", detail: "扩展推理，处理高难度任务" },
  max: { label: "最高", short: "最高", detail: "全力推理，用尽模型思考预算" },
};

export function thinkingMeta(level) {
  const key = String(level || "off").toLowerCase();
  return THINKING_LEVEL_META[key] || { label: key || "关闭", short: key || "关", detail: "" };
}

export function thinkingLevelRank(level) {
  return THINKING_LEVEL_ORDER.indexOf(String(level || "").toLowerCase());
}

/** Normalize, dedupe and order a level list, dropping unknown values. */
export function sortThinkingLevels(levels) {
  if (!Array.isArray(levels)) return [];
  const set = new Set(
    levels
      .filter((level) => typeof level === "string")
      .map((level) => level.toLowerCase())
      .filter((level) => THINKING_LEVEL_ORDER.includes(level))
  );
  return THINKING_LEVEL_ORDER.filter((level) => set.has(level));
}

/** Derive the levels a Pi model object can support from its metadata. */
export function levelsFromModel(model) {
  if (!model) return [];
  if (model.reasoning !== true) return ["off"];
  const map =
    model.thinkingLevelMap && typeof model.thinkingLevelMap === "object"
      ? model.thinkingLevelMap
      : {};
  const has = (key) => Object.prototype.hasOwnProperty.call(map, key);
  const levels = ["off", "minimal", "low", "medium", "high"].filter(
    (level) => !(has(level) && map[level] === null)
  );
  if (typeof map.xhigh === "string" && map.xhigh) levels.push("xhigh");
  if (typeof map.max === "string" && map.max) levels.push("max");
  return levels;
}

/**
 * The levels the UI should offer: prefer the runtime answer (only when it is
 * non-empty), otherwise derive them from the selected model metadata.
 */
export function resolveThinkingLevels(levels, model) {
  const fromRpc = sortThinkingLevels(levels);
  if (fromRpc.length) return fromRpc;
  return sortThinkingLevels(levelsFromModel(model));
}

/**
 * Pick the closest supported level for a desired one. Keeps user intent when
 * switching models: "max" on a 3-level model lands on its strongest level,
 * while "high" stays "high" wherever high exists.
 */
export function pickThinkingLevel(desired, levels) {
  const options = sortThinkingLevels(levels);
  if (!options.length) return "off";
  const wanted = String(desired || "").toLowerCase();
  if (options.includes(wanted)) return wanted;
  if (!wanted) return options.includes("high") ? "high" : options[options.length - 1];
  const target = thinkingLevelRank(wanted);
  if (target < 0) return options.includes("high") ? "high" : options[0];
  const preferHigher = target >= thinkingLevelRank("xhigh");
  let best = options[0];
  let bestDistance = Infinity;
  for (const option of options) {
    const distance = Math.abs(thinkingLevelRank(option) - target);
    const isBetter =
      distance < bestDistance ||
      (distance === bestDistance &&
        (preferHigher
          ? thinkingLevelRank(option) > thinkingLevelRank(best)
          : thinkingLevelRank(option) < thinkingLevelRank(best)));
    if (isBetter) {
      best = option;
      bestDistance = distance;
    }
  }
  return best;
}

/** 1_048_576 -> "1M", 128_000 -> "128K", 16_384 -> "16K". */
export function formatContextWindow(value) {
  const n = Number(value);
  if (!Number.isFinite(n) || n <= 0) return "";
  if (n >= 1_000_000) {
    const m = Math.round((n / 1_000_000) * 10) / 10;
    return `${Number.isInteger(m) ? m : m.toFixed(1)}M`;
  }
  if (n >= 1000) return `${Math.round(n / 1000)}K`;
  return String(Math.round(n));
}

export function inputModalities(model) {
  return Array.isArray(model?.input) ? model.input.map((x) => String(x).toLowerCase()) : ["text"];
}

export function supportsVision(model) {
  return inputModalities(model).includes("image");
}

/** Capability chips for one Pi model object. */
export function modelCapabilities(model) {
  if (!model) return [];
  const chips = [];
  const context = formatContextWindow(model.contextWindow);
  if (context) chips.push(`${context} 上下文`);
  const output = formatContextWindow(model.maxTokens);
  if (output) chips.push(`${output} 输出`);
  chips.push(supportsVision(model) ? "支持图片" : "仅文本");
  if (model.reasoning === true) {
    const count = levelsFromModel(model).length;
    chips.push(count > 1 ? `思考 ${count} 档` : "可调思考");
  } else {
    chips.push("不支持思考");
  }
  return chips;
}

/** "magpie::omlx/model" -> { provider: "magpie", modelId: "omlx/model" } */
export function splitModelKey(key) {
  const raw = String(key || "");
  const index = raw.indexOf("::");
  if (index < 0) return { provider: "", modelId: raw };
  return { provider: raw.slice(0, index), modelId: raw.slice(index + 2) };
}

export function modelKey(model) {
  return `${model?.provider || ""}::${model?.id || ""}`;
}

/**
 * Short, readable label for tight spaces such as the composer pill and the
 * sidebar status. Drops the " · provider" suffix, Pi provider path prefixes
 * and Hugging Face "org--repo" prefixes. Returns the original text if there
 * is nothing meaningful to trim.
 */
export function compactModelName(value) {
  const raw = String(
    value && typeof value === "object" ? value.name || value.id || "" : value || ""
  ).trim();
  if (!raw) return "";
  let text = raw;
  const keySep = text.indexOf("::");
  if (keySep >= 0) text = text.slice(keySep + 2);
  text = text.split(/\s+[·•]\s+/)[0].trim();
  const slash = text.lastIndexOf("/");
  if (slash >= 0) text = text.slice(slash + 1);
  const hf = text.lastIndexOf("--");
  if (hf >= 0) text = text.slice(hf + 2);
  text = text.trim();
  return text || raw;
}

export function hostOfUrl(url) {
  const raw = String(url || "").trim();
  if (!raw) return "";
  try {
    const parsed = new URL(raw);
    return parsed.host || raw;
  } catch {
    return raw.replace(/^https?:\/\//, "").replace(/\/.*$/, "");
  }
}

/** Group models by provider, moving the provider that owns `currentKey` first. */
export function groupModelsByProvider(items, getKey = (item) => item.id) {
  const groups = new Map();
  for (const item of Array.isArray(items) ? items : []) {
    const provider = item.provider || item.badge || "其他";
    if (!groups.has(provider)) groups.set(provider, []);
    groups.get(provider).push(item);
  }
  const list = [...groups.entries()].map(([provider, models]) => ({
    provider,
    models,
    host: models[0]?.host || "",
  }));
  if (getKey) {
    const index = list.findIndex((group) => group.models.some((m) => getKey(m) === getKey.current));
    if (index > 0) list.unshift(...list.splice(index, 1));
  }
  return list;
}

/** Does a model match every whitespace-separated search token? */
export function modelMatchesQuery(model, query) {
  const tokens = String(query || "").trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (!tokens.length) return true;
  const hay = [
    model?.name,
    model?.id,
    model?.provider,
    model?.input?.join(" "),
    supportsVision(model) ? "图片 视觉 多模态 vision image" : "仅文本 text only",
    model?.reasoning === true ? "思考 推理 reasoning" : "不支持思考",
    `${formatContextWindow(model?.contextWindow)} 上下文 context`,
    `${formatContextWindow(model?.maxTokens)} 输出 output`,
    modelCapabilities(model).join(" "),
    model?.baseUrl,
  ]
    .join(" ")
    .toLowerCase();
  return tokens.every((token) => hay.includes(token));
}
