import { iconSvg } from "./icons.js";

function formatTime(seconds) {
  if (!seconds) return "--:--";
  return new Date(seconds * 1000).toLocaleString([], {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
  });
}

/**
 * Per-turn workspace snapshots. Restoring is destructive, so the panel always
 * shows the file count and asks the host confirmation modal first.
 */
export function createCheckpointsPanel({
  invoke,
  toast,
  getRoot,
  getTabId,
  requestConfirm,
  onRestored,
  onReviewHunks,
  isBusy,
} = {}) {
  const root = document.createElement("div");
  root.className = "checkpoints-panel";
  root.innerHTML = `
    <div class="checkpoints-head">
      <div>
        <div class="checkpoints-title">检查点</div>
        <div class="checkpoints-hint">每次发送前自动快照；恢复不会改动你的 Git index。</div>
      </div>
      <div class="checkpoints-actions">
        <button type="button" class="btn btn-xs" data-checkpoints-create>快照</button>
        <button type="button" class="icon-btn icon-btn-xs" data-checkpoints-refresh title="刷新检查点" aria-label="刷新检查点">
          ${iconSvg("refresh", { size: 13 })}
        </button>
      </div>
    </div>
    <div class="checkpoints-list" data-checkpoints-list></div>
  `;

  const listEl = root.querySelector("[data-checkpoints-list]");
  const refreshBtn = root.querySelector("[data-checkpoints-refresh]");
  const createBtn = root.querySelector("[data-checkpoints-create]");
  let loading = false;
  let items = [];

  function renderEmpty(message) {
    listEl.innerHTML = "";
    const empty = document.createElement("div");
    empty.className = "checkpoints-empty";
    empty.textContent = message;
    listEl.appendChild(empty);
  }

  function render() {
    listEl.innerHTML = "";
    if (!items.length) {
      renderEmpty("还没有检查点。发送消息或点击“快照”创建第一个。");
      return;
    }
    for (const item of items) {
      const row = document.createElement("div");
      row.className = "checkpoint-row";
      row.dataset.id = item.id;

      const head = document.createElement("div");
      head.className = "checkpoint-head";
      const label = document.createElement("span");
      label.className = "checkpoint-label";
      label.textContent = item.label || item.reason || "检查点";
      const meta = document.createElement("span");
      meta.className = "checkpoint-meta num";
      meta.textContent = `${formatTime(item.createdAt)} · ${item.fileCount} 文件 · ${item.shortSha}`;
      head.append(label, meta);

      const actions = document.createElement("div");
      actions.className = "checkpoint-actions";
      const diffBtn = document.createElement("button");
      diffBtn.type = "button";
      diffBtn.className = "btn btn-xs";
      diffBtn.textContent = "差异";
      const hunkBtn = document.createElement("button");
      hunkBtn.type = "button";
      hunkBtn.className = "btn btn-xs";
      hunkBtn.textContent = "逐块";
      hunkBtn.title = "选择变更块并回退";
      const restoreBtn = document.createElement("button");
      restoreBtn.type = "button";
      restoreBtn.className = "btn btn-xs btn-danger-ghost";
      restoreBtn.textContent = "恢复";
      actions.append(diffBtn, hunkBtn, restoreBtn);
      hunkBtn.addEventListener("click", () => onReviewHunks?.(item));

      const diffHost = document.createElement("pre");
      diffHost.className = "checkpoint-diff hidden";
      let diffLoaded = false;

      diffBtn.addEventListener("click", async () => {
        if (diffLoaded) {
          diffHost.classList.toggle("hidden");
          return;
        }
        diffBtn.disabled = true;
        try {
          const diff = await invoke("checkpoint_diff", {
            root: getRoot?.() || "",
            id: item.id,
          });
          diffHost.textContent = diff || "(无差异)";
          diffHost.classList.remove("hidden");
          diffLoaded = true;
        } catch (error) {
          toast?.(`读取检查点差异失败：${error}`, "error");
        } finally {
          diffBtn.disabled = false;
        }
      });

      restoreBtn.addEventListener("click", async () => {
        if (isBusy?.()) {
          toast?.("Agent 正在运行，请先停止再恢复检查点。", "warning");
          return;
        }
        const ok = await requestConfirm?.({
          title: "恢复检查点",
          message: `将工作区恢复到「${item.label || item.id}」，该轮之后新增的文件会被删除。`,
          note: "恢复前会自动为当前状态再创建一个检查点。",
          confirmLabel: "恢复",
          danger: true,
        });
        if (!ok) return;
        restoreBtn.disabled = true;
        try {
          const report = await invoke("checkpoint_restore", {
            root: getRoot?.() || "",
            id: item.id,
          });
          toast?.(
            `已恢复 ${report?.restored || 0} 个文件，删除 ${report?.deleted || 0} 个新增文件`,
            "success",
            2600
          );
          await refresh();
          onRestored?.();
        } catch (error) {
          toast?.(`恢复检查点失败：${error}`, "error");
        } finally {
          restoreBtn.disabled = false;
        }
      });

      row.append(head, actions, diffHost);
      listEl.appendChild(row);
    }
  }

  async function refresh() {
    if (loading) return;
    const dir = String(getRoot?.() || "").trim();
    if (!dir) {
      renderEmpty("请先选择工作目录。");
      return;
    }
    loading = true;
    refreshBtn.disabled = true;
    try {
      const next = await invoke("checkpoint_list", { root: dir });
      items = Array.isArray(next) ? next : [];
      render();
    } catch (error) {
      renderEmpty(`读取检查点失败：${error}`);
    } finally {
      loading = false;
      refreshBtn.disabled = false;
    }
  }

  async function create() {
    const dir = String(getRoot?.() || "").trim();
    if (!dir) {
      toast?.("请先选择工作目录", "error");
      return;
    }
    createBtn.disabled = true;
    try {
      await invoke("checkpoint_create", {
        root: dir,
        tabId: getTabId?.() || "",
        reason: "manual",
        label: "手动快照",
      });
      await refresh();
      toast?.("已创建检查点", "success", 1800);
    } catch (error) {
      toast?.(`创建检查点失败：${error}`, "error");
    } finally {
      createBtn.disabled = false;
    }
  }

  refreshBtn.addEventListener("click", refresh);
  createBtn.addEventListener("click", create);

  return { rootEl: root, refresh, create, getItems: () => items };
}
