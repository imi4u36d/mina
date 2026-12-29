// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// acpPermissions.ts 的单元测试：node --test 直接跑（tsconfig 已 exclude *.test.ts，
// 不进 tsc 类型检查）。跑法：npm run test:web。

import { test } from "node:test";
import assert from "node:assert/strict";

import {
  clearThreadPermissions,
  countPermissionsByThread,
  enqueuePermission,
  firstPermissionForThread,
  findPermission,
  permissionKey,
  pickAutoAllowOption,
  removePermission,
} from "./acpPermissions.ts";

function request(threadId: string, requestId: number): {
  threadId: string;
  requestId: number;
  title: string;
  options: [];
} {
  return { threadId, requestId, title: `permission ${requestId}`, options: [] };
}

test("enqueuePermission 保留不同线程的同号 requestId", () => {
  const first = request("thread-a", 3);
  const second = request("thread-b", 3);
  let queue = enqueuePermission([], first);
  queue = enqueuePermission(queue, second);
  assert.deepEqual(queue, [first, second]);
  assert.notEqual(permissionKey(first.threadId, first.requestId), permissionKey(second.threadId, second.requestId));
});

test("enqueuePermission 只对相同 (threadId, requestId) 去重", () => {
  const first = request("thread-a", 3);
  const duplicate = request("thread-a", 3);
  const queue = enqueuePermission([first], duplicate);
  assert.deepEqual(queue, [first]);
  assert.equal(queue[0], first);
});

test("removePermission 只移除命中的线程，保留另一线程同号请求", () => {
  const a = request("thread-a", 3);
  const b = request("thread-b", 3);
  const remaining = removePermission([a, b], "thread-a", 3);
  assert.deepEqual(remaining, [b]);
});

test("findPermission 按线程匹配 requestId", () => {
  const a = request("thread-a", 3);
  const b = request("thread-b", 3);
  assert.equal(findPermission([a, b], "thread-b", 3), b);
  assert.equal(findPermission([a, b], "thread-c", 3), undefined);
});

test("clearThreadPermissions 只清掉指定线程的请求", () => {
  const queue = [
    request("thread-a", 1),
    request("thread-b", 3),
    request("thread-a", 4),
  ];
  assert.deepEqual(clearThreadPermissions(queue, "thread-a"), [queue[1]]);
});

test("pickAutoAllowOption 优先 allow_once，其次退回其它 allow 类型", () => {
  assert.equal(
    pickAutoAllowOption([
      { optionId: "always", name: "Always allow", kind: "allow_always" },
      { optionId: "once", name: "Allow once", kind: "allow_once" },
      { optionId: "no", name: "Reject", kind: "reject_once" },
    ]),
    "once",
  );
  assert.equal(
    pickAutoAllowOption([
      { optionId: "always", name: "Always allow", kind: "allow_always" },
      { optionId: "no", name: "Reject", kind: "reject_once" },
    ]),
    "always",
  );
});

test("pickAutoAllowOption 没有 allow 选项时返回 null", () => {
  assert.equal(
    pickAutoAllowOption([{ optionId: "no", name: "Reject", kind: "reject_once" }]),
    null,
  );
  assert.equal(pickAutoAllowOption([]), null);
});

test("firstPermissionForThread 取线程内第一条而非全局队头", () => {
  const a1 = request("thread-a", 1);
  const b1 = request("thread-b", 2);
  const a2 = request("thread-a", 3);
  assert.equal(firstPermissionForThread([b1, a1, a2], "thread-a"), a1);
  assert.equal(firstPermissionForThread([b1], "thread-a"), undefined);
  assert.equal(firstPermissionForThread([a1], null), undefined);
});

test("countPermissionsByThread 按线程聚合请求数", () => {
  const queue = [
    request("thread-a", 1),
    request("thread-b", 2),
    request("thread-a", 3),
  ];
  assert.deepEqual(countPermissionsByThread(queue), {
    "thread-a": 2,
    "thread-b": 1,
  });
  assert.deepEqual(countPermissionsByThread([]), {});
});
