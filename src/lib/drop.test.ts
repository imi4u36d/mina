// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// drop.ts 的单元测试：node --test 直接跑（tsconfig 已 exclude 本文件，
// 不进 tsc 类型检查）。跑法：npm run test:web。

import { test } from "node:test";
import assert from "node:assert/strict";

import { classifyDrop, takeAttachmentQuota } from "./drop.ts";

test("classifyDrop 把图片与非图片文件分开，文件优先于文字", () => {
  const png = { type: "image/png", name: "a.png" };
  const jpeg = { type: "image/jpeg", name: "c.jpg" };
  const pdf = { type: "application/pdf", name: "b.pdf" };
  const result = classifyDrop([png, pdf, jpeg], "顺带拖进来的文字");
  assert.deepEqual(result.images, [png, jpeg]);
  assert.deepEqual(result.others, [pdf]);
  assert.equal(result.text, null, "有文件时文字不参与落点");
});

test("classifyDrop 只有文字时文字才参与", () => {
  assert.equal(classifyDrop([], "hello").text, "hello");
  assert.equal(classifyDrop([], "").text, "");
});

test("takeAttachmentQuota 按剩余空位截断并报数", () => {
  const quota = takeAttachmentQuota([1, 2, 3, 4], 2, 4);
  assert.deepEqual(quota.taken, [1, 2]);
  assert.equal(quota.truncated, 2);
});

test("takeAttachmentQuota 已满时一张都不取", () => {
  const quota = takeAttachmentQuota([1, 2], 4, 4);
  assert.deepEqual(quota.taken, []);
  assert.equal(quota.truncated, 2);
});

test("takeAttachmentQuota 空位足够时全取", () => {
  const quota = takeAttachmentQuota([1, 2], 0, 4);
  assert.deepEqual(quota.taken, [1, 2]);
  assert.equal(quota.truncated, 0);
});