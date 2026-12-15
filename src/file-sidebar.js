import { iconSvg } from "./icons.js";
import { createWorkspaceSidebar } from "./workspace-sidebar.js";

/**
 * Left sidebar hosting the workspace file browser.
 */
export function createFileSidebar({
  rootEl,
  invoke,
  onToggleCollapse,
  onChangeDir,
  onInsertPath,
  onPreviewFile,
  onToast,
} = {}) {
  if (!rootEl) throw new Error("createFileSidebar: rootEl is required");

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
        </div>
      </header>
      <div class="sidebar-file-browser" data-sidebar-files></div>
    </div>
  `;

  rootEl
    .querySelector("[data-sb-collapse]")
    ?.addEventListener("click", () => onToggleCollapse?.());

  const browser = createWorkspaceSidebar({
    rootEl: rootEl.querySelector("[data-sidebar-files]"),
    invoke,
    onChangeDir,
    onInsertPath,
    onPreviewFile,
    onToast,
  });

  return {
    setRootDir: browser.setRootDir,
    refresh: browser.refresh,
    openFolderPicker: browser.openFolderPicker,
    getRootDir: browser.getRootDir,
  };
}
