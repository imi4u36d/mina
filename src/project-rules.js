/**
 * Editor for the conventional context files Pi already loads. No second rules
 * format is introduced; the panel only surfaces AGENTS.md, CLAUDE.md, and the
 * two Pi system prompt files.
 */
export function createProjectRules({ invoke, toast, getRoot } = {}) {
  const dom = {
    tabs: document.getElementById("rules-tabs"),
    editor: document.getElementById("rules-editor"),
    save: document.getElementById("rules-save"),
    status: document.getElementById("rules-status"),
    estimate: document.getElementById("rules-token-estimate"),
  };

  let payload = null;
  let activeIndex = 0;
  const drafts = new Map();
  let bound = false;

  function currentFile() {
    return payload?.files?.[activeIndex] || null;
  }

  function updateEstimate() {
    const chars = dom.editor.value.length;
    if (dom.estimate) {
      dom.estimate.textContent = chars ? `约 ${Math.ceil(chars / 4)} tokens` : "";
    }
    if (dom.status) {
      const file = currentFile();
      dom.status.textContent = file ? file.path : "";
    }
  }

  function renderTabs() {
    if (!dom.tabs || !payload) return;
    dom.tabs.innerHTML = "";
    payload.files.forEach((file, index) => {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "rules-tab";
      button.setAttribute("role", "tab");
      button.setAttribute("aria-selected", index === activeIndex ? "true" : "false");
      button.classList.toggle("is-active", index === activeIndex);
      const label = document.createElement("span");
      label.textContent = file.label;
      const path = document.createElement("code");
      path.textContent = file.exists ? file.path : `${file.path}（未创建）`;
      button.append(label, path);
      button.addEventListener("click", () => select(index));
      dom.tabs.appendChild(button);
    });
  }

  function select(index) {
    if (!payload) return;
    const previous = currentFile();
    if (previous) drafts.set(previous.path, dom.editor.value);
    activeIndex = Math.max(0, Math.min(index, payload.files.length - 1));
    const file = currentFile();
    if (!file || !dom.editor) return;
    dom.editor.value = drafts.has(file.path) ? drafts.get(file.path) : file.content;
    renderTabs();
    updateEstimate();
  }

  async function load({ silent = true } = {}) {
    const root = String(getRoot?.() || "").trim();
    if (!root) return;
    try {
      payload = await invoke("rules_get", { root });
      drafts.clear();
      const preferred = payload.files.findIndex((file) => file.exists && file.content.trim());
      activeIndex = preferred >= 0 ? preferred : 0;
      select(activeIndex);
    } catch (error) {
      if (!silent) toast?.(`读取项目规则失败：${error}`, "error");
    }
  }

  async function save() {
    const file = currentFile();
    if (!file) return;
    const root = String(getRoot?.() || "").trim();
    if (!root) {
      toast?.("请先选择工作目录", "error");
      return;
    }
    try {
      await invoke("rules_save", {
        root,
        path: file.path,
        content: dom.editor.value,
      });
      file.exists = true;
      file.content = dom.editor.value;
      drafts.delete(file.path);
      renderTabs();
      updateEstimate();
      toast?.(`已保存 ${file.path}`, "success", 2000);
    } catch (error) {
      toast?.(`保存项目规则失败：${error}`, "error");
    }
  }

  function bind() {
    if (bound) return;
    bound = true;
    dom.save?.addEventListener("click", save);
    dom.editor?.addEventListener("input", () => {
      updateEstimate();
      const file = currentFile();
      if (file) drafts.set(file.path, dom.editor.value);
    });
  }

  function loadAll() {
    bind();
    load();
  }

  return { loadAll, load, save };
}
