// MIMI TypedTextarea controller: synchronized mirror layer where fresh characters
// rise and settle, with full Chinese IME composition handling.

const ZWSP = "\u200B";
const MAX_ANIMATED = 80;
const MIN_HEIGHT = 30;
const MAX_HEIGHT = 220;

const RISE_FALLBACK = {
  duration: 200,
  lift: 0.35,
  overshoot: 0.06,
  stagger: 6,
  staggerMax: 36,
  easing: "cubic-bezier(0.16, 1, 0.3, 1)",
  settleEasing: "cubic-bezier(0.4, 0, 0.2, 1)",
};

function readRiseTokens() {
  if (typeof window === "undefined") return RISE_FALLBACK;
  const style = getComputedStyle(document.documentElement);
  const num = (name, fallback) => {
    const v = Number.parseFloat(style.getPropertyValue(name));
    return Number.isFinite(v) ? v : fallback;
  };
  // 计时单位统一换算回毫秒：打包或压缩可能把 200ms 写成 .2s，
  // 直接 parseFloat 会让 WAAPI 把 0.2 当成 0.2ms，动画瞬间跑完。
  const time = (name, fallback) => {
    const match = /^(-?(?:\d+|\d*\.\d+))(ms|s)?$/.exec(
      style.getPropertyValue(name).trim()
    );
    if (!match) return fallback;
    const value = Number.parseFloat(match[1]);
    if (!Number.isFinite(value)) return fallback;
    return match[2] === "s" ? value * 1000 : value;
  };
  return {
    duration: time("--type-rise-ms", RISE_FALLBACK.duration),
    lift: num("--type-rise-lift", RISE_FALLBACK.lift),
    overshoot: num("--type-rise-over", RISE_FALLBACK.overshoot),
    stagger: time("--type-stagger", RISE_FALLBACK.stagger),
    staggerMax: time("--type-stagger-max", RISE_FALLBACK.staggerMax),
    easing: style.getPropertyValue("--type-ease").trim() || RISE_FALLBACK.easing,
    settleEasing:
      style.getPropertyValue("--type-settle-ease").trim() ||
      RISE_FALLBACK.settleEasing,
  };
}

function isReducedMotion() {
  if (typeof document === "undefined") return false;
  return (
    document.documentElement.classList.contains("reduce-motion") ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

function diffText(before, after) {
  let start = 0;
  const max = Math.min(before.length, after.length);
  while (start < max && before.charCodeAt(start) === after.charCodeAt(start)) {
    start += 1;
  }
  let endBefore = before.length;
  let endAfter = after.length;
  while (
    endBefore > start &&
    endAfter > start &&
    before.charCodeAt(endBefore - 1) === after.charCodeAt(endAfter - 1)
  ) {
    endBefore -= 1;
    endAfter -= 1;
  }
  return {
    start,
    removed: before.slice(start, endBefore),
    inserted: after.slice(start, endAfter),
  };
}


function graphemes(text) {
  if (typeof Intl !== "undefined" && typeof Intl.Segmenter === "function") {
    const segmenter = new Intl.Segmenter("zh", { granularity: "grapheme" });
    return Array.from(segmenter.segment(text), (part) => part.segment);
  }
  return Array.from(text);
}

export function createTypedTextarea({
  container,
  textarea,
  mirrorEl,
  onInput,
  onKeyDown,
  onPaste,
}) {
  let prevValue = textarea.value || "";
  let composing = false;
  let pendingCommit = false;
  let compositionGen = 0;
  let scrollTimer = 0;
  let scrollSettleTimer = 0;
  let lastWidth = textarea.getBoundingClientRect().width;

  const grow = () => {
    textarea.style.height = "0px";
    textarea.style.height = `${Math.min(
      MAX_HEIGHT,
      Math.max(MIN_HEIGHT, textarea.scrollHeight)
    )}px`;
  };

  const syncScroll = () => {
    const next = `translateY(${-textarea.scrollTop}px)`;
    if (mirrorEl.style.transform !== next) {
      mirrorEl.style.transform = next;
    }
  };

  const scheduleScrollSync = () => {
    syncScroll();
    window.requestAnimationFrame(syncScroll);
    window.clearTimeout(scrollTimer);
    scrollTimer = window.setTimeout(() => {
      syncScroll();
      window.clearTimeout(scrollSettleTimer);
      scrollSettleTimer = window.setTimeout(syncScroll, 80);
    }, 0);
  };

  const unwrapSpan = (span) => {
    if (!span.isConnected) return;
    span.replaceWith(document.createTextNode(span.textContent ?? ""));
    if (!mirrorEl.querySelector(".composer-type-char")) {
      mirrorEl.normalize();
    }
  };

  const syncTrailingLine = (text) => {
    let last = mirrorEl.lastChild;
    while (last && last.nodeType === Node.TEXT_NODE) {
      const raw = last.nodeValue ?? "";
      if (!raw || !raw.endsWith(ZWSP)) break;
      const trimmed = raw.slice(0, -1);
      if (trimmed) last.nodeValue = trimmed;
      else mirrorEl.removeChild(last);
      last = mirrorEl.lastChild;
    }
    if (text.endsWith("\n")) {
      mirrorEl.appendChild(document.createTextNode(ZWSP));
    }
  };

  const resetMirror = (text) => {
    if (typeof mirrorEl.getAnimations === "function") {
      for (const anim of mirrorEl.getAnimations({ subtree: true })) {
        try {
          anim.cancel();
        } catch (_) {}
      }
    }
    mirrorEl.textContent = text;
    syncTrailingLine(text);
    syncScroll();
  };

  const locatePoint = (offset) => {
    if (!mirrorEl.firstChild) {
      return { node: null, index: 0, span: null };
    }
    const walker = document.createTreeWalker(mirrorEl, NodeFilter.SHOW_TEXT);
    let node = walker.nextNode();
    let position = 0;
    let last = null;
    while (node) {
      const length = node.nodeValue?.length ?? 0;
      last = node;
      if (offset <= position + length) {
        const parent = node.parentElement;
        const span = parent ? parent.closest(".composer-type-char") : null;
        return { node, index: offset - position, span };
      }
      position += length;
      node = walker.nextNode();
    }
    if (last) {
      const parent = last.parentElement;
      const span = parent ? parent.closest(".composer-type-char") : null;
      return { node: last, index: last.nodeValue?.length ?? 0, span };
    }
    return { node: null, index: 0, span: null };
  };

  const animate = (fresh) => {
    if (!fresh.length) return;
    if (isReducedMotion()) {
      fresh.forEach(unwrapSpan);
      return;
    }
    const timing = readRiseTokens();
    // 字粒从下方冒出来，冲到略高于基线处再回弹落定。inline 上的 transform 不生效，
    // 用 position: relative 的 top 位移，不参与布局，折行不会动。
    fresh.forEach((span, index) => {
      const delay = Math.min(index * timing.stagger, timing.staggerMax);
      let animation;
      try {
        animation = span.animate(
          [
            {
              offset: 0,
              top: `${timing.lift}em`,
              opacity: 0,
              easing: timing.easing,
            },
            {
              offset: 0.62,
              top: `-${timing.overshoot}em`,
              opacity: 1,
              easing: timing.settleEasing,
            },
            { offset: 1, top: "0em", opacity: 1 },
          ],
          {
            duration: timing.duration,
            delay,
            fill: "backwards",
          }
        );
      } catch (_) {
        unwrapSpan(span);
        return;
      }
      animation.finished.then(
        () => unwrapSpan(span),
        () => {}
      );
    });
  };

  const insertAnimated = (offset, inserted, after) => {
    const fragment = document.createDocumentFragment();
    const fresh = [];
    for (const piece of graphemes(inserted)) {
      if (/^\s+$/u.test(piece)) {
        fragment.appendChild(document.createTextNode(piece));
        continue;
      }
      const span = document.createElement("span");
      span.className = "composer-type-char";
      span.textContent = piece;
      fragment.appendChild(span);
      fresh.push(span);
    }

    const point = locatePoint(offset);
    if (!point.node && !mirrorEl.firstChild) {
      mirrorEl.appendChild(fragment);
      animate(fresh);
      return;
    }
    if (point.span) {
      if (point.index === 0) {
        point.span.parentNode?.insertBefore(fragment, point.span);
      } else if (point.index === (point.node?.nodeValue?.length ?? 0)) {
        point.span.parentNode?.insertBefore(fragment, point.span.nextSibling);
      } else {
        resetMirror(after);
        return;
      }
      animate(fresh);
      return;
    }
    if (!point.node) {
      mirrorEl.appendChild(fragment);
      animate(fresh);
      return;
    }
    const rest = point.node.splitText(point.index);
    rest.parentNode?.insertBefore(fragment, rest);
    animate(fresh);
  };

  const applyChange = (before, after, animateChange) => {
    if (before === after) return;
    const change = diffText(before, after);
    const canAnimate =
      animateChange &&
      !composing &&
      !pendingCommit &&
      !isReducedMotion() &&
      document.activeElement === textarea &&
      change.removed.length === 0 &&
      change.inserted.length > 0 &&
      change.inserted.length <= MAX_ANIMATED &&
      !/[\n\r]/.test(change.inserted);
    if (!canAnimate) {
      resetMirror(after);
      return;
    }
    insertAnimated(change.start, change.inserted, after);
    syncTrailingLine(after);
  };

  const handleInput = () => {
    grow();
    const next = textarea.value;
    if (!composing && !pendingCommit && next !== prevValue) {
      applyChange(prevValue, next, true);
      prevValue = next;
    }
    scheduleScrollSync();
    onInput?.(next);
  };

  const handleCompositionStart = () => {
    compositionGen += 1;
    pendingCommit = false;
    composing = true;
    container.classList.add("is-composing");
  };

  const handleCompositionEnd = () => {
    const gen = (compositionGen += 1);
    pendingCommit = true;
    window.setTimeout(() => {
      if (gen !== compositionGen) return;
      pendingCommit = false;
      const next = textarea.value;
      const before = prevValue ?? next;
      prevValue = next;
      composing = false;
      applyChange(before, next, true);
      grow();
      scheduleScrollSync();
      container.classList.remove("is-composing");
      onInput?.(next);
    }, 0);
  };

  const handleKeyDown = (event) => {
    if (
      composing ||
      pendingCommit ||
      event.isComposing ||
      event.keyCode === 229
    ) {
      return;
    }
    onKeyDown?.(event);
  };

  const handlePaste = (event) => {
    onPaste?.(event);
  };

  textarea.addEventListener("input", handleInput);
  textarea.addEventListener("scroll", syncScroll);
  textarea.addEventListener("compositionstart", handleCompositionStart);
  textarea.addEventListener("compositionend", handleCompositionEnd);
  textarea.addEventListener("keydown", handleKeyDown);
  textarea.addEventListener("paste", handlePaste);

  let resizeObserver = null;
  let resizeRaf = 0;
  if (typeof ResizeObserver === "function") {
    resizeObserver = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width === undefined || Math.abs(width - lastWidth) < 0.5) return;
      lastWidth = width;
      window.cancelAnimationFrame(resizeRaf);
      resizeRaf = window.requestAnimationFrame(() => {
        grow();
        scheduleScrollSync();
      });
    });
    resizeObserver.observe(textarea);
  }

  resetMirror(prevValue);
  grow();

  return {
    setValue(nextValue = "") {
      const next = String(nextValue ?? "");
      textarea.value = next;
      prevValue = next;
      resetMirror(next);
      grow();
      scheduleScrollSync();
    },
    getValue() {
      return textarea.value;
    },
    focus() {
      textarea.focus();
    },
    grow,
    sync() {
      prevValue = textarea.value;
      resetMirror(prevValue);
      grow();
      scheduleScrollSync();
    },
    destroy() {
      window.cancelAnimationFrame(resizeRaf);
      window.clearTimeout(scrollTimer);
      window.clearTimeout(scrollSettleTimer);
      resizeObserver?.disconnect();
      textarea.removeEventListener("input", handleInput);
      textarea.removeEventListener("scroll", syncScroll);
      textarea.removeEventListener("compositionstart", handleCompositionStart);
      textarea.removeEventListener("compositionend", handleCompositionEnd);
      textarea.removeEventListener("keydown", handleKeyDown);
      textarea.removeEventListener("paste", handlePaste);
    },
  };
}
