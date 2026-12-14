import assert from "node:assert/strict";
import test from "node:test";
import { scoreFile } from "../src/quick-open.js";

test("exact and basename matches outrank fuzzy matches", () => {
  const exact = scoreFile("src/main.js", "main.js");
  const prefix = scoreFile("src/main.js", "main");
  const fuzzy = scoreFile("src/main.js", "mjs");
  assert.ok(exact > prefix);
  assert.ok(prefix > fuzzy);
  assert.ok(fuzzy > 0);
});

test("no subsequence match returns -1", () => {
  assert.equal(scoreFile("src/main.js", "zzz"), -1);
});

test("scoring is case-insensitive", () => {
  assert.equal(scoreFile("SRC/Main.JS", "main.js"), scoreFile("src/main.js", "main.js"));
});
