import assert from "node:assert/strict";
import test from "node:test";

import {
  MODAL_TIMING,
  nextFocusIndex,
  presenceDelay,
  shouldReduceMotion,
} from "../src/ui-motion.js";

test("reduced motion combines system and manual preferences", () => {
  assert.equal(shouldReduceMotion(), false);
  assert.equal(shouldReduceMotion({ system: true }), true);
  assert.equal(shouldReduceMotion({ manual: true }), true);
  assert.equal(shouldReduceMotion({ system: false, manual: false }), false);
});

test("presence delay drops to zero when motion is reduced", () => {
  assert.equal(
    presenceDelay(MODAL_TIMING.exit),
    MODAL_TIMING.exit
  );
  assert.equal(
    presenceDelay(MODAL_TIMING.exit, { reducedMotion: true }),
    0
  );
  assert.equal(presenceDelay(-20), 0);
  assert.equal(presenceDelay("not-a-number"), 0);
});

test("focus index wraps in both directions", () => {
  assert.equal(nextFocusIndex(0, 3, true), 2);
  assert.equal(nextFocusIndex(2, 3), 0);
  assert.equal(nextFocusIndex(1, 3), 2);
  assert.equal(nextFocusIndex(1, 3, true), 0);
});

test("focus index handles empty and out-of-range states", () => {
  assert.equal(nextFocusIndex(0, 0), -1);
  assert.equal(nextFocusIndex(-1, 4), 0);
  assert.equal(nextFocusIndex(-1, 4, true), 3);
  assert.equal(nextFocusIndex(9, 4), 0);
  assert.equal(nextFocusIndex(9, 4, true), 3);
});
