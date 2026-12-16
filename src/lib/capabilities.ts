// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import type { ModelRow } from "./types";

/// Matches `engine::runtime::auxiliary_slot`; helper status events carry this
/// suffix so a text engine and its image helper can report independently.
export const IMAGE_SLOT_SUFFIX = "#image";

/// Matches the speech helper slot in `engine::runtime`.
export const SPEECH_SLOT_SUFFIX = "#tts";

/// Image models are a drawing capability, never chat weights. They stay out of
/// the chat model picker and out of every "which model should chat" fallback;
/// the `generate_images` tool resolves them on its own when the model asks.
export function isImageModel(model: ModelRow | undefined | null): boolean {
  return Boolean(model?.capabilities.includes("image"));
}

/// Speech models are a voice capability, never chat weights. The
/// `generate_speech` tool resolves them on its own when the model asks.
export function isSpeechModel(model: ModelRow | undefined | null): boolean {
  return Boolean(
    model?.capabilities.some(
      (capability) => capability === "speech" || capability === "audio",
    ),
  );
}
