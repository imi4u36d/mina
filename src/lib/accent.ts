// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import i18n from "../i18n";
/// MINA's accent presets and the contrast derivation used for custom seeds.
/// The official violet palette matches the 米娜娘 star motif.

interface RGB {
  r: number;
  g: number;
  b: number;
}

const seeds: Record<string, number> = {
  peach: 0xfdba74,
  rose: 0xe11d48,
  teal: 0x0d9488,
  indigo: 0x4f46e5,
  violet: 0x7c3aed,
};

const officialViolet = {
  light: {
    accent: "#6d28d9",
    fill: "#7c3aed",
    fillTop: "#9161f5",
    fillBottom: "#6425cf",
    soft: "rgba(124, 58, 237, 0.14)",
    line: "rgba(109, 40, 217, 0.32)",
    glow: "rgba(124, 58, 237, 0.32)",
    onAccent: "#ffffff",
    onFill: "#ffffff",
  },
  dark: {
    accent: "#c4b5fd",
    fill: "#8b5cf6",
    fillTop: "#a78bfa",
    fillBottom: "#7c3aed",
    soft: "rgba(139, 92, 246, 0.22)",
    line: "rgba(196, 181, 253, 0.40)",
    glow: "rgba(139, 92, 246, 0.44)",
    onAccent: "#1c1238",
    onFill: "#170b32",
  },
};

function hexToRgb(hex: number): RGB {
  return {
    r: ((hex >> 16) & 0xff) / 255,
    g: ((hex >> 8) & 0xff) / 255,
    b: (hex & 0xff) / 255,
  };
}

function rgbToHex(rgb: RGB): number {
  const channel = (value: number) =>
    Math.round(Math.min(1, Math.max(0, value)) * 255);
  return (channel(rgb.r) << 16) | (channel(rgb.g) << 8) | channel(rgb.b);
}

function linear(value: number): number {
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
}

function luminance(rgb: RGB): number {
  return 0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b);
}

function contrast(left: RGB, right: RGB): number {
  const a = luminance(left);
  const b = luminance(right);
  const lighter = Math.max(a, b);
  const darker = Math.min(a, b);
  return (lighter + 0.05) / (darker + 0.05);
}

function rgbToHsb(rgb: RGB): { h: number; s: number; b: number } {
  const max = Math.max(rgb.r, rgb.g, rgb.b);
  const min = Math.min(rgb.r, rgb.g, rgb.b);
  const delta = max - min;
  let hue = 0;
  if (delta > 0) {
    if (max === rgb.r) hue = ((rgb.g - rgb.b) / delta) % 6;
    else if (max === rgb.g) hue = (rgb.b - rgb.r) / delta + 2;
    else hue = (rgb.r - rgb.g) / delta + 4;
    hue /= 6;
    if (hue < 0) hue += 1;
  }
  return { h: hue, s: max === 0 ? 0 : delta / max, b: max };
}

function hsbToRgb({ h, s, b }: { h: number; s: number; b: number }): RGB {
  const hue = ((h % 1) + 1) % 1;
  const sector = Math.floor(hue * 6);
  const fraction = hue * 6 - sector;
  const p = b * (1 - s);
  const q = b * (1 - s * fraction);
  const t = b * (1 - s * (1 - fraction));
  switch (sector % 6) {
    case 0:
      return { r: b, g: t, b: p };
    case 1:
      return { r: q, g: b, b: p };
    case 2:
      return { r: p, g: b, b: t };
    case 3:
      return { r: p, g: q, b: b };
    case 4:
      return { r: t, g: p, b: b };
    default:
      return { r: b, g: p, b: q };
  }
}

function fit(
  seed: RGB,
  target: number,
  backgrounds: RGB[],
  direction: "darken" | "lighten",
): RGB {
  const threshold = target + 0.06;
  const passes = (color: RGB) =>
    backgrounds.every((background) => contrast(color, background) >= threshold);
  if (passes(seed)) return seed;
  const components = rgbToHsb(seed);
  if (direction === "darken") {
    for (let brightness = components.b; brightness > 0; brightness -= 0.005) {
      const candidate = hsbToRgb({
        h: components.h,
        s: components.s,
        b: Math.max(0, brightness),
      });
      if (passes(candidate)) return candidate;
    }
    return { r: 0, g: 0, b: 0 };
  }
  for (let brightness = components.b; brightness < 1; brightness += 0.005) {
    const candidate = hsbToRgb({
      h: components.h,
      s: components.s,
      b: Math.min(1, brightness),
    });
    if (passes(candidate)) return candidate;
  }
  // A saturated seed (rose/indigo/violet in dark mode) can never reach the
  // target by lightening at fixed saturation: the dark channels hold the
  // luminance down. Mix toward white instead — luminance rises with the mix,
  // the hue survives — rather than dropping to plain white, which would erase
  // the accent's identity (charts and links went white with it).
  const white: RGB = { r: 1, g: 1, b: 1 };
  for (let step = 1; step < 50; step += 1) {
    const candidate = blend(seed, white, 1 - step / 50);
    if (passes(candidate)) return candidate;
  }
  return white;
}

function rgba(hex: number, alpha: number): string {
  const rgb = hexToRgb(hex);
  return `rgba(${Math.round(rgb.r * 255)}, ${Math.round(rgb.g * 255)}, ${Math.round(rgb.b * 255)}, ${alpha})`;
}

function blend(fg: RGB, bg: RGB, alpha: number): RGB {
  return {
    r: fg.r * alpha + bg.r * (1 - alpha),
    g: fg.g * alpha + bg.g * (1 - alpha),
    b: fg.b * alpha + bg.b * (1 - alpha),
  };
}

function derive(seedHex: number, dark: boolean) {
  const seed = hexToRgb(seedHex);
  const surface = hexToRgb(dark ? 0x181818 : 0xffffff);
  const fill = dark
    ? fit(seed, 2.8, [surface], "lighten")
    : fit(seed, 2.2, [surface], "darken");
  const softAlpha = dark ? 0.20 : 0.13;
  const softBackground = blend(fill, surface, softAlpha);
  const accent = dark
    ? fit(seed, 4.5, [surface, softBackground], "lighten")
    : fit(seed, 4.5, [surface, softBackground], "darken");
  const fillHsb = rgbToHsb(fill);
  const fillTopRgb = hsbToRgb({
    h: fillHsb.h,
    s: Math.max(0, fillHsb.s - 0.06),
    b: Math.min(1, fillHsb.b + 0.08),
  });
  const fillBottomRgb = hsbToRgb({
    h: fillHsb.h,
    s: Math.min(1, fillHsb.s + 0.04),
    b: Math.max(0, fillHsb.b - 0.07),
  });
  const fillHex = rgbToHex(fill);
  const fillTopHex = rgbToHex(fillTopRgb);
  const fillBottomHex = rgbToHex(fillBottomRgb);
  const accentHex = rgbToHex(accent);
  const white = { r: 1, g: 1, b: 1 };
  const black = { r: 0, g: 0, b: 0 };
  const cocoa = hexToRgb(dark ? 0x18110c : 0x1c1410);
  const foreground = (background: RGB) => {
    if (contrast(white, background) >= 4.5) return white;
    if (contrast(cocoa, background) >= 4.5) return cocoa;
    return contrast(white, background) >= contrast(black, background)
      ? white
      : black;
  };
  const onAccent = foreground(accent);
  const onFill = foreground(fill);
  return {
    accent: `#${accentHex.toString(16).padStart(6, "0")}`,
    fill: `#${fillHex.toString(16).padStart(6, "0")}`,
    fillTop: `#${fillTopHex.toString(16).padStart(6, "0")}`,
    fillBottom: `#${fillBottomHex.toString(16).padStart(6, "0")}`,
    soft: rgba(fillHex, softAlpha),
    line: rgba(accentHex, dark ? 0.38 : 0.32),
    glow: rgba(fillHex, dark ? 0.36 : 0.30),
    onAccent: `#${rgbToHex(onAccent).toString(16).padStart(6, "0")}`,
    onFill: `#${rgbToHex(onFill).toString(16).padStart(6, "0")}`,
  };
}

export function accentPalette(
  preset: string,
  seed: number | null,
  dark: boolean,
) {
  if (preset === "violet") {
    return dark ? officialViolet.dark : officialViolet.light;
  }
  // 纯黑（seed 0）是合法的自定义主题，不能按真值判断回落到预设色。
  const seedHex =
    preset === "custom" && typeof seed === "number"
      ? seed
      : seeds[preset] ?? seeds.violet;
  return derive(seedHex, dark);
}

export function applyAccent(
  preset: string,
  seed: number | null,
  dark: boolean,
) {
  const palette = accentPalette(preset, seed, dark);
  const style = document.documentElement.style;
  style.setProperty("--accent", palette.accent);
  style.setProperty("--accent-fill", palette.fill);
  style.setProperty("--accent-top", palette.fillTop);
  style.setProperty("--accent-bot", palette.fillBottom);
  style.setProperty("--accent-soft", palette.soft);
  style.setProperty("--accent-line", palette.line);
  style.setProperty("--accent-glow", palette.glow);
  style.setProperty("--on-accent", palette.onAccent);
  style.setProperty("--on-accent-fill", palette.onFill);
}

export const accentPresets = [
  { id: "peach", get label() { return i18n.t("app.accentPeach"); }, color: "#fdba74" },
  { id: "rose", get label() { return i18n.t("app.accentRose"); }, color: "#e11d48" },
  { id: "teal", get label() { return i18n.t("app.accentTeal"); }, color: "#0d9488" },
  { id: "indigo", get label() { return i18n.t("app.accentIndigo"); }, color: "#4f46e5" },
  { id: "violet", get label() { return i18n.t("app.accentViolet"); }, color: "#7c3aed" },
];
