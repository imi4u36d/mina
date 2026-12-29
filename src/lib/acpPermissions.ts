// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// omp ACP 权限队列的纯逻辑：每个 `omp acp` 子进程的 JSON-RPC requestId 都从 1
// 起编号，因此 requestId 只在同一个 threadId 内唯一。队列的去重、查找与删除
// 都以 (threadId, requestId) 复合键为准；见 acpPermissions.test.ts。

import type { AcpPermissionOption, AcpPermissionRequest } from "./types";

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

/// 「完全访问」模式下自动应答用的选项：优先 allow_once（不在 omp 侧留下
/// 持久授权规则），其次退到其它 allow* 类型；没有任何 allow 选项时返回
/// null，由调用方回退为弹框人工确认。
export function pickAutoAllowOption(
  options: readonly AcpPermissionOption[],
): string | null {
  const allow = options.filter((option) => option.kind?.startsWith("allow"));
  const once = allow.find((option) => option.kind === "allow_once");
  return (once ?? allow[0])?.optionId ?? null;
}

/// 队列内某个线程的第一条待应答请求：弹窗路由只认它，不认全局队头——
/// 别的线程占着队头时不阻塞本线程弹窗。
export function firstPermissionForThread(
  queue: readonly AcpPermissionRequest[],
  threadId: string | null | undefined,
): AcpPermissionRequest | undefined {
  if (!threadId) return undefined;
  return queue.find((item) => item.threadId === threadId);
}

/// 按线程聚合待应答请求数：侧边栏会话点、筛选胶囊与收起态锚点共用。
/// 队列里没有的线程不出现在结果中。
export function countPermissionsByThread(
  queue: readonly AcpPermissionRequest[],
): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const item of queue) {
    counts[item.threadId] = (counts[item.threadId] ?? 0) + 1;
  }
  return counts;
}
