// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// MINA 是一个只围绕模型提供商工作的对话 agent：顶层为对话、资源目录与设置。
export type PageId = "chat" | "resources" | "settings";

/// Where the app shows an icon outside its window.
export type TrayIconMode = "dock" | "dock+menubar";

/// Detection result for the omp coding-agent CLI (src-tauri/src/omp.rs).
export interface OmpStatus {
  installed: boolean;
  path: string | null;
  version: string | null;
  /// True while an install or update holds the process-level lock, so the UI
  /// can show a running operation after a remount.
  busy: boolean;
  /// Why an existing candidate failed to run; null when the scan was clean.
  note: string | null;
}

/// Captured output of a delegated `omp update` / `omp update --check` run.
export interface OmpOutput {
  exitCode: number | null;
  stdout: string;
  stderr: string;
}

export interface Settings {
  appearance: "system" | "light" | "dark";
  accentPreset: string;
  accentSeed: number | null;
  gatewayPort: number;
  autoStartEngine: boolean;
  launchAtLogin: boolean;
  /// `"dock"` shows only the Dock icon; `"dock+menubar"` also shows one in the
  /// macOS menu bar.
  trayIcon: TrayIconMode;
  defaultEngine: string | null;
  defaultModel: string | null;
  temperature: number;
  topP: number;
  topK: number;
  minP: number;
  presencePenalty: number;
  repetitionPenalty: number;
  maxTokens: number;
  thinkingMode: "off" | "on";
  reasoningEffort: "low" | "medium" | "high" | "xhigh";
  systemPrompt: string;
  hfEndpoint: string;
  hfToken: string;
  hubSource: string;
  chatColumnWidth: number;
  /// 对话页侧边栏宽度（px）；右缘拖拽调整，后端 clamp 到 180–320。
  sidebarWidth: number;
  lastPage: PageId;
  reduceMotion: boolean;
  /// 资源目录里 18+ 标记产物是否打码显示；后端默认开启。
  mosaicAdult: boolean;
  settingsVersion: number;
  defaultPersonaId: string | null;
  activeVoiceId: string | null;
  speechStyle: string;
}

export interface SelfIdentity {
  name: string;
  genderAge: string;
  body: string;
  appearance: string;
  style: string;
  imagePrompt: string;
  imageSeed: number | null;
  imageModel: string | null;
  referenceImages: string[];
}

export interface Persona {
  id: string;
  name: string;
  tagline: string;
  icon: string;
  systemPrompt: string;
  temperature: number | null;
  topP: number | null;
  topK: number | null;
  minP: number | null;
  presencePenalty: number | null;
  repetitionPenalty: number | null;
  thinkingMode: "off" | "on" | null;
  reasoningEffort: "low" | "medium" | "high" | "xhigh" | null;
  identity: SelfIdentity;
  builtin: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface PersonaDraft {
  name: string;
  tagline: string;
  icon: string;
  systemPrompt: string;
  temperature: number | null;
  topP: number | null;
  topK: number | null;
  minP: number | null;
  presencePenalty: number | null;
  repetitionPenalty: number | null;
  thinkingMode: "off" | "on" | null;
  reasoningEffort: "low" | "medium" | "high" | "xhigh" | null;
  identity?: SelfIdentity;
}

export type VoiceGender = "female" | "male" | "other";

export interface VoicePreset {
  id: string;
  name: string;
  gender: VoiceGender | string;
  tagline: string;
  style: string;
  voice: string | null;
  seed: number | null;
  sampleText: string;
  builtin: boolean;
  createdAt: number;
  updatedAt: number;
}

export interface VoiceDraft {
  name: string;
  gender: VoiceGender | string;
  tagline: string;
  style: string;
  voice: string | null;
  seed: number | null;
  sampleText: string;
}

export interface PackView {
  id: string;
  version: string;
  root: string;
  source: "user" | "override" | "vendor" | "bundle";
  removable: boolean;
}

/// What the engine owes on the requests it is serving right now. The lifetime
/// averages on `RuntimeView` say how fast the engine has been going; these say
/// what is still ahead, which is the only way to estimate a wait.
export interface EngineThroughput {
  liveDecodeTps: number | null;
  /// True when `liveDecodeTps` is a rate measured over time from the engine's
  /// cumulative counters, not a last-request rate that happens to be labelled
  /// live. Consumers that need "right now" require this flag.
  liveDecodeMeasured: boolean;
  livePrefillTps: number | null;
  /// The engine's most recently measured prefill rate, whether or not a
  /// prefill is running. Used to keep the last number on the overview card
  /// after the request moves on to decode.
  lastPrefillTps: number | null;
  pendingPrefillTokens: number;
  pendingOutputTokens: number | null;
  waitingRequests: number;
  takenAt: number;
}

export interface RuntimeView {
  state: "stopped" | "starting" | "loading" | "ready" | "unreachable" | "failed";
  phase: string | null;
  pid: number | null;
  port: number | null;
  model: string | null;
  startedAt: number | null;
  error: string | null;
  version: string | null;
  /// Background helper process (currently the resident image runtime).
  auxiliary: boolean;
  loadedModels: string[];
  activeRequests: number | null;
  waitingRequests: number | null;
  memoryBytes: number | null;
  peakMemoryBytes: number | null;
  contextWindow: number | null;
  contextTokens: number | null;
  avgDecodeTps: number | null;
  avgPrefillTps: number | null;
  chip: string | null;
  unifiedMemoryBytes: number | null;
  draftAcceptance: number | null;
  cacheHitRate: number | null;
  throughput: EngineThroughput | null;
}

export interface ModelRow {
  id: string;
  engine: string;
  name: string;
  path: string;
  bytes: number;
  modified: number;
  quantization: string | null;
  family: string | null;
  capabilities: string[];
  shared: boolean;
}

export type ProviderProtocol = "openai" | "anthropic";
export type ProviderModelCapability =
  | "chat"
  | "vision"
  | "tool-use"
  | "reasoning"
  | "speech"
  | "audio"
  | "image"
  | "video";
export type ProviderDefaultRole = "chat" | "speech" | "image" | "video";

export interface ProviderModel {
  id: string;
  name: string;
  capabilities: ProviderModelCapability[] | string[];
  contextWindow: number | null;
  maxOutputTokens: number | null;
  /** True when the user added this model manually rather than discovering it. */
  manual?: boolean;
}

export interface ProviderView {
  id: string;
  name: string;
  template: string;
  protocol: ProviderProtocol | string;
  baseUrl: string;
  enabled: boolean;
  hasApiKey: boolean;
  apiKeyHint: string | null;
  extraHeaders: Record<string, string>;
  sendExtraSampling: boolean;
  models: ProviderModel[];
  active: boolean;
  lastModel: string | null;
}

export interface ProviderDraft {
  id?: string | null;
  name: string;
  template: string;
  protocol: ProviderProtocol | string;
  baseUrl: string;
  apiKey?: string | null;
  clearApiKey?: boolean;
  extraHeaders: Record<string, string>;
  sendExtraSampling: boolean;
  enabled: boolean;
  models: ProviderModel[];
}

export interface ProviderPreset {
  id: string;
  name: string;
  protocol: ProviderProtocol | string;
  baseUrl: string;
  requiresApiKey: boolean;
  description: string;
}

export interface ProviderTestResult {
  ok: boolean;
  status: number;
  latencyMs: number;
  modelCount: number;
  message: string;
}

export interface ProviderTarget {
  providerId: string;
  modelId: string;
}

export interface ProviderDefaults {
  chat: ProviderTarget | null;
  speech: ProviderTarget | null;
  image: ProviderTarget | null;
  video: ProviderTarget | null;
}

/// One oMLX model with the settings its page shows. oMLX stores these in its
/// own `model_settings.json`; MINA reads and writes that store.
export interface OmlxModelSettings {
  id: string;
  displayName: string | null;
  modelType: string | null;
  loaded: boolean;
  thinkingDefault: boolean | null;
  preserveThinkingDefault: boolean | null;
  reasoningEfforts: string[];
  contextLength: number | null;
  /// Whether the model can use the speculative settings, and why not when it
  /// cannot. oMLX computes this; guessing would show switches the engine
  /// refuses at load time.
  dflashCompatible: boolean;
  dflashCompatibilityReason: string | null;
  mtpCompatible: boolean;
  mtpCompatibilityReason: string | null;
  /// Every setting as oMLX stores it. Render what is known, ignore the rest, so
  /// an upstream addition is an unknown key rather than a failed decode.
  settings: Record<string, unknown> | null;
}

/// What a settings change did. Saving is not applying: a speculative setting
/// needs the model reloaded, and a busy engine defers that.
export interface OmlxSettingsResult {
  settings: Record<string, unknown> | null;
  requiresReload: boolean;
  autoUnloaded: boolean;
  autoReloaded: boolean;
  /// The engine was busy, so the settings are saved but the running model still
  /// uses the old ones.
  reloadDeferred: boolean;
}

/// One per-model setting for an engine that stores them in engines.json.
/// `flag` is null when that engine has no argument for it, which the page shows
/// as unavailable rather than hiding — a field that silently does nothing is
/// what this table exists to prevent.
export interface ModelSettingField {
  key: string;
  title: string;
  detail: string;
  boolean: boolean;
  value: unknown;
  flag: string | null;
}

export type DownloadSource = "huggingFace" | "hfMirror" | "modelScope";

export interface UpstreamRelease {
  version: string;
  tag: string;
  title: string | null;
  publishedAt: string | null;
  pageUrl: string;
  prerelease: boolean;
}

export interface UpstreamStatus {
  engine: string;
  repository: string;
  installed: string | null;
  latest: UpstreamRelease | null;
  status: "current" | "update" | "unavailable";
  error: string | null;
  checkedAt: number;
  cached: boolean;
}

export interface PackRelease {
  version: string;
  url: string;
  sha256: string;
  bytes: number;
  minMacos: string;
  notes: string;
}

export interface HubItem {
  id: string;
  downloads: number;
  likes: number;
  lastModified: string | null;
  pipelineTag: string | null;
  library: string | null;
  tags: string[];
  format: "gguf" | "mlx" | "unknown" | string;
  kind: "model" | "draft" | string;
  gated: boolean;
  bytes: number | null;
}

export interface HubPage {
  items: HubItem[];
  page: number;
  hasMore: boolean;
  source: string;
  error: string | null;
}

export interface HubFile {
  name: string;
  bytes: number;
  lfs: boolean;
}

export interface HubVariant {
  id: string;
  label: string;
  bytes: number;
  parts: number;
  missingParts: number;
}

export interface HubCompanionOption {
  id: string;
  label: string;
  bytes: number;
  recommended: boolean;
}

export interface HubCompanion {
  kind: "ngram" | string;
  label: string;
  required: boolean;
  options: HubCompanionOption[];
}

export interface HubRepo {
  id: string;
  format: "gguf" | "mlx" | "unknown" | string;
  kind: "model" | "draft" | string;
  size: number;
  files: HubFile[];
  variants: HubVariant[];
  companions: HubCompanion[];
  requiresVariant: boolean;
  gated: boolean;
  tags: string[];
  library: string | null;
  suggestedEngines: string[];
  error: string | null;
}

export interface PackIndexView {
  engines: Record<string, PackRelease[]>;
  installed: Record<string, string[]>;
  source: string;
  sourceNote: string | null;
  updatedAt: number;
  available: boolean;
  error: string | null;
  /// True when the remote index was served from a fresh local cache without a
  /// network attempt, so the caller knows it can refresh in the background.
  cached: boolean;
}

export interface PackTaskView {
  id: string;
  engine: string;
  version: string;
  state: "waiting" | "downloading" | "verifying" | "extracting" | "done" | "failed" | "cancelled";
  received: number;
  total: number;
  phase: string;
  error: string | null;
  startedAt: number;
}

export interface Recommendation {
  id: string;
  engine: string;
  name: string;
  detail: string;
  memoryGb: number;
  sizeGb: number;
  installed: boolean;
  repo: string;
  variant: string | null;
  quant: string | null;
}

export interface EngineView {
  id: string;
  name: string;
  summary: string;
  accent: string;
  adapter: string;
  defaultPort: number;
  minMacos: string;
  switchMode: "hot" | "restart";
  capabilities: string[];
  license: string | null;
  upstreamRepository: string | null;
  installed: PackView | null;
  installedVersions: PackView[];
  enabled: boolean;
  autoStart: boolean;
  lastModel: string | null;
  /// Last model loaded by the background image helper for this engine.
  imageModel: string | null;
  configuredPort: number | null;
  tuning: Tuning;
  draftAssignments: Record<string, string> | null;
  active: boolean;
  runtime: RuntimeView;
  models: ModelRow[];
  provider?: boolean;
}

export interface DraftOption {
  id: string;
  label: string;
  path: string;
  kind: string;
  bytes: number;
}

export interface DraftOptions {
  model: string;
  editable: boolean;
  note: string | null;
  automatic: DraftOption | null;
  options: DraftOption[];
  current: "auto" | "off" | "custom";
  selectedPath: string | null;
}

export interface ToolCall {
  id: string;
  name: string;
  arguments: string;
}

export interface ToolResult {
  callId: string;
  content: string;
}

export interface ToolActivity {
  callId: string;
  name: string;
  arguments: string;
  status: "running" | "done";
  result?: string;
}

export type AttachmentKind = "image" | "file" | "code";

export interface AttachmentPick {
  path: string;
  kind: AttachmentKind;
  name: string;
}

export interface UserAttachment {
  path: string;
  name: string;
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant" | "tool" | "system";
  content: string;
  model: string | null;
  personaId: string | null;
  createdAt: number | null;
  promptTokens: number | null;
  completionTokens: number | null;
  reasoningTokens: number | null;
  cachedTokens: number | null;
  finishReason: string | null;
  seconds: number | null;
  tokensPerSecond: number | null;
  firstTokenSeconds: number | null;
  thinkingSeconds: number | null;
  reasoning: string | null;
  streaming: boolean;
  interrupted: boolean;
  error: string | null;
  toolCalls: ToolCall[];
  toolResults: ToolResult[];
  toolProtocol: string | null;
  attachmentNames: string[];
  userImagePaths: string[];
  /// 文本/代码附件；旧历史文件可能缺少该字段。
  userFiles?: UserAttachment[];
  imagePaths: string[];
  imagePath: string | null;
  imageNote: string | null;
  imageSeed?: number | null;
  imageModel?: string | null;
  videoPath: string | null;
  videoNote: string | null;
  speechPaths: string[];
  speechPath: string | null;
  speechNote: string | null;
}

export type ChatPermissionMode = "ask" | "auto" | "full";

export interface ChatThread {
  id: string;
  title: string;
  updatedAt: number;
  pinnedAt: number | null;
  workspaceId: string | null;
  personaId: string | null;
  voiceReplies: boolean;
  /// 会话使用的对话引擎："mina" 走模型提供商；"omp" 通过 ACP 驱动 omp 编码 agent。
  agent?: "mina" | "omp";
  /// omp 权限模式："ask" 人工确认；"auto" 当前模型自动审批；"full" 自动放行。
  permissionMode?: ChatPermissionMode;
  /// 该 omp 会话选定的模型（ACP config option `model`）；缺省沿用 omp 配置默认值。
  ompModel?: string | null;
  messages: ChatMessage[];
}

/// omp ACP 会话暴露的一个模型选项。
export interface OmpModelOption {
  value: string;
  name: string;
  description: string | null;
}

/// omp 的模型目录：current 是 omp ACP 会话当前默认模型，可能已回退到 MINA 可用模型。
export interface OmpModelCatalog {
  current: string | null;
  options: OmpModelOption[];
}

/// omp 权限请求里的一个可选操作（allow_once / allow_always / reject_once / reject_always）。
export interface AcpPermissionOption {
  optionId: string;
  name: string;
  kind?: string;
}

/// omp ACP 会话在工具调用前发来的权限请求（acp://permission）。
export interface AcpPermissionRequest {
  threadId: string;
  requestId: number;
  title: string;
  options: AcpPermissionOption[];
}

/// 成人内容标记表条目：生成产物路径 → 打标时间（epoch 秒）。
export interface AdultFlag {
  flaggedAt: number;
}

export interface ChatSnapshot {
  threads: ChatThread[];
  activeThreadId: string | null;
  conversation: ChatMessage[];
}

/// 一条在输入框上方排队待发送的用户消息（按 threadId 分桶，FIFO 顺序）。
export interface QueuedMessage {
  id: string;
  threadId: string;
  text: string;
  images: string[];
  files: AttachmentPick[];
  agent: "mina" | "omp";
  videoMode: boolean;
  personaId: string | null;
  voiceReplies: boolean;
  createdAt: number;
}

export interface Workspace {
  path: string;
  name: string;
  sortIndex: number;
  pinnedAt: number | null;
}

export interface DownloadTask {
  id: string;
  engine: string;
  repo: string;
  variant: string | null;
  model: string;
  state:
    | "pending"
    | "downloading"
    | "paused"
    | "done"
    | "failed"
    | "cancelled";
  received: number;
  total: number;
  filesDone: number;
  filesTotal: number;
  destination: string;
  error: string | null;
  shared: string[] | null;
  source: DownloadSource | string | null;
  companion: string | null;
  dedicated: boolean;
  /// A DFlash2 draft head installed beside the models it serves.
  draft: boolean;
  /// This run diffs an installed copy and transfers only changed files.
  updating: boolean;
  /// "verifying" while local files are hashed to decide an update.
  phase: string;
  startedAt: number;
  updatedAt: number;
}

/// One local copy of a Hub repository, with the selection it was downloaded
/// with, so the model square can offer an incremental update.
export interface RepoInstall {
  engine: string | null;
  shared: boolean;
  destination: string;
  variant: string | null;
  companion: string | null;
  source: DownloadSource | string | null;
  complete: boolean;
  modified: number;
  /// Top-level file names of the installed copy.
  files: string[];
}

export interface Hardware {
  chip: string;
  cpuCores: number;
  memoryBytes: number;
  diskFreeBytes: number;
  platform: string;
}

export interface GatewayView {
  running: boolean;
  port: number;
  baseUrl: string;
  failure: string | null;
}

export interface RateSample {
  at: number;
  tps: number;
}

export interface RequestRecord {
  id: string;
  at: number;
  model: string;
  engine: string;
  protocol: string;
  client: string;
  promptTokens: number;
  completionTokens: number;
  cachedTokens: number;
  firstTokenMs: number | null;
  durationMs: number;
  decodeTps: number | null;
  finishReason: string | null;
  error: string | null;
}

export interface ActiveProgress {
  id: string;
  model: string;
  engine: string;
  protocol: string;
  /// The conversation this request belongs to, when it came from one.
  threadId: string | null;
  startedAt: number;
  enginePhase: string | null;
  tokens: number;
  elapsed: number;
  firstTokenSeconds: number | null;
  tps: number | null;
  /// Total prompt size to prefill; an estimate until the engine reports one.
  promptTokens: number | null;
  promptEstimated: boolean;
  /// Prompt tokens already processed, only when the engine reports it.
  promptProcessed: number | null;
}

export interface UsageDay {
  requests: number;
  promptTokens: number;
  completionTokens: number;
}

export interface MetricsSnapshot {
  recent: RequestRecord[];
  samples: RateSample[];
  active: ActiveProgress[];
  usage: { days: Record<string, UsageDay> };
  liveTps: number;
}

export interface LogLine {
  seq: number;
  at: number;
  source: string;
  level: "debug" | "info" | "warning" | "error" | string;
  text: string;
}

export interface AppSnapshot {
  version: string;
  supportDir: string;
  logsDir: string;
  hardware: Hardware;
  settings: Settings;
  engines: EngineView[];
  providerEngines: EngineView[];
  providers: ProviderView[];
  providerDefaults: ProviderDefaults;
  activeEngine: string | null;
  defaultEngine: string | null;
  chat: ChatSnapshot;
  workspaces: Workspace[];
  personas: Persona[];
  voices: VoicePreset[];
  downloads: DownloadTask[];
  gateway: GatewayView;
  metrics: MetricsSnapshot;
  logs: LogLine[];
  issues: string[];
  startedAt: number;
}

// Process-level knobs only. Every field here must reach the engine's command
// line or an HTTP call in src-tauri; a field the backend never reads is a
// switch the page renders and nothing honors. `Tuning` in engine/manifest.rs
// carries the matching guard.
//
// A setting that belongs to a model rather than to the process is not here —
// oMLX keeps those in its own store, read and written through the model page.
// See docs/model-settings.md.
export interface Tuning {
  mtp?: boolean | null;
  loadMtp?: boolean | null;
  mtpQuantBits?: number | null;
  dflash?: boolean | null;
  draftModel?: string | null;
  maxMemory?: string | null;
  maxContext?: string | null;
  languageOnly?: boolean | null;
  idleReleaseOff?: boolean | null;
  pleMemory?: string | null;
  pleSsdOffload?: boolean | null;
  extraArguments?: string | null;
  prefixCacheDiskGb?: number | null;
}

export interface EngineConfig {
  enabled: boolean;
  version: string | null;
  port: number | null;
  lastModel: string | null;
  autoStart: boolean;
  tuning: Tuning | null;
  draftAssignments: Record<string, string> | null;
}

export interface SendReceipt {
  threadId: string;
  turnId: string;
  workspaceId?: string | null;
  personaId?: string | null;
  user: ChatMessage;
  assistant: ChatMessage;
}
