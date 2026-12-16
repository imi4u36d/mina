import { iconSvg } from "./icons.js";
import { createModalController } from "./ui-motion.js";
import {
  buildSelectedPatch,
  hunkStats,
  parseUnifiedDiff,
  selectedHunkCount,
} from "./unified-diff.js";

/**
 * Hunk-level revert review over a checkpoint diff. Reverting is intentionally
 * post-hoc: it never lets a generated patch run unattended, and the backend
 * validates paths and applies the patch with `git apply --reverse`.
 */
export function createHunkReview({
  invoke,
  toast,
  getRoot,
  getTabId,
  requestConfirm,
  onReverted,
} = {}) {
  const rootEl = document.createElement("div");
  rootEl.className = "modal-root hidden";
  rootEl.innerHTML = `
    <div class="modal-scrim glass-scrim" data-hunk-scrim></div>
    <div class="modal-panel glass-panel hunk-review-card" role="dialog" aria-modal="true" aria-label="逐块回退">
      <div class="hunk-review-head">
        <div>
          <h2 class="hunk-review-title">逐块回退</h2>
          <p class="hunk-review-sub">勾选要撤销的变更块；回退前会再创建一个检查点。</p>
        </div>
        <button type="button" class="icon-btn icon-btn-xs" data-hunk-close title="关闭" aria-label="关闭">
          ${iconSvg("close", { size: 13 })}
        </button>
      </div>
      <div class="hunk-review-list" data-hunk-list></div>
      <div class="hunk-review-foot">
        <span class="hunk-review-count num" data-hunk-count>未选择</span>
        <div class="hunk-review-actions">
          <button type="button" class="btn btn-sm btn-ghost" data-hunk-cancel>取消</button>
          <button type="button" class="btn btn-sm btn-danger" data-hunk-apply disabled>回退选中</button>
        </div>
      </div>
    </div>
  `;
  document.body.appendChild(rootEl);

  const listEl = rootEl.querySelector("[data-hunk-list]");
  const countEl = rootEl.querySelector("[data-hunk-count]");
  const applyBtn = rootEl.querySelector("[data-hunk-apply]");
  const closeBtn = rootEl.querySelector("[data-hunk-close]");
  const cancelBtn = rootEl.querySelector("[data-hunk-cancel]");
  const scrim = rootEl.querySelector("[data-hunk-scrim]");

  let files = [];
  let context = { root: "", id: "" };
  let busy = false;

  const modalMotion = createModalController({
    rootEl,
    panelEl: rootEl.querySelector(".hunk-review-card"),
    scrimEl: scrim,
    onEscape: () => close(),
  });

  function updateCount() {
    const count = selectedHunkCount(files);
    countEl.textContent = count ? `已选 ${count} 个变更块` : "未选择";
    applyBtn.disabled = busy || count === 0;
    applyBtn.textContent = busy ? "回退中…" : "回退选中";
  }

  function previewFor(hunk) {
    const lines = hunk.lines;
    const shown = lines.slice(0, 36);
    const text = [hunk.header, ...shown].join("\n");
    return lines.length > shown.length ? `${text}\n…` : text;
  }

  function render() {
    listEl.innerHTML = "";
    if (!files.length) {
      const empty = document.createElement("div");
      empty.className = "hunk-review-empty";
      empty.textContent = "没有可审查的文本变更。";
      listEl.appendChild(empty);
      updateCount();
      return;
    }
    for (const file of files) {
      const section = document.createElement("section");
      section.className = "hunk-file";
      const head = document.createElement("div");
      head.className = "hunk-file-head";
      const path = document.createElement("code");
      path.className = "hunk-file-path";
      path.textContent = file.path;
      head.appendChild(path);
      if (file.isNew) head.insertAdjacentHTML("beforeend", '<span class="hunk-badge">新增</span>');
      if (file.isDeleted) head.insertAdjacentHTML("beforeend", '<span class="hunk-badge">删除</span>');
      if (file.isBinary) head.insertAdjacentHTML("beforeend", '<span class="hunk-badge">二进制</span>');
      section.appendChild(head);

      if (file.isBinary) {
        const note = document.createElement("div");
        note.className = "hunk-review-empty";
        note.textContent = "二进制文件不支持逐块回退；请使用整轮恢复。";
        section.appendChild(note);
      } else if (file.wholeFile) {
        const label = document.createElement("label");
        label.className = "hunk-row hunk-row-whole";
        const checkbox = document.createElement("input");
        checkbox.type = "checkbox";
        checkbox.addEventListener("change", () => {
          file.selected = checkbox.checked;
          updateCount();
        });
        const body = document.createElement("span");
        body.className = "hunk-row-body";
        body.textContent = file.isNew ? "回退整个新增文件" : file.isDeleted ? "恢复整个删除文件" : "回退整个文件";
        label.append(checkbox, body);
        section.appendChild(label);
        const first = file.hunks[0];
        if (first) {
          const pre = document.createElement("pre");
          pre.className = "hunk-preview";
          pre.textContent = previewFor(first);
          section.appendChild(pre);
        }
      } else {
        for (const hunk of file.hunks) {
          const label = document.createElement("label");
          label.className = "hunk-row";
          const checkbox = document.createElement("input");
          checkbox.type = "checkbox";
          checkbox.addEventListener("change", () => {
            hunk.selected = checkbox.checked;
            updateCount();
          });
          const body = document.createElement("span");
          body.className = "hunk-row-body";
          const stats = hunkStats(hunk);
          body.textContent = `${hunk.header}  +${stats.additions} -${stats.deletions}`;
          label.append(checkbox, body);
          const pre = document.createElement("pre");
          pre.className = "hunk-preview";
          pre.textContent = previewFor(hunk);
          const wrap = document.createElement("div");
          wrap.className = "hunk-block";
          wrap.append(label, pre);
          section.appendChild(wrap);
        }
      }
      listEl.appendChild(section);
    }
    updateCount();
  }

  function openFromCheckpoint({ root, id, diff }) {
    context = { root: root || getRoot?.() || "", id: id || "" };
    files = parseUnifiedDiff(diff);
    busy = false;
    render();
    modalMotion.open({
      initialFocus: () => {
        if (!applyBtn.disabled) return applyBtn;
        return listEl.querySelector("input:not([disabled])") || cancelBtn;
      },
    });
  }

  function close() {
    modalMotion.close();
    files = [];
  }

  async function applySelected() {
    if (!modalMotion.isOpen() || busy) return;
    const patch = buildSelectedPatch(files);
    const count = selectedHunkCount(files);
    if (!patch || !count) {
      toast?.("请选择要回退的变更块", "warning");
      return;
    }
    let ok = false;
    if (typeof requestConfirm === "function") {
      modalMotion.suspend();
      try {
        ok = await requestConfirm({
          title: "回退选中变更",
          message: `将撤销 ${count} 个变更块，工作区会立即改变。`,
          note: "回退前会为当前状态创建一个检查点，仍可再次恢复。",
          confirmLabel: "回退",
          danger: true,
        });
      } finally {
        if (modalMotion.isOpen()) modalMotion.resume();
      }
    }
    if (!ok) return;
    busy = true;
    updateCount();
    try {
      await invoke("checkpoint_create", {
        root: context.root,
        tabId: getTabId?.() || "",
        reason: "before_hunk_revert",
        label: "逐块回退前",
      });
      const report = await invoke("checkpoint_revert_patch", {
        root: context.root,
        patch,
      });
      toast?.(`已回退 ${report?.hunks || count} 个变更块`, "success", 2400);
      close();
      onReverted?.();
    } catch (error) {
      toast?.(`逐块回退失败：${error}`, "error", 4200);
    } finally {
      busy = false;
      updateCount();
    }
  }

  closeBtn.addEventListener("click", close);
  cancelBtn.addEventListener("click", close);
  scrim.addEventListener("click", close);
  applyBtn.addEventListener("click", applySelected);

  return { openFromCheckpoint, close, isOpen: () => modalMotion.isOpen() };
}
