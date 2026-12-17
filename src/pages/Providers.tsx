// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { Icon, type IconName } from "../components/Icon";
import {
  Button,
  Empty,
  Field,
  IconButton,
  Input,
  Modal,
  PanelToolbar,
  Pill,
  Row,
  Segmented,
  Select,
  Switch,
  Tag,
  Textarea,
  cx,
} from "../components/ui";
import { api, errorMessage } from "../lib/api";
import type {
  ProviderDefaultRole,
  ProviderDefaults,
  ProviderDraft,
  ProviderModel,
  ProviderModelCapability,
  ProviderPreset,
  ProviderProtocol,
  ProviderTestResult,
  ProviderTarget,
  ProviderView,
} from "../lib/types";
import { useApp } from "../store";

type Translator = ReturnType<typeof useTranslation>["t"];

const EMPTY_PROVIDERS: ProviderView[] = [];
const EMPTY_DEFAULTS: ProviderDefaults = {
  chat: null,
  speech: null,
  image: null,
  video: null,
};
const DEFAULT_ROLES: readonly ProviderDefaultRole[] = [
  "chat",
  "speech",
  "image",
  "video",
];
const PROVIDER_CAPABILITIES: readonly ProviderModelCapability[] = [
  "chat",
  "vision",
  "tool-use",
  "reasoning",
  "speech",
  "audio",
  "image",
  "video",
];
const ROLE_CAPABILITIES: Record<
  ProviderDefaultRole,
  readonly ProviderModelCapability[]
> = {
  chat: ["chat"],
  speech: ["speech", "audio"],
  image: ["image"],
  video: ["video"],
};
const TEMPLATE_IDS = [
  "openai",
  "mimi-local",
  "anthropic",
  "deepseek",
  "openrouter",
  "gemini",
  "ollama",
  "lmstudio",
  "siliconflow",
  "custom",
] as const;

const FALLBACK_PRESETS: readonly ProviderPreset[] = [
  {
    id: "openai",
    name: "OpenAI",
    protocol: "openai",
    baseUrl: "https://api.openai.com/v1",
    requiresApiKey: true,
    description: "",
  },
  {
    id: "mimi-local",
    name: "本机 MIMI",
    protocol: "openai",
    baseUrl: "http://127.0.0.1:9000/v1",
    requiresApiKey: false,
    description: "",
  },
  {
    id: "anthropic",
    name: "Anthropic",
    protocol: "anthropic",
    baseUrl: "https://api.anthropic.com/v1",
    requiresApiKey: true,
    description: "",
  },
  {
    id: "deepseek",
    name: "DeepSeek",
    protocol: "openai",
    baseUrl: "https://api.deepseek.com/v1",
    requiresApiKey: true,
    description: "",
  },
  {
    id: "openrouter",
    name: "OpenRouter",
    protocol: "openai",
    baseUrl: "https://openrouter.ai/api/v1",
    requiresApiKey: true,
    description: "",
  },
  {
    id: "gemini",
    name: "Gemini",
    protocol: "openai",
    baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
    requiresApiKey: true,
    description: "",
  },
  {
    id: "ollama",
    name: "Ollama",
    protocol: "openai",
    baseUrl: "http://127.0.0.1:11434/v1",
    requiresApiKey: false,
    description: "",
  },
  {
    id: "lmstudio",
    name: "LM Studio",
    protocol: "openai",
    baseUrl: "http://127.0.0.1:1234/v1",
    requiresApiKey: false,
    description: "",
  },
  {
    id: "siliconflow",
    name: "SiliconFlow",
    protocol: "openai",
    baseUrl: "https://api.siliconflow.cn/v1",
    requiresApiKey: true,
    description: "",
  },
  {
    id: "custom",
    name: "Custom",
    protocol: "openai",
    baseUrl: "",
    requiresApiKey: false,
    description: "",
  },
];

const PROVIDER_MARKS: Record<string, { icon: IconName; color: string }> = {
  openai: { icon: "spark", color: "#10a37f" },
  "mimi-local": { icon: "terminal", color: "#fb923c" },
  anthropic: { icon: "globe", color: "#d97757" },
  deepseek: { icon: "bolt", color: "#6f8cff" },
  openrouter: { icon: "transfer", color: "#8b7cf6" },
  gemini: { icon: "spark", color: "#6ea8fe" },
  ollama: { icon: "terminal", color: "#a78bfa" },
  lmstudio: { icon: "chip", color: "#38bdf8" },
  siliconflow: { icon: "bolt", color: "#a78bfa" },
  custom: { icon: "sliders", color: "#94a3b8" },
};

const CAPABILITY_ICONS: Record<ProviderModelCapability, IconName> = {
  chat: "chat",
  vision: "eye",
  "tool-use": "tool",
  reasoning: "spark",
  speech: "speaker",
  audio: "speaker",
  image: "image",
  video: "film",
};

const EMPTY_MODEL: ProviderModel = {
  id: "",
  name: "",
  capabilities: ["chat"],
  contextWindow: null,
  maxOutputTokens: null,
};

interface ProviderFormState {
  name: string;
  template: string;
  protocol: ProviderProtocol;
  baseUrl: string;
  apiKey: string;
  clearApiKey: boolean;
  extraHeadersText: string;
  sendExtraSampling: boolean;
  enabled: boolean;
  models: ProviderModel[];
}

interface EditorSession {
  provider: ProviderView | null;
  template: string | null;
  session: number;
}

interface ModelEditorState {
  originalId: string | null;
  model: ProviderModel;
}

type TestFeedback = Pick<ProviderTestResult, "ok" | "message" | "latencyMs">;

function cloneModel(model: ProviderModel): ProviderModel {
  return {
    id: model.id,
    name: model.name,
    capabilities: [...model.capabilities],
    contextWindow: model.contextWindow,
    maxOutputTokens: model.maxOutputTokens,
    manual: model.manual,
  };
}

function normalizeProtocol(protocol?: string | null): ProviderProtocol {
  return protocol === "anthropic" ? "anthropic" : "openai";
}

function protocolLabel(protocol: string, t: Translator): string {
  return protocol === "anthropic"
    ? t("protocols.anthropic")
    : t("protocols.openai");
}

function roleLabel(role: ProviderDefaultRole, t: Translator): string {
  return t(`roles.${role}`);
}

function capabilityLabel(capability: string, t: Translator): string {
  return t(`capabilities.${capability}`, { defaultValue: capability });
}

function localizedPresetName(preset: ProviderPreset, t: Translator): string {
  return t(`templates.${preset.id}.name`, {
    defaultValue: preset.name || preset.id,
  });
}

function localizedPresetDescription(
  preset: ProviderPreset,
  t: Translator,
): string {
  const fallback =
    preset.description || t("templates.fallbackDescription");
  return t(`templates.${preset.id}.description`, { defaultValue: fallback });
}

function mergePresets(loaded: readonly ProviderPreset[]): ProviderPreset[] {
  const byId = new Map<string, ProviderPreset>(
    FALLBACK_PRESETS.map((preset) => [preset.id, preset]),
  );
  for (const preset of loaded) byId.set(preset.id, preset);

  const merged: ProviderPreset[] = [];
  for (const id of TEMPLATE_IDS) {
    const preset = byId.get(id);
    if (preset) merged.push(preset);
  }
  for (const [id, preset] of byId) {
    if (!TEMPLATE_IDS.includes(id as (typeof TEMPLATE_IDS)[number])) {
      merged.push(preset);
    }
  }
  return merged;
}

function encodeTarget(target: ProviderTarget): string {
  return JSON.stringify([target.providerId, target.modelId]);
}

function decodeTarget(value: string): ProviderTarget | null {
  if (!value) return null;
  try {
    const parsed: unknown = JSON.parse(value);
    if (
      Array.isArray(parsed) &&
      parsed.length === 2 &&
      typeof parsed[0] === "string" &&
      typeof parsed[1] === "string"
    ) {
      return { providerId: parsed[0], modelId: parsed[1] };
    }
  } catch {
    return null;
  }
  return null;
}

function isHttpUrl(value: string): boolean {
  try {
    const url = new URL(value);
    return url.protocol === "http:" || url.protocol === "https:";
  } catch {
    return false;
  }
}

function parseExtraHeaders(
  raw: string,
):
  | { ok: true; headers: Record<string, string> }
  | { ok: false } {
  const text = raw.trim();
  if (!text) return { ok: true, headers: {} };
  try {
    const parsed: unknown = JSON.parse(text);
    if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
      return { ok: false };
    }
    const headers: Record<string, string> = {};
    for (const [key, value] of Object.entries(parsed)) {
      const trimmed = key.trim();
      if (!trimmed || typeof value !== "string") return { ok: false };
      headers[trimmed] = value;
    }
    return { ok: true, headers };
  } catch {
    return { ok: false };
  }
}

function formatHeaders(headers: Record<string, string>): string {
  return Object.keys(headers).length
    ? JSON.stringify(headers, null, 2)
    : "";
}

function parseOptionalPositiveInteger(
  raw: string,
): number | null | undefined {
  const text = raw.trim();
  if (!text) return null;
  const value = Number(text);
  if (!Number.isInteger(value) || value <= 0) return undefined;
  return value;
}

function providerDraftFromView(
  provider: ProviderView,
  patch: Partial<ProviderDraft> = {},
): ProviderDraft {
  return {
    id: provider.id,
    name: provider.name,
    template: provider.template,
    protocol: normalizeProtocol(provider.protocol),
    baseUrl: provider.baseUrl,
    extraHeaders: { ...provider.extraHeaders },
    sendExtraSampling: provider.sendExtraSampling,
    enabled: provider.enabled,
    models: provider.models.map(cloneModel),
    ...patch,
  };
}

function makeProviderForm(
  provider: ProviderView | null,
  initialTemplate: string | null,
  presets: readonly ProviderPreset[],
  t: Translator,
): ProviderFormState {
  const templateId = provider?.template ?? initialTemplate ?? "custom";
  const preset = presets.find((item) => item.id === templateId);
  return {
    name: provider?.name ??
      (preset ? localizedPresetName(preset, t) : ""),
    template: templateId,
    protocol: normalizeProtocol(provider?.protocol ?? preset?.protocol),
    baseUrl: provider?.baseUrl ?? preset?.baseUrl ?? "",
    apiKey: "",
    clearApiKey: false,
    extraHeadersText: formatHeaders(provider?.extraHeaders ?? {}),
    sendExtraSampling: provider?.sendExtraSampling ?? false,
    enabled: provider?.enabled ?? true,
    models: provider ? provider.models.map(cloneModel) : [],
  };
}

function syncProvidersInStore(list: ProviderView[]) {
  const current = useApp.getState().snapshot;
  if (current) {
    useApp.setState({ snapshot: { ...current, providers: list } });
  }
}

function syncDefaultsInStore(defaults: ProviderDefaults) {
  const current = useApp.getState().snapshot;
  if (current) {
    useApp.setState({ snapshot: { ...current, providerDefaults: defaults } });
  }
}

function ProviderMark({
  template,
  size = 34,
}: {
  template: string;
  size?: number;
}) {
  const mark = PROVIDER_MARKS[template] ?? PROVIDER_MARKS.custom;
  return (
    <span
      aria-hidden="true"
      className="inline-flex shrink-0 select-none items-center justify-center rounded-[10px] border"
      style={{
        width: size,
        height: size,
        color: mark.color,
        backgroundColor: `color-mix(in oklab, ${mark.color} 13%, var(--well))`,
        borderColor: `color-mix(in oklab, ${mark.color} 25%, var(--line))`,
      }}
    >
      <Icon name={mark.icon} size={Math.round(size * 0.5)} />
    </span>
  );
}

export function ProvidersPage() {
  const { t } = useTranslation("providers");
  const providers = useApp((state) => state.snapshot?.providers) ?? EMPTY_PROVIDERS;
  const providerDefaults =
    useApp((state) => state.snapshot?.providerDefaults) ?? EMPTY_DEFAULTS;
  const toast = useApp((state) => state.toast);
  const refresh = useApp((state) => state.refresh);

  const [loadedPresets, setLoadedPresets] = useState<ProviderPreset[]>([]);
  const [editor, setEditor] = useState<EditorSession | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ProviderView | null>(null);
  const [reloading, setReloading] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [testingId, setTestingId] = useState<string | null>(null);
  const [refreshingId, setRefreshingId] = useState<string | null>(null);
  const [defaultBusy, setDefaultBusy] = useState<ProviderDefaultRole | null>(
    null,
  );
  const [testResults, setTestResults] = useState<
    Record<string, TestFeedback>
  >({});

  const presets = useMemo(
    () => mergePresets(loadedPresets),
    [loadedPresets],
  );
  const modelCount = useMemo(
    () => providers.reduce((total, provider) => total + provider.models.length, 0),
    [providers],
  );

  useEffect(() => {
    let disposed = false;
    void api
      .providerPresets()
      .then((list) => {
        if (!disposed) setLoadedPresets(list);
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
    };
  }, []);

  const handleProvidersChanged = (list: ProviderView[]) => {
    syncProvidersInStore(list);
    void refresh();
  };

  const reloadProviders = async () => {
    setReloading(true);
    try {
      const list = await api.providers();
      syncProvidersInStore(list);
      await refresh();
    } catch (error) {
      toast(
        "error",
        t("toasts.reloadFailed", { message: errorMessage(error) }),
      );
    } finally {
      setReloading(false);
    }
  };

  const openEditor = (
    provider: ProviderView | null,
    template: string | null,
  ) => {
    setEditor({ provider, template, session: Date.now() });
  };

  const toggleProvider = async (provider: ProviderView, enabled: boolean) => {
    setTogglingId(provider.id);
    try {
      const list = await api.saveProvider(
        providerDraftFromView(provider, { enabled }),
      );
      handleProvidersChanged(list);
      toast("success", t("toasts.providerUpdated", { name: provider.name }));
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setTogglingId(null);
    }
  };

  const testProvider = async (provider: ProviderView) => {
    setTestingId(provider.id);
    try {
      const result = await api.testProvider(provider.id);
      setTestResults((current) => ({
        ...current,
        [provider.id]: {
          ok: result.ok,
          message: result.message,
          latencyMs: result.latencyMs,
        },
      }));
      if (result.ok) {
        toast(
          "success",
          t("toasts.testOk", {
            name: provider.name,
            latency: result.latencyMs,
            count: result.modelCount,
          }),
        );
      } else {
        toast(
          "warning",
          t("toasts.testFailed", {
            name: provider.name,
            message: result.message,
          }),
        );
      }
    } catch (error) {
      const message = errorMessage(error);
      setTestResults((current) => ({
        ...current,
        [provider.id]: { ok: false, message, latencyMs: 0 },
      }));
      toast("error", message);
    } finally {
      setTestingId(null);
    }
  };

  const refreshProviderModels = async (provider: ProviderView) => {
    setRefreshingId(provider.id);
    try {
      const list = await api.refreshProviderModels(provider.id);
      handleProvidersChanged(list);
      const updated = list.find((item) => item.id === provider.id);
      toast(
        "success",
        t("toasts.modelsRefreshed", {
          name: provider.name,
          count: updated?.models.length ?? 0,
        }),
      );
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setRefreshingId(null);
    }
  };

  const deleteProvider = async () => {
    if (!deleteTarget) return;
    const target = deleteTarget;
    setDeleting(true);
    try {
      const list = await api.deleteProvider(target.id);
      handleProvidersChanged(list);
      setDeleteTarget(null);
      setTestResults((current) => {
        const next = { ...current };
        delete next[target.id];
        return next;
      });
      toast("success", t("toasts.providerDeleted", { name: target.name }));
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setDeleting(false);
    }
  };

  const buildDefaultOptions = (role: ProviderDefaultRole) => {
    const allowed = ROLE_CAPABILITIES[role];
    const options: Array<{ value: string; label: string }> = [
      { value: "", label: t("defaults.unset") },
    ];
    const seen = new Set<string>();
    for (const provider of providers) {
      if (!provider.enabled) continue;
      for (const model of provider.models) {
        if (!model.capabilities.some((capability) => allowed.includes(capability as ProviderModelCapability))) {
          continue;
        }
        const value = encodeTarget({
          providerId: provider.id,
          modelId: model.id,
        });
        seen.add(value);
        options.push({
          value,
          label: `${provider.name} · ${model.name || model.id}`,
        });
      }
    }

    const current = providerDefaults[role];
    if (current) {
      const value = encodeTarget(current);
      if (!seen.has(value)) {
        const provider = providers.find((item) => item.id === current.providerId);
        const model = provider?.models.find(
          (item) => item.id === current.modelId,
        );
        options.push({
          value,
          label: `${provider?.name ?? current.providerId} · ${
            model?.name || current.modelId
          } · ${t("defaults.unavailable")}`,
        });
      }
    }
    return options;
  };

  const updateProviderDefault = async (
    role: ProviderDefaultRole,
    value: string,
  ) => {
    if (defaultBusy) return;
    const current = providerDefaults[role];
    const currentValue = current ? encodeTarget(current) : "";
    if (currentValue === value) return;
    setDefaultBusy(role);
    try {
      const target = decodeTarget(value);
      const next = await api.setProviderDefault(
        role,
        target?.providerId ?? null,
        target?.modelId ?? null,
      );
      syncDefaultsInStore(next);
      if (target) {
        const provider = providers.find(
          (item) => item.id === target.providerId,
        );
        const model = provider?.models.find(
          (item) => item.id === target.modelId,
        );
        toast(
          "success",
          t("toasts.defaultSet", {
            role: roleLabel(role, t),
            model: `${provider?.name ?? target.providerId} · ${
              model?.name || target.modelId
            }`,
          }),
        );
      } else {
        toast(
          "success",
          t("toasts.defaultCleared", { role: roleLabel(role, t) }),
        );
      }
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setDefaultBusy(null);
    }
  };

  return (
    <>
      <div className="h-full overflow-y-auto">
        <div className="mx-auto w-full max-w-[1120px] space-y-4 px-1 pb-12 pt-0.5">
          <PanelToolbar
            actions={
              <>
                <IconButton
                  size="iconSm"
                  variant="ghost"
                  icon="refresh"
                  label={t("reload")}
                  disabled={reloading}
                  onClick={() => void reloadProviders()}
                />
                <Button
                  size="xs"
                  variant="primary"
                  icon="plus"
                  onClick={() => openEditor(null, null)}
                >
                  {t("add")}
                </Button>
              </>
            }
          >
            <span className="inline-flex items-center gap-1.5">
              <Icon name="globe" size={13} className="text-ink3" />
              <span>{t("summary", { providers: providers.length, models: modelCount })}</span>
            </span>
          </PanelToolbar>

          {providers.length === 0 ? (
            <section className="settings-card animate-fade-up rounded-[14px] px-5 py-8">
              <Empty
                icon="globe"
                title={t("emptyTitle")}
                detail={t("emptyDetail")}
                className="!py-2"
                action={
                  <Button
                    size="sm"
                    variant="primary"
                    icon="plus"
                    onClick={() => openEditor(null, "custom")}
                  >
                    {t("emptyAdd")}
                  </Button>
                }
              />

              <div className="mx-auto mt-7 max-w-[980px] border-t border-line/70 pt-5">
                <div className="text-[12.5px] font-semibold text-ink">
                  {t("quickAdd")}
                </div>
                <div className="mt-0.5 text-[11.5px] leading-[1.5] text-ink3">
                  {t("quickAddDetail")}
                </div>
                <div className="mt-3 grid gap-2.5 sm:grid-cols-2 xl:grid-cols-3">
                  {presets.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      onClick={() => openEditor(null, preset.id)}
                      className="group flex items-center gap-3 rounded-[12px] border border-line/75 bg-well/30 p-3 text-left transition-[border-color,background-color,box-shadow,transform] duration-150 hover:border-line-strong hover:bg-well/65 active:scale-[0.99] tactile dark:bg-white/[0.025] dark:hover:bg-white/[0.055]"
                    >
                      <ProviderMark template={preset.id} size={34} />
                      <span className="min-w-0 flex-1">
                        <span className="flex items-center gap-1.5">
                          <span className="truncate text-[12.5px] font-semibold text-ink">
                            {localizedPresetName(preset, t)}
                          </span>
                          <span className="shrink-0 text-[10px] text-ink3">
                            {protocolLabel(preset.protocol, t)}
                          </span>
                        </span>
                        <span className="mt-0.5 block truncate text-[11px] text-ink3">
                          {localizedPresetDescription(preset, t)}
                        </span>
                      </span>
                      <Icon
                        name="chevronRight"
                        size={12}
                        className="shrink-0 text-ink3 transition-transform duration-150 group-hover:translate-x-0.5 group-hover:text-ink2"
                      />
                    </button>
                  ))}
                </div>
              </div>
            </section>
          ) : (
            <>
              <div className="space-y-3">
                {providers.map((provider) => (
                  <ProviderCard
                    key={provider.id}
                    provider={provider}
                    presets={presets}
                    providerDefaults={providerDefaults}
                    toggling={togglingId === provider.id}
                    testing={testingId === provider.id}
                    refreshing={refreshingId === provider.id}
                    testResult={testResults[provider.id] ?? null}
                    onToggle={(enabled) => void toggleProvider(provider, enabled)}
                    onTest={() => void testProvider(provider)}
                    onRefresh={() => void refreshProviderModels(provider)}
                    onEdit={() => openEditor(provider, null)}
                    onDelete={() => setDeleteTarget(provider)}
                  />
                ))}
              </div>

              <section className="settings-card rounded-[14px] px-5 py-4">
                <div className="flex flex-wrap items-start justify-between gap-3">
                  <div className="min-w-0">
                    <div className="text-[13.5px] font-semibold text-ink">
                      {t("defaults.title")}
                    </div>
                    <div className="mt-0.5 max-w-[680px] text-[11.5px] leading-[1.5] text-ink3">
                      {t("defaults.detail")}
                    </div>
                  </div>
                </div>
                <div className="mt-3.5 grid gap-3 sm:grid-cols-2">
                  {DEFAULT_ROLES.map((role) => {
                    const current = providerDefaults[role];
                    const value = current ? encodeTarget(current) : "";
                    const options = buildDefaultOptions(role);
                    return (
                      <div
                        key={role}
                        aria-busy={defaultBusy === role || undefined}
                        className={cx(
                          "rounded-[11px] border border-line/75 bg-well/35 px-3.5 py-3 transition-opacity",
                          defaultBusy && "pointer-events-none opacity-65",
                        )}
                      >
                        <div className="flex items-center gap-1.5 text-[12px] font-medium text-ink">
                          <Icon
                            name={
                              role === "chat"
                                ? "chat"
                                : role === "speech"
                                  ? "speaker"
                                  : role === "image"
                                    ? "image"
                                    : "film"
                            }
                            size={12.5}
                            className="text-accent"
                          />
                          <span>{roleLabel(role, t)}</span>
                        </div>
                        <div className="mt-0.5 text-[10.5px] leading-[1.45] text-ink3">
                          {t(`roleHints.${role}`)}
                        </div>
                        <Select
                          size="sm"
                          value={value}
                          options={options}
                          onChange={(next) =>
                            void updateProviderDefault(role, next)
                          }
                          className="mt-2 w-full"
                          menuWidth={280}
                        />
                      </div>
                    );
                  })}
                </div>
              </section>
            </>
          )}
        </div>
      </div>

      <ProviderEditorModal
        open={editor !== null}
        session={editor?.session ?? 0}
        provider={editor?.provider ?? null}
        initialTemplate={editor?.template ?? null}
        presets={presets}
        onClose={() => setEditor(null)}
        onProvidersChanged={handleProvidersChanged}
      />

      <Modal
        open={Boolean(deleteTarget)}
        onClose={() => {
          if (!deleting) setDeleteTarget(null);
        }}
        title={t("deleteModal.title")}
        width={440}
        footer={
          <>
            <Button
              variant="ghost"
              disabled={deleting}
              onClick={() => setDeleteTarget(null)}
            >
              {t("deleteModal.cancel")}
            </Button>
            <Button
              variant="danger"
              loading={deleting}
              onClick={() => void deleteProvider()}
            >
              {deleting ? t("deleteModal.deleting") : t("deleteModal.confirm")}
            </Button>
          </>
        }
      >
        <p className="text-[12.5px] leading-5 text-ink2">
          {t("deleteModal.body", {
            name: deleteTarget?.name ?? "",
            count: deleteTarget?.models.length ?? 0,
          })}
        </p>
        <div className="mt-2 space-y-1 rounded-[9px] bg-well px-2.5 py-2">
          <div className="font-mono text-[11px] text-ink">
            {deleteTarget?.baseUrl}
          </div>
          <div className="truncate text-[10.5px] text-ink3">
            {deleteTarget?.name}
          </div>
        </div>
      </Modal>
    </>
  );
}

function ProviderCard({
  provider,
  presets,
  providerDefaults,
  toggling,
  testing,
  refreshing,
  testResult,
  onToggle,
  onTest,
  onRefresh,
  onEdit,
  onDelete,
}: {
  provider: ProviderView;
  presets: readonly ProviderPreset[];
  providerDefaults: ProviderDefaults;
  toggling: boolean;
  testing: boolean;
  refreshing: boolean;
  testResult: TestFeedback | null;
  onToggle: (enabled: boolean) => void;
  onTest: () => void;
  onRefresh: () => void;
  onEdit: () => void;
  onDelete: () => void;
}) {
  const { t } = useTranslation("providers");
  const preset = presets.find((item) => item.id === provider.template);
  const templateName = preset
    ? localizedPresetName(preset, t)
    : provider.template || t("templates.custom.name");
  const defaultRoles = DEFAULT_ROLES.filter(
    (role) => providerDefaults[role]?.providerId === provider.id,
  );
  const headerCount = Object.keys(provider.extraHeaders).length;
  const visibleModels = provider.models.slice(0, 4);
  const remainingModels = provider.models.length - visibleModels.length;

  return (
    <section
      className={cx(
        "settings-card rounded-[14px] p-4 transition-[border-color,box-shadow,opacity]",
        provider.active &&
          "bg-accent-soft/15 ring-1 ring-accent-line/70 dark:bg-accent-soft/10",
        !provider.enabled && "opacity-85",
      )}
    >
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div className="flex min-w-0 items-start gap-3">
          <ProviderMark template={provider.template} size={36} />
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="truncate text-[13.5px] font-semibold text-ink">
                {provider.name}
              </span>
              {provider.active ? (
                <Pill tone="accent" className="px-2 text-[10px]">
                  {t("provider.active")}
                </Pill>
              ) : null}
              {!provider.enabled ? (
                <Pill className="px-2 text-[10px]">
                  {t("provider.disabled")}
                </Pill>
              ) : null}
              {defaultRoles.map((role) => (
                <Tag key={role}>
                  {t("provider.defaultFor", { role: roleLabel(role, t) })}
                </Tag>
              ))}
            </div>
            <div className="mt-0.5 text-[11px] text-ink3">{templateName}</div>
          </div>
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <span className="text-[10.5px] text-ink3">
            {provider.enabled ? t("provider.enabled") : t("provider.disabled")}
          </span>
          <Switch
            checked={provider.enabled}
            disabled={toggling}
            onChange={onToggle}
            label={t("provider.toggleLabel", { name: provider.name })}
          />
        </div>
      </div>

      <div className="mt-3 grid gap-2 sm:grid-cols-2 xl:grid-cols-4">
        <div className="rounded-[10px] border border-line/70 bg-well/35 px-3 py-2">
          <div className="text-[10px] font-medium text-ink3">
            {t("provider.protocol")}
          </div>
          <div className="mt-1">
            <Pill className="text-[10.5px]">
              {protocolLabel(provider.protocol, t)}
            </Pill>
          </div>
        </div>
        <div className="rounded-[10px] border border-line/70 bg-well/35 px-3 py-2 sm:col-span-2">
          <div className="text-[10px] font-medium text-ink3">
            {t("provider.baseUrl")}
          </div>
          <div
            className="selectable mt-1 truncate font-mono text-[11px] leading-5 text-ink2"
            title={provider.baseUrl}
          >
            {provider.baseUrl}
          </div>
        </div>
        <div className="rounded-[10px] border border-line/70 bg-well/35 px-3 py-2">
          <div className="text-[10px] font-medium text-ink3">
            {t("provider.apiKey")}
          </div>
          <div className="mt-1">
            <Pill
              tone={provider.hasApiKey ? "good" : "neutral"}
              dot
              className="text-[10.5px]"
            >
              {provider.hasApiKey
                ? t("provider.apiKeyConfigured")
                : t("provider.apiKeyMissing")}
            </Pill>
          </div>
        </div>
      </div>

      <div className="mt-2.5 flex flex-wrap items-center gap-1.5">
        <span className="text-[11px] font-medium text-ink2">
          {t("provider.modelCount", { count: provider.models.length })}
        </span>
        {visibleModels.map((model) => (
          <Tag key={model.id}>{model.name || model.id}</Tag>
        ))}
        {remainingModels > 0 ? (
          <span className="font-mono text-[10px] text-ink3">
            {t("provider.moreModels", { count: remainingModels })}
          </span>
        ) : null}
        {provider.models.length === 0 ? (
          <span className="text-[10.5px] text-ink3">
            {t("provider.noModels")}
          </span>
        ) : null}
        <span
          aria-hidden="true"
          className="mx-1 h-3 w-px bg-line"
        />
        <span className="text-[10.5px] text-ink3">
          {t("provider.extraHeaders")}:{" "}
          {headerCount
            ? t("provider.extraHeadersCount", { count: headerCount })
            : t("provider.noExtraHeaders")}
        </span>
        <span className="text-[10.5px] text-ink3">
          · {t("provider.extraSampling")}:{" "}
          {provider.sendExtraSampling
            ? t("provider.extraSamplingOn")
            : t("provider.extraSamplingOff")}
        </span>
      </div>

      <div className="mt-3 flex flex-wrap items-center gap-1.5 border-t border-line/70 pt-3">
        <Button
          size="xs"
          variant="secondary"
          icon="link"
          loading={testing}
          onClick={onTest}
        >
          {testing ? t("provider.testing") : t("provider.test")}
        </Button>
        <Button
          size="xs"
          variant="secondary"
          icon="refresh"
          loading={refreshing}
          onClick={onRefresh}
        >
          {refreshing
            ? t("provider.refreshingModels")
            : t("provider.refreshModels")}
        </Button>
        {testResult ? (
          <span
            className={cx(
              "inline-flex min-w-0 items-center gap-1 truncate text-[10.5px]",
              testResult.ok ? "text-good" : "text-bad",
            )}
            title={testResult.message}
          >
            <Icon
              name={testResult.ok ? "check" : "warning"}
              size={11}
              className="shrink-0"
            />
            <span className="truncate">
              {testResult.ok
                ? t("provider.testOk", { latency: testResult.latencyMs })
                : t("provider.testFailed")}
            </span>
          </span>
        ) : null}

        <div className="ml-auto flex items-center gap-1">
          <Button
            size="xs"
            variant="secondary"
            icon="sliders"
            onClick={onEdit}
          >
            {t("provider.edit")}
          </Button>
          <Button
            size="xs"
            variant="ghost"
            icon="trash"
            className="text-bad hover:text-bad"
            onClick={onDelete}
          >
            {t("provider.delete")}
          </Button>
        </div>
      </div>
    </section>
  );
}

function ProviderEditorModal({
  open,
  session,
  provider,
  initialTemplate,
  presets,
  onClose,
  onProvidersChanged,
}: {
  open: boolean;
  session: number;
  provider: ProviderView | null;
  initialTemplate: string | null;
  presets: readonly ProviderPreset[];
  onClose: () => void;
  onProvidersChanged: (providers: ProviderView[]) => void;
}) {
  const { t } = useTranslation("providers");
  const toast = useApp((state) => state.toast);

  const templatePresets = useMemo(() => {
    if (!provider || presets.some((preset) => preset.id === provider.template)) {
      return [...presets];
    }
    return [
      ...presets,
      {
        id: provider.template,
        name: provider.template,
        protocol: provider.protocol,
        baseUrl: provider.baseUrl,
        requiresApiKey: provider.hasApiKey,
        description: "",
      },
    ];
  }, [presets, provider]);

  const [draft, setDraft] = useState<ProviderFormState>(() =>
    makeProviderForm(provider, initialTemplate, templatePresets, t),
  );
  const [saving, setSaving] = useState(false);
  const [pulling, setPulling] = useState(false);
  const [headerError, setHeaderError] = useState(false);
  const [modelEditor, setModelEditor] = useState<ModelEditorState | null>(
    null,
  );

  useEffect(() => {
    if (!open) return;
    setDraft(
      makeProviderForm(provider, initialTemplate, templatePresets, t),
    );
    setSaving(false);
    setPulling(false);
    setHeaderError(false);
    setModelEditor(null);
  }, [open, session]);

  const applyTemplate = (templateId: string) => {
    if (!templateId || templateId === draft.template) return;
    const nextPreset = templatePresets.find(
      (preset) => preset.id === templateId,
    );
    const currentPreset = templatePresets.find(
      (preset) => preset.id === draft.template,
    );
    const currentName = currentPreset
      ? localizedPresetName(currentPreset, t)
      : "";
    const keepCustomName =
      Boolean(provider) &&
      Boolean(draft.name.trim()) &&
      draft.name.trim() !== currentName &&
      draft.name.trim() !== (currentPreset?.name ?? "");
    const switchingSavedProvider = Boolean(
      provider?.hasApiKey && templateId !== provider.template,
    );
    setDraft({
      ...draft,
      template: templateId,
      name:
        !keepCustomName && nextPreset
          ? localizedPresetName(nextPreset, t)
          : draft.name,
      protocol: normalizeProtocol(nextPreset?.protocol ?? "openai"),
      baseUrl: nextPreset?.baseUrl ?? "",
      apiKey: switchingSavedProvider ? "" : draft.apiKey,
      clearApiKey: switchingSavedProvider
        ? true
        : provider && templateId === provider.template
          ? false
          : draft.clearApiKey,
    });
  };

  const pullModels = async () => {
    if (!provider) {
      toast("warning", t("editor.pullNeedsSave"));
      return;
    }
    setPulling(true);
    try {
      const list = await api.refreshProviderModels(provider.id);
      onProvidersChanged(list);
      const updated = list.find((item) => item.id === provider.id);
      if (updated) {
        setDraft((prev) => ({
          ...prev,
          models: updated.models.map(cloneModel),
        }));
      }
      toast(
        "success",
        t("toasts.modelsRefreshed", {
          name: provider.name,
          count: updated?.models.length ?? 0,
        }),
      );
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setPulling(false);
    }
  };

  const save = async () => {
    const name = draft.name.trim();
    if (!name) {
      toast("warning", t("validation.nameRequired"));
      return;
    }
    const baseUrl = draft.baseUrl.trim();
    if (!baseUrl) {
      toast("warning", t("validation.baseUrlRequired"));
      return;
    }
    if (!isHttpUrl(baseUrl)) {
      toast("warning", t("validation.baseUrlInvalid"));
      return;
    }
    const parsedHeaders = parseExtraHeaders(draft.extraHeadersText);
    if (!parsedHeaders.ok) {
      setHeaderError(true);
      toast("warning", t("editor.extraHeadersInvalid"));
      return;
    }

    const apiKey = draft.apiKey.trim();
    const payload: ProviderDraft = {
      id: provider?.id ?? null,
      name,
      template: draft.template,
      protocol: draft.protocol,
      baseUrl,
      ...(apiKey ? { apiKey } : {}),
      clearApiKey: Boolean(provider?.hasApiKey && draft.clearApiKey),
      extraHeaders: parsedHeaders.headers,
      sendExtraSampling: draft.sendExtraSampling,
      enabled: draft.enabled,
      models: draft.models.map(cloneModel),
    };

    setSaving(true);
    try {
      const list = await api.saveProvider(payload);
      onProvidersChanged(list);
      toast("success", t("toasts.providerSaved", { name }));
      onClose();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const editModel = (model: ProviderModel) => {
    setModelEditor({
      originalId: model.id,
      model: cloneModel(model),
    });
  };

  const removeModel = (modelId: string) => {
    setDraft((prev) => ({
      ...prev,
      models: prev.models.filter((model) => model.id !== modelId),
    }));
  };

  const saveModelEdit = (model: ProviderModel) => {
    if (!modelEditor) return;
    const originalId = modelEditor.originalId;
    setDraft((prev) => ({
      ...prev,
      models: originalId
        ? prev.models.map((item) =>
            item.id === originalId
              ? { ...cloneModel(model), manual: item.manual }
              : item,
          )
        : [...prev.models, { ...cloneModel(model), manual: true }],
    }));
    setModelEditor(null);
  };

  return (
    <>
      <Modal
        open={open}
        onClose={onClose}
        title={
          provider
            ? t("editor.editTitle", { name: provider.name })
            : t("editor.newTitle")
        }
        width={680}
        footer={
          <>
            <Button variant="ghost" disabled={saving} onClick={onClose}>
              {t("editor.cancel")}
            </Button>
            <Button
              variant="primary"
              loading={saving}
              disabled={pulling}
              onClick={() => void save()}
            >
              {saving ? t("editor.saving") : t("editor.save")}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <div className="grid gap-3 sm:grid-cols-2">
            <Field
              label={t("editor.template")}
              hint={t("editor.templateHint")}
            >
              <Select
                value={draft.template}
                options={templatePresets.map((preset) => ({
                  value: preset.id,
                  label: localizedPresetName(preset, t),
                }))}
                onChange={applyTemplate}
                className="w-full"
                menuWidth={240}
              />
            </Field>
            <Field label={t("editor.name")}>
              <Input
                value={draft.name}
                maxLength={64}
                placeholder={t("editor.namePlaceholder")}
                onChange={(event) =>
                  setDraft({ ...draft, name: event.target.value })
                }
              />
            </Field>
          </div>

          <div className="grid gap-3 sm:grid-cols-2">
            <Field
              label={t("editor.protocol")}
              hint={t("editor.protocolHint")}
            >
              <Segmented
                value={draft.protocol}
                options={[
                  {
                    value: "openai",
                    label: t("protocols.openai"),
                  },
                  {
                    value: "anthropic",
                    label: t("protocols.anthropic"),
                  },
                ]}
                onChange={(protocol) =>
                  setDraft({ ...draft, protocol })
                }
              />
            </Field>
            <Field
              label={t("editor.baseUrl")}
              hint={t("editor.baseUrlHint")}
            >
              <Input
                value={draft.baseUrl}
                spellCheck={false}
                autoComplete="off"
                placeholder={t("editor.baseUrlPlaceholder")}
                onChange={(event) =>
                  setDraft({ ...draft, baseUrl: event.target.value })
                }
              />
            </Field>
          </div>

          <Field
            label={t("editor.apiKey")}
            hint={
              provider?.hasApiKey
                ? draft.clearApiKey
                  ? t("editor.apiKeyClearingHint")
                  : t("editor.apiKeyNeverShown")
                : t("editor.apiKeyNewHint")
            }
          >
            <Input
              type="password"
              value={draft.apiKey}
              autoComplete="new-password"
              spellCheck={false}
              placeholder={
                draft.clearApiKey
                  ? t("editor.apiKeyClearPlaceholder")
                  : provider?.hasApiKey
                    ? t("editor.apiKeyKeepPlaceholder")
                    : t("editor.apiKeyPlaceholder")
              }
              onChange={(event) =>
                setDraft({
                  ...draft,
                  apiKey: event.target.value,
                  clearApiKey: false,
                })
              }
            />
          </Field>

          {provider?.hasApiKey ? (
            <div className="rounded-[12px] border border-line bg-well/35 px-3.5">
              <Row
                title={t("editor.clearApiKey")}
                detail={t("editor.clearApiKeyHint")}
              >
                <Switch
                  checked={draft.clearApiKey}
                  onChange={(checked) =>
                    setDraft({
                      ...draft,
                      clearApiKey: checked,
                      ...(checked ? { apiKey: "" } : {}),
                    })
                  }
                  label={t("editor.clearApiKey")}
                />
              </Row>
            </div>
          ) : null}

          <div className="rounded-[12px] border border-line bg-well/35 px-3.5">
            <Row
              title={t("editor.enabled")}
              detail={t("editor.enabledHint")}
            >
              <Switch
                checked={draft.enabled}
                onChange={(enabled) => setDraft({ ...draft, enabled })}
                label={t("editor.enabled")}
              />
            </Row>
            <Row
              title={t("editor.sendExtraSampling")}
              detail={t("editor.sendExtraSamplingHint")}
            >
              <Switch
                checked={draft.sendExtraSampling}
                onChange={(sendExtraSampling) =>
                  setDraft({ ...draft, sendExtraSampling })
                }
                label={t("editor.sendExtraSampling")}
              />
            </Row>
          </div>

          <Field
            label={t("editor.extraHeaders")}
            hint={t("editor.extraHeadersHint")}
          >
            <Textarea
              rows={3}
              value={draft.extraHeadersText}
              spellCheck={false}
              className={cx(
                "font-mono text-[11.5px]",
                headerError && "!border-bad focus:!border-bad",
              )}
              placeholder={t("editor.extraHeadersPlaceholder")}
              onChange={(event) => {
                setHeaderError(false);
                setDraft({
                  ...draft,
                  extraHeadersText: event.target.value,
                });
              }}
            />
            {headerError ? (
              <div className="mt-1.5 text-[11px] leading-4 text-bad">
                {t("editor.extraHeadersInvalid")}
              </div>
            ) : null}
          </Field>

          <div className="rounded-[12px] border border-line bg-well/35 p-3.5">
            <div className="flex flex-wrap items-start justify-between gap-2">
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 text-[12.5px] font-semibold text-ink">
                  <span>{t("editor.modelsTitle")}</span>
                  <span className="num rounded-[5px] bg-well px-1.5 py-px font-mono text-[10px] font-normal text-ink3">
                    {draft.models.length}
                  </span>
                </div>
                <div className="mt-0.5 text-[11px] leading-[1.45] text-ink3">
                  {t("editor.modelsHint")}
                </div>
              </div>
              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                <Button
                  size="xs"
                  variant="secondary"
                  icon="refresh"
                  loading={pulling}
                  disabled={!provider}
                  title={
                    provider
                      ? t("editor.pullUsesSaved")
                      : t("editor.pullNeedsSave")
                  }
                  onClick={() => void pullModels()}
                >
                  {pulling
                    ? t("editor.pullingModels")
                    : t("editor.pullModels")}
                </Button>
                <Button
                  size="xs"
                  variant="secondary"
                  icon="plus"
                  onClick={() =>
                    setModelEditor({
                      originalId: null,
                      model: cloneModel(EMPTY_MODEL),
                    })
                  }
                >
                  {t("editor.addModel")}
                </Button>
              </div>
            </div>

            <div className="mt-2 text-[10.5px] text-ink3">
              {provider
                ? t("editor.pullUsesSaved")
                : t("editor.pullNeedsSave")}
            </div>

            {draft.models.length === 0 ? (
              <div className="mt-2.5 rounded-[9px] border border-dashed border-line px-3 py-6 text-center">
                <div className="text-[11.5px] font-medium text-ink2">
                  {t("editor.modelsEmpty")}
                </div>
                <div className="mt-0.5 text-[10.5px] text-ink3">
                  {t("editor.modelsEmptyDetail")}
                </div>
              </div>
            ) : (
              <div className="mt-2.5 max-h-[260px] divide-y divide-line/70 overflow-y-auto rounded-[10px] border border-line/75 bg-surface/70 dark:bg-black/10">
                {draft.models.map((model) => (
                  <div
                    key={model.id}
                    className="flex items-start justify-between gap-3 px-3 py-2.5"
                  >
                    <div className="min-w-0">
                      <div className="truncate font-mono text-[11.5px] font-medium text-ink">
                        {model.id}
                      </div>
                      {model.name && model.name !== model.id ? (
                        <div className="mt-0.5 truncate text-[11px] text-ink3">
                          {model.name}
                        </div>
                      ) : null}
                      <div className="mt-1 flex flex-wrap items-center gap-1">
                        {model.capabilities.length ? (
                          model.capabilities.map((capability) => (
                            <Tag key={capability}>
                              {capabilityLabel(capability, t)}
                            </Tag>
                          ))
                        ) : (
                          <span className="text-[10px] text-ink3">
                            {t("editor.noCapabilities")}
                          </span>
                        )}
                        {model.contextWindow ? (
                          <span className="num font-mono text-[9.5px] text-ink3">
                            ctx {model.contextWindow.toLocaleString()}
                          </span>
                        ) : null}
                        {model.maxOutputTokens ? (
                          <span className="num font-mono text-[9.5px] text-ink3">
                            out {model.maxOutputTokens.toLocaleString()}
                          </span>
                        ) : null}
                      </div>
                    </div>
                    <div className="flex shrink-0 items-center gap-0.5">
                      <IconButton
                        size="iconXs"
                        icon="sliders"
                        label={t("editor.editModel", {
                          name: model.name || model.id,
                        })}
                        onClick={() => editModel(model)}
                      />
                      <IconButton
                        size="iconXs"
                        icon="trash"
                        label={t("editor.removeModel", {
                          name: model.name || model.id,
                        })}
                        className="text-bad hover:text-bad"
                        onClick={() => removeModel(model.id)}
                      />
                    </div>
                  </div>
                ))}
              </div>
            )}
            <div className="mt-2 text-[10.5px] text-ink3">
              {t("editor.modelsSaveWithProvider")}
            </div>
          </div>
        </div>
      </Modal>

      <ModelEditorModal
        open={modelEditor !== null}
        originalId={modelEditor?.originalId ?? null}
        model={modelEditor?.model ?? EMPTY_MODEL}
        existingIds={draft.models.map((model) => model.id)}
        onClose={() => setModelEditor(null)}
        onSave={saveModelEdit}
      />
    </>
  );
}

function ModelEditorModal({
  open,
  originalId,
  model,
  existingIds,
  onClose,
  onSave,
}: {
  open: boolean;
  originalId: string | null;
  model: ProviderModel;
  existingIds: readonly string[];
  onClose: () => void;
  onSave: (model: ProviderModel) => void;
}) {
  const { t } = useTranslation("providers");
  const toast = useApp((state) => state.toast);
  const [modelId, setModelId] = useState("");
  const [name, setName] = useState("");
  const [capabilities, setCapabilities] = useState<string[]>(["chat"]);
  const [contextWindow, setContextWindow] = useState("");
  const [maxOutputTokens, setMaxOutputTokens] = useState("");

  useEffect(() => {
    if (!open) return;
    setModelId(model.id);
    setName(model.name);
    setCapabilities(model.capabilities.map(String));
    setContextWindow(
      model.contextWindow ? String(model.contextWindow) : "",
    );
    setMaxOutputTokens(
      model.maxOutputTokens ? String(model.maxOutputTokens) : "",
    );
  }, [open, model, originalId]);

  const toggleCapability = (capability: ProviderModelCapability) => {
    setCapabilities((current) =>
      current.includes(capability)
        ? current.filter((item) => item !== capability)
        : [...current, capability],
    );
  };

  const submit = () => {
    const id = modelId.trim();
    if (!id) {
      toast("warning", t("validation.modelIdRequired"));
      return;
    }
    if (
      existingIds.some(
        (existing) => existing !== originalId && existing === id,
      )
    ) {
      toast("warning", t("validation.modelIdExists"));
      return;
    }
    const parsedContext = parseOptionalPositiveInteger(contextWindow);
    const parsedMaxOutput = parseOptionalPositiveInteger(maxOutputTokens);
    if (parsedContext === undefined || parsedMaxOutput === undefined) {
      toast("warning", t("validation.optionalIntegerInvalid"));
      return;
    }
    const known = PROVIDER_CAPABILITIES.filter((capability) =>
      capabilities.includes(capability),
    );
    const extra = capabilities.filter(
      (capability) =>
        !PROVIDER_CAPABILITIES.includes(
          capability as ProviderModelCapability,
        ),
    );
    onSave({
      id,
      name: name.trim() || id,
      capabilities: [...known, ...extra],
      contextWindow: parsedContext,
      maxOutputTokens: parsedMaxOutput,
    });
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={
        originalId ? t("editor.editModelTitle") : t("editor.addModelTitle")
      }
      width={540}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t("editor.cancel")}
          </Button>
          <Button variant="primary" onClick={submit}>
            {t("editor.saveModel")}
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <Field
          label={t("editor.modelId")}
          hint={
            originalId
              ? t("editor.modelIdLocked")
              : t("editor.modelIdPlaceholder")
          }
        >
          <Input
            value={modelId}
            disabled={Boolean(originalId)}
            autoFocus={!originalId}
            autoComplete="off"
            spellCheck={false}
            placeholder={t("editor.modelIdPlaceholder")}
            className="font-mono disabled:cursor-not-allowed disabled:opacity-60"
            onChange={(event) => setModelId(event.target.value)}
          />
        </Field>

        <Field label={t("editor.modelName")}>
          <Input
            value={name}
            autoFocus={Boolean(originalId)}
            placeholder={t("editor.modelNamePlaceholder")}
            onChange={(event) => setName(event.target.value)}
          />
        </Field>

        <div className="grid gap-3 sm:grid-cols-2">
          <Field
            label={t("editor.contextWindow")}
            hint={t("editor.optional")}
          >
            <Input
              type="number"
              min={1}
              value={contextWindow}
              inputMode="numeric"
              placeholder="128000"
              onChange={(event) => setContextWindow(event.target.value)}
            />
          </Field>
          <Field
            label={t("editor.maxOutputTokens")}
            hint={t("editor.optional")}
          >
            <Input
              type="number"
              min={1}
              value={maxOutputTokens}
              inputMode="numeric"
              placeholder="8192"
              onChange={(event) => setMaxOutputTokens(event.target.value)}
            />
          </Field>
        </div>

        <div>
          <div className="flex items-baseline justify-between gap-3">
            <span className="text-[12.5px] font-medium text-ink2">
              {t("editor.capabilities")}
            </span>
            <span className="text-[11px] text-ink3">
              {t("editor.capabilitiesHint")}
            </span>
          </div>
          <div className="mt-2 flex flex-wrap gap-1.5">
            {PROVIDER_CAPABILITIES.map((capability) => {
              const selected = capabilities.includes(capability);
              return (
                <button
                  key={capability}
                  type="button"
                  aria-pressed={selected}
                  onClick={() => toggleCapability(capability)}
                  className={cx(
                    "inline-flex h-[30px] items-center gap-1.5 rounded-[8px] border px-2.5 text-[11.5px] font-medium transition-[border-color,background-color,color,transform] duration-150 active:scale-[0.98] tactile",
                    selected
                      ? "border-accent-line bg-accent-soft text-accent"
                      : "border-line bg-well/35 text-ink2 hover:border-line-strong hover:bg-well/70 hover:text-ink",
                  )}
                >
                  <Icon
                    name={CAPABILITY_ICONS[capability]}
                    size={12}
                    className="shrink-0"
                  />
                  <span>{capabilityLabel(capability, t)}</span>
                  {selected ? (
                    <Icon
                      name="check"
                      size={10}
                      className="ml-0.5 shrink-0"
                    />
                  ) : null}
                </button>
              );
            })}
          </div>
        </div>
      </div>
    </Modal>
  );
}
