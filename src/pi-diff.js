/**
 * Rich renderers for pi file-edit tool calls.
 *
 * Pure DOM builders: no imports, no shared state, no stylesheet injection.
 * `buildToolDetails` returns a detached element (or null); the caller decides
 * where it belongs in the tool card.
 */

const MAX_DIFF_LINES = 500;
const MAX_WRITE_LINES = 80;
const CONTEXT_LINES = 3;

function make(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined && text !== null) node.textContent = text;
  return node;
}

function readPath(args) {
  if (!args || typeof args !== "object") return "";
  const value = args.path || args.file_path || args.filePath;
  return typeof value === "string" ? value : "";
}

function toLines(text) {
  if (text === "") return [];
  const lines = String(text).replace(/\r\n?/g, "\n").split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();
  return lines;
}

function cleanDiffPath(raw) {
  let value = raw.split("\t")[0].trim();
  if (!value || value === "/dev/null") return "";
  if (value.startsWith("a/") || value.startsWith("b/")) value = value.slice(2);
  return value;
}

function inferPathFromDiff(text) {
  const lines = String(text).split("\n");
  const limit = Math.min(lines.length, 50);
  let fallback = "";
  for (let i = 0; i < limit; i += 1) {
    const line = lines[i];
    if (line.startsWith("+++ ")) {
      const path = cleanDiffPath(line.slice(4));
      if (path) return path;
    } else if (!fallback && line.startsWith("--- ")) {
      fallback = cleanDiffPath(line.slice(4));
    }
  }
  return fallback;
}

function parseUnifiedDiff(text) {
  const records = [];
  let oldNo = 0;
  let newNo = 0;
  let inHunk = false;

  const lines = String(text).replace(/\r\n?/g, "\n").split("\n");
  if (lines.length && lines[lines.length - 1] === "") lines.pop();

  for (const line of lines) {
    const hunk = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
    if (hunk) {
      oldNo = Number(hunk[1]);
      newNo = Number(hunk[2]);
      inHunk = true;
      records.push({ kind: "hunk", text: line, number: null });
      continue;
    }

    if (!inHunk) {
      if (
        /^(?:diff --git |index |--- |\+\+\+ |new file mode|deleted file mode|old mode|new mode|similarity index|dissimilarity index|rename from|rename to|Binary files)/.test(
          line
        )
      ) {
        continue;
      }
    }

    if (line.startsWith("\\ No newline at end of file")) continue;

    if (line.startsWith("+")) {
      records.push({
        kind: "add",
        text: line.slice(1),
        number: inHunk ? newNo : null,
      });
      if (inHunk) newNo += 1;
      continue;
    }

    if (line.startsWith("-")) {
      records.push({
        kind: "del",
        text: line.slice(1),
        number: inHunk ? oldNo : null,
      });
      if (inHunk) oldNo += 1;
      continue;
    }

    // Context lines normally start with a space; tolerate diffs that omit it.
    const contextText = line.startsWith(" ") ? line.slice(1) : line;
    records.push({
      kind: "context",
      text: contextText,
      number: inHunk ? newNo : null,
    });
    if (inHunk) {
      oldNo += 1;
      newNo += 1;
    }
  }

  return records;
}

function buildEditRecords(edits) {
  const records = [];

  edits.forEach((edit, index) => {
    if (!edit || typeof edit !== "object") return;
    const hasOld = typeof edit.oldText === "string";
    const hasNew = typeof edit.newText === "string";
    if (!hasOld && !hasNew) return;

    const oldLines = toLines(hasOld ? edit.oldText : "");
    const newLines = toLines(hasNew ? edit.newText : "");
    if (oldLines.join("\n") === newLines.join("\n")) return;

    let start = 0;
    while (
      start < oldLines.length &&
      start < newLines.length &&
      oldLines[start] === newLines[start]
    ) {
      start += 1;
    }

    let oldEnd = oldLines.length;
    let newEnd = newLines.length;
    while (
      oldEnd > start &&
      newEnd > start &&
      oldLines[oldEnd - 1] === newLines[newEnd - 1]
    ) {
      oldEnd -= 1;
      newEnd -= 1;
    }

    records.push({ kind: "hunk", text: `@@ 修改 ${index + 1} @@`, number: null });

    const contextStart = Math.max(0, start - CONTEXT_LINES);
    for (let i = contextStart; i < start; i += 1) {
      records.push({ kind: "context", text: oldLines[i], number: null });
    }
    for (let i = start; i < oldEnd; i += 1) {
      records.push({ kind: "del", text: oldLines[i], number: null });
    }
    for (let i = start; i < newEnd; i += 1) {
      records.push({ kind: "add", text: newLines[i], number: null });
    }
    const contextEnd = Math.min(oldLines.length, oldEnd + CONTEXT_LINES);
    for (let i = oldEnd; i < contextEnd; i += 1) {
      records.push({ kind: "context", text: oldLines[i], number: null });
    }
  });

  return records;
}

function countStats(records) {
  let adds = 0;
  let dels = 0;
  for (const record of records) {
    if (record.kind === "add") adds += 1;
    else if (record.kind === "del") dels += 1;
  }
  return { adds, dels };
}

function renderDiffLine(record) {
  const line = make("div", `diff-line diff-${record.kind}`);
  line.appendChild(
    make(
      "span",
      "diff-line-num",
      record.number === null || record.number === undefined
        ? ""
        : String(record.number)
    )
  );

  const marker =
    record.kind === "add" ? "+" : record.kind === "del" ? "-" : record.kind === "context" ? " " : "";
  line.appendChild(make("span", "diff-code", `${marker}${record.text}`));
  return line;
}

function buildDiffBlock(path, records) {
  const root = make("div", "tool-diff");

  const head = make("div", "tool-diff-head");
  if (path) {
    const pathEl = make("span", "tool-diff-path", path);
    pathEl.title = path;
    head.appendChild(pathEl);
  }
  if (records.length) {
    const stats = countStats(records);
    const statsEl = make("span", "tool-diff-stats");
    statsEl.appendChild(make("span", "diff-stat-add", `+${stats.adds}`));
    statsEl.appendChild(make("span", "diff-stat-del", `-${stats.dels}`));
    head.appendChild(statsEl);
  }
  root.appendChild(head);

  if (records.length) {
    const body = make("div", "tool-diff-body");
    const shown = records.slice(0, MAX_DIFF_LINES);
    for (const record of shown) body.appendChild(renderDiffLine(record));
    if (records.length > MAX_DIFF_LINES) {
      body.appendChild(
        make(
          "div",
          "diff-more",
          `… 已截断，还有 ${records.length - MAX_DIFF_LINES} 行未显示`
        )
      );
    }
    root.appendChild(body);
  }

  return root;
}

function buildWriteBlock(path, content) {
  const lines = toLines(content);
  const total = lines.length;

  const root = make("div", "tool-write");
  const head = make("div", "tool-write-head");
  const pathEl = make("span", "tool-write-path", path);
  pathEl.title = path;
  head.appendChild(pathEl);
  head.appendChild(make("span", "tool-write-lines", `${total} 行`));
  root.appendChild(head);

  const details = make("details", "tool-write-preview");
  details.appendChild(
    make(
      "summary",
      null,
      total > MAX_WRITE_LINES
        ? `预览代码（前 ${MAX_WRITE_LINES} 行）`
        : `预览代码（${total} 行）`
    )
  );

  const body = make("div", "tool-diff-body");
  for (let i = 0; i < Math.min(total, MAX_WRITE_LINES); i += 1) {
    const line = make("div", "diff-line diff-context");
    line.appendChild(make("span", "diff-line-num", String(i + 1)));
    line.appendChild(make("span", "diff-code", lines[i]));
    body.appendChild(line);
  }
  if (total > MAX_WRITE_LINES) {
    body.appendChild(
      make(
        "div",
        "diff-more",
        `… 已截断，还有 ${total - MAX_WRITE_LINES} 行未显示`
      )
    );
  }
  details.appendChild(body);
  details.open = total <= 40;
  root.appendChild(details);

  return root;
}

/**
 * Render a unified diff string as a rich diff block element.
 *
 * @param {string} path
 * @param {string} diffText
 * @returns {HTMLElement|null}
 */
export function renderUnifiedDiff(path, diffText) {
  const raw = String(diffText || "");
  if (!raw.trim()) return null;
  const resolvedPath = path || inferPathFromDiff(raw);
  const records = parseUnifiedDiff(raw);
  if (!records.length) {
    const fallback = make("div", "tool-diff");
    const head = make("div", "tool-diff-head");
    if (resolvedPath) head.appendChild(make("span", "tool-diff-path", resolvedPath));
    const body = make("div", "tool-diff-body");
    body.appendChild(make("div", "diff-more", raw.trim()));
    fallback.append(head, body);
    return fallback;
  }
  return buildDiffBlock(resolvedPath, records);
}

/**
 * Build extra details for a pi tool call.
 *
 * @param {string} toolName
 * @param {object|null} args
 * @param {object|null} result
 * @returns {HTMLElement|null}
 */
export function buildToolDetails(toolName, args, result) {
  if (toolName === "edit") {
    let path = readPath(args);
    let diffText = "";
    if (result && typeof result === "object") {
      const diff = result.details && result.details.diff;
      if (typeof diff === "string") diffText = diff;
    }

    let records = [];
    if (diffText) {
      if (!path) path = inferPathFromDiff(diffText);
      records = parseUnifiedDiff(diffText);
    } else if (args && typeof args === "object") {
      if (Array.isArray(args.edits) && args.edits.length) {
        records = buildEditRecords(args.edits);
      }
      if (
        !records.length &&
        (typeof args.oldText === "string" || typeof args.newText === "string")
      ) {
        records = buildEditRecords([
          { oldText: args.oldText, newText: args.newText },
        ]);
      }
    }

    if (!path && !records.length) return null;
    return buildDiffBlock(path, records);
  }

  if (toolName === "write") {
    if (!args || typeof args !== "object") return null;
    const path = readPath(args);
    const content = args.content;
    if (!path || typeof content !== "string" || content.length === 0) return null;
    return buildWriteBlock(path, content);
  }

  return null;
}
