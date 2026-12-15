// MIMI accent preset palette and contrast-safe color derivation.

const ACCENT_KEY = "mina.accent";

export const DEFAULT_ACCENT_PRESET = "violet";

const SEEDS = {
  peach: 0xfdba74,
  rose: 0xe11d48,
  teal: 0x0d9488,
  indigo: 0x4f46e5,
  violet: 0x7c3aed,
};

const ORANGE = {
  light: {
    accent: "#c2410c",
    fill: "#d94e0f",
    fillTop: "#e85d1c",
    fillBottom: "#c2410c",
    soft: "rgba(217, 78, 15, 0.13)",
    line: "rgba(194, 65, 12, 0.34)",
    glow: "rgba(217, 78, 15, 0.32)",
    on: "#ffffff",
  },
  dark: {
    accent: "#fb923c",
    fill: "#f97316",
    fillTop: "#fb923c",
    fillBottom: "#ea580c",
    soft: "rgba(249, 115, 22, 0.20)",
    line: "rgba(251, 146, 60, 0.38)",
    glow: "rgba(249, 115, 22, 0.36)",
    on: "#18110c",
  },
};

export const ACCENT_PRESETS = [
  { id: "violet", label: "默认紫罗兰", color: "#7c3aed" },
  { id: "iconOrange", label: "暖橙", color: "#ff862f" },
  { id: "peach", label: "暖桃", color: "#fdba74" },
  { id: "rose", label: "玫瑰", color: "#e11d48" },
  { id: "teal", label: "青碧", color: "#0d9488" },
  { id: "indigo", label: "靛蓝", color: "#4f46e5" },
];

function hexToRgb(hex) {
  return {
    r: ((hex >> 16) & 0xff) / 255,
    g: ((hex >> 8) & 0xff) / 255,
    b: (hex & 0xff) / 255,
  };
}

function rgbToHex(rgb) {
  const channel = (value) =>
    Math.round(Math.min(1, Math.max(0, value)) * 255);
  return (channel(rgb.r) << 16) | (channel(rgb.g) << 8) | channel(rgb.b);
}

function linear(value) {
  return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
}

function luminance(rgb) {
  return 0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b);
}

function contrast(left, right) {
  const a = luminance(left);
  const b = luminance(right);
  const lighter = Math.max(a, b);
  const darker = Math.min(a, b);
  return (lighter + 0.05) / (darker + 0.05);
}

function rgbToHsb(rgb) {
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

function hsbToRgb({ h, s, b }) {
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

function blend(fg, bg, alpha) {
  return {
    r: fg.r * alpha + bg.r * (1 - alpha),
    g: fg.g * alpha + bg.g * (1 - alpha),
    b: fg.b * alpha + bg.b * (1 - alpha),
  };
}

function fit(seed, target, backgrounds, direction) {
  const threshold = target + 0.06;
  const passes = (color) =>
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
  const white = { r: 1, g: 1, b: 1 };
  for (let step = 1; step < 50; step += 1) {
    const candidate = blend(seed, white, 1 - step / 50);
    if (passes(candidate)) return candidate;
  }
  return white;
}

function rgba(hex, alpha) {
  const rgb = hexToRgb(hex);
  return `rgba(${Math.round(rgb.r * 255)}, ${Math.round(rgb.g * 255)}, ${Math.round(rgb.b * 255)}, ${alpha})`;
}

function derive(seedHex, dark) {
  const seed = hexToRgb(seedHex);
  const surface = hexToRgb(dark ? 0x181818 : 0xffffff);
  const fill = dark
    ? fit(seed, 2.8, [surface], "lighten")
    : fit(seed, 2.2, [surface], "darken");
  const softAlpha = dark ? 0.2 : 0.13;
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
  const cocoa = hexToRgb(dark ? 0x18110c : 0x1c1410);
  const on =
    contrast(white, fill) >= 4.5
      ? white
      : contrast(cocoa, fill) >= contrast(white, fill)
        ? cocoa
        : white;
  return {
    accent: `#${accentHex.toString(16).padStart(6, "0")}`,
    fill: `#${fillHex.toString(16).padStart(6, "0")}`,
    fillTop: `#${fillTopHex.toString(16).padStart(6, "0")}`,
    fillBottom: `#${fillBottomHex.toString(16).padStart(6, "0")}`,
    soft: rgba(fillHex, softAlpha),
    line: rgba(accentHex, dark ? 0.38 : 0.32),
    glow: rgba(fillHex, dark ? 0.36 : 0.3),
    on: `#${rgbToHex(on).toString(16).padStart(6, "0")}`,
  };
}

export function accentPalette(preset, seed, dark) {
  if (preset === "iconOrange") {
    return dark ? ORANGE.dark : ORANGE.light;
  }
  const seedHex =
    preset === "custom" && typeof seed === "number"
      ? seed
      : SEEDS[preset] ?? SEEDS.violet;
  return derive(seedHex, dark);
}

export function applyAccent(preset, seed, dark) {
  const palette = accentPalette(preset, seed, dark);
  const style = document.documentElement.style;
  style.setProperty("--accent", palette.accent);
  style.setProperty("--accent-fill", palette.fill);
  style.setProperty("--accent-top", palette.fillTop);
  style.setProperty("--accent-bot", palette.fillBottom);
  style.setProperty("--accent-soft", palette.soft);
  style.setProperty("--accent-line", palette.line);
  style.setProperty("--accent-glow", palette.glow);
  style.setProperty("--on-accent", palette.on);
}

export function loadAccentPref() {
  try {
    const raw = localStorage.getItem(ACCENT_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed.preset === "string") {
        return {
          preset: parsed.preset,
          seed: typeof parsed.seed === "number" ? parsed.seed : null,
        };
      }
    }
  } catch (_) {}
  return { preset: DEFAULT_ACCENT_PRESET, seed: null };
}

export function saveAccentPref(preset, seed) {
  try {
    localStorage.setItem(ACCENT_KEY, JSON.stringify({ preset, seed }));
  } catch (_) {}
}
