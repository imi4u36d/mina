import test from "node:test";
import assert from "node:assert/strict";
import {
  levelsFromModel,
  resolveThinkingLevels,
  pickThinkingLevel,
  formatContextWindow,
  modelCapabilities,
  modelMatchesQuery,
  groupModelsByProvider,
  compactModelName,
} from "../src/model-catalog.js";

const deepseek = {
  provider: "magpie",
  id: "open-code/deepseek",
  name: "DeepSeek V4 Flash",
  baseUrl: "http://127.0.0.1:3425/v1",
  reasoning: true,
  input: ["text", "image"],
  contextWindow: 1048576,
  maxTokens: 65536,
  thinkingLevelMap: { off: "none", minimal: null, low: "low", medium: null, high: "high", max: "max" },
};

test("thinking levels follow Pi's model metadata contract", () => {
  assert.deepEqual(levelsFromModel(deepseek), ["off", "low", "high", "max"]);
  assert.deepEqual(levelsFromModel({ reasoning: true }), ["off", "minimal", "low", "medium", "high"]);
  assert.deepEqual(levelsFromModel({ reasoning: false }), ["off"]);
  assert.deepEqual(levelsFromModel(null), []);
});

test("runtime levels override metadata and are sorted", () => {
  assert.deepEqual(resolveThinkingLevels(["max", "off", "high", "low"], deepseek), ["off", "low", "high", "max"]);
  assert.deepEqual(resolveThinkingLevels([], { reasoning: true, thinkingLevelMap: { high: "h", xhigh: "xh" } }), ["off", "minimal", "low", "medium", "high", "xhigh"]);
});

test("switching models keeps the closest available thinking level", () => {
  assert.equal(pickThinkingLevel("max", ["off", "low", "high"]), "high");
  assert.equal(pickThinkingLevel("high", ["off", "low", "high", "max"]), "high");
  assert.equal(pickThinkingLevel("off", ["off", "low", "high"]), "off");
  assert.equal(pickThinkingLevel("max", ["off"]), "off");
});

test("capability chips expose context, output, vision and thinking", () => {
  assert.equal(formatContextWindow(1048576), "1M");
  assert.equal(formatContextWindow(128000), "128K");
  assert.deepEqual(modelCapabilities(deepseek), ["1M 上下文", "66K 输出", "支持图片", "思考 4 档"]);
  assert.deepEqual(modelCapabilities({ reasoning: false, input: ["text"], contextWindow: 128000 }), ["128K 上下文", "仅文本", "不支持思考"]);
});

test("search understands Chinese capability words and provider names", () => {
  assert.ok(modelMatchesQuery(deepseek, "图片"));
  assert.ok(modelMatchesQuery(deepseek, "思考"));
  assert.ok(modelMatchesQuery(deepseek, "1M 上下文"));
  assert.ok(modelMatchesQuery(deepseek, "magpie"));
  assert.ok(modelMatchesQuery(deepseek, "图片 思考"));
  assert.equal(modelMatchesQuery(deepseek, "视频"), false);
  assert.equal(modelMatchesQuery({ name: "text only", provider: "x", reasoning: false, input: ["text"] }, "图片"), false);
});

test("current provider is grouped first without losing models", () => {
  const a = { id: "a", provider: "p1" };
  const b = { id: "b", provider: "p2" };
  const groups = groupModelsByProvider([a, b], Object.assign((item) => item.id, { current: "b" }));
  assert.deepEqual(groups.map((g) => g.provider), ["p2", "p1"]);
  assert.equal(groups.reduce((n, g) => n + g.models.length, 0), 2);
});

test("compact model labels stay readable in tight spaces", () => {
  assert.equal(
    compactModelName("mlx-community--Qwen4-35B-A3B-oQ6e-mtp · oMLX"),
    "Qwen4-35B-A3B-oQ6e-mtp"
  );
  assert.equal(compactModelName("Splash-Qwen4-35-4-IQ3S · mimi"), "Splash-Qwen4-35-4-IQ3S");
  assert.equal(compactModelName("magpie::omlx/Qwen4"), "Qwen4");
  assert.equal(compactModelName("均匀分担"), "均匀分担");
  assert.equal(compactModelName(""), "");
});
