import { iconSvg } from "./icons.js";
import { openAppContextMenu } from "./context-menu.js";

const COLLAPSED_KEY = "mina.collapsedProjects";
const PROJECT_THREAD_LIMIT = 8;
const SEARCH_MOTION_MS = 180;
const GROUP_MOTION_MS = 200;
const RENAME_BLUR_SETTLE_MS = 60;

function normalizePath(dirPath) {
  const raw = String(dirPath || "").trim();
  if (!raw) return "";
  if (raw === "/") return "/";
  return raw.replace(/\/+$/, "");
}

function baseName(dirPath) {
  const norm = normalizePath(dirPath);
  if (!norm) return "未分组";
  if (norm === "/") return "/";
  const idx = norm.lastIndexOf("/");
  return idx >= 0 ? norm.slice(idx + 1) || "/" : norm;
}

function displayThreadTitle(text) {
  return String(text || "").replace(/^线程\s*(\d+)$/, "会话 $1");
}

function compactPath(dirPath) {
  if (!dirPath) return "";
  return dirPath.replace(/^\/Users\/[^/]+/, "~").replace(/^\/home\/[^/]+/, "~");
}

function formatRelativeTime(unixSeconds) {
  if (!unixSeconds) return "";
  const diff = Math.max(0, Date.now() / 1000 - unixSeconds);
  if (diff < 60) return "刚刚";
  if (diff < 3600) return `${Math.floor(diff / 60)}分`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}时`;
  if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}天`;
  const d = new Date(unixSeconds * 1000);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

function loadCollapsedSet() {
  try {
    const raw = localStorage.getItem(COLLAPSED_KEY);
    const arr = JSON.parse(raw || "[]");
    if (Array.isArray(arr)) {
      return new Set(arr.filter((v) => typeof v === "string"));
    }
  } catch (_) {}
  return new Set();
}

function saveCollapsedSet(set) {
  try {
    localStorage.setItem(COLLAPSED_KEY, JSON.stringify([...set]));
  } catch (_) {}
}

/**
 * Create the full-height Codex-style left sidebar with top navigation,
 * project-grouped live + historical threads, archive view, and right-click menus.
 */
export function createCodexSidebar({
  rootEl,
  onNewThread,
  onOpenSettings,
  onAddProject,
  onArchiveProject,
  onUnarchiveProject,
  onDeleteProject,
  onOpenProjectExternal,
  onOpenProjectTerminal,
  onCopyProjectPath,
  onSelectTab,
  onOpenSession,
  onCloseTab,
  onRenameTab,
  onArchiveTab,
  onDeleteTab,
  onArchiveSession,
  onUnarchiveSession,
  onDeleteSession,
  onRefreshSessions,
} = {}) {
  if (!rootEl) throw new Error("createCodexSidebar: rootEl is required");

  let searchOpen = false;
  let searchQuery = "";
  let showArchived = false;
  let renameTabId = null;
  let renameState = null;
  let activeRenameInput = null;
  let pendingFocusKey = "";
  let suppressRenameBlur = false;
  let searchHideTimer = 0;
  let searchMotionToken = 0;
  let lastRenderState = null;

  const collapsedProjects = loadCollapsedSet();
  const expandedLists = new Set();
  const groupMotions = new Map();

  rootEl.innerHTML = `
    <div class="codex-sidebar-inner">
      <header class="codex-sidebar-head" data-tauri-drag-region>
        <span class="codex-sidebar-brand" data-tauri-drag-region>mina</span>
      </header>

      <div class="codex-section-head">
        <span class="codex-section-title" data-sb-section-title>项目</span>
        <div class="codex-section-actions">
          <button
            type="button"
            class="codex-section-btn tactile"
            data-sb-search-toggle
            title="搜索会话"
            aria-label="搜索会话"
            aria-controls="codex-sidebar-search"
            aria-expanded="false"
            aria-pressed="false"
          >
            ${iconSvg("search", { size: 13 })}
          </button>
          <button
            type="button"
            class="codex-section-btn tactile"
            data-sb-archived-toggle
            title="查看已归档的工作区与会话"
            aria-label="查看已归档"
            aria-pressed="false"
          >
            ${iconSvg("archive", { size: 13 })}
          </button>
          <button
            type="button"
            class="codex-section-btn tactile"
            data-sb-add-project
            title="添加项目目录…"
            aria-label="添加项目目录"
          >
            ${iconSvg("folderPlus", { size: 13.5 })}
          </button>
          <button
            type="button"
            class="codex-section-btn tactile"
            data-sb-refresh
            title="刷新会话列表"
            aria-label="刷新会话列表"
          >
            ${iconSvg("refresh", { size: 13 })}
          </button>
        </div>
      </div>

      <div class="codex-search-wrap hidden" id="codex-sidebar-search" data-sb-search-wrap data-motion="closed" aria-hidden="true">
        ${iconSvg("search", { size: 12.5, className: "codex-search-icon" })}
        <input
          type="text"
          class="codex-search-input"
          data-sb-search-input
          placeholder="搜索项目、会话或内容…"
          autocomplete="off"
          spellcheck="false"
        />
        <button type="button" class="codex-search-clear hidden" data-sb-search-clear aria-label="清除搜索">
          ${iconSvg("close", { size: 10.5 })}
        </button>
      </div>

      <div class="codex-projects-scroll sidebar-scroll-mask" data-sb-tree role="tree" aria-label="按项目分组的会话列表" tabindex="-1"></div>

      <footer class="codex-sidebar-foot">
        <button
          type="button"
          class="codex-sidebar-settings-btn tactile"
          data-sb-settings
          title="设置 (⌘,)"
          aria-pressed="false"
        >
          <span class="codex-sidebar-settings-icon">${iconSvg("settings", { size: 14.5 })}</span>
          <span class="codex-sidebar-settings-label">设置</span>
          <kbd class="codex-sidebar-settings-kbd">⌘,</kbd>
        </button>
      </footer>
    </div>
  `;

  const sectionTitleEl = rootEl.querySelector("[data-sb-section-title]");
  const searchToggleBtn = rootEl.querySelector("[data-sb-search-toggle]");
  const archivedToggleBtn = rootEl.querySelector("[data-sb-archived-toggle]");
  const addProjectBtn = rootEl.querySelector("[data-sb-add-project]");
  const refreshBtn = rootEl.querySelector("[data-sb-refresh]");
  const searchWrap = rootEl.querySelector("[data-sb-search-wrap]");
  const searchInput = rootEl.querySelector("[data-sb-search-input]");
  const searchClearBtn = rootEl.querySelector("[data-sb-search-clear]");
  const treeEl = rootEl.querySelector("[data-sb-tree]");
  const settingsBtn = rootEl.querySelector("[data-sb-settings]");

  function setSearchMotionState(state) {
    searchWrap.dataset.motion = state;
    searchWrap.classList.toggle("is-opening", state === "opening");
    searchWrap.classList.toggle("is-open", state === "open");
    searchWrap.classList.toggle("is-closing", state === "closing");
    searchWrap.classList.toggle("hidden", state === "closed");
    searchWrap.setAttribute("aria-hidden", state === "closed" ? "true" : "false");
    searchWrap.inert = state === "closed" || state === "closing";
  }

  function toggleSearch(force) {
    const next = force === undefined ? !searchOpen : Boolean(force);
    const currentMotion = searchWrap.dataset.motion || "closed";
    if (next && searchOpen && (currentMotion === "opening" || currentMotion === "open")) {
      searchInput.focus({ preventScroll: true });
      return;
    }
    if (!next && currentMotion === "closed") {
      searchOpen = false;
      searchToggleBtn.classList.remove("is-active");
      searchToggleBtn.setAttribute("aria-pressed", "false");
      searchToggleBtn.setAttribute("aria-expanded", "false");
      return;
    }
    searchOpen = next;
    searchToggleBtn.classList.toggle("is-active", searchOpen);
    searchToggleBtn.setAttribute("aria-pressed", searchOpen ? "true" : "false");
    searchToggleBtn.setAttribute("aria-expanded", searchOpen ? "true" : "false");
    window.clearTimeout(searchHideTimer);
    searchHideTimer = 0;
    const token = ++searchMotionToken;

    if (searchOpen) {
      setSearchMotionState("open");
      requestAnimationFrame(() => {
        if (token !== searchMotionToken) return;
        searchInput.focus({ preventScroll: true });
      });
      return;
    }

    setSearchMotionState("closing");
    if (searchQuery) {
      searchQuery = "";
      searchInput.value = "";
      if (lastRenderState) render(lastRenderState);
    }
    searchHideTimer = window.setTimeout(() => {
      if (token !== searchMotionToken) return;
      searchHideTimer = 0;
      setSearchMotionState("closed");
    }, SEARCH_MOTION_MS);
  }

  setSearchMotionState("closed");

  function toSet(value) {
    if (value instanceof Set) return value;
    if (Array.isArray(value)) return new Set(value);
    return new Set();
  }

  function buildGroups(state) {
    const pinnedSet = new Set(
      (state.projects || []).map(normalizePath).filter(Boolean)
    );
    const archivedProjectSet = toSet(state.archivedProjects);
    const archivedSessionSet = toSet(state.archivedSessions);
    const activeCwd = normalizePath(state.activeCwd);
    const tabs = Array.isArray(state.tabs) ? state.tabs : [];
    const sessions = Array.isArray(state.sessions) ? state.sessions : [];

    const orderedDirs = [];
    const groupMap = new Map();

    const ensureGroup = (rawDir, { pinned = false } = {}) => {
      const key = normalizePath(rawDir) || "__ungrouped__";
      if (!groupMap.has(key)) {
        groupMap.set(key, {
          key,
          cwd: key === "__ungrouped__" ? "" : key,
          name: key === "__ungrouped__" ? "未分组会话" : baseName(key),
          pinned: pinned || pinnedSet.has(key),
          liveTabs: [],
          historySessions: [],
          allHistoryCount: 0,
        });
        orderedDirs.push(key);
      } else if (pinned) {
        groupMap.get(key).pinned = true;
      }
      return groupMap.get(key);
    };

    if (activeCwd && !archivedProjectSet.has(activeCwd)) {
      ensureGroup(activeCwd, { pinned: true });
    }
    for (const dir of pinnedSet) {
      if (!archivedProjectSet.has(dir)) {
        ensureGroup(dir, { pinned: true });
      }
    }

    const liveSessionFiles = new Set();
    for (const tab of tabs) {
      if (tab.sessionFile) liveSessionFiles.add(tab.sessionFile);
      const rawTabCwd = normalizePath(tab.cwd);
      const isBlankTab =
        !rawTabCwd &&
        !tab.sessionFile &&
        !tab.customTitle &&
        !tab.sessionName &&
        !tab.titleFallback &&
        !tab.activeRun &&
        (!tab.status || tab.status === "idle");
      if (isBlankTab) continue;
      const tabCwd = rawTabCwd || activeCwd;
      if (archivedProjectSet.has(tabCwd)) continue;
      const group = ensureGroup(tabCwd);
      group.liveTabs.push(tab);
    }

    for (const session of sessions) {
      const sessCwd = normalizePath(session.cwd);
      if (sessCwd && archivedProjectSet.has(sessCwd)) continue;
      if (session.path && liveSessionFiles.has(session.path)) {
        // Count towards total project sessions if we delete the project
        const group = ensureGroup(sessCwd);
        group.allHistoryCount += 1;
        continue;
      }
      const group = ensureGroup(sessCwd);
      group.allHistoryCount += 1;
      if (session.path && archivedSessionSet.has(session.path)) continue;
      group.historySessions.push(session);
    }

    return orderedDirs
      .map((k) => groupMap.get(k))
      .filter((g) => !archivedProjectSet.has(g.key));
  }

  function buildThreadStatusGlyph(status) {
    const wrap = document.createElement("span");
    wrap.className = "codex-thread-status";
    wrap.dataset.status = status || "idle";
    if (status === "streaming") {
      wrap.innerHTML = '<span class="codex-spinner" aria-hidden="true"></span>';
    } else if (status === "busy" || status === "ok" || status === "error") {
      wrap.innerHTML = '<span class="codex-status-dot" aria-hidden="true"></span>';
    } else {
      wrap.innerHTML = iconSvg("thread", { size: 12.5 });
    }
    return wrap;
  }

  function liveTabTitle(tab) {
    return displayThreadTitle(
      tab.customTitle ||
        tab.sessionName ||
        tab.titleFallback ||
        tab.title ||
        "新会话"
    );
  }

  function historySessionKey(session) {
    return session.path || session.name || session.firstUserText || "unknown";
  }

  function beginInlineRename(tab) {
    if (!tab || renameTabId === tab.id) return;
    if (renameState && renameState.tabId !== tab.id) {
      const previous = renameState;
      const next = previous.value.replace(/\s+/g, " ").trim();
      if (next && next !== previous.original.trim()) {
        onRenameTab?.(previous.tabId, next);
      }
    }
    const original = liveTabTitle(tab);
    renameState = {
      tabId: tab.id,
      original,
      value: original,
      selectionStart: null,
      selectionEnd: null,
      focusPending: true,
    };
    renameTabId = tab.id;
    activeRenameInput = null;
    pendingFocusKey = "";
    if (lastRenderState) render(lastRenderState);
  }

  function finishInlineRename(commit, { restoreFocus = false } = {}) {
    const state = renameState;
    if (!state) return;
    renameState = null;
    renameTabId = null;
    activeRenameInput = null;
    const next = state.value.replace(/\s+/g, " ").trim();
    const original = state.original.trim();
    if (commit && next && next !== original) {
      onRenameTab?.(state.tabId, next);
    }
    if (restoreFocus) pendingFocusKey = `tab:${state.tabId}`;
    suppressRenameBlur = true;
    if (restoreFocus) {
      if (lastRenderState) render(lastRenderState);
    } else {
      window.setTimeout(() => {
        if (lastRenderState) render(lastRenderState);
        suppressRenameBlur = false;
      }, RENAME_BLUR_SETTLE_MS);
      return;
    }
    queueMicrotask(() => {
      suppressRenameBlur = false;
    });
  }

  function renderLiveRenameRow(tab, state, titleText) {
    const isActive = state.activePage === "chat" && tab.id === state.activeTabId;
    const wrap = document.createElement("div");
    wrap.className = `codex-thread-wrap is-renaming${isActive ? " is-active" : ""}`;
    wrap.dataset.renamingTab = tab.id;

    const row = document.createElement("div");
    row.className = `codex-thread-row is-renaming${isActive ? " is-active" : ""}`;
    row.setAttribute("role", "treeitem");
    row.setAttribute("aria-selected", isActive ? "true" : "false");

    const glyph = buildThreadStatusGlyph(tab.status);
    const input = document.createElement("input");
    input.type = "text";
    input.className = "codex-thread-rename";
    input.value = renameState.value;
    input.spellcheck = false;
    input.autocomplete = "off";
    input.maxLength = 120;
    input.dataset.renameTab = tab.id;
    input.setAttribute("aria-label", `重命名会话 ${titleText}`);

    input.addEventListener("click", (event) => event.stopPropagation());
    input.addEventListener("input", () => {
      if (!renameState || renameState.tabId !== tab.id) return;
      renameState.value = input.value;
      renameState.selectionStart = input.selectionStart;
      renameState.selectionEnd = input.selectionEnd;
    });
    input.addEventListener("keydown", (event) => {
      if (event.key === "Enter") {
        event.preventDefault();
        event.stopPropagation();
        if (renameState) renameState.value = input.value;
        finishInlineRename(true, { restoreFocus: true });
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finishInlineRename(false, { restoreFocus: true });
      }
    });
    input.addEventListener("blur", () => {
      if (suppressRenameBlur || !input.isConnected) return;
      finishInlineRename(true, { restoreFocus: false });
    });

    row.append(glyph, input);
    wrap.append(row);
    activeRenameInput = input;
    return wrap;
  }

  function openProjectMenu(group, pos) {
    if (!group.cwd) return;
    const items = [
      {
        icon: "compose",
        label: "在此项目新建会话",
        run: () => onNewThread?.(group.cwd),
      },
      {
        icon: "folderOpen",
        label: "在 Finder 中显示",
        run: () => onOpenProjectExternal?.(group.cwd),
      },
      {
        icon: "terminal",
        label: "在终端中打开",
        run: () => onOpenProjectTerminal?.(group.cwd),
      },
      {
        icon: "copy",
        label: "复制项目路径",
        run: () => onCopyProjectPath?.(group.cwd),
      },
      { separator: true },
      {
        icon: "archive",
        label: "归档工作区",
        run: () => onArchiveProject?.(group.cwd),
      },
      {
        icon: "trash",
        label:
          group.allHistoryCount > 0
            ? `删除工作区与 ${group.allHistoryCount} 条会话…`
            : "从侧边栏移除工作区",
        danger: true,
        run: () => onDeleteProject?.(group.cwd, group.allHistoryCount),
      },
    ];
    openAppContextMenu({ ...pos, items });
  }

  function openLiveTabMenu(tab, state, pos) {
    const items = [
      {
        icon: "edit",
        label: "重命名会话",
        run: () => beginInlineRename(tab),
      },
      {
        icon: "archive",
        label: "归档会话",
        run: () => onArchiveTab?.(tab.id),
      },
    ];
    if ((state.tabs || []).length > 1) {
      items.push({
        icon: "close",
        label: "关闭标签页",
        run: () => onCloseTab?.(tab.id),
      });
    }
    items.push(
      { separator: true },
      {
        icon: "trash",
        label: "永久删除会话…",
        danger: true,
        run: () => onDeleteTab?.(tab.id),
      }
    );
    openAppContextMenu({ ...pos, items });
  }

  function openHistorySessionMenu(session, pos) {
    openAppContextMenu({
      ...pos,
      items: [
        {
          icon: "thread",
          label: "打开会话",
          run: () => onOpenSession?.(session, { inNewTab: false }),
        },
        {
          icon: "plus",
          label: "在新会话标签中打开",
          run: () => onOpenSession?.(session, { inNewTab: true }),
        },
        {
          icon: "archive",
          label: "归档会话",
          run: () => onArchiveSession?.(session),
        },
        { separator: true },
        {
          icon: "trash",
          label: "永久删除会话…",
          danger: true,
          run: () => onDeleteSession?.(session),
        },
      ],
    });
  }

  function renderLiveTabRow(tab, state) {
    const isActive = state.activePage === "chat" && tab.id === state.activeTabId;
    const titleText = liveTabTitle(tab);
    if (renameTabId === tab.id && renameState?.tabId === tab.id) {
      return renderLiveRenameRow(tab, state, titleText);
    }

    const wrap = document.createElement("div");
    wrap.className = `codex-thread-wrap${isActive ? " is-active" : ""}`;

    const row = document.createElement("button");
    row.type = "button";
    row.className = `codex-thread-row${isActive ? " is-active" : ""}`;
    row.setAttribute("role", "treeitem");
    row.setAttribute("aria-level", "2");
    row.setAttribute("aria-selected", isActive ? "true" : "false");
    row.dataset.focusKey = `tab:${tab.id}`;
    row.dataset.tabId = tab.id;
    row.title = tab.subtitle ? `${titleText} · ${tab.subtitle}` : titleText;

    const glyph = buildThreadStatusGlyph(tab.status);
    const titleEl = document.createElement("span");
    titleEl.className = "codex-thread-title";
    titleEl.textContent = titleText;

    row.append(glyph, titleEl);

    if (tab.subtitle) {
      const badge = document.createElement("span");
      badge.className = "codex-thread-badge";
      badge.textContent = tab.subtitle;
      row.appendChild(badge);
    } else if (tab.updatedAt) {
      const time = document.createElement("span");
      time.className = "codex-thread-time num";
      time.textContent = formatRelativeTime(tab.updatedAt);
      row.appendChild(time);
    }

    row.addEventListener("click", () => onSelectTab?.(tab.id));
    row.addEventListener("dblclick", (e) => {
      e.preventDefault();
      e.stopPropagation();
      beginInlineRename(tab);
    });
    row.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
      openLiveTabMenu(tab, state, { x: e.clientX, y: e.clientY });
    });

    const actions = document.createElement("div");
    actions.className = "codex-thread-actions";

    const archiveBtn = document.createElement("button");
    archiveBtn.type = "button";
    archiveBtn.className = "codex-thread-act";
    archiveBtn.title = "归档会话";
    archiveBtn.setAttribute("aria-label", `归档 ${titleText}`);
    archiveBtn.innerHTML = iconSvg("archive", { size: 11 });
    archiveBtn.dataset.focusKey = `tab-archive:${tab.id}`;
    archiveBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      onArchiveTab?.(tab.id);
    });

    const moreBtn = document.createElement("button");
    moreBtn.type = "button";
    moreBtn.className = "codex-thread-act";
    moreBtn.title = "更多操作";
    moreBtn.setAttribute("aria-label", `${titleText} 更多操作`);
    moreBtn.innerHTML = iconSvg("more", { size: 11 });
    moreBtn.dataset.focusKey = `tab-more:${tab.id}`;
    moreBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      openLiveTabMenu(tab, state, { anchorEl: moreBtn });
    });

    actions.append(archiveBtn, moreBtn);
    wrap.append(row, actions);
    return wrap;
  }

  function renderHistorySessionRow(session, state) {
    const isActive =
      state.activePage === "chat" &&
      Boolean(session.path) &&
      session.path === state.activeSessionFile;
    const sessionKey = historySessionKey(session);
    const wrap = document.createElement("div");
    wrap.className = `codex-thread-wrap${isActive ? " is-active" : ""}`;

    const row = document.createElement("button");
    row.type = "button";
    row.className = `codex-thread-row is-history${isActive ? " is-active" : ""}`;
    row.setAttribute("role", "treeitem");
    row.setAttribute("aria-level", "2");
    row.setAttribute("aria-selected", isActive ? "true" : "false");
    row.dataset.focusKey = `session:${sessionKey}`;

    const titleText = displayThreadTitle(
      session.name || session.firstUserText || "未命名会话"
    );
    row.title = `${titleText}\n${compactPath(session.cwd || "")}`;

    const glyph = buildThreadStatusGlyph("idle");
    const titleEl = document.createElement("span");
    titleEl.className = "codex-thread-title";
    titleEl.textContent = titleText;

    const time = document.createElement("span");
    time.className = "codex-thread-time num";
    time.textContent = formatRelativeTime(
      Math.floor((session.updatedAt || 0) / 1000)
    );

    row.append(glyph, titleEl, time);
    row.addEventListener("click", () => onOpenSession?.(session, { inNewTab: false }));
    row.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
      openHistorySessionMenu(session, { x: e.clientX, y: e.clientY });
    });

    const actions = document.createElement("div");
    actions.className = "codex-thread-actions";

    const archiveBtn = document.createElement("button");
    archiveBtn.type = "button";
    archiveBtn.className = "codex-thread-act";
    archiveBtn.title = "归档会话";
    archiveBtn.setAttribute("aria-label", `归档 ${titleText}`);
    archiveBtn.innerHTML = iconSvg("archive", { size: 11 });
    archiveBtn.dataset.focusKey = `session-archive:${sessionKey}`;
    archiveBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      onArchiveSession?.(session);
    });

    const moreBtn = document.createElement("button");
    moreBtn.type = "button";
    moreBtn.className = "codex-thread-act";
    moreBtn.title = "更多操作";
    moreBtn.setAttribute("aria-label", `${titleText} 更多操作`);
    moreBtn.innerHTML = iconSvg("more", { size: 11 });
    moreBtn.dataset.focusKey = `session-more:${sessionKey}`;
    moreBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      openHistorySessionMenu(session, { anchorEl: moreBtn });
    });

    actions.append(archiveBtn, moreBtn);
    wrap.append(row, actions);
    return wrap;
  }

  function renderArchivedView(state, query) {
    const archivedProjectSet = toSet(state.archivedProjects);
    const archivedSessionSet = toSet(state.archivedSessions);
    const sessions = Array.isArray(state.sessions) ? state.sessions : [];
    const sessionByPath = new Map(sessions.map((s) => [s.path, s]));

    const fragment = document.createDocumentFragment();

    const banner = document.createElement("div");
    banner.className = "codex-archived-banner";
    banner.innerHTML = `
      <span>查看已归档项目与会话</span>
      <button type="button" class="codex-archived-back" data-sb-archived-back data-focus-key="archived-back">返回活动列表</button>
    `;
    banner.querySelector("[data-sb-archived-back]")?.addEventListener("click", () => {
      showArchived = false;
      render(lastRenderState);
    });
    fragment.appendChild(banner);

    const archivedProjectsList = [...archivedProjectSet].filter((cwd) => {
      if (!query) return true;
      return `${baseName(cwd)} ${cwd}`.toLowerCase().includes(query);
    });

    const archivedSessionList = [];
    for (const path of archivedSessionSet) {
      const sess = sessionByPath.get(path) || {
        path,
        cwd: "",
        name: baseName(path),
        firstUserText: "",
        updatedAt: 0,
      };
      if (query) {
        const hay = `${sess.name || ""} ${sess.firstUserText || ""} ${sess.cwd || ""} ${path}`.toLowerCase();
        if (!hay.includes(query)) continue;
      }
      archivedSessionList.push(sess);
    }

    if (archivedProjectsList.length) {
      const group = document.createElement("div");
      group.className = "codex-archived-group";
      const label = document.createElement("div");
      label.className = "codex-archived-label";
      label.textContent = `已归档的工作区 (${archivedProjectsList.length})`;
      group.appendChild(label);

      for (const cwd of archivedProjectsList) {
        const count = sessions.filter((s) => normalizePath(s.cwd) === cwd).length;
        const row = document.createElement("div");
        row.className = "codex-archived-row";
        row.title = cwd;

        const info = document.createElement("div");
        info.className = "codex-archived-info";
        const name = document.createElement("div");
        name.className = "codex-archived-name";
        name.textContent = baseName(cwd);
        const sub = document.createElement("div");
        sub.className = "codex-archived-sub";
        sub.textContent = count > 0 ? `${compactPath(cwd)} · ${count} 条会话` : compactPath(cwd);
        info.append(name, sub);

        const btns = document.createElement("div");
        btns.className = "codex-archived-btns";
        const restoreBtn = document.createElement("button");
        restoreBtn.type = "button";
        restoreBtn.className = "codex-thread-act";
        restoreBtn.title = "恢复工作区";
        restoreBtn.setAttribute("aria-label", `恢复 ${baseName(cwd)}`);
        restoreBtn.innerHTML = iconSvg("restore", { size: 11.5 });
        restoreBtn.dataset.focusKey = `archived-project-restore:${cwd}`;
        restoreBtn.addEventListener("click", () => onUnarchiveProject?.(cwd));

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "codex-thread-act is-danger";
        delBtn.title = "移除工作区并删除会话";
        delBtn.setAttribute("aria-label", `移除 ${baseName(cwd)}`);
        delBtn.innerHTML = iconSvg("trash", { size: 11.5 });
        delBtn.dataset.focusKey = `archived-project-delete:${cwd}`;
        delBtn.addEventListener("click", () => onDeleteProject?.(cwd, count));

        btns.append(restoreBtn, delBtn);
        row.append(info, btns);
        row.addEventListener("contextmenu", (e) => {
          e.preventDefault();
          e.stopPropagation();
          openAppContextMenu({
            x: e.clientX,
            y: e.clientY,
            items: [
              { icon: "restore", label: "恢复工作区", run: () => onUnarchiveProject?.(cwd) },
              {
                icon: "trash",
                label: count > 0 ? `删除工作区与 ${count} 条会话…` : "彻底移除工作区",
                danger: true,
                run: () => onDeleteProject?.(cwd, count),
              },
            ],
          });
        });
        group.appendChild(row);
      }
      fragment.appendChild(group);
    }

    if (archivedSessionList.length) {
      const group = document.createElement("div");
      group.className = "codex-archived-group";
      const label = document.createElement("div");
      label.className = "codex-archived-label";
      label.textContent = `已归档的会话 (${archivedSessionList.length})`;
      group.appendChild(label);

      for (const sess of archivedSessionList) {
        const row = document.createElement("div");
        row.className = "codex-archived-row";
        row.title = sess.path;

        const info = document.createElement("div");
        info.className = "codex-archived-info";
        const name = document.createElement("div");
        name.className = "codex-archived-name";
        name.textContent = sess.name || sess.firstUserText || "未命名会话";
        const sub = document.createElement("div");
        sub.className = "codex-archived-sub";
        const parts = [
          sess.cwd ? baseName(sess.cwd) : "",
          sess.updatedAt ? formatRelativeTime(Math.floor(sess.updatedAt / 1000)) : "",
        ].filter(Boolean);
        sub.textContent = parts.join(" · ") || "已归档会话";
        info.append(name, sub);

        const btns = document.createElement("div");
        btns.className = "codex-archived-btns";
        const restoreBtn = document.createElement("button");
        restoreBtn.type = "button";
        restoreBtn.className = "codex-thread-act";
        restoreBtn.title = "恢复会话";
        restoreBtn.setAttribute("aria-label", "恢复会话");
        restoreBtn.innerHTML = iconSvg("restore", { size: 11.5 });
        restoreBtn.dataset.focusKey = `archived-session-restore:${sess.path}`;
        restoreBtn.addEventListener("click", () => onUnarchiveSession?.(sess.path));

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "codex-thread-act is-danger";
        delBtn.title = "永久删除会话";
        delBtn.setAttribute("aria-label", "永久删除会话");
        delBtn.innerHTML = iconSvg("trash", { size: 11.5 });
        delBtn.dataset.focusKey = `archived-session-delete:${sess.path}`;
        delBtn.addEventListener("click", () => onDeleteSession?.(sess));

        btns.append(restoreBtn, delBtn);
        row.append(info, btns);
        row.addEventListener("contextmenu", (e) => {
          e.preventDefault();
          e.stopPropagation();
          openAppContextMenu({
            x: e.clientX,
            y: e.clientY,
            items: [
              { icon: "restore", label: "恢复到活动列表", run: () => onUnarchiveSession?.(sess.path) },
              { icon: "thread", label: "直接打开会话", run: () => onOpenSession?.(sess, { inNewTab: true }) },
              { separator: true },
              { icon: "trash", label: "永久删除会话…", danger: true, run: () => onDeleteSession?.(sess) },
            ],
          });
        });
        group.appendChild(row);
      }
      fragment.appendChild(group);
    }

    if (!archivedProjectsList.length && !archivedSessionList.length) {
      const empty = document.createElement("div");
      empty.className = "codex-tree-empty";
      empty.innerHTML = query
        ? `<span class="codex-tree-empty-icon" aria-hidden="true">${iconSvg("search", { size: 19 })}</span><div class="codex-tree-empty-title">没有匹配的已归档项</div><div class="codex-tree-empty-detail">换一个关键词，或返回活动列表继续查看。</div>`
        : `<span class="codex-tree-empty-icon" aria-hidden="true">${iconSvg("archive", { size: 19 })}</span><div class="codex-tree-empty-title">暂无已归档的工作区或会话</div><div class="codex-tree-empty-detail">归档的内容会保留在这里，随时可以恢复。</div>`;
      fragment.appendChild(empty);
    }

    return fragment;
  }

  function markGroupMotion(key, type, { height = 0 } = {}) {
    const previous = groupMotions.get(key);
    if (previous?.timer) window.clearTimeout(previous.timer);
    const entry = { type, height: Math.max(0, Number(height) || 0), timer: 0 };
    entry.timer = window.setTimeout(() => {
      if (groupMotions.get(key) !== entry) return;
      groupMotions.delete(key);
      if (lastRenderState) render(lastRenderState);
    }, GROUP_MOTION_MS);
    groupMotions.set(key, entry);
  }

  function findTreeFocusTarget(key) {
    if (!key) return null;
    return (
      [...treeEl.querySelectorAll("[data-focus-key]")].find(
        (el) => el.dataset.focusKey === key
      ) || null
    );
  }

  function captureTreeRenderContext() {
    const activeElement = document.activeElement;
    const activeIsRename = Boolean(
      activeElement &&
        treeEl.contains(activeElement) &&
        activeElement.matches?.("[data-rename-tab]") &&
        renameState &&
        activeElement.dataset.renameTab === renameState.tabId
    );
    if (activeIsRename && renameState) {
      renameState.value = activeElement.value;
      renameState.selectionStart = activeElement.selectionStart;
      renameState.selectionEnd = activeElement.selectionEnd;
    }
    const hadTreeFocus = Boolean(activeElement && treeEl.contains(activeElement));
    return {
      scrollTop: treeEl.scrollTop,
      hadTreeFocus,
      focusKey:
        pendingFocusKey ||
        (hadTreeFocus && !activeIsRename ? activeElement.dataset.focusKey || "" : ""),
      renameFocused: activeIsRename && Boolean(renameState),
      selectAll: Boolean(renameState?.focusPending),
      selectStart: renameState?.selectionStart,
      selectEnd: renameState?.selectionEnd,
    };
  }

  function commitTreeRender(fragment, context) {
    const activeBefore = document.activeElement;
    const removingRenameInput = Boolean(
      activeBefore && activeBefore.matches?.("[data-rename-tab]")
    );
    if (removingRenameInput) suppressRenameBlur = true;
    treeEl.replaceChildren(fragment);
    if (removingRenameInput) {
      queueMicrotask(() => {
        suppressRenameBlur = false;
      });
    }
    treeEl.scrollTop = context.scrollTop;

    let restored = false;
    if (renameState && activeRenameInput) {
      if (context.renameFocused || context.selectAll) {
        activeRenameInput.focus({ preventScroll: true });
        if (context.selectAll) {
          activeRenameInput.select();
        } else {
          const start = Number.isFinite(context.selectStart)
            ? context.selectStart
            : activeRenameInput.value.length;
          const end = Number.isFinite(context.selectEnd) ? context.selectEnd : start;
          activeRenameInput.setSelectionRange(start, end);
        }
        restored = true;
      }
      renameState.focusPending = false;
    } else if (context.focusKey) {
      const target = findTreeFocusTarget(context.focusKey);
      if (target) {
        target.focus({ preventScroll: true });
        restored = true;
      }
    }
    pendingFocusKey = "";

    if (context.hadTreeFocus && !restored && !(renameState && activeRenameInput)) {
      treeEl.focus({ preventScroll: true });
    }
    if (renameState && !activeRenameInput) {
      renameState = null;
      renameTabId = null;
    }
  }

  function render(state = {}) {
    lastRenderState = state;
    if (
      renameState &&
      activeRenameInput?.isConnected &&
      document.activeElement === activeRenameInput &&
      (Array.isArray(state.tabs) ? state.tabs : []).some(
        (tab) => tab.id === renameState.tabId
      )
    ) {
      return;
    }
    const renderContext = captureTreeRenderContext();
    activeRenameInput = null;
    const query = searchQuery.trim().toLowerCase();
    searchClearBtn.classList.toggle("hidden", !searchQuery);

    const archivedProjectsCount = toSet(state.archivedProjects).size;
    const archivedSessionsCount = toSet(state.archivedSessions).size;
    const totalArchived = archivedProjectsCount + archivedSessionsCount;

    if (sectionTitleEl) {
      sectionTitleEl.textContent = showArchived
        ? `已归档${totalArchived ? ` (${totalArchived})` : ""}`
        : "项目";
    }
    archivedToggleBtn.classList.toggle("is-active", showArchived);
    archivedToggleBtn.setAttribute("aria-pressed", showArchived ? "true" : "false");

    if (showArchived) {
      const fragment = renderArchivedView(state, query);
      commitTreeRender(fragment, renderContext);
      return;
    }

    const groups = buildGroups(state);
    const activeCwd = normalizePath(state.activeCwd);
    const fragment = document.createDocumentFragment();
    let totalRenderedThreads = 0;

    for (const group of groups) {
      const groupMatchesName =
        !query ||
        group.name.toLowerCase().includes(query) ||
        group.cwd.toLowerCase().includes(query);

      const filteredLive = group.liveTabs.filter((tab) => {
        if (!query || groupMatchesName) return true;
        const hay = `${tab.customTitle || ""} ${tab.sessionName || ""} ${tab.titleFallback || ""} ${tab.title || ""}`.toLowerCase();
        return hay.includes(query);
      });

      const filteredHist = group.historySessions.filter((sess) => {
        if (!query || groupMatchesName) return true;
        const hay = `${sess.name || ""} ${sess.firstUserText || ""} ${sess.cwd || ""}`.toLowerCase();
        return hay.includes(query);
      });

      if (query && !filteredLive.length && !filteredHist.length && !groupMatchesName) {
        continue;
      }

      const isCurrentProject = Boolean(group.cwd) && group.cwd === activeCwd;
      const isCollapsed = !query && collapsedProjects.has(group.key);
      const groupMotion = groupMotions.get(group.key);
      const motionType = groupMotion?.type || "";
      const isCollapsing = motionType === "collapse";
      const motionClass =
        motionType === "collapse"
          ? " is-collapsing"
          : motionType === "expand"
            ? " is-expanding"
            : motionType === "history-expand"
              ? " is-expanding is-expanding-history"
              : "";
      const section = document.createElement("div");
      section.className = `codex-project-group${isCurrentProject ? " is-current" : ""}${motionClass}`;
      section.dataset.projectKey = group.key;
      if (motionType) section.dataset.motion = motionType;

      const headWrap = document.createElement("div");
      headWrap.className = "codex-project-head-wrap";

      const headBtn = document.createElement("button");
      headBtn.type = "button";
      headBtn.className = "codex-project-head";
      headBtn.setAttribute("aria-expanded", isCollapsed ? "false" : "true");
      headBtn.title = group.cwd || "未关联目录的会话";
      headBtn.dataset.focusKey = `project-head:${group.key}`;

      const chev = document.createElement("span");
      chev.className = `codex-project-chev${isCollapsed ? "" : " is-open"}`;
      chev.innerHTML = iconSvg("chevronRight", { size: 10 });

      const folderIcon = document.createElement("span");
      folderIcon.className = "codex-project-icon";
      folderIcon.innerHTML = iconSvg(
        isCurrentProject ? "folderOpen" : "folder",
        { size: 13 }
      );

      const label = document.createElement("span");
      label.className = "codex-project-name";
      label.textContent = group.name;

      headBtn.append(chev, folderIcon, label);
      headBtn.addEventListener("click", () => {
        const currentList = section.querySelector(".codex-thread-list");
        const currentHeight = Math.ceil(
          currentList?.getBoundingClientRect().height || 0
        );
        if (collapsedProjects.has(group.key)) {
          collapsedProjects.delete(group.key);
          markGroupMotion(group.key, "expand");
        } else {
          collapsedProjects.add(group.key);
          markGroupMotion(group.key, "collapse", { height: currentHeight });
        }
        saveCollapsedSet(collapsedProjects);
        render(lastRenderState);
      });
      headBtn.addEventListener("contextmenu", (e) => {
        if (!group.cwd) return;
        e.preventDefault();
        e.stopPropagation();
        openProjectMenu(group, { x: e.clientX, y: e.clientY });
      });

      const headActions = document.createElement("div");
      headActions.className = "codex-project-actions";
      if (group.cwd) {
        const addThreadBtn = document.createElement("button");
        addThreadBtn.type = "button";
        addThreadBtn.className = "codex-project-act";
        addThreadBtn.title = `在 ${group.name} 中新建会话`;
        addThreadBtn.setAttribute("aria-label", `在 ${group.name} 中新建会话`);
        addThreadBtn.innerHTML = iconSvg("plus", { size: 11.5 });
        addThreadBtn.dataset.focusKey = `project-add:${group.key}`;
        addThreadBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          onNewThread?.(group.cwd);
        });

        const moreProjBtn = document.createElement("button");
        moreProjBtn.type = "button";
        moreProjBtn.className = "codex-project-act";
        moreProjBtn.title = "工作区操作";
        moreProjBtn.setAttribute("aria-label", `${group.name} 更多操作`);
        moreProjBtn.innerHTML = iconSvg("more", { size: 11.5 });
        moreProjBtn.dataset.focusKey = `project-more:${group.key}`;
        moreProjBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          openProjectMenu(group, { anchorEl: moreProjBtn });
        });

        headActions.append(addThreadBtn, moreProjBtn);
      }

      headWrap.append(headBtn, headActions);
      section.appendChild(headWrap);

      if (!isCollapsed || isCollapsing) {
        const list = document.createElement("div");
        list.className = "codex-thread-list";
        if (motionType === "collapse") {
          list.classList.add("is-collapsing");
          list.dataset.motion = "collapse";
          list.inert = true;
          list.setAttribute("aria-hidden", "true");
        } else if (motionType === "expand") {
          list.classList.add("is-expanding");
          list.dataset.motion = "expand";
        } else if (motionType === "history-expand") {
          list.classList.add("is-expanding", "is-expanding-history");
          list.dataset.motion = "history-expand";
        }

        for (const tab of filteredLive) {
          list.appendChild(renderLiveTabRow(tab, state));
          totalRenderedThreads += 1;
        }

        const isExpandedAll = Boolean(query) || expandedLists.has(group.key);
        const visibleHist = isExpandedAll
          ? filteredHist
          : filteredHist.slice(0, PROJECT_THREAD_LIMIT);

        for (const session of visibleHist) {
          list.appendChild(renderHistorySessionRow(session, state));
          totalRenderedThreads += 1;
        }

        if (!isExpandedAll && filteredHist.length > PROJECT_THREAD_LIMIT) {
          const remaining = filteredHist.length - PROJECT_THREAD_LIMIT;
          const moreBtn = document.createElement("button");
          moreBtn.type = "button";
          moreBtn.className = "codex-more-threads";
          moreBtn.textContent = `展开其余 ${remaining} 个会话`;
          moreBtn.dataset.focusKey = `group-more:${group.key}`;
          moreBtn.addEventListener("click", () => {
            expandedLists.add(group.key);
            const nextSession = filteredHist[PROJECT_THREAD_LIMIT];
            if (nextSession) {
              pendingFocusKey = `session:${historySessionKey(nextSession)}`;
            }
            markGroupMotion(group.key, "history-expand");
            render(lastRenderState);
          });
          list.appendChild(moreBtn);
        }

        if (filteredLive.length === 0 && filteredHist.length === 0) {
          const empty = document.createElement("div");
          empty.className = "codex-project-empty";
          empty.textContent = "暂无历史会话";
          list.appendChild(empty);
        }

        if (motionType === "collapse") {
          section.style.setProperty(
            "--codex-motion-height",
            `${groupMotion?.height || 0}px`
          );
        } else if (motionType === "expand" || motionType === "history-expand") {
          const naturalHeight = Math.ceil(list.scrollHeight || 0);
          if (naturalHeight > 0) {
            section.style.setProperty(
              "--codex-motion-height",
              `${naturalHeight}px`
            );
            list.style.setProperty(
              "--codex-motion-height",
              `${naturalHeight}px`
            );
          }
        }

        section.appendChild(list);
      }

      fragment.appendChild(section);
    }

    if (totalArchived > 0 && !query) {
      const archivedPill = document.createElement("button");
      archivedPill.type = "button";
      archivedPill.className = "codex-archived-pill";
      archivedPill.dataset.focusKey = "archived-pill";
      archivedPill.innerHTML = `${iconSvg("archive", { size: 12 })}<span>已归档 (${totalArchived})</span>`;
      archivedPill.addEventListener("click", () => {
        showArchived = true;
        render(lastRenderState);
      });
      fragment.appendChild(archivedPill);
    }

    if (!fragment.childNodes.length || (query && totalRenderedThreads === 0 && !fragment.childNodes.length)) {
      const empty = document.createElement("div");
      empty.className = "codex-tree-empty";
      if (query) {
        empty.innerHTML = `
          <span class="codex-tree-empty-icon" aria-hidden="true">${iconSvg("search", { size: 19 })}</span>
          <div class="codex-tree-empty-title">没有匹配的会话或项目</div>
          <div class="codex-tree-empty-detail">尝试缩短关键词，或清除当前搜索。</div>
          <button type="button" class="history-empty-clear" data-focus-key="empty-clear">清除搜索</button>
        `;
        empty.querySelector(".history-empty-clear")?.addEventListener("click", () => {
          searchQuery = "";
          searchInput.value = "";
          render(lastRenderState);
          searchInput.focus();
        });
      } else {
        empty.innerHTML = `
          <span class="codex-tree-empty-icon" aria-hidden="true">${iconSvg("folder", { size: 19 })}</span>
          <div class="codex-tree-empty-title">暂无项目或会话</div>
          <div class="codex-tree-empty-detail">点击上方的文件夹加号，添加项目目录并开始新的工作区。</div>
        `;
      }
      commitTreeRender(empty, renderContext);
    } else {
      commitTreeRender(fragment, renderContext);
    }
  }

  searchToggleBtn.addEventListener("click", () => toggleSearch());
  archivedToggleBtn.addEventListener("click", () => {
    showArchived = !showArchived;
    if (lastRenderState) render(lastRenderState);
  });
  addProjectBtn.addEventListener("click", () => onAddProject?.());
  refreshBtn.addEventListener("click", () => onRefreshSessions?.());
  settingsBtn?.addEventListener("click", () => onOpenSettings?.());

  searchInput.addEventListener("input", () => {
    searchQuery = searchInput.value;
    if (lastRenderState) render(lastRenderState);
  });
  searchInput.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || event.isComposing) return;
    event.preventDefault();
    event.stopPropagation();
    toggleSearch(false);
    searchToggleBtn.focus({ preventScroll: true });
  });
  searchClearBtn.addEventListener("click", () => {
    searchQuery = "";
    searchInput.value = "";
    if (lastRenderState) render(lastRenderState);
    searchInput.focus();
  });

  treeEl.addEventListener("keydown", (event) => {
    if (event.metaKey || event.ctrlKey || event.altKey || event.isComposing) return;
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;
    const projectHead = target.closest(".codex-project-head");
    const threadRow = target.closest(".codex-thread-row");
    if (!projectHead && !threadRow && target === treeEl) {
      const items = [
        ...treeEl.querySelectorAll(".codex-project-head, .codex-thread-row"),
      ].filter((el) => !el.closest('[inert], [aria-hidden="true"]'));
      if (!items.length) return;
      if (event.key === "ArrowDown" || event.key === "Home") {
        event.preventDefault();
        items[0].focus({ preventScroll: true });
        items[0].scrollIntoView({ block: "nearest" });
      } else if (event.key === "ArrowUp" || event.key === "End") {
        event.preventDefault();
        const last = items[items.length - 1];
        last.focus({ preventScroll: true });
        last.scrollIntoView({ block: "nearest" });
      }
      return;
    }
    if (!projectHead && !threadRow) return;

    if (event.key === "F2" && threadRow && !threadRow.classList.contains("is-history")) {
      const tabId = threadRow.dataset.tabId;
      const tab = (lastRenderState?.tabs || []).find((item) => item.id === tabId);
      if (tab) {
        event.preventDefault();
        beginInlineRename(tab);
      }
      return;
    }

    if (projectHead) {
      if (event.key === "ArrowLeft" && projectHead.getAttribute("aria-expanded") === "true") {
        event.preventDefault();
        projectHead.click();
        return;
      }
      if (event.key === "ArrowRight" && projectHead.getAttribute("aria-expanded") === "false") {
        event.preventDefault();
        projectHead.click();
        return;
      }
    }

    if (threadRow && event.key === "ArrowLeft") {
      const parentHead = threadRow.closest(".codex-project-group")?.querySelector(".codex-project-head");
      if (parentHead) {
        event.preventDefault();
        parentHead.focus({ preventScroll: true });
      }
      return;
    }

    const items = [
      ...treeEl.querySelectorAll(".codex-project-head, .codex-thread-row"),
    ].filter((el) => !el.closest('[inert], [aria-hidden="true"]'));
    const index = items.indexOf(target);
    if (index < 0) return;
    let next = index;
    if (event.key === "ArrowDown") next = Math.min(items.length - 1, index + 1);
    else if (event.key === "ArrowUp") next = Math.max(0, index - 1);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = items.length - 1;
    else return;
    event.preventDefault();
    items[next]?.focus({ preventScroll: true });
    items[next]?.scrollIntoView({ block: "nearest" });
  });

  function setSettingsActive(active) {
    settingsBtn?.classList.toggle("is-active", Boolean(active));
    settingsBtn?.setAttribute("aria-pressed", active ? "true" : "false");
  }

  return {
    render,
    setSettingsActive,
    focusSearch: () => toggleSearch(true),
    setShowArchived: (next) => {
      showArchived = Boolean(next);
      if (lastRenderState) render(lastRenderState);
    },
  };
}
