// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// 命令面板：⌘K 唤起的跨页跳转 / 快捷操作 / 本机模型切换浮层。
/// 开合完全由 store 驱动（commandPaletteOpen），⌘K 监听在 App 根部；这里只做
/// 面板内的搜索、分组、键盘导航与执行。Escape 走 midou 的叠层栈
/// （useOverlayEscape），面板盖在 Modal 上时先关面板、不掀翻下层浮层。
///
/// 视觉全部来自 midou-ui：玻璃面板 = Card variant="glass"，搜索 = SearchInput，
/// 快捷键徽标 = Kbd，量化标签 = Tag，常驻徽标 = Pill；引擎标识直接用品牌 logo
/// 图片（无 logo 的提供商引擎退化为图标+名称），不再有渐变字母块与私有动画。

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Card,
  Icon,
  Kbd,
  Pill,
  SearchInput,
  Tag,
  cx,
  useOverlayEscape,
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

const groupOrder: PaletteGroup[] = ["pages", "actions", "models"];

const groupLabelKey: Record<PaletteGroup, string> = {
  pages: "palette.groupPages",
  actions: "palette.groupActions",
  models: "palette.groupLocalModels",
};

/// 引擎品牌 logo：有 logo 文件的引擎直接上图；其余（提供商引擎等）退化为
/// 图标+名称，不再做渐变字母块。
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
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const closePalette = useCallback(() => setOpen(false), [setOpen]);

  // Escape only closes the palette while it is the topmost overlay, so ⌘K
  // stacked over a modal does not tear the modal down with it.
  useOverlayEscape(open, closePalette, { preventDefault: true });

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActiveIndex(0);
    const raf = requestAnimationFrame(() => inputRef.current?.focus());
    return () => cancelAnimationFrame(raf);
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
        run: () => startNewChat(),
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
          await updateSettings({ appearance: mode.id });
          toast("success", t("palette.appearanceSwitched"));
        },
      });
    }

    const modelItems: PaletteItem[] = [];
    for (const engine of chatEngines) {
      for (const model of engine.models) {
        // Image weights are a capability, not a chat model to switch to.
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

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return items;
    const tokens = needle.split(/\s+/).filter(Boolean);
    return items.filter((item) => {
      const hay = `${item.label} ${item.subtitle ?? ""} ${item.keywords ?? ""}`.toLowerCase();
      return tokens.every((token) => hay.includes(token));
    });
  }, [items, query]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (!filtered.length) return;
      if (event.key === "ArrowDown") {
        event.preventDefault();
        setActiveIndex((index) => (index + 1) % filtered.length);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        setActiveIndex((index) => (index - 1 + filtered.length) % filtered.length);
      } else if (event.key === "Enter") {
        event.preventDefault();
        const chosen = filtered[activeIndex];
        if (chosen) {
          setOpen(false);
          void chosen.run();
        }
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, filtered, activeIndex, setOpen]);

  useEffect(() => {
    const container = listRef.current;
    if (!container) return;
    const target = container.querySelector<HTMLElement>(`[data-idx="${activeIndex}"]`);
    target?.scrollIntoView({ block: "nearest" });
  }, [activeIndex, filtered.length]);

  const grouped = useMemo(() => {
    const sections: Array<{
      group: PaletteGroup;
      rows: Array<{ item: PaletteItem; index: number }>;
    }> = [];
    let cursor = 0;
    const indexMap = new Map<string, number>();
    for (const item of filtered) {
      indexMap.set(item.id, cursor);
      cursor += 1;
    }
    for (const group of groupOrder) {
      const rows = filtered
        .filter((item) => item.group === group)
        .map((item) => ({ item, index: indexMap.get(item.id) ?? 0 }));
      if (rows.length) sections.push({ group, rows });
    }
    return sections;
  }, [filtered]);

  if (!open) return null;

  return (
    <div className="fixed inset-0 z-[70] flex items-start justify-center px-4 pt-[14vh]">
      <div
        className="absolute inset-0 bg-ink/45"
        onClick={() => setOpen(false)}
      />
      <Card
        variant="glass"
        padding="none"
        role="dialog"
        aria-modal="true"
        aria-label={t("palette.dialogLabel")}
        className="relative flex w-full max-w-[580px] flex-col overflow-hidden"
      >
        <div className="flex items-center gap-3 border-b border-line px-4 py-3">
          <SearchInput
            ref={inputRef}
            value={query}
            onChange={setQuery}
            placeholder={t("palette.searchPlaceholder")}
            clearLabel={t("common.clearSearch")}
            containerClassName="min-w-0 flex-1"
          />
          <Kbd size="xs">Esc</Kbd>
        </div>

        <div ref={listRef} className="max-h-[410px] overflow-y-auto p-2">
          {grouped.length === 0 ? (
            <div className="py-12 text-center text-[12.5px] text-ink3">
              {t("palette.noResults")}
            </div>
          ) : (
            grouped.map((section) => (
              <div key={section.group} className="mb-2.5 last:mb-0">
                <div className="px-2.5 py-1 text-[11px] font-medium tracking-[0.02em] text-ink3">
                  {t(groupLabelKey[section.group])}
                </div>
                {section.rows.map(({ item, index }) => {
                  const selected = index === activeIndex;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      data-idx={index}
                      onMouseEnter={() => setActiveIndex(index)}
                      onClick={() => {
                        setOpen(false);
                        void item.run();
                      }}
                      className={cx(
                        "flex w-full items-center gap-2.5 rounded-[10px] px-2.5 py-2 text-left transition-colors duration-100",
                        selected
                          ? "bg-well text-ink"
                          : "border border-transparent text-ink2 hover:bg-well/55",
                      )}
                    >
                      {item.engine ? (
                        engineLogos[item.engine.id] ? (
                          <img
                            src={engineLogos[item.engine.id]}
                            alt={item.engine.name}
                            title={item.engine.name}
                            draggable={false}
                            className="h-[22px] w-[22px] shrink-0 object-contain"
                          />
                        ) : (
                          <span className="flex h-6 w-6 shrink-0 items-center justify-center text-ink3">
                            <Icon name="globe" size={14} />
                          </span>
                        )
                      ) : item.icon ? (
                        <span
                          className={cx(
                            "flex h-6 w-6 shrink-0 items-center justify-center",
                            selected ? "text-accent" : "text-ink3",
                          )}
                        >
                          <Icon name={item.icon} size={14} />
                        </span>
                      ) : null}

                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1.5">
                          <span className="truncate text-[13px] font-medium text-ink">
                            {item.label}
                          </span>
                          {item.model?.quantization ? (
                            <Tag>{item.model.quantization}</Tag>
                          ) : null}
                          {item.loaded ? (
                            <Pill tone="good" dot>
                              {t("palette.resident")}
                            </Pill>
                          ) : null}
                        </div>
                        {item.subtitle ? (
                          <div className="truncate text-[11px] text-ink3">
                            {item.subtitle}
                          </div>
                        ) : null}
                      </div>

                      {item.active ? (
                        <Icon name="check" size={13} className="shrink-0 text-accent" />
                      ) : null}
                      {item.shortcut ? (
                        <Kbd size="xs" className="shrink-0">
                          {item.shortcut}
                        </Kbd>
                      ) : null}
                    </button>
                  );
                })}
              </div>
            ))
          )}
        </div>

        <div className="flex items-center justify-between border-t border-line bg-well/35 px-4 py-2 text-[11px] text-ink3">
          <span>{t("palette.footerHint")}</span>
          <span className="tabular-nums">
            {t("palette.resultCount", { count: filtered.length })}
          </span>
        </div>
      </Card>
    </div>
  );
}