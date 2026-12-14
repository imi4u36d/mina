/**
 * Small unified-diff parser for the hunk-level revert review.
 *
 * `git diff` output is intentionally the only input: no model-generated patch
 * is trusted, and the backend re-validates every path before `git apply -R`.
 */

function filePathFromHeader(header, fallback) {
  for (const line of header) {
    if (line.startsWith("+++ ")) {
      const path = line.slice(4).split("\t")[0].trim();
      if (path && path !== "/dev/null") return path.replace(/^b\//, "");
    }
  }
  return fallback;
}

export function parseUnifiedDiff(text) {
  const files = [];
  let current = null;
  let hunk = null;
  for (const line of String(text || "").trimEnd().split(/\r?\n/)) {
    if (line.startsWith("diff --git ")) {
      const rest = line.slice("diff --git ".length).trim().split(/\s+/);
      const fallback = (rest[1] || rest[0] || "").replace(/^b\//, "");
      current = {
        header: [line],
        hunks: [],
        path: fallback,
        isNew: false,
        isDeleted: false,
        isBinary: false,
        selected: false,
      };
      files.push(current);
      hunk = null;
      continue;
    }
    if (!current) continue;
    if (line.startsWith("@@ ")) {
      hunk = { header: line, lines: [], selected: false };
      current.hunks.push(hunk);
      continue;
    }
    if (hunk) {
      hunk.lines.push(line);
      continue;
    }
    current.header.push(line);
    if (line.startsWith("new file mode")) current.isNew = true;
    else if (line.startsWith("deleted file mode")) current.isDeleted = true;
    else if (line.startsWith("Binary files")) current.isBinary = true;
  }
  for (const file of files) {
    file.path = filePathFromHeader(file.header, file.path);
    file.wholeFile = file.isNew || file.isDeleted || file.isBinary;
  }
  return files;
}

export function hunkStats(hunk) {
  let additions = 0;
  let deletions = 0;
  for (const line of hunk.lines) {
    if (line.startsWith("+")) additions += 1;
    else if (line.startsWith("-")) deletions += 1;
  }
  return { additions, deletions };
}

export function selectedHunkCount(files) {
  return files.reduce((total, file) => {
    if (file.isBinary) return total;
    if (file.wholeFile) return total + (file.selected ? 1 : 0);
    return total + file.hunks.filter((hunk) => hunk.selected).length;
  }, 0);
}

export function buildSelectedPatch(files) {
  const out = [];
  for (const file of files) {
    if (file.isBinary) continue;
    const chosen = file.wholeFile
      ? file.selected
        ? file.hunks
        : []
      : file.hunks.filter((hunk) => hunk.selected);
    if (!chosen.length) continue;
    out.push(...file.header);
    for (const hunk of chosen) {
      out.push(hunk.header, ...hunk.lines);
    }
  }
  return out.length ? `${out.join("\n")}\n` : "";
}
