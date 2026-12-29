// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Button,
  Icon,
  IconButton,
  Select,
  type SelectGroup,
  type SelectOption,
} from "midou-ui";

import mlxserveLogo from "../assets/engine-mlxserve.png";
import mtplxLogo from "../assets/engine-mtplx.png";
import omlxLogo from "../assets/engine-omlx.png";
import splashLogo from "../assets/engine-splash.png";
import { isImageModel, isSpeechModel } from "../lib/capabilities";
import { shortModel } from "../lib/format";
import {
  THINKING_LEVELS,
  thinkingLevelFromSettings,
  thinkingLevelToSettings,
  type ThinkingLevel,
} from "../lib/thinking";
import type {
  EngineView,
  ModelRow,
  OmpModelOption,
  Settings,
} from "../lib/types";

const ENGINE_LOGOS: Record<string, string> = {
  splash: splashLogo,
  omlx: omlxLogo,
  mtplx: mtplxLogo,
  "mlx-serve": mlxserveLogo,
};

function providerGlyph(id: string) {
  const logo = ENGINE_LOGOS[id];
  if (logo) {
    return (
      <img
        src={logo}
        alt=""
        draggable={false}
        className="h-3 w-3 shrink-0 rounded-[3px] object-contain"
      />
    );
  }
  return <Icon name="globe" size={12} className="shrink-0 text-ink3" />;
}

function optionKey(engineId: string, modelId: string): string {
  return JSON.stringify([engineId, modelId]);
}

/// code（omp）模式的模型选择器：选项来自 omp ACP 的 configOptions，
/// 后端按 MINA 已启用提供商过滤；未读取到目录时显示加载/不可用占位。
export function OmpModelPicker({
  value,
  options,
  loading,
  error,
  disabled,
  onPick,
}: {
  value: string | null;
  options: OmpModelOption[];
  loading: boolean;
  error?: string | null;
  disabled?: boolean;
  onPick: (value: string) => void;
}) {
  const { t } = useTranslation();
  const selectOptions = useMemo<SelectOption<string>[]>(
    () =>
      options.map((option) => ({
        value: option.value,
        label: option.name || shortModel(option.value),
        keywords: `${option.value} ${option.name} ${option.description ?? ""}`,
        description:
          option.description && option.description !== option.value
            ? option.description
            : undefined,
      })),
    [options],
  );
  if (selectOptions.length === 0) {
    // 首次渲染到目录返回之间保持「加载中」，不要把空列表误报为不可用。
    const pending = loading || (!error && options.length === 0);
    return (
      <Button
        size="sm"
        variant="ghost"
        icon="models"
        disabled
        title={error ?? undefined}
      >
        {pending ? t("chat.ompModelLoading") : t("chat.ompModelUnavailable")}
      </Button>
    );
  }
  return (
    <Select
      value={value ?? ""}
      options={selectOptions}
      onChange={(next) => {
        if (next !== value) onPick(next);
      }}
      icon="models"
      size="sm"
      direction="up"
      align="right"
      menuWidth="max-content"
      ghost
      hideMenuScrollbar
      searchable
      searchPlaceholder={t("models.pickerSearch")}
      emptyText={t("models.pickerNoMatch")}
      className="max-w-[220px]"
      placeholder={value ? shortModel(value) : t("chat.pickModel")}
      disabled={disabled}
      ariaLabel={t("chat.pickModel")}
    />
  );
}

/// 对话输入区右侧选择器：分组可搜索模型 Select（Ghost-first、极简无标签选项行）、
/// 生成参数图标按钮与思考等级 Ghost-first Select，三者统一 30px 等高。
export function ModelThinkingPicker({
  engines,
  engineId,
  value,
  onPick,
  onGoProviders,
  onOpenParams,
  thinkingMode,
  reasoningEffort,
  onThinkingChange,
}: {
  engines: EngineView[];
  engineId: string | null;
  value: string | null;
  onPick: (engine: EngineView, model: ModelRow) => void;
  onGoProviders?: () => void;
  onOpenParams: () => void;
  thinkingMode: Settings["thinkingMode"];
  reasoningEffort: Settings["reasoningEffort"];
  onThinkingChange: (
    mode: Settings["thinkingMode"],
    effort?: Settings["reasoningEffort"],
  ) => void;
}) {
  const { t } = useTranslation();

  const { groups, pickMap } = useMemo(() => {
    const pickMap = new Map<string, { engine: EngineView; model: ModelRow }>();
    const groups: SelectGroup[] = engines
      .map((engine) => ({
        key: engine.id,
        label: (
          <span className="inline-flex items-center gap-1.5">
            {providerGlyph(engine.id)}
            {engine.name}
            {engine.id === engineId ? (
              <span className="rounded-[5px] bg-well px-1.5 py-px text-[9.5px] font-normal">
                {t("chat.current")}
              </span>
            ) : null}
          </span>
        ),
        options: engine.models
          .filter((model) => !isImageModel(model) && !isSpeechModel(model))
          .map((model) => {
            const key = optionKey(engine.id, model.id);
            pickMap.set(key, { engine, model });
            return {
              value: key,
              label: shortModel(model.id),
              keywords: `${model.id} ${model.name} ${engine.name} ${model.family ?? ""} ${model.quantization ?? ""}`,
            };
          }),
      }))
      .filter((group) => group.options.length > 0);
    return { groups, pickMap };
  }, [engines, engineId, t]);

  const selectedValue = useMemo(() => {
    if (!value) return "";
    if (engineId) {
      const key = optionKey(engineId, value);
      return pickMap.has(key) ? key : "";
    }
    for (const [key, entry] of pickMap) {
      if (entry.model.id === value) return key;
    }
    return "";
  }, [pickMap, engineId, value]);

  const handlePick = (key: string) => {
    const entry = pickMap.get(key);
    if (!entry) return;
    const alreadySelected =
      entry.model.id === value &&
      (!engineId || entry.engine.id === engineId);
    if (!alreadySelected) onPick(entry.engine, entry.model);
  };

  const currentLevel = thinkingLevelFromSettings(thinkingMode, reasoningEffort);
  const reasoningOptions = useMemo<SelectOption<ThinkingLevel>[]>(
    () => THINKING_LEVELS.map((lv) => ({ value: lv.id, label: lv.label })),
    [t],
  );

  // 思考等级变更的无障碍播报（aria-live）。
  const [announcement, setAnnouncement] = useState("");
  const announcedRef = useRef(currentLevel);
  useEffect(() => {
    if (announcedRef.current === currentLevel) return;
    announcedRef.current = currentLevel;
    const meta = THINKING_LEVELS.find((item) => item.id === currentLevel);
    if (meta) {
      setAnnouncement(
        t("chat.thinkingLevelTitle", { label: meta.label, detail: meta.detail }),
      );
    }
  }, [currentLevel, t]);

  return (
    <div className="inline-flex min-w-0 items-center gap-1.5">
      {groups.length > 0 ? (
        <Select
          value={selectedValue}
          groups={groups}
          onChange={handlePick}
          icon="models"
          size="sm"
          direction="up"
          align="right"
          menuWidth="max-content"
          ghost
          hideMenuScrollbar
          searchable
          searchPlaceholder={t("models.pickerSearch")}
          emptyText={t("models.pickerNoMatch")}
          className="max-w-[220px]"
          placeholder={value ? shortModel(value) : t("chat.pickModel")}
        />
      ) : onGoProviders ? (
        <Button
          size="sm"
          variant="ghost"
          icon="models"
          title={t("models.pickerNoWeightsHint")}
          onClick={onGoProviders}
        >
          {t("models.configureProviders")}
        </Button>
      ) : null}
      <IconButton
        size="iconMd"
        variant="ghost"
        icon="sliders"
        label={t("chat.generationParams")}
        onClick={onOpenParams}
      />
      <Select<ThinkingLevel>
        value={currentLevel}
        options={reasoningOptions}
        icon={currentLevel === "xhigh" ? "sparkles" : "spark"}
        size="sm"
        direction="up"
        align="right"
        menuWidth="max-content"
        ghost
        hideMenuScrollbar
        onChange={(next) => {
          const settings = thinkingLevelToSettings(next);
          onThinkingChange(settings.mode, settings.effort);
        }}
      />
      <span className="sr-only" aria-live="polite" aria-atomic="true">
        {announcement}
      </span>
    </div>
  );
}
