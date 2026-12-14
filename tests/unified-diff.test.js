import assert from "node:assert/strict";
import test from "node:test";
import { buildSelectedPatch, parseUnifiedDiff, selectedHunkCount } from "../src/unified-diff.js";

const diff = `diff --git a/a.txt b/a.txt
index 111..222 100644
--- a/a.txt
+++ b/a.txt
@@ -1,2 +1,2 @@
 one
-two
+three
@@ -10,2 +10,2 @@
 ten
-old
+new
diff --git a/b.txt b/b.txt
new file mode 100644
--- /dev/null
+++ b/b.txt
@@ -0,0 +1 @@
+b
`;

test("parses files and hunks", () => {
  const files = parseUnifiedDiff(diff);
  assert.equal(files.length, 2);
  assert.equal(files[0].hunks.length, 2);
  assert.equal(files[1].wholeFile, true);
});

test("builds a patch with only selected hunks", () => {
  const files = parseUnifiedDiff(diff);
  files[0].hunks[1].selected = true;
  const patch = buildSelectedPatch(files);
  assert.match(patch, /new/);
  assert.doesNotMatch(patch, /three/);
  assert.doesNotMatch(patch, /b\.txt/);
  assert.equal(selectedHunkCount(files), 1);
});

test("whole-file selection includes the file header", () => {
  const files = parseUnifiedDiff(diff);
  files[1].selected = true;
  const patch = buildSelectedPatch(files);
  assert.match(patch, /new file mode/);
  assert.match(patch, /\+b/);
});
