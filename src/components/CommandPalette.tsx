// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { isImageModel, isSpeechModel } from "../lib/capabilities";
import { cx, shortModel } from "../lib/format";
import type { EngineView, ModelRow, PageId } from "../lib/types";
import { useApp } from "../store";
import { Icon, type IconName } from "./Icon";
import { EngineMark, Pill, useOverlayEscape, usePresence } from "./ui";

interface PaletteItem {
  id: string;
  group: "页面导航" | "快捷操作" | "切换模型";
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

export function CommandPalette() {
  const { t } = useTranslation();
  const open = useApp((state) => state.commandPaletteOpen);
  const setOpen = useApp((state) => state.setCommandPaletteOpen);
  const providerEngines = useApp(
    (state) => state.snapshot?.providerEngines ?? [],
  );
  const chatEngines = providerEngines;
  const appearance = useApp((state) => state.snapshot?.settings.appearance ?? "system");
  const page = useApp((state) => state.page);
  const setPage = useApp((state) => state.setPage);
  const switchModel = useApp((state) => state.switchModel);
  const selectedModel = useApp((state) => state.selectedModel);
  const setSettingsSection = useApp((state) => state.setSettingsSection);
  const settingsSection = useApp((state) => state.settingsSection);
  const updateSettings = useApp((state) => state.updateSettings);
  const startNewChat = useApp((state) => state.startNewChat);
  const toast = useApp((state) => state.toast);

  const { mounted, state } = usePresence(open, 160);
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
        group: "页面导航" as const,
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
          group: "页面导航" as const,
          label: t(item.labelKey),
          subtitle: active ? t("palette.currentSubtitle") : t("palette.pageSettings"),
          keywords: `${item.keywords} 设置`,
          icon: item.icon,
          active,
          run: () => {
            setSettingsSection(item.id);
            setPage("settings");
          },
        };
      }),
    ];

    const actions: PaletteItem[] = [
      {
        id: "action:new-chat",
        group: "快捷操作",
        label: t("palette.newChat"),
        subtitle: t("palette.newChatSubtitle"),
        keywords: "new chat 新建 对话",
        icon: "compose",
        shortcut: "⌘N",
        run: () => startNewChat(),
      },
      {
        id: "action:manage-personas",
        group: "快捷操作",
        label: t("palette.managePersonas"),
        subtitle: t("palette.managePersonasSubtitle"),
        keywords: "persona identity 身份 预设 角色 去AI味 提示词",
        icon: "persona",
        run: () => {
          setSettingsSection("personas");
          setPage("settings");
        },
      },
      {
        id: "action:manage-voices",
        group: "快捷操作",
        label: t("palette.manageVoices"),
        subtitle: t("palette.manageVoicesSubtitle"),
        keywords: "voice speech tts 声音 音色 语音 预设",
        icon: "speaker",
        run: () => {
          setSettingsSection("voice");
          setPage("settings");
        },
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
        group: "快捷操作",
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
          group: "切换模型",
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
    setSettingsSection,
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
    const order: PaletteItem["group"][] = ["页面导航", "快捷操作", "切换模型"];
    const sections: Array<{ group: PaletteItem["group"]; rows: Array<{ item: PaletteItem; index: number }> }> = [];
    let cursor = 0;
    const indexMap = new Map<string, number>();
    for (const item of filtered) {
      indexMap.set(item.id, cursor);
      cursor += 1;
    }
    for (const group of order) {
      const rows = filtered
        .filter((item) => item.group === group)
        .map((item) => ({ item, index: indexMap.get(item.id) ?? 0 }));
      if (rows.length) sections.push({ group, rows });
    }
    return sections;
  }, [filtered]);

  if (!mounted) return null;
  const closing = state === "closing";

  return (
    <div className="fixed inset-0 z-[70] flex items-start justify-center px-4 pt-[14vh]">
      <div
        className={cx(
          "glass-scrim-soft absolute inset-0",
          closing ? "animate-backdrop-out" : "animate-backdrop-in",
        )}
        onClick={closing ? undefined : () => setOpen(false)}
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("palette.dialogLabel")}
        className={cx(
          "glass-panel relative flex w-full max-w-[580px] flex-col overflow-hidden rounded-[18px]",
          closing ? "animate-modal-out pointer-events-none" : "animate-modal-in",
        )}
      >
        <div className="flex h-[52px] items-center gap-3 border-b border-line px-4">
          <Icon name="search" size={16} className="shrink-0 text-ink3" />
          <input
            ref={inputRef}
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder={t("palette.searchPlaceholder")}
            className="min-w-0 flex-1 bg-transparent text-[14px] text-ink outline-none placeholder:text-ink3"
          />
          <kbd className="rounded-[6px] border border-line bg-well px-1.5 py-0.5 font-mono text-[10.5px] text-ink3">
            Esc
          </kbd>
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
                  {section.group === "页面导航"
                    ? t("palette.groupPages")
                    : section.group === "快捷操作"
                      ? t("palette.groupActions")
                      : t("palette.groupLocalModels")}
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
                        "flex w-full items-center gap-2.5 rounded-[10px] px-2.5 py-2 text-left transition-colors duration-100 tactile",
                        selected
                          ? "bg-well text-ink"
                          : "border border-transparent text-ink2 hover:bg-well/55",
                      )}
                    >
                      {item.engine ? (
                        <EngineMark
                          engine={item.engine.id}
                          accent={item.engine.accent}
                          size={22}
                        />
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
                            <Pill tone="neutral" className="h-[18px] px-1.5 font-mono text-[10px]">
                              {item.model.quantization}
                            </Pill>
                          ) : null}
                          {item.loaded ? (
                            <Pill tone="good" dot className="h-[18px] px-1.5 text-[10px]">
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
                        <kbd className="tactile-pill-well shrink-0 rounded-[5px] px-1.5 py-0.5 font-mono text-[10.5px] text-ink2">
                          {item.shortcut}
                        </kbd>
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
          <span className="num">{t("palette.resultCount", { count: filtered.length })}</span>
        </div>
      </div>
    </div>
  );
}
