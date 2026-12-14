import { iconSvg } from "./icons.js";

let activeMenuEl = null;
let cleanupListeners = null;

export function closeAppContextMenu() {
  if (cleanupListeners) {
    cleanupListeners();
    cleanupListeners = null;
  }
  if (activeMenuEl) {
    activeMenuEl.remove();
    activeMenuEl = null;
  }
}

export function isAppContextMenuOpen() {
  return Boolean(activeMenuEl);
}

/**
 * Open a floating glass app context menu positioned near `(x, y)` or `anchorEl`.
 *
 * @param {object} opts
 * @param {number} [opts.x]
 * @param {number} [opts.y]
 * @param {HTMLElement} [opts.anchorEl]
 * @param {Array<object>} opts.items
 */
export function openAppContextMenu({ x, y, anchorEl, items = [] } = {}) {
  closeAppContextMenu();
  if (!Array.isArray(items) || !items.length) return;

  const menu = document.createElement("div");
  menu.className = "codex-ctx-menu";
  menu.setAttribute("role", "menu");

  for (const item of items) {
    if (!item) continue;
    if (item.separator) {
      const sep = document.createElement("div");
      sep.className = "codex-ctx-sep";
      sep.setAttribute("role", "separator");
      menu.appendChild(sep);
      continue;
    }

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `codex-ctx-item${item.danger ? " is-danger" : ""}`;
    btn.setAttribute("role", "menuitem");
    if (item.disabled) btn.disabled = true;

    const icon = document.createElement("span");
    icon.className = "codex-ctx-icon";
    icon.innerHTML = item.icon ? iconSvg(item.icon, { size: 13 }) : "";

    const label = document.createElement("span");
    label.className = "codex-ctx-label";
    label.textContent = item.label || "";

    btn.append(icon, label);
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      closeAppContextMenu();
      item.run?.();
    });
    menu.appendChild(btn);
  }

  menu.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    e.stopPropagation();
  });

  document.body.appendChild(menu);
  activeMenuEl = menu;

  // Position and clamp to viewport
  const rect = menu.getBoundingClientRect();
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  let left = typeof x === "number" ? x : 16;
  let top = typeof y === "number" ? y : 16;

  if (anchorEl && typeof anchorEl.getBoundingClientRect === "function") {
    const a = anchorEl.getBoundingClientRect();
    left = a.right - rect.width;
    top = a.bottom + 4;
    if (left < 8) left = a.left;
  }

  if (left + rect.width > vw - 8) left = Math.max(8, vw - rect.width - 8);
  if (top + rect.height > vh - 8) top = Math.max(8, vh - rect.height - 8);
  if (left < 8) left = 8;
  if (top < 8) top = 8;

  menu.style.left = `${Math.round(left)}px`;
  menu.style.top = `${Math.round(top)}px`;

  const onPointerDown = (e) => {
    if (!menu.contains(e.target)) {
      closeAppContextMenu();
    }
  };
  const onScroll = () => closeAppContextMenu();
  const onBlur = () => closeAppContextMenu();

  // Defer listener registration to avoid catching the opening click/pointerdown
  const raf = requestAnimationFrame(() => {
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("blur", onBlur);
    window.addEventListener("resize", onScroll);
  });

  cleanupListeners = () => {
    cancelAnimationFrame(raf);
    document.removeEventListener("pointerdown", onPointerDown, true);
    window.removeEventListener("scroll", onScroll, true);
    window.removeEventListener("blur", onBlur);
    window.removeEventListener("resize", onScroll);
  };
}
