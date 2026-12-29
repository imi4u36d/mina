// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// 命令面板：⌘K 唤起的跨页跳转 / 快捷操作 / 模型切换浮层，基于 midou-ui 0.5.0
/// 的 CommandPalette 组件。自动聚焦、IME 安全 Escape 叠层栈与键盘导航均由库内处理。

import { useCallback, useEffect, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  CommandPalette as MidouCommandPalette,
  Icon,
  Pill,
  type CommandItem,
  type IconName,
} from "midou-ui";

import engineMtplxLogo from "../assets/engine-mtplx.png";
import engineMlxserveLogo from "../assets/engine-mlxserve.png";
import engineOmlxLogo from "../assets/engine-omlx.png";
import engineSplashLogo from "../assets/engine-splash.png";
import { isImageModel, isSpeechModel } from "../lib/capabilities";
import { shortModel } from "../lib/format";
import type { EngineView, ModelRow, PageId } from "../lib/types";
import { useApp } from "../store";

type PaletteGroup = "pages" | "actions" | "models";

interface PaletteItem {
  id: string;
  group: PaletteGroup;
  label: string;
  subtitle?: string;
  keywords?: string;
  icon?: IconName;
  engine?: EngineView;
  model?: ModelRow;
  loaded?: boolean;
  active?: boolean;
  shortcut?: string;
  run: () => void | Promise<void>;
}

const pageShortcuts: Array<{
  id: PageId;
  labelKey: string;
  icon: IconName;
  shortcut: string;
  keywords: string;
}> = [
  { id: "chat", labelKey: "palette.pageChat", icon: "chat", shortcut: "⌘1", keywords: "chat 对话 聊天" },
  { id: "resources", labelKey: "palette.pageResources", icon: "folder", shortcut: "⌘2", keywords: "resources 资源 图片 视频 目录" },
  { id: "settings", labelKey: "palette.pageSettings", icon: "settings", shortcut: "⌘,", keywords: "settings 设置 偏好 外观" },
];

/// 模型提供商是设置页里的分区，入口放在「页面导航」组里直达。
const sectionShortcuts: Array<{
  id: string;
  labelKey: string;
  icon: IconName;
  keywords: string;
}> = [
  { id: "providers", labelKey: "palette.sectionProviders", icon: "globe", keywords: "providers api openai anthropic deepseek gemini 提供商 模型" },
];

const engineLogos: Record<string, string> = {
  splash: engineSplashLogo,
  omlx: engineOmlxLogo,
  mtplx: engineMtplxLogo,
  "mlx-serve": engineMlxserveLogo,
};

export function CommandPalette() {
  const { t } = useTranslation();
  const open = useApp((state) => state.commandPaletteOpen);
  const setOpen = useApp((state) => state.setCommandPaletteOpen);
  const chatEngines = useApp((state) => state.snapshot?.providerEngines ?? []);
  const appearance = useApp((state) => state.snapshot?.settings.appearance ?? "system");
  const page = useApp((state) => state.page);
  const setPage = useApp((state) => state.setPage);
  const switchModel = useApp((state) => state.switchModel);
  const selectedModel = useApp((state) => state.selectedModel);
  const settingsSection = useApp((state) => state.settingsSection);
  const openSettingsSection = useApp((state) => state.openSettingsSection);
  const updateSettings = useApp((state) => state.updateSettings);
  const startNewChat = useApp((state) => state.startNewChat);
  const toast = useApp((state) => state.toast);

  const [query, setQuery] = useState("");

  useEffect(() => {
    if (!open) return;
    setQuery("");
  }, [open]);

  const items = useMemo<PaletteItem[]>(() => {
    const navItems: PaletteItem[] = [
      ...pageShortcuts.map((item) => ({
        id: `nav:${item.id}`,
        group: "pages" as const,
        label: t(item.labelKey),
        subtitle: page === item.id ? t("palette.currentSubtitle") : undefined,
        keywords: item.keywords,
        icon: item.icon,
        active: page === item.id,
        shortcut: item.shortcut || undefined,
        run: () => setPage(item.id),
      })),
      ...sectionShortcuts.map((item) => {
        const active = page === "settings" && settingsSection === item.id;
        return {
          id: `nav:settings:${item.id}`,
          group: "pages" as const,
          label: t(item.labelKey),
          subtitle: active ? t("palette.currentSubtitle") : t("palette.pageSettings"),
          keywords: `${item.keywords} 设置`,
          icon: item.icon,
          active,
          run: () => openSettingsSection(item.id),
        };
      }),
    ];

    const actions: PaletteItem[] = [
      {
        id: "action:new-chat",
        group: "actions",
        label: t("palette.newChat"),
        subtitle: t("palette.newChatSubtitle"),
        keywords: "new chat 新建 对话",
        icon: "compose",
        shortcut: "⌘N",
        run: () => {
          void startNewChat();
        },
      },
      {
        id: "action:manage-personas",
        group: "actions",
        label: t("palette.managePersonas"),
        subtitle: t("palette.managePersonasSubtitle"),
        keywords: "persona identity 身份 预设 角色 去AI味 提示词",
        icon: "sparkles",
        run: () => openSettingsSection("personas"),
      },
      {
        id: "action:manage-voices",
        group: "actions",
        label: t("palette.manageVoices"),
        subtitle: t("palette.manageVoicesSubtitle"),
        keywords: "voice speech tts 声音 音色 语音 预设",
        icon: "speaker",
        run: () => openSettingsSection("voice"),
      },
    ];

    const appearances: Array<{
      id: "system" | "light" | "dark";
      label: string;
    }> = [
      { id: "system", label: t("palette.appearanceSystem") },
      { id: "light", label: t("palette.appearanceLight") },
      { id: "dark", label: t("palette.appearanceDark") },
    ];
    for (const mode of appearances) {
      const active = appearance === mode.id;
      actions.push({
        id: `appearance:${mode.id}`,
        group: "actions",
        label: mode.label,
        keywords: `theme appearance 主题 外观 日间 夜间 ${mode.id}`,
        icon: "sliders",
        active,
        run: async () => {
          if (await updateSettings({ appearance: mode.id })) {
            toast("success", t("palette.appearanceSwitched"));
          }
        },
      });
    }

    const modelItems: PaletteItem[] = [];
    for (const engine of chatEngines) {
      for (const model of engine.models) {
        if (isImageModel(model) || isSpeechModel(model)) continue;
        const loaded =
          engine.runtime.model === model.id ||
          engine.runtime.loadedModels.includes(model.id);
        const active = selectedModel === model.id;
        modelItems.push({
          id: `model:${engine.id}:${model.id}`,
          group: "models",
          label: shortModel(model.id),
          subtitle: engine.name,
          keywords: `${model.id} ${engine.name} ${model.family ?? ""} ${model.quantization ?? ""}`,
          engine,
          model,
          loaded,
          active,
          run: () => {
            setPage("chat");
            void switchModel(engine.id, model.id);
          },
        });
      }
    }

    return [...navItems, ...actions, ...modelItems];
  }, [
    chatEngines,
    appearance,
    page,
    selectedModel,
    settingsSection,
    setPage,
    switchModel,
    openSettingsSection,
    updateSettings,
    startNewChat,
    toast,
    t,
  ]);

  /// 库 CommandItem 映射：组名经 i18n 呈现；模型项的提供商图标与量化/常驻
  /// 胶囊进右侧 badge 槽（库 icon 槽只收 IconName）。
  const commandItems = useMemo<CommandItem[]>(
    () =>
      items.map((item) => ({
        id: item.id,
        group:
          item.group === "pages"
            ? t("palette.groupPages")
            : item.group === "actions"
              ? t("palette.groupActions")
              : t("palette.groupLocalModels"),
        title: item.label,
        subtitle: item.subtitle,
        keywords: item.keywords ? [item.keywords] : [],
        icon: item.icon ?? (item.engine ? "globe" : undefined),
        shortcut: item.shortcut ? [item.shortcut] : [],
        badge:
          item.engine ||
          item.model?.quantization ||
          item.loaded ||
          item.active ? (
            <span className="flex shrink-0 items-center gap-1.5">
              {item.engine && engineLogos[item.engine.id] ? (
                <img
                  src={engineLogos[item.engine.id]}
                  alt={item.engine.name}
                  title={item.engine.name}
                  draggable={false}
                  className="h-[18px] w-[18px] shrink-0 object-contain"
                />
              ) : null}
              {item.model?.quantization ? (
                <Pill tone="neutral" className="h-[18px] px-1.5 font-mono text-[10px]">
                  {item.model.quantization}
                </Pill>
              ) : null}
              {item.loaded ? (
                <Pill tone="good" dot className="h-[18px] px-1.5 text-[10px]">
                  {t("palette.resident")}
                </Pill>
              ) : null}
              {item.active ? (
                <Icon name="check" size={13} className="text-accent" />
              ) : null}
            </span>
          ) : undefined,
        onSelect: () => {
          void item.run();
        },
      })),
    [items, t],
  );

  /// 多词全部命中过滤（标题 + 副标题 + keywords）。
  const commandFilter = useCallback((item: CommandItem, rawQuery: string) => {
    const needle = rawQuery.trim().toLowerCase();
    if (!needle) return true;
    const tokens = needle.split(/\s+/).filter(Boolean);
    const hay =
      `${item.title} ${item.subtitle ?? ""} ${item.keywords?.join(" ") ?? ""}`.toLowerCase();
    return tokens.every((token) => hay.includes(token));
  }, []);

  const filteredCount = useMemo(
    () => commandItems.filter((item) => commandFilter(item, query)).length,
    [commandItems, commandFilter, query],
  );

  return (
    <MidouCommandPalette
      open={open}
      onClose={() => setOpen(false)}
      items={commandItems}
      query={query}
      onQueryChange={setQuery}
      filter={commandFilter}
      placeholder={t("palette.searchPlaceholder")}
      emptyText={t("palette.noResults")}
      ariaLabel={t("palette.dialogLabel")}
      maxWidth={580}
      footer={
        <>
          <span>{t("palette.footerHint")}</span>
          <span className="tabular-nums">
            {t("palette.resultCount", { count: filteredCount })}
          </span>
        </>
      }
    />
  );
}
