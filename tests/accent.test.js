import test from "node:test";
import assert from "node:assert/strict";

import {
  ACCENT_PRESETS,
  DEFAULT_ACCENT_PRESET,
  accentPalette,
  loadAccentPref,
} from "../src/accent.js";

test("default accent preset is violet", () => {
  assert.equal(DEFAULT_ACCENT_PRESET, "violet");
  assert.equal(ACCENT_PRESETS[0].id, "violet");
  assert.equal(ACCENT_PRESETS[0].color, "#7c3aed");
  assert.deepEqual(loadAccentPref(), { preset: "violet", seed: null });
});

test("violet accent palette provides contrast-safe light and dark tokens", () => {
  const light = accentPalette("violet", null, false);
  assert.equal(light.accent, "#7c3aed");
  assert.equal(light.fill, "#7c3aed");
  assert.equal(light.on, "#ffffff");

  const dark = accentPalette("violet", null, true);
  assert.equal(dark.accent, "#a375f2");
  assert.equal(dark.fill, "#7c3aed");
  assert.equal(dark.on, "#ffffff");
});

test("legacy iconOrange preset remains supported", () => {
  assert.ok(ACCENT_PRESETS.some((item) => item.id === "iconOrange"));
  const lightOrange = accentPalette("iconOrange", null, false);
  assert.equal(lightOrange.accent, "#c2410c");
});
