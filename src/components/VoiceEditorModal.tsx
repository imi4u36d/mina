// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { convertFileSrc } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Button, Callout, Field, Input, Modal, Segmented, Textarea } from "midou-ui";

import { api, errorMessage } from "../lib/api";
import type { VoiceDraft, VoiceGender, VoicePreset } from "../lib/types";
import { useApp } from "../store";

const DEFAULT_SAMPLE_TEXT = "晚上好，今天想聊点什么？";

interface EditorState {
  name: string;
  gender: VoiceGender;
  tagline: string;
  style: string;
  sampleText: string;
  seed: string;
  voice: string;
}

function normalizeGender(raw?: string | null): VoiceGender {
  if (raw === "male" || raw === "female" || raw === "other") {
    return raw;
  }
  return "female";
}

function makeInitialState(preset: VoicePreset | null): EditorState {
  if (!preset) {
    return {
      name: "",
      gender: "female",
      tagline: "",
      style: "",
      sampleText: DEFAULT_SAMPLE_TEXT,
      seed: "",
      voice: "",
    };
  }
  return {
    name: preset.name,
    gender: normalizeGender(preset.gender),
    tagline: preset.tagline,
    style: preset.style,
    sampleText: preset.sampleText || DEFAULT_SAMPLE_TEXT,
    seed: preset.seed ? String(preset.seed) : "",
    voice: preset.voice ?? "",
  };
}

function syncVoicesInStore(list: VoicePreset[]) {
  const current = useApp.getState().snapshot;
  if (current) {
    useApp.setState({ snapshot: { ...current, voices: list } });
  }
}

function parseSeed(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const parsed = Number.parseInt(trimmed, 10);
  if (!Number.isFinite(parsed) || parsed <= 0) return null;
  return parsed;
}

export function VoiceEditorModal({
  open,
  onClose,
  preset,
  onSaved,
}: {
  open: boolean;
  onClose: () => void;
  preset: VoicePreset | null;
  onSaved?: (list: VoicePreset[], saved?: VoicePreset) => void;
}) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const [form, setForm] = useState<EditorState>(() => makeInitialState(preset));
  const [saving, setSaving] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [auditionBusy, setAuditionBusy] = useState(false);
  const [playing, setPlaying] = useState(false);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const openRef = useRef(open);
  openRef.current = open;
  const signature = `${form.style}\0${form.voice}\0${form.seed}\0${form.sampleText}`;
  const signatureRef = useRef(signature);
  signatureRef.current = signature;

  useEffect(() => {
    if (!open) {
      audioRef.current?.pause();
      audioRef.current = null;
      setPlaying(false);
      return;
    }
    setForm(makeInitialState(preset));
    setSaving(false);
    setConfirmDelete(false);
  }, [open, preset]);

  useEffect(() => {
    audioRef.current?.pause();
    audioRef.current = null;
    setPlaying(false);
  }, [signature]);

  useEffect(
    () => () => {
      audioRef.current?.pause();
      audioRef.current = null;
    },
    [],
  );

  const toggleAudition = async () => {
    const audio = audioRef.current;
    if (audio) {
      if (audio.paused) {
        void audio.play().catch(() => toast("error", t("profiles.auditionPlayFailed")));
      } else {
        audio.pause();
      }
      return;
    }
    const text = form.sampleText.trim() || DEFAULT_SAMPLE_TEXT;
    const instructions = form.style.trim() || null;
    const voice = form.voice.trim() || null;
    const seed = parseSeed(form.seed);
    if (!instructions && !voice) {
      toast("warning", t("profiles.styleOrVoiceRequired"));
      return;
    }
    setAuditionBusy(true);
    const requested = signature;
    try {
      const path = await api.synthesizeSpeech({
        text,
        instructions,
        voice,
        seed,
      });
      if (signatureRef.current !== requested) return;
      // The modal may have been closed while synthesis was running; the close
      // handler had no audio to pause yet, so do not start playback here.
      if (!openRef.current) return;
      const next = new Audio(convertFileSrc(path));
      next.addEventListener("play", () => setPlaying(true));
      next.addEventListener("pause", () => setPlaying(false));
      next.addEventListener("ended", () => setPlaying(false));
      audioRef.current = next;
      await next.play();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setAuditionBusy(false);
    }
  };

  const submit = async () => {
    const trimmedName = form.name.trim();
    if (!trimmedName) {
      toast("warning", t("profiles.voiceNameRequired"));
      return;
    }
    const trimmedStyle = form.style.trim();
    const trimmedVoice = form.voice.trim();
    if (!trimmedStyle && !trimmedVoice) {
      toast("warning", t("profiles.voiceDescriptionRequired"));
      return;
    }
    const seedTrimmed = form.seed.trim();
    let parsedSeed: number | null = null;
    if (seedTrimmed) {
      parsedSeed = parseSeed(seedTrimmed);
      if (parsedSeed === null) {
        toast("warning", t("profiles.seedInvalid"));
        return;
      }
    }
    const draft: VoiceDraft = {
      name: trimmedName,
      gender: form.gender,
      tagline: form.tagline.trim(),
      style: trimmedStyle,
      voice: trimmedVoice || null,
      seed: parsedSeed,
      sampleText: form.sampleText.trim() || DEFAULT_SAMPLE_TEXT,
    };

    setSaving(true);
    try {
      if (preset) {
        const list = await api.updateVoice(preset.id, draft);
        syncVoicesInStore(list);
        const saved = list.find((item) => item.id === preset.id);
        toast("success", t("profiles.updated", { name: trimmedName }));
        onSaved?.(list, saved);
        onClose();
      } else {
        const prevIds = new Set(
          (useApp.getState().snapshot?.voices ?? []).map((item) => item.id),
        );
        const list = await api.createVoice(draft);
        syncVoicesInStore(list);
        const created = list.find((item) => !prevIds.has(item.id));
        toast("success", t("profiles.created", { name: trimmedName }));
        onSaved?.(list, created);
        onClose();
      }
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const handleReset = async () => {
    if (!preset || !preset.builtin) return;
    setSaving(true);
    try {
      const list = await api.resetVoice(preset.id);
      syncVoicesInStore(list);
      const restored = list.find((item) => item.id === preset.id);
      toast("success", t("profiles.restored", { name: preset.name }));
      onSaved?.(list, restored);
      onClose();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async () => {
    if (!preset) return;
    setSaving(true);
    try {
      const list = await api.deleteVoice(preset.id);
      syncVoicesInStore(list);
      toast("success", t("profiles.deleted", { name: preset.name }));
      onSaved?.(list);
      onClose();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const auditionLabel = auditionBusy
    ? t("profiles.generating")
    : playing
      ? t("profiles.pauseAudition")
      : t("profiles.audition");

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={preset ? t("profiles.voiceEditTitle", { name: preset.name }) : t("profiles.voiceNewTitle")}
      width={560}
      closeLabel={t("common.close")}
      footer={
        confirmDelete ? (
          // 删除确认走库内 Callout：替换 footer 内容，确认按钮始终停在用户
          // 点击删除时看到的位置（body 可滚动，放正文会被滚走）。
          <Callout
            tone="bad"
            icon="alertCircle"
            title={t("profiles.deleteConfirm")}
            action={
              <Button
                size="sm"
                variant="danger"
                disabled={saving}
                onClick={() => void handleDelete()}
              >
                {t("profiles.delete")}
              </Button>
            }
            onDismiss={() => setConfirmDelete(false)}
          />
        ) : (
          <>
            {preset ? (
              preset.builtin ? (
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
              ) : (
                <Button
                  variant="ghost"
                  size="sm"
                  icon="trash"
                  disabled={saving}
                  className="mr-auto"
                  onClick={() => setConfirmDelete(true)}
                >
                  {t("profiles.delete")}
                </Button>
              )
            ) : (
              <Button
                variant="secondary"
                size="sm"
                icon={playing ? "pause" : "speaker"}
                disabled={auditionBusy || saving}
                className="mr-auto"
                onClick={() => void toggleAudition()}
              >
                {auditionLabel}
              </Button>
            )}
            {preset ? (
              <Button
                variant="secondary"
                size="sm"
                icon={playing ? "pause" : "speaker"}
                disabled={auditionBusy || saving}
                onClick={() => void toggleAudition()}
              >
                {auditionLabel}
              </Button>
            ) : null}
            <Button variant="ghost" disabled={saving} onClick={onClose}>
              {t("profiles.cancel")}
            </Button>
            <Button variant="primary" loading={saving} onClick={() => void submit()}>
              {t("profiles.save")}
            </Button>
          </>
        )
      }
    >
      <div className="space-y-4">
        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={t("profiles.nameLabel")} hint={t("profiles.nameHint")}>
            <Input
              value={form.name}
              maxLength={32}
              placeholder={t("profiles.voiceNamePlaceholder")}
              onChange={(event) => setForm({ ...form, name: event.target.value })}
            />
          </Field>
          <Field label={t("profiles.genderLabel")}>
            <Segmented
              value={form.gender}
              onChange={(gender) => setForm({ ...form, gender })}
              options={[
                { value: "female", label: t("profiles.genderFemale") },
                { value: "male", label: t("profiles.genderMale") },
                { value: "other", label: t("profiles.genderOther") },
              ]}
            />
          </Field>
        </div>

        <Field label={t("profiles.voiceTaglineLabel")} hint={t("profiles.voiceTaglineHint")}>
          <Input
            value={form.tagline}
            maxLength={80}
            placeholder={t("profiles.voiceTaglinePlaceholder")}
            onChange={(event) => setForm({ ...form, tagline: event.target.value })}
          />
        </Field>

        <Field label={t("profiles.styleLabel")} hint={t("profiles.styleHint")}>
          <Textarea
            rows={4}
            value={form.style}
            maxLength={1200}
            placeholder={t("profiles.stylePlaceholder")}
            onChange={(event) => setForm({ ...form, style: event.target.value })}
          />
        </Field>

        <Field label={t("profiles.sampleTextLabel")} hint={t("profiles.sampleTextHint")}>
          <Input
            value={form.sampleText}
            maxLength={240}
            placeholder={DEFAULT_SAMPLE_TEXT}
            onChange={(event) => setForm({ ...form, sampleText: event.target.value })}
          />
        </Field>

        <div className="grid gap-3 sm:grid-cols-2">
          <Field label={t("profiles.seedLabel")} hint={t("profiles.seedHint")}>
            <Input
              value={form.seed}
              inputMode="numeric"
              placeholder={t("profiles.seedPlaceholder")}
              onChange={(event) =>
                setForm({ ...form, seed: event.target.value.replace(/\D/g, "") })
              }
            />
          </Field>
          <Field label={t("profiles.builtinVoiceLabel")} hint={t("profiles.builtinVoiceHint")}>
            <Input
              value={form.voice}
              maxLength={64}
              placeholder={t("profiles.builtinVoicePlaceholder")}
              onChange={(event) => setForm({ ...form, voice: event.target.value })}
            />
          </Field>
        </div>
      </div>
    </Modal>
  );
}