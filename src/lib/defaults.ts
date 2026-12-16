// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import type { Persona } from "./types";

export const DEFAULT_PERSONA_ID = "mina-official";
export const DEFAULT_SETTINGS_VERSION = 1;
export const DEFAULT_VOICE_ID = "mina-official";
export const DEFAULT_SPEECH_STYLE =
  "体现米娜娘的声音：年轻灵动的少女声线，音色清亮柔和、通透干净，带一点月夜星芒般的轻灵感和猫系俏皮；平时语速轻快自然，陪伴时温柔松弛，认真处理技术问题时吐字清晰利落，不要机械播音腔，不要过度幼态。";

export function resolvePersonaId(
  personas: readonly Pick<Persona, "id">[],
  ...preferred: Array<string | null | undefined>
): string {
  const validIds = new Set(personas.map((persona) => persona.id));
  for (const candidate of preferred) {
    if (candidate && validIds.has(candidate)) return candidate;
  }
  return DEFAULT_PERSONA_ID;
}
