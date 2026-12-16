// MIMI ThinkingSlider: centered level title, model subtitle and a gradient
// starfield track with a round handle. The offered stops always come from the
// live Pi level list (or model metadata), never from a fixed five-stop
// assumption.

import { iconSvg } from "./icons.js";
import { pickThinkingLevel, sortThinkingLevels, thinkingMeta } from "./model-catalog.js";

const EDGE_PAD = 13;

export function createThinkingSlider({ container, onChange, onOpenModel }) {
  let open = false;
  let currentLevel = "off";
  let levels = ["off"];
  let modelName = "";
  let dragPos = null;
  let activePointerId = null;
  let closeTimer = 0;

  function prefersReducedMotion() {
    return (
      document.documentElement.classList.contains("reduce-motion") ||
      Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches)
    );
  }

  const root = document.createElement("div");
  root.className = "thinking-anchor";

  const trigger = document.createElement("button");
  trigger.type = "button";
  trigger.className = "thinking-trigger";
  trigger.setAttribute("aria-expanded", "false");
  trigger.setAttribute("aria-haspopup", "dialog");
  trigger.innerHTML = `${iconSvg("spark", { size: 11.5, className: "thinking-trigger-icon" })}<span class="thinking-trigger-label">关</span>`;

  const popover = document.createElement("div");
  popover.className = "thinking-popover glass-panel hidden";
  popover.setAttribute("role", "dialog");
  popover.setAttribute("aria-label", "思考等级");

  popover.innerHTML = `
    <div class="thinking-pop-name"></div>
    <button class="thinking-pop-model" type="button">
      <span class="thinking-pop-model-label"></span>
      ${iconSvg("chevronRight", { size: 12, className: "thinking-pop-model-chevron" })}
    </button>
    <div class="thinking-track" role="slider" tabindex="0" aria-label="思考等级" aria-valuemin="0" aria-valuemax="0">
      <span class="thinking-stars" aria-hidden="true"></span>
      <span class="thinking-handle" aria-hidden="true"></span>
    </div>
  `;

  root.append(trigger, popover);
  container.appendChild(root);

  const triggerLabel = trigger.querySelector(".thinking-trigger-label");
  const nameEl = popover.querySelector(".thinking-pop-name");
  const modelBtn = popover.querySelector(".thinking-pop-model");
  const modelLabelEl = popover.querySelector(".thinking-pop-model-label");
  const trackEl = popover.querySelector(".thinking-track");
  const handleEl = popover.querySelector(".thinking-handle");

  if (typeof onOpenModel !== "function") modelBtn.classList.add("hidden");

  modelBtn.addEventListener("click", (event) => {
    event.stopPropagation();
    if (typeof onOpenModel !== "function") return;
    setOpen(false);
    onOpenModel();
  });

  function levelIndex(level) {
    const index = levels.indexOf(String(level || "").toLowerCase());
    return index < 0 ? 0 : index;
  }

  function render() {
    const committedIndex = levelIndex(currentLevel);
    const committedMeta = thinkingMeta(levels[committedIndex] || currentLevel);
    const visualPos = dragPos === null ? committedIndex : dragPos;
    const displayIndex = Math.max(0, Math.min(levels.length - 1, Math.round(visualPos)));
    const displayMeta = thinkingMeta(levels[displayIndex] || currentLevel);
    const ratio = levels.length > 1 ? visualPos / (levels.length - 1) : 0;
    const pct = ratio * 100;
    const committedIsOff = (levels[committedIndex] || "off") === "off";

    trigger.classList.toggle("is-on", !committedIsOff);
    trigger.classList.toggle("is-open", open);
    trigger.setAttribute("aria-expanded", open ? "true" : "false");
    trigger.setAttribute("aria-label", `思考等级：${committedMeta.label}`);
    trigger.title = `思考等级：${committedMeta.label}（${committedMeta.detail}）`;
    triggerLabel.textContent = committedIsOff
      ? "关"
      : committedMeta.short || committedMeta.label;

    nameEl.textContent =
      (levels[displayIndex] || "off") === "off" ? "关闭" : displayMeta.label;
    modelLabelEl.textContent = modelName;
    modelBtn.setAttribute("aria-label", modelName ? `切换模型：${modelName}` : "切换模型");
    modelBtn.title = modelName ? `${modelName} — 点击切换模型` : "切换模型";

    trackEl.classList.toggle("is-dragging", dragPos !== null);
    trackEl.setAttribute("aria-valuenow", String(displayIndex));
    trackEl.setAttribute("aria-valuetext", displayMeta.label);

    handleEl.style.left = `clamp(${EDGE_PAD}px, ${pct}%, calc(100% - ${EDGE_PAD}px))`;
  }

  function posFromClientX(clientX) {
    const rect = trackEl.getBoundingClientRect();
    const usable = Math.max(1, rect.width - EDGE_PAD * 2);
    const ratio = (clientX - (rect.left + EDGE_PAD)) / usable;
    return Math.max(0, Math.min(1, ratio)) * Math.max(1, levels.length - 1);
  }

  function commitIndex(nextIndex) {
    const clamped = Math.max(0, Math.min(levels.length - 1, nextIndex));
    const nextLevel = levels[clamped];
    if (!nextLevel) return;
    if (nextLevel === currentLevel) {
      render();
      return;
    }
    currentLevel = nextLevel;
    render();
    onChange?.(nextLevel);
  }

  function setOpen(next, { focusTrack = false } = {}) {
    const target = Boolean(next) && levels.length > 1;
    if (target === open) return;
    if (closeTimer) {
      window.clearTimeout(closeTimer);
      closeTimer = 0;
    }
    open = target;
    if (open) {
      popover.classList.remove("hidden", "is-closing");
      render();
      if (focusTrack) requestAnimationFrame(() => trackEl.focus({ preventScroll: true }));
    } else {
      activePointerId = null;
      dragPos = null;
      render();
      if (prefersReducedMotion()) {
        popover.classList.add("hidden");
        popover.classList.remove("is-closing");
      } else {
        popover.classList.add("is-closing");
        closeTimer = window.setTimeout(() => {
          closeTimer = 0;
          if (!open) {
            popover.classList.add("hidden");
            popover.classList.remove("is-closing");
          }
        }, 110);
      }
    }
  }

  trigger.addEventListener("click", (event) => {
    event.stopPropagation();
    setOpen(!open);
  });

  trigger.addEventListener("keydown", (event) => {
    if (event.key === "ArrowDown" && !open) {
      event.preventDefault();
      setOpen(true, { focusTrack: true });
    }
  });

  trackEl.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
    trackEl.focus({ preventScroll: true });
    activePointerId = event.pointerId;
    trackEl.setPointerCapture(event.pointerId);
    dragPos = posFromClientX(event.clientX);
    render();
  });

  trackEl.addEventListener("pointermove", (event) => {
    if (activePointerId !== event.pointerId) return;
    dragPos = posFromClientX(event.clientX);
    render();
  });

  trackEl.addEventListener("pointerup", (event) => {
    if (activePointerId !== event.pointerId) return;
    activePointerId = null;
    const finalPos = posFromClientX(event.clientX);
    dragPos = null;
    if (trackEl.hasPointerCapture(event.pointerId)) {
      trackEl.releasePointerCapture(event.pointerId);
    }
    commitIndex(Math.round(finalPos));
    render();
  });

  const clearDrag = (event) => {
    if (activePointerId !== event.pointerId) return;
    activePointerId = null;
    dragPos = null;
    render();
  };
  trackEl.addEventListener("pointercancel", clearDrag);
  trackEl.addEventListener("lostpointercapture", clearDrag);

  trackEl.addEventListener("keydown", (event) => {
    const idx = levelIndex(currentLevel);
    if (event.key === "ArrowLeft" || event.key === "ArrowDown") {
      event.preventDefault();
      commitIndex(idx - 1);
    } else if (event.key === "ArrowRight" || event.key === "ArrowUp") {
      event.preventDefault();
      commitIndex(idx + 1);
    } else if (event.key === "Home") {
      event.preventDefault();
      commitIndex(0);
    } else if (event.key === "End") {
      event.preventDefault();
      commitIndex(levels.length - 1);
    }
  });

  popover.addEventListener("keydown", (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      setOpen(false);
      trigger.focus({ preventScroll: true });
    }
  });

  document.addEventListener("pointerdown", (event) => {
    if (!open) return;
    if (root.contains(event.target)) return;
    setOpen(false);
  });

  render();

  return {
    setLevel(level, nextLevels, nextModelName) {
      if (Array.isArray(nextLevels)) {
        const next = sortThinkingLevels(nextLevels);
        levels = next.length ? next : ["off"];
      }
      if (typeof nextModelName === "string") modelName = nextModelName;
      currentLevel = pickThinkingLevel(level, levels);
      if (levels.length <= 1 && open) setOpen(false);
      render();
    },
    isOpen() {
      return open;
    },
    close() {
      setOpen(false);
    },
    refreshTheme() {
      render();
    },
  };
}
