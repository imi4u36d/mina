// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  Button,
  Card,
  Field,
  Icon,
  IconButton,
  Input,
  Skeleton,
  Tag,
  Textarea,
  cx,
} from "midou-ui";

import { api, errorMessage } from "../lib/api";
import { isImageModel } from "../lib/capabilities";
import { shortModel } from "../lib/format";
import { useLocalImage } from "../lib/image";
import type { SelfIdentity } from "../lib/types";
import { useApp } from "../store";

const MAX_REFERENCE_IMAGES = 4;

export function emptySelfIdentity(): SelfIdentity {
  return {
    name: "",
    genderAge: "",
    body: "",
    appearance: "",
    style: "",
    imagePrompt: "",
    imageSeed: null,
    imageModel: null,
    referenceImages: [],
  };
}

function generateRandomSeed(): number {
  return Math.floor(100000 + Math.random() * 899999999);
}

/// 单张形象照缩略图：useLocalImage 状态机 → <img> / Skeleton / 错误占位。
/// 独立组件是因为 hook 不能放进 .map（图片增删会改变 hook 数量）。
function ReferenceImageTile({
  path,
  primary,
  onOpen,
  onSetPrimary,
  onRemove,
}: {
  path: string;
  primary: boolean;
  onOpen: () => void;
  onSetPrimary: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const image = useLocalImage(path);
  return (
    <div
      className={cx(
        "group relative overflow-hidden rounded-[10px] border bg-surface",
        primary ? "border-accent-line" : "border-line",
      )}
    >
      <button
        type="button"
        onClick={onOpen}
        className="block aspect-square w-full overflow-hidden bg-well"
        title={t("profiles.viewImage")}
      >
        {image.failed ? (
          <span className="flex h-full w-full items-center justify-center text-ink3">
            <Icon name="image" size={20} />
          </span>
        ) : image.pending || !image.src ? (
          <Skeleton variant="rect" width="100%" height="100%" />
        ) : (
          <img
            src={image.src}
            onError={image.handleImageError}
            alt=""
            draggable={false}
            className="h-full w-full object-cover object-top"
          />
        )}
      </button>
      {primary ? (
        <span className="absolute left-1.5 top-1.5 rounded-full bg-accent px-1.5 py-[1px] text-[9.5px] font-medium text-on-accent shadow-sm">
          {t("profiles.primaryImage")}
        </span>
      ) : null}
      <div className="flex items-center justify-between gap-1 border-t border-line bg-surface/95 px-1.5 py-1 text-[10.5px]">
        {primary ? (
          <span className="text-ink3">{t("profiles.currentPrimary")}</span>
        ) : (
          <button
            type="button"
            onClick={onSetPrimary}
            className="text-accent hover:underline"
          >
            {t("profiles.setPrimary")}
          </button>
        )}
        <button
          type="button"
          onClick={onRemove}
          aria-label={t("profiles.removeImageAria")}
          className="text-ink3 hover:text-bad"
        >
          {t("profiles.remove")}
        </button>
      </div>
    </div>
  );
}

export function IdentityEditorSection({
  value,
  onChange,
  personaId,
  compact = false,
}: {
  value: SelfIdentity;
  onChange: (next: SelfIdentity) => void;
  personaId?: string | null;
  compact?: boolean;
}) {
  const { t } = useTranslation();
  const toast = useApp((state) => state.toast);
  const engines = useApp((state) => state.snapshot?.engines ?? []);
  const providerEngines = useApp(
    (state) => state.snapshot?.providerEngines ?? [],
  );
  const [generating, setGenerating] = useState(false);
  const [picking, setPicking] = useState(false);
  // 肖像生成要跑数十秒，期间文本仍可编辑；完成时按最新值合并，避免回退用户输入。
  const valueRef = useRef(value);
  valueRef.current = value;

  const imageModels = useMemo(
    () =>
      [...engines, ...providerEngines]
        .flatMap((engine) => engine.models)
        .filter(isImageModel),
    [engines, providerEngines],
  );
  const hasImageModel = imageModels.length > 0;

  const updateField = <K extends keyof SelfIdentity>(key: K, nextVal: SelfIdentity[K]) => {
    onChange({ ...value, [key]: nextVal });
  };

  const handlePickImages = async () => {
    const remaining = MAX_REFERENCE_IMAGES - value.referenceImages.length;
    if (remaining <= 0) {
      toast("warning", t("profiles.maxReferenceImages", { max: MAX_REFERENCE_IMAGES }));
      return;
    }
    setPicking(true);
    try {
      const picked = await api.pickImages();
      if (!picked.length) return;
      const saved: string[] = [];
      for (const path of picked.slice(0, remaining)) {
        const persisted = await api.saveIdentityImage(path);
        saved.push(persisted);
      }
      if (saved.length) {
        const merged = Array.from(new Set([...value.referenceImages, ...saved])).slice(
          0,
          MAX_REFERENCE_IMAGES,
        );
        onChange({ ...value, referenceImages: merged });
        toast("success", t("profiles.imagesSaved", { count: saved.length }));
      }
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setPicking(false);
    }
  };

  const handleGeneratePortrait = async () => {
    if (!hasImageModel || generating) return;
    const hasCustomText = Boolean(
      value.imagePrompt.trim() ||
        value.appearance.trim() ||
        value.body.trim() ||
        value.name.trim(),
    );
    if (!hasCustomText) {
      toast("warning", t("profiles.needAppearanceFirst"));
      return;
    }
    setGenerating(true);
    try {
      const promptParts = [
        value.imagePrompt.trim() ||
          [value.name, value.genderAge, value.body, value.appearance, value.style]
            .map((part) => part.trim())
            .filter(Boolean)
            .join(", "),
      ].filter(Boolean);
      const chosenSeed = value.imageSeed ?? generateRandomSeed();
      const res = await api.generateIdentityPortrait({
        personaId: personaId ?? null,
        prompt: promptParts[0] || null,
        seed: chosenSeed,
        model: value.imageModel ?? null,
        useExistingReference: value.referenceImages.length > 0,
        referenceImages: value.referenceImages,
      });
      const latest = valueRef.current;
      const nextRefs = Array.from(
        new Set([res.path, ...latest.referenceImages]),
      ).slice(0, MAX_REFERENCE_IMAGES);
      onChange({
        ...latest,
        imageSeed: latest.imageSeed ?? res.seed,
        imageModel: latest.imageModel ?? res.model,
        referenceImages: nextRefs,
      });
      toast(
        "success",
        t("profiles.portraitGenerated", { seed: latest.imageSeed ?? res.seed }),
      );
    } catch (error) {
      toast("error", errorMessage(error));
    } finally {
      setGenerating(false);
    }
  };

  const setPrimary = (targetPath: string) => {
    const rest = value.referenceImages.filter((item) => item !== targetPath);
    updateField("referenceImages", [targetPath, ...rest]);
  };

  const removeImage = (targetPath: string) => {
    updateField(
      "referenceImages",
      value.referenceImages.filter((item) => item !== targetPath),
    );
  };

  return (
    <Card variant="well" padding="sm" className={cx(compact && "!p-3")}>
      <div className="space-y-3">
        <div className="flex items-start justify-between gap-2">
          <div>
            <div className="text-[12.5px] font-semibold text-ink">
              {t("profiles.identityTitle")}
            </div>
            <div className="text-[11px] text-ink3">
              {t("profiles.identityHint")}
            </div>
          </div>
          {value.referenceImages.length ? (
            <Tag>
              {t("profiles.evidenceCount", { count: value.referenceImages.length })}
            </Tag>
          ) : null}
        </div>

        <div className="grid gap-2.5 sm:grid-cols-2">
          <Field label={t("profiles.profileNameLabel")} hint={t("profiles.nameHint")}>
            <Input
              value={value.name}
              maxLength={32}
              placeholder={t("profiles.profileNamePlaceholder")}
              onChange={(event) => updateField("name", event.target.value)}
            />
          </Field>
          <Field label={t("profiles.genderAgeLabel")} hint={t("profiles.genderAgeHint")}>
            <Input
              value={value.genderAge}
              maxLength={48}
              placeholder={t("profiles.genderAgePlaceholder")}
              onChange={(event) => updateField("genderAge", event.target.value)}
            />
          </Field>
        </div>

        <div className="grid gap-2.5 sm:grid-cols-2">
          <Field label={t("profiles.bodyLabel")}>
            <Input
              value={value.body}
              maxLength={240}
              placeholder={t("profiles.bodyPlaceholder")}
              onChange={(event) => updateField("body", event.target.value)}
            />
          </Field>
          <Field label={t("profiles.styleOutfitLabel")}>
            <Input
              value={value.style}
              maxLength={300}
              placeholder={t("profiles.styleOutfitPlaceholder")}
              onChange={(event) => updateField("style", event.target.value)}
            />
          </Field>
        </div>

        <Field label={t("profiles.appearanceLabel")} hint={t("profiles.appearanceHint")}>
          <Textarea
            rows={2}
            value={value.appearance}
            maxLength={500}
            placeholder={t("profiles.appearancePlaceholder")}
            onChange={(event) => updateField("appearance", event.target.value)}
          />
        </Field>

        <Field
          label={t("profiles.imagePromptLabel")}
          hint={t("profiles.imagePromptHint")}
        >
          <Textarea
            rows={2}
            value={value.imagePrompt}
            maxLength={1200}
            placeholder="e.g. a 22-year-old East Asian woman, 165cm slim build, oval face, amber-brown eyes, shoulder-length dark chestnut wavy hair..."
            onChange={(event) => updateField("imagePrompt", event.target.value)}
          />
        </Field>

        <div className="grid gap-2.5 sm:grid-cols-[1fr_auto] sm:items-end">
          <Field label={t("profiles.imageSeedLabel")} hint={t("profiles.imageSeedHint")}>
            <div className="flex items-center gap-1.5">
              <Input
                type="number"
                min={1}
                value={value.imageSeed ?? ""}
                placeholder={t("profiles.imageSeedPlaceholder")}
                onChange={(event) => {
                  const raw = event.target.value.trim();
                  if (!raw) {
                    updateField("imageSeed", null);
                    return;
                  }
                  const parsed = Number.parseInt(raw, 10);
                  if (Number.isFinite(parsed) && parsed > 0) {
                    updateField("imageSeed", parsed);
                  }
                }}
              />
              <Button
                size="sm"
                variant="ghost"
                icon="refresh"
                onClick={() => updateField("imageSeed", generateRandomSeed())}
              >
                {t("profiles.random")}
              </Button>
            </div>
          </Field>
          {value.imageModel ? (
            <div className="flex h-[34px] items-center gap-1.5 rounded-[9px] border border-line bg-surface px-2.5 text-[11px] text-ink2">
              <Icon name="image" size={12} className="shrink-0 text-accent" />
              <span className="max-w-[160px] truncate font-mono" title={value.imageModel}>
                {shortModel(value.imageModel)}
              </span>
              <IconButton
                icon="close"
                label={t("profiles.clearImageModel")}
                size="iconXs"
                onClick={() => updateField("imageModel", null)}
              />
            </div>
          ) : null}
        </div>

        <div className="border-t border-line/70 pt-3">
          <div className="mb-2 flex flex-wrap items-center justify-between gap-2">
            <div>
              <div className="text-[12px] font-medium text-ink">
                {t("profiles.referenceImagesTitle", { max: MAX_REFERENCE_IMAGES })}
              </div>
              <div className="text-[11px] text-ink3">
                {t("profiles.referenceImagesHint")}
              </div>
            </div>
            <div className="flex items-center gap-1.5">
              <Button
                size="xs"
                variant="secondary"
                icon="image"
                loading={picking}
                disabled={value.referenceImages.length >= MAX_REFERENCE_IMAGES || generating}
                onClick={() => void handlePickImages()}
              >
                {t("profiles.pickImages")}
              </Button>
              <Button
                size="xs"
                variant="primary"
                icon="spark"
                loading={generating}
                disabled={!hasImageModel || picking}
                title={
                  hasImageModel
                    ? t("profiles.generatePortraitTitle")
                    : t("profiles.needImageModelTitle")
                }
                onClick={() => void handleGeneratePortrait()}
              >
                {generating ? t("profiles.generating") : t("profiles.generatePortrait")}
              </Button>
            </div>
          </div>

          {value.referenceImages.length ? (
            <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
              {value.referenceImages.map((path, index) => (
                <ReferenceImageTile
                  key={path}
                  path={path}
                  primary={index === 0}
                  onOpen={() =>
                    void api.openPath(path).catch((error) => toast("error", errorMessage(error)))
                  }
                  onSetPrimary={() => setPrimary(path)}
                  onRemove={() => removeImage(path)}
                />
              ))}
            </div>
          ) : (
            <div className="rounded-[9px] border border-dashed border-line px-3 py-2.5 text-[11px] text-ink3">
              {hasImageModel
                ? t("profiles.noReferencesWithModel")
                : t("profiles.noReferences")}
            </div>
          )}
        </div>
      </div>
    </Card>
  );
}