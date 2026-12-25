// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { convertFileSrc } from "@tauri-apps/api/core";

import {
  ACCENT_PRESETS,
  AccentPicker,
  Button,
  Card,
  CopyButton,
  Field,
  Icon,
  IconButton,
  Input,
  Modal,
  Pill,
  Row,
  SectionHeader,
  Segmented,
  Select,
  SettingsGroup,
  Skeleton,
  SidebarNav,
  Slider,
  Spinner,
  Switch,
  Tag,
  Textarea,
  cx,
  type SidebarNavGroup,
} from "midou-ui";

import appIcon from "../assets/app-icon.png";
import {
  PersonaEditorModal,
  resolvePersonaIcon,
} from "../components/PersonaEditorModal";
import { VoiceEditorModal } from "../components/VoiceEditorModal";
import { resolveAccentTheme } from "../lib/accent";
import { api, errorMessage } from "../lib/api";
import {
  DEFAULT_PERSONA_ID,
  DEFAULT_SETTINGS_VERSION,
  DEFAULT_SPEECH_STYLE,
  DEFAULT_VOICE_ID,
  resolvePersonaId,
} from "../lib/defaults";
import { useLocalImage } from "../lib/image";
import type {
  OmpOutput,
  OmpStatus,
  Persona,
  Settings,
  TrayIconMode,
  VoicePreset,
} from "../lib/types";
import { changeLanguage, currentLanguage, LANGUAGES } from "../i18n";
import { ProvidersPage } from "./Providers";
import { useApp } from "../store";

const FONT_PX_MIN = 12;
const FONT_PX_MAX = 18;
const FONT_PX_DEFAULT = 14;

/// 字号存成本地偏好：老版本存的是 small/normal/large 三档，换成数字时顺带迁移。
function storedFontPx(): number {
  const stored = Number(localStorage.getItem("mina.uiFontPx"));
  if (Number.isFinite(stored) && stored >= FONT_PX_MIN && stored <= FONT_PX_MAX) {
    return Math.round(stored);
  }
  return FONT_PX_DEFAULT;
}

const sections = [
  "providers",
  "general",
  "chat",
  "voice",
  "personas",
  "omp",
  "about",
] as const;

type SectionId = (typeof sections)[number];

const speechGroups = [
  { id: "female", label: "settings.voiceGroupFemale" },
  { id: "male", label: "settings.voiceGroupMale" },
  { id: "other", label: "settings.voiceGroupOther" },
] as const;

/// 身份头像：useLocalImage 状态机 → <img> / Skeleton / 错误占位。
/// 独立组件是因为 hook 不能放进条件分支或 .map。
function PersonaAvatar({ path }: { path: string }) {
  const image = useLocalImage(path);
  if (image.failed) {
    return (
      <span className="flex h-full w-full items-center justify-center text-ink3">
        <Icon name="image" size={15} />
      </span>
    );
  }
  if (image.pending || !image.src) {
    return <Skeleton variant="rect" width="100%" height="100%" />;
  }
  return (
    <img
      src={image.src}
      onError={image.handleImageError}
      alt=""
      draggable={false}
      className="h-full w-full object-cover object-top"
    />
  );
}

export function SettingsPage() {
  const { t } = useTranslation();
  const settings = useApp((state) => state.snapshot?.settings);
  const personas = useApp((state) => state.snapshot?.personas) ?? [];
  const voices = useApp((state) => state.snapshot?.voices) ?? [];
  const supportDir = useApp((state) => state.snapshot?.supportDir) ?? "";
  const logsDir = useApp((state) => state.snapshot?.logsDir) ?? "";
  const version = useApp((state) => state.snapshot?.version) ?? "";
  const hardware = useApp((state) => state.snapshot?.hardware);
  const updateSettings = useApp((state) => state.updateSettings);
  const setPage = useApp((state) => state.setPage);
  const setComposerDraft = useApp((state) => state.setComposerDraft);
  const toast = useApp((state) => state.toast);
  const rawSection = useApp((state) => state.settingsSection);
  const setSection = useApp((state) => state.setSettingsSection);
  const section: SectionId = sections.some((item) => item === rawSection)
    ? (rawSection as SectionId)
    : "general";

  const [draft, setDraft] = useState<Settings | null>(settings ?? null);
  const [fontPx, setFontPx] = useState(storedFontPx);
  const [resetOpen, setResetOpen] = useState(false);
  const [personaEditor, setPersonaEditor] = useState<{
    open: boolean;
    target: Persona | null;
  }>({ open: false, target: null });
  const [voiceEditor, setVoiceEditor] = useState<{
    open: boolean;
    target: VoicePreset | null;
  }>({ open: false, target: null });
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [confirmVoiceDeleteId, setConfirmVoiceDeleteId] = useState<string | null>(
    null,
  );
  // omp 状态只属于本页：探测是一次性动作，不是全局应用状态。
  const [ompStatus, setOmpStatus] = useState<OmpStatus | null>(null);
  const [ompBusy, setOmpBusy] = useState<
    "detect" | "install" | "check" | "update" | null
  >(null);
  const [ompOutput, setOmpOutput] = useState<OmpOutput | null>(null);
  const ompProbed = useRef(false);

  // draft 是全部分区共享的一份编辑副本，而保存或外部 settings://changed 都会换掉
  // settings 引用。这里只覆盖用户没改过的键：其它分区尚未保存的编辑不会被整体回退，
  // 没有未保存编辑时仍会完整跟随外部变化。
  const draftBaseline = useRef<Settings | null>(settings ?? null);
  useEffect(() => {
    if (!settings) return;
    const baseline = draftBaseline.current;
    setDraft((prev) => {
      if (!prev) return settings;
      const next = { ...prev };
      for (const key of Object.keys(settings) as Array<keyof Settings>) {
        if (baseline && !Object.is(prev[key], baseline[key])) continue;
        Object.assign(next, { [key]: settings[key] });
      }
      return next;
    });
    draftBaseline.current = settings;
  }, [settings]);

  useEffect(() => {
    localStorage.setItem("mina.uiFontPx", String(fontPx));
    document.documentElement.style.fontSize = `${fontPx}px`;
  }, [fontPx]);

  // 首次进入本分区才探测 omp：探测会 spawn `--version` 子进程，不能在启动
  // 或每次切换分区时跑。失败也不自动重试，交给「重新检测」按钮。
  useEffect(() => {
    if (section !== "omp" || ompProbed.current) return;
    ompProbed.current = true;
    setOmpBusy("detect");
    api
      .ompStatus()
      .then((status) => setOmpStatus(status))
      .catch((error) => toast("error", errorMessage(error)))
      .finally(() => setOmpBusy(null));
  }, [section, toast]);

  // 后端报告操作在进行时轮询：重挂载的探测若拿到 busy，操作结束后没有
  // 回调清状态，界面会永久停在「进行中」；轮询到 busy 变 false 即自清。
  useEffect(() => {
    if (section !== "omp" || !ompStatus?.busy) return;
    const timer = window.setInterval(() => {
      api
        .ompStatus()
        .then((status) => setOmpStatus(status))
        .catch(() => undefined);
    }, 2000);
    return () => window.clearInterval(timer);
  }, [section, ompStatus?.busy]);

  if (!settings || !draft || !hardware) return null;
  const effectiveDefaultPersonaId = resolvePersonaId(
    personas,
    settings.defaultPersonaId,
  );
  const defaultPersona =
    personas.find((item) => item.id === effectiveDefaultPersonaId) ?? null;
  const selectedVoice =
    voices.find(
      (item) =>
        item.id === draft.activeVoiceId &&
        item.style.trim() === draft.speechStyle.trim(),
    ) ??
    voices.find((item) => item.style.trim() === draft.speechStyle.trim()) ??
    null;

  const syncPersonas = (list: Persona[]) => {
    const current = useApp.getState().snapshot;
    if (current) {
      useApp.setState({ snapshot: { ...current, personas: list } });
    }
  };

  const syncVoices = (list: VoicePreset[]) => {
    const current = useApp.getState().snapshot;
    if (current) {
      useApp.setState({ snapshot: { ...current, voices: list } });
    }
  };

  const restoreBuiltinPersonas = async () => {
    const before = personas.length;
    try {
      const list = await api.restoreBuiltinPersonas();
      syncPersonas(list);
      const restored = list.length - before;
      toast(
        "success",
        restored > 0
          ? t("settings.personaRestoreDone", { count: restored })
          : t("settings.personaRestoreComplete"),
      );
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const restoreBuiltinVoices = async () => {
    const before = voices.length;
    try {
      const list = await api.restoreBuiltinVoices();
      syncVoices(list);
      const restored = list.length - before;
      toast(
        "success",
        restored > 0
          ? t("settings.voiceRestoreDone", { count: restored })
          : t("settings.voiceRestoreComplete"),
      );
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const save = async (patch: Partial<Settings>, label = t("settings.saved")) => {
    try {
      await updateSettings(patch);
      toast("success", label);
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  /// The icon has to change before the setting records it: if the native call
  /// fails, the stored value would promise a menu bar item that is not there.
  const toggleTrayIcon = async (mode: TrayIconMode) => {
    try {
      await api.setTrayIcon(mode);
      await updateSettings({ trayIcon: mode });
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const toggleLaunch = async (enabled: boolean) => {
    try {
      await api.setLaunchAtLogin(enabled);
      await updateSettings({ launchAtLogin: enabled });
      toast("success", enabled ? t("settings.launchAdded") : t("settings.launchRemoved"));
    } catch (error) {
      toast("error", errorMessage(error));
    }
  };

  const recheckOmp = async () => {
    if (ompBusy !== null) return;
    setOmpBusy("detect");
    try {
      setOmpStatus(await api.ompStatus());
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setOmpBusy(null);
    }
  };

  const installOmp = async () => {
    if (ompBusy !== null) return;
    setOmpBusy("install");
    setOmpOutput(null);
    try {
      const status = await api.ompInstall();
      setOmpStatus(status);
      toast(
        status.installed ? "success" : "warning",
        status.installed
          ? t("settings.ompInstallDone")
          : t("settings.ompInstallMissing"),
      );
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setOmpBusy(null);
    }
  };

  const updateOmp = async (checkOnly: boolean) => {
    if (ompBusy !== null) return;
    setOmpBusy(checkOnly ? "check" : "update");
    try {
      const output = checkOnly ? await api.ompCheckUpdate() : await api.ompUpdate();
      setOmpOutput(output);
      toast(
        output.exitCode === 0 ? "success" : "warning",
        checkOnly ? t("settings.ompCheckDone") : t("settings.ompUpdateDone"),
      );
      if (!checkOnly) {
        // 新二进制只在下次启动时生效；重新探测让卡片显示下次会话会用的版本。
        // 单独 try/catch：探测失败不能把已完成更新的成功提示盖掉。
        try {
          setOmpStatus(await api.ompStatus());
        } catch {
          // 探测只是信息性的，更新已经结束。
        }
      }
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setOmpBusy(null);
    }
  };

  // 模型提供商是整页分区：沿用同一套导航列与 1120px 容器宽度。
  const embedded = section === "providers";

  // 分区导航用 midou SidebarNav：菜单项渲染真实 <button>（含 aria-current），
  // 无障碍名称即分区标题，截图脚本按名称点击的契约保持不变。
  const navGroups: SidebarNavGroup[] = [
    {
      key: "models",
      title: t("settings.navGroupModels"),
      items: [{ key: "providers", label: t("settings.navProviders"), icon: "globe" }],
    },
    {
      key: "preferences",
      title: t("settings.navGroupPreferences"),
      items: [
        { key: "general", label: t("settings.navGeneral"), icon: "sliders" },
        { key: "chat", label: t("settings.navChat"), icon: "chat" },
        { key: "voice", label: t("settings.navVoice"), icon: "speaker" },
        { key: "personas", label: t("settings.navPersonas"), icon: "sparkles" },
      ],
    },
    {
      key: "app",
      title: t("settings.navGroupApp"),
      items: [
        { key: "omp", label: t("settings.navOmp"), icon: "terminal" },
        { key: "about", label: t("settings.navAbout"), icon: "info" },
      ],
    },
  ];

  return (
    <div className={cx(embedded ? "h-full min-h-0" : "h-full overflow-y-auto")}>
      <div
        className={cx(
          "mx-auto flex w-full items-start",
          embedded
            ? "h-full min-h-0 max-w-[1120px] gap-6 px-6 pt-5"
            : "max-w-[1120px] gap-6 px-6 pb-12 pt-5",
        )}
      >
        {/* SidebarNav 根节点自带 w-full：宽度由外层 div 给定，避免与库内
            宽度 utility 在级联里打架把内容列挤塌。 */}
        <div
          className={cx(
            "w-[196px] shrink-0",
            embedded ? "h-full" : "sticky top-5",
          )}
        >
          <SidebarNav
            className="h-full"
            groups={navGroups}
            value={section}
            onChange={(key) => setSection(key)}
          />
        </div>

        {embedded ? (
          <div className="h-full min-h-0 min-w-0 flex-1 overflow-hidden">
            {section === "providers" ? <ProvidersPage /> : null}
          </div>
        ) : (
        <div className="min-w-0 flex-1">
          {section === "general" ? (
            <div className="space-y-3.5">
              <SettingsGroup>
                <Row
                  title={t("settings.appearance")}
                  detail={t("settings.appearanceDetail")}
                >
                  <Select
                    value={draft.appearance}
                    onChange={(value) => {
                      setDraft({ ...draft, appearance: value });
                      void save({ appearance: value }, t("settings.appearanceSwitched"));
                    }}
                    options={[
                      { value: "system", label: t("settings.appearanceSystem") },
                      { value: "light", label: t("settings.appearanceLight") },
                      { value: "dark", label: t("settings.appearanceDark") },
                    ]}
                  />
                </Row>

                <Row
                  title={t("settings.language")}
                  detail={t("settings.languageDetail")}
                >
                  <Segmented
                    value={currentLanguage()}
                    onChange={(value) => changeLanguage(value)}
                    options={LANGUAGES.map((lang) => ({
                      value: lang.id,
                      label: lang.label,
                    }))}
                  />
                </Row>

                <Row
                  title={t("settings.fontPx")}
                  detail={t("settings.fontPxDetail", { min: FONT_PX_MIN, max: FONT_PX_MAX })}
                >
                  {/* Slider 根节点自带 w-full：宽度由外层 div 给定，
                      避免在 Row 的 auto 宽容器里塌成 0（同 SidebarNav 的教训）。 */}
                  <div className="w-44">
                    <Slider
                      min={FONT_PX_MIN}
                      max={FONT_PX_MAX}
                      step={1}
                      value={fontPx}
                      label={t("settings.fontPx")}
                      showValue
                      formatValue={(value) => `${value}px`}
                      onChange={(value) => setFontPx(value)}
                    />
                  </div>
                </Row>

                <Row
                  title={t("settings.accent")}
                  detail={t("settings.accentDetail")}
                >
                  <div className="flex items-center gap-2.5">
                    {/* 强调色受控于 settings：根 MidouProvider 同步 data-accent，
                        选中即全应用生效；accentSeed 是后端契约字段，界面不再编辑。 */}
                    <AccentPicker
                      value={resolveAccentTheme(settings.accentPreset)}
                      label={t("settings.accent")}
                      onChange={(accent) => {
                        void save(
                          { accentPreset: accent },
                          t("settings.accentPicked", {
                            label:
                              ACCENT_PRESETS.find((preset) => preset.id === accent)
                                ?.label ?? accent,
                          }),
                        );
                      }}
                    />
                    <Button
                      size="xs"
                      variant="secondary"
                      pill
                      onClick={() =>
                        void save({ accentPreset: "violet" }, t("settings.accentReset"))
                      }
                    >
                      {t("settings.restoreDefaults")}
                    </Button>
                  </div>
                </Row>

                <Row
                  title={t("settings.reduceMotion")}
                  detail={t("settings.reduceMotionDetail")}
                >
                  <Switch
                    checked={draft.reduceMotion}
                    onChange={(value) => {
                      setDraft({ ...draft, reduceMotion: value });
                      void save({ reduceMotion: value });
                    }}
                    label={t("settings.reduceMotion")}
                  />
                </Row>
                <Row
                  title={t("settings.mosaicAdult")}
                  detail={t("settings.mosaicAdultDetail")}
                >
                  <Switch
                    checked={draft.mosaicAdult}
                    onChange={(value) => {
                      setDraft({ ...draft, mosaicAdult: value });
                      void save({ mosaicAdult: value });
                    }}
                    label={t("settings.mosaicAdult")}
                  />
                </Row>
                <Row
                  title={t("settings.launchAtLogin")}
                  detail={t("settings.launchAtLoginDetail")}
                >
                  <Switch
                    checked={settings.launchAtLogin}
                    onChange={(value) => void toggleLaunch(value)}
                    label={t("settings.launchAtLogin")}
                  />
                </Row>
                <Row
                  title={t("settings.trayIcon")}
                  detail={t("settings.trayIconDetail")}
                >
                  <Segmented
                    value={settings.trayIcon}
                    onChange={(value) => void toggleTrayIcon(value)}
                    options={[
                      { value: "dock", label: t("settings.trayDockOnly") },
                      { value: "dock+menubar", label: t("settings.trayDockMenubar") },
                    ]}
                  />
                </Row>
              </SettingsGroup>

              <SettingsGroup>
                <Row
                  title={t("settings.restoreDefaults")}
                  detail={t("settings.resetDetail")}
                >
                  <Button size="xs" variant="secondary" pill onClick={() => setResetOpen(true)}>
                    {t("settings.restore")}
                  </Button>
                </Row>
              </SettingsGroup>
            </div>
          ) : null}

          {section === "chat" ? (
            <div className="space-y-4">
              <SectionHeader
                title={t("settings.chat")}
                detail={t("settings.chatDetail")}
              />
              <Card>
                <div className="grid gap-4 sm:grid-cols-2">
                  <Field
                    label={t("settings.temperature")}
                    hint={t("settings.temperatureHint", { value: draft.temperature.toFixed(2) })}
                  >
                    <Slider
                      min={0}
                      max={2}
                      step={0.05}
                      value={draft.temperature}
                      label={t("settings.temperature")}
                      onChange={(temperature) => setDraft({ ...draft, temperature })}
                    />
                  </Field>
                  <Field label="Top P" hint={`${draft.topP.toFixed(2)}`}>
                    <Slider
                      min={0.01}
                      max={1}
                      step={0.01}
                      value={draft.topP}
                      label="Top P"
                      onChange={(topP) => setDraft({ ...draft, topP })}
                    />
                  </Field>
                  <Field
                    label="Top K"
                    hint={draft.topK === 0 ? t("settings.topKUnlimited") : `${draft.topK}`}
                  >
                    <Slider
                      min={0}
                      max={100}
                      step={1}
                      value={draft.topK}
                      label="Top K"
                      onChange={(topK) => setDraft({ ...draft, topK })}
                    />
                  </Field>
                  <Field label="Min P" hint={`${draft.minP.toFixed(2)}`}>
                    <Slider
                      min={0}
                      max={1}
                      step={0.01}
                      value={draft.minP}
                      label="Min P"
                      onChange={(minP) => setDraft({ ...draft, minP })}
                    />
                  </Field>
                  <Field
                    label={t("settings.presencePenalty")}
                    hint={t("settings.presencePenaltyHint", { value: draft.presencePenalty.toFixed(2) })}
                  >
                    <Slider
                      min={-2}
                      max={2}
                      step={0.05}
                      value={draft.presencePenalty}
                      label={t("settings.presencePenalty")}
                      onChange={(presencePenalty) => setDraft({ ...draft, presencePenalty })}
                    />
                  </Field>
                  <Field
                    label={t("settings.repetitionPenalty")}
                    hint={t("settings.repetitionPenaltyHint", { value: draft.repetitionPenalty.toFixed(2) })}
                  >
                    <Slider
                      min={0.5}
                      max={2}
                      step={0.01}
                      value={draft.repetitionPenalty}
                      label={t("settings.repetitionPenalty")}
                      onChange={(repetitionPenalty) =>
                        setDraft({ ...draft, repetitionPenalty })
                      }
                    />
                  </Field>
                </div>
              </Card>

              <Card className="space-y-4">
                <div className="flex flex-wrap items-end gap-4">
                  <Field label={t("settings.maxOutput")} hint={t("settings.maxOutputHint")} className="w-[160px]">
                    <Input
                      type="number"
                      min={0}
                      value={draft.maxTokens || ""}
                      placeholder={t("settings.noLimit")}
                      onChange={(event) => setDraft({ ...draft, maxTokens: Number(event.target.value) || 0 })}
                    />
                  </Field>
                  <Field label={t("settings.thinkingMode")}>
                    <Segmented
                      value={draft.thinkingMode}
                      onChange={(value) => setDraft({ ...draft, thinkingMode: value })}
                      options={[
                        { value: "off", label: t("settings.off") },
                        { value: "on", label: t("settings.on") },
                      ]}
                    />
                  </Field>
                  {draft.thinkingMode === "on" ? (
                    <Field label={t("settings.reasoningLevel")}>
                      <Segmented
                        size="sm"
                        value={draft.reasoningEffort}
                        onChange={(value) => setDraft({ ...draft, reasoningEffort: value })}
                        options={[
                          { value: "low", label: "Low" },
                          { value: "medium", label: "Medium" },
                          { value: "high", label: "High" },
                          { value: "xhigh", label: "XHigh" },
                        ]}
                      />
                    </Field>
                  ) : null}
                </div>
                <Field label={t("settings.systemPrompt")} hint={t("settings.systemPromptHint")}>
                  <Textarea
                    rows={3}
                    value={draft.systemPrompt}
                    placeholder={t("settings.systemPromptPlaceholder")}
                    onChange={(event) => setDraft({ ...draft, systemPrompt: event.target.value })}
                  />
                </Field>
              </Card>

              <SettingsGroup>
                <Row
                  title={t("settings.personaPresets")}
                  detail={
                    defaultPersona
                      ? t("settings.defaultPersonaOn", { name: defaultPersona.name })
                      : t("settings.defaultPersonaDetail")
                  }
                >
                  <Button
                    size="xs"
                    variant="secondary"
                    icon="sparkles"
                    onClick={() => setSection("personas")}
                  >
                    {t("settings.managePersonas")}
                  </Button>
                </Row>
                <div className="flex justify-end gap-1.5 py-3.5">
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() =>
                      setDraft({
                        ...draft,
                        temperature: 1.0,
                        topP: 0.95,
                        topK: 20,
                        minP: 0,
                        presencePenalty: 0,
                        repetitionPenalty: 1.0,
                        maxTokens: 0,
                        thinkingMode: "on",
                        reasoningEffort: "medium",
                      })
                    }
                  >
                    {t("settings.restoreDefaults")}
                  </Button>
                  <Button
                    size="sm"
                    variant="primary"
                    onClick={() =>
                      void save({
                        temperature: draft.temperature,
                        topP: draft.topP,
                        topK: draft.topK,
                        minP: draft.minP,
                        presencePenalty: draft.presencePenalty,
                        repetitionPenalty: draft.repetitionPenalty,
                        maxTokens: draft.maxTokens,
                        thinkingMode: draft.thinkingMode,
                        reasoningEffort: draft.reasoningEffort,
                        systemPrompt: draft.systemPrompt,
                      })
                    }
                  >
                    {t("settings.saveChatParams")}
                  </Button>
                </div>
              </SettingsGroup>
            </div>
          ) : null}

          {section === "voice" ? (
            <div className="space-y-4">
              <SectionHeader
                title={t("settings.voice")}
                detail={t("settings.voiceDetail")}
                actions={
                  <>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon="restore"
                      onClick={() => void restoreBuiltinVoices()}
                    >
                      {t("settings.restoreBuiltin")}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      icon="spark"
                      onClick={() => {
                        setComposerDraft(t("settings.voiceCraftDraft"));
                        setPage("chat");
                        window.setTimeout(
                          () => window.dispatchEvent(new Event("mina:focus-composer")),
                          90,
                        );
                      }}
                    >
                      {t("settings.aiCraft")}
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      icon="plus"
                      onClick={() => setVoiceEditor({ open: true, target: null })}
                    >
                      {t("settings.newVoice")}
                    </Button>
                  </>
                }
              />
              <Card>
                <span className="mb-2.5 block text-[11.5px] font-medium text-ink2">
                  {t("settings.voicePresets")}
                </span>
                {speechGroups.map((group) => {
                  const groupItems = voices.filter(
                    (preset) => preset.gender === group.id,
                  );
                  if (groupItems.length === 0) return null;
                  return (
                    <div key={group.id} className="mb-3.5 last:mb-0">
                      <span className="mb-1.5 block text-[10.5px] font-medium text-ink3">
                        {t(group.label)}
                      </span>
                      <div className="grid gap-2 sm:grid-cols-2">
                        {groupItems.map((preset) => {
                          const active =
                            (draft.activeVoiceId
                              ? draft.activeVoiceId === preset.id
                              : draft.speechStyle.trim() === preset.style.trim()) &&
                            draft.speechStyle.trim() === preset.style.trim();
                          return (
                            <Card
                              key={preset.id}
                              variant="interactive"
                              selected={active}
                              padding="sm"
                              role="button"
                              tabIndex={0}
                              onClick={() =>
                                setDraft({
                                  ...draft,
                                  speechStyle: preset.style,
                                  activeVoiceId: preset.id,
                                })
                              }
                              onKeyDown={(event) => {
                                if (event.key === "Enter" || event.key === " ") {
                                  event.preventDefault();
                                  setDraft({
                                    ...draft,
                                    speechStyle: preset.style,
                                    activeVoiceId: preset.id,
                                  });
                                }
                              }}
                              className="group cursor-pointer text-left"
                            >
                              <div className="flex items-center justify-between gap-2">
                                <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                                  <span className="text-[12.5px] font-medium text-ink">
                                    {preset.name}
                                  </span>
                                  <Tag>{preset.builtin ? t("settings.builtin") : t("settings.custom")}</Tag>
                                  {preset.seed ? (
                                    <span className="font-mono text-[10px] text-ink3">
                                      {t("settings.seedLabel")} {preset.seed}
                                    </span>
                                  ) : null}
                                </div>
                                <div className="flex shrink-0 items-center gap-1.5">
                                  <button
                                    type="button"
                                    onClick={(event) => {
                                      event.stopPropagation();
                                      setVoiceEditor({ open: true, target: preset });
                                    }}
                                    className="rounded-[6px] px-1.5 py-0.5 text-[11px] text-ink3 opacity-75 transition-colors hover:bg-well hover:text-ink group-hover:opacity-100"
                                  >
                                    {t("settings.edit")}
                                  </button>
                                  {!preset.builtin ? (
                                    <button
                                      type="button"
                                      onClick={(event) => {
                                        event.stopPropagation();
                                        if (confirmVoiceDeleteId !== preset.id) {
                                          setConfirmVoiceDeleteId(preset.id);
                                          return;
                                        }
                                        setConfirmVoiceDeleteId(null);
                                        void api
                                          .deleteVoice(preset.id)
                                          .then((list) => {
                                            syncVoices(list);
                                            if (draft.activeVoiceId === preset.id) {
                                              setDraft({
                                                ...draft,
                                                activeVoiceId: null,
                                              });
                                            }
                                            toast("success", t("settings.voiceDeleted", { name: preset.name }));
                                          })
                                          .catch((error) =>
                                            toast("error", errorMessage(error)),
                                          );
                                      }}
                                      className={cx(
                                        "rounded-[6px] px-1.5 py-0.5 text-[11px] transition-colors hover:bg-well",
                                        confirmVoiceDeleteId === preset.id
                                          ? "text-bad"
                                          : "text-ink3 opacity-75 hover:text-ink group-hover:opacity-100",
                                      )}
                                    >
                                      {confirmVoiceDeleteId === preset.id
                                        ? t("settings.confirmDelete")
                                        : t("settings.delete")}
                                    </button>
                                  ) : null}
                                  {active ? (
                                    <Icon name="check" size={13} className="text-accent" />
                                  ) : null}
                                </div>
                              </div>
                              <span className="mt-0.5 block truncate text-[11px] text-ink3">
                                {preset.tagline || preset.style}
                              </span>
                            </Card>
                          );
                        })}
                      </div>
                    </div>
                  );
                })}
              </Card>
              <Card className="space-y-4">
                <Field
                  label={t("settings.voiceStyle")}
                  hint={t("settings.voiceStyleHint")}
                >
                  <Textarea
                    rows={4}
                    value={draft.speechStyle}
                    placeholder={t("settings.voiceStylePlaceholder")}
                    onChange={(event) => {
                      const nextStyle = event.target.value;
                      const matched = voices.find(
                        (item) => item.style.trim() === nextStyle.trim(),
                      );
                      setDraft({
                        ...draft,
                        speechStyle: nextStyle,
                        activeVoiceId: matched?.id ?? null,
                      });
                    }}
                  />
                </Field>
                <div className="flex items-center justify-between gap-3 border-t border-line pt-4">
                  <VoiceAuditionButton
                    style={draft.speechStyle}
                    voice={selectedVoice?.voice ?? null}
                    seed={selectedVoice?.seed ?? null}
                    sampleText={selectedVoice?.sampleText ?? null}
                  />
                  <div className="flex gap-1.5">
                    <Button
                      size="sm"
                      variant="ghost"
                      onClick={() => {
                        const fallback =
                          voices.find((item) => item.id === DEFAULT_VOICE_ID)
                            ?.style ?? DEFAULT_SPEECH_STYLE;
                        setDraft({
                          ...draft,
                          speechStyle: fallback,
                          activeVoiceId: DEFAULT_VOICE_ID,
                        });
                      }}
                    >
                      {t("settings.restoreDefaults")}
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      onClick={() =>
                        void save({
                          speechStyle: draft.speechStyle,
                          activeVoiceId: selectedVoice?.id ?? null,
                        })
                      }
                    >
                      {t("settings.saveVoice")}
                    </Button>
                  </div>
                </div>
                <p className="text-[11px] leading-relaxed text-ink3">
                  {t("settings.voiceNote")}
                </p>
              </Card>
            </div>
          ) : null}

          {section === "personas" ? (
            <div className="space-y-4">
              <SectionHeader
                title={t("settings.personaPresets")}
                detail={t("settings.personaPresetsDetail")}
                actions={
                  <>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon="restore"
                      onClick={() => void restoreBuiltinPersonas()}
                    >
                      {t("settings.restoreBuiltin")}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      icon="spark"
                      onClick={() => {
                        setComposerDraft(t("settings.personaCraftDraft"));
                        setPage("chat");
                        window.setTimeout(
                          () => window.dispatchEvent(new Event("mina:focus-composer")),
                          90,
                        );
                      }}
                    >
                      {t("settings.aiCraft")}
                    </Button>
                    <Button
                      size="sm"
                      variant="primary"
                      icon="plus"
                      onClick={() => setPersonaEditor({ open: true, target: null })}
                    >
                      {t("settings.newPersona")}
                    </Button>
                  </>
                }
              />

              <SettingsGroup>
                <Row
                  title={t("settings.defaultPersona")}
                  detail={t("settings.defaultPersonaDetail")}
                >
                  <Select
                    value={effectiveDefaultPersonaId}
                    onChange={(value) =>
                      void save(
                        { defaultPersonaId: value },
                        t("settings.defaultPersonaUpdated"),
                      )
                    }
                    options={personas.map((item) => ({
                      value: item.id,
                      label: item.name,
                    }))}
                    menuWidth={220}
                  />
                </Row>
              </SettingsGroup>

              <div className="space-y-2.5">
                {personas.map((item) => {
                  const isDefault = effectiveDefaultPersonaId === item.id;
                  const confirming = confirmDeleteId === item.id;
                  const avatarPath = item.identity?.referenceImages?.[0] ?? null;
                  const paramSummary = [
                    item.thinkingMode === "off"
                      ? t("settings.thinkingOff")
                      : item.thinkingMode === "on"
                        ? t("settings.thinkingOn", { effort: item.reasoningEffort ?? "medium" })
                        : null,
                    item.temperature !== null ? t("settings.temperatureValue", { value: item.temperature.toFixed(2) }) : null,
                    item.presencePenalty !== null
                      ? t("settings.presencePenaltyValue", { value: item.presencePenalty.toFixed(2) })
                      : null,
                  ]
                    .filter(Boolean)
                    .join(" · ");

                  return (
                    <Card key={item.id} selected={isDefault} padding="md">
                      <div className="flex items-start justify-between gap-3">
                        <div className="flex min-w-0 items-start gap-2.5">
                          {avatarPath ? (
                            <div className="mt-0.5 h-8 w-8 shrink-0 overflow-hidden rounded-[9px] border border-line bg-well">
                              <PersonaAvatar path={avatarPath} />
                            </div>
                          ) : (
                            <span
                              className={cx(
                                "mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-[9px]",
                                isDefault
                                  ? "bg-accent-soft text-accent"
                                  : "bg-well text-ink2",
                              )}
                            >
                              <Icon name={resolvePersonaIcon(item.icon)} size={15} />
                            </span>
                          )}
                          <div className="min-w-0">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="text-[13.5px] font-semibold text-ink">
                                {item.name}
                              </span>
                              {isDefault ? <Tag>{t("settings.default")}</Tag> : null}
                              {item.builtin ? <Tag>{t("settings.builtin")}</Tag> : null}
                              {item.identity?.name && item.identity.name !== item.name ? (
                                <Tag>{item.identity.name}</Tag>
                              ) : null}
                              {item.identity?.referenceImages?.length ? (
                                <Tag>{t("settings.imageCount", { count: item.identity.referenceImages.length })}</Tag>
                              ) : null}
                              {item.identity?.imageSeed ? (
                                <span className="font-mono text-[10.5px] text-ink3">
                                  {t("settings.seedLabel")} {item.identity.imageSeed}
                                </span>
                              ) : null}
                              {paramSummary ? (
                                <span className="font-mono text-[10.5px] text-ink3">
                                  {paramSummary}
                                </span>
                              ) : null}
                            </div>
                            {item.tagline ? (
                              <div className="mt-0.5 text-[12px] text-ink2">
                                {item.tagline}
                              </div>
                            ) : null}
                            {item.systemPrompt ? (
                              <div className="mt-1.5 line-clamp-2 text-[11.5px] leading-4.5 text-ink3">
                                {item.systemPrompt}
                              </div>
                            ) : null}
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-1">
                          {!isDefault ? (
                            <Button
                              size="xs"
                              variant="ghost"
                              onClick={() =>
                                void save(
                                  { defaultPersonaId: item.id },
                                  t("settings.defaultSet", { name: item.name }),
                                )
                              }
                            >
                              {t("settings.setDefault")}
                            </Button>
                          ) : null}
                          <Button
                            size="xs"
                            variant="secondary"
                            onClick={() => setPersonaEditor({ open: true, target: item })}
                          >
                            {t("settings.edit")}
                          </Button>
                          <Button
                            size="xs"
                            variant="ghost"
                            onClick={() => {
                              void api
                                .duplicatePersona(item.id)
                                .then((list) => {
                                  syncPersonas(list);
                                  toast("success", t("settings.personaDuplicated", { name: item.name }));
                                })
                                .catch((error) => toast("error", errorMessage(error)));
                            }}
                          >
                            {t("settings.duplicate")}
                          </Button>
                          {item.builtin ? (
                            <Button
                              size="xs"
                              variant="ghost"
                              onClick={() => {
                                void api
                                  .resetPersona(item.id)
                                  .then((list) => {
                                    syncPersonas(list);
                                    toast("success", t("settings.personaRestored", { name: item.name }));
                                  })
                                  .catch((error) => toast("error", errorMessage(error)));
                              }}
                            >
                              {t("settings.restoreDefaults")}
                            </Button>
                          ) : null}
                          {!item.builtin ? (
                            <Button
                              size="xs"
                              variant={confirming ? "danger" : "ghost"}
                              onClick={() => {
                                if (!confirming) {
                                  setConfirmDeleteId(item.id);
                                  return;
                                }
                                setConfirmDeleteId(null);
                                void api
                                  .deletePersona(item.id)
                                  .then((list) => {
                                    syncPersonas(list);
                                    toast("success", t("settings.personaDeleted", { name: item.name }));
                                  })
                                  .catch((error) => toast("error", errorMessage(error)));
                              }}
                            >
                              {confirming ? t("settings.confirmDelete") : t("settings.delete")}
                            </Button>
                          ) : null}
                        </div>
                      </div>
                    </Card>
                  );
                })}
              </div>
            </div>
          ) : null}

          {section === "omp" ? (
            <div className="space-y-4">
              <SettingsGroup>
                <Row
                  title={t("settings.ompTitle")}
                  detail={
                    ompStatus?.installed ? (
                      <span>
                        <span className="break-all font-mono text-[10px]">
                          {ompStatus.path}
                        </span>
                        {ompStatus.busy ? (
                          <span className="mt-0.5 block text-[10px] text-ink3">
                            {t("settings.ompOpRunning")}
                          </span>
                        ) : null}
                      </span>
                    ) : (
                      <span>
                        {t("settings.ompNotInstalledDetail")}
                        {ompStatus?.busy ? (
                          <span className="mt-0.5 block text-[10px] text-ink3">
                            {t("settings.ompOpRunning")}
                          </span>
                        ) : null}
                        {ompStatus?.note ? (
                          <span className="mt-0.5 block break-all text-[10px] text-ink3">
                            {ompStatus.note}
                          </span>
                        ) : null}
                      </span>
                    )
                  }
                >
                  <div className="flex items-center gap-1.5">
                    {ompBusy === "detect" ? (
                      <Spinner />
                    ) : ompStatus?.installed ? (
                      <>
                        <Pill tone="accent">
                          {ompStatus.version
                            ? `v${ompStatus.version}`
                            : t("settings.ompVersionUnknown")}
                        </Pill>
                        {/* 后端互斥占用时显示进行中，替代重新检测 */}
                        {ompBusy !== null || ompStatus.busy ? (
                          <Spinner />
                        ) : (
                          <IconButton
                            icon="refresh"
                            label={t("settings.ompRecheck")}
                            onClick={() => void recheckOmp()}
                          />
                        )}
                      </>
                    ) : (
                      <Button
                        size="sm"
                        variant="primary"
                        icon="download"
                        disabled={ompBusy !== null || ompStatus?.busy === true}
                        onClick={() => void installOmp()}
                      >
                        {ompBusy === "install"
                          ? t("settings.ompInstalling")
                          : t("settings.ompInstall")}
                      </Button>
                    )}
                    {/* 重新检测在未安装/探测失败状态仍可用 */}
                    {!ompStatus?.installed && ompBusy !== "detect" ? (
                      <IconButton
                        icon="refresh"
                        label={t("settings.ompRecheck")}
                        disabled={ompBusy !== null}
                        onClick={() => void recheckOmp()}
                      />
                    ) : null}
                  </div>
                </Row>
                <Row
                  title={t("settings.ompUpdateTitle")}
                  detail={t("settings.ompUpdateDetail")}
                >
                  <div className="flex gap-1.5">
                    <Button
                      size="sm"
                      variant="secondary"
                      icon="refresh"
                      disabled={
                        ompBusy !== null || ompStatus?.busy === true || !ompStatus?.installed
                      }
                      onClick={() => void updateOmp(true)}
                    >
                      {ompBusy === "check"
                        ? t("settings.ompChecking")
                        : t("settings.ompCheckUpdate")}
                    </Button>
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={
                        ompBusy !== null || ompStatus?.busy === true || !ompStatus?.installed
                      }
                      onClick={() => void updateOmp(false)}
                    >
                      {ompBusy === "update"
                        ? t("settings.ompUpdating")
                        : t("settings.ompUpdate")}
                    </Button>
                  </div>
                </Row>
                <Row
                  title={t("settings.ompLoginTitle")}
                  detail={t("settings.ompLoginDetail")}
                >
                  <CopyButton
                    text="omp"
                    label={t("settings.ompCopyCommand")}
                    copiedLabel={t("common.copied")}
                  />
                </Row>
              </SettingsGroup>
              {ompOutput ? (
                <Card>
                  <div className="text-[13px] font-semibold text-ink">
                    {t("settings.ompOutputTitle")}
                  </div>
                  <pre className="mt-2 max-h-64 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-line/70 p-3 font-mono text-[11px] leading-4 text-ink2">
                    {[ompOutput.stdout, ompOutput.stderr]
                      .filter((part) => part.trim().length > 0)
                      .join("\n") || t("settings.ompOutputEmpty")}
                  </pre>
                </Card>
              ) : null}
            </div>
          ) : null}
          {section === "about" ? (
            <div className="space-y-4">
              <Card>
                <div className="flex items-center gap-4">
                  <img
                    src={appIcon}
                    alt="MINA"
                    draggable={false}
                    className="h-11 w-11 shrink-0 object-contain"
                  />
                  <div className="min-w-0">
                    <div className="text-[16px] font-semibold tracking-[-0.015em] text-ink">
                      {t("settings.aboutName")} {version}
                    </div>
                    <div className="mt-0.5 text-[12px] text-ink3">
                      {t("settings.aboutTagline")}
                    </div>
                  </div>
                  <Pill tone="accent" className="ml-auto">
                    {t("settings.aboutDesktopRebuild")}
                  </Pill>
                </div>
              </Card>
              <SettingsGroup>
                <Row
                  title={t("settings.supportDir")}
                  detail={<span className="select-text break-all font-mono text-[10px]">{supportDir}</span>}
                >
                  <div className="flex gap-1">
                    <CopyButton
                      text={supportDir}
                      label={t("settings.copySupportDir")}
                      copiedLabel={t("common.copied")}
                    />
                    <IconButton
                      icon="folder"
                      label={t("settings.revealInFinder")}
                      onClick={() => void api.revealPath(supportDir)}
                    />
                  </div>
                </Row>
                <Row
                  title={t("settings.logDir")}
                  detail={<span className="font-mono text-[10px]">{logsDir}</span>}
                >
                  <IconButton
                    icon="folder"
                    label={t("settings.revealLogDir")}
                    onClick={() =>
                      void api.revealPath(logsDir).catch(() => undefined)
                    }
                  />
                </Row>
                <Row
                  title={t("settings.runtime")}
                  detail={`${hardware.platform} · ${hardware.chip}`}
                >
                  <span className="font-mono text-[11px] text-ink3">
                    {t("settings.cpuCores", { count: hardware.cpuCores })}
                  </span>
                </Row>
                <Row
                  title={t("settings.techStack")}
                  detail="Tauri 2 · Rust · React · Tailwind CSS · Vite"
                >
                  <Pill tone="neutral">{t("settings.rebuildBranch")}</Pill>
                </Row>
              </SettingsGroup>
            </div>
          ) : null}
        </div>
        )}
      </div>

      <Modal
        open={resetOpen}
        onClose={() => setResetOpen(false)}
        title={t("settings.resetTitle")}
        width={420}
        closeLabel={t("common.close")}
        footer={
          <>
            <Button variant="ghost" onClick={() => setResetOpen(false)}>
              {t("settings.cancel")}
            </Button>
            <Button
              variant="primary"
              onClick={async () => {
                setResetOpen(false);
                const reset: Partial<Settings> = {
                  appearance: "system",
                  accentPreset: "violet",
                  reduceMotion: false,
                  mosaicAdult: true,
                  temperature: 1.0,
                  topP: 0.95,
                  topK: 20,
                  minP: 0,
                  presencePenalty: 0,
                  repetitionPenalty: 1.0,
                  maxTokens: 0,
                  thinkingMode: "on",
                  reasoningEffort: "medium",
                  systemPrompt: "",
                  autoStartEngine: false,
                  settingsVersion: DEFAULT_SETTINGS_VERSION,
                  defaultPersonaId: DEFAULT_PERSONA_ID,
                  activeVoiceId: DEFAULT_VOICE_ID,
                  speechStyle: DEFAULT_SPEECH_STYLE,
                };
                // draft 会保留未保存的编辑，这里显式写回默认值，重置后界面才真的显示默认配置。
                setDraft((prev) => (prev ? { ...prev, ...reset } : prev));
                await save(reset, t("settings.resetDone"));
              }}
            >
              {t("settings.restore")}
            </Button>
          </>
        }
      >
        <p className="text-[12.5px] leading-5 text-ink2">
          {t("settings.resetBody")}
        </p>
      </Modal>

      <PersonaEditorModal
        open={personaEditor.open}
        onClose={() => setPersonaEditor({ open: false, target: null })}
        persona={personaEditor.target}
        settings={settings}
      />

      <VoiceEditorModal
        open={voiceEditor.open}
        onClose={() => setVoiceEditor({ open: false, target: null })}
        preset={voiceEditor.target}
        onSaved={(list, saved) => {
          const target = voiceEditor.target;
          if (
            target &&
            !list.some((item) => item.id === target.id) &&
            draft.activeVoiceId === target.id
          ) {
            setDraft((prev) =>
              prev ? { ...prev, activeVoiceId: null } : prev,
            );
          }
          if (saved && (!target || draft.activeVoiceId === saved.id)) {
            setDraft((prev) =>
              prev
                ? {
                    ...prev,
                    speechStyle: saved.style,
                    activeVoiceId: saved.id,
                  }
                : prev,
            );
          }
        }}
      />
    </div>
  );
}

function VoiceAuditionButton({
  style,
  voice,
  seed,
  sampleText,
}: {
  style: string;
  voice?: string | null;
  seed?: number | null;
  sampleText?: string | null;
}) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const [busy, setBusy] = useState(false);
  const [playing, setPlaying] = useState(false);
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const signature = `${style}\0${voice ?? ""}\0${seed ?? ""}\0${sampleText ?? ""}`;
  const signatureRef = useRef(signature);
  signatureRef.current = signature;

  // A new preset or an edited description must not reuse the previous clip:
  // the player below otherwise just replays the old audio on the next click.
  useEffect(() => {
    audioRef.current?.pause();
    audioRef.current = null;
    setPlaying(false);
  }, [style, voice, seed, sampleText]);

  useEffect(
    () => () => {
      audioRef.current?.pause();
      audioRef.current = null;
    },
    [],
  );

  const toggle = async () => {
    const audio = audioRef.current;
    if (audio) {
      if (audio.paused) {
        void audio.play().catch(() => toast("error", t("settings.auditionFailed")));
      } else {
        audio.pause();
      }
      return;
    }
    setBusy(true);
    const requested = signature;
    try {
      const path = await api.synthesizeSpeech({
        text: sampleText?.trim() || "晚上好，今天想聊点什么？",
        instructions: style.trim() || null,
        voice: voice ?? null,
        seed: seed ?? null,
      });
      // The user may have picked another preset while this render was queued.
      if (signatureRef.current !== requested) return;
      const next = new Audio(convertFileSrc(path));
      next.addEventListener("play", () => setPlaying(true));
      next.addEventListener("pause", () => setPlaying(false));
      next.addEventListener("ended", () => setPlaying(false));
      audioRef.current = next;
      await next.play();
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Button
      size="sm"
      variant="secondary"
      icon={playing ? "pause" : "speaker"}
      disabled={busy}
      onClick={() => void toggle()}
    >
      {busy ? t("settings.generating") : playing ? t("settings.pauseAudition") : t("settings.audition")}
    </Button>
  );
}