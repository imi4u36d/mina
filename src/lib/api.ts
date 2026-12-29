// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  AdultFlag,
  AppSnapshot,
  AttachmentPick,
  ChatPermissionMode,
  ChatSnapshot,
  DownloadTask,
  DraftOptions,
  EngineConfig,
  EngineThroughput,
  EngineView,
  GatewayView,
  LogLine,
  ModelRow,
  ModelSettingField,
  OmlxModelSettings,
  OmlxSettingsResult,
  OmpModelCatalog,
  OmpOutput,
  OmpStatus,
  HubPage,
  HubRepo,
  PackIndexView,
  PackTaskView,
  Persona,
  PersonaDraft,
  ProviderDefaults,
  ProviderDefaultRole,
  ProviderDraft,
  ProviderPreset,
  ProviderTestResult,
  ProviderView,
  SelfIdentity,
  TrayIconMode,
  UpstreamStatus,
  UserAttachment,
  MetricsSnapshot,
  RepoInstall,
  RuntimeView,
  SendReceipt,
  Settings,
  Tuning,
  VoiceDraft,
  VoicePreset,
  Workspace,
} from "./types";

export type FullscreenMode = "none" | "native";

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    const message =
      typeof error === "string"
        ? error
        : error instanceof Error
          ? error.message
          : JSON.stringify(error);
    throw new Error(message);
  }
}

export const api = {
  bootstrap: () => call<AppSnapshot>("bootstrap"),
  refresh: () => call<AppSnapshot>("refresh"),
  appInfo: () =>
    call<{ version: string; supportDir: string; logsDir: string; startedAt: number }>(
      "app_info",
    ),

  systemMemory: () =>
    call<{ usedBytes: number; totalBytes: number }>("system_memory_usage"),

  updateSettings: (settings: Settings) =>
    call<Settings>("update_settings", { settings }),

  providers: () => call<ProviderView[]>("providers"),
  providerPresets: () => call<ProviderPreset[]>("provider_presets"),
  saveProvider: (draft: ProviderDraft) =>
    call<ProviderView[]>("save_provider", { draft }),
  deleteProvider: (id: string) =>
    call<ProviderView[]>("delete_provider", { id }),
  testProvider: (id: string) =>
    call<ProviderTestResult>("test_provider", { id }),
  refreshProviderModels: (id: string) =>
    call<ProviderView[]>("refresh_provider_models", { id }),
  setProviderDefault: (
    role: ProviderDefaultRole,
    providerId: string | null,
    modelId: string | null,
  ) =>
    call<ProviderDefaults>("set_provider_default", {
      role,
      providerId,
      modelId,
    }),

  engines: () => call<EngineView[]>("engines"),
  refreshPacks: () => call<EngineView[]>("refresh_packs"),
  hubSearch: (args: {
    query: string;
    sort: string;
    format: string;
    page: number;
    source: string;
  }) => call<HubPage>("hub_search", args),
  hubRepo: (repo: string, source?: string) =>
    call<HubRepo>("hub_repo", { repo, source: source ?? null }),
  packIndex: (force = false) => call<PackIndexView>("pack_index", { force }),
  packTasks: () => call<PackTaskView[]>("pack_tasks"),
  checkUpstream: (force = false) =>
    call<UpstreamStatus[]>("check_upstream_updates", { force }),
  installPack: (engine: string, version: string) =>
    call<PackTaskView>("install_pack", { engine, version }),
  cancelPackInstall: (id: string) => call<void>("cancel_pack_install", { id }),
  removePack: (engine: string, version: string) =>
    call<void>("remove_pack", { engine, version }),
  startEngine: (engine: string, model?: string | null) =>
    call<RuntimeView>("start_engine", { engine, model: model ?? null }),
  stopEngine: (engine: string) => call<void>("stop_engine", { engine }),
  restartEngine: (engine: string, model?: string | null) =>
    call<RuntimeView>("restart_engine", { engine, model: model ?? null }),
  activateEngine: (engine: string, model?: string | null) =>
    call<RuntimeView>("activate_engine", { engine, model: model ?? null }),
  switchModel: (engine: string, model: string) =>
    call<RuntimeView>("switch_model", { engine, model }),
  updateEngineConfig: (patch: {
    engine: string;
    enabled?: boolean;
    autoStart?: boolean;
    port?: number;
    lastModel?: string;
    tuning?: Tuning;
    makeDefault?: boolean;
  }) => call<EngineView>("update_engine_config", patch),
  setEngineTuning: (engine: string, tuning: Tuning) =>
    call<EngineConfig>("set_engine_tuning", { engine, tuning }),
  setDefaultEngine: (engine: string) =>
    call<void>("set_default_engine", { engine }),
  setImageModel: (engine: string, model: string) =>
    call<void>("set_image_model", { engine, model }),
  synthesizeSpeech: (args: {
    text: string;
    instructions?: string | null;
    voice?: string | null;
    seed?: number | null;
  }) =>
    call<string>("synthesize_speech", {
      text: args.text,
      instructions: args.instructions ?? null,
      voice: args.voice ?? null,
      seed: args.seed ?? null,
    }),
  playSpeech: (path: string) => call<void>("play_speech", { path }),
  stopSpeech: () => call<boolean>("stop_speech"),

  models: (engine: string) => call<ModelRow[]>("models", { engine }),
  allModels: () => call<ModelRow[]>("all_models"),
  deleteModel: (engine: string, model: string) =>
    call<void>("delete_model", { engine, model }),
  draftOptions: (engine: string, model: string) =>
    call<DraftOptions>("draft_options", { engine, model }),
  setDraftAssignment: (engine: string, model: string, choice: string) =>
    call<EngineView>("set_draft_assignment", { engine, model, choice }),

  // oMLX owns its per-model settings; these read and write that store rather
  // than a MINA copy. See docs/model-settings.md.
  omlxModelSettings: (engine: string) =>
    call<OmlxModelSettings[]>("omlx_model_settings", { engine }),
  updateOmlxModelSettings: (engine: string, model: string, patch: Record<string, unknown>) =>
    call<OmlxSettingsResult>("update_omlx_model_settings", { engine, model, patch }),
  resetOmlxModelSettings: (engine: string, model: string) =>
    call<OmlxSettingsResult>("reset_omlx_model_settings", { engine, model }),

  // The engines without a settings API of their own store these in
  // engines.json and apply them as launch arguments.
  modelSettingsFields: (engine: string, model: string) =>
    call<ModelSettingField[]>("model_settings_fields", { engine, model }),
  updateModelSettings: (engine: string, model: string, patch: Record<string, unknown>) =>
    call<ModelSettingField[]>("update_model_settings", { engine, model, patch }),
  resetModelSettings: (engine: string, model: string) =>
    call<ModelSettingField[]>("reset_model_settings", { engine, model }),

  downloadModel: (
    engine: string,
    repo: string,
    variant?: string | null,
    companion?: string | null,
    source?: string | null,
    update?: boolean | null,
  ) =>
    call<DownloadTask>("download_model", {
      engine,
      repo,
      variant: variant ?? null,
      companion: companion ?? null,
      source: source ?? null,
      update: update ?? null,
    }),
  downloadDraft: (
    repo: string,
    variant?: string | null,
    source?: string | null,
    update?: boolean | null,
  ) =>
    call<DownloadTask>("download_draft", {
      repo,
      variant: variant ?? null,
      source: source ?? null,
      update: update ?? null,
    }),
  downloadSharedModel: (
    engines: string[],
    repo: string,
    variant?: string | null,
    companion?: string | null,
    source?: string | null,
    update?: boolean | null,
  ) =>
    call<DownloadTask>("download_shared_model", {
      engines,
      repo,
      variant: variant ?? null,
      companion: companion ?? null,
      source: source ?? null,
      update: update ?? null,
    }),
  repoInstalls: (repo: string) =>
    call<RepoInstall[]>("repo_installs", { repo }),
  deleteSharedModel: (repo: string) =>
    call<void>("delete_shared_model", { repo }),
  sharedModels: () =>
    call<{ repo: string; engines: string[]; bytes: number }[]>("shared_models"),
  downloadTasks: () => call<DownloadTask[]>("download_tasks"),
  pauseDownload: (id: string) => call<void>("pause_download", { id }),
  resumeDownload: (id: string) => call<DownloadTask>("resume_download", { id }),
  cancelDownload: (id: string) => call<void>("cancel_download", { id }),
  removeDownload: (id: string) => call<void>("remove_download", { id }),

  metrics: () => call<MetricsSnapshot>("metrics"),
  engineThroughput: (engine: string) =>
    call<EngineThroughput | null>("engine_throughput", { engine }),
  chatSnapshot: () => call<ChatSnapshot>("chat_snapshot"),
  newChat: (workspaceId?: string | null, agent?: "mina" | "omp") =>
    call<ChatSnapshot>("new_chat", {
      workspaceId: workspaceId ?? null,
      agent: agent ?? null,
    }),
  openChat: (threadId: string) =>
    call<ChatSnapshot>("open_chat", { threadId }),
  deleteChat: (threadId: string) =>
    call<ChatSnapshot>("delete_chat", { threadId }),
  renameChat: (threadId: string, title: string) =>
    call<ChatSnapshot>("rename_chat", { threadId, title }),
  pinChat: (threadId: string, pinned: boolean) =>
    call<ChatSnapshot>("pin_chat", { threadId, pinned }),
  moveChat: (threadId: string, workspaceId?: string | null) =>
    call<ChatSnapshot>("move_chat", {
      threadId,
      workspaceId: workspaceId ?? null,
    }),
  setChatPersona: (threadId: string, personaId: string) =>
    call<ChatSnapshot>("set_chat_persona", {
      threadId,
      personaId,
    }),
  setChatVoice: (threadId: string, enabled: boolean) =>
    call<ChatSnapshot>("set_chat_voice", { threadId, enabled }),
  setChatAgent: (threadId: string, agent: "mina" | "omp") =>
    call<ChatSnapshot>("set_chat_agent", { threadId, agent }),
  setChatPermissionMode: (threadId: string, mode: ChatPermissionMode) =>
    call<ChatSnapshot>("set_chat_permission_mode", { threadId, mode }),
  clearChat: () => call<ChatSnapshot>("clear_chat"),
  sendMessage: (args: {
    engine: string;
    model: string;
    text: string;
    images?: string[];
    files?: UserAttachment[];
    workspaceId?: string | null;
    personaId?: string | null;
    voiceReplies?: boolean;
    threadId?: string | null;
  }) =>
    call<SendReceipt>("send_message", {
      ...args,
      files: args.files ?? [],
      personaId: args.personaId ?? null,
      voiceReplies: args.voiceReplies ?? null,
      threadId: args.threadId ?? null,
    }),
  generateVideo: (args: {
    engine: string;
    model: string;
    prompt: string;
    images?: string[];
    workspaceId?: string | null;
    threadId?: string | null;
  }) =>
    call<SendReceipt>("generate_video", {
      ...args,
      threadId: args.threadId ?? null,
    }),
  stopMessage: (turnId: string) => call<boolean>("stop_message", { turnId }),

  // omp coding-agent sessions over ACP.
  acpSend: (
    workspaceId: string | null,
    text: string,
    images?: string[],
    files?: UserAttachment[],
    threadId?: string | null,
  ) =>
    call<SendReceipt>("acp_send", {
      workspaceId,
      text,
      images: images ?? [],
      files: files ?? [],
      threadId: threadId ?? null,
    }),
  acpCancel: (threadId: string) => call<void>("acp_cancel", { threadId }),
  acpStop: (threadId: string) => call<void>("acp_stop", { threadId }),
  acpRespondPermission: (
    threadId: string,
    requestId: number,
    optionId: string | null,
  ) =>
    call<void>("acp_respond_permission", {
      threadId,
      requestId,
      optionId,
    }),
  ompModels: () => call<OmpModelCatalog>("acp_models"),
  acpSetModel: (threadId: string, model: string) =>
    call<string>("acp_set_model", { threadId, model }),

  logs: (limit?: number) => call<LogLine[]>("logs", { limit: limit ?? 400 }),
  clearLogs: (source?: string | null) =>
    call<void>("clear_logs", { source: source ?? null }),

  workspaces: () => call<Workspace[]>("workspaces"),
  addWorkspace: (path: string) =>
    call<Workspace[]>("add_workspace", { path }),
  chooseWorkspace: () => call<Workspace[] | null>("choose_workspace"),
  removeWorkspace: (id: string) =>
    call<Workspace[]>("remove_workspace", { id }),
  pinWorkspace: (id: string, pinned: boolean) =>
    call<Workspace[]>("pin_workspace", { id, pinned }),
  workspaceBranch: (path: string) =>
    call<string | null>("workspace_branch", { path }),

  gatewayInfo: () => call<GatewayView>("gateway_info"),
  restartGateway: (port?: number) =>
    call<GatewayView>("restart_gateway", { port: port ?? null }),

  pickImages: () => call<string[]>("pick_images"),
  pickAttachments: () => call<AttachmentPick[]>("pick_attachments"),
  imageDataUrl: (path: string) => call<string>("image_data_url", { path }),
  savePastedImage: (dataUrl: string) =>
    call<string>("save_pasted_image", { dataUrl }),
  savePastedText: (text: string, ext: string) =>
    call<string>("save_pasted_text", { text, ext }),
  saveImageAs: (path: string) =>
    call<string | null>("save_image_as", { path }),
  saveDroppedFile: (name: string, dataUrl: string) =>
    call<string>("save_dropped_file", { name, dataUrl }),
  pasteImageFromClipboard: () =>
    call<string | null>("paste_image_from_clipboard"),
  setLaunchAtLogin: (enabled: boolean) =>
    call<void>("set_launch_at_login", { enabled }),
  setTrayIcon: (mode: TrayIconMode) => call<void>("set_tray_icon", { mode }),
  openPath: (path: string) => call<void>("open_path", { path }),
  revealPath: (path: string) => call<void>("reveal_path", { path }),
  deleteMedia: (path: string) => call<ChatSnapshot>("delete_media", { path }),
  adultFlags: () => call<Record<string, AdultFlag>>("adult_flags"),
  fullscreenMode: () => call<FullscreenMode>("fullscreen_mode"),

  personas: () => call<Persona[]>("personas"),
  createPersona: (draft: PersonaDraft) =>
    call<Persona[]>("create_persona", { draft }),
  updatePersona: (id: string, draft: PersonaDraft) =>
    call<Persona[]>("update_persona", { id, draft }),
  duplicatePersona: (id: string) =>
    call<Persona[]>("duplicate_persona", { id }),
  deletePersona: (id: string) => call<Persona[]>("delete_persona", { id }),
  restoreBuiltinPersonas: () => call<Persona[]>("restore_builtin_personas"),
  resetPersona: (id: string) => call<Persona[]>("reset_persona", { id }),

  voices: () => call<VoicePreset[]>("voices"),
  createVoice: (draft: VoiceDraft) => call<VoicePreset[]>("create_voice", { draft }),
  updateVoice: (id: string, draft: VoiceDraft) =>
    call<VoicePreset[]>("update_voice", { id, draft }),
  duplicateVoice: (id: string) => call<VoicePreset[]>("duplicate_voice", { id }),
  deleteVoice: (id: string) => call<VoicePreset[]>("delete_voice", { id }),
  restoreBuiltinVoices: () => call<VoicePreset[]>("restore_builtin_voices"),
  resetVoice: (id: string) => call<VoicePreset[]>("reset_voice", { id }),
  selectVoice: (id: string) => call<Settings>("select_voice", { id }),

  saveIdentityImage: (path: string) => call<string>("save_identity_image", { path }),
  setIdentityReference: (args: {
    personaId: string;
    path: string;
    seed?: number | null;
    model?: string | null;
    setPrimary?: boolean;
  }) =>
    call<{ path: string; identity: SelfIdentity; personaId: string }>(
      "set_identity_reference",
      {
        personaId: args.personaId,
        path: args.path,
        seed: args.seed ?? null,
        model: args.model ?? null,
        setPrimary: args.setPrimary ?? true,
      },
    ),
  generateIdentityPortrait: (args: {
    personaId?: string | null;
    prompt?: string | null;
    seed?: number | null;
    model?: string | null;
    useExistingReference?: boolean;
    referenceImages?: string[] | null;
  }) =>
    call<{ path: string; seed: number; model: string; usedReference: boolean }>(
      "generate_identity_portrait",
      {
        personaId: args.personaId ?? null,
        prompt: args.prompt ?? null,
        seed: args.seed ?? null,
        model: args.model ?? null,
        useExistingReference: args.useExistingReference ?? false,
        referenceImages: args.referenceImages ?? null,
      },
    ),

  // omp coding-agent CLI: detection, one-shot install, delegated updates.
  ompStatus: () => call<OmpStatus>("omp_status"),
  ompInstall: () => call<OmpStatus>("omp_install"),
  ompCheckUpdate: () => call<OmpOutput>("omp_check_update"),
  ompUpdate: () => call<OmpOutput>("omp_update"),
};

export function on<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(event, (message) => handler(message.payload));
}

export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  try {
    return JSON.stringify(error);
  } catch {
    return String(error);
  }
}
