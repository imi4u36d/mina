import { iconSvg } from "./icons.js";
import { openAppContextMenu } from "./context-menu.js";

const SHOW_HIDDEN_KEY = "mina.wsShowHidden";
const RECENT_DIRS_KEY = "mina.recentWorkspaces";
const MAX_RECENT = 8;

function loadBool(key, fallback = false) {
  try {
    const raw = localStorage.getItem(key);
    if (raw === "true") return true;
    if (raw === "false") return false;
  } catch (_) {}
  return fallback;
}

function loadRecentDirs() {
  try {
    const raw = localStorage.getItem(RECENT_DIRS_KEY);
    const parsed = JSON.parse(raw || "[]");
    if (Array.isArray(parsed)) {
      return parsed.filter((item) => typeof item === "string" && item.trim().length > 0);
    }
  } catch (_) {}
  return [];
}

function saveRecentDirs(list) {
  try {
    localStorage.setItem(RECENT_DIRS_KEY, JSON.stringify(list));
  } catch (_) {}
}

function baseName(dirPath) {
  if (!dirPath) return "工作目录";
  if (dirPath === "/") return "/";
  const cleaned = dirPath.replace(/\/+$/, "");
  const idx = cleaned.lastIndexOf("/");
  return idx >= 0 ? cleaned.slice(idx + 1) || "/" : cleaned;
}

function compactPath(dirPath) {
  if (!dirPath) return "";
  return dirPath.replace(/^\/Users\/[^/]+/, "~").replace(/^\/home\/[^/]+/, "~");
}

function relativeToRoot(rootDir, entryPath) {
  if (!rootDir || !entryPath) return entryPath || "";
  const normRoot = rootDir.endsWith("/") ? rootDir : `${rootDir}/`;
  if (entryPath.startsWith(normRoot)) {
    return entryPath.slice(normRoot.length);
  }
  return entryPath;
}

function copyTextFallback(text) {
  if (navigator.clipboard?.writeText) {
    return navigator.clipboard.writeText(text).catch(() => {});
  }
  return Promise.resolve();
}

export function createWorkspaceSidebar({
  rootEl,
  invoke,
  onChangeDir,
  onInsertPath,
  onPreviewFile,
  onToast,
} = {}) {
  if (!rootEl) throw new Error("createWorkspaceSidebar: rootEl is required");

  let rootDir = "";
  let rootName = "工作目录";
  let parentDir = null;
  let showHidden = loadBool(SHOW_HIDDEN_KEY, false);
  let filterText = "";
  let recentDirs = loadRecentDirs();
  let loading = false;
  let loadError = "";
  let loadToken = 0;

  const expandedPaths = new Set();
  const childrenCache = new Map(); // path -> WorkspaceEntry[]
  const loadingPaths = new Set();

  rootEl.innerHTML = `
    <div class="ws-header">
      <div class="ws-dir-meta">
        <button type="button" class="ws-dir-btn tactile" data-ws-pick title="点击切换工作目录">
          <span class="ws-dir-icon">${iconSvg("folderOpen", { size: 14 })}</span>
          <span class="ws-dir-text">
            <span class="ws-dir-name" data-ws-name>工作目录</span>
            <span class="ws-dir-path" data-ws-path></span>
          </span>
        </button>
      </div>
      <div class="ws-actions">
        <button type="button" class="icon-btn icon-btn-xs" data-ws-up title="上一级目录" aria-label="上一级目录">
          ${iconSvg("cornerUp", { size: 13 })}
        </button>
        <button type="button" class="icon-btn icon-btn-xs" data-ws-hidden title="显示隐藏文件" aria-label="显示隐藏文件" aria-pressed="false">
          ${iconSvg("eye", { size: 13 })}
        </button>
        <button type="button" class="icon-btn icon-btn-xs" data-ws-refresh title="刷新目录" aria-label="刷新目录">
          ${iconSvg("refresh", { size: 13 })}
        </button>
        <button type="button" class="icon-btn icon-btn-xs" data-ws-open-picker title="选择工作目录" aria-label="选择工作目录">
          ${iconSvg("folder", { size: 13 })}
        </button>
      </div>
    </div>
    <div class="ws-recent hidden" data-ws-recent></div>
    <div class="ws-filter-wrap">
      ${iconSvg("search", { size: 12.5, className: "ws-filter-icon" })}
      <input
        type="text"
        class="ws-filter-input"
        data-ws-filter
        placeholder="筛选文件…"
        autocomplete="off"
        spellcheck="false"
      />
      <button type="button" class="ws-filter-clear hidden" data-ws-filter-clear aria-label="清除筛选">
        ${iconSvg("close", { size: 10.5 })}
      </button>
    </div>
    <div class="ws-tree sidebar-scroll-mask" data-ws-tree role="tree" aria-label="工作目录文件树"></div>
    <div class="ws-foot" data-ws-foot></div>
  `;

  const nameEl = rootEl.querySelector("[data-ws-name]");
  const pathEl = rootEl.querySelector("[data-ws-path]");
  const pickTitleBtn = rootEl.querySelector("[data-ws-pick]");
  const upBtn = rootEl.querySelector("[data-ws-up]");
  const hiddenBtn = rootEl.querySelector("[data-ws-hidden]");
  const refreshBtn = rootEl.querySelector("[data-ws-refresh]");
  const pickBtn = rootEl.querySelector("[data-ws-open-picker]");
  const recentEl = rootEl.querySelector("[data-ws-recent]");
  const filterInput = rootEl.querySelector("[data-ws-filter]");
  const filterClear = rootEl.querySelector("[data-ws-filter-clear]");
  const treeEl = rootEl.querySelector("[data-ws-tree]");
  const footEl = rootEl.querySelector("[data-ws-foot]");

  function rememberDir(dir) {
    if (!dir) return;
    recentDirs = [dir, ...recentDirs.filter((d) => d !== dir)].slice(0, MAX_RECENT);
    saveRecentDirs(recentDirs);
  }

  function renderHeader() {
    nameEl.textContent = rootName || baseName(rootDir);
    pathEl.textContent = compactPath(rootDir);
    pickTitleBtn.title = rootDir ? `${rootDir}（点击切换）` : "点击选择工作目录";
    upBtn.disabled = !parentDir;
    hiddenBtn.classList.toggle("is-active", showHidden);
    hiddenBtn.setAttribute("aria-pressed", showHidden ? "true" : "false");
    hiddenBtn.title = showHidden ? "隐藏点文件" : "显示隐藏文件";

    const others = recentDirs.filter((d) => d && d !== rootDir);
    recentEl.innerHTML = "";
    if (!others.length) {
      recentEl.classList.add("hidden");
    } else {
      recentEl.classList.remove("hidden");
      const label = document.createElement("span");
      label.className = "ws-recent-label";
      label.textContent = "最近";
      recentEl.appendChild(label);

      const list = document.createElement("div");
      list.className = "ws-recent-pills";
      for (const dir of others.slice(0, 4)) {
        const pill = document.createElement("button");
        pill.type = "button";
        pill.className = "ws-recent-pill";
        pill.textContent = baseName(dir);
        pill.title = dir;
        pill.addEventListener("click", () => {
          onChangeDir?.(dir);
        });
        list.appendChild(pill);
      }
      recentEl.appendChild(list);
    }
  }

  function matchesFilter(entry, query) {
    if (!query) return true;
    if (entry.name.toLowerCase().includes(query)) return true;
    if (entry.isDir && expandedPaths.has(entry.path)) {
      const children = childrenCache.get(entry.path) || [];
      return children.some((child) => matchesFilter(child, query));
    }
    return false;
  }

  function appendTreeEntries(fragment, dirPath, depth, query) {
    const entries = childrenCache.get(dirPath) || [];
    for (const entry of entries) {
      if (!matchesFilter(entry, query)) continue;

      const rowWrap = document.createElement("div");
      rowWrap.className = "ws-row-wrap";

      const row = document.createElement("button");
      row.type = "button";
      row.className = `ws-row${entry.isDir ? " is-dir" : " is-file"}`;
      row.style.setProperty("--ws-depth", String(depth));
      row.setAttribute("role", "treeitem");
      const isExpanded = entry.isDir && expandedPaths.has(entry.path);
      if (entry.isDir) {
        row.setAttribute("aria-expanded", isExpanded ? "true" : "false");
      }

      const rel = relativeToRoot(rootDir, entry.path);
      row.title = entry.isDir
        ? `${rel}/`
        : onPreviewFile
          ? `点击预览 ${rel}（双击插入 @路径）`
          : `点击插入 @${rel}`;

      const chev = document.createElement("span");
      chev.className = `ws-chevron${isExpanded ? " is-open" : ""}`;
      chev.innerHTML = entry.isDir ? iconSvg("chevronRight", { size: 10 }) : "";

      const icon = document.createElement("span");
      icon.className = "ws-entry-icon";
      icon.innerHTML = iconSvg(
        entry.isDir ? (isExpanded ? "folderOpen" : "folder") : "file",
        { size: 13 }
      );

      const label = document.createElement("span");
      label.className = "ws-entry-name";
      label.textContent = entry.name;

      row.append(chev, icon, label);

      const actions = document.createElement("span");
      actions.className = "ws-row-actions";
      if (entry.isDir) {
        const useBtn = document.createElement("button");
        useBtn.type = "button";
        useBtn.className = "ws-row-action";
        useBtn.title = `将 ${entry.name} 设为工作目录`;
        useBtn.setAttribute("aria-label", `将 ${entry.name} 设为工作目录`);
        useBtn.textContent = "进入";
        useBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          onChangeDir?.(entry.path);
        });
        actions.appendChild(useBtn);
      } else {
        const atBtn = document.createElement("button");
        atBtn.type = "button";
        atBtn.className = "ws-row-action ws-row-action-icon";
        atBtn.title = `插入 @${rel}`;
        atBtn.setAttribute("aria-label", `插入 @${rel}`);
        atBtn.innerHTML = iconSvg("at", { size: 11 });
        atBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          onInsertPath?.(rel);
        });

        const copyBtn = document.createElement("button");
        copyBtn.type = "button";
        copyBtn.className = "ws-row-action ws-row-action-icon";
        copyBtn.title = `复制路径 ${rel}`;
        copyBtn.setAttribute("aria-label", `复制路径 ${rel}`);
        copyBtn.innerHTML = iconSvg("copy", { size: 11 });
        copyBtn.addEventListener("click", async (e) => {
          e.stopPropagation();
          await copyTextFallback(rel);
          onToast?.(`已复制 ${rel}`, "success", 1600);
        });
        actions.append(atBtn, copyBtn);
      }

      row.addEventListener("click", () => {
        if (entry.isDir) {
          toggleDir(entry.path);
        } else if (onPreviewFile) {
          onPreviewFile(entry, rel);
        } else {
          onInsertPath?.(rel);
        }
      });

      if (!entry.isDir) {
        row.addEventListener("dblclick", () => {
          onInsertPath?.(rel);
        });
      }

      row.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        e.stopPropagation();
        if (entry.isDir) {
          openAppContextMenu({
            x: e.clientX,
            y: e.clientY,
            items: [
              {
                icon: isExpanded ? "chevronDown" : "chevronRight",
                label: isExpanded ? "收起文件夹" : "展开文件夹",
                run: () => toggleDir(entry.path),
              },
              {
                icon: "folderOpen",
                label: "设为当前工作目录",
                run: () => onChangeDir?.(entry.path),
              },
              {
                icon: "copy",
                label: "复制相对路径",
                run: async () => {
                  await copyTextFallback(rel);
                  onToast?.(`已复制 ${rel}`, "success", 1500);
                },
              },
            ],
          });
        } else {
          openAppContextMenu({
            x: e.clientX,
            y: e.clientY,
            items: [
              ...(onPreviewFile
                ? [
                    {
                      icon: "eye",
                      label: "预览文件内容",
                      run: () => onPreviewFile(entry, rel),
                    },
                  ]
                : []),
              {
                icon: "at",
                label: "插入 @文件路径",
                run: () => onInsertPath?.(rel),
              },
              {
                icon: "copy",
                label: "复制相对路径",
                run: async () => {
                  await copyTextFallback(rel);
                  onToast?.(`已复制 ${rel}`, "success", 1500);
                },
              },
            ],
          });
        }
      });

      rowWrap.append(row, actions);
      fragment.appendChild(rowWrap);

      if (isExpanded) {
        if (loadingPaths.has(entry.path)) {
          const loadingRow = document.createElement("div");
          loadingRow.className = "ws-sub-status";
          loadingRow.style.setProperty("--ws-depth", String(depth + 1));
          loadingRow.textContent = "加载中…";
          fragment.appendChild(loadingRow);
        } else {
          const children = childrenCache.get(entry.path);
          if (children && children.length === 0) {
            const emptyRow = document.createElement("div");
            emptyRow.className = "ws-sub-status";
            emptyRow.style.setProperty("--ws-depth", String(depth + 1));
            emptyRow.textContent = "空目录";
            fragment.appendChild(emptyRow);
          } else if (children) {
            appendTreeEntries(fragment, entry.path, depth + 1, query);
          }
        }
      }
    }
  }

  function renderTree() {
    const query = filterText.trim().toLowerCase();
    filterClear.classList.toggle("hidden", !filterText);

    if (!rootDir) {
      treeEl.innerHTML = `<div class="ws-empty"><div class="ws-empty-title">未选择工作目录</div><div class="ws-empty-detail">选择项目后，Agent 读写的文件会显示在这里</div></div>`;
      footEl.textContent = "未选择工作目录";
      footEl.title = "";
      return;
    }

    if (loading && !childrenCache.has(rootDir)) {
      treeEl.innerHTML = `<div class="ws-empty"><div class="ws-empty-title">正在读取目录…</div></div>`;
      footEl.textContent = rootDir || "";
      return;
    }

    if (loadError) {
      treeEl.innerHTML = `
        <div class="ws-empty">
          <div class="ws-empty-title">无法读取目录</div>
          <div class="ws-empty-detail"></div>
          <button type="button" class="btn btn-xs" data-ws-retry>重试</button>
        </div>
      `;
      treeEl.querySelector(".ws-empty-detail").textContent = loadError;
      treeEl.querySelector("[data-ws-retry]")?.addEventListener("click", () => refresh());
      footEl.textContent = rootDir || "";
      return;
    }

    const rootEntries = childrenCache.get(rootDir) || [];
    const fragment = document.createDocumentFragment();
    appendTreeEntries(fragment, rootDir, 0, query);

    if (!fragment.childNodes.length) {
      const empty = document.createElement("div");
      empty.className = "ws-empty";
      empty.innerHTML = query
        ? `<div class="ws-empty-title">没有匹配的文件</div><button type="button" class="history-empty-clear">清除筛选</button>`
        : `<div class="ws-empty-title">目录为空</div><div class="ws-empty-detail">Agent 在此目录下读写的文件会显示在这里</div>`;
      empty.querySelector(".history-empty-clear")?.addEventListener("click", () => {
        filterText = "";
        filterInput.value = "";
        renderTree();
      });
      treeEl.replaceChildren(empty);
    } else {
      treeEl.replaceChildren(fragment);
    }

    const countText = rootEntries.length ? `${rootEntries.length} 项` : "空目录";
    footEl.textContent = rootDir ? `${countText} · 点击文件插入 @路径` : "未选择工作目录";
    footEl.title = rootDir || "";
  }

  async function loadDir(dirPath) {
    const listing = await invoke("workspace_list_dir", {
      path: dirPath,
      showHidden,
    });
    return listing;
  }

  async function toggleDir(dirPath) {
    if (expandedPaths.has(dirPath)) {
      expandedPaths.delete(dirPath);
      renderTree();
      return;
    }
    expandedPaths.add(dirPath);
    if (!childrenCache.has(dirPath)) {
      loadingPaths.add(dirPath);
      renderTree();
      try {
        const listing = await loadDir(dirPath);
        childrenCache.set(dirPath, listing.entries || []);
      } catch (err) {
        expandedPaths.delete(dirPath);
        onToast?.(`读取目录失败：${err?.message || err}`, "error");
      } finally {
        loadingPaths.delete(dirPath);
      }
    }
    renderTree();
  }

  async function refresh() {
    if (!rootDir) return;
    const token = ++loadToken;
    loading = true;
    loadError = "";
    renderHeader();
    renderTree();
    try {
      const listing = await loadDir(rootDir);
      if (token !== loadToken) return;
      rootDir = listing.path || rootDir;
      rootName = listing.name || baseName(rootDir);
      parentDir = listing.parent || null;
      childrenCache.set(rootDir, listing.entries || []);

      const openDirs = [...expandedPaths].filter((p) => p !== rootDir);
      await Promise.all(
        openDirs.map(async (subPath) => {
          try {
            const sub = await loadDir(subPath);
            if (token === loadToken) {
              childrenCache.set(subPath, sub.entries || []);
            }
          } catch (_) {
            expandedPaths.delete(subPath);
            childrenCache.delete(subPath);
          }
        })
      );
    } catch (err) {
      if (token !== loadToken) return;
      loadError = typeof err === "string" ? err : err?.message || String(err);
    } finally {
      if (token === loadToken) {
        loading = false;
        renderHeader();
        renderTree();
      }
    }
  }

  async function setRootDir(dir, { remember = true } = {}) {
    const target = String(dir || "").trim();
    if (!target) {
      loadToken++;
      rootDir = "";
      rootName = "工作目录";
      parentDir = null;
      loading = false;
      loadError = "";
      expandedPaths.clear();
      childrenCache.clear();
      renderHeader();
      renderTree();
      return;
    }
    if (target !== rootDir) {
      expandedPaths.clear();
      childrenCache.clear();
    }
    rootDir = target;
    rootName = baseName(target);
    if (remember) rememberDir(target);
    await refresh();
  }

  async function openFolderPicker() {
    try {
      const picked = await invoke("workspace_pick_folder", {
        initialDir: rootDir || null,
      });
      if (picked) {
        onChangeDir?.(picked);
      }
    } catch (err) {
      onToast?.(`打开文件夹选择器失败：${err?.message || err}`, "error");
    }
  }

  pickTitleBtn.addEventListener("click", openFolderPicker);
  pickBtn.addEventListener("click", openFolderPicker);
  upBtn.addEventListener("click", () => {
    if (parentDir) onChangeDir?.(parentDir);
  });
  hiddenBtn.addEventListener("click", () => {
    showHidden = !showHidden;
    try {
      localStorage.setItem(SHOW_HIDDEN_KEY, String(showHidden));
    } catch (_) {}
    childrenCache.clear();
    refresh();
  });
  refreshBtn.addEventListener("click", () => {
    childrenCache.clear();
    refresh();
  });
  filterInput.addEventListener("input", () => {
    filterText = filterInput.value;
    renderTree();
  });
  filterClear.addEventListener("click", () => {
    filterText = "";
    filterInput.value = "";
    renderTree();
    filterInput.focus();
  });

  function forgetRecentDir(dir) {
    if (!dir) return;
    recentDirs = recentDirs.filter((d) => d !== dir);
    saveRecentDirs(recentDirs);
    renderHeader();
  }

  renderHeader();
  renderTree();

  return {
    setRootDir,
    refresh,
    openFolderPicker,
    forgetRecentDir,
    getRootDir: () => rootDir,
  };
}
