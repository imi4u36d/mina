// MIMI ThinkingSlider: 5-stop continuous spectrum draggable thinking selector.

import { iconSvg } from "./icons.js";

export const THINKING_STOPS = [
  { id: "off", index: 0, label: "关", detail: "直接作答" },
  { id: "low", index: 1, label: "低", detail: "轻量推理" },
  { id: "medium", index: 2, label: "中", detail: "平衡思考" },
  { id: "high", index: 3, label: "高", detail: "深度推理" },
  { id: "xhigh", index: 4, label: "极高", detail: "全力推理" },
];

const MAX_INDEX = 4;
const EDGE_PAD = 8;

function rgb(hex) {
  return { r: (hex >> 16) & 0xff, g: (hex >> 8) & 0xff, b: hex & 0xff };
}

function lerp(a, b, t) {
  return a + (b - a) * t;
}

function lerpRgb(a, b, t) {
  return {
    r: Math.round(lerp(a.r, b.r, t)),
    g: Math.round(lerp(a.g, b.g, t)),
    b: Math.round(lerp(a.b, b.b, t)),
  };
}

function rgba(c, alpha) {
  const clamped = Math.max(0, Math.min(1, alpha));
  return `rgba(${c.r}, ${c.g}, ${c.b}, ${clamped.toFixed(3)})`;
}

const LIGHT_STOPS = [
  {
    start: rgb(0x38bdf8),
    mid: rgb(0x2dd4bf),
    end: rgb(0x0ea5e9),
    ink: rgb(0x7c8698),
    border: rgb(0x111827),
    glow: rgb(0x0ea5e9),
    fillAlpha: 0,
    borderAlpha: 0.085,
    glowAlpha: 0,
  },
  {
    start: rgb(0x38bdf8),
    mid: rgb(0x2dd4bf),
    end: rgb(0x0ea5e9),
    ink: rgb(0x0369a1),
    border: rgb(0x0ea5e9),
    glow: rgb(0x0ea5e9),
    fillAlpha: 0.72,
    borderAlpha: 0.42,
    glowAlpha: 0.18,
  },
  {
    start: rgb(0x38bdf8),
    mid: rgb(0x6366f1),
    end: rgb(0x4f46e5),
    ink: rgb(0x4338ca),
    border: rgb(0x4f46e5),
    glow: rgb(0x4f46e5),
    fillAlpha: 0.78,
    borderAlpha: 0.46,
    glowAlpha: 0.22,
  },
  {
    start: rgb(0x6366f1),
    mid: rgb(0xa855f7),
    end: rgb(0xec4899),
    ink: rgb(0xa21caf),
    border: rgb(0xec4899),
    glow: rgb(0xec4899),
    fillAlpha: 0.82,
    borderAlpha: 0.5,
    glowAlpha: 0.26,
  },
  {
    start: rgb(0x8b5cf6),
    mid: rgb(0xf43f5e),
    end: rgb(0xf97316),
    ink: rgb(0xc2410c),
    border: rgb(0xf97316),
    glow: rgb(0xf97316),
    fillAlpha: 0.88,
    borderAlpha: 0.55,
    glowAlpha: 0.3,
  },
];

const DARK_STOPS = [
  {
    start: rgb(0x38bdf8),
    mid: rgb(0x2dd4bf),
    end: rgb(0x5eead4),
    ink: rgb(0x979797),
    border: rgb(0xffffff),
    glow: rgb(0x38bdf8),
    fillAlpha: 0,
    borderAlpha: 0.09,
    glowAlpha: 0,
  },
  {
    start: rgb(0x38bdf8),
    mid: rgb(0x2dd4bf),
    end: rgb(0x5eead4),
    ink: rgb(0x7dd3fc),
    border: rgb(0x5eead4),
    glow: rgb(0x5eead4),
    fillAlpha: 0.68,
    borderAlpha: 0.44,
    glowAlpha: 0.2,
  },
  {
    start: rgb(0x38bdf8),
    mid: rgb(0x818cf8),
    end: rgb(0xa5b4fc),
    ink: rgb(0xa5b4fc),
    border: rgb(0xa5b4fc),
    glow: rgb(0xa5b4fc),
    fillAlpha: 0.74,
    borderAlpha: 0.48,
    glowAlpha: 0.24,
  },
  {
    start: rgb(0x818cf8),
    mid: rgb(0xc084fc),
    end: rgb(0xf472b6),
    ink: rgb(0xf0abfc),
    border: rgb(0xf472b6),
    glow: rgb(0xf472b6),
    fillAlpha: 0.8,
    borderAlpha: 0.52,
    glowAlpha: 0.28,
  },
  {
    start: rgb(0xa78bfa),
    mid: rgb(0xfb7185),
    end: rgb(0xff9e44),
    ink: rgb(0xffb067),
    border: rgb(0xff9e44),
    glow: rgb(0xff9e44),
    fillAlpha: 0.86,
    borderAlpha: 0.58,
    glowAlpha: 0.34,
  },
];

function sampleVisual(pos, isDark) {
  const clamped = Math.max(0, Math.min(MAX_INDEX, pos));
  const i = Math.min(MAX_INDEX, Math.floor(clamped));
  const j = Math.min(MAX_INDEX, i + 1);
  const t = clamped - i;
  const table = isDark ? DARK_STOPS : LIGHT_STOPS;
  const a = table[i];
  const b = table[j];

  const start = lerpRgb(a.start, b.start, t);
  const mid = lerpRgb(a.mid, b.mid, t);
  const end = lerpRgb(a.end, b.end, t);
  const ink = lerpRgb(a.ink, b.ink, t);
  const border = lerpRgb(a.border, b.border, t);
  const glow = lerpRgb(a.glow, b.glow, t);

  const fillAlpha = lerp(a.fillAlpha, b.fillAlpha, t);
  const borderAlpha = lerp(a.borderAlpha, b.borderAlpha, t);
  const glowAlpha = lerp(a.glowAlpha, b.glowAlpha, t);
  const isActive = clamped > 0.05;

  return {
    fillGradient: `linear-gradient(90deg, ${rgba(start, fillAlpha * 0.88)} 0%, ${rgba(
      mid,
      fillAlpha * 0.96
    )} 52%, ${rgba(end, fillAlpha)} 100%)`,
    handleColor: "rgba(255, 255, 255, 0.92)",
    inkColor: rgba(ink, 1),
    borderColor: rgba(border, borderAlpha),
    glowShadow:
      glowAlpha > 0.005
        ? `0 2px 12px -4px ${rgba(glow, glowAlpha)}, inset 0 1px 0 rgba(255, 255, 255, ${
            isDark ? "0.10" : "0.55"
          })`
        : "none",
    dotColor: rgba(isActive ? end : ink, isActive ? 1 : 0.65),
    isActive,
  };
}

function stopIndexFromLevel(level) {
  const normalized = String(level || "off").toLowerCase();
  if (!normalized || normalized === "off" || normalized === "none") return 0;
  if (normalized === "minimal" || normalized === "low") return 1;
  if (normalized === "medium") return 2;
  if (normalized === "high") return 3;
  if (normalized === "xhigh" || normalized === "max") return 4;
  return 2;
}

function resolvePiLevel(stopId, availableLevels) {
  const levels = Array.isArray(availableLevels) && availableLevels.length
    ? availableLevels.map((l) => String(l).toLowerCase())
    : ["off", "minimal", "low", "medium", "high", "xhigh"];
  const candidates = {
    off: ["off", "none"],
    low: ["low", "minimal", "medium"],
    medium: ["medium", "low", "high"],
    high: ["high", "medium", "xhigh", "max"],
    xhigh: ["xhigh", "max", "high"],
  }[stopId] || [stopId];
  for (const candidate of candidates) {
    if (levels.includes(candidate)) return candidate;
  }
  return stopId;
}

export function createThinkingSlider({ container, onChange, onOpenSession }) {
  let open = false;
  let currentLevel = "off";
  let availableLevels = [];
  let contextText = "上下文 --";
  let dragPos = null;
  let activePointerId = null;

  const root = document.createElement("div");
  root.className = "thinking-anchor";

  const trigger = document.createElement("button");
  trigger.type = "button";
  trigger.className = "thinking-trigger composer-tray-btn";
  trigger.setAttribute("aria-expanded", "false");
  trigger.setAttribute("aria-haspopup", "dialog");
  trigger.innerHTML = `${iconSvg("spark", { size: 11.5, className: "thinking-trigger-icon" })}<span class="thinking-trigger-label">关</span>`;

  const popover = document.createElement("div");
  popover.className = "thinking-popover glass-panel hidden";
  popover.setAttribute("role", "dialog");
  popover.setAttribute("aria-label", "思考深度");

  popover.innerHTML = `
    <div class="thinking-pop-head">
      <span class="thinking-pop-title">
        <span class="thinking-pop-dot"></span>
        <span>思考深度</span>
      </span>
      <span class="thinking-pop-value">
        <strong class="thinking-pop-name"></strong>
        <span class="thinking-pop-detail"></span>
      </span>
    </div>
    <div class="thinking-track" role="slider" tabindex="0" aria-label="思考深度" aria-valuemin="0" aria-valuemax="4">
      <div class="thinking-fill" aria-hidden="true">
        <span class="thinking-sheen hidden"></span>
      </div>
      <div class="thinking-marks" aria-hidden="true">
        <span style="left: 25%"></span>
        <span style="left: 50%"></span>
        <span style="left: 75%"></span>
      </div>
      <span class="thinking-handle hidden" aria-hidden="true"></span>
    </div>
    <div class="thinking-stops"></div>
    <div class="thinking-pop-foot">
      <div class="thinking-pop-divider"></div>
      <button type="button" class="thinking-context-btn">
        <span class="thinking-context-left">${iconSvg("sliders", { size: 12, className: "thinking-context-icon" })}<span class="thinking-context-text">上下文 --</span></span>
        ${iconSvg("chevronRight", { size: 11, className: "thinking-context-chevron" })}
      </button>
    </div>
  `;

  root.append(trigger, popover);
  container.appendChild(root);

  const triggerLabel = trigger.querySelector(".thinking-trigger-label");
  const dotEl = popover.querySelector(".thinking-pop-dot");
  const nameEl = popover.querySelector(".thinking-pop-name");
  const detailEl = popover.querySelector(".thinking-pop-detail");
  const trackEl = popover.querySelector(".thinking-track");
  const fillEl = popover.querySelector(".thinking-fill");
  const sheenEl = popover.querySelector(".thinking-sheen");
  const handleEl = popover.querySelector(".thinking-handle");
  const stopsEl = popover.querySelector(".thinking-stops");
  const contextBtn = popover.querySelector(".thinking-context-btn");
  const contextTextEl = popover.querySelector(".thinking-context-text");

  const stopButtons = THINKING_STOPS.map((stop, idx) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "thinking-stop-btn";
    btn.textContent = stop.label;
    btn.style.textAlign =
      idx === 0 ? "left" : idx === THINKING_STOPS.length - 1 ? "right" : "center";
    btn.addEventListener("click", () => commitIndex(stop.index));
    stopsEl.appendChild(btn);
    return btn;
  });

  function isDark() {
    return document.documentElement.classList.contains("dark");
  }

  function render() {
    const committedIndex = stopIndexFromLevel(currentLevel);
    const committedMeta = THINKING_STOPS[committedIndex];
    const visualPos = dragPos ?? committedIndex;
    const displayIndex = Math.max(0, Math.min(MAX_INDEX, Math.round(visualPos)));
    const displayMeta = THINKING_STOPS[displayIndex];
    const pct = (visualPos / MAX_INDEX) * 100;
    const dark = isDark();
    const visual = sampleVisual(visualPos, dark);

    trigger.classList.toggle("is-on", committedIndex > 0);
    trigger.classList.toggle("is-open", open);
    trigger.setAttribute("aria-expanded", open ? "true" : "false");
    trigger.title = `思考深度：${committedMeta.label}（${committedMeta.detail}）`;
    triggerLabel.textContent =
      committedIndex === 0 ? "思考" : committedMeta.label;

    dotEl.style.backgroundColor = visual.dotColor;
    dotEl.style.boxShadow = visual.isActive
      ? `0 0 8px ${visual.dotColor}`
      : "none";
    nameEl.textContent = displayMeta.label;
    nameEl.style.color = visual.inkColor;
    detailEl.textContent = displayMeta.detail;

    trackEl.classList.toggle("is-dragging", dragPos !== null);
    trackEl.setAttribute("aria-valuenow", String(displayIndex));
    trackEl.setAttribute("aria-valuetext", displayMeta.label);
    trackEl.style.borderColor = visual.borderColor;
    trackEl.style.boxShadow = visual.glowShadow;

    fillEl.style.width = `${pct}%`;
    fillEl.style.background = visual.fillGradient;
    fillEl.style.boxShadow = visual.isActive
      ? `inset 0 1px 0 rgba(255, 255, 255, ${dark ? "0.18" : "0.68"})`
      : "none";
    sheenEl.classList.toggle("hidden", displayIndex < 3);

    const showHandle = visualPos > 0.02 || dragPos !== null;
    handleEl.classList.toggle("hidden", !showHandle);
    if (showHandle) {
      handleEl.style.left = `clamp(3px, calc(${pct}% - 2px), calc(100% - 7px))`;
      handleEl.style.backgroundColor = visual.handleColor;
    }

    stopButtons.forEach((btn, idx) => {
      const active = idx === displayIndex;
      btn.classList.toggle("is-active", active);
      btn.style.color = active ? visual.inkColor : "";
    });

    contextTextEl.textContent = contextText;
  }

  function posFromClientX(clientX) {
    const rect = trackEl.getBoundingClientRect();
    const usable = Math.max(1, rect.width - EDGE_PAD * 2);
    const ratio = (clientX - (rect.left + EDGE_PAD)) / usable;
    return Math.max(0, Math.min(1, ratio)) * MAX_INDEX;
  }

  function commitIndex(nextIndex) {
    const clamped = Math.max(0, Math.min(MAX_INDEX, nextIndex));
    const targetStop = THINKING_STOPS[clamped];
    const nextLevel = resolvePiLevel(targetStop.id, availableLevels);
    if (nextLevel === currentLevel && clamped === stopIndexFromLevel(currentLevel)) {
      return;
    }
    currentLevel = nextLevel;
    render();
    onChange?.(nextLevel);
  }

  function setOpen(next) {
    const target = Boolean(next);
    if (target === open) return;
    open = target;
    if (open) {
      popover.classList.remove("hidden");
      popover.classList.remove("is-closing");
      render();
    } else {
      activePointerId = null;
      dragPos = null;
      popover.classList.add("hidden");
      render();
    }
  }

  trigger.addEventListener("click", (event) => {
    event.stopPropagation();
    setOpen(!open);
  });

  trackEl.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    event.preventDefault();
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
    const idx = stopIndexFromLevel(currentLevel);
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
      commitIndex(MAX_INDEX);
    }
  });

  contextBtn.addEventListener("click", () => {
    setOpen(false);
    onOpenSession?.();
  });

  document.addEventListener("pointerdown", (event) => {
    if (!open) return;
    if (root.contains(event.target)) return;
    setOpen(false);
  });

  render();

  return {
    setLevel(level, levels) {
      if (Array.isArray(levels)) availableLevels = levels;
      currentLevel = level || "off";
      render();
    },
    setContextLabel(text) {
      contextText = text || "上下文 --";
      contextTextEl.textContent = contextText;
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
