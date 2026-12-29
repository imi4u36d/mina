// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// inputQueue.ts 的单元测试：node --test 直接跑（tsconfig 已 exclude *.test.ts，
// 不进 tsc 类型检查）。跑法：npm run test:web。

import { test } from "node:test";
import assert from "node:assert/strict";

import {
  clearImmediateTarget,
  clearThreadQueue,
  enqueueMessage,
  pruneQueuesForThreads,
  queuePreviewText,
  recallQueued,
  removeQueuedMessage,
  resolveTurnDoneAction,
  restoreQueuedMessage,
  setImmediateTarget,
  takeQueuedMessage,
} from "./inputQueue.ts";
import type { QueuedMessage } from "./types.ts";

function makeItem(id: string, threadId = "t1", text = id): QueuedMessage {
  return {
    id,
    threadId,
    text,
    images: [],
    files: [],
    agent: "mina",
    videoMode: false,
    personaId: null,
    voiceReplies: false,
    createdAt: 1,
  };
}

test("enqueueMessage 按线程分桶并维持 FIFO 顺序", () => {
  let queues = enqueueMessage({}, makeItem("a", "t1"));
  queues = enqueueMessage(queues, makeItem("b", "t1"));
  queues = enqueueMessage(queues, makeItem("c", "t2"));
  assert.deepEqual(
    queues.t1.map((item) => item.id),
    ["a", "b"],
  );
  assert.deepEqual(
    queues.t2.map((item) => item.id),
    ["c"],
  );
});

test("removeQueuedMessage 移除中间项并同步清理匹配的立即发送目标", () => {
  let queues = enqueueMessage({}, makeItem("a", "t1"));
  queues = enqueueMessage(queues, makeItem("b", "t1"));
  queues = enqueueMessage(queues, makeItem("c", "t1"));
  const targets = setImmediateTarget({}, "t1", "b");

  const result = removeQueuedMessage(queues, targets, "t1", "b");
  assert.equal(result.removed?.id, "b");
  assert.equal(result.index, 1);
  assert.deepEqual(
    result.queues.t1.map((item) => item.id),
    ["a", "c"],
  );
  assert.equal("t1" in result.targets, false);

  const removedA = removeQueuedMessage(result.queues, result.targets, "t1", "a");
  const removedC = removeQueuedMessage(
    removedA.queues,
    removedA.targets,
    "t1",
    "c",
  );
  assert.equal("t1" in removedC.queues, false);
});

test("resolveTurnDoneAction 处理正常完成、人工停止与立即发送竞态", () => {
  let queues = enqueueMessage({}, makeItem("a", "t1"));
  queues = enqueueMessage(queues, makeItem("b", "t1"));

  assert.deepEqual(resolveTurnDoneAction(queues, {}, "t1", false), {
    kind: "dispatch",
    itemId: "a",
    suppressStopToast: false,
  });
  assert.deepEqual(resolveTurnDoneAction(queues, {}, "t1", true), {
    kind: "none",
    suppressStopToast: false,
  });

  const targetB = setImmediateTarget({}, "t1", "b");
  assert.deepEqual(resolveTurnDoneAction(queues, targetB, "t1", true), {
    kind: "dispatch",
    itemId: "b",
    suppressStopToast: true,
  });
  assert.deepEqual(resolveTurnDoneAction(queues, targetB, "t1", false), {
    kind: "dispatch",
    itemId: "b",
    suppressStopToast: false,
  });

  const staleTarget = setImmediateTarget({}, "t1", "missing");
  assert.deepEqual(resolveTurnDoneAction(queues, staleTarget, "t1", true), {
    kind: "none",
    suppressStopToast: false,
  });
  assert.deepEqual(clearImmediateTarget(staleTarget, "t1"), {});
});

test("restoreQueuedMessage 放回原索引且不重复插入", () => {
  let queues = enqueueMessage({}, makeItem("a", "t1"));
  queues = enqueueMessage(queues, makeItem("b", "t1"));
  queues = enqueueMessage(queues, makeItem("c", "t1"));

  const taken = takeQueuedMessage(queues, {}, "t1", "b");
  assert.equal(taken.item?.id, "b");
  assert.equal(taken.index, 1);

  const restored = restoreQueuedMessage(taken.queues, taken.item!, taken.index);
  assert.deepEqual(
    restored.t1.map((item) => item.id),
    ["a", "b", "c"],
  );
  const deduped = restoreQueuedMessage(restored, taken.item!, 0);
  assert.deepEqual(
    deduped.t1.map((item) => item.id),
    ["a", "b", "c"],
  );
});

test("pruneQueuesForThreads 保留未变化引用并清理已删除会话", () => {
  let queues = enqueueMessage({}, makeItem("a", "t1"));
  queues = enqueueMessage(queues, makeItem("b", "t2"));
  const targets = setImmediateTarget({}, "t2", "b");

  const unchanged = pruneQueuesForThreads(queues, targets, new Set(["t1", "t2"]));
  assert.equal(unchanged.queues, queues);
  assert.equal(unchanged.targets, targets);

  const pruned = pruneQueuesForThreads(queues, targets, new Set(["t1"]));
  assert.deepEqual(Object.keys(pruned.queues), ["t1"]);
  assert.deepEqual(pruned.targets, {});

  const cleared = clearThreadQueue(pruned.queues, pruned.targets, "t1");
  assert.deepEqual(cleared.queues, {});
  assert.equal(cleared.targets, pruned.targets);
});

test("recallQueued 支持按 id 撤回、ArrowUp 召回队尾并暂存当前草稿", () => {
  let queues = enqueueMessage({}, makeItem("a", "t1"));
  queues = enqueueMessage(queues, makeItem("b", "t1"));

  const tail = recallQueued(queues, {}, "t1");
  assert.equal(tail.recalled?.id, "b");
  assert.deepEqual(
    tail.queues.t1.map((item) => item.id),
    ["a"],
  );

  const stash = makeItem("draft", "t1", "未发送草稿");
  const withStash = recallQueued(queues, {}, "t1", "a", stash);
  assert.equal(withStash.recalled?.id, "a");
  assert.deepEqual(
    withStash.queues.t1.map((item) => item.id),
    ["b", "draft"],
  );

  const empty = recallQueued({}, {}, "t1");
  assert.equal(empty.recalled, null);
});

test("queuePreviewText 折叠换行与多余空白", () => {
  assert.equal(queuePreviewText("  第一行\n\n  第二行\t第三列  "), "第一行 第二行 第三列");
  assert.equal(queuePreviewText("   \n  "), "");
});
