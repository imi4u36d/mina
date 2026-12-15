import { iconSvg } from "./icons.js";
import { createWorkspaceSidebar } from "./workspace-sidebar.js";

/**
 * Left sidebar hosting the workspace file browser.
 */
export function createFileSidebar({
  rootEl,
  invoke,
  onToggleCollapse,
  onOpenSettings,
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

  const settingsBtn = rootEl.querySelector("[data-sb-settings]");

  rootEl
    .querySelector("[data-sb-collapse]")
    ?.addEventListener("click", () => onToggleCollapse?.());
  settingsBtn?.addEventListener("click", () => onOpenSettings?.());

  const browser = createWorkspaceSidebar({
    rootEl: rootEl.querySelector("[data-sidebar-files]"),
    invoke,
    onChangeDir,
    onInsertPath,
    onPreviewFile,
    onToast,
  });

  function setSettingsActive(active) {
    settingsBtn?.classList.toggle("is-active", Boolean(active));
    settingsBtn?.setAttribute("aria-pressed", active ? "true" : "false");
  }

  return {
    setRootDir: browser.setRootDir,
    refresh: browser.refresh,
    openFolderPicker: browser.openFolderPicker,
    getRootDir: browser.getRootDir,
    setSettingsActive,
  };
}
