// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  useEffect,
  useLayoutEffect,
  useRef,
  type ClipboardEvent,
  type KeyboardEvent,
  type RefObject,
} from "react";

/*
 * 输入框的「字粒」层：真 textarea 只负责光标、选区、撤销和输入法，
 * 文字由同步镜像层绘制。打字时只给新插入的字临时包一层 span，
 * 让它从下方冒出来再回弹落定；动画不参与布局，所以折行不会变。
 *
 * 镜像与 textarea 都关掉 kerning/ligatures，逐字位置才能对齐。
 * 中文组合态期间镜像让位，直接显示原生 textarea 的拼音，上屏后再逐字落定。
 */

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

type RiseTokens = typeof RISE_FALLBACK;
type GraphemeSegmenter = {
  segment: (input: string) => Iterable<{ segment: string }>;
};
type SegmenterConstructor = new (
  locale?: string,
  options?: { granularity: "grapheme" },
) => GraphemeSegmenter;

function readRiseTokens(): RiseTokens {
  if (typeof window === "undefined") return RISE_FALLBACK;
  const style = getComputedStyle(document.documentElement);
  const number = (name: string, fallback: number) => {
    const value = Number.parseFloat(style.getPropertyValue(name));
    return Number.isFinite(value) ? value : fallback;
  };
  // 打包后时长会被压缩成 `.2s`，不能直接 parseFloat 当成毫秒；统一换算回毫秒，
  // 否则 WAAPI 收到 0.2 会把动画当作 0.2ms 瞬间跑完。
  const time = (name: string, fallback: number) => {
    const match = /^(-?(?:\d+|\d*\.\d+))(ms|s)?$/.exec(
      style.getPropertyValue(name).trim(),
    );
    if (!match) return fallback;
    const value = Number.parseFloat(match[1]);
    if (!Number.isFinite(value)) return fallback;
    return match[2] === "s" ? value * 1000 : value;
  };
  return {
    duration: time("--type-rise-ms", RISE_FALLBACK.duration),
    lift: number("--type-rise-lift", RISE_FALLBACK.lift),
    overshoot: number("--type-rise-over", RISE_FALLBACK.overshoot),
    stagger: time("--type-stagger", RISE_FALLBACK.stagger),
    staggerMax: time("--type-stagger-max", RISE_FALLBACK.staggerMax),
    easing:
      style.getPropertyValue("--type-ease").trim() || RISE_FALLBACK.easing,
    settleEasing:
      style.getPropertyValue("--type-settle-ease").trim() ||
      RISE_FALLBACK.settleEasing,
  };
}

function isReducedMotion(): boolean {
  if (typeof document === "undefined") return false;
  return (
    document.documentElement.classList.contains("reduce-motion") ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

function diffText(before: string, after: string) {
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

function graphemes(text: string): string[] {
  const Segmenter = (
    Intl as unknown as { Segmenter?: SegmenterConstructor }
  ).Segmenter;
  if (Segmenter) {
    const segmenter = new Segmenter("zh", { granularity: "grapheme" });
    return Array.from(segmenter.segment(text), (part) => part.segment);
  }
  return Array.from(text);
}

interface TypedTextareaProps {
  value: string;
  onChange: (value: string) => void;
  onKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  onPaste?: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
  placeholder: string;
  textareaRef: RefObject<HTMLTextAreaElement | null>;
}

export function TypedTextarea({
  value,
  onChange,
  onKeyDown,
  onPaste,
  placeholder,
  textareaRef,
}: TypedTextareaProps) {
  const fieldRef = useRef<HTMLDivElement>(null);
  const mirrorRef = useRef<HTMLDivElement>(null);
  const prevValueRef = useRef<string | null>(null);
  const animateRef = useRef(false);
  const composingRef = useRef(false);
  const pendingCommitRef = useRef(false);
  const compositionGenRef = useRef(0);
  const scrollTimerRef = useRef(0);
  const scrollSettleTimerRef = useRef(0);
  const tokensRef = useRef<RiseTokens | null>(null);

  const tokens = () => {
    tokensRef.current ??= readRiseTokens();
    return tokensRef.current;
  };

  const grow = () => {
    const area = textareaRef.current;
    if (!area) return;
    area.style.height = "0px";
    area.style.height = `${Math.min(
      MAX_HEIGHT,
      Math.max(MIN_HEIGHT, area.scrollHeight),
    )}px`;
  };

  const syncScroll = () => {
    const area = textareaRef.current;
    const mirror = mirrorRef.current;
    if (!area || !mirror) return;
    const next = `translateY(${-area.scrollTop}px)`;
    if (mirror.style.transform !== next) mirror.style.transform = next;
  };

  // WebKit 把光标滚进可视区时不派发 scroll 事件，补两次定时校准。
  const scheduleScrollSync = () => {
    syncScroll();
    window.requestAnimationFrame(syncScroll);
    window.clearTimeout(scrollTimerRef.current);
    scrollTimerRef.current = window.setTimeout(() => {
      syncScroll();
      window.clearTimeout(scrollSettleTimerRef.current);
      scrollSettleTimerRef.current = window.setTimeout(syncScroll, 80);
    }, 0);
  };

  const unwrapSpan = (span: HTMLSpanElement) => {
    if (!span.isConnected) return;
    span.replaceWith(document.createTextNode(span.textContent ?? ""));
    const mirror = mirrorRef.current;
    if (mirror && !mirror.querySelector(".composer-type-char")) {
      mirror.normalize();
    }
  };

  // 末尾换行在 pre-wrap 里不会生成最后一个空行；补一个零宽空格让镜像与
  // textarea 同高，否则长文本滚到底时文字会和光标错开一行。
  const syncTrailingLine = (text: string) => {
    const mirror = mirrorRef.current;
    if (!mirror) return;
    let last = mirror.lastChild;
    while (last && last.nodeType === Node.TEXT_NODE) {
      const node = last as Text;
      const raw = node.nodeValue ?? "";
      if (!raw || !raw.endsWith(ZWSP)) break;
      const trimmed = raw.slice(0, -1);
      if (trimmed) node.nodeValue = trimmed;
      else mirror.removeChild(node);
      last = mirror.lastChild;
    }
    if (text.endsWith("\n")) {
      mirror.appendChild(document.createTextNode(ZWSP));
    }
  };

  const resetMirror = (text: string) => {
    const mirror = mirrorRef.current;
    if (!mirror) return;
    if (typeof mirror.getAnimations === "function") {
      for (const animation of mirror.getAnimations({ subtree: true })) {
        try {
          animation.cancel();
        } catch {
          // 元素已被清除时 cancel 会抛，忽略即可。
        }
      }
    }
    mirror.textContent = text;
    syncTrailingLine(text);
    syncScroll();
  };

  const locatePoint = (offset: number) => {
    const mirror = mirrorRef.current;
    if (!mirror || !mirror.firstChild) {
      return { node: null as Text | null, index: 0, span: null as HTMLSpanElement | null };
    }
    const walker = document.createTreeWalker(mirror, NodeFilter.SHOW_TEXT);
    let node = walker.nextNode();
    let position = 0;
    let last: Text | null = null;
    while (node) {
      const text = node as Text;
      const length = text.nodeValue?.length ?? 0;
      last = text;
      if (offset <= position + length) {
        const parent = text.parentElement;
        const span = parent
          ? (parent.closest(".composer-type-char") as HTMLSpanElement | null)
          : null;
        return { node: text, index: offset - position, span };
      }
      position += length;
      node = walker.nextNode();
    }
    if (last) {
      const parent = last.parentElement;
      const span = parent
        ? (parent.closest(".composer-type-char") as HTMLSpanElement | null)
        : null;
      return { node: last, index: last.nodeValue?.length ?? 0, span };
    }
    return { node: null as Text | null, index: 0, span: null as HTMLSpanElement | null };
  };

  const animate = (fresh: HTMLSpanElement[]) => {
    if (!fresh.length) return;
    if (isReducedMotion()) {
      fresh.forEach(unwrapSpan);
      return;
    }
    const timing = tokens();
    // 字粒从下方冒出来，冲到略高于基线处再回弹落定。inline 上的 transform 不生效，
    // 用 position: relative 的 top 位移，不参与布局，折行不会动。
    fresh.forEach((span, index) => {
      const delay = Math.min(index * timing.stagger, timing.staggerMax);
      let animation: Animation;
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
          },
        );
      } catch {
        unwrapSpan(span);
        return;
      }
      animation.finished.then(
        () => unwrapSpan(span),
        () => {},
      );
    });
  };

  const insertAnimated = (offset: number, inserted: string, after: string) => {
    const mirror = mirrorRef.current;
    if (!mirror) return;
    const fragment = document.createDocumentFragment();
    const fresh: HTMLSpanElement[] = [];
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
    if (!point.node && !mirror.firstChild) {
      mirror.appendChild(fragment);
      animate(fresh);
      return;
    }
    if (point.span) {
      if (point.index === 0) {
        point.span.parentNode?.insertBefore(fragment, point.span);
      } else if (point.index === (point.node?.nodeValue?.length ?? 0)) {
        point.span.parentNode?.insertBefore(fragment, point.span.nextSibling);
      } else {
        // 插在一个正在动画的字中间（极少见）：直接重建，放弃这一笔动画。
        resetMirror(after);
        return;
      }
      animate(fresh);
      return;
    }
    if (!point.node) {
      mirror.appendChild(fragment);
      animate(fresh);
      return;
    }
    const rest = point.node.splitText(point.index);
    rest.parentNode?.insertBefore(fragment, rest);
    animate(fresh);
  };

  const applyChange = (before: string, after: string, animateChange: boolean) => {
    if (before === after) return;
    const change = diffText(before, after);
    const area = textareaRef.current;
    const canAnimate =
      animateChange &&
      !composingRef.current &&
      !pendingCommitRef.current &&
      !isReducedMotion() &&
      Boolean(area) &&
      document.activeElement === area &&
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

  useLayoutEffect(() => {
    const area = textareaRef.current;
    if (!area) return;
    grow();
    const next = value;
    const before = prevValueRef.current;
    if (before === null) {
      prevValueRef.current = next;
      resetMirror(next);
    } else if (
      !composingRef.current &&
      !pendingCommitRef.current &&
      next !== before
    ) {
      applyChange(before, next, animateRef.current);
      prevValueRef.current = next;
    }
    animateRef.current = false;
    scheduleScrollSync();
    // 动画/镜像函数只依赖 ref 与 value，不需要进依赖列表。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [value]);

  useEffect(() => {
    const area = textareaRef.current;
    if (!area || typeof ResizeObserver === "undefined") return;
    let lastWidth = area.getBoundingClientRect().width;
    let raf = 0;
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width === undefined || Math.abs(width - lastWidth) < 0.5) return;
      lastWidth = width;
      // 合并到下一帧再读写高度：避免在 ResizeObserver 回调里同步
      // 「写 height → 读 scrollHeight → 写 height」强制重排。
      if (raf) return;
      raf = window.requestAnimationFrame(() => {
        raf = 0;
        grow();
        scheduleScrollSync();
      });
    });
    observer.observe(area);
    return () => {
      if (raf) window.cancelAnimationFrame(raf);
      observer.disconnect();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    return () => {
      window.clearTimeout(scrollTimerRef.current);
      window.clearTimeout(scrollSettleTimerRef.current);
    };
  }, []);

  const onCompositionStart = () => {
    compositionGenRef.current += 1;
    pendingCommitRef.current = false;
    composingRef.current = true;
    fieldRef.current?.classList.add("is-composing");
  };

  const onCompositionEnd = () => {
    const gen = (compositionGenRef.current += 1);
    pendingCommitRef.current = true;
    // 等输入法把最终值写进 textarea 后再切回镜像；用定时器而不是 rAF，
    // 窗口被遮挡时 rAF 会被节流，提交态可能停在原生字形上。
    window.setTimeout(() => {
      if (gen !== compositionGenRef.current) return;
      pendingCommitRef.current = false;
      const area = textareaRef.current;
      const mirror = mirrorRef.current;
      if (!area || !mirror) return;
      const next = area.value;
      const before = prevValueRef.current ?? next;
      prevValueRef.current = next;
      // 先解除组合态再应用 diff，提交的这一笔才能走逐字动画；
      // 镜像仍被 is-composing 隐藏，等 DOM 更新完再一并换回来。
      composingRef.current = false;
      applyChange(before, next, true);
      grow();
      scheduleScrollSync();
      fieldRef.current?.classList.remove("is-composing");
    }, 0);
  };

  // WebKit 里确认输入法候选的那下 Enter，isComposing 可能是 false；
  // 用组件自己的组合态兜底，否则会把消息直接发出去。
  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    const native = event.nativeEvent as unknown as {
      isComposing?: boolean;
      keyCode?: number;
    };
    if (
      composingRef.current ||
      pendingCommitRef.current ||
      native.isComposing ||
      native.keyCode === 229 ||
      event.keyCode === 229
    ) {
      return;
    }
    onKeyDown(event);
  };

  return (
    <div className="composer-field" ref={fieldRef}>
      <div className="composer-mirror" aria-hidden="true">
        <div className="composer-mirror-inner" ref={mirrorRef} />
      </div>
      <textarea
        ref={textareaRef}
        value={value}
        onChange={(event) => {
          animateRef.current = true;
          onChange(event.target.value);
        }}
        onKeyDown={handleKeyDown}
        onPaste={onPaste}
        onScroll={syncScroll}
        onCompositionStart={onCompositionStart}
        onCompositionEnd={onCompositionEnd}
        placeholder={placeholder}
        rows={1}
        className="composer-input"
      />
    </div>
  );
}
