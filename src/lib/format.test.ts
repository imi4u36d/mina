// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// format.ts 的纯逻辑单元测试：node --test 直接跑。
// 跑法：npm run test:web。

import { test } from "node:test";
import assert from "node:assert/strict";

import {
  attachmentExt,
  attachmentKindOf,
  hasToolMarkupHint,
  maskToolMarkup,
} from "./formatPure.ts";

test("hasToolMarkupHint 快速探测工具标记前缀", () => {
  assert.equal(hasToolMarkupHint("普通回答没有任何工具标记"), false);
  assert.equal(hasToolMarkupHint(""), false);
  assert.equal(hasToolMarkupHint("foo <tool_call>{}</tool_call>"), true);
  assert.equal(hasToolMarkupHint("```tool\n{}\n```"), true);
  assert.equal(hasToolMarkupHint("partial <too"), true);
  assert.equal(hasToolMarkupHint("[utools:tools_result_ab"), true);
});

test("maskToolMarkup 过滤完整与未闭合工具标记，保留普通正文", () => {
  assert.equal(maskToolMarkup("hello world"), "hello world");
  assert.equal(
    maskToolMarkup("前<tool_call>{\"a\":1}</tool_call>后"),
    "前后",
  );
  assert.equal(maskToolMarkup("前<tool_call>半截"), "前");
  assert.equal(maskToolMarkup("正文```tool_call\n{}"), "正文");
  assert.equal(maskToolMarkup("正文<tool_res"), "正文");
  assert.equal(maskToolMarkup("正文<t"), "正文<t");
  assert.equal(maskToolMarkup("结果```js\ncode\n```"), "结果```js\ncode\n```");
});

test("attachmentExt 与 attachmentKindOf 正确分类扩展名", () => {
  assert.equal(attachmentExt("a/b/main.RS"), "rs");
  assert.equal(attachmentExt("noext"), "");
  assert.equal(attachmentKindOf("photo.PNG"), "image");
  assert.equal(attachmentKindOf("src/app.tsx"), "code");
  assert.equal(attachmentKindOf("notes.md"), "file");
  assert.equal(attachmentKindOf("video.mp4"), null);
  assert.equal(attachmentKindOf("audio.mp3"), null);
  assert.equal(attachmentKindOf("archive.zip"), null);
});
