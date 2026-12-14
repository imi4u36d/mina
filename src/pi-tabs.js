/**
 * Horizontal tab strip for concurrent pi agent sessions.
 *
 * Each tab is a pi RPC process; this module owns only the strip chrome —
 * selection, closing, creation and inline renaming. It renders `tabs` as
 * `{ id, title, subtitle, status }`, where `status` is one of
 * `"idle" | "busy" | "ok" | "error" | "streaming"`.
 *
 * DOM lives entirely inside `container`; every render rebuilds rows with
 * `replaceChildren`. No IDs and no global listeners are created.
 */

const KNOWN_STATUSES = new Set(["idle", "busy", "ok", "error", "streaming"]);

const STATUS_LABELS = {
  idle: "空闲",
  busy: "运行中",
  ok: "完成",
  error: "出错",
  streaming: "生成中",
};

// Two clicks within this window open the rename editor. Measured at click
// time (not via `dblclick`) so it survives parents that re-render on select.
const DOUBLE_CLICK_MS = 320;

function asText(value) {
  if (typeof value === "string") return value;
  if (typeof value === "number" && Number.isFinite(value)) return String(value);
  return "";
}

function normalizeStatus(status) {
  const value = asText(status).trim().toLowerCase();
  return KNOWN_STATUSES.has(value) ? value : "idle";
}

function tabKey(id) {
  return String(id);
}

function invoke(fn, ...args) {
  if (typeof fn === "function") fn(...args);
}

export function createTabBar({
  container,
  onSelect,
  onClose,
  onCreate,
  onRename,
} = {}) {
  if (!container) throw new Error("createTabBar: container is required");

  const root = document.createElement("div");
  root.className = "pi-tabbar";
  root.setAttribute("role", "tablist");
  root.setAttribute("aria-label", "Agent 标签");
  root.setAttribute("aria-orientation", "horizontal");

  const strip = document.createElement("div");
  strip.className = "pi-tab-strip";
  strip.setAttribute("role", "presentation");

  const addButton = document.createElement("button");
  addButton.type = "button";
  addButton.className = "pi-tab-add";
  addButton.textContent = "+";
  addButton.title = "新建 Agent 标签";
  addButton.setAttribute("aria-label", "新建 Agent 标签");
  addButton.addEventListener("click", (event) => {
    event.stopPropagation();
    lastTap = { key: "", at: 0 };
    if (!destroyed) invoke(onCreate);
  });

  root.append(strip, addButton);
  container.appendChild(root);

  /** @type {Map<string, { id: any, tab: any, row: HTMLElement }>} */
  const records = new Map();
  let activeId = null;
  let renameState = null;
  let lastTap = { key: "", at: 0 };
  let rebuilding = false;
  let destroyed = false;

  function now() {
    return typeof performance !== "undefined" && performance.now
      ? performance.now()
      : Date.now();
  }

  function resizeRenameInput(input) {
    const columns = Math.max(4, Math.min(24, input.value.length));
    input.style.width = `${Math.max(76, Math.min(200, columns * 7.4 + 26))}px`;
  }

  function reveal(row) {
    if (!row || !row.isConnected) return;
    const view = strip.getBoundingClientRect();
    if (!view.width) return;
    const box = row.getBoundingClientRect();
    const margin = 8;
    if (box.left < view.left + margin) {
      strip.scrollLeft -= view.left + margin - box.left;
    } else if (box.right > view.right - margin) {
      strip.scrollLeft += box.right - (view.right - margin);
    }
  }

  function setActive(id) {
    if (destroyed) return;
    const previous = activeId;
    activeId = id === undefined ? activeId : id;
    const key = activeId === null || activeId === undefined ? "" : tabKey(activeId);
    let marked = false;
    for (const [rowKey, record] of records) {
      const active = rowKey === key;
      if (active) marked = true;
      record.row.classList.toggle("is-active", active);
      record.row.setAttribute("aria-selected", active ? "true" : "false");
      record.row.tabIndex = active ? 0 : -1;
      record.close.tabIndex = active ? 0 : -1;
    }
    // Keep the strip reachable by Tab even when the parent passes an id that
    // is not in `tabs` (e.g. during a session swap).
    if (!marked && records.size) {
      const first = records.values().next().value;
      if (first) {
        first.row.tabIndex = 0;
        first.close.tabIndex = 0;
      }
    }
    const record = records.get(key);
    if (record && previous !== activeId) reveal(record.row);
  }

  function endRename({ commit = false, focusRow = false, silent = false } = {}) {
    const state = renameState;
    if (!state) return;
    renameState = null;

    const { input, titleEl, key, id, original } = state;
    const raw = input.value.replace(/\s+/g, " ").trim();

    input.removeEventListener("blur", state.handleBlur);
    input.removeEventListener("keydown", state.handleKeyDown);
    input.removeEventListener("input", state.handleInput);
    input.removeEventListener("click", state.handleClick);

    const record = records.get(key);
    if (record) record.row.classList.remove("is-renaming");

    if (titleEl) {
      titleEl.textContent = commit && !silent && raw ? raw : original;
      if (input.parentNode) input.replaceWith(titleEl);
    }

    if (commit && !silent && raw && raw !== original) {
      invoke(onRename, id, raw);
    }

    if (focusRow && !destroyed) {
      const current = records.get(key);
      if (current) current.row.focus({ preventScroll: true });
    }
  }

  function beginRename(record, initialValue, { focus = true } = {}) {
    if (destroyed || !record) return;
    const key = tabKey(record.id);
    if (renameState) {
      if (renameState.key === key) {
        if (focus) renameState.input.focus({ preventScroll: true });
        return;
      }
      endRename({ silent: true });
    }

    const row = record.row;
    const label = row.querySelector(".pi-tab-label");
    const titleEl = label && label.querySelector(".pi-tab-title");
    if (!label || !titleEl) return;

    const original = titleEl.textContent;
    const input = document.createElement("input");
    input.className = "pi-tab-rename";
    input.type = "text";
    input.value = initialValue === undefined ? original : initialValue;
    input.spellcheck = false;
    input.autocomplete = "off";
    input.maxLength = 120;
    input.setAttribute("aria-label", `重命名 ${original}`);
    resizeRenameInput(input);

    const state = { key, id: record.id, input, titleEl, original };
    state.handleInput = () => resizeRenameInput(input);
    state.handleClick = (event) => event.stopPropagation();
    state.handleBlur = () => {
      if (renameState !== state || rebuilding) return;
      endRename({ commit: true });
    };
    state.handleKeyDown = (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        event.stopPropagation();
        endRename({ commit: true, focusRow: true });
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        endRename({ commit: false, focusRow: true });
      } else if (event.key === "Tab") {
        // Commit, but keep focus in the strip instead of letting the browser
        // walk from an element that is about to be replaced.
        event.preventDefault();
        event.stopPropagation();
        endRename({ commit: true, focusRow: true });
      }
    };

    input.addEventListener("input", state.handleInput);
    input.addEventListener("click", state.handleClick);
    input.addEventListener("blur", state.handleBlur);
    input.addEventListener("keydown", state.handleKeyDown);

    renameState = state;
    row.classList.add("is-renaming");
    titleEl.replaceWith(input);
    if (focus) {
      input.focus({ preventScroll: true });
      input.select();
    }
  }

  function selectRecord(record, { focus = false } = {}) {
    if (!record || destroyed) return;
    setActive(record.id);
    invoke(onSelect, record.id);
    if (focus && !destroyed) {
      const current = records.get(tabKey(record.id));
      if (current) current.row.focus({ preventScroll: true });
    }
  }

  function buildRow(tab) {
    const status = normalizeStatus(tab.status);
    const title = asText(tab.title).replace(/\s+/g, " ").trim() || "未命名 Agent";
    const subtitle = asText(tab.subtitle).replace(/\s+/g, " ").trim();
    const id = tab.id;
    const key = tabKey(id);

    const row = document.createElement("div");
    row.className = "pi-tab";
    row.dataset.tabId = key;
    row.dataset.status = status;
    row.setAttribute("role", "tab");
    row.setAttribute("aria-selected", "false");
    row.setAttribute(
      "aria-label",
      `${title}${subtitle ? `，${subtitle}` : ""}（${STATUS_LABELS[status]}）`
    );
    row.tabIndex = -1;
    row.title = subtitle ? `${title} · ${subtitle}` : title;

    const dot = document.createElement("span");
    dot.className = "pi-tab-dot";
    dot.dataset.status = status;
    dot.setAttribute("aria-hidden", "true");
    dot.title = STATUS_LABELS[status];

    const label = document.createElement("span");
    label.className = "pi-tab-label";

    const titleEl = document.createElement("span");
    titleEl.className = "pi-tab-title";
    titleEl.textContent = title;
    label.appendChild(titleEl);

    if (subtitle) {
      const subEl = document.createElement("span");
      subEl.className = "pi-tab-sub";
      subEl.textContent = subtitle;
      label.appendChild(subEl);
    }

    const close = document.createElement("button");
    close.type = "button";
    close.className = "pi-tab-close";
    close.textContent = "×";
    close.title = "关闭标签";
    close.setAttribute("aria-label", `关闭 ${title}`);
    close.tabIndex = -1;
    close.addEventListener("mousedown", (event) => event.stopPropagation());
    close.addEventListener("dblclick", (event) => event.stopPropagation());
    close.addEventListener("click", (event) => {
      event.preventDefault();
      event.stopPropagation();
      lastTap = { key: "", at: 0 };
      if (!destroyed) invoke(onClose, id);
    });

    row.append(dot, label, close);

    row.addEventListener("click", (event) => {
      if (destroyed) return;
      const target = event.target;
      if (!target || typeof target.closest !== "function") return;
      if (target.closest(".pi-tab-close") || target.closest(".pi-tab-rename")) return;
      if (renameState) return;
      if (typeof event.button === "number" && event.button !== 0) return;

      const current = records.get(key);
      if (!current) return;

      const at = now();
      if (lastTap.key === key && at - lastTap.at <= DOUBLE_CLICK_MS) {
        lastTap = { key: "", at: 0 };
        setActive(id);
        beginRename(current);
        return;
      }

      lastTap = { key, at };
      selectRecord(current);
    });

    row.addEventListener("auxclick", (event) => {
      if (event.button !== 1 || destroyed) return;
      event.preventDefault();
      invoke(onClose, id);
    });

    // Canonical double-click path for the rare case where the parent does not
    // re-render on selection. No-op when the click-timing path already opened
    // the editor.
    row.addEventListener("dblclick", (event) => {
      if (destroyed || renameState) return;
      const target = event.target;
      if (!target || typeof target.closest !== "function") return;
      if (target.closest(".pi-tab-close") || target.closest(".pi-tab-rename")) return;
      const current = records.get(key);
      if (!current) return;
      event.preventDefault();
      beginRename(current);
    });

    return { id, tab, row, key, close };
  }

  function captureFocus() {
    const el = document.activeElement;
    if (!el || el === root || !root.contains(el)) return null;
    if (el.classList && el.classList.contains("pi-tab-rename")) return { kind: "rename" };
    if (el === addButton) return { kind: "add" };
    const row = typeof el.closest === "function" ? el.closest(".pi-tab") : null;
    if (row) return { kind: "row", key: row.dataset.tabId };
    return null;
  }

  function render(tabs = [], nextActiveId) {
    if (destroyed) return;
    const list = Array.isArray(tabs) ? tabs : [];
    const focusState = captureFocus();
    const preserved = renameState
      ? { key: renameState.key, value: renameState.input.value }
      : null;

    if (renameState) endRename({ silent: true });

    const previousScroll = strip.scrollLeft;
    records.clear();
    rebuilding = true;
    const fragment = document.createDocumentFragment();
    for (const tab of list) {
      if (!tab || tab.id === undefined || tab.id === null) continue;
      const record = buildRow(tab);
      if (records.has(record.key)) continue;
      records.set(record.key, record);
      fragment.appendChild(record.row);
    }
    strip.replaceChildren(fragment);
    strip.scrollLeft = previousScroll;
    rebuilding = false;

    const targetActive = nextActiveId === undefined ? activeId : nextActiveId;
    setActive(targetActive);

    if (preserved && records.has(preserved.key)) {
      beginRename(records.get(preserved.key), preserved.value);
      return;
    }

    if (focusState?.kind === "add") {
      addButton.focus({ preventScroll: true });
    } else if (focusState?.kind === "row") {
      const record =
        records.get(focusState.key) || records.get(tabKey(activeId));
      if (record) record.row.focus({ preventScroll: true });
    }
  }

  function handleKeyDown(event) {
    if (destroyed) return;
    const target = event.target;
    if (
      target &&
      typeof target.closest === "function" &&
      target.closest(".pi-tab-rename")
    ) {
      return;
    }
    if (event.metaKey || event.ctrlKey || event.altKey) return;

    const onCloseButton =
      target &&
      typeof target.closest === "function" &&
      target.closest(".pi-tab-close");
    if (
      onCloseButton &&
      (event.key === "Enter" || event.key === " " || event.key === "Spacebar")
    ) {
      // Let the native button activation close the tab.
      return;
    }

    const focusedRow =
      target && typeof target.closest === "function"
        ? target.closest(".pi-tab")
        : null;
    const focusedKey = focusedRow ? focusedRow.dataset.tabId : null;

    if (event.key === "Enter" || event.key === " " || event.key === "Spacebar") {
      if (!focusedKey) return;
      const record = records.get(focusedKey);
      if (!record) return;
      event.preventDefault();
      selectRecord(record);
      return;
    }

    if (event.key === "Delete") {
      const key = focusedKey || (activeId === null ? "" : tabKey(activeId));
      const record = records.get(key);
      if (!record) return;
      event.preventDefault();
      invoke(onClose, record.id);
      return;
    }

    if (
      event.key !== "ArrowLeft" &&
      event.key !== "ArrowRight" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }

    const ordered = Array.from(records.values());
    if (!ordered.length) return;
    event.preventDefault();

    let index = focusedKey
      ? ordered.findIndex((record) => record.key === focusedKey)
      : ordered.findIndex((record) => tabKey(record.id) === tabKey(activeId));
    if (index < 0) index = 0;

    if (event.key === "ArrowLeft") {
      index = (index - 1 + ordered.length) % ordered.length;
    } else if (event.key === "ArrowRight") {
      index = (index + 1) % ordered.length;
    } else if (event.key === "Home") {
      index = 0;
    } else {
      index = ordered.length - 1;
    }

    selectRecord(ordered[index], { focus: true });
  }

  root.addEventListener("keydown", handleKeyDown);

  return {
    render,
    setActive,
    destroy() {
      if (destroyed) return;
      destroyed = true;
      endRename({ silent: true });
      root.removeEventListener("keydown", handleKeyDown);
      records.clear();
      root.remove();
      activeId = null;
      lastTap = { key: "", at: 0 };
    },
  };
}
