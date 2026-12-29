// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

// 输入排队纯逻辑：按 threadId 分桶维护 FIFO 队列与「立即发送」目标，
// 保证并发回合结算、后台自动出队、撤回编辑与线程清理都没有副作用耦合。

import type { QueuedMessage } from "./types";

export type QueuedMessageMap = Record<string, QueuedMessage[]>;
export type ImmediateTargetMap = Record<string, string>;

export type TurnDoneAction =
  | { kind: "dispatch"; itemId: string; suppressStopToast: boolean }
  | { kind: "none"; suppressStopToast: false };

function withoutKey<T>(map: Record<string, T>, key: string): Record<string, T> {
  if (!(key in map)) return map;
  const next = { ...map };
  delete next[key];
  return next;
}

/// 追加到对应会话的队尾。
export function enqueueMessage(
  queues: QueuedMessageMap,
  item: QueuedMessage,
): QueuedMessageMap {
  const list = queues[item.threadId] ?? [];
  return {
    ...queues,
    [item.threadId]: [...list, item],
  };
}

/// 按 id 移出队列；若该项恰好是「立即发送」目标，同步清除目标标记。
export function removeQueuedMessage(
  queues: QueuedMessageMap,
  targets: ImmediateTargetMap,
  threadId: string,
  itemId: string,
): {
  queues: QueuedMessageMap;
  targets: ImmediateTargetMap;
  removed: QueuedMessage | null;
  index: number;
} {
  const list = queues[threadId];
  if (!list || list.length === 0) {
    return { queues, targets, removed: null, index: -1 };
  }
  const index = list.findIndex((item) => item.id === itemId);
  if (index < 0) {
    return { queues, targets, removed: null, index: -1 };
  }
  const removed = list[index];
  const rest = list.slice(0, index).concat(list.slice(index + 1));
  const nextQueues =
    rest.length > 0
      ? { ...queues, [threadId]: rest }
      : withoutKey(queues, threadId);
  const nextTargets =
    targets[threadId] === itemId ? withoutKey(targets, threadId) : targets;
  return { queues: nextQueues, targets: nextTargets, removed, index };
}

/// 取出指定项（缺省取队首）。与 removeQueuedMessage 同构，语义上用于即将派发。
export function takeQueuedMessage(
  queues: QueuedMessageMap,
  targets: ImmediateTargetMap,
  threadId: string,
  itemId?: string,
): {
  queues: QueuedMessageMap;
  targets: ImmediateTargetMap;
  item: QueuedMessage | null;
  index: number;
} {
  const list = queues[threadId];
  if (!list || list.length === 0) {
    return { queues, targets, item: null, index: -1 };
  }
  const targetId = itemId ?? list[0].id;
  const result = removeQueuedMessage(queues, targets, threadId, targetId);
  return {
    queues: result.queues,
    targets: result.targets,
    item: result.removed,
    index: result.index,
  };
}

/// 派发失败时把消息放回原位（按 id 去重，避免重复入队）。
export function restoreQueuedMessage(
  queues: QueuedMessageMap,
  item: QueuedMessage,
  index = 0,
): QueuedMessageMap {
  const list = queues[item.threadId] ?? [];
  if (list.some((existing) => existing.id === item.id)) {
    return queues;
  }
  const clamped = Math.max(0, Math.min(index, list.length));
  const next = list.slice();
  next.splice(clamped, 0, item);
  return {
    ...queues,
    [item.threadId]: next,
  };
}

/// 清空某个会话的全部排队消息与立即发送标记；本来为空时保留原引用。
export function clearThreadQueue(
  queues: QueuedMessageMap,
  targets: ImmediateTargetMap,
  threadId: string,
): { queues: QueuedMessageMap; targets: ImmediateTargetMap } {
  return {
    queues: withoutKey(queues, threadId),
    targets: withoutKey(targets, threadId),
  };
}

/// 删除已不存在会话的队列与目标标记；无变更时保留原引用避免多余重渲染。
export function pruneQueuesForThreads(
  queues: QueuedMessageMap,
  targets: ImmediateTargetMap,
  validThreadIds: ReadonlySet<string>,
): { queues: QueuedMessageMap; targets: ImmediateTargetMap } {
  let nextQueues = queues;
  for (const threadId of Object.keys(queues)) {
    if (!validThreadIds.has(threadId)) {
      if (nextQueues === queues) nextQueues = { ...queues };
      delete nextQueues[threadId];
    }
  }
  let nextTargets = targets;
  for (const threadId of Object.keys(targets)) {
    if (!validThreadIds.has(threadId)) {
      if (nextTargets === targets) nextTargets = { ...targets };
      delete nextTargets[threadId];
    }
  }
  return { queues: nextQueues, targets: nextTargets };
}

export function setImmediateTarget(
  targets: ImmediateTargetMap,
  threadId: string,
  itemId: string,
): ImmediateTargetMap {
  if (targets[threadId] === itemId) return targets;
  return { ...targets, [threadId]: itemId };
}

export function clearImmediateTarget(
  targets: ImmediateTargetMap,
  threadId: string,
): ImmediateTargetMap {
  return withoutKey(targets, threadId);
}

/// 一轮结束时决定是否自动出队：
/// 1. 有「立即发送」目标且该项仍在队列中 → 无论本轮是否被取消都优先发出该项；
///    若是主动中断让位，压制「已停止生成」提示以免打扰。
/// 2. 正常结束且队列非空 → 发出队首。
/// 3. 人工停止或无待发消息 → 保持队列暂停，等用户操作。
export function resolveTurnDoneAction(
  queues: QueuedMessageMap,
  targets: ImmediateTargetMap,
  threadId: string,
  interrupted: boolean,
): TurnDoneAction {
  const list = queues[threadId] ?? [];
  const targetId = targets[threadId];
  if (targetId && list.some((item) => item.id === targetId)) {
    return {
      kind: "dispatch",
      itemId: targetId,
      suppressStopToast: interrupted,
    };
  }
  if (!interrupted && list.length > 0) {
    return {
      kind: "dispatch",
      itemId: list[0].id,
      suppressStopToast: false,
    };
  }
  return { kind: "none", suppressStopToast: false };
}

/// 撤回一条排队消息放回输入框编辑：未传 itemId 时取队尾（供方向键上召回）；
/// 若输入框当前已有未发送内容，stashItem 会顺手入队尾以免丢失草稿。
export function recallQueued(
  queues: QueuedMessageMap,
  targets: ImmediateTargetMap,
  threadId: string,
  itemId?: string,
  stashItem?: QueuedMessage | null,
): {
  queues: QueuedMessageMap;
  targets: ImmediateTargetMap;
  recalled: QueuedMessage | null;
} {
  const list = queues[threadId];
  if (!list || list.length === 0) {
    return { queues, targets, recalled: null };
  }
  const resolvedId = itemId ?? list[list.length - 1].id;
  const taken = takeQueuedMessage(queues, targets, threadId, resolvedId);
  if (!taken.item) {
    return { queues, targets, recalled: null };
  }
  const nextQueues = stashItem
    ? enqueueMessage(taken.queues, stashItem)
    : taken.queues;
  return {
    queues: nextQueues,
    targets: taken.targets,
    recalled: taken.item,
  };
}

/// 单行预览：把换行与连续空白折成单个空格。
export function queuePreviewText(text: string): string {
  return text.replace(/\s+/g, " ").trim();
}
