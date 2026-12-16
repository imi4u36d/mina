// 弹层生命周期：统一进出场动画、键盘焦点陷阱、焦点恢复与减少动态效果降级。
// 所有 DOM 访问都推迟到函数调用时，便于在 Node 单测中复用纯逻辑。

export const MODAL_TIMING = Object.freeze({
  enter: 240,
  exit: 180,
});

const FOCUSABLE_SELECTOR = [
  "a[href]",
  "area[href]",
  "button:not([disabled])",
  "input:not([disabled]):not([type='hidden'])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "iframe",
  "summary",
  "[contenteditable='true']",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

const openControllers = [];

export function shouldReduceMotion({ system = false, manual = false } = {}) {
  return Boolean(system || manual);
}

export function presenceDelay(
  durationMs = MODAL_TIMING.exit,
  { reducedMotion = false } = {}
) {
  if (reducedMotion) return 0;
  const value = Number(durationMs);
  return Number.isFinite(value) && value > 0 ? value : 0;
}

export function nextFocusIndex(currentIndex, count, backwards = false) {
  if (!Number.isInteger(count) || count <= 0) return -1;
  const validCurrent =
    Number.isInteger(currentIndex) && currentIndex >= 0 && currentIndex < count;
  if (!validCurrent) return backwards ? count - 1 : 0;
  return backwards
    ? (currentIndex - 1 + count) % count
    : (currentIndex + 1) % count;
}

function readReduceMotion() {
  let system = false;
  let manual = false;
  try {
    system = Boolean(
      typeof window !== "undefined" &&
        typeof window.matchMedia === "function" &&
        window.matchMedia("(prefers-reduced-motion: reduce)").matches
    );
  } catch (_) {}
  try {
    manual = Boolean(
      typeof document !== "undefined" &&
        document.documentElement?.classList?.contains("reduce-motion")
    );
  } catch (_) {}
  return shouldReduceMotion({ system, manual });
}

function canFocusElement(el) {
  if (!el || typeof el.focus !== "function") return false;
  if (el.disabled || el.hidden) return false;
  if (el.getAttribute?.("aria-hidden") === "true") return false;
  if (el.closest?.("[hidden], .hidden, [inert]")) return false;
  if (
    typeof el.getClientRects === "function" &&
    el.getClientRects().length === 0
  ) {
    return false;
  }
  return true;
}

function focusWithoutScroll(el) {
  if (!canFocusElement(el)) return false;
  try {
    el.focus({ preventScroll: true });
    return true;
  } catch (_) {
    try {
      el.focus();
      return true;
    } catch (_) {
      return false;
    }
  }
}

/**
 * 为 `.modal-root` 弹层创建统一的进出场与焦点管理。
 *
 * `rootEl` 负责 `.hidden`；`panelEl` 接收 `animate-modal-in/out`；
 * `scrimEl` 接收 `animate-backdrop-in/out`。
 */
export function createModalController({
  rootEl,
  panelEl,
  scrimEl = null,
  dialogEl = panelEl,
  onEscape,
  onClosed,
  getFocusables,
  allowTab,
  trapFocus = true,
  restoreFocus = true,
  exitDurationMs = MODAL_TIMING.exit,
} = {}) {
  if (!rootEl || !panelEl) {
    throw new Error("createModalController: rootEl and panelEl are required");
  }

  let openState = false;
  let closing = false;
  let suspended = false;
  let trapFocusEnabled = trapFocus;
  let restoreFocusEnabled = restoreFocus;
  let lastFocus = null;
  let closeTimer = 0;
  let openFrame = 0;
  let documentBound = false;

  function isTopmost() {
    return openControllers[openControllers.length - 1] === controller;
  }

  function addToStack() {
    if (openControllers.includes(controller)) return;
    openControllers.push(controller);
  }

  function removeFromStack() {
    const index = openControllers.indexOf(controller);
    if (index >= 0) openControllers.splice(index, 1);
  }

  function clearCloseTimer() {
    if (!closeTimer) return;
    clearTimeout(closeTimer);
    closeTimer = 0;
  }

  function cancelFocusFrame() {
    if (!openFrame) return;
    if (typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(openFrame);
    }
    openFrame = 0;
  }

  function resetMotionClasses() {
    panelEl.classList.remove("animate-modal-in", "animate-modal-out");
    scrimEl?.classList.remove("animate-backdrop-in", "animate-backdrop-out");
  }

  function applyEnterMotion() {
    resetMotionClasses();
    void panelEl.offsetWidth;
    panelEl.classList.add("animate-modal-in");
    if (scrimEl) {
      void scrimEl.offsetWidth;
      scrimEl.classList.add("animate-backdrop-in");
    }
  }

  function applyExitMotion() {
    rootEl.style.pointerEvents = "none";
    panelEl.classList.remove("animate-modal-in");
    panelEl.classList.add("animate-modal-out");
    if (scrimEl) {
      scrimEl.classList.remove("animate-backdrop-in");
      scrimEl.classList.add("animate-backdrop-out");
    }
  }

  function resolveFocusables() {
    let candidates;
    if (typeof getFocusables === "function") {
      const resolved = getFocusables();
      candidates = Array.isArray(resolved) ? resolved : [...(resolved || [])];
    } else {
      const container = dialogEl || panelEl;
      candidates = container?.querySelectorAll
        ? [...container.querySelectorAll(FOCUSABLE_SELECTOR)]
        : [];
    }
    return candidates.filter(canFocusElement);
  }

  function ensureDialogFocusable() {
    const target = dialogEl || panelEl;
    if (!target) return null;
    if (!target.matches?.(FOCUSABLE_SELECTOR)) {
      target.setAttribute("tabindex", "-1");
    }
    return target;
  }

  function resolveInitialFocus(initialFocus) {
    const requested =
      typeof initialFocus === "function" ? initialFocus() : initialFocus;
    if (canFocusElement(requested)) return requested;
    const focusables = resolveFocusables();
    return focusables[0] || ensureDialogFocusable();
  }

  function hasOtherOpenModal() {
    if (typeof document === "undefined") return false;
    return [...document.querySelectorAll(".modal-root:not(.hidden)")].some(
      (el) => el !== rootEl
    );
  }

  function handleDocumentKeydown(event) {
    if (
      !openState ||
      suspended ||
      !isTopmost() ||
      event.defaultPrevented ||
      event.isComposing
    ) {
      return;
    }

    if (closing) {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
      }
      return;
    }

    if (event.key === "Escape") {
      if (typeof onEscape !== "function") return;
      event.preventDefault();
      event.stopPropagation();
      onEscape(event);
      return;
    }

    if (event.key !== "Tab" || !trapFocusEnabled) return;
    if (typeof allowTab === "function" && allowTab(event)) return;

    const focusables = resolveFocusables();
    if (!focusables.length) {
      event.preventDefault();
      focusWithoutScroll(ensureDialogFocusable());
      return;
    }

    const currentIndex = focusables.indexOf(document.activeElement);
    const backwards = Boolean(event.shiftKey);
    event.preventDefault();
    const nextIndex = nextFocusIndex(
      currentIndex,
      focusables.length,
      backwards
    );
    focusWithoutScroll(focusables[nextIndex]);
  }

  function bindDocument() {
    if (documentBound || typeof document === "undefined") return;
    document.addEventListener("keydown", handleDocumentKeydown, true);
    documentBound = true;
  }

  function unbindDocument() {
    if (!documentBound || typeof document === "undefined") return;
    document.removeEventListener("keydown", handleDocumentKeydown, true);
    documentBound = false;
  }

  function finishClose() {
    clearCloseTimer();
    cancelFocusFrame();
    const previousFocus = lastFocus;
    openState = false;
    closing = false;
    suspended = false;
    lastFocus = null;
    removeFromStack();
    unbindDocument();
    rootEl.classList.add("hidden");
    rootEl.style.pointerEvents = "";
    resetMotionClasses();
    onClosed?.();
    if (!restoreFocusEnabled || !previousFocus) return;
    if (
      typeof document !== "undefined" &&
      document.activeElement &&
      document.activeElement !== document.body &&
      document.activeElement.closest?.(".modal-root:not(.hidden)")
    ) {
      return;
    }
    const previousInOpenModal = previousFocus.closest?.(
      ".modal-root:not(.hidden)"
    );
    if (!previousInOpenModal && hasOtherOpenModal()) return;
    focusWithoutScroll(previousFocus);
  }

  function open({
    initialFocus,
    onOpened,
    restoreFocus: shouldRestore = restoreFocus,
    trapFocus: shouldTrap = trapFocus,
  } = {}) {
    const reopeningFromExit = openState && closing;
    if (!openState) {
      const current =
        typeof document !== "undefined" ? document.activeElement : null;
      lastFocus = current && !rootEl.contains(current) ? current : null;
    }
    if (reopeningFromExit) {
      // 退出动画期间重新打开时，不让 exit 定时器把新弹层隐藏。
      clearCloseTimer();
    }

    openState = true;
    closing = false;
    suspended = false;
    trapFocusEnabled = shouldTrap;
    restoreFocusEnabled = shouldRestore;
    rootEl.classList.remove("hidden");
    rootEl.style.pointerEvents = "";
    applyEnterMotion();
    addToStack();
    bindDocument();

    cancelFocusFrame();
    const focusNow = () => {
      openFrame = 0;
      if (!openState || closing || suspended) return;
      focusWithoutScroll(resolveInitialFocus(initialFocus));
      onOpened?.();
    };
    if (typeof requestAnimationFrame === "function") {
      openFrame = requestAnimationFrame(focusNow);
    } else {
      Promise.resolve().then(focusNow);
    }
  }

  function close() {
    if (!openState || closing) return false;
    closing = true;
    cancelFocusFrame();
    applyExitMotion();
    rootEl.style.pointerEvents = "none";
    const delay = presenceDelay(exitDurationMs, {
      reducedMotion: readReduceMotion(),
    });
    if (delay === 0) {
      finishClose();
      return true;
    }
    closeTimer = setTimeout(() => {
      closeTimer = 0;
      if (closing) finishClose();
    }, delay);
    return true;
  }

  function suspend() {
    if (!openState || closing || suspended) return;
    suspended = true;
    removeFromStack();
  }

  function resume() {
    if (!openState || closing || !suspended) return;
    suspended = false;
    addToStack();
    bindDocument();
  }

  function destroy() {
    clearCloseTimer();
    cancelFocusFrame();
    openState = false;
    closing = false;
    suspended = false;
    lastFocus = null;
    removeFromStack();
    unbindDocument();
    rootEl.classList.add("hidden");
    rootEl.style.pointerEvents = "";
    resetMotionClasses();
  }

  const controller = {
    open,
    close,
    suspend,
    resume,
    destroy,
    isOpen: () => openState && !closing,
    isClosing: () => closing,
    isSuspended: () => suspended,
    getReturnFocus: () => lastFocus,
  };

  return controller;
}
