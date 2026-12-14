import { iconSvg } from "./icons.js";
import { openAppContextMenu } from "./context-menu.js";

const COLLAPSED_KEY = "mina.collapsedProjects";
const PROJECT_THREAD_LIMIT = 8;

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
 * project-grouped live + historical threads, archive view, right-click menus,
 * and bottom utility footer.
 */
export function createCodexSidebar({
  rootEl,
  onToggleCollapse,
  onNewThread,
  onOpenSkills,
  onOpenFiles,
  onOpenSettings,
  onCycleTheme,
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
  onEnableSessions,
  onStatusClick,
} = {}) {
  if (!rootEl) throw new Error("createCodexSidebar: rootEl is required");

  let searchOpen = false;
  let searchQuery = "";
  let showArchived = false;
  let renameTabId = null;
  let lastRenderState = null;

  const collapsedProjects = loadCollapsedSet();
  const expandedLists = new Set();

  rootEl.innerHTML = `
    <div class="codex-sidebar-inner">
      <header class="codex-sidebar-head" data-tauri-drag-region>
        <div class="codex-sidebar-head-actions">
          <button
            type="button"
            class="codex-head-btn tactile"
            data-sb-collapse
            title="收起侧边栏 (⌘B)"
            aria-label="收起侧边栏"
          >
            ${iconSvg("sidebar", { size: 15 })}
          </button>
          <button
            type="button"
            class="codex-head-btn tactile"
            data-sb-new-top
            title="新建会话 (⌘N)"
            aria-label="新建会话"
          >
            ${iconSvg("compose", { size: 15 })}
          </button>
        </div>
      </header>

      <nav class="codex-nav" aria-label="主导航">
        <button type="button" class="codex-nav-item tactile" data-sb-nav="new">
          <span class="codex-nav-icon">${iconSvg("compose", { size: 14.5 })}</span>
          <span class="codex-nav-label">新建会话</span>
          <kbd class="codex-nav-kbd">⌘N</kbd>
        </button>
        <button type="button" class="codex-nav-item tactile" data-sb-nav="skills">
          <span class="codex-nav-icon">${iconSvg("spark", { size: 14.5 })}</span>
          <span class="codex-nav-label">命令与技能</span>
        </button>
        <button type="button" class="codex-nav-item tactile" data-sb-nav="files">
          <span class="codex-nav-icon">${iconSvg("folderOpen", { size: 14.5 })}</span>
          <span class="codex-nav-label">工作区文件</span>
          <kbd class="codex-nav-kbd">⌘⇧E</kbd>
        </button>
      </nav>

      <div class="codex-section-head">
        <span class="codex-section-title" data-sb-section-title>会话</span>
        <div class="codex-section-actions">
          <button
            type="button"
            class="codex-section-btn tactile"
            data-sb-search-toggle
            title="搜索会话"
            aria-label="搜索会话"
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

      <div class="codex-search-wrap hidden" data-sb-search-wrap>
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

      <div class="codex-projects-scroll sidebar-scroll-mask" data-sb-tree role="tree" aria-label="按项目分组的会话列表"></div>

      <footer class="codex-sidebar-foot">
        <button
          type="button"
          class="codex-engine-btn tactile"
          data-sb-status
          data-state="idle"
          title="检测本地模型服务"
        >
          <span class="codex-engine-dot" aria-hidden="true"></span>
          <span class="codex-engine-label" data-sb-status-text>内置 Pi</span>
        </button>
        <div class="codex-foot-actions">
          <button
            type="button"
            class="codex-foot-btn tactile"
            data-sb-theme
            title="切换外观"
            aria-label="切换外观"
          >
            ${iconSvg("sun", { size: 14 })}
          </button>
          <button
            type="button"
            class="codex-foot-btn tactile"
            data-sb-settings
            title="设置 (⌘,)"
            aria-label="设置"
          >
            ${iconSvg("settings", { size: 14 })}
          </button>
        </div>
      </footer>
    </div>
  `;

  const collapseBtn = rootEl.querySelector("[data-sb-collapse]");
  const newTopBtn = rootEl.querySelector("[data-sb-new-top]");
  const navNewBtn = rootEl.querySelector('[data-sb-nav="new"]');
  const navSkillsBtn = rootEl.querySelector('[data-sb-nav="skills"]');
  const navFilesBtn = rootEl.querySelector('[data-sb-nav="files"]');
  const sectionTitleEl = rootEl.querySelector("[data-sb-section-title]");
  const searchToggleBtn = rootEl.querySelector("[data-sb-search-toggle]");
  const archivedToggleBtn = rootEl.querySelector("[data-sb-archived-toggle]");
  const addProjectBtn = rootEl.querySelector("[data-sb-add-project]");
  const refreshBtn = rootEl.querySelector("[data-sb-refresh]");
  const searchWrap = rootEl.querySelector("[data-sb-search-wrap]");
  const searchInput = rootEl.querySelector("[data-sb-search-input]");
  const searchClearBtn = rootEl.querySelector("[data-sb-search-clear]");
  const treeEl = rootEl.querySelector("[data-sb-tree]");
  const statusBtn = rootEl.querySelector("[data-sb-status]");
  const statusTextEl = rootEl.querySelector("[data-sb-status-text]");
  const themeBtn = rootEl.querySelector("[data-sb-theme]");
  const settingsBtn = rootEl.querySelector("[data-sb-settings]");

  function toggleSearch(force) {
    searchOpen = force === undefined ? !searchOpen : Boolean(force);
    searchWrap.classList.toggle("hidden", !searchOpen);
    searchToggleBtn.classList.toggle("is-active", searchOpen);
    searchToggleBtn.setAttribute("aria-pressed", searchOpen ? "true" : "false");
    if (searchOpen) {
      requestAnimationFrame(() => searchInput.focus());
    } else if (searchQuery) {
      searchQuery = "";
      searchInput.value = "";
      if (lastRenderState) render(lastRenderState);
    }
  }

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
      const tabCwd = normalizePath(tab.cwd) || activeCwd;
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

  function startInlineRename(tab, titleEl, rowEl) {
    if (renameTabId === tab.id) return;
    renameTabId = tab.id;
    rowEl.classList.add("is-renaming");

    const original = titleEl.textContent;
    const input = document.createElement("input");
    input.type = "text";
    input.className = "codex-thread-rename";
    input.value = original;
    input.spellcheck = false;
    input.autocomplete = "off";
    input.maxLength = 120;

    let done = false;
    const finish = (commit) => {
      if (done) return;
      done = true;
      renameTabId = null;
      rowEl.classList.remove("is-renaming");
      const next = input.value.replace(/\s+/g, " ").trim();
      titleEl.textContent = commit && next ? next : original;
      if (input.parentNode) input.replaceWith(titleEl);
      if (commit && next && next !== original) {
        onRenameTab?.(tab.id, next);
      }
    };

    input.addEventListener("click", (e) => e.stopPropagation());
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        e.stopPropagation();
        finish(true);
      } else if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        finish(false);
      }
    });
    input.addEventListener("blur", () => finish(true));

    titleEl.replaceWith(input);
    input.focus();
    input.select();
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

  function openLiveTabMenu(tab, state, titleEl, rowEl, pos) {
    const items = [
      {
        icon: "edit",
        label: "重命名会话",
        run: () => startInlineRename(tab, titleEl, rowEl),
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
    const wrap = document.createElement("div");
    wrap.className = `codex-thread-wrap${isActive ? " is-active" : ""}`;

    const row = document.createElement("button");
    row.type = "button";
    row.className = `codex-thread-row${isActive ? " is-active" : ""}`;
    row.setAttribute("role", "treeitem");
    row.setAttribute("aria-selected", isActive ? "true" : "false");

    const titleText = displayThreadTitle(
      tab.customTitle ||
        tab.sessionName ||
        tab.titleFallback ||
        tab.title ||
        "新会话"
    );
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
      startInlineRename(tab, titleEl, row);
    });
    row.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
      openLiveTabMenu(tab, state, titleEl, row, { x: e.clientX, y: e.clientY });
    });

    const actions = document.createElement("div");
    actions.className = "codex-thread-actions";

    const archiveBtn = document.createElement("button");
    archiveBtn.type = "button";
    archiveBtn.className = "codex-thread-act";
    archiveBtn.title = "归档会话";
    archiveBtn.setAttribute("aria-label", `归档 ${titleText}`);
    archiveBtn.innerHTML = iconSvg("archive", { size: 11 });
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
    moreBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      openLiveTabMenu(tab, state, titleEl, row, { anchorEl: moreBtn });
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
    const wrap = document.createElement("div");
    wrap.className = `codex-thread-wrap${isActive ? " is-active" : ""}`;

    const row = document.createElement("button");
    row.type = "button";
    row.className = `codex-thread-row is-history${isActive ? " is-active" : ""}`;
    row.setAttribute("role", "treeitem");
    row.setAttribute("aria-selected", isActive ? "true" : "false");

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
      <button type="button" class="codex-archived-back" data-sb-archived-back>返回活动列表</button>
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
        restoreBtn.addEventListener("click", () => onUnarchiveProject?.(cwd));

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "codex-thread-act is-danger";
        delBtn.title = "移除工作区并删除会话";
        delBtn.setAttribute("aria-label", `移除 ${baseName(cwd)}`);
        delBtn.innerHTML = iconSvg("trash", { size: 11.5 });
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
        restoreBtn.addEventListener("click", () => onUnarchiveSession?.(sess.path));

        const delBtn = document.createElement("button");
        delBtn.type = "button";
        delBtn.className = "codex-thread-act is-danger";
        delBtn.title = "永久删除会话";
        delBtn.setAttribute("aria-label", "永久删除会话");
        delBtn.innerHTML = iconSvg("trash", { size: 11.5 });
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
      empty.textContent = query ? "没有匹配的已归档项" : "暂无已归档的工作区或会话";
      fragment.appendChild(empty);
    }

    treeEl.replaceChildren(fragment);
  }

  function render(state = {}) {
    lastRenderState = state;
    const query = searchQuery.trim().toLowerCase();
    searchClearBtn.classList.toggle("hidden", !searchQuery);

    const archivedProjectsCount = toSet(state.archivedProjects).size;
    const archivedSessionsCount = toSet(state.archivedSessions).size;
    const totalArchived = archivedProjectsCount + archivedSessionsCount;

    if (sectionTitleEl) {
      sectionTitleEl.textContent = showArchived
        ? `已归档${totalArchived ? ` (${totalArchived})` : ""}`
        : "会话";
    }
    archivedToggleBtn.classList.toggle("is-active", showArchived);
    archivedToggleBtn.setAttribute("aria-pressed", showArchived ? "true" : "false");

    navSkillsBtn.classList.toggle("is-active", state.activePage === "skills");
    navFilesBtn.classList.toggle(
      "is-active",
      state.activePage === "chat" && state.inspectorOpen && state.inspectorTab === "files"
    );
    settingsBtn.classList.toggle("is-active", state.activePage === "settings");

    if (state.theme === "dark") {
      themeBtn.innerHTML = iconSvg("moon", { size: 14 });
      themeBtn.title = "外观：夜间（点击切换）";
    } else if (state.theme === "light") {
      themeBtn.innerHTML = iconSvg("sun", { size: 14 });
      themeBtn.title = "外观：日间（点击切换）";
    } else {
      themeBtn.innerHTML = iconSvg("sliders", { size: 14 });
      themeBtn.title = "外观：跟随系统（点击切换）";
    }

    if (state.piStatus) setEngineStatus(state.piStatus);

    if (showArchived) {
      renderArchivedView(state, query);
      return;
    }

    const groups = buildGroups(state);
    const activeCwd = normalizePath(state.activeCwd);
    const fragment = document.createDocumentFragment();
    if (state.sessionsEnabled === false) {
      const notice = document.createElement("div");
      notice.className = "codex-session-import-notice";
      const text = document.createElement("span");
      text.textContent = "本地 Pi 会话未导入";
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = "导入";
      button.addEventListener("click", () => onEnableSessions?.());
      notice.append(text, button);
      fragment.appendChild(notice);
    }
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
      const section = document.createElement("div");
      section.className = `codex-project-group${isCurrentProject ? " is-current" : ""}`;

      const headWrap = document.createElement("div");
      headWrap.className = "codex-project-head-wrap";

      const headBtn = document.createElement("button");
      headBtn.type = "button";
      headBtn.className = "codex-project-head";
      headBtn.setAttribute("aria-expanded", isCollapsed ? "false" : "true");
      headBtn.title = group.cwd || "未关联目录的会话";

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
        if (collapsedProjects.has(group.key)) collapsedProjects.delete(group.key);
        else collapsedProjects.add(group.key);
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
        moreProjBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          openProjectMenu(group, { anchorEl: moreProjBtn });
        });

        headActions.append(addThreadBtn, moreProjBtn);
      }

      headWrap.append(headBtn, headActions);
      section.appendChild(headWrap);

      if (!isCollapsed) {
        const list = document.createElement("div");
        list.className = "codex-thread-list";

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
          moreBtn.addEventListener("click", () => {
            expandedLists.add(group.key);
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

        section.appendChild(list);
      }

      fragment.appendChild(section);
    }

    if (totalArchived > 0 && !query) {
      const archivedPill = document.createElement("button");
      archivedPill.type = "button";
      archivedPill.className = "codex-archived-pill";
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
      empty.innerHTML = query
        ? `<div>没有匹配的会话或项目</div><button type="button" class="history-empty-clear">清除搜索</button>`
        : `<div>暂无项目或会话</div>`;
      empty.querySelector(".history-empty-clear")?.addEventListener("click", () => {
        searchQuery = "";
        searchInput.value = "";
        render(lastRenderState);
      });
      treeEl.replaceChildren(empty);
    } else {
      treeEl.replaceChildren(fragment);
    }
  }

  function setEngineStatus({ state = "idle", label = "内置 Pi", title = "" } = {}) {
    statusBtn.dataset.state = state;
    statusTextEl.textContent = label || "内置 Pi";
    statusBtn.title = title || label || "检测本地模型服务";
  }

  collapseBtn.addEventListener("click", () => onToggleCollapse?.());
  newTopBtn.addEventListener("click", () => onNewThread?.());
  navNewBtn.addEventListener("click", () => onNewThread?.());
  navSkillsBtn.addEventListener("click", () => onOpenSkills?.());
  navFilesBtn.addEventListener("click", () => onOpenFiles?.());
  searchToggleBtn.addEventListener("click", () => toggleSearch());
  archivedToggleBtn.addEventListener("click", () => {
    showArchived = !showArchived;
    if (lastRenderState) render(lastRenderState);
  });
  addProjectBtn.addEventListener("click", () => onAddProject?.());
  refreshBtn.addEventListener("click", () => onRefreshSessions?.());
  statusBtn.addEventListener("click", () => onStatusClick?.());
  themeBtn.addEventListener("click", () => onCycleTheme?.());
  settingsBtn.addEventListener("click", () => onOpenSettings?.());

  searchInput.addEventListener("input", () => {
    searchQuery = searchInput.value;
    if (lastRenderState) render(lastRenderState);
  });
  searchClearBtn.addEventListener("click", () => {
    searchQuery = "";
    searchInput.value = "";
    if (lastRenderState) render(lastRenderState);
    searchInput.focus();
  });

  return {
    render,
    setEngineStatus,
    focusSearch: () => toggleSearch(true),
    setShowArchived: (next) => {
      showArchived = Boolean(next);
      if (lastRenderState) render(lastRenderState);
    },
  };
}
