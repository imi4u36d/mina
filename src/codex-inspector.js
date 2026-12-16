import { iconSvg } from "./icons.js";
import { renderUnifiedDiff } from "./pi-diff.js";
import { createWorkspaceSidebar } from "./workspace-sidebar.js";
import { openAppContextMenu } from "./context-menu.js";

let inspectorSeq = 0;

function copyTextFallback(text) {
  if (navigator.clipboard?.writeText) {
    return navigator.clipboard.writeText(text).catch(() => {});
  }
  return Promise.resolve();
}

function statusMeta(status) {
  switch (status) {
    case "A":
      return { label: "新增", cls: "is-add" };
    case "D":
      return { label: "删除", cls: "is-del" };
    case "R":
      return { label: "重命名", cls: "is-mod" };
    case "?":
      return { label: "未跟踪", cls: "is-untracked" };
    default:
      return { label: "修改", cls: "is-mod" };
  }
}

/**
 * Create the collapsible right Codex inspector with 3 tabs:
 * 1. 变更 (Git diff & changed files)
 * 2. 文件 (Workspace tree + inline file preview)
 * 3. 会话 (Pi session stats, context meter, fork/clone/compact/export)
 */
export function createCodexInspector({
  rootEl,
  invoke,
  sessionPanelEl,
  checksPanelEl,
  checkpointsPanelEl,
  onChecksOpen,
  onCheckpointsOpen,
  onClose,
  onTabChange,
  onInsertPath,
  onAskReviewChanges,
  onCommit,
  onBranchClick,
  onChangeDir,
  onToast,
  onGitSummaryUpdate,
} = {}) {
  if (!rootEl) throw new Error("createCodexInspector: rootEl is required");

  const uid = `codex-inspector-${++inspectorSeq}`;
  let activeTab = "diff"; // "diff" | "files" | "checks" | "checkpoints" | "session"
  let currentDir = "";
  let gitSummary = {
    isRepo: false,
    root: null,
    branch: null,
    totalAdditions: 0,
    totalDeletions: 0,
    files: [],
  };
  let gitLoading = false;
  let gitError = "";
  let gitToken = 0;
  let selectedDiffFile = null;
  let diffToken = 0;

  let previewFile = null; // { rel, data, loading, error }
  let previewToken = 0;
  let previewHideTimer = 0;
  let previewMotionToken = 0;
  const panelEnterTimers = new Map();
  rootEl.dataset.activeTab = activeTab;

  rootEl.innerHTML = `
    <div class="codex-inspector-inner">
      <header class="inspector-head">
        <div class="inspector-tabs" role="tablist" aria-label="检查器视图" aria-orientation="horizontal">
          <button type="button" id="${uid}-tab-diff" class="inspector-tab is-active" role="tab" aria-selected="true" aria-controls="${uid}-panel-diff" tabindex="0" data-insp-tab="diff" title="代码变更" aria-label="代码变更">
            ${iconSvg("gitDiff", { size: 12.5 })}
            <span class="inspector-badge num hidden" data-insp-diff-count>0</span>
          </button>
          <button type="button" id="${uid}-tab-files" class="inspector-tab" role="tab" aria-selected="false" aria-controls="${uid}-panel-files" tabindex="-1" data-insp-tab="files" title="浏览文件" aria-label="浏览文件">
            ${iconSvg("folder", { size: 12.5 })}
          </button>
          <button type="button" id="${uid}-tab-checks" class="inspector-tab" role="tab" aria-selected="false" aria-controls="${uid}-panel-checks" tabindex="-1" data-insp-tab="checks" title="验证检查" aria-label="验证检查">
            ${iconSvg("check", { size: 12.5 })}
          </button>
          <button type="button" id="${uid}-tab-checkpoints" class="inspector-tab" role="tab" aria-selected="false" aria-controls="${uid}-panel-checkpoints" tabindex="-1" data-insp-tab="checkpoints" title="检查点与回滚" aria-label="检查点与回滚">
            ${iconSvg("restore", { size: 12.5 })}
          </button>
          <button type="button" id="${uid}-tab-session" class="inspector-tab" role="tab" aria-selected="false" aria-controls="${uid}-panel-session" tabindex="-1" data-insp-tab="session" title="会话统计" aria-label="会话统计">
            ${iconSvg("sliders", { size: 12.5 })}
          </button>
        </div>
        <button type="button" class="icon-btn icon-btn-xs" data-insp-close title="收起检查器 (⌘\\)" aria-label="收起检查器">
          ${iconSvg("close", { size: 13 })}
        </button>
      </header>

      <!-- Diff Panel -->
      <section class="inspector-panel" id="${uid}-panel-diff" aria-labelledby="${uid}-tab-diff" data-insp-panel="diff" data-active="true" role="tabpanel" tabindex="0">
        <div class="diff-toolbar">
          <div class="diff-branch-meta">
            <button type="button" class="diff-branch-chip hidden" data-diff-branch title="切换分支">
              ${iconSvg("gitBranch", { size: 11.5 })}
              <span data-diff-branch-name></span>
            </button>
            <span class="diff-totals num" data-diff-totals></span>
          </div>
          <div class="diff-toolbar-actions">
            <button type="button" class="btn btn-xs hidden" data-diff-review title="让 Agent 审查当前代码变更">
              审查变更
            </button>
            <button type="button" class="btn btn-xs btn-primary hidden" data-diff-commit title="选择文件并提交">
              提交…
            </button>
            <button type="button" class="icon-btn icon-btn-xs" data-diff-refresh title="刷新 Git 变更" aria-label="刷新 Git 变更">
              ${iconSvg("refresh", { size: 13 })}
            </button>
          </div>
        </div>
        <div class="diff-content sidebar-scroll-mask" data-diff-content tabindex="-1"></div>
      </section>

      <!-- Files Panel -->
      <section class="inspector-panel hidden" id="${uid}-panel-files" aria-labelledby="${uid}-tab-files" data-insp-panel="files" data-active="false" role="tabpanel" tabindex="0">
        <div class="inspector-files-split">
          <div class="inspector-files-tree" data-insp-files-tree></div>
          <div class="file-preview-pane hidden" data-file-preview data-preview-state="closed" aria-hidden="true">
            <div class="file-preview-head">
              <div class="file-preview-meta">
                <span class="file-preview-name" data-preview-name></span>
                <span class="file-preview-lines num" data-preview-lines></span>
              </div>
              <div class="file-preview-actions">
                <button type="button" class="btn btn-xs" data-preview-insert title="插入 @文件路径 到输入框">@引用</button>
                <button type="button" class="icon-btn icon-btn-xs" data-preview-copy title="复制文件内容" aria-label="复制文件内容">
                  ${iconSvg("copy", { size: 12 })}
                </button>
                <button type="button" class="icon-btn icon-btn-xs" data-preview-close title="关闭预览" aria-label="关闭预览">
                  ${iconSvg("close", { size: 12 })}
                </button>
              </div>
            </div>
            <div class="file-preview-body" data-preview-body></div>
          </div>
        </div>
      </section>

      <!-- Checks Panel -->
      <section class="inspector-panel hidden" id="${uid}-panel-checks" aria-labelledby="${uid}-tab-checks" data-insp-panel="checks" data-active="false" role="tabpanel" tabindex="0">
        <div class="inspector-checks-host sidebar-scroll-mask" data-insp-checks-host></div>
      </section>

      <!-- Checkpoints Panel -->
      <section class="inspector-panel hidden" id="${uid}-panel-checkpoints" aria-labelledby="${uid}-tab-checkpoints" data-insp-panel="checkpoints" data-active="false" role="tabpanel" tabindex="0">
        <div class="inspector-checkpoints-host sidebar-scroll-mask" data-insp-checkpoints-host></div>
      </section>

      <!-- Session Panel -->
      <section class="inspector-panel hidden" id="${uid}-panel-session" aria-labelledby="${uid}-tab-session" data-insp-panel="session" data-active="false" role="tabpanel" tabindex="0">
        <div class="inspector-session-scroll sidebar-scroll-mask" data-insp-session-host></div>
      </section>
    </div>
  `;

  const tabBtns = [...rootEl.querySelectorAll("[data-insp-tab]")];
  const panels = [...rootEl.querySelectorAll("[data-insp-panel]")];
  const tabList = rootEl.querySelector(".inspector-tabs");
  const closeBtn = rootEl.querySelector("[data-insp-close]");
  const diffCountEl = rootEl.querySelector("[data-insp-diff-count]");
  const diffBranchChip = rootEl.querySelector("[data-diff-branch]");
  const diffBranchName = rootEl.querySelector("[data-diff-branch-name]");
  const diffTotalsEl = rootEl.querySelector("[data-diff-totals]");
  const diffReviewBtn = rootEl.querySelector("[data-diff-review]");
  const diffCommitBtn = rootEl.querySelector("[data-diff-commit]");
  const diffRefreshBtn = rootEl.querySelector("[data-diff-refresh]");
  const diffContentEl = rootEl.querySelector("[data-diff-content]");

  const filesTreeHost = rootEl.querySelector("[data-insp-files-tree]");
  const previewPane = rootEl.querySelector("[data-file-preview]");
  const previewNameEl = rootEl.querySelector("[data-preview-name]");
  const previewLinesEl = rootEl.querySelector("[data-preview-lines]");
  const previewInsertBtn = rootEl.querySelector("[data-preview-insert]");
  const previewCopyBtn = rootEl.querySelector("[data-preview-copy]");
  const previewCloseBtn = rootEl.querySelector("[data-preview-close]");
  const previewBodyEl = rootEl.querySelector("[data-preview-body]");

  const sessionHost = rootEl.querySelector("[data-insp-session-host]");
  if (sessionPanelEl) {
    sessionPanelEl.classList.remove("hidden");
    sessionHost.appendChild(sessionPanelEl);
  }
  const checksHost = rootEl.querySelector("[data-insp-checks-host]");
  if (checksPanelEl) {
    checksPanelEl.classList.remove("hidden");
    checksHost.appendChild(checksPanelEl);
  }
  const checkpointsHost = rootEl.querySelector("[data-insp-checkpoints-host]");
  if (checkpointsPanelEl) {
    checkpointsPanelEl.classList.remove("hidden");
    checkpointsHost.appendChild(checkpointsPanelEl);
  }

  const workspaceTree = createWorkspaceSidebar({
    rootEl: filesTreeHost,
    invoke,
    onChangeDir: (dir) => onChangeDir?.(dir),
    onInsertPath: (rel) => onInsertPath?.(rel),
    onPreviewFile: (entry, rel) => openFilePreview(entry, rel),
    onToast,
  });

  function playPanelEnter(panel) {
    const previousTimer = panelEnterTimers.get(panel);
    if (previousTimer) window.clearTimeout(previousTimer);
    panel.classList.remove("animate-page-enter");
    void panel.offsetWidth;
    panel.classList.add("animate-page-enter");
    const timer = window.setTimeout(() => {
      panel.classList.remove("animate-page-enter");
      panelEnterTimers.delete(panel);
    }, 280);
    panelEnterTimers.set(panel, timer);
  }

  function setTab(nextTab, { focusTab = false, animate = true } = {}) {
    const normalized = ["files", "checks", "checkpoints", "session"].includes(nextTab)
      ? nextTab
      : "diff";
    const changed = normalized !== activeTab;
    activeTab = normalized;
    rootEl.dataset.activeTab = normalized;
    for (const btn of tabBtns) {
      const active = btn.dataset.inspTab === normalized;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-selected", active ? "true" : "false");
      btn.tabIndex = active ? 0 : -1;
    }
    for (const panel of panels) {
      const active = panel.dataset.inspPanel === normalized;
      panel.classList.toggle("hidden", !active);
      panel.dataset.active = active ? "true" : "false";
      if (active && changed && animate) playPanelEnter(panel);
    }
    if (focusTab) tabBtns.find((btn) => btn.dataset.inspTab === normalized)?.focus({ preventScroll: true });
    if (normalized === "checks") onChecksOpen?.();
    if (normalized === "checkpoints") onCheckpointsOpen?.();
    onTabChange?.(normalized);
  }

  function handleTabKeydown(event) {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const current = event.target.closest?.("[data-insp-tab]");
    if (!current) return;
    const currentIndex = tabBtns.indexOf(current);
    if (currentIndex < 0) return;
    let nextIndex = currentIndex;
    if (event.key === "ArrowLeft") nextIndex = (currentIndex - 1 + tabBtns.length) % tabBtns.length;
    else if (event.key === "ArrowRight") nextIndex = (currentIndex + 1) % tabBtns.length;
    else if (event.key === "Home") nextIndex = 0;
    else if (event.key === "End") nextIndex = tabBtns.length - 1;
    else return;
    event.preventDefault();
    event.stopPropagation();
    setTab(tabBtns[nextIndex].dataset.inspTab, { focusTab: true });
  }

  function fileFocusKey(action, filePath) {
    return `${action}:${filePath}`;
  }

  function renderDiffViewer(container, filePath, diffText) {
    const block = renderUnifiedDiff(filePath, diffText);
    if (block) {
      container.replaceChildren(block);
    } else {
      const note = document.createElement("div");
      note.className = "diff-inline-note";
      note.textContent = "该文件没有可显示的文本差异。";
      container.replaceChildren(note);
    }
  }

  async function loadFileDiff(filePath, viewerEl) {
    const token = ++diffToken;
    viewerEl.innerHTML = '<div class="diff-inline-note">正在加载 Diff…</div>';
    try {
      const text = await invoke("workspace_git_diff", {
        path: currentDir,
        file: filePath,
      });
      if (token !== diffToken) return;
      renderDiffViewer(viewerEl, filePath, text);
    } catch (err) {
      if (token !== diffToken) return;
      const errEl = document.createElement("div");
      errEl.className = "diff-inline-note is-error";
      errEl.textContent = `加载 Diff 失败：${err?.message || err}`;
      viewerEl.replaceChildren(errEl);
    }
  }

  function renderDiffPanel({ focusKey = "" } = {}) {
    const activeBefore = document.activeElement;
    const hadFocusInDiff = Boolean(activeBefore && diffContentEl.contains(activeBefore));
    const previousScrollTop = diffContentEl.scrollTop;
    const focusToRestore =
      focusKey ||
      (hadFocusInDiff && activeBefore instanceof HTMLElement
        ? activeBefore.dataset.focusKey || ""
        : "");

    const finishRender = () => {
      diffContentEl.scrollTop = previousScrollTop;
      if (focusToRestore) {
        const target = [...diffContentEl.querySelectorAll("[data-focus-key]")].find(
          (el) => el.dataset.focusKey === focusToRestore
        );
        if (target) {
          target.focus({ preventScroll: true });
          return;
        }
      }
      if (hadFocusInDiff) diffContentEl.focus({ preventScroll: true });
    };

    const count = gitSummary.files?.length || 0;
    diffCountEl.textContent = String(count);
    diffCountEl.classList.toggle("hidden", count === 0);

    if (gitSummary.isRepo && gitSummary.branch) {
      diffBranchChip.classList.remove("hidden");
      diffBranchName.textContent = gitSummary.branch;
    } else {
      diffBranchChip.classList.add("hidden");
    }

    diffTotalsEl.innerHTML = "";
    if (gitSummary.isRepo && (gitSummary.totalAdditions > 0 || gitSummary.totalDeletions > 0)) {
      const addSpan = document.createElement("span");
      addSpan.className = "diff-stat-add";
      addSpan.textContent = `+${gitSummary.totalAdditions}`;
      const delSpan = document.createElement("span");
      delSpan.className = "diff-stat-del";
      delSpan.textContent = `-${gitSummary.totalDeletions}`;
      diffTotalsEl.append(addSpan, delSpan);
    }

    diffReviewBtn.classList.toggle("hidden", !gitSummary.isRepo || count === 0);
    diffCommitBtn?.classList.toggle("hidden", !gitSummary.isRepo || count === 0);

    if (gitLoading && !gitSummary.files.length) {
      diffContentEl.innerHTML = `<div class="inspector-empty"><div class="inspector-empty-title">正在检查 Git 状态…</div></div>`;
      finishRender();
      return;
    }

    if (gitError) {
      diffContentEl.innerHTML = `
        <div class="inspector-empty">
          <div class="inspector-empty-title">无法获取 Git 变更</div>
          <div class="inspector-empty-detail"></div>
          <button type="button" class="btn btn-xs" data-diff-retry data-focus-key="retry">重试</button>
        </div>
      `;
      diffContentEl.querySelector(".inspector-empty-detail").textContent = gitError;
      diffContentEl.querySelector("[data-diff-retry]")?.addEventListener("click", () => refreshGit());
      finishRender();
      return;
    }

    if (!gitSummary.isRepo) {
      diffContentEl.innerHTML = `
        <div class="inspector-empty">
          <div class="inspector-empty-icon">${iconSvg("gitBranch", { size: 20 })}</div>
          <div class="inspector-empty-title">当前目录不是 Git 仓库</div>
          <div class="inspector-empty-detail">切换到 Git 项目后，这里会实时显示文件变更与 Diff。</div>
        </div>
      `;
      finishRender();
      return;
    }

    if (!count) {
      diffContentEl.innerHTML = `
        <div class="inspector-empty">
          <div class="inspector-empty-icon">${iconSvg("check", { size: 20 })}</div>
          <div class="inspector-empty-title">工作区干净</div>
          <div class="inspector-empty-detail">当前分支 ${gitSummary.branch || ""} 没有未提交的文件修改。</div>
        </div>
      `;
      finishRender();
      return;
    }

    const list = document.createElement("div");
    list.className = "diff-file-list";

    for (const file of gitSummary.files) {
      const meta = statusMeta(file.status);
      const isSelected = selectedDiffFile === file.path;

      const item = document.createElement("div");
      item.className = `diff-file-item${isSelected ? " is-open" : ""}`;

      const row = document.createElement("div");
      row.className = "diff-file-row";

      const mainBtn = document.createElement("button");
      mainBtn.type = "button";
      mainBtn.className = "diff-file-btn";
      mainBtn.title = file.path;
      mainBtn.setAttribute("aria-expanded", isSelected ? "true" : "false");
      mainBtn.dataset.focusKey = fileFocusKey("toggle", file.path);

      const chev = document.createElement("span");
      chev.className = `diff-file-chev${isSelected ? " is-open" : ""}`;
      chev.innerHTML = iconSvg("chevronRight", { size: 10 });

      const badge = document.createElement("span");
      badge.className = `diff-status-badge ${meta.cls}`;
      badge.textContent = file.status;
      badge.title = meta.label;

      const nameEl = document.createElement("span");
      nameEl.className = "diff-file-path";
      nameEl.textContent = file.path;

      const counts = document.createElement("span");
      counts.className = "diff-file-counts num";
      if (file.additions > 0) {
        const a = document.createElement("span");
        a.className = "diff-stat-add";
        a.textContent = `+${file.additions}`;
        counts.appendChild(a);
      }
      if (file.deletions > 0) {
        const d = document.createElement("span");
        d.className = "diff-stat-del";
        d.textContent = `-${file.deletions}`;
        counts.appendChild(d);
      }

      mainBtn.append(chev, badge, nameEl, counts);

      const quickAt = document.createElement("button");
      quickAt.type = "button";
      quickAt.className = "diff-file-act";
      quickAt.title = `插入 @${file.path}`;
      quickAt.setAttribute("aria-label", `插入 @${file.path}`);
      quickAt.dataset.focusKey = fileFocusKey("at", file.path);
      quickAt.innerHTML = iconSvg("at", { size: 11 });
      quickAt.addEventListener("click", (e) => {
        e.stopPropagation();
        onInsertPath?.(file.path);
      });

      const quickCopy = document.createElement("button");
      quickCopy.type = "button";
      quickCopy.className = "diff-file-act";
      quickCopy.title = `复制路径 ${file.path}`;
      quickCopy.setAttribute("aria-label", `复制路径 ${file.path}`);
      quickCopy.dataset.focusKey = fileFocusKey("copy", file.path);
      quickCopy.innerHTML = iconSvg("copy", { size: 11 });
      quickCopy.addEventListener("click", async (e) => {
        e.stopPropagation();
        await copyTextFallback(file.path);
        onToast?.(`已复制 ${file.path}`, "success", 1500);
      });

      row.append(mainBtn, quickAt, quickCopy);
      item.appendChild(row);

      const viewer = document.createElement("div");
      viewer.className = `diff-inline-viewer${isSelected ? "" : " hidden"}`;
      item.appendChild(viewer);

      mainBtn.addEventListener("click", () => {
        const nextFocusKey = mainBtn.dataset.focusKey;
        if (selectedDiffFile === file.path) {
          selectedDiffFile = null;
          renderDiffPanel({ focusKey: nextFocusKey });
        } else {
          selectedDiffFile = file.path;
          renderDiffPanel({ focusKey: nextFocusKey });
        }
      });

      row.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        e.stopPropagation();
        openAppContextMenu({
          x: e.clientX,
          y: e.clientY,
          items: [
            {
              icon: isSelected ? "chevronDown" : "chevronRight",
              label: isSelected ? "收起差异" : "查看差异",
              run: () => {
                selectedDiffFile = isSelected ? null : file.path;
                renderDiffPanel({ focusKey: fileFocusKey("toggle", file.path) });
              },
            },
            {
              icon: "at",
              label: "插入 @文件路径",
              run: () => onInsertPath?.(file.path),
            },
            {
              icon: "copy",
              label: "复制文件路径",
              run: async () => {
                await copyTextFallback(file.path);
                onToast?.(`已复制 ${file.path}`, "success", 1500);
              },
            },
          ],
        });
      });

      if (isSelected) {
        loadFileDiff(file.path, viewer);
      }

      list.appendChild(item);
    }

    diffContentEl.replaceChildren(list);
    finishRender();
  }

  async function refreshGit({ silent = true } = {}) {
    if (!currentDir) return gitSummary;
    const token = ++gitToken;
    gitLoading = true;
    gitError = "";
    renderDiffPanel();
    try {
      const res = await invoke("workspace_git_summary", { path: currentDir });
      if (token !== gitToken) return gitSummary;
      gitSummary = res || {
        isRepo: false,
        root: null,
        branch: null,
        totalAdditions: 0,
        totalDeletions: 0,
        files: [],
      };
      if (
        selectedDiffFile &&
        !gitSummary.files.some((f) => f.path === selectedDiffFile)
      ) {
        selectedDiffFile = null;
      }
      if (!selectedDiffFile && gitSummary.files.length === 1) {
        selectedDiffFile = gitSummary.files[0].path;
      }
      onGitSummaryUpdate?.(gitSummary);
    } catch (err) {
      if (token !== gitToken) return gitSummary;
      gitError = typeof err === "string" ? err : err?.message || String(err);
      if (!silent) onToast?.(`刷新 Git 状态失败：${gitError}`, "error");
    } finally {
      if (token === gitToken) {
        gitLoading = false;
        renderDiffPanel();
      }
    }
    return gitSummary;
  }

  function setPreviewPaneState(state) {
    previewPane.dataset.previewState = state;
    previewPane.classList.toggle("is-opening", state === "opening");
    previewPane.classList.toggle("is-open", state === "open");
    previewPane.classList.toggle("is-closing", state === "closing");
    previewPane.classList.toggle("hidden", state === "closed");
    previewPane.setAttribute("aria-hidden", state === "closed" ? "true" : "false");
    previewPane.inert = state === "closing" || state === "closed";
  }

  function openPreviewPane() {
    window.clearTimeout(previewHideTimer);
    previewHideTimer = 0;
    const current = previewPane.dataset.previewState || "closed";
    if (current === "opening" || current === "open") return;
    previewMotionToken++;
    setPreviewPaneState("open");
  }

  function closePreviewPane() {
    window.clearTimeout(previewHideTimer);
    previewHideTimer = 0;
    const current = previewPane.dataset.previewState || "closed";
    if (current === "closed") return;
    const token = ++previewMotionToken;
    setPreviewPaneState("closing");
    previewHideTimer = window.setTimeout(() => {
      if (token !== previewMotionToken) return;
      previewHideTimer = 0;
      setPreviewPaneState("closed");
    }, 180);
  }

  function renderFilePreview() {
    if (!previewFile) {
      closePreviewPane();
      return;
    }
    openPreviewPane();
    previewNameEl.textContent = previewFile.rel;
    previewNameEl.title = previewFile.rel;

    if (previewFile.loading) {
      previewLinesEl.textContent = "";
      previewBodyEl.innerHTML = `<div class="diff-inline-note">正在读取文件…</div>`;
      return;
    }
    if (previewFile.error) {
      previewLinesEl.textContent = "";
      previewBodyEl.innerHTML = `<div class="diff-inline-note is-error"></div>`;
      previewBodyEl.querySelector(".diff-inline-note").textContent = previewFile.error;
      return;
    }

    const data = previewFile.data;
    if (!data) return;
    if (data.binary) {
      previewLinesEl.textContent = "二进制";
      previewBodyEl.innerHTML = `<div class="diff-inline-note">二进制文件（${data.size} 字节），暂不支持文本预览。</div>`;
      return;
    }

    previewLinesEl.textContent = data.truncated
      ? `${data.lineCount}+ 行 (已截断)`
      : `${data.lineCount} 行`;

    const codeWrap = document.createElement("div");
    codeWrap.className = "file-preview-lines-wrap";
    const lines = String(data.content || "").split("\n");
    const maxShown = Math.min(lines.length, 600);
    for (let i = 0; i < maxShown; i += 1) {
      const row = document.createElement("div");
      row.className = "diff-line diff-context";
      const num = document.createElement("span");
      num.className = "diff-line-num";
      num.textContent = String(i + 1);
      const code = document.createElement("span");
      code.className = "diff-code";
      code.textContent = lines[i];
      row.append(num, code);
      codeWrap.appendChild(row);
    }
    if (lines.length > maxShown || data.truncated) {
      const note = document.createElement("div");
      note.className = "diff-more";
      note.textContent = "… 仅预览前 128 KB / 600 行内容";
      codeWrap.appendChild(note);
    }
    previewBodyEl.replaceChildren(codeWrap);
  }

  async function openFile(rel, line = 0) {
    setTab("files");
    await openFilePreview({ name: String(rel).split("/").pop() || rel }, rel);
    previewFile.line = Number(line) || 0;
    if (previewFile.line > 0) {
      requestAnimationFrame(() => {
        const target = previewBodyEl.querySelector(
          `.file-preview-lines-wrap .diff-line:nth-child(${previewFile.line})`
        );
        if (target) {
          target.classList.add("is-line-target");
          target.scrollIntoView({ block: "center" });
        }
      });
    }
  }

  async function openFilePreview(entry, rel) {
    const token = ++previewToken;
    previewFile = { rel: rel || entry.name, loading: true, data: null, error: "", line: 0 };
    renderFilePreview();
    try {
      const data = await invoke("workspace_read_file", {
        root: currentDir,
        path: entry.path,
      });
      if (token !== previewToken) return;
      previewFile = { rel: rel || data.path, loading: false, data, error: "" };
    } catch (err) {
      if (token !== previewToken) return;
      previewFile = {
        rel: rel || entry.name,
        loading: false,
        data: null,
        error: typeof err === "string" ? err : err?.message || String(err),
      };
    }
    renderFilePreview();
  }

  async function setRootDir(dir, { remember = true } = {}) {
    const next = String(dir || "").trim();
    if (!next) {
      currentDir = "";
      selectedDiffFile = null;
      previewToken++;
      previewFile = null;
      gitLoading = false;
      gitError = "";
      gitSummary = {
        isRepo: false,
        root: null,
        branch: null,
        totalAdditions: 0,
        totalDeletions: 0,
        files: [],
      };
      renderFilePreview();
      renderDiffPanel();
      await workspaceTree.setRootDir("", { remember: false }).catch(() => {});
      return;
    }
    if (next !== currentDir) {
      selectedDiffFile = null;
      previewToken++;
      previewFile = null;
      renderFilePreview();
    }
    currentDir = next;
    await Promise.all([
      workspaceTree.setRootDir(next, { remember }).catch(() => {}),
      refreshGit({ silent: true }),
    ]);
  }

  for (const btn of tabBtns) {
    btn.addEventListener("click", () => setTab(btn.dataset.inspTab));
  }
  tabList?.addEventListener("keydown", handleTabKeydown);
  closeBtn.addEventListener("click", () => onClose?.());
  diffRefreshBtn.addEventListener("click", () => refreshGit({ silent: false }));
  diffBranchChip.addEventListener("click", () =>
    onBranchClick?.(diffBranchChip, gitSummary.branch || "")
  );
  diffReviewBtn.addEventListener("click", () => onAskReviewChanges?.(gitSummary));
  diffCommitBtn?.addEventListener("click", () => onCommit?.(gitSummary));

  previewInsertBtn.addEventListener("click", () => {
    if (previewFile?.rel) onInsertPath?.(previewFile.rel);
  });
  previewCopyBtn.addEventListener("click", async () => {
    const text = previewFile?.data?.content;
    if (text) {
      await copyTextFallback(text);
      onToast?.(`已复制 ${previewFile.rel} 内容`, "success", 1600);
    }
  });
  previewCloseBtn.addEventListener("click", () => {
    const restoreFocus = previewPane.contains(document.activeElement);
    previewToken++;
    previewFile = null;
    renderFilePreview();
    if (restoreFocus) {
      requestAnimationFrame(() => {
        tabBtns.find((btn) => btn.dataset.inspTab === "files")?.focus({ preventScroll: true });
      });
    }
  });

  setPreviewPaneState("closed");
  renderDiffPanel();

  return {
    setTab,
    getTab: () => activeTab,
    setRootDir,
    refreshGit,
    refreshFiles: () => workspaceTree.refresh(),
    openFile,
    forgetRecentDir: (dir) => workspaceTree.forgetRecentDir(dir),
    getGitSummary: () => gitSummary,
    openFolderPicker: () => workspaceTree.openFolderPicker(),
  };
}
