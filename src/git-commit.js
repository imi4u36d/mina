import { iconSvg } from "./icons.js";
import { createModalController } from "./ui-motion.js";

function statusLabel(status) {
  if (status === "A") return "新增";
  if (status === "D") return "删除";
  if (status === "R") return "重命名";
  if (status === "?") return "未跟踪";
  return "修改";
}

/**
 * Selective commit dialog: unchanged files are never added, and only the
 * checked paths are passed to `git commit --only`.
 */
export function createGitCommitDialog({ rootEl, invoke, getRoot, onCommitted, onToast } = {}) {
  if (!rootEl) throw new Error("createGitCommitDialog: rootEl is required");

  rootEl.innerHTML = `
    <div class="modal-scrim glass-scrim" data-commit-scrim></div>
    <div class="modal-panel glass-panel git-commit-card" role="dialog" aria-modal="true" aria-label="提交变更">
      <div class="git-commit-head">
        <div>
          <h2 class="git-commit-title">提交变更</h2>
          <p class="git-commit-sub" data-commit-sub></p>
        </div>
        <button type="button" class="icon-btn icon-btn-xs" data-commit-close title="关闭" aria-label="关闭">
          ${iconSvg("close", { size: 13 })}
        </button>
      </div>
      <div class="git-commit-files" data-commit-files></div>
      <label class="git-commit-message">
        <span>提交信息</span>
        <textarea class="field-textarea" data-commit-message rows="3" placeholder="描述这次变更…"></textarea>
      </label>
      <div class="git-commit-foot">
        <span class="git-commit-count num" data-commit-count></span>
        <div class="git-commit-actions">
          <button type="button" class="btn btn-sm btn-ghost" data-commit-cancel>取消</button>
          <button type="button" class="btn btn-sm btn-primary" data-commit-submit>提交所选文件</button>
        </div>
      </div>
    </div>
  `;

  const scrim = rootEl.querySelector("[data-commit-scrim]");
  const subEl = rootEl.querySelector("[data-commit-sub]");
  const filesEl = rootEl.querySelector("[data-commit-files]");
  const messageEl = rootEl.querySelector("[data-commit-message]");
  const countEl = rootEl.querySelector("[data-commit-count]");
  const submitBtn = rootEl.querySelector("[data-commit-submit]");
  const closeBtn = rootEl.querySelector("[data-commit-close]");
  const cancelBtn = rootEl.querySelector("[data-commit-cancel]");

  let files = [];
  let branch = "";
  let open = false;
  let busy = false;

  const modalMotion = createModalController({
    rootEl,
    panelEl: rootEl.querySelector(".git-commit-card"),
    scrimEl: scrim,
    onEscape: () => close(),
  });

  function selectedPaths() {
    return [...filesEl.querySelectorAll("input[data-path]:checked")].map(
      (input) => input.dataset.path
    );
  }

  function render() {
    filesEl.innerHTML = "";
    for (const file of files) {
      const row = document.createElement("label");
      row.className = "git-commit-file";
      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.checked = true;
      checkbox.dataset.path = file.path;
      checkbox.addEventListener("change", updateCount);
      const main = document.createElement("span");
      main.className = "git-commit-file-main";
      const name = document.createElement("span");
      name.className = "git-commit-file-name";
      name.textContent = file.path;
      const meta = document.createElement("span");
      meta.className = "git-commit-file-meta";
      meta.textContent = `${statusLabel(file.status)}${file.staged ? " · 已暂存" : ""}`;
      main.append(name, meta);
      const stat = document.createElement("span");
      stat.className = "git-commit-file-stat num";
      stat.textContent = `+${file.additions || 0} -${file.deletions || 0}`;
      row.append(checkbox, main, stat);
      filesEl.appendChild(row);
    }
    subEl.textContent = branch ? `当前分支 ${branch} · 只提交勾选的文件` : "只提交勾选的文件";
    updateCount();
  }

  function updateCount() {
    const count = selectedPaths().length;
    countEl.textContent = `已选 ${count} / ${files.length}`;
    submitBtn.disabled = busy || count === 0;
  }

  async function submit() {
    if (!open || busy) return;
    const paths = selectedPaths();
    const message = messageEl.value.trim();
    if (!paths.length) {
      onToast?.("请至少选择一个文件", "warning");
      return;
    }
    if (!message) {
      onToast?.("请填写提交信息", "warning");
      messageEl.focus();
      return;
    }
    busy = true;
    submitBtn.disabled = true;
    submitBtn.textContent = "提交中…";
    try {
      const result = await invoke("git_commit", {
        root: getRoot?.() || "",
        message,
        paths,
      });
      onToast?.(
        `已提交 ${result?.shortSha || ""} · ${result?.subject || message}`,
        "success",
        2600
      );
      close();
      onCommitted?.(result);
    } catch (error) {
      onToast?.(`提交失败：${error}`, "error", 3600);
    } finally {
      busy = false;
      submitBtn.disabled = false;
      submitBtn.textContent = "提交所选文件";
      updateCount();
    }
  }

  function close() {
    open = false;
    busy = false;
    submitBtn.textContent = "提交所选文件";
    updateCount();
    modalMotion.close();
  }

  function show(summary) {
    files = Array.isArray(summary?.files) ? summary.files : [];
    branch = summary?.branch || "";
    if (!files.length) {
      onToast?.("当前没有可提交的变更", "info");
      return;
    }
    messageEl.value = "";
    render();
    open = true;
    modalMotion.open({ initialFocus: () => messageEl });
  }

  submitBtn.addEventListener("click", submit);
  closeBtn.addEventListener("click", close);
  cancelBtn.addEventListener("click", close);
  scrim.addEventListener("click", close);
  rootEl.addEventListener("keydown", (event) => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      submit();
    }
  });

  return {
    open: show,
    close,
    isOpen: () => open,
  };
}
