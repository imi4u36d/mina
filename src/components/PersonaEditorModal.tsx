// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { api, errorMessage } from "../lib/api";
import type {
  Persona,
  PersonaDraft,
  PersonaIconName,
  SelfIdentity,
  Settings,
} from "../lib/types";
import { useApp } from "../store";
import { Icon, type IconName } from "./Icon";
import { emptySelfIdentity, IdentityEditorSection } from "./IdentityEditorSection";
import {
  Button,
  Field,
  Input,
  Modal,
  Segmented,
  Slider,
  Switch,
  Textarea,
  cx,
} from "./ui";

export const PERSONA_ICONS: Array<{ id: PersonaIconName; labelKey: string }> = [
  { id: "chat", labelKey: "profiles.iconChat" },
  { id: "heart", labelKey: "profiles.iconCompanion" },
  { id: "bolt", labelKey: "profiles.iconBanter" },
  { id: "terminal", labelKey: "profiles.iconDev" },
  { id: "book", labelKey: "profiles.iconWriting" },
  { id: "spark", labelKey: "profiles.iconSpark" },
  { id: "persona", labelKey: "profiles.iconPersona" },
];

const VALID_ICON_SET = new Set<string>(PERSONA_ICONS.map((item) => item.id));

export function resolvePersonaIcon(icon?: string | null): IconName {
  if (icon && VALID_ICON_SET.has(icon)) {
    return icon as IconName;
  }
  return "persona";
}

interface EditorState {
  name: string;
  tagline: string;
  icon: PersonaIconName;
  systemPrompt: string;
  thinkingChoice: "inherit" | "off" | "on";
  reasoningEffort: "low" | "medium" | "high" | "xhigh";
  overrideSampling: boolean;
  temperature: number;
  topP: number;
  topK: number;
  minP: number;
  presencePenalty: number;
  repetitionPenalty: number;
  identity: SelfIdentity;
}

function hasSamplingOverride(persona: Persona | null): boolean {
  if (!persona) return false;
  return (
    persona.temperature !== null ||
    persona.topP !== null ||
    persona.topK !== null ||
    persona.minP !== null ||
    persona.presencePenalty !== null ||
    persona.repetitionPenalty !== null
  );
}

function makeInitialState(persona: Persona | null, settings: Settings): EditorState {
  if (!persona) {
    return {
      name: "",
      tagline: "",
      icon: "chat",
      systemPrompt: "",
      thinkingChoice: "off",
      reasoningEffort: settings.reasoningEffort,
      overrideSampling: false,
      temperature: 1.0,
      topP: 0.95,
      topK: 20,
      minP: 0.05,
      presencePenalty: 0.3,
      repetitionPenalty: 1.05,
      identity: emptySelfIdentity(),
    };
  }
  return {
    name: persona.name,
    tagline: persona.tagline,
    icon: resolvePersonaIcon(persona.icon) as PersonaIconName,
    systemPrompt: persona.systemPrompt,
    thinkingChoice:
      persona.thinkingMode === "off"
        ? "off"
        : persona.thinkingMode === "on"
          ? "on"
          : "inherit",
    reasoningEffort: persona.reasoningEffort ?? settings.reasoningEffort,
    overrideSampling: hasSamplingOverride(persona),
    temperature: persona.temperature ?? settings.temperature,
    topP: persona.topP ?? settings.topP,
    topK: persona.topK ?? settings.topK,
    minP: persona.minP ?? settings.minP,
    presencePenalty: persona.presencePenalty ?? settings.presencePenalty,
    repetitionPenalty: persona.repetitionPenalty ?? settings.repetitionPenalty,
    identity: persona.identity ? { ...persona.identity } : emptySelfIdentity(),
  };
}

function syncPersonasInStore(list: Persona[]) {
  const current = useApp.getState().snapshot;
  if (current) {
    useApp.setState({ snapshot: { ...current, personas: list } });
  }
}

export function PersonaEditorModal({
  open,
  onClose,
  persona,
  settings,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  persona: Persona | null;
  settings: Settings;
  onSaved?: (list: Persona[], savedId?: string) => void;
}) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const [form, setForm] = useState<EditorState>(() => makeInitialState(persona, settings));
  const [saving, setSaving] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  // 后台 refresh() 每次都换 settings 引用；放进依赖会反复重置未保存的表单，
  // 所以只在打开/切换人设时重置，默认值经 ref 读取最新 settings。
  const settingsRef = useRef(settings);
  settingsRef.current = settings;

  useEffect(() => {
    if (!open) return;
    setForm(makeInitialState(persona, settingsRef.current));
    setSaving(false);
    setConfirmDelete(false);
  }, [open, persona]);

  const submit = async () => {
    const trimmedName = form.name.trim();
    if (!trimmedName) {
      toast("warning", t("profiles.nameRequired"));
      return;
    }
    const draft: PersonaDraft = {
      name: trimmedName,
      tagline: form.tagline.trim(),
      icon: form.icon,
      systemPrompt: form.systemPrompt.trim(),
      temperature: form.overrideSampling ? form.temperature : null,
      topP: form.overrideSampling ? form.topP : null,
      topK: form.overrideSampling ? form.topK : null,
      minP: form.overrideSampling ? form.minP : null,
      presencePenalty: form.overrideSampling ? form.presencePenalty : null,
      repetitionPenalty: form.overrideSampling ? form.repetitionPenalty : null,
      thinkingMode: form.thinkingChoice === "inherit" ? null : form.thinkingChoice,
      reasoningEffort: form.thinkingChoice === "on" ? form.reasoningEffort : null,
      identity: form.identity,
    };

    setSaving(true);
    try {
      if (persona) {
        const list = await api.updatePersona(persona.id, draft);
        syncPersonasInStore(list);
        toast("success", t("profiles.updated", { name: trimmedName }));
        onSaved?.(list, persona.id);
        onClose();
      } else {
        const prevIds = new Set(
          (useApp.getState().snapshot?.personas ?? []).map((item) => item.id),
        );
        const list = await api.createPersona(draft);
        syncPersonasInStore(list);
        const created = list.find((item) => !prevIds.has(item.id));
        toast("success", t("profiles.created", { name: trimmedName }));
        onSaved?.(list, created?.id);
        onClose();
      }
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const handleReset = async () => {
    if (!persona || !persona.builtin) return;
    setSaving(true);
    try {
      const list = await api.resetPersona(persona.id);
      syncPersonasInStore(list);
      toast("success", t("profiles.restored", { name: persona.name }));
      onSaved?.(list, persona.id);
      onClose();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!persona) return;
    if (!confirmDelete) {
      setConfirmDelete(true);
      return;
    }
    setSaving(true);
    try {
      const list = await api.deletePersona(persona.id);
      syncPersonasInStore(list);
      toast("success", t("profiles.deleted", { name: persona.name }));
      onSaved?.(list);
      onClose();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={persona ? t("profiles.editTitle", { name: persona.name }) : t("profiles.newTitle")}
      width={620}
      footer={
        <>
          {persona ? (
            <>
              {!persona.builtin ? (
                <Button
                  variant={confirmDelete ? "danger" : "ghost"}
                  size="sm"
                  icon="trash"
                  disabled={saving}
                  className="mr-auto"
                  onClick={() => void handleDelete()}
                >
                  {confirmDelete ? t("profiles.confirmDelete") : t("profiles.delete")}
                </Button>
              ) : null}
              {persona.builtin ? (
                <Button
                  variant="ghost"
                  size="sm"
                  icon="restore"
                  disabled={saving}
                  className="mr-auto"
                  onClick={() => void handleReset()}
                >
                  {t("profiles.restoreDefaults")}
                </Button>
              ) : null}
            </>
          ) : null}
          <Button variant="ghost" disabled={saving} onClick={onClose}>
            {t("profiles.cancel")}
          </Button>
          <Button variant="primary" loading={saving} onClick={() => void submit()}>
            {t("profiles.save")}
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={t("profiles.nameLabel")} hint={t("profiles.nameHint")}>
            <Input
              value={form.name}
              maxLength={32}
              placeholder={t("profiles.namePlaceholder")}
              onChange={(event) => setForm({ ...form, name: event.target.value })}
            />
          </Field>
          <Field label={t("profiles.taglineLabel")} hint={t("profiles.taglineHint")}>
            <Input
              value={form.tagline}
              maxLength={80}
              placeholder={t("profiles.taglinePlaceholder")}
              onChange={(event) => setForm({ ...form, tagline: event.target.value })}
            />
          </Field>
        </div>

        <div>
          <span className="mb-1.5 block text-[12px] font-medium text-ink2">{t("profiles.iconLabel")}</span>
          <div className="flex flex-wrap gap-1.5">
            {PERSONA_ICONS.map((item) => {
              const active = form.icon === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  onClick={() => setForm({ ...form, icon: item.id })}
                  className={cx(
                    "inline-flex h-[32px] items-center gap-1.5 rounded-[9px] border px-2.5 text-[12px] font-medium transition-colors tactile",
                    active
                      ? "border-accent-line bg-accent-soft text-accent"
                      : "border-line bg-transparent text-ink2 hover:border-line-strong hover:bg-well/70 hover:text-ink",
                  )}
                >
                  <Icon name={item.id} size={13.5} />
                  <span>{t(item.labelKey)}</span>
                </button>
              );
            })}
          </div>
        </div>

        <Field
          label={t("profiles.systemPromptLabel")}
          hint={t("profiles.systemPromptHint")}
        >
          <Textarea
            rows={7}
            value={form.systemPrompt}
            maxLength={8000}
            placeholder={t("profiles.systemPromptPlaceholder")}
            onChange={(event) => setForm({ ...form, systemPrompt: event.target.value })}
          />
        </Field>

        <IdentityEditorSection
          value={form.identity}
          onChange={(identity) =>
            setForm((prev) => ({ ...prev, identity }))
          }
          personaId={persona?.id ?? null}
        />

        <div className="rounded-[12px] border border-line bg-well/40 p-3.5 space-y-3">
          <div>
            <div className="mb-1.5 flex items-baseline justify-between">
              <span className="text-[12px] font-medium text-ink2">{t("profiles.thinkingOverride")}</span>
              <span className="text-[11px] text-ink3">{t("profiles.thinkingOverrideHint")}</span>
            </div>
            <Segmented
              value={form.thinkingChoice}
              onChange={(thinkingChoice) => setForm({ ...form, thinkingChoice })}
              options={[
                { value: "inherit", label: t("profiles.thinkingInherit") },
                { value: "off", label: t("profiles.thinkingOff") },
                { value: "on", label: t("profiles.thinkingOn") },
              ]}
            />
            {form.thinkingChoice === "on" ? (
              <div className="mt-2.5">
                <Segmented
                  size="sm"
                  value={form.reasoningEffort}
                  onChange={(reasoningEffort) => setForm({ ...form, reasoningEffort })}
                  options={[
                    { value: "low", label: "Low" },
                    { value: "medium", label: "Medium" },
                    { value: "high", label: "High" },
                    { value: "xhigh", label: "XHigh" },
                  ]}
                />
              </div>
            ) : null}
          </div>

          <div className="border-t border-line pt-3">
            <div className="flex items-center justify-between gap-3">
              <div>
                <div className="text-[12px] font-medium text-ink">{t("profiles.overrideSampling")}</div>
                <div className="text-[11px] text-ink3">
                  {t("profiles.overrideSamplingHint")}
                </div>
              </div>
              <Switch
                checked={form.overrideSampling}
                onChange={(overrideSampling) => setForm({ ...form, overrideSampling })}
                label={t("profiles.overrideSampling")}
              />
            </div>

            {form.overrideSampling ? (
              <div className="mt-3 grid grid-cols-2 gap-x-4 gap-y-3 border-t border-line/70 pt-3">
                <label className="block">
                  <span className="mb-1 flex items-baseline justify-between text-[11.5px] font-medium text-ink2">
                    {t("profiles.temperature")}
                    <span className="font-mono text-[11px] text-ink3">
                      {form.temperature.toFixed(2)}
                    </span>
                  </span>
                  <Slider
                    min={0}
                    max={2}
                    step={0.05}
                    value={form.temperature}
                    label={t("profiles.temperature")}
                    onChange={(temperature) => setForm({ ...form, temperature })}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 flex items-baseline justify-between text-[11.5px] font-medium text-ink2">
                    Top P
                    <span className="font-mono text-[11px] text-ink3">
                      {form.topP.toFixed(2)}
                    </span>
                  </span>
                  <Slider
                    min={0.01}
                    max={1}
                    step={0.01}
                    value={form.topP}
                    label="Top P"
                    onChange={(topP) => setForm({ ...form, topP })}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 flex items-baseline justify-between text-[11.5px] font-medium text-ink2">
                    Min P
                    <span className="font-mono text-[11px] text-ink3">
                      {form.minP.toFixed(2)}
                    </span>
                  </span>
                  <Slider
                    min={0}
                    max={1}
                    step={0.01}
                    value={form.minP}
                    label="Min P"
                    onChange={(minP) => setForm({ ...form, minP })}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 flex items-baseline justify-between text-[11.5px] font-medium text-ink2">
                    {t("profiles.presencePenalty")}
                    <span className="font-mono text-[11px] text-ink3">
                      {form.presencePenalty.toFixed(2)}
                    </span>
                  </span>
                  <Slider
                    min={-2}
                    max={2}
                    step={0.05}
                    value={form.presencePenalty}
                    label={t("profiles.presencePenalty")}
                    onChange={(presencePenalty) => setForm({ ...form, presencePenalty })}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 flex items-baseline justify-between text-[11.5px] font-medium text-ink2">
                    {t("profiles.repetitionPenalty")}
                    <span className="font-mono text-[11px] text-ink3">
                      {form.repetitionPenalty.toFixed(2)}
                    </span>
                  </span>
                  <Slider
                    min={0.5}
                    max={2}
                    step={0.01}
                    value={form.repetitionPenalty}
                    label={t("profiles.repetitionPenalty")}
                    onChange={(repetitionPenalty) => setForm({ ...form, repetitionPenalty })}
                  />
                </label>
                <label className="block">
                  <span className="mb-1 flex items-baseline justify-between text-[11.5px] font-medium text-ink2">
                    Top K
                    <span className="font-mono text-[11px] text-ink3">
                      {form.topK === 0 ? t("profiles.topKUnlimited") : form.topK}
                    </span>
                  </span>
                  <Slider
                    min={0}
                    max={100}
                    step={1}
                    value={form.topK}
                    label="Top K"
                    onChange={(topK) => setForm({ ...form, topK })}
                  />
                </label>
              </div>
            ) : null}
          </div>
        </div>
      </div>
    </Modal>
  );
}
