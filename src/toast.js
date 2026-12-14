// MIMI ToastHost: top-centered floating pills and alert cards with deduplication,
// hover pause, stacking scale, copy button for errors, and smooth exit.

import { iconSvg } from "./icons.js";

const TONE_COLOR = {
  success: "var(--good)",
  error: "var(--bad)",
  warning: "var(--warn)",
  info: "var(--info)",
};

function glyphSvg(kind) {
  const color = TONE_COLOR[kind] || TONE_COLOR.info;
  if (kind === "success") {
    return `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true" class="toast-glyph"><circle cx="8" cy="8" r="7" fill="${color}"/><path d="M4.9 8.2L7 10.25L11.2 5.9" stroke="var(--toast-glyph-fg)" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  }
  if (kind === "error") {
    return `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true" class="toast-glyph"><circle cx="8" cy="8" r="7" fill="${color}"/><path d="M5.65 5.65L10.35 10.35M10.35 5.65L5.65 10.35" stroke="var(--toast-glyph-fg)" stroke-width="1.6" stroke-linecap="round"/></svg>`;
  }
  if (kind === "warning") {
    return `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true" class="toast-glyph"><path d="M7.06 2.38C7.48 1.65 8.52 1.65 8.94 2.38L14.37 11.79C14.79 12.52 14.27 13.42 13.43 13.42H2.57C1.73 13.42 1.21 12.52 1.63 11.79L7.06 2.38Z" fill="${color}"/><path d="M8 5.6V8.65" stroke="var(--toast-glyph-fg)" stroke-width="1.6" stroke-linecap="round"/><circle cx="8" cy="10.95" r="0.88" fill="var(--toast-glyph-fg)"/></svg>`;
  }
  return `<svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true" class="toast-glyph"><circle cx="8" cy="8" r="7" fill="${color}"/><circle cx="8" cy="4.95" r="0.9" fill="var(--toast-glyph-fg)"/><path d="M8 7.35V11.25" stroke="var(--toast-glyph-fg)" stroke-width="1.6" stroke-linecap="round"/></svg>`;
}

export function createToastHost(container, { copyText } = {}) {
  const stack = document.createElement("div");
  stack.className = "toast-column";
  stack.setAttribute("role", "region");
  stack.setAttribute("aria-label", "通知");
  container.replaceChildren(stack);

  const items = [];
  let hovered = false;
  let leaveTimer = null;
  let seq = 0;

  function syncRanks() {
    let activeRank = 0;
    for (const item of items) {
      const rank = item.leaving ? 0 : activeRank++;
      const scale = hovered || rank <= 0 ? 1 : rank === 1 ? 0.96 : 0.92;
      const opacity = hovered || rank <= 0 ? 1 : rank === 1 ? 0.88 : 0.72;
      item.wrap.style.transform = `scale(${scale})`;
      item.wrap.style.opacity = String(opacity);
    }
  }

  function scheduleDismiss(item) {
    window.clearTimeout(item.timer);
    if (hovered || item.leaving) return;
    item.remaining = item.duration;
    item.startedAt = performance.now();
    item.timer = window.setTimeout(() => dismiss(item.id), item.duration);
  }

  function pauseAll() {
    const now = performance.now();
    for (const item of items) {
      if (item.timer) {
        window.clearTimeout(item.timer);
        item.timer = null;
        item.remaining = Math.max(800, item.remaining - (now - item.startedAt));
      }
    }
  }

  function resumeAll() {
    for (const item of items) {
      if (item.leaving) continue;
      item.startedAt = performance.now();
      item.timer = window.setTimeout(() => dismiss(item.id), item.remaining);
    }
  }

  function dismiss(id) {
    const index = items.findIndex((t) => t.id === id);
    if (index === -1) return;
    const item = items[index];
    if (item.leaving) return;
    item.leaving = true;
    window.clearTimeout(item.timer);
    item.surface.classList.remove("animate-toast-in");
    item.surface.classList.add("animate-toast-out");
    item.surface.style.pointerEvents = "none";
    syncRanks();
    window.setTimeout(() => {
      const at = items.findIndex((t) => t.id === id);
      if (at !== -1) items.splice(at, 1);
      item.wrap.remove();
      syncRanks();
    }, 185);
  }

  function updateCountBadge(item) {
    if (item.count <= 1) return;
    if (!item.badge) {
      item.badge = document.createElement("span");
      item.badge.className = "toast-count num animate-toast-bump";
      if (item.actions) item.surface.insertBefore(item.badge, item.actions);
      else item.surface.appendChild(item.badge);
    } else {
      item.badge.classList.remove("animate-toast-bump");
      void item.badge.offsetWidth;
      item.badge.classList.add("animate-toast-bump");
    }
    item.badge.textContent = `×${item.count}`;
  }

  function show(message, kind = "info", duration = 3600) {
    const text = String(message ?? "").trim();
    if (!text) return;
    const normalizedKind =
      kind === "error" || kind === "warning" || kind === "success" ? kind : "info";
    const resolvedDuration =
      normalizedKind === "error" ? Math.max(duration, 6000) : duration;

    const existing = items.find(
      (t) => !t.leaving && t.kind === normalizedKind && t.message === text
    );
    if (existing) {
      existing.count += 1;
      existing.duration = resolvedDuration;
      updateCountBadge(existing);
      scheduleDismiss(existing);
      return;
    }

    const id = `toast-${++seq}`;
    const isCard =
      normalizedKind === "error" ||
      normalizedKind === "warning" ||
      text.length > 36 ||
      text.includes("\n");

    const wrap = document.createElement("div");
    wrap.className = "toast-item-wrap";

    const surface = document.createElement("div");
    surface.className = isCard
      ? "toast-surface toast-card animate-toast-in"
      : "toast-surface toast-pill animate-toast-in";
    surface.setAttribute(
      "role",
      normalizedKind === "error" || normalizedKind === "warning" ? "alert" : "status"
    );
    surface.setAttribute(
      "aria-live",
      normalizedKind === "error" ? "assertive" : "polite"
    );

    const glyphWrap = document.createElement("span");
    glyphWrap.className = "toast-glyph-wrap";
    glyphWrap.innerHTML = glyphSvg(normalizedKind);
    surface.appendChild(glyphWrap);

    let actions = null;
    if (isCard) {
      const body = document.createElement("div");
      body.className = "toast-message selectable";
      body.textContent = text;
      surface.appendChild(body);

      actions = document.createElement("div");
      actions.className = "toast-actions";
      if (normalizedKind === "error" && typeof copyText === "function") {
        const copyBtn = document.createElement("button");
        copyBtn.type = "button";
        copyBtn.className = "toast-action-btn";
        copyBtn.title = "复制错误信息";
        copyBtn.setAttribute("aria-label", "复制错误信息");
        copyBtn.innerHTML = iconSvg("copy", { size: 12 });
        copyBtn.addEventListener("click", async (event) => {
          event.stopPropagation();
          try {
            await copyText(text);
            copyBtn.classList.add("is-copied");
            copyBtn.innerHTML = iconSvg("check", { size: 12 });
            window.setTimeout(() => {
              copyBtn.classList.remove("is-copied");
              copyBtn.innerHTML = iconSvg("copy", { size: 12 });
            }, 1500);
          } catch (_) {}
        });
        actions.appendChild(copyBtn);
      }
      const closeBtn = document.createElement("button");
      closeBtn.type = "button";
      closeBtn.className = "toast-action-btn";
      closeBtn.title = "关闭";
      closeBtn.setAttribute("aria-label", "关闭通知");
      closeBtn.innerHTML = iconSvg("close", { size: 12 });
      closeBtn.addEventListener("click", (event) => {
        event.stopPropagation();
        dismiss(id);
      });
      actions.appendChild(closeBtn);
      surface.appendChild(actions);
    } else {
      const msg = document.createElement("span");
      msg.className = "toast-pill-text";
      msg.textContent = text;
      surface.title = "点击关闭";
      surface.appendChild(msg);
      surface.addEventListener("click", () => dismiss(id));
    }

    wrap.appendChild(surface);
    stack.prepend(wrap);

    const item = {
      id,
      kind: normalizedKind,
      message: text,
      count: 1,
      duration: resolvedDuration,
      remaining: resolvedDuration,
      startedAt: performance.now(),
      timer: null,
      leaving: false,
      wrap,
      surface,
      actions,
      badge: null,
    };
    items.unshift(item);

    while (items.length > 5) {
      const oldest = items[items.length - 1];
      if (oldest) dismiss(oldest.id);
      else break;
    }

    syncRanks();
    scheduleDismiss(item);
  }

  stack.addEventListener("mouseenter", () => {
    window.clearTimeout(leaveTimer);
    leaveTimer = null;
    hovered = true;
    pauseAll();
    syncRanks();
  });

  stack.addEventListener("mouseleave", () => {
    window.clearTimeout(leaveTimer);
    leaveTimer = window.setTimeout(() => {
      leaveTimer = null;
      hovered = false;
      resumeAll();
      syncRanks();
    }, 100);
  });

  return { show, dismiss };
}
