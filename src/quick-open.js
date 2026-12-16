import { iconSvg } from "./icons.js";
import { createModalController } from "./ui-motion.js";

export function scoreFile(path, query) {
  const haystack = path.toLowerCase();
  const needle = query.toLowerCase();
  if (!needle) return 1;
  const base = haystack.split("/").pop() || haystack;
  if (base === needle) return 1000;
  if (base.startsWith(needle)) return 700;
  if (base.includes(needle)) return 500;
  let index = 0;
  let score = 0;
  let streak = 0;
  for (const char of haystack) {
    if (char === needle[index]) {
      index += 1;
      streak += 1;
      score += 6 + streak * 2;
      if (index >= needle.length) break;
    } else {
      streak = 0;
    }
  }
  return index >= needle.length ? score : -1;
}

function formatSize(bytes) {
  const value = Number(bytes) || 0;
  if (value >= 1024 * 1024) return `${(value / 1024 / 1024).toFixed(1)} MB`;
  if (value >= 1024) return `${Math.round(value / 1024)} KB`;
  return `${value} B`;
}

/**
 * ⌘P / ⌘⇧F palette. File mode is cached per workspace; text mode asks the
 * backend for matches and never loads full files into the renderer.
 */
export function createQuickOpen({ rootEl, invoke, getRoot, onInsertPath, onOpenFile, onToast } = {}) {
  if (!rootEl) throw new Error("createQuickOpen: rootEl is required");

  rootEl.innerHTML = `
    <div class="modal-scrim glass-scrim" data-quick-scrim></div>
    <div class="modal-panel glass-panel quick-open-card" role="dialog" aria-modal="true" aria-label="快速打开">
      <div class="quick-open-search">
        <span class="quick-open-icon" data-quick-icon></span>
        <input class="quick-open-input" data-quick-input autocomplete="off" spellcheck="false" placeholder="搜索文件…" aria-label="搜索文件" />
        <button type="button" class="quick-open-mode" data-quick-mode title="切换文件/内容搜索 (Tab)">文件</button>
      </div>
      <div class="quick-open-list sidebar-scroll-mask" data-quick-list></div>
      <div class="quick-open-foot">
        <span data-quick-hint>↑↓ 选择 · Enter 引用 · Esc 关闭</span>
        <span class="quick-open-count num" data-quick-count></span>
      </div>
    </div>
  `;

  const scrim = rootEl.querySelector("[data-quick-scrim]");
  const input = rootEl.querySelector("[data-quick-input]");
  const iconEl = rootEl.querySelector("[data-quick-icon]");
  const modeEl = rootEl.querySelector("[data-quick-mode]");
  const listEl = rootEl.querySelector("[data-quick-list]");
  const hintEl = rootEl.querySelector("[data-quick-hint]");
  const countEl = rootEl.querySelector("[data-quick-count]");

  let mode = "files";
  let files = [];
  let filesRoot = "";
  let results = [];
  let activeIndex = 0;
  let searchToken = 0;
  let searchTimer = 0;
  let isOpen = false;

  const modalMotion = createModalController({
    rootEl,
    panelEl: rootEl.querySelector(".quick-open-card"),
    scrimEl: scrim,
    onEscape: () => close(),
    allowTab: (event) => event.target === input,
  });

  function close() {
    isOpen = false;
    clearTimeout(searchTimer);
    modalMotion.close();
  }

  function render() {
    listEl.innerHTML = "";
    if (!results.length) {
      const empty = document.createElement("div");
      empty.className = "quick-open-empty";
      empty.textContent = input.value.trim()
        ? "没有匹配结果"
        : "输入文件名或内容开始搜索";
      listEl.appendChild(empty);
      countEl.textContent = "";
      return;
    }
    const max = mode === "files" ? 80 : 120;
    for (const [index, item] of results.slice(0, max).entries()) {
      const row = document.createElement("button");
      row.type = "button";
      row.className = "quick-open-row";
      row.classList.toggle("is-active", index === activeIndex);
      row.dataset.index = String(index);
      if (mode === "files") {
        const name = item.path.split("/").pop() || item.path;
        const dir = item.path.slice(0, item.path.length - name.length).replace(/\/$/, "");
        row.innerHTML = `
          <span class="quick-open-row-icon">${iconSvg("file", { size: 13 })}</span>
          <span class="quick-open-row-main">
            <span class="quick-open-row-name"></span>
            <span class="quick-open-row-path"></span>
          </span>
          <span class="quick-open-row-meta num"></span>
        `;
        row.querySelector(".quick-open-row-name").textContent = name;
        row.querySelector(".quick-open-row-path").textContent = dir || ".";
        row.querySelector(".quick-open-row-meta").textContent = formatSize(item.size);
      } else {
        row.innerHTML = `
          <span class="quick-open-row-icon">${iconSvg("search", { size: 13 })}</span>
          <span class="quick-open-row-main">
            <span class="quick-open-row-name"></span>
            <span class="quick-open-row-path"></span>
          </span>
          <span class="quick-open-row-meta num"></span>
        `;
        row.querySelector(".quick-open-row-name").textContent = item.preview || "(空行)";
        row.querySelector(".quick-open-row-path").textContent = item.path;
        row.querySelector(".quick-open-row-meta").textContent = `${item.line}:${item.column}`;
      }
      row.addEventListener("click", () => choose(index));
      row.addEventListener("mousemove", () => {
        if (activeIndex !== index) {
          activeIndex = index;
          for (const el of listEl.children) {
            el.classList?.toggle("is-active", Number(el.dataset.index) === index);
          }
        }
      });
      listEl.appendChild(row);
    }
    countEl.textContent = `${Math.min(results.length, max)} / ${results.length}`;
    requestAnimationFrame(() => {
      listEl.querySelector(".quick-open-row.is-active")?.scrollIntoView({ block: "nearest" });
    });
  }

  function choose(index = activeIndex, { insert = false } = {}) {
    if (!isOpen) return;
    const item = results[index];
    if (!item) return;
    close();
    if (mode === "files" && insert) {
      onInsertPath?.(item.path);
      onToast?.(`已引用 ${item.path}`, "success", 1500);
      return;
    }
    if (mode === "files") {
      onOpenFile?.(item.path);
      return;
    }
    onInsertPath?.(item.path);
    onOpenFile?.(item.path, item.line);
  }

  async function loadFiles() {
    const dir = String(getRoot?.() || "").trim();
    if (!dir) return [];
    if (filesRoot === dir && files.length) return files;
    files = await invoke("search_files", { root: dir, limit: 20000 });
    filesRoot = dir;
    return files;
  }

  async function refreshResults() {
    const query = input.value.trim();
    if (mode === "files") {
      try {
        const all = await loadFiles();
        results = all
          .map((item) => ({ item, score: scoreFile(item.path, query) }))
          .filter((entry) => entry.score >= 0)
          .sort((a, b) => b.score - a.score || a.item.path.length - b.item.path.length)
          .map((entry) => entry.item);
      } catch (error) {
        results = [];
        onToast?.(`读取文件列表失败：${error}`, "error");
      }
      activeIndex = 0;
      render();
      return;
    }
    if (!query) {
      results = [];
      render();
      return;
    }
    const token = ++searchToken;
    try {
      const matches = await invoke("search_text", {
        root: String(getRoot?.() || ""),
        query,
        limit: 200,
      });
      if (token !== searchToken) return;
      results = Array.isArray(matches) ? matches : [];
      activeIndex = 0;
      render();
    } catch (error) {
      if (token !== searchToken) return;
      results = [];
      render();
      onToast?.(`搜索失败：${error}`, "error");
    }
  }

  function scheduleSearch() {
    clearTimeout(searchTimer);
    searchTimer = setTimeout(refreshResults, mode === "text" ? 180 : 30);
  }

  async function applyMode(nextMode) {
    mode = nextMode === "text" ? "text" : "files";
    activeIndex = 0;
    input.placeholder = mode === "files" ? "搜索文件…" : "搜索工作区内容…";
    modeEl.textContent = mode === "files" ? "文件" : "内容";
    iconEl.innerHTML = iconSvg(mode === "files" ? "search" : "code", { size: 14 });
    hintEl.textContent =
      mode === "files"
        ? "↑↓ 选择 · Enter 打开 · ⇧Enter 引用 · Tab 切换内容"
        : "输入内容 · Enter 引用并定位 · Tab 切换文件 · Esc 关闭";
    activeIndex = 0;
    await refreshResults();
    input.focus();
  }
 
  async function open(nextMode = "files") {
    isOpen = true;
    results = [];
    input.value = "";
    render();
    modalMotion.open({
      initialFocus: () => input,
      onOpened: () => input.focus({ preventScroll: true }),
    });
    await applyMode(nextMode);
  }

  input.addEventListener("input", scheduleSearch);
  input.addEventListener("keydown", (event) => {
    if (!isOpen || event.isComposing) return;
    if (event.key === "Escape") {
      event.preventDefault();
      close();
      return;
    }
    if (event.key === "Tab") {
      event.preventDefault();
      applyMode(mode === "files" ? "text" : "files");
      return;
    }
    if ((event.metaKey || event.ctrlKey) && event.shiftKey && (event.key === "F" || event.key === "f")) {
      event.preventDefault();
      applyMode("text");
      return;
    }
    if ((event.metaKey || event.ctrlKey) && !event.shiftKey && (event.key === "P" || event.key === "p")) {
      event.preventDefault();
      applyMode("files");
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      if (!results.length) return;
      const delta = event.key === "ArrowDown" ? 1 : -1;
      const max = Math.min(results.length, mode === "files" ? 80 : 120);
      activeIndex = (activeIndex + delta + max) % max;
      render();
      return;
    }
    if (event.key === "Enter" && !event.isComposing) {
      event.preventDefault();
      choose(activeIndex, { insert: event.shiftKey });
    }
  });
  scrim.addEventListener("click", close);
  modeEl.addEventListener("click", () => applyMode(mode === "files" ? "text" : "files"));

  return {
    open,
    close,
    isOpen: () => isOpen,
    clearCache: () => {
      files = [];
      filesRoot = "";
    },
  };
}
