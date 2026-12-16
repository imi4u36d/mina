import { iconSvg } from "./icons.js";

let activeMenuEl = null;
let cleanupListeners = null;
let closingMenuEl = null;
let closeTimer = 0;
let returnFocusEl = null;

function motionReduced() {
  return (
    document.documentElement.classList.contains("reduce-motion") ||
    Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches)
  );
}

export function closeAppContextMenu({ restoreFocus = false, instant = false } = {}) {
  if (cleanupListeners) {
    cleanupListeners();
    cleanupListeners = null;
  }
  if (closingMenuEl) {
    if (closeTimer) window.clearTimeout(closeTimer);
    closeTimer = 0;
    closingMenuEl.remove();
    closingMenuEl = null;
  }
  const menu = activeMenuEl;
  if (!menu) return;
  activeMenuEl = null;
  const focusTarget = returnFocusEl;
  returnFocusEl = null;
  if (restoreFocus && focusTarget?.isConnected) {
    focusTarget.focus({ preventScroll: true });
  }
  if (instant || motionReduced()) {
    menu.remove();
    return;
  }
  closingMenuEl = menu;
  menu.classList.add("is-closing");
  menu.style.pointerEvents = "none";
  closeTimer = window.setTimeout(() => {
    closeTimer = 0;
    if (closingMenuEl === menu) closingMenuEl = null;
    menu.remove();
  }, 120);
}

function menuItems(menu) {
  return [...menu.querySelectorAll('[role="menuitem"]:not(:disabled)')];
}

function focusMenuItem(menu, index) {
  const items = menuItems(menu);
  if (!items.length) return;
  items[((index % items.length) + items.length) % items.length].focus({
    preventScroll: true,
  });
}

function handleMenuKeydown(event, menu) {
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  const items = menuItems(menu);
  if (!items.length) return;
  const current = items.indexOf(document.activeElement);
  if (event.key === "ArrowDown") {
    event.preventDefault();
    focusMenuItem(menu, current + 1);
  } else if (event.key === "ArrowUp") {
    event.preventDefault();
    focusMenuItem(menu, current < 0 ? items.length - 1 : current - 1);
  } else if (event.key === "Home") {
    event.preventDefault();
    focusMenuItem(menu, 0);
  } else if (event.key === "End") {
    event.preventDefault();
    focusMenuItem(menu, items.length - 1);
  } else if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    closeAppContextMenu({ restoreFocus: true });
  } else if (event.key === "Tab") {
    closeAppContextMenu({ restoreFocus: true });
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
  closeAppContextMenu({ instant: true });
  if (!Array.isArray(items) || !items.length) return;
  returnFocusEl =
    anchorEl ||
    (document.activeElement instanceof HTMLElement ? document.activeElement : null);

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
    btn.addEventListener("mouseenter", () => {
      if (menu.contains(document.activeElement)) {
        btn.focus({ preventScroll: true });
      }
    });
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      closeAppContextMenu({ instant: true });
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
  menu.addEventListener("keydown", (event) => handleMenuKeydown(event, menu));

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

  requestAnimationFrame(() => {
    if (activeMenuEl === menu) focusMenuItem(menu, 0);
  });
}
