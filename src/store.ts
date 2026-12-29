// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { create } from "zustand";
import { toast as midouToast, type Tone } from "midou-ui";

import { api, errorMessage, on, type FullscreenMode } from "./lib/api";
import {
  clearThreadPermissions,
  enqueuePermission,
  findPermission,
  pickAutoAllowOption,
  removePermission,
} from "./lib/acpPermissions";
import {
  IMAGE_SLOT_SUFFIX,
  isImageModel,
  isSpeechModel,
} from "./lib/capabilities";
import {
  clearImmediateTarget,
  clearThreadQueue,
  enqueueMessage as enqueueQueuedItem,
  pruneQueuesForThreads,
  recallQueued,
  removeQueuedMessage as removeQueuedItem,
  resolveTurnDoneAction,
  restoreQueuedMessage,
  setImmediateTarget,
  takeQueuedMessage,
  type ImmediateTargetMap,
  type QueuedMessageMap,
} from "./lib/inputQueue";
import { copyText, hasToolMarkupHint, shortModel } from "./lib/format";
import i18n from "./i18n";
import type {
  AcpPermissionRequest,
  AdultFlag,
  AppSnapshot,
  ChatMessage,
  ChatSnapshot,
  ChatThread,
  DownloadTask,
  EngineThroughput,
  EngineView,
  LogLine,
  MetricsSnapshot,
  OmpModelCatalog,
  PageId,
  Persona,
  ProviderDefaults,
  ProviderView,
  QueuedMessage,
  RuntimeView,
  Settings,
  ToolActivity,
  ToolCall,
  UserAttachment,
  VoicePreset,
  Workspace,
} from "./lib/types";

export interface StreamState {
  threadId: string;
  turnId: string;
  content: string;
  reasoning: string;
  toolCalls: ToolCall[];
  tools: ToolActivity[];
  /// Voice segments synthesized while the answer is still streaming. They are
  /// appended in speaking order and play back to back through the native
  /// player; `chat://done` carries the same list on the message.
  speech: { path: string; note: string | null }[];
  kind: "chat" | "video";
  /// 产生这一轮的引擎标识；omp 会话为 "omp"，决定停止走 ACP 取消还是模型提供商。
  engine: string;
  startedAt: number;
  firstTokenAt: number | null;
  /// Incremental flag maintained on delta arrival so streaming messages without
  /// tool wire markup skip full-text regex masking on every frame.
  hasToolHint: boolean;
}

export interface StabilizedRate {
  value: number | null;
  isLive: boolean;
  isHolding: boolean;
}

function emaStep(previous: number | null, next: number, alpha = 0.35): number {
  if (!Number.isFinite(next) || next <= 0) return 0;
  if (previous === null || !Number.isFinite(previous) || previous <= 0) {
    return next;
  }
  const ratio = next / previous;
  if (ratio > 2.5 || ratio < 0.4) return next;
  return previous * (1 - alpha) + next * alpha;
}

/// 通知类型：与 midou-ui toast 队列的 tone 一一对应（见 TOAST_TONES）。
type ToastKind = "info" | "success" | "warning" | "error";

interface Payloads {
  "engine://status": { engineId: string; runtime: RuntimeView };
  "log://line": LogLine;
  "logs://cleared": { source: string | null };
  "chat://start": {
    threadId: string;
    turnId: string;
    workspaceId?: string | null;
    personaId?: string | null;
    voiceReplies?: boolean;
    title?: string;
    user: ChatMessage;
    assistant: ChatMessage;
    engine: string;
    model: string;
    kind?: "chat" | "video";
  };
  "chat://delta": {
    threadId: string;
    turnId: string;
    content: string;
    reasoning: string;
    toolCalls: ToolCall[];
  };
  "chat://done": {
    threadId: string;
    turnId: string;
    message: ChatMessage;
    interrupted: boolean;
    duration: number;
  };
  "chat://error": {
    threadId: string;
    turnId: string;
    message: string;
    assistant: ChatMessage;
  };
  "chat://phase": { threadId: string; turnId: string; phase: string };
  "chat://thread-title": { threadId: string; title: string };
  "chat://threads": ChatSnapshot;
  /// omp ACP 会话的工具调用权限请求，前端以模态框逐个应答。
  "acp://permission": AcpPermissionRequest;
  /// 后端标记表变更（视觉模型检查命中、删除产物）推送的全表。
  "adult://flags": Record<string, AdultFlag>;
  "chat://speech": {
    threadId: string;
    turnId: string;
    index: number;
    path: string;
    note: string | null;
    text: string;
  };
  "speech://state": { path: string; playing: boolean };
  "chat://tool": {
    threadId: string;
    turnId: string;
    call: ToolCall;
    status: "running" | "done";
    result?: string;
  };
  "download://progress": DownloadTask;
  "settings://changed": Settings;
  "models://changed": { engine: string; model?: string };
  "workspaces://changed": Workspace[];
  "engine://active": { engineId: string };
  "tray://copy-gateway": string;
  "metrics://live": { liveTps: number; active: number };
  "personas://changed": Persona[];
  "voices://changed": VoicePreset[];
  "providers://changed": {
    providers: ProviderView[];
    providerEngines: EngineView[];
    providerDefaults: ProviderDefaults;
  };
}

interface AppStore {
  snapshot: AppSnapshot | null;
  /// 成人内容（18+）标记表：产物路径 → 打标时间。启动取一次，
  /// 之后由 adult://flags 事件保持更新；资源目录据此渲染徽标与遮罩。
  adultFlags: Record<string, AdultFlag>;
  /// 实时日志单独存放：逐行替换 snapshot 会让所有订阅者跟着重渲染。
  logs: LogLine[];
  page: PageId;
  loading: boolean;
  fatal: string | null;
  selectedEngine: string | null;
  selectedModel: string | null;
  switchingModel: { engineId: string; model: string } | null;
  /// 实时解码速度。null 表示这个引擎还没有出过 token（读数显示 0.0），
  /// 不是「速度掉到零」——请求结束后它保持在上一个数值，见下方 metrics://live。
  liveDecodeTps: number | null;
  /// 引擎实时吞吐的探测结果：store 每秒轮询一次 engineThroughput，概览大卡
  /// 与顶栏共用这一份；引擎空闲或停止时为 null。
  engineThroughput: EngineThroughput | null;
  /// 解码速率的稳定读数（EMA 平滑 + 断流保持）。顶栏与概览解码大卡都渲染
  /// 它，两处的数字与更新节奏始终一致。
  liveDecodeRate: StabilizedRate;
  streaming: Record<string, StreamState>;
  queuedMessages: QueuedMessageMap;
  immediateQueueTarget: ImmediateTargetMap;
  chatPhase: { threadId: string; turnId: string; phase: string } | null;
  /// 当前由后端原生播放器播放的语音文件；null 表示没有在播。
  speechPlayback: { path: string; playing: boolean } | null;
  /// 待应答的 omp 权限请求，按到达顺序排队；一次只展示第一条。
  acpPermissions: AcpPermissionRequest[];
  /// omp 自身配置暴露的模型目录；进入 code 模式时按需读取一次。
  ompModels: OmpModelCatalog | null;
  ompModelsLoading: boolean;
  ompModelsError: string | null;
  fullscreenMode: FullscreenMode;
  activeWorkspaceId: string | null;
  composerDraft: string;
  logsPaused: boolean;
  settingsSection: string;
  commandPaletteOpen: boolean;
  sidebarOpen: boolean;
  setSidebarOpen: (open: boolean) => void;
  init: () => Promise<void>;
  refresh: () => Promise<void>;
  setPage: (page: PageId) => void;
  setSettingsSection: (section: string) => void;
  /// 打开设置页并切到指定分区（引擎、模型、画廊、日志等）。
  openSettingsSection: (section: string) => void;
  selectEngine: (engine: string, model?: string | null) => void;
  selectModel: (model: string) => void;
  switchModel: (engineId: string, model: string) => Promise<void>;
  loadOmpModels: () => Promise<void>;
  /// 切换 omp 会话模型：有常驻 omp 进程时后端立即应用并记住到线程。
  switchOmpModel: (threadId: string, model: string) => Promise<void>;
  setFullscreenMode: (mode: FullscreenMode) => void;
  updateSettings: (patch: Partial<Settings>) => Promise<boolean>;
  send: (
    text: string,
    images?: string[],
    personaId?: string | null,
    voiceReplies?: boolean,
    files?: UserAttachment[],
    threadId?: string | null,
  ) => Promise<boolean>;
  /// omp 编码会话发送：workspaceId 决定 omp 进程的工作目录；images/files 为附件。
  sendAcp: (
    text: string,
    images?: string[],
    files?: UserAttachment[],
    threadId?: string | null,
  ) => Promise<boolean>;
  respondPermission: (
    threadId: string,
    requestId: number,
    optionId: string | null,
  ) => Promise<void>;
  generateVideo: (
    prompt: string,
    images?: string[],
    threadId?: string | null,
  ) => Promise<boolean>;
  stop: (
    turnId: string,
    options?: { keepImmediateTarget?: boolean },
  ) => Promise<boolean>;
  enqueueMessage: (draft: Omit<QueuedMessage, "id" | "createdAt">) => QueuedMessage;
  removeQueuedMessage: (threadId: string, itemId: string) => void;
  clearQueuedMessages: (threadId: string) => void;
  recallQueuedMessage: (
    threadId: string,
    itemId?: string,
    stash?: Omit<QueuedMessage, "id" | "createdAt"> | null,
  ) => QueuedMessage | null;
  sendQueuedNow: (threadId: string, itemId: string) => Promise<void>;
  toast: (kind: ToastKind, message: string) => void;
  setComposerDraft: (draft: string) => void;
  setLogsPaused: (paused: boolean) => void;
  setCommandPaletteOpen: (open: boolean) => void;
  applyChat: (chat: ChatSnapshot) => void;
  startNewChat: (workspaceId?: string | null, agent?: "mina" | "omp") => Promise<boolean>;
  selectPageForThread: (threadId: string) => Promise<boolean>;
  /// 对话引擎视图：Mina / code 会话完全独立，切换只换会话列表与输入框引擎。
  chatMode: "mina" | "omp";
  setChatMode: (mode: "mina" | "omp") => void;
  switchChatMode: (mode: "mina" | "omp") => Promise<void>;
}

let initialized = false;
let switchGeneration = 0;
const drainingThreads = new Set<string>();
let queuedIdSeq = 0;

function nextQueuedId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  queuedIdSeq += 1;
  return `queued-${Date.now()}-${queuedIdSeq}`;
}

async function dispatchQueuedItem(
  threadId: string,
  itemId: string,
): Promise<void> {
  if (drainingThreads.has(threadId)) return;
  const state = useApp.getState();
  const threadExists =
    state.snapshot?.chat.threads.some((thread) => thread.id === threadId) ??
    false;
  if (!threadExists) {
    const cleared = clearThreadQueue(
      state.queuedMessages,
      state.immediateQueueTarget,
      threadId,
    );
    if (
      cleared.queues !== state.queuedMessages ||
      cleared.targets !== state.immediateQueueTarget
    ) {
      useApp.setState({
        queuedMessages: cleared.queues,
        immediateQueueTarget: cleared.targets,
      });
    }
    return;
  }
  const isStreaming = Object.values(state.streaming).some(
    (stream) => stream.threadId === threadId,
  );
  if (isStreaming) return;
  const taken = takeQueuedMessage(
    state.queuedMessages,
    state.immediateQueueTarget,
    threadId,
    itemId,
  );
  if (!taken.item) return;

  drainingThreads.add(threadId);
  useApp.setState({
    queuedMessages: taken.queues,
    immediateQueueTarget: taken.targets,
  });

  const item = taken.item;
  let ok = false;
  try {
    const fileAttachments: UserAttachment[] = item.files.map((file) => ({
      path: file.path,
      name: file.name,
    }));
    if (item.agent === "omp") {
      ok = await useApp
        .getState()
        .sendAcp(item.text, item.images, fileAttachments, threadId);
    } else if (item.videoMode) {
      ok = await useApp
        .getState()
        .generateVideo(item.text, item.images, threadId);
    } else {
      ok = await useApp
        .getState()
        .send(
          item.text,
          item.images,
          item.personaId,
          item.voiceReplies,
          fileAttachments,
          threadId,
        );
    }
  } finally {
    drainingThreads.delete(threadId);
  }

  if (!ok) {
    const latest = useApp.getState();
    if (
      latest.snapshot?.chat.threads.some((thread) => thread.id === threadId)
    ) {
      useApp.setState({
        queuedMessages: restoreQueuedMessage(
          latest.queuedMessages,
          item,
          taken.index,
        ),
      });
    }
  }
}

/// 日志和下载进度都是高频事件。逐条 set 会让顶栏和当前页面按事件频率
/// 重渲染，所以先攒起来，再以 ~10fps 合并写入；日志只碰独立的 logs 字段。
const LOG_LIMIT = 2500;
const LOG_FLUSH_MS = 90;
const DOWNLOAD_FLUSH_MS = 140;

/// 解码速率的共享管线：store 每秒轮询一次引擎吞吐，做 EMA 平滑与断流保持，
/// 概览解码大卡与顶栏读数都渲染同一份 `liveDecodeRate`。两处曾经各读各的
/// 源、各平滑各的，数字对不上；现在只剩这一份。
const DECODE_TICK_MS = 1000;
const DECODE_HOLD_MS = 1200;
let decodeTickTimer: number | null = null;
let decodeTickInFlight = false;
let decodeEma: number | null = null;
let decodeLastLiveAt = 0;
let decodeHoldTimer: number | null = null;
let decodeResetKey = "";

const TOAST_DURATIONS: Record<ToastKind, number> = {
  success: 2800,
  info: 3600,
  warning: 4800,
  error: 6800,
};

/// toast kind → midou-ui 语义 tone。
const TOAST_TONES: Record<ToastKind, Tone> = {
  info: "info",
  success: "good",
  warning: "warn",
  error: "bad",
};

let pendingLogs: LogLine[] = [];
let logFlushTimer: number | null = null;
let pendingDownloads = new Map<string, DownloadTask>();
let downloadFlushTimer: number | null = null;
let refreshTimer: number | null = null;
let lastPageTimer: number | null = null;
// 设置保存的代际与在途计数：取色板拖拽时 change 每帧都发（Safari 尤其如此），
// 会产生一串并发保存；迟到的旧响应与旧事件不得盖掉用户刚做的选择。
let settingsGeneration = 0;
let settingsInflight = 0;

interface PendingDelta {
  content: string;
  reasoning: string;
  toolCalls: ToolCall[];
  firstTokenAt: number | null;
}

const pendingDeltas = new Map<string, PendingDelta>();
let deltaFlushHandle: { kind: "raf" | "timeout"; id: number } | null = null;

function cancelDeltaFlush() {
  if (!deltaFlushHandle) return;
  if (deltaFlushHandle.kind === "raf") {
    window.cancelAnimationFrame(deltaFlushHandle.id);
  } else {
    window.clearTimeout(deltaFlushHandle.id);
  }
  deltaFlushHandle = null;
}

function flushPendingDeltas() {
  deltaFlushHandle = null;
  if (!pendingDeltas.size) return;
  const entries = [...pendingDeltas.entries()];
  pendingDeltas.clear();

  const { streaming } = useApp.getState();
  let nextStreaming: Record<string, StreamState> | null = null;
  for (const [turnId, delta] of entries) {
    const current = (nextStreaming ?? streaming)[turnId];
    if (!current) continue;
    const hasToolHint =
      current.hasToolHint ||
      (delta.content.length > 0 &&
        hasToolMarkupHint(current.content.slice(-24) + delta.content));
    nextStreaming ??= { ...streaming };
    nextStreaming[turnId] = {
      ...current,
      content: delta.content ? current.content + delta.content : current.content,
      reasoning: delta.reasoning ? current.reasoning + delta.reasoning : current.reasoning,
      toolCalls: delta.toolCalls.length ? delta.toolCalls : current.toolCalls,
      firstTokenAt: current.firstTokenAt ?? delta.firstTokenAt,
      hasToolHint,
    };
  }
  if (nextStreaming) {
    useApp.setState({ streaming: nextStreaming });
  }
}

function scheduleDeltaFlush() {
  if (deltaFlushHandle !== null) return;
  if (typeof document !== "undefined" && document.hidden) {
    deltaFlushHandle = {
      kind: "timeout",
      id: window.setTimeout(flushPendingDeltas, 16),
    };
  } else {
    deltaFlushHandle = {
      kind: "raf",
      id: window.requestAnimationFrame(flushPendingDeltas),
    };
  }
}

function clearPendingDelta(turnId: string) {
  pendingDeltas.delete(turnId);
  if (!pendingDeltas.size) cancelDeltaFlush();
}

/// Turn ids already terminal on the backend, seen via `chat://done` /
/// `chat://error`. A send receipt can resolve after an instantly failed turn
/// (disabled provider, rejected model) has ended: the optimistic streaming
/// entry added from the receipt would then outlive the turn, sticking the
/// bubble on 工作中 with 停止 and model switching blocked forever. Bounded
/// FIFO — only receipts racing a just-ended turn ever consult it.
const FINISHED_TURNS_LIMIT = 256;
const finishedTurns = new Set<string>();

function markTurnFinished(turnId: string) {
  if (finishedTurns.size >= FINISHED_TURNS_LIMIT) {
    const oldest = finishedTurns.values().next().value;
    if (oldest !== undefined) finishedTurns.delete(oldest);
  }
  finishedTurns.add(turnId);
}

function flushLogs() {
  logFlushTimer = null;
  if (!pendingLogs.length) return;
  const appended = pendingLogs;
  pendingLogs = [];
  const current = useApp.getState().logs;
  // bootstrap 已经在 snapshot 里带了启动前的日志；按 seq 去掉重叠的一小段。
  const lastSeq = current.length ? current[current.length - 1].seq : -1;
  const fresh = appended.filter((line) => line.seq > lastSeq);
  if (!fresh.length) return;
  const logs = current.concat(fresh);
  if (logs.length > LOG_LIMIT) logs.splice(0, logs.length - LOG_LIMIT);
  useApp.setState({ logs });
}

function flushDownloads() {
  downloadFlushTimer = null;
  if (!pendingDownloads.size) return;
  const tasks = [...pendingDownloads.values()];
  pendingDownloads.clear();
  const state = useApp.getState();
  const snapshot = state.snapshot;
  if (!snapshot) return;
  let downloads = snapshot.downloads;
  for (const task of tasks) {
    downloads = downloads.some((row) => row.id === task.id)
      ? downloads.map((row) => (row.id === task.id ? task : row))
      : [task, ...downloads];
  }
  useApp.setState({ snapshot: { ...snapshot, downloads } });
  for (const task of tasks) {
    if (task.state === "done") {
      state.toast("success", i18n.t("app.downloadDone", { repo: task.repo }));
      scheduleRefresh(500);
    } else if (task.state === "failed") {
      state.toast("error", task.error ?? i18n.t("app.downloadFailed", { repo: task.repo }));
    }
  }
}

function queueDownload(task: DownloadTask) {
  pendingDownloads.set(task.id, task);
  if (task.state === "downloading") {
    if (downloadFlushTimer === null) {
      downloadFlushTimer = window.setTimeout(flushDownloads, DOWNLOAD_FLUSH_MS);
    }
    return;
  }
  // 暂停、完成、失败这类状态变化立即生效，进度分块才合并。
  if (downloadFlushTimer !== null) {
    window.clearTimeout(downloadFlushTimer);
    downloadFlushTimer = null;
  }
  flushDownloads();
}

function scheduleRefresh(delay: number) {
  if (refreshTimer !== null) window.clearTimeout(refreshTimer);
  refreshTimer = window.setTimeout(() => {
    refreshTimer = null;
    void useApp.getState().refresh();
  }, delay);
}

let metricsRefreshTimer: number | null = null;

/// 一轮对话结束后真正变化的只有用量米器；为了读它去重建整份 snapshot
/// （含完整聊天历史）等于每轮都跨 IPC 拷几 MB。只取米器并合并回去。
function scheduleMetricsRefresh() {
  if (metricsRefreshTimer !== null) window.clearTimeout(metricsRefreshTimer);
  metricsRefreshTimer = window.setTimeout(() => {
    metricsRefreshTimer = null;
    void api
      .metrics()
      .then((metrics) => {
        const { snapshot } = useApp.getState();
        if (snapshot) useApp.setState({ snapshot: { ...snapshot, metrics } });
      })
      .catch(() => undefined);
  }, 600);
}

function clearDecodeHoldTimer() {
  if (decodeHoldTimer !== null) {
    window.clearTimeout(decodeHoldTimer);
    decodeHoldTimer = null;
  }
}

function resetDecodeStabilizer() {
  decodeEma = null;
  decodeLastLiveAt = 0;
  clearDecodeHoldTimer();
}

/// 状态没变就不写回：空闲时每秒一拍的空转不得带动订阅者重渲染。
function setDecodeRate(rate: StabilizedRate) {
  const prev = useApp.getState().liveDecodeRate;
  if (
    prev.value === rate.value &&
    prev.isLive === rate.isLive &&
    prev.isHolding === rate.isHolding
  ) {
    return;
  }
  useApp.setState({ liveDecodeRate: rate });
}

/// `useStabilizedLiveRate` 的 store 版：EMA 平滑（emaStep），忙时断流保持
/// DECODE_HOLD_MS，空闲或换引擎/模型时清空。顶栏与概览大卡渲染同一份输出。
function stepDecodeStabilizer(
  raw: number | null,
  active: boolean,
  resetKey: string,
) {
  if (decodeResetKey !== resetKey) {
    decodeResetKey = resetKey;
    resetDecodeStabilizer();
  }
  if (!active) {
    resetDecodeStabilizer();
    setDecodeRate({ value: null, isLive: false, isHolding: false });
    return;
  }
  if (raw !== null && Number.isFinite(raw) && raw > 0.05) {
    decodeEma = emaStep(decodeEma, raw);
    decodeLastLiveAt = Date.now();
    clearDecodeHoldTimer();
    setDecodeRate({ value: decodeEma, isLive: true, isHolding: false });
    return;
  }
  const elapsed = Date.now() - decodeLastLiveAt;
  if (decodeEma !== null && decodeLastLiveAt > 0 && elapsed < DECODE_HOLD_MS) {
    setDecodeRate({ value: decodeEma, isLive: true, isHolding: true });
    if (decodeHoldTimer === null) {
      decodeHoldTimer = window.setTimeout(() => {
        resetDecodeStabilizer();
        setDecodeRate({ value: null, isLive: false, isHolding: false });
      }, DECODE_HOLD_MS - elapsed);
    }
    return;
  }
  resetDecodeStabilizer();
  setDecodeRate({ value: null, isLive: false, isHolding: false });
}

/// 每秒一拍：引擎在跑且有活跃请求时轮询它的实时吞吐，喂给共享的解码速率
/// 稳定管线；空闲时清掉探测结果、让读数归位。引擎选择与忙闲判断和概览
/// 大卡同一套口径：选中/active/installed，活跃数取引擎与网关的较大者。
async function tickDecodeRate() {
  if (decodeTickInFlight) return;
  // A hidden window still gets the stream through IPC, but there is nobody to
  // show the rate to; skip the probe and the engine HTTP call.
  if (typeof document !== "undefined" && document.hidden) return;
  decodeTickInFlight = true;
  try {
    const state = useApp.getState();
    const { snapshot, selectedEngine, selectedModel } = state;
    const engine =
      snapshot?.engines.find((row) => row.id === selectedEngine) ??
      snapshot?.engines.find((row) => row.active) ??
      snapshot?.engines.find((row) => row.installed) ??
      null;
    const runtime = engine?.runtime;
    const running = runtime
      ? runtime.state !== "stopped" && runtime.state !== "failed"
      : false;
    const model =
      (selectedEngine === engine?.id ? selectedModel : null) ??
      runtime?.model ??
      engine?.lastModel ??
      selectedModel ??
      null;
    const resetKey = `${engine?.id ?? ""}::${model ?? ""}::${running ? "1" : "0"}`;

    const idle = () => {
      if (useApp.getState().engineThroughput !== null) {
        useApp.setState({ engineThroughput: null });
      }
      stepDecodeStabilizer(null, false, resetKey);
    };
    if (!engine || !running) {
      idle();
      return;
    }

    // 米器快照是进程内读取，几乎免费：活跃计数参与忙闲判断，liveTps 是
    // 引擎吞吐缺席时的最后回退。
    let meter: MetricsSnapshot | null = null;
    try {
      meter = await api.metrics();
    } catch {
      // 首帧可能抢在米器之前；下一拍会恢复。
    }
    const activeCount = Math.max(
      runtime?.activeRequests ?? 0,
      meter?.active.length ?? 0,
    );
    const waitingCount = Math.max(
      state.engineThroughput?.waitingRequests ?? 0,
      runtime?.throughput?.waitingRequests ?? 0,
      runtime?.waitingRequests ?? 0,
    );
    if (activeCount === 0 && waitingCount === 0) {
      idle();
      return;
    }

    let next: EngineThroughput | null = null;
    try {
      next = await api.engineThroughput(engine.id);
    } catch {
      // 重启期间的瞬时探测失败无害；保留上一份读数。
    }
    if (next) useApp.setState({ engineThroughput: next });
    const fresh = useApp.getState();
    const throughput =
      next ?? fresh.engineThroughput ?? runtime?.throughput ?? null;
    // 引擎侧速率只认按时间窗口实测过的（liveDecodeMeasured）：MTPLX 的
    // latest 是上一请求终值，不是「此刻」语义，弃用并回退网关估算。
    const engineLive =
      throughput?.liveDecodeMeasured === true ? throughput.liveDecodeTps : null;
    const gatewayLive = fresh.liveDecodeTps;
    const meterLive = meter?.liveTps ?? 0;
    const raw =
      engineLive !== null && engineLive > 0
        ? engineLive
        : gatewayLive !== null && gatewayLive > 0.05
          ? gatewayLive
          : meterLive > 0.05
            ? meterLive
            : null;
    stepDecodeStabilizer(raw, true, resetKey);
  } finally {
    decodeTickInFlight = false;
  }
}

function replaceMessage(
  conversation: ChatMessage[],
  message: ChatMessage,
): ChatMessage[] {
  const index = conversation.findIndex((row) => row.id === message.id);
  if (index < 0) return [...conversation, message];
  const next = conversation.slice();
  next[index] = message;
  return next;
}

/// 空会话只是「新建对话」的草稿：后端保留它以便继续发送，但历史面板、会话数与
/// 用量统计都不该把它当成一段历史。首条消息落盘后它才出现在列表里。
export function threadHasContent(thread: ChatThread): boolean {
  return thread.messages.length > 0;
}

function appendMessage(
  conversation: ChatMessage[],
  message: ChatMessage,
): ChatMessage[] {
  if (conversation.some((row) => row.id === message.id)) return conversation;
  return [...conversation, message];
}

/// 侧边栏排序契约，与后端 snapshot() 一致：置顶在前（pinnedAt 降序），
/// 再按 updatedAt 降序。任何抬高 updatedAt 的本地补丁都必须按它重排，
/// 否则列表停留在旧次序，下一次点击会话（openChat 回写后端已排序快照）
/// 会把顺序「snap」回来——用户看到的就是「点击后顺序变了」。
export function compareThreadRecency(a: ChatThread, b: ChatThread): number {
  return (b.pinnedAt ?? 0) - (a.pinnedAt ?? 0) || b.updatedAt - a.updatedAt;
}

function patchThread(
  threads: ChatThread[],
  threadId: string,
  message: ChatMessage,
): ChatThread[] {
  return threads
    .map((thread) =>
      thread.id === threadId
        ? {
            ...thread,
            updatedAt: Date.now() / 1000,
            messages: replaceMessage(thread.messages, message),
          }
        : thread,
    )
    .sort(compareThreadRecency);
}

function engineById(
  snapshot: AppSnapshot | null,
  id: string,
): EngineView | undefined {
  return (
    snapshot?.engines.find((engine) => engine.id === id) ??
    snapshot?.providerEngines?.find((engine) => engine.id === id)
  );
}

const EMPTY_PROVIDER_DEFAULTS: ProviderDefaults = {
  chat: null,
  speech: null,
  image: null,
  video: null,
};

function normalizeSnapshot(snapshot: AppSnapshot): AppSnapshot {
  return {
    ...snapshot,
    providers: snapshot.providers ?? [],
    providerEngines: snapshot.providerEngines ?? [],
    providerDefaults: snapshot.providerDefaults ?? EMPTY_PROVIDER_DEFAULTS,
  };
}

const autoDiscoveredProviders = new Set<string>();
let ompModelsGeneration = 0;

function discoverEmptyProviderModels(snapshot: AppSnapshot): void {
  for (const provider of snapshot.providers) {
    if (!provider.enabled || provider.models.length > 0) continue;
    const key = [
      provider.id,
      provider.template,
      provider.protocol,
      provider.baseUrl,
      provider.hasApiKey ? "key" : "nokey",
    ].join("|");
    if (autoDiscoveredProviders.has(key)) continue;
    autoDiscoveredProviders.add(key);
    void api
      .refreshProviderModels(provider.id)
      .then(() => useApp.getState().refresh())
      .catch(() => undefined);
  }
}

/// Image models are a drawing capability, never chat weights. Keep them out of
/// every fallback so the composer never binds a conversation to an image model.
function chooseModel(engine: EngineView | undefined): string | null {
  if (!engine) return null;
  const usable = (id: string | null | undefined) =>
    id &&
    !isImageModel(engine.models.find((row) => row.id === id)) &&
    !isSpeechModel(engine.models.find((row) => row.id === id))
      ? id
      : null;
  return (
    usable(engine.runtime.model) ??
    usable(engine.lastModel) ??
    engine.models.find((row) => !isImageModel(row) && !isSpeechModel(row))?.id ??
    null
  );
}

function validWorkspaceId(
  workspaces: Workspace[],
  id: string | null | undefined,
): string | null {
  if (!id) return null;
  return workspaces.some((workspace) => workspace.path === id) ? id : null;
}

function resolveWorkspaceForChat(
  chat: ChatSnapshot,
  workspaces: Workspace[],
  fallback: string | null,
): string | null {
  const active = chat.threads.find((thread) => thread.id === chat.activeThreadId);
  if (active) {
    return validWorkspaceId(workspaces, active.workspaceId);
  }
  return validWorkspaceId(workspaces, fallback);
}

/// 项目选择（composer 选择器 / 新建目标）：活跃 omp 会话的项目优先；
/// 没有活跃 omp 会话（或当前是 Mina 会话）时保留现有选择。
function selectedWorkspaceForChat(
  chat: ChatSnapshot,
  workspaces: Workspace[],
  current: string | null,
): string | null {
  const active = chat.threads.find((thread) => thread.id === chat.activeThreadId);
  if (active && active.agent === "omp") {
    return validWorkspaceId(workspaces, active.workspaceId);
  }
  return validWorkspaceId(workspaces, current);
}

export const useApp = create<AppStore>((set, get) => ({
  snapshot: null,
  adultFlags: {},
  logs: [],
  page: "chat",
  loading: true,
  fatal: null,
  selectedEngine: null,
  selectedModel: null,
  switchingModel: null,
  liveDecodeTps: null,
  engineThroughput: null,
  liveDecodeRate: { value: null, isLive: false, isHolding: false },
  streaming: {},
  queuedMessages: {},
  immediateQueueTarget: {},
  chatPhase: null,
  speechPlayback: null,
  acpPermissions: [],
  ompModels: null,
  ompModelsLoading: false,
  ompModelsError: null,
  fullscreenMode: "none",
  activeWorkspaceId: null,
  composerDraft: "",
  logsPaused: false,
  settingsSection: "general",
  commandPaletteOpen: false,
  sidebarOpen: true,
  setSidebarOpen: (sidebarOpen) => set({ sidebarOpen }),

  init: async () => {
    if (initialized) return;
    initialized = true;
    const listeners = await Promise.allSettled([
      on<Payloads["engine://status"]>("engine://status", ({ engineId, runtime }) => {
        const { snapshot, selectedEngine, switchingModel } = get();
        if (!snapshot) return;
        const helperEngineId = engineId.endsWith(IMAGE_SLOT_SUFFIX)
          ? engineId.slice(0, -IMAGE_SLOT_SUFFIX.length)
          : null;
        const targetEngineId = helperEngineId ?? engineId;
        const engines = snapshot.engines.map((engine) => {
          if (engine.id !== targetEngineId) return engine;
          if (helperEngineId) {
            // A helper-only event must not replace the visible text runtime;
            // it only refreshes the remembered image model.
            return {
              ...engine,
              imageModel: runtime.model ?? engine.imageModel,
            };
          }
          return {
            ...engine,
            runtime,
            imageModel:
              runtime.auxiliary && runtime.model
                ? runtime.model
                : engine.imageModel,
          };
        });
        let selectedModel = get().selectedModel;
        const activeState =
          runtime.state === "starting" ||
          runtime.state === "loading" ||
          runtime.state === "ready";
        if (
          activeState &&
          selectedEngine === engineId &&
          Boolean(runtime.model) &&
          (!switchingModel ||
            switchingModel.engineId !== engineId ||
            switchingModel.model === runtime.model)
        ) {
          selectedModel = runtime.model;
        }
        set({
          snapshot: { ...snapshot, engines },
          selectedModel,
        });
      }),
      on<Payloads["log://line"]>("log://line", (line) => {
        pendingLogs.push(line);
        if (logFlushTimer === null) {
          logFlushTimer = window.setTimeout(flushLogs, LOG_FLUSH_MS);
        }
      }),
      on<Payloads["logs://cleared"]>("logs://cleared", ({ source }) => {
        if (logFlushTimer !== null) {
          window.clearTimeout(logFlushTimer);
          logFlushTimer = null;
        }
        pendingLogs = [];
        const { logs } = get();
        set({
          logs: source ? logs.filter((line) => line.source !== source) : [],
        });
      }),
      on<Payloads["chat://start"]>("chat://start", (payload) => {
        clearPendingDelta(payload.turnId);
        const { snapshot, streaming } = get();
        if (!snapshot) return;
        // Only the open thread mirrors a live round. A turn that starts for a
        // background thread keeps its own thread and must not hijack the view.
        const viewing = payload.threadId === snapshot.chat.activeThreadId;
        const conversation = viewing
          ? appendMessage(
              appendMessage(snapshot.chat.conversation, payload.user),
              payload.assistant,
            )
          : snapshot.chat.conversation;
        const threads = snapshot.chat.threads.some(
          (thread) => thread.id === payload.threadId,
        )
          ? snapshot.chat.threads.map((thread) =>
              thread.id === payload.threadId
                ? {
                    ...thread,
                    title: payload.title || thread.title,
                    // 后端 append() 在受理时已抬高 updated_at：这里同步抬高，
                    // 会话立刻回到列表头部，与后端快照一致。
                    updatedAt: Date.now() / 1000,
                    agent:
                      payload.engine === "omp"
                        ? "omp"
                        : (thread.agent ?? "mina"),
                    messages: appendMessage(
                      appendMessage(thread.messages, payload.user),
                      payload.assistant,
                    ),
                  }
                : thread,
            )
          : [
              {
                id: payload.threadId,
                title: payload.title ?? "",
                updatedAt: Date.now() / 1000,
                pinnedAt: null,
                workspaceId: payload.workspaceId ?? null,
                personaId: payload.personaId ?? null,
                voiceReplies: payload.voiceReplies ?? false,
                agent: (payload.engine === "omp" ? "omp" : "mina") as "mina" | "omp",
                messages: [payload.user, payload.assistant],
              },
              ...snapshot.chat.threads,
            ];
        // 两个分支都是新数组：受理即「最近活跃」，原地重排保持与后端
        // snapshot() 同序，点击会话回写快照时侧边栏不再跳变。
        threads.sort(compareThreadRecency);
        set({
          snapshot: {
            ...snapshot,
            chat: {
              ...snapshot.chat,
              conversation,
              threads,
            },
          },
          streaming: {
            ...streaming,
            [payload.turnId]: {
              threadId: payload.threadId,
              turnId: payload.turnId,
              content: "",
              reasoning: "",
              toolCalls: [],
              tools: [],
              speech: [],
              kind: payload.kind ?? "chat",
              engine: payload.engine,
              startedAt: Date.now(),
              firstTokenAt: null,
              hasToolHint: false,
            },
          },
        });
      }),
      on<Payloads["chat://delta"]>("chat://delta", (payload) => {
        const current = get().streaming[payload.turnId];
        if (!current) return;
        const hasOutput =
          payload.content.length > 0 || payload.reasoning.length > 0;
        const existing = pendingDeltas.get(payload.turnId);
        if (existing) {
          if (payload.content) existing.content += payload.content;
          if (payload.reasoning) existing.reasoning += payload.reasoning;
          if (payload.toolCalls.length) existing.toolCalls = payload.toolCalls;
          if (existing.firstTokenAt === null && hasOutput) {
            existing.firstTokenAt = Date.now();
          }
        } else {
          pendingDeltas.set(payload.turnId, {
            content: payload.content,
            reasoning: payload.reasoning,
            toolCalls: payload.toolCalls,
            firstTokenAt: hasOutput ? Date.now() : null,
          });
        }
        scheduleDeltaFlush();
      }),
      on<Payloads["chat://tool"]>("chat://tool", (payload) => {
        flushPendingDeltas();
        const { streaming } = get();
        const current = streaming[payload.turnId];
        if (!current) return;
        const existing = current.tools.find((tool) => tool.callId === payload.call.id);
        const next = existing
          ? current.tools.map((tool) =>
              tool.callId === payload.call.id
                ? {
                    ...tool,
                    status: payload.status,
                    result: payload.result ?? tool.result,
                    arguments: payload.call.arguments || tool.arguments,
                  }
                : tool,
            )
          : [
              ...current.tools,
              {
                callId: payload.call.id,
                name: payload.call.name,
                arguments: payload.call.arguments,
                status: payload.status,
                result: payload.result,
              },
            ];
        set({
          streaming: {
            ...streaming,
            [payload.turnId]: { ...current, tools: next },
          },
        });
      }),
      on<Payloads["chat://done"]>("chat://done", (payload) => {
        clearPendingDelta(payload.turnId);
        markTurnFinished(payload.turnId);
        const {
          snapshot,
          streaming,
          acpPermissions,
          queuedMessages,
          immediateQueueTarget,
          chatPhase,
        } = get();
        if (!snapshot) return;
        const nextStreaming = { ...streaming };
        delete nextStreaming[payload.turnId];
        const action = resolveTurnDoneAction(
          queuedMessages,
          immediateQueueTarget,
          payload.threadId,
          payload.interrupted,
        );
        const nextImmediateTargets = clearImmediateTarget(
          immediateQueueTarget,
          payload.threadId,
        );
        // A round that finishes in the background updates its own thread only:
        // never append a reply for another thread into the open conversation.
        const viewing = payload.threadId === snapshot.chat.activeThreadId;
        set({
          snapshot: {
            ...snapshot,
            chat: {
              ...snapshot.chat,
              conversation: viewing
                ? replaceMessage(snapshot.chat.conversation, payload.message)
                : snapshot.chat.conversation,
              threads: patchThread(
                snapshot.chat.threads,
                payload.threadId,
                payload.message,
              ),
            },
          },
          streaming: nextStreaming,
          chatPhase:
            chatPhase?.threadId === payload.threadId ? null : chatPhase,
          immediateQueueTarget: nextImmediateTargets,
          acpPermissions: clearThreadPermissions(acpPermissions, payload.threadId),
        });
        if (payload.interrupted && !action.suppressStopToast) {
          get().toast("info", i18n.t("app.generationStopped"));
        }
        scheduleMetricsRefresh();
        if (action.kind === "dispatch") {
          void dispatchQueuedItem(payload.threadId, action.itemId);
        }
      }),
      on<Payloads["chat://error"]>("chat://error", (payload) => {
        clearPendingDelta(payload.turnId);
        markTurnFinished(payload.turnId);
        const {
          snapshot,
          streaming,
          acpPermissions,
          immediateQueueTarget,
          chatPhase,
        } = get();
        if (!snapshot) return;
        const nextStreaming = { ...streaming };
        delete nextStreaming[payload.turnId];
        const viewing = payload.threadId === snapshot.chat.activeThreadId;
        set({
          snapshot: {
            ...snapshot,
            chat: {
              ...snapshot.chat,
              conversation: viewing
                ? replaceMessage(snapshot.chat.conversation, payload.assistant)
                : snapshot.chat.conversation,
              threads: patchThread(
                snapshot.chat.threads,
                payload.threadId,
                payload.assistant,
              ),
            },
          },
          streaming: nextStreaming,
          chatPhase:
            chatPhase?.threadId === payload.threadId ? null : chatPhase,
          immediateQueueTarget: clearImmediateTarget(
            immediateQueueTarget,
            payload.threadId,
          ),
          acpPermissions: clearThreadPermissions(acpPermissions, payload.threadId),
        });
        get().toast("error", payload.message);
      }),
      on<Payloads["acp://permission"]>("acp://permission", (request) => {
        // threadId 在线上可能是数字，统一成字符串再用于事件关联与命令参数。
        const normalized = { ...request, threadId: String(request.threadId) };
        // 「完全访问」会话不弹框：直接以 allow 选项自动应答；没有可用的
        // allow 选项时回退入队，仍走人工确认。auto 由 omp 扩展审查，ACP
        // 明确要求的人工审批请求仍进入队列。
        const mode = get().snapshot?.chat.threads.find(
          (thread) => thread.id === normalized.threadId,
        )?.permissionMode;
        if (mode === "full") {
          const optionId = pickAutoAllowOption(normalized.options);
          if (optionId) {
            api
              .acpRespondPermission(
                normalized.threadId,
                normalized.requestId,
                optionId,
              )
              .catch((error) => get().toast("error", errorMessage(error)));
            return;
          }
        }
        set((state) => {
          const next = enqueuePermission(state.acpPermissions, normalized);
          return next === state.acpPermissions ? state : { acpPermissions: next };
        });
      }),
      on<Payloads["chat://phase"]>("chat://phase", (payload) => {
        set({
          chatPhase: {
            threadId: payload.threadId,
            turnId: payload.turnId,
            phase: payload.phase,
          },
        });
      }),
      on<Payloads["speech://state"]>("speech://state", ({ path, playing }) => {
        if (playing) {
          set({ speechPlayback: { path, playing: true } });
          return;
        }
        // A stale "ended" from the previous message must not clear the next
        // voice bubble that already started.
        if (get().speechPlayback?.path === path) {
          set({ speechPlayback: null });
        }
      }),
      on<Payloads["chat://speech"]>("chat://speech", (payload) => {
        const { streaming } = get();
        const current = streaming[payload.turnId];
        if (!current) return;
        if (current.speech.some((chunk) => chunk.path === payload.path)) return;
        set({
          streaming: {
            ...streaming,
            [payload.turnId]: {
              ...current,
              speech: [...current.speech, { path: payload.path, note: payload.note }],
            },
          },
        });
      }),
      on<Payloads["chat://thread-title"]>("chat://thread-title", (payload) => {
        const { snapshot } = get();
        if (!snapshot) return;
        set({
          snapshot: {
            ...snapshot,
            chat: {
              ...snapshot.chat,
              threads: snapshot.chat.threads.map((thread) =>
                thread.id === payload.threadId && !thread.title.trim()
                  ? { ...thread, title: payload.title }
                  : thread,
              ),
            },
          },
        });
      }),
      on<Payloads["chat://threads"]>("chat://threads", (chat) => {
        const { snapshot, streaming, queuedMessages, immediateQueueTarget } =
          get();
        if (!snapshot) return;
        const validIds = new Set(chat.threads.map((thread) => thread.id));
        const pruned = pruneQueuesForThreads(
          queuedMessages,
          immediateQueueTarget,
          validIds,
        );
        // Never clobber a live placeholder with an older persisted copy.
        const live = Object.values(streaming).some(
          (stream) => stream.threadId === chat.activeThreadId,
        );
        set({
          snapshot: {
            ...snapshot,
            chat: live ? { ...snapshot.chat, threads: chat.threads } : chat,
          },
          ...(pruned.queues !== queuedMessages
            ? { queuedMessages: pruned.queues }
            : {}),
          ...(pruned.targets !== immediateQueueTarget
            ? { immediateQueueTarget: pruned.targets }
            : {}),
        });
      }),
      on<Payloads["download://progress"]>("download://progress", (task) => {
        queueDownload(task);
      }),
      on<Payloads["settings://changed"]>("settings://changed", (settings) => {
        // 本地保存还在途时，事件可能是更早一次写入的状态；等本地请求的响应
        // 回写即可，避免把用户刚选的配色盖回去。
        if (settingsInflight > 0) return;
        const { snapshot } = get();
        if (!snapshot) return;
        set({ snapshot: { ...snapshot, settings } });
      }),
      on<Payloads["models://changed"]>("models://changed", () => {
        scheduleRefresh(250);
      }),
      on<Payloads["workspaces://changed"]>("workspaces://changed", (workspaces) => {
        const { snapshot, activeWorkspaceId } = get();
        if (!snapshot) return;
        set({
          snapshot: { ...snapshot, workspaces },
          activeWorkspaceId: validWorkspaceId(workspaces, activeWorkspaceId),
        });
      }),
      on<Payloads["tray://copy-gateway"]>("tray://copy-gateway", async (base) => {
        const ok = await copyText(base || `http://127.0.0.1:${get().snapshot?.settings.gatewayPort ?? 9000}/v1`);
        if (ok) get().toast("success", i18n.t("app.gatewayCopied"));
      }),
      on<Payloads["engine://active"]>("engine://active", ({ engineId }) => {
        const { snapshot } = get();
        if (!snapshot) return;
        set({
          snapshot: {
            ...snapshot,
            activeEngine: engineId,
            engines: snapshot.engines.map((engine) => ({
              ...engine,
              active: engine.id === engineId,
            })),
          },
          selectedEngine: engineId,
          selectedModel: chooseModel(engineById(snapshot, engineId)),
        });
      }),
      // 停发时保留上一个数值，不清零：读数的意义是「这台引擎现在多快」，
      // 一轮对话结束后它仍是这台引擎的速度，下一轮就从那个数字接着变，而不是
      // 每次都从 0 爬上去。真正该归零的是引擎停止（见 snapshot 刷新）。
      on<Payloads["metrics://live"]>("metrics://live", ({ liveTps, active }) => {
        if (liveTps > 0.05) {
          set({ liveDecodeTps: liveTps });
          return;
        }
        // 后端只在没有活跃请求时发 0，且每 200ms 才发一次；引擎已停就清掉。
        if (active === 0) set({ liveDecodeTps: null });
      }),
      on<Payloads["personas://changed"]>("personas://changed", (personas) => {
        const { snapshot } = get();
        if (!snapshot) return;
        set({ snapshot: { ...snapshot, personas } });
      }),
      on<Payloads["voices://changed"]>("voices://changed", (voices) => {
        const { snapshot } = get();
        if (!snapshot) return;
        set({ snapshot: { ...snapshot, voices } });
      }),
      on<Payloads["providers://changed"]>(
        "providers://changed",
        ({ providers, providerEngines, providerDefaults }) => {
          const { snapshot, selectedEngine, selectedModel } = get();
          if (!snapshot) return;
          const nextSnapshot = {
            ...snapshot,
            providers,
            providerEngines,
            providerDefaults,
          };
          const current = selectedEngine
            ? engineById(nextSnapshot, selectedEngine)
            : undefined;
          const activeProvider = providerEngines.find((engine) => engine.active);
          const previousProvider = snapshot.providerEngines.find(
            (engine) => engine.active,
          );
          const preferProvider =
            activeProvider &&
            !current?.installed &&
            (!current?.provider || previousProvider === undefined) &&
            !snapshot.engines.some(
              (engine) =>
                engine.id === current?.id &&
                engine.runtime.state !== "stopped" &&
                engine.runtime.state !== "failed",
            );
          const nextEngine =
            (preferProvider ? activeProvider : current) ??
            activeProvider ??
            engineById(nextSnapshot, nextSnapshot.activeEngine ?? "");
          const nextModel =
            current?.models.some(
              (row) =>
                row.id === selectedModel &&
                !isImageModel(row) &&
                !isSpeechModel(row),
            )
              ? selectedModel
              : chooseModel(nextEngine);
            ompModelsGeneration += 1;
            set({
                snapshot: nextSnapshot,
                selectedEngine: nextEngine?.id ?? null,
                selectedModel: nextModel,
                ompModels: null,
                ompModelsLoading: false,
                ompModelsError: null,
            });
            discoverEmptyProviderModels(nextSnapshot);
        },
      ),
      on<Payloads["adult://flags"]>("adult://flags", (adultFlags) => {
        set({ adultFlags });
      }),
    ]);
    const eventFailure = listeners.find(
      (result): result is PromiseRejectedResult => result.status === "rejected",
    );
    if (eventFailure) {
      // The event stream is the app's only live channel: a missing listener
      // would leave refreshes and chat turns stalled forever. Surface the
      // failure on the boot screen and allow a retry instead of spinning.
      initialized = false;
      set({ loading: false, fatal: errorMessage(eventFailure.reason) });
      return;
    }

    // 共享解码速率管线随 init 启动：每秒一拍，顶栏与概览大卡都读这一份。
    if (decodeTickTimer === null) {
      decodeTickTimer = window.setInterval(
        () => void tickDecodeRate(),
        DECODE_TICK_MS,
      );
      // 回到前台立刻补一拍，不等到下一个整秒。
      document.addEventListener("visibilitychange", () => {
        if (!document.hidden) void tickDecodeRate();
      });
    }

    void api
      .fullscreenMode()
      .then((fullscreenMode) => set({ fullscreenMode }))
      .catch(() => undefined);

    void api
      .adultFlags()
      .then((adultFlags) => set({ adultFlags }))
      .catch(() => undefined);

    try {
      const snapshot = normalizeSnapshot(await api.bootstrap());
      const activeProvider = snapshot.providerEngines.find(
        (engine) => engine.active,
      );
      const active =
        activeProvider?.id ??
        snapshot.activeEngine ??
        snapshot.engines.find((engine) => engine.installed)?.id ??
        snapshot.providerEngines.find((engine) => engine.enabled)?.id ??
        snapshot.engines[0]?.id ??
        null;
      const engine = engineById(snapshot, active ?? "");
      const page =
        (snapshot.settings.lastPage as PageId | undefined) ?? "chat";
      set({
        snapshot,
        logs: snapshot.logs,
        loading: false,
        selectedEngine: active,
        selectedModel: chooseModel(engine),
        page: validPage(page) ? page : "chat",
        activeWorkspaceId: resolveWorkspaceForChat(
          snapshot.chat,
          snapshot.workspaces,
          null,
        ),
      });
      discoverEmptyProviderModels(snapshot);
    } catch (error) {
      set({ loading: false, fatal: errorMessage(error) });
    }
  },

  refresh: async () => {
    try {
      const snapshot = normalizeSnapshot(await api.refresh());
      const { selectedEngine, selectedModel, activeWorkspaceId } = get();
      const activeProvider = snapshot.providerEngines.find(
        (engine) => engine.active,
      );
      const engine =
        engineById(snapshot, selectedEngine ?? "") ??
        activeProvider ??
        engineById(snapshot, snapshot.activeEngine ?? "") ??
        snapshot.engines.find((row) => row.installed) ??
        snapshot.providerEngines.find((row) => row.enabled);
      const model =
        (engine?.models.some(
          (row) =>
            row.id === selectedModel &&
            !isImageModel(row) &&
            !isSpeechModel(row),
        )
          ? selectedModel
          : null) ?? chooseModel(engine);
      set({
        snapshot,
        selectedEngine: engine?.id ?? null,
        selectedModel: model,
        activeWorkspaceId: selectedWorkspaceForChat(
          snapshot.chat,
          snapshot.workspaces,
          activeWorkspaceId,
        ),
      });
      discoverEmptyProviderModels(snapshot);
    } catch (error) {
      get().toast("error", errorMessage(error));
    }
  },

  setPage: (page) => {
    const { page: current } = get();
    if (current === page) return;
    // 只切 page，不顺手重建 snapshot.settings：订阅 settings 的常驻页面
    // 不该因为翻页而重渲染。lastPage 落盘前在去抖回调里读取最新 settings 补上。
    set({ page });
    if (lastPageTimer !== null) window.clearTimeout(lastPageTimer);
    lastPageTimer = window.setTimeout(() => {
      lastPageTimer = null;
      const latest = get().snapshot;
      if (!latest) return;
      void api
        .updateSettings({ ...latest.settings, lastPage: page })
        .catch(() => undefined);
    }, 500);
  },

  selectEngine: (engineId, model) => {
    const { snapshot } = get();
    if (!snapshot) return;
    const engine = engineById(snapshot, engineId);
    set({
      selectedEngine: engineId,
      selectedModel: model ?? chooseModel(engine),
    });
  },

  selectModel: (model) => set({ selectedModel: model }),

  switchModel: async (engineId, model) => {
    const { snapshot, streaming } = get();
    if (!snapshot) return;
    if (Object.keys(streaming).length > 0) {
      get().toast("warning", i18n.t("app.stopBeforeSwitch"));
      return;
    }
    const targetEngine = engineById(snapshot, engineId);
    if (!targetEngine) return;

    // Image models are a drawing capability, not chat weights. Picking one only
    // records the default the `generate_images` tool should use; the chat model
    // and its resident weights stay untouched.
    if (isImageModel(targetEngine.models.find((row) => row.id === model))) {
      try {
        await api.setImageModel(engineId, model);
        get().toast("success", i18n.t("app.imageModelDefault", { model: shortModel(model) }));
      } catch (error) {
        get().toast("error", errorMessage(error));
      }
      return;
    }

    if (targetEngine.provider) {
      const previousEngine = get().selectedEngine;
      const previousModel = get().selectedModel;
      const generation = ++switchGeneration;
      set({
        selectedEngine: engineId,
        selectedModel: model,
        switchingModel: { engineId, model },
      });
      try {
        await api.switchModel(engineId, model);
        if (switchGeneration === generation) {
          set({ switchingModel: null });
          get().toast(
            "success",
            i18n.t("app.modelReady", { model: shortModel(model) }),
          );
        }
      } catch (error) {
        if (switchGeneration === generation) {
          set({
            switchingModel: null,
            selectedEngine: previousEngine,
            selectedModel: previousModel,
          });
          get().toast("error", errorMessage(error));
        }
      }
      return;
    }

    set({
      selectedEngine: engineId,
      selectedModel: model,
    });

    if (
      targetEngine.runtime.state === "ready" &&
      targetEngine.runtime.model === model
    ) {
      return;
    }

    const generation = ++switchGeneration;
    const anyActive = snapshot.engines.some(
      (row) =>
        row.runtime.state === "ready" ||
        row.runtime.state === "starting" ||
        row.runtime.state === "loading",
    );
    if (anyActive || targetEngine.runtime.state === "ready") {
      get().toast("info", i18n.t("app.switchingTo", { model: shortModel(model) }));
    } else {
      get().toast("info", i18n.t("app.engineStarting", { engine: targetEngine.name, model: shortModel(model) }));
    }
    set({ switchingModel: { engineId, model } });

    try {
      await api.switchModel(engineId, model);
      if (switchGeneration === generation) {
        set({ switchingModel: null });
        get().toast("success", i18n.t("app.modelReady", { model: shortModel(model) }));
      }
    } catch (error) {
      if (switchGeneration === generation) {
        set({ switchingModel: null });
        get().toast("error", errorMessage(error));
      }
    }
  },

    loadOmpModels: async () => {
        if (get().ompModels || get().ompModelsLoading) return;
        const generation = ++ompModelsGeneration;
        set({ ompModelsLoading: true, ompModelsError: null });
        try {
            const catalog = await api.ompModels();
            if (generation === ompModelsGeneration) {
                set({ ompModels: catalog, ompModelsLoading: false });
            }
        } catch (error) {
            if (generation === ompModelsGeneration) {
                set({ ompModelsLoading: false, ompModelsError: errorMessage(error) });
            }
        }
    },

  switchOmpModel: async (threadId, model) => {
    try {
      const applied = await api.acpSetModel(threadId, model);
      const { snapshot } = get();
      if (snapshot) {
        set({
          snapshot: {
            ...snapshot,
            chat: {
              ...snapshot.chat,
              threads: snapshot.chat.threads.map((thread) =>
                thread.id === threadId
                  ? { ...thread, ompModel: applied }
                  : thread,
              ),
            },
          },
        });
      }
      get().toast(
        "success",
        i18n.t("app.modelReady", { model: shortModel(applied) }),
      );
    } catch (error) {
      get().toast("error", errorMessage(error));
    }
  },

  setFullscreenMode: (fullscreenMode) => set({ fullscreenMode }),

  updateSettings: async (patch) => {
    const { snapshot } = get();
    if (!snapshot) return false;
    const generation = ++settingsGeneration;
    const previous = snapshot.settings;
    const next = { ...snapshot.settings, ...patch };
    set({ snapshot: { ...snapshot, settings: next } });
    settingsInflight += 1;
    try {
      const saved = await api.updateSettings(next);
      // 已有更新的保存发出：这份响应是旧的，丢弃，由更新的那次回写。
      if (generation !== settingsGeneration) return true;
      const current = get().snapshot;
      if (current) set({ snapshot: { ...current, settings: saved } });
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      // The optimistic patch never reached disk. Restore only the keys this
      // call still owns (a refresh or a newer save is authoritative), and only
      // while it is the latest settings write.
      if (generation === settingsGeneration) {
        const current = get().snapshot;
        if (current) {
          const restored = { ...current.settings };
          let touched = false;
          for (const key of Object.keys(patch) as Array<keyof Settings>) {
            if (restored[key] !== next[key]) continue;
            Object.assign(restored, { [key]: previous[key] });
            touched = true;
          }
          if (touched) set({ snapshot: { ...current, settings: restored } });
        }
      }
      return false;
    } finally {
      settingsInflight -= 1;
    }
  },

  send: async (
    text,
    images = [],
    personaId,
    voiceReplies,
    files = [],
    threadId = null,
  ) => {
    const { snapshot, selectedEngine, selectedModel, activeWorkspaceId } = get();
    if (!snapshot || !selectedEngine) {
      get().toast("warning", i18n.t("app.needEngine"));
      return false;
    }
    if (!selectedModel) {
      get().toast("warning", i18n.t("app.needModel"));
      return false;
    }
    const targetThreadId = threadId ?? snapshot.chat.activeThreadId;
    const targetThread = targetThreadId
      ? snapshot.chat.threads.find((thread) => thread.id === targetThreadId)
      : undefined;
    const workspaceId = targetThread
      ? validWorkspaceId(snapshot.workspaces, targetThread.workspaceId)
      : resolveWorkspaceForChat(
          snapshot.chat,
          snapshot.workspaces,
          activeWorkspaceId,
        );
    try {
      const receipt = await api.sendMessage({
        engine: selectedEngine,
        model: selectedModel,
        text,
        images,
        files,
        workspaceId,
        personaId: personaId ?? null,
        voiceReplies,
        threadId: targetThreadId,
      });
      const current = get().snapshot;
      if (current) {
        const exists = current.chat.threads.some(
          (thread) => thread.id === receipt.threadId,
        );
        const threads = exists
          ? current.chat.threads.map((thread) =>
              thread.id === receipt.threadId
                ? {
                    ...thread,
                    personaId: receipt.personaId ?? thread.personaId ?? null,
                    voiceReplies: voiceReplies ?? thread.voiceReplies,
                    messages: appendMessage(
                      appendMessage(thread.messages, receipt.user),
                      receipt.assistant,
                    ),
                  }
                : thread,
            )
          : [
              {
                id: receipt.threadId,
                title: "",
                updatedAt: Date.now() / 1000,
                pinnedAt: null,
                workspaceId: receipt.workspaceId ?? workspaceId ?? null,
                personaId: receipt.personaId ?? personaId ?? null,
                voiceReplies: voiceReplies ?? false,
                messages: [receipt.user, receipt.assistant],
              },
              ...current.chat.threads,
            ];
        const streaming = get().streaming;
        // An instantly failed turn can end before this receipt lands; its
        // streaming entry must not be resurrected (see finishedTurns).
        const nextStreaming: Record<string, StreamState> = finishedTurns.has(
          receipt.turnId,
        )
          ? streaming
          : {
              ...streaming,
              [receipt.turnId]: {
                threadId: receipt.threadId,
                turnId: receipt.turnId,
                content: "",
                reasoning: "",
                toolCalls: [],
                tools: [],
                speech: [],
                kind: "chat",
                engine: selectedEngine,
                startedAt: Date.now(),
                firstTokenAt: null,
                hasToolHint: false,
              },
            };
        const viewing = threadId
          ? receipt.threadId === current.chat.activeThreadId
          : !current.chat.activeThreadId ||
            receipt.threadId === current.chat.activeThreadId;
        set({
          snapshot: {
            ...current,
            chat: {
              ...current.chat,
              activeThreadId: viewing
                ? receipt.threadId
                : current.chat.activeThreadId,
              conversation: viewing
                ? appendMessage(
                    appendMessage(current.chat.conversation, receipt.user),
                    receipt.assistant,
                  )
                : current.chat.conversation,
              threads,
            },
          },
          streaming: nextStreaming,
        });
      }
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      return false;
    }
  },

  sendAcp: async (text, images = [], files = [], threadId = null) => {
    const { snapshot } = get();
    if (!snapshot) return false;
    const targetThreadId = threadId ?? snapshot.chat.activeThreadId;
    const targetThread = snapshot.chat.threads.find(
      (thread) => thread.id === targetThreadId,
    );
    // code 模式不需要先选项目：没有归属时后端会让 omp 直接在主目录运行。
    const workspaceId = validWorkspaceId(
      snapshot.workspaces,
      targetThread?.workspaceId ?? null,
    );
    try {
      await api.acpSend(workspaceId, text, images, files, targetThreadId);
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      return false;
    }
  },

  respondPermission: async (threadId, requestId, optionId) => {
    const pending = findPermission(get().acpPermissions, threadId, requestId);
    if (!pending) return;
    // 先摘下本地条目，避免重复点击把同一请求应答两次，并立即露出队列下一条。
    set({
      acpPermissions: removePermission(get().acpPermissions, threadId, requestId),
    });
    try {
      await api.acpRespondPermission(pending.threadId, requestId, optionId);
    } catch (error) {
      get().toast("error", errorMessage(error));
    }
  },

  generateVideo: async (prompt, images = [], threadId = null) => {
    const { snapshot, selectedEngine, selectedModel, activeWorkspaceId } = get();
    if (!snapshot || !selectedEngine || !selectedModel) {
      get().toast("warning", i18n.t("app.needVideoModel"));
      return false;
    }
    const targetThreadId = threadId ?? snapshot.chat.activeThreadId;
    const targetThread = targetThreadId
      ? snapshot.chat.threads.find((thread) => thread.id === targetThreadId)
      : undefined;
    const workspaceId = targetThread
      ? validWorkspaceId(snapshot.workspaces, targetThread.workspaceId)
      : resolveWorkspaceForChat(
          snapshot.chat,
          snapshot.workspaces,
          activeWorkspaceId,
        );
    try {
      const receipt = await api.generateVideo({
        engine: selectedEngine,
        model: selectedModel,
        prompt,
        images,
        workspaceId,
        threadId: targetThreadId,
      });
      const current = get().snapshot;
      if (current) {
        const exists = current.chat.threads.some(
          (thread) => thread.id === receipt.threadId,
        );
        const threads = exists
          ? current.chat.threads.map((thread) =>
              thread.id === receipt.threadId
                ? {
                    ...thread,
                    messages: appendMessage(
                      appendMessage(thread.messages, receipt.user),
                      receipt.assistant,
                    ),
                  }
                : thread,
            )
          : [
              {
                id: receipt.threadId,
                title: "",
                updatedAt: Date.now() / 1000,
                pinnedAt: null,
                workspaceId: receipt.workspaceId ?? workspaceId ?? null,
                personaId: receipt.personaId ?? null,
                voiceReplies: false,
                messages: [receipt.user, receipt.assistant],
              },
              ...current.chat.threads,
            ];
        const streaming = get().streaming;
        // Same receipt-vs-terminal-event race as send(): never resurrect a
        // streaming entry for a turn that already ended.
        const nextStreaming: Record<string, StreamState> = finishedTurns.has(
          receipt.turnId,
        )
          ? streaming
          : {
              ...streaming,
              [receipt.turnId]: {
                threadId: receipt.threadId,
                turnId: receipt.turnId,
                content: "",
                reasoning: "",
                toolCalls: [],
                tools: [],
                speech: [],
                kind: "video",
                engine: selectedEngine,
                startedAt: Date.now(),
                firstTokenAt: null,
                hasToolHint: false,
              },
            };
        const viewing = threadId
          ? receipt.threadId === current.chat.activeThreadId
          : !current.chat.activeThreadId ||
            receipt.threadId === current.chat.activeThreadId;
        set({
          snapshot: {
            ...current,
            chat: {
              ...current.chat,
              activeThreadId: viewing
                ? receipt.threadId
                : current.chat.activeThreadId,
              conversation: viewing
                ? appendMessage(
                    appendMessage(current.chat.conversation, receipt.user),
                    receipt.assistant,
                  )
                : current.chat.conversation,
              threads,
            },
          },
          streaming: nextStreaming,
        });
      }
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      return false;
    }
  },

  stop: async (turnId, options) => {
    const { snapshot, streaming, immediateQueueTarget } = get();
    const stream = streaming[turnId];
    const threadId = stream?.threadId ?? snapshot?.chat.activeThreadId ?? null;
    if (!options?.keepImmediateTarget && threadId) {
      const nextTargets = clearImmediateTarget(immediateQueueTarget, threadId);
      if (nextTargets !== immediateQueueTarget) {
        set({ immediateQueueTarget: nextTargets });
      }
    }
    const thread = snapshot?.chat.threads.find((item) => item.id === threadId);
    const isAcp = stream ? stream.engine === "omp" : thread?.agent === "omp";
    try {
      if (isAcp && threadId) {
        await api.acpCancel(threadId);
      } else {
        const stopped = await api.stopMessage(turnId);
        // The backend only cancels turns it still tracks; `false` means the
        // turn already ended, so no terminal event will arrive to clear a
        // stale local entry. Drop it here or 停止 leaves the UI stuck.
        if (!stopped) {
          const nextStreaming = { ...get().streaming };
          delete nextStreaming[turnId];
          set({ streaming: nextStreaming });
        }
      }
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      return false;
    }
  },

  enqueueMessage: (draft) => {
    const item: QueuedMessage = {
      ...draft,
      id: nextQueuedId(),
      createdAt: Date.now(),
    };
    set((state) => ({
      queuedMessages: enqueueQueuedItem(state.queuedMessages, item),
    }));
    return item;
  },

  removeQueuedMessage: (threadId, itemId) => {
    set((state) => {
      const result = removeQueuedItem(
        state.queuedMessages,
        state.immediateQueueTarget,
        threadId,
        itemId,
      );
      if (!result.removed) return state;
      return {
        queuedMessages: result.queues,
        immediateQueueTarget: result.targets,
      };
    });
  },

  clearQueuedMessages: (threadId) => {
    set((state) => {
      const cleared = clearThreadQueue(
        state.queuedMessages,
        state.immediateQueueTarget,
        threadId,
      );
      if (
        cleared.queues === state.queuedMessages &&
        cleared.targets === state.immediateQueueTarget
      ) {
        return state;
      }
      return {
        queuedMessages: cleared.queues,
        immediateQueueTarget: cleared.targets,
      };
    });
  },

  recallQueuedMessage: (threadId, itemId, stash) => {
    const { queuedMessages, immediateQueueTarget } = get();
    const stashItem: QueuedMessage | null = stash
      ? {
          ...stash,
          id: nextQueuedId(),
          createdAt: Date.now(),
        }
      : null;
    const result = recallQueued(
      queuedMessages,
      immediateQueueTarget,
      threadId,
      itemId,
      stashItem,
    );
    if (!result.recalled) return null;
    set({
      queuedMessages: result.queues,
      immediateQueueTarget: result.targets,
    });
    return result.recalled;
  },

  sendQueuedNow: async (threadId, itemId) => {
    const { queuedMessages, streaming, immediateQueueTarget } = get();
    const exists = (queuedMessages[threadId] ?? []).some(
      (item) => item.id === itemId,
    );
    if (!exists) return;
    const activeStream = Object.values(streaming).find(
      (stream) => stream.threadId === threadId,
    );
    if (!activeStream) {
      await dispatchQueuedItem(threadId, itemId);
      return;
    }
    set({
      immediateQueueTarget: setImmediateTarget(
        immediateQueueTarget,
        threadId,
        itemId,
      ),
    });
    const ok = await get().stop(activeStream.turnId, {
      keepImmediateTarget: true,
    });
    if (get().immediateQueueTarget[threadId] !== itemId) return;
    const stillStreaming = Object.values(get().streaming).some(
      (stream) => stream.threadId === threadId,
    );
    if (!stillStreaming) {
      await dispatchQueuedItem(threadId, itemId);
    } else if (!ok) {
      set((state) => ({
        immediateQueueTarget: clearImmediateTarget(
          state.immediateQueueTarget,
          threadId,
        ),
      }));
    }
  },

  toast: (kind, message) => {
    const text = message.trim();
    if (!text) return;
    // 委托 midou-ui 的全局通知队列：相同 id 替换旧通知（等价于旧版
    // 「同内容不堆叠」），error 类型保留「复制详情」动作入口。
    midouToast({
      id: `${kind}:${text}`,
      title: text,
      tone: TOAST_TONES[kind],
      duration: TOAST_DURATIONS[kind],
      ...(kind === "error"
        ? {
            action: {
              label: i18n.t("common.copyDetails"),
              onClick: () => {
                void copyText(text);
              },
            },
          }
        : {}),
    });
  },

  setComposerDraft: (draft) => set({ composerDraft: draft }),

  setLogsPaused: (paused) => set({ logsPaused: paused }),

  setCommandPaletteOpen: (open) => set({ commandPaletteOpen: open }),

  setSettingsSection: (settingsSection) => set({ settingsSection }),

  openSettingsSection: (settingsSection) => {
    set({ settingsSection });
    get().setPage("settings");
  },

  applyChat: (chat) => {
    const {
      snapshot,
      activeWorkspaceId,
      acpPermissions,
      queuedMessages,
      immediateQueueTarget,
    } = get();
    if (!snapshot) return;
    const validIds = new Set(chat.threads.map((thread) => thread.id));
    const pruned = pruneQueuesForThreads(
      queuedMessages,
      immediateQueueTarget,
      validIds,
    );
    // 会话被删除或移出列表时清掉它的待应答权限请求，侧边栏与顶栏徽章
    // 不再数幽灵信号；请求仍在队列里的线程原引用保留。
    const kept = acpPermissions.filter((item) => validIds.has(item.threadId));
    // 项目选择 = 活跃 omp 会话的项目：composer 选择器显示的就是它，新建会话
    // 也用它。打开/新建/移动会话后同步，界面不再出现「显示 A、发往 B」。
    set({
      snapshot: { ...snapshot, chat },
      acpPermissions: kept.length === acpPermissions.length ? acpPermissions : kept,
      activeWorkspaceId: selectedWorkspaceForChat(
        chat,
        snapshot.workspaces,
        activeWorkspaceId,
      ),
      ...(pruned.queues !== queuedMessages
        ? { queuedMessages: pruned.queues }
        : {}),
      ...(pruned.targets !== immediateQueueTarget
        ? { immediateQueueTarget: pruned.targets }
        : {}),
    });
  },

  startNewChat: async (workspaceId, agent) => {
    const { snapshot, activeWorkspaceId, chatMode } = get();
    // 引擎归属缺省跟随当前模式：code 视图新建的会话直接归 omp。
    const resolvedAgent = agent ?? chatMode;
    // undefined 才回退到选中项目；null 是明确无项目。Mina 会话与项目无关：
    // 归属为 mina 时强制无项目，⌘N / 命令面板的新建也不会带上项目。
    const resolvedWorkspaceId =
      resolvedAgent === "mina"
        ? null
        : workspaceId === undefined
          ? validWorkspaceId(snapshot?.workspaces ?? [], activeWorkspaceId)
          : workspaceId;
    try {
      const chat = await api.newChat(resolvedWorkspaceId, resolvedAgent);
      // applyChat 把项目选择同步到新 omp 会话的项目（含显式「无项目」）。
      get().applyChat(chat);
      set({ page: "chat" });
      requestAnimationFrame(() =>
        window.dispatchEvent(new Event("mina:focus-composer")),
      );
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      return false;
    }
  },

  selectPageForThread: async (threadId) => {
    try {
      const chat = await api.openChat(threadId);
      get().applyChat(chat);
      set({ page: "chat" });
      return true;
    } catch (error) {
      get().toast("error", errorMessage(error));
      return false;
    }
  },

  chatMode: "mina",
  setChatMode: (mode) => set({ chatMode: mode }),

  // 模式切换 = 视图切换：落到目标模式列表里最近更新的一条会话；没有就经后端
  // 新建空白草稿，让后端 active thread 跟视图一起归空——只清前端会留下「视图
  // 为空、后端仍指向上一模式会话」的分叉，下一次发送就落进用户没打开的对话。
  // 流式会话不中断——它留在自己的列表里继续跑；打开/建草稿失败回滚模式。
  switchChatMode: async (next) => {
    const { chatMode, snapshot } = get();
    if (next === chatMode) return;
    const prev = chatMode;
    set({ chatMode: next });
    const chat = snapshot?.chat;
    if (!chat) return;
    const latest = chat.threads
      .filter(
        (thread) =>
          threadHasContent(thread) && (next === "omp") === (thread.agent === "omp"),
      )
      .sort((a, b) => b.updatedAt - a.updatedAt)[0];
    if (latest) {
      const ok = await get().selectPageForThread(latest.id);
      if (!ok) set({ chatMode: prev });
      return;
    }
    const ok = await get().startNewChat(undefined, next);
    if (!ok) set({ chatMode: prev });
  },
}));

function validPage(page: string): page is PageId {
  return ["chat", "resources", "settings"].includes(page);
}
