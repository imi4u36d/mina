import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { useTranslation } from "react-i18next";

import { isImageModel, isSpeechModel } from "../lib/capabilities";
import { cx, shortModel } from "../lib/format";
import {
  THINKING_LEVELS,
  THINKING_MAX_INDEX,
  thinkingLevelFromIndex,
  thinkingLevelFromSettings,
  thinkingLevelIndex,
  thinkingLevelToSettings,
} from "../lib/thinking";
import type { EngineView, ModelRow, Settings } from "../lib/types";
import { Icon } from "./Icon";
import { useClickOutside, useOverlayEscape, usePresence } from "./ui";
import "./ModelThinkingPicker.css";

const EDGE_PAD = 13;
const PANEL_EXIT_MS = 130;
const PENDING_FALLBACK_MS = 1600;
const BURST_DURATION_MS = 900;

interface ParticleSpec {
  x: number;
  y: number;
  size: number;
  alpha: number;
  blur: number;
  dx: number;
  dy: number;
  duration: number;
  delay: number;
}

const HIGHLIGHT_PARTICLES: ParticleSpec[] = [
  { x: 13, y: 52, size: 2.2, alpha: 0.34, blur: 0.3, dx: 3, dy: -1, duration: 4.6, delay: -1.2 },
  { x: 18, y: 32, size: 2.8, alpha: 0.74, blur: 0, dx: -2, dy: 2, duration: 3.8, delay: -2.3 },
  { x: 22, y: 64, size: 1.5, alpha: 0.42, blur: 0.2, dx: 4, dy: -2, duration: 4.2, delay: -0.6 },
  { x: 28, y: 42, size: 1.8, alpha: 0.38, blur: 0, dx: -3, dy: 1, duration: 3.4, delay: -1.8 },
  { x: 32, y: 55, size: 2.3, alpha: 0.62, blur: 0.15, dx: 2, dy: -2, duration: 4.7, delay: -1.4 },
  { x: 36, y: 71, size: 3.4, alpha: 0.86, blur: 0, dx: 2, dy: -3, duration: 4.9, delay: -2.8 },
  { x: 43, y: 57, size: 2.4, alpha: 0.62, blur: 0.2, dx: -3, dy: 2, duration: 3.7, delay: -1.1 },
  { x: 50, y: 31, size: 2, alpha: 0.55, blur: 0.25, dx: 2, dy: 2, duration: 6.4, delay: -3.1 },
  { x: 55, y: 72, size: 2.8, alpha: 0.88, blur: 0, dx: -2, dy: -2, duration: 4.1, delay: -2 },
  { x: 63, y: 49, size: 1.8, alpha: 0.46, blur: 0.15, dx: 4, dy: 1, duration: 5.2, delay: -1.5 },
  { x: 70, y: 60, size: 3, alpha: 0.74, blur: 0, dx: -4, dy: -2, duration: 3.9, delay: -0.9 },
  { x: 74, y: 66, size: 2.1, alpha: 0.68, blur: 0, dx: -2, dy: 1, duration: 3.5, delay: -2.2 },
  { x: 77, y: 35, size: 1.8, alpha: 0.52, blur: 0, dx: 2, dy: 2, duration: 4.8, delay: -2.6 },
  { x: 82, y: 71, size: 3.2, alpha: 0.9, blur: 0, dx: -2, dy: -3, duration: 4.4, delay: -1.7 },
  { x: 88, y: 56, size: 2.6, alpha: 0.76, blur: 0.1, dx: 2, dy: -2, duration: 3.6, delay: -2.4 },
  { x: 92, y: 39, size: 2.2, alpha: 0.6, blur: 0.2, dx: -3, dy: 2, duration: 5.1, delay: -0.4 },
  { x: 96, y: 64, size: 1.8, alpha: 0.58, blur: 0, dx: -2, dy: -1, duration: 4.3, delay: -2.9 },
];

const BURST_COLORS = ["#8cc8ff", "#b487ff", "#ffffff", "#6ea6ff"];
const BURST_PARTICLES = Array.from({ length: 16 }, (_, index) => {
  const angle = Math.PI * (0.08 + (0.84 * index) / 15);
  const radius = 17 + (index % 4) * 5;
  return {
    dx: -(Math.cos(angle) * radius),
    dy: -(Math.sin(angle) * radius) - 4,
    size: 2.2 + (index % 5) * 0.65,
    delay: (index % 6) * 14,
    color: BURST_COLORS[index % BURST_COLORS.length],
  };
});

interface MorphItem {
  value: string;
  label: string;
}

interface ModelOption {
  engine: EngineView;
  model: ModelRow;
  loaded: boolean;
}

interface DragState {
  pointerId: number;
  startX: number;
  left: number;
  width: number;
}

function prefersReducedMotion(): boolean {
  if (typeof document === "undefined") return false;
  return (
    document.documentElement.classList.contains("reduce-motion") ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function particleStyle(particle: ParticleSpec): CSSProperties {
  return {
    "--cmp-x": `${particle.x}%`,
    "--cmp-y": `${particle.y}%`,
    "--cmp-size": `${(particle.size * 1.12).toFixed(2)}px`,
    "--cmp-alpha": Math.min(0.96, particle.alpha + 0.08).toFixed(2),
    "--cmp-blur": `${particle.blur}px`,
    "--cmp-dx": `${particle.dx}px`,
    "--cmp-dy": `${particle.dy}px`,
    "--cmp-duration": `${particle.duration}s`,
    "--cmp-delay": `${particle.delay}s`,
  } as CSSProperties;
}

function MorphLayers({
  items,
  value,
  className,
  center = false,
  fit = true,
}: {
  items: readonly MorphItem[];
  value: string;
  className?: string;
  center?: boolean;
  fit?: boolean;
}) {
  const containerRef = useRef<HTMLSpanElement>(null);
  const [width, setWidth] = useState<number | undefined>(undefined);
  const activeLabel = items.find((item) => item.value === value)?.label ?? "";

  const measure = useCallback(() => {
    if (!fit) return;
    const container = containerRef.current;
    const active = container?.querySelector<HTMLElement>('[data-active="true"]');
    if (!active) return;
    const next = active.getBoundingClientRect().width;
    if (next <= 0) return;
    setWidth((previous) => (previous === next ? previous : next));
  }, [fit]);

  useLayoutEffect(() => {
    if (!fit) {
      setWidth(undefined);
      return;
    }
    measure();
  }, [activeLabel, fit, measure, value]);

  useEffect(() => {
    if (!fit || typeof ResizeObserver === "undefined") return;
    const container = containerRef.current;
    if (!container) return;
    const observer = new ResizeObserver(measure);
    observer.observe(container.parentElement ?? container);
    return () => observer.disconnect();
  }, [fit, measure]);

  return (
    <span
      ref={containerRef}
      className={cx("cmp-morph", center && "cmp-morph--center", className)}
      style={fit && width !== undefined ? { width: `${width}px` } : undefined}
      aria-hidden="true"
    >
      <span className="cmp-morph-sizer">{activeLabel}</span>
      {items.map((item) => (
        <span
          key={item.value}
          className="cmp-morph-item"
          data-active={String(item.value === value)}
        >
          {item.label}
        </span>
      ))}
    </span>
  );
}

export function ModelThinkingPicker({
  open,
  onOpenChange,
  engines,
  engineId,
  value,
  onPick,
  onGoProviders,
  onOpenParams,
  thinkingMode,
  reasoningEffort,
  onThinkingChange,
  switchingModel = false,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  engines: EngineView[];
  engineId?: string | null;
  value?: string | null;
  onPick: (engine: EngineView, model: ModelRow) => void;
  onGoProviders?: () => void;
  onOpenParams: () => void;
  thinkingMode: Settings["thinkingMode"];
  reasoningEffort: Settings["reasoningEffort"];
  onThinkingChange: (
    mode: Settings["thinkingMode"],
    effort?: Settings["reasoningEffort"],
  ) => void;
  switchingModel?: boolean;
}) {
  const { t } = useTranslation();
  const popoverId = useId();
  const { mounted, state: presenceState } = usePresence(open, PANEL_EXIT_MS);
  const [view, setView] = useState<"slider" | "list">("slider");
  const [query, setQuery] = useState("");
  const [dragIndex, setDragIndex] = useState<number | null>(null);
  const [pendingIndex, setPendingIndex] = useState<number | null>(null);
  const [hoverIndex, setHoverIndex] = useState<number | null>(null);
  const [keyboardFocused, setKeyboardFocused] = useState(false);
  const [fieldWidth, setFieldWidth] = useState(0);
  const [burstId, setBurstId] = useState(0);
  const [announcement, setAnnouncement] = useState("");
  const currentLevel = thinkingLevelFromSettings(thinkingMode, reasoningEffort);
  const committedIndex = thinkingLevelIndex(currentLevel);
  const displayIndex = dragIndex ?? pendingIndex ?? committedIndex;
  const displayLevel = THINKING_LEVELS[displayIndex];
  const highlighted = displayIndex === THINKING_LEVELS.length - 1;
  const modelText = value ? shortModel(value) : t("chat.pickModel");
  const dragging = dragIndex !== null;

  const stageRef = useRef<HTMLDivElement>(null);
  const sliderViewRef = useRef<HTMLElement>(null);
  const listViewRef = useRef<HTMLElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const sliderRef = useRef<HTMLDivElement>(null);
  const fieldRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const modelListRef = useRef<HTMLDivElement>(null);
  const initialHeightRef = useRef(true);
  const previousOpenRef = useRef(open);
  const restoreFocusRef = useRef(false);
  const lastPointerAtRef = useRef(0);
  const previousCommittedRef = useRef(committedIndex);
  const previousDisplayRef = useRef(committedIndex);
  const pendingTimerRef = useRef<number | null>(null);
  const burstTimerRef = useRef<number | null>(null);
  const sliderFrameRef = useRef<number | null>(null);
  const sliderPositionRef = useRef(committedIndex);
  const sliderTargetRef = useRef(committedIndex);
  const dragRef = useRef<DragState | null>(null);
  const dragIndexRef = useRef<number | null>(null);
  const pendingIndexRef = useRef<number | null>(null);
  const committedIndexRef = useRef(committedIndex);
  const displayIndexRef = useRef(displayIndex);
  const fieldWidthRef = useRef(0);
  const wheelStateRef = useRef({ accumulated: 0, lastTime: 0 });
  const commitRef = useRef<(index: number) => void>(() => {});
  const cancelDragRef = useRef<() => void>(() => {});

  committedIndexRef.current = committedIndex;
  pendingIndexRef.current = pendingIndex;
  displayIndexRef.current = displayIndex;

  const allModels = useMemo<ModelOption[]>(
    () =>
      engines.flatMap((engine) =>
        engine.models
          .filter((model) => !isImageModel(model) && !isSpeechModel(model))
          .map((model) => ({
            engine,
            model,
            loaded:
              engine.runtime.model === model.id ||
              engine.runtime.loadedModels.includes(model.id),
          })),
      ),
    [engines],
  );

  const filteredModels = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return allModels;
    return allModels.filter(({ engine, model }) =>
      [model.id, model.name, engine.id, engine.name].some((field) =>
        field.toLowerCase().includes(needle),
      ),
    );
  }, [allModels, query]);

  const modelMorphItems = useMemo<MorphItem[]>(() => {
    const labels = Array.from(
      new Set([modelText, ...allModels.map(({ model }) => shortModel(model.id))]),
    );
    return labels.map((label) => ({ value: label, label }));
  }, [allModels, modelText]);

  const effortMorphItems: MorphItem[] = THINKING_LEVELS.map((level) => ({
    value: level.id,
    label: level.label,
  }));

  const selectedVisible = filteredModels.some(
    ({ engine, model }) =>
      value === model.id && (!engineId || engine.id === engineId),
  );

  const requestClose = useCallback(
    (restoreFocus: boolean) => {
      restoreFocusRef.current = restoreFocus;
      onOpenChange(false);
    },
    [onOpenChange],
  );

  const closeFromKeyboard = useCallback(() => {
    requestClose(true);
  }, [requestClose]);

  useOverlayEscape(open, closeFromKeyboard);

  const handleOutsidePointer = useCallback(() => {
    if (open) requestClose(false);
  }, [open, requestClose]);

  const rootRef = useClickOutside<HTMLDivElement>(handleOutsidePointer);

  const announceLevel = useCallback(
    (index: number) => {
      const level = THINKING_LEVELS[index];
      setAnnouncement(
        t("chat.thinkingLevelTitle", { label: level.label, detail: level.detail }),
      );
    },
    [t],
  );

  const applySliderPosition = useCallback((position: number) => {
    const clamped = clamp(position, 0, THINKING_MAX_INDEX);
    sliderPositionRef.current = clamped;
    const width = fieldWidthRef.current;
    if (!width) return;
    const x = EDGE_PAD + (clamped / THINKING_MAX_INDEX) * Math.max(0, width - EDGE_PAD * 2);
    const field = fieldRef.current;
    field?.style.setProperty("--cmp-fill-x", `${x}px`);
    field?.style.setProperty("--cmp-thumb-x", `${x}px`);
  }, []);

  const animateSliderTo = useCallback(
    (target: number) => {
      const clamped = clamp(target, 0, THINKING_MAX_INDEX);
      if (sliderFrameRef.current !== null && sliderTargetRef.current === clamped) return;
      if (sliderFrameRef.current !== null) {
        window.cancelAnimationFrame(sliderFrameRef.current);
        sliderFrameRef.current = null;
      }
      sliderTargetRef.current = clamped;
      if (
        prefersReducedMotion() ||
        Math.abs(sliderPositionRef.current - clamped) < 0.001
      ) {
        sliderPositionRef.current = clamped;
        applySliderPosition(clamped);
        return;
      }

      let velocity = 0;
      let lastTime = performance.now();
      const stiffness = (2 * Math.PI / 0.218) ** 2;
      const damping = 2 * 0.52 * Math.sqrt(stiffness);

      const step = (now: number) => {
        if (prefersReducedMotion()) {
          sliderPositionRef.current = clamped;
          applySliderPosition(clamped);
          sliderFrameRef.current = null;
          return;
        }
        const elapsed = Math.min(0.032, Math.max(0.001, (now - lastTime) / 1000));
        lastTime = now;
        const slice = elapsed / 4;
        for (let iteration = 0; iteration < 4; iteration += 1) {
          const acceleration =
            -stiffness * (sliderPositionRef.current - clamped) - damping * velocity;
          velocity += acceleration * slice;
          sliderPositionRef.current += velocity * slice;
        }
        if (
          Math.abs(sliderPositionRef.current - clamped) < 0.002 &&
          Math.abs(velocity) < 0.02
        ) {
          sliderPositionRef.current = clamped;
          applySliderPosition(clamped);
          sliderFrameRef.current = null;
          return;
        }
        applySliderPosition(sliderPositionRef.current);
        sliderFrameRef.current = window.requestAnimationFrame(step);
      };

      sliderFrameRef.current = window.requestAnimationFrame(step);
    },
    [applySliderPosition],
  );

  const clearPendingTimer = useCallback(() => {
    if (pendingTimerRef.current !== null) {
      window.clearTimeout(pendingTimerRef.current);
      pendingTimerRef.current = null;
    }
  }, []);

  const schedulePendingFallback = useCallback(
    (target: number) => {
      clearPendingTimer();
      pendingTimerRef.current = window.setTimeout(() => {
        pendingTimerRef.current = null;
        if (pendingIndexRef.current !== target) return;
        pendingIndexRef.current = null;
        setPendingIndex(null);
        animateSliderTo(committedIndexRef.current);
        announceLevel(committedIndexRef.current);
      }, PENDING_FALLBACK_MS);
    },
    [announceLevel, animateSliderTo, clearPendingTimer],
  );

  const commitLevel = useCallback(
    (index: number) => {
      const next = clamp(Math.round(index), 0, THINKING_MAX_INDEX);
      const committed = committedIndexRef.current;
      const pending = pendingIndexRef.current;

      if (next === committed) {
        if (pending !== null && pending !== committed) {
          const settings = thinkingLevelToSettings(thinkingLevelFromIndex(committed));
          onThinkingChange(settings.mode, settings.effort);
        }
        clearPendingTimer();
        pendingIndexRef.current = null;
        setPendingIndex(null);
      } else {
        pendingIndexRef.current = next;
        setPendingIndex(next);
        schedulePendingFallback(next);
        const settings = thinkingLevelToSettings(thinkingLevelFromIndex(next));
        onThinkingChange(settings.mode, settings.effort);
      }

      animateSliderTo(next);
      announceLevel(next);
    },
    [announceLevel, animateSliderTo, clearPendingTimer, onThinkingChange, schedulePendingFallback],
  );

  commitRef.current = commitLevel;

  const cancelDrag = useCallback(() => {
    const activeDrag = dragRef.current;
    if (!activeDrag) return;
    dragRef.current = null;
    if (sliderRef.current?.hasPointerCapture(activeDrag.pointerId)) {
      sliderRef.current.releasePointerCapture(activeDrag.pointerId);
    }
    dragIndexRef.current = null;
    setDragIndex(null);
    setHoverIndex(null);
    const target = pendingIndexRef.current ?? committedIndexRef.current;
    announceLevel(target);
    animateSliderTo(target);
  }, [animateSliderTo, announceLevel]);

  cancelDragRef.current = cancelDrag;

  useEffect(() => {
    if (!open) return;
    setView("slider");
    setQuery("");
    setHoverIndex(null);
    setDragIndex(null);
    clearPendingTimer();
    pendingIndexRef.current = null;
    setPendingIndex(null);
    dragIndexRef.current = null;
    initialHeightRef.current = true;
  }, [clearPendingTimer, open]);

  useLayoutEffect(() => {
    if (!mounted || !open) return;
    const target = view === "slider" ? sliderViewRef.current : listViewRef.current;
    const stage = stageRef.current;
    if (!target || !stage) return;
    const height = target.offsetHeight;
    if (!height) return;
    if (initialHeightRef.current) {
      stage.style.transition = "none";
      stage.style.height = `${height}px`;
      void stage.offsetHeight;
      stage.style.transition = "";
      initialHeightRef.current = false;
    } else {
      stage.style.height = `${height}px`;
    }
  }, [mounted, open, query, view]);

  useEffect(() => {
    if (!open || !mounted) return;
    const frame = window.requestAnimationFrame(() => {
      if (view === "slider") {
        sliderRef.current?.focus({ preventScroll: true });
        if (performance.now() - lastPointerAtRef.current >= 450) {
          setKeyboardFocused(true);
        }
      } else {
        searchRef.current?.focus({ preventScroll: true });
      }
    });
    return () => window.cancelAnimationFrame(frame);
  }, [mounted, open, view]);

  useEffect(() => {
    const wasOpen = previousOpenRef.current;
    previousOpenRef.current = open;
    if (open || !wasOpen) return;
    if (!restoreFocusRef.current) return;
    restoreFocusRef.current = false;
    const frame = window.requestAnimationFrame(() => {
      triggerRef.current?.focus({ preventScroll: true });
    });
    return () => window.cancelAnimationFrame(frame);
  }, [open]);

  useEffect(() => {
    if (previousCommittedRef.current === committedIndex) return;
    previousCommittedRef.current = committedIndex;
    clearPendingTimer();
    pendingIndexRef.current = null;
    setPendingIndex(null);
    if (dragRef.current) return;
    animateSliderTo(committedIndex);
  }, [animateSliderTo, clearPendingTimer, committedIndex]);

  useEffect(() => {
    if (displayIndex === THINKING_LEVELS.length - 1 && previousDisplayRef.current !== displayIndex) {
      if (!prefersReducedMotion()) {
        setBurstId((current) => current + 1);
      }
    }
    previousDisplayRef.current = displayIndex;
  }, [displayIndex]);

  useEffect(() => {
    if (!burstId) return;
    if (burstTimerRef.current !== null) window.clearTimeout(burstTimerRef.current);
    burstTimerRef.current = window.setTimeout(() => {
      burstTimerRef.current = null;
      setBurstId(0);
    }, BURST_DURATION_MS);
    return () => {
      if (burstTimerRef.current !== null) {
        window.clearTimeout(burstTimerRef.current);
        burstTimerRef.current = null;
      }
    };
  }, [burstId]);

  useEffect(() => {
    if (!mounted || !open) return;
    const field = fieldRef.current;
    if (!field) return;
    const measure = () => {
      const width = field.clientWidth;
      fieldWidthRef.current = width;
      setFieldWidth(width);
      applySliderPosition(sliderPositionRef.current);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(measure);
    observer.observe(field);
    return () => observer.disconnect();
  }, [applySliderPosition, mounted, open]);

  useEffect(() => {
    if (!mounted || !open) return;
    const width = fieldRef.current?.clientWidth ?? 0;
    fieldWidthRef.current = width;
    setFieldWidth(width);
    applySliderPosition(sliderPositionRef.current);
  }, [applySliderPosition, mounted, open, view]);

  useEffect(() => {
    if (!open || !mounted) return;
    const slider = sliderRef.current;
    if (!slider) return;
    const onWheel = (event: WheelEvent) => {
      if (dragRef.current) return;
      event.preventDefault();
      event.stopPropagation();
      const dominant =
        Math.abs(event.deltaX) > Math.abs(event.deltaY) ? event.deltaX : -event.deltaY;
      const delta =
        event.deltaMode === WheelEvent.DOM_DELTA_LINE ? dominant * 30 : dominant;
      if (!delta) return;
      const wheel = wheelStateRef.current;
      if (
        event.timeStamp - wheel.lastTime > 160 ||
        Math.sign(delta) !== Math.sign(wheel.accumulated)
      ) {
        wheel.accumulated = 0;
      }
      wheel.lastTime = event.timeStamp;
      wheel.accumulated += delta;
      if (Math.abs(wheel.accumulated) < 30) return;
      const direction = Math.sign(wheel.accumulated);
      wheel.accumulated -= 30 * direction;
      const current = displayIndexRef.current;
      const target = clamp(current + direction, 0, THINKING_MAX_INDEX);
      if (target === current) return;
      setHoverIndex(null);
      commitRef.current(target);
    };
    slider.addEventListener("wheel", onWheel, { passive: false });
    return () => slider.removeEventListener("wheel", onWheel);
  }, [mounted, open]);

  useEffect(() => {
    if (!dragging) return;
    const onEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopImmediatePropagation();
      cancelDragRef.current();
    };
    window.addEventListener("keydown", onEscape, true);
    return () => window.removeEventListener("keydown", onEscape, true);
  }, [dragging]);

  useEffect(
    () => () => {
      if (sliderFrameRef.current !== null) window.cancelAnimationFrame(sliderFrameRef.current);
      clearPendingTimer();
      if (burstTimerRef.current !== null) window.clearTimeout(burstTimerRef.current);
    },
    [clearPendingTimer],
  );

  const positionFromClientX = useCallback((clientX: number, drag: DragState) => {
    const left = drag.left + EDGE_PAD;
    const right = drag.left + drag.width - EDGE_PAD;
    const width = Math.max(1, right - left);
    const ratio = clamp((clientX - left) / width, 0, 1);
    return ratio * THINKING_MAX_INDEX;
  }, []);

  const handleSliderPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0 || !open) return;
    event.preventDefault();
    if (sliderFrameRef.current !== null) {
      window.cancelAnimationFrame(sliderFrameRef.current);
      sliderFrameRef.current = null;
    }
    const field = fieldRef.current;
    if (!field) return;
    const rect = field.getBoundingClientRect();
    const drag: DragState = {
      pointerId: event.pointerId,
      startX: event.clientX,
      left: rect.left,
      width: rect.width,
    };
    dragRef.current = drag;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    event.currentTarget.focus({ preventScroll: true });
    setKeyboardFocused(false);
    setHoverIndex(null);
    const position = positionFromClientX(event.clientX, drag);
    const nearest = Math.round(position);
    dragIndexRef.current = nearest;
    setDragIndex(nearest);
    sliderPositionRef.current = position;
    sliderTargetRef.current = position;
    applySliderPosition(position);
  };

  const handleSliderPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (drag && event.pointerId === drag.pointerId) {
      event.preventDefault();
      const position = positionFromClientX(event.clientX, drag);
      sliderPositionRef.current = position;
      applySliderPosition(position);
      const nearest = Math.round(position);
      if (nearest !== dragIndexRef.current) {
        dragIndexRef.current = nearest;
        setDragIndex(nearest);
      }
      return;
    }
    if (event.pointerType === "touch" || event.buttons !== 0) return;
    const field = fieldRef.current;
    if (!field) return;
    const rect = field.getBoundingClientRect();
    const ratio = clamp(
      (event.clientX - (rect.left + EDGE_PAD)) / Math.max(1, rect.width - EDGE_PAD * 2),
      0,
      1,
    );
    setHoverIndex(Math.round(ratio * THINKING_MAX_INDEX));
  };

  const handleSliderPointerUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag || event.pointerId !== drag.pointerId) return;
    event.preventDefault();
    dragRef.current = null;
    const position = positionFromClientX(event.clientX, drag);
    sliderPositionRef.current = position;
    applySliderPosition(position);
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    dragIndexRef.current = null;
    setDragIndex(null);
    setHoverIndex(null);
    commitLevel(Math.round(position));
  };

  const handleSliderPointerCancel = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragRef.current || dragRef.current.pointerId !== event.pointerId) return;
    cancelDrag();
  };

  const handleSliderKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing || dragRef.current) return;
    setKeyboardFocused(true);
    const isRtl = getComputedStyle(event.currentTarget).direction === "rtl";
    let target = displayIndexRef.current;
    if (event.key === "ArrowLeft") {
      target += isRtl ? 1 : -1;
    } else if (event.key === "ArrowRight") {
      target += isRtl ? -1 : 1;
    } else if (event.key === "ArrowUp") {
      target += 1;
    } else if (event.key === "ArrowDown") {
      target -= 1;
    } else if (event.key === "Home" || event.key === "PageDown") {
      target = event.key === "Home" ? 0 : Math.max(0, target - 1);
    } else if (event.key === "End" || event.key === "PageUp") {
      target =
        event.key === "End" ? THINKING_MAX_INDEX : Math.min(THINKING_MAX_INDEX, target + 1);
    } else if (event.key === "Enter") {
      event.preventDefault();
      event.stopPropagation();
      requestClose(true);
      return;
    } else {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    setHoverIndex(null);
    const next = clamp(target, 0, THINKING_MAX_INDEX);
    if (next !== displayIndexRef.current) commitLevel(next);
  };

  const focusModelRow = (nextIndex: number) => {
    const rows = Array.from(
      modelListRef.current?.querySelectorAll<HTMLButtonElement>(".cmp-model-row") ?? [],
    );
    if (rows.length === 0) return;
    const bounded = clamp(nextIndex, 0, rows.length - 1);
    rows[bounded]?.focus({ preventScroll: false });
  };

  const handleSearchKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    const rows = Array.from(
      modelListRef.current?.querySelectorAll<HTMLButtonElement>(".cmp-model-row") ?? [],
    );
    if (rows.length === 0) return;
    if (event.key === "ArrowDown") {
      event.preventDefault();
      rows[0]?.focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      rows[rows.length - 1]?.focus();
    }
  };

  const handleModelListKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (!(event.target instanceof Element)) return;
    const row = event.target.closest<HTMLButtonElement>(".cmp-model-row");
    if (!row) return;
    const rows = Array.from(
      modelListRef.current?.querySelectorAll<HTMLButtonElement>(".cmp-model-row") ?? [],
    );
    const current = rows.indexOf(row);
    if (event.key === "ArrowDown") {
      event.preventDefault();
      focusModelRow((current + 1 + rows.length) % rows.length);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      focusModelRow((current - 1 + rows.length) % rows.length);
    } else if (event.key === "Home") {
      event.preventDefault();
      focusModelRow(0);
    } else if (event.key === "End") {
      event.preventDefault();
      focusModelRow(rows.length - 1);
    }
  };

  const handlePopoverKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab" || event.nativeEvent.isComposing) return;
    const root = event.currentTarget;
    const focusable = Array.from(
      root.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])',
      ),
    ).filter(
      (element) =>
        !element.closest("[inert], [hidden]") &&
        element.getClientRects().length > 0 &&
        element.tabIndex >= 0,
    );
    if (focusable.length === 0) {
      event.preventDefault();
      return;
    }
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && (document.activeElement === first || !root.contains(document.activeElement))) {
      event.preventDefault();
      last.focus({ preventScroll: true });
    } else if (
      !event.shiftKey &&
      (document.activeElement === last || !root.contains(document.activeElement))
    ) {
      event.preventDefault();
      first.focus({ preventScroll: true });
    }
  };

  const handleSelectModel = (engine: EngineView, model: ModelRow) => {
    const selected = value === model.id && (!engineId || engine.id === engineId);
    if (selected) {
      requestClose(true);
      return;
    }
    onPick(engine, model);
    setView("slider");
  };

  const handleTriggerClick = () => {
    if (open) {
      requestClose(true);
    } else {
      onOpenChange(true);
    }
  };

  const hoverX =
    hoverIndex === null || !fieldWidth
      ? EDGE_PAD
      : EDGE_PAD +
        (hoverIndex / THINKING_MAX_INDEX) * Math.max(0, fieldWidth - EDGE_PAD * 2);
  const noModels = allModels.length === 0 && !query.trim();
  const visibleCount = filteredModels.length;

  return (
    <div
      ref={rootRef}
      className="cmp-root"
      data-codex-picker=""
      onPointerDownCapture={() => {
        lastPointerAtRef.current = performance.now();
      }}
    >
      <button
        ref={triggerRef}
        type="button"
        className="cmp-trigger"
        data-highlighted={String(highlighted)}
        aria-haspopup="dialog"
        aria-expanded={open}
        aria-controls={open ? popoverId : undefined}
        aria-label={t("chat.modelThinkingAria", {
          model: modelText,
          level: displayLevel.label,
        })}
        aria-busy={switchingModel || undefined}
        onClick={handleTriggerClick}
        onKeyDown={(event) => {
          if (open) return;
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            onOpenChange(true);
          }
        }}
      >
        <span className="cmp-trigger-inner">
          <span className="cmp-trigger-model">
            <MorphLayers items={modelMorphItems} value={modelText} fit={false} />
          </span>
          <span className="cmp-trigger-effort">
            <MorphLayers items={effortMorphItems} value={displayLevel.id} />
          </span>
        </span>
      </button>

      {mounted ? (
        <div
          id={popoverId}
          className="cmp-popover"
          data-state={presenceState}
          role="dialog"
          aria-label={t("chat.modelThinkingDialog")}
          aria-modal="false"
          onKeyDown={handlePopoverKeyDown}
        >
          <div ref={stageRef} className="cmp-stage">
            <section
              ref={sliderViewRef}
              className="cmp-view cmp-slider-view"
              data-active={view === "slider"}
              aria-hidden={view !== "slider"}
              inert={view !== "slider"}
            >
              <button
                type="button"
                className="cmp-header"
                data-highlighted={String(highlighted)}
                aria-label={t("models.selectModel")}
                onClick={() => setView("list")}
              >
                <span className="cmp-header-effort">
                  <MorphLayers
                    items={effortMorphItems}
                    value={displayLevel.id}
                    center
                  />
                </span>
                <span className="cmp-header-model-line">
                  <span className="cmp-header-model">
                    <MorphLayers items={modelMorphItems} value={modelText} center />
                  </span>
                  <span className="cmp-header-chevron">
                    <Icon name="chevronRight" size={10} strokeWidth={1.5} />
                  </span>
                </span>
              </button>

              <div className="cmp-slider-zone">
                <div
                  ref={sliderRef}
                  role="slider"
                  tabIndex={0}
                  className="cmp-effort-slider"
                  aria-label={t("chat.thinkingLevel")}
                  aria-valuemin={0}
                  aria-valuemax={THINKING_MAX_INDEX}
                  aria-valuenow={displayIndex}
                  aria-valuetext={displayLevel.label}
                  aria-keyshortcuts="ArrowLeft ArrowRight Home End"
                  data-highlighted={String(highlighted)}
                  data-dragging={String(dragIndex !== null)}
                  data-keyboard-focused={String(keyboardFocused)}
                  onPointerDown={handleSliderPointerDown}
                  onPointerMove={handleSliderPointerMove}
                  onPointerUp={handleSliderPointerUp}
                  onPointerCancel={handleSliderPointerCancel}
                  onLostPointerCapture={handleSliderPointerCancel}
                  onPointerLeave={() => {
                    if (!dragRef.current) setHoverIndex(null);
                  }}
                  onKeyDown={handleSliderKeyDown}
                  onFocus={(event) => {
                    const recentPointer =
                      performance.now() - lastPointerAtRef.current < 450;
                    setKeyboardFocused(
                      !recentPointer &&
                        event.currentTarget.matches(":focus-visible:not(:hover)"),
                    );
                  }}
                  onBlur={() => setKeyboardFocused(false)}
                >
                  <div ref={fieldRef} className="cmp-slider-field">
                    <div className="cmp-track" aria-hidden="true">
                      <div className="cmp-fill">
                        <div className="cmp-particles">
                          {HIGHLIGHT_PARTICLES.map((particle, index) => (
                            <span
                              key={index}
                              className="cmp-particle"
                              style={particleStyle(particle)}
                            />
                          ))}
                        </div>
                      </div>
                    </div>
                    <div className="cmp-ticks" aria-hidden="true">
                      {THINKING_LEVELS.map((level, index) => (
                        <span
                          key={level.id}
                          className="cmp-tick"
                          data-passed={String(index <= displayIndex)}
                          data-active={String(index === displayIndex)}
                          data-hover={String(hoverIndex === index)}
                        >
                          <span className="cmp-tick-dot" />
                        </span>
                      ))}
                    </div>
                    <div className="cmp-thumb-rail" aria-hidden="true">
                      <span className="cmp-thumb" />
                    </div>
                    <div className="cmp-burst" aria-hidden="true">
                      {burstId > 0
                        ? BURST_PARTICLES.map((particle, index) => (
                            <span
                              key={`${burstId}-${index}`}
                              className="cmp-burst-particle"
                              style={
                                {
                                  "--cmp-dx": `${particle.dx.toFixed(1)}px`,
                                  "--cmp-dy": `${particle.dy.toFixed(1)}px`,
                                  "--cmp-size": `${particle.size.toFixed(1)}px`,
                                  "--cmp-delay": `${particle.delay}ms`,
                                  "--cmp-color": particle.color,
                                } as CSSProperties
                              }
                            />
                          ))
                        : null}
                    </div>
                  </div>
                </div>
                <span
                  className="cmp-hover-label"
                  data-visible={String(hoverIndex !== null)}
                  style={{ left: `${hoverX}px` }}
                  aria-hidden="true"
                >
                  {hoverIndex === null ? "" : THINKING_LEVELS[hoverIndex].label}
                </span>
              </div>
            </section>

            <section
              ref={listViewRef}
              className="cmp-view cmp-list-view"
              data-active={view === "list"}
              aria-hidden={view !== "list"}
              inert={view !== "list"}
            >
              <div className="cmp-list-toolbar">
                <label className="cmp-search">
                  <Icon name="search" size={14} strokeWidth={1.55} />
                  <input
                    ref={searchRef}
                    type="search"
                    value={query}
                    autoComplete="off"
                    spellCheck={false}
                    placeholder={t("models.searchLocalWeights")}
                    aria-label={t("models.searchLocalWeights")}
                    onChange={(event) => setQuery(event.target.value)}
                    onKeyDown={handleSearchKeyDown}
                  />
                </label>
                <button
                  type="button"
                  className="cmp-icon-button"
                  aria-label={t("chat.thinkingLevel")}
                  onClick={() => setView("slider")}
                >
                  <Icon name="sliders" size={16} strokeWidth={1.5} />
                </button>
              </div>
              <div className="cmp-list-heading">
                <span>{t("models.selectModel")}</span>
                <span>{t("chat.localModelCount", { count: visibleCount })}</span>
              </div>
              <div
                ref={modelListRef}
                className="cmp-model-list"
                role="menu"
                aria-label={t("models.selectModel")}
                onKeyDown={handleModelListKeyDown}
              >
                {visibleCount === 0 ? (
                  <div className="cmp-empty" role="status">
                    <strong>
                      {noModels
                        ? t("models.pickerNoWeights")
                        : t("models.pickerNoMatches")}
                    </strong>
                    <span>
                      {noModels
                        ? t("models.pickerNoWeightsHint")
                        : t("models.pickerNoMatchesHint")}
                    </span>
                    {onGoProviders ? (
                      <button
                        type="button"
                        onClick={() => {
                          requestClose(false);
                          onGoProviders();
                        }}
                      >
                        {t("models.configureProviders")}
                      </button>
                    ) : null}
                  </div>
                ) : (
                  filteredModels.map(({ engine, model, loaded }, index) => {
                    const selected =
                      value === model.id && (!engineId || engine.id === engineId);
                    const subtext = (
                      engine.provider
                        ? [
                            engine.name,
                            model.name && model.name !== model.id ? model.name : null,
                            model.capabilities.includes("vision")
                              ? t("models.capabilityVision")
                              : null,
                          ]
                        : [
                            engine.name,
                            model.quantization ??
                              model.family ??
                              t("models.localWeights"),
                            loaded ? t("models.resident") : null,
                          ]
                    )
                      .filter(Boolean)
                      .join(" · ");
                    return (
                      <button
                        key={`${engine.id}:${model.id}`}
                        type="button"
                        className="cmp-model-row"
                        role="menuitemradio"
                        aria-checked={selected}
                        data-model-selected={selected || undefined}
                        tabIndex={selected || (!selectedVisible && index === 0) ? 0 : -1}
                        onClick={() => handleSelectModel(engine, model)}
                      >
                        <span className="cmp-model-row-copy">
                          <span className="cmp-model-row-title">
                            {shortModel(model.id)}
                          </span>
                          <span className="cmp-model-row-sub">{subtext}</span>
                        </span>
                        <span className="cmp-model-row-check" aria-hidden="true">
                          <Icon name="check" size={14} strokeWidth={1.85} />
                        </span>
                      </button>
                    );
                  })
                )}
              </div>
              <div className="cmp-list-footer">
                <button
                  type="button"
                  className="cmp-footer-action cmp-footer-action--start"
                  onClick={() => {
                    requestClose(false);
                    onOpenParams();
                  }}
                >
                  <Icon name="sliders" size={12} strokeWidth={1.5} />
                  <span>{t("chat.generationParamsEllipsis")}</span>
                </button>
                {onGoProviders ? (
                  <button
                    type="button"
                    className="cmp-footer-action"
                    onClick={() => {
                      requestClose(false);
                      onGoProviders();
                    }}
                  >
                    <span>{t("chat.manageModels")}</span>
                    <Icon name="chevronRight" size={10} strokeWidth={1.5} />
                  </button>
                ) : null}
              </div>
            </section>
          </div>
        </div>
      ) : null}
      <span className="sr-only" aria-live="polite" aria-atomic="true">
        {announcement}
      </span>
    </div>
  );
}
