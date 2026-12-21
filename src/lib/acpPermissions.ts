// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// omp ACP 权限队列的纯逻辑：每个 `omp acp` 子进程的 JSON-RPC requestId 都从 1
// 起编号，因此 requestId 只在同一个 threadId 内唯一。队列的去重、查找与删除
// 都以 (threadId, requestId) 复合键为准；见 acpPermissions.test.ts。

import type { AcpPermissionRequest } from "./types";

/// 队列内定位一条权限请求用的复合键。
export function permissionKey(threadId: string, requestId: number): string {
  return `${threadId}:${requestId}`;
}

/// 追加到队尾；同一个 (threadId, requestId) 已在队列中时原样返回。
export function enqueuePermission(
  queue: readonly AcpPermissionRequest[],
  request: AcpPermissionRequest,
): AcpPermissionRequest[] {
  const key = permissionKey(request.threadId, request.requestId);
  if (queue.some((item) => permissionKey(item.threadId, item.requestId) === key)) {
    return queue as AcpPermissionRequest[];
  }
  return [...queue, request];
}

/// 去掉指定 (threadId, requestId) 的请求，保留其它线程的同号请求。
export function removePermission(
  queue: readonly AcpPermissionRequest[],
  threadId: string,
  requestId: number,
): AcpPermissionRequest[] {
  const key = permissionKey(threadId, requestId);
  return queue.filter((item) => permissionKey(item.threadId, item.requestId) !== key);
}

/// 按复合键查找权限请求；跨线程同 requestId 不命中。
export function findPermission(
  queue: readonly AcpPermissionRequest[],
  threadId: string,
  requestId: number,
): AcpPermissionRequest | undefined {
  const key = permissionKey(threadId, requestId);
  return queue.find((item) => permissionKey(item.threadId, item.requestId) === key);
}

/// 清掉某个线程的全部待应答请求（该轮结束或出错时调用）。
export function clearThreadPermissions(
  queue: readonly AcpPermissionRequest[],
  threadId: string,
): AcpPermissionRequest[] {
  return queue.filter((item) => item.threadId !== threadId);
}
