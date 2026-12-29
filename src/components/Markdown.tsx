// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  Children,
  isValidElement,
  memo,
  startTransition,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import {
  CodeBlock as LibraryCodeBlock,
  CopyButton,
  copyText,
  cx,
  useReducedMotionPreference,
} from "midou-ui";

import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { useApp } from "../store";

const REMARK_PLUGINS = [remarkGfm];

function PlainCodeBlock({
  text,
  language,
}: {
  text: string;
  language?: string;
}) {
  const { t } = useTranslation();
  return (
    <div className="my-2.5 overflow-hidden rounded-[10px] border border-line bg-well">
      <div className="flex h-8 items-center justify-between border-b border-line px-3">
        <span className="font-mono text-[10.5px] font-medium tracking-[0.03em] text-ink3">
          {language ?? "text"}
        </span>
        <CopyButton
          text={text}
          label={t("chat.copyCode")}
          copiedLabel={t("common.copied")}
          size="iconXs"
        />
      </div>
      {/* 代码块直接渲染纯 <code>：不走 components.code，避免行内胶囊描边与缩小字号嵌套。 */}
      <pre className="max-h-[520px] overflow-auto p-3.5 font-mono text-[12.5px] leading-[1.62] text-ink">
        <code>{text}</code>
      </pre>
    </div>
  );
}

function extractCode(children?: ReactNode): { text: string; language?: string } {
  const child = Children.toArray(children)[0];
  if (!isValidElement(child)) {
    return { text: String(children ?? "") };
  }
  const props = child.props as { className?: string; children?: ReactNode };
  return {
    text: String(props.children ?? "").replace(/\n$/, ""),
    language: /language-([\w+#-]+)/.exec(props.className ?? "")?.[1],
  };
}

const MD_WRAPPER =
  "select-text text-[14.5px] leading-[1.72] text-ink [overflow-wrap:anywhere] " +
  "[&>*:first-child]:mt-0 [&>*:last-child]:mb-0 [&_ul_ul]:list-[circle]";

function StreamPre({ children }: { children?: ReactNode }) {
  const { text, language } = extractCode(children);
  return <PlainCodeBlock text={text} language={language} />;
}

function StaticPre({ children }: { children?: ReactNode }) {
  const { text, language } = extractCode(children);
  return (
    <LibraryCodeBlock
      code={text}
      language={language ?? "text"}
      className="my-2.5"
      maxHeight={520}
      copyLabel={i18n.t("chat.copyCode")}
      copiedLabel={i18n.t("common.copied")}
    />
  );
}

function SharedP({ children }: { children?: ReactNode }) {
  return <p className="m-0 mb-[0.8em]">{children}</p>;
}

/// 所有 Markdown 标签组件提升为模块级常量引用，避免每次渲染重建闭包导致
/// react-markdown 在 60/120Hz 下卸载并重建整块 DOM 子树。流式光标改为由
/// 外层 `.mina-streaming-caret` 纯 CSS 伪元素渲染。
const SHARED_COMPONENTS: Components = {
  code: ({ children, className }) => (
    <code
      className={cx(
        "rounded-md border border-line bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] px-[0.38em] py-[0.1em] font-mono text-[0.87em]",
        className,
      )}
    >
      {children}
    </code>
  ),
  a: ({ href, children }) => (
    <a
      href={href}
      onClick={(event) => {
        event.preventDefault();
        if (!href) return;
        if (href.startsWith("http://") || href.startsWith("https://")) {
          api
            .openPath(href)
            .catch((error) =>
              useApp.getState().toast("error", errorMessage(error)),
            );
        } else {
          void copyText(href).then((ok) => {
            if (ok) useApp.getState().toast("success", i18n.t("chat.linkCopied"));
          });
        }
      }}
      className="cursor-pointer text-accent underline underline-offset-[3px] decoration-accent-line"
    >
      {children}
    </a>
  ),
  p: SharedP,
  h1: ({ children }) => (
    <h1 className="mt-[1.35em] mb-[0.55em] text-[1.32em] leading-[1.3] tracking-[-0.01em] [font-weight:650]">
      {children}
    </h1>
  ),
  h2: ({ children }) => (
    <h2 className="mt-[1.35em] mb-[0.55em] text-[1.18em] leading-[1.3] tracking-[-0.01em] [font-weight:650]">
      {children}
    </h2>
  ),
  h3: ({ children }) => (
    <h3 className="mt-[1.35em] mb-[0.55em] text-[1.06em] leading-[1.3] tracking-[-0.01em] [font-weight:650]">
      {children}
    </h3>
  ),
  h4: ({ children }) => (
    <h4 className="mt-[1.35em] mb-[0.55em] text-[1em] leading-[1.3] tracking-[-0.01em] [font-weight:650]">
      {children}
    </h4>
  ),
  ul: ({ children }) => (
    <ul className="m-0 mb-[0.8em] list-disc pl-[1.4em]">{children}</ul>
  ),
  ol: ({ children }) => (
    <ol className="m-0 mb-[0.8em] list-decimal pl-[1.4em]">{children}</ol>
  ),
  li: ({ children }) => (
    <li className="my-[0.25em] marker:text-ink3 [&>p]:m-[0.2em_0]">
      {children}
    </li>
  ),
  blockquote: ({ children }) => (
    <blockquote className="my-[0.85em] rounded-r-md border-l-2 border-accent-line/65 bg-well/45 py-[0.3em] pl-4 text-ink2">
      {children}
    </blockquote>
  ),
  strong: ({ children }) => (
    <strong className="[font-weight:640]">{children}</strong>
  ),
  em: ({ children }) => <em className="italic">{children}</em>,
  del: ({ children }) => <del className="text-ink3 line-through">{children}</del>,
  hr: () => <hr className="my-[1.25em] border-0 border-t border-line" />,
  table: ({ children }) => (
    <div className="my-[0.8em] overflow-x-auto rounded-[10px] border border-line bg-surface/50 dark:bg-white/[0.015] [&_td:last-child]:border-r-0 [&_th:last-child]:border-r-0 [&_tr:last-child_td]:border-b-0 [&_tbody_tr:hover]:bg-[color-mix(in_oklab,var(--ink)_2.5%,transparent)]">
      <table className="m-0 w-full border-collapse text-[0.92em]">{children}</table>
    </div>
  ),
  th: ({ children }) => (
    <th className="border-b border-r border-line bg-well/70 px-[11px] py-[7px] text-left font-semibold text-ink">
      {children}
    </th>
  ),
  td: ({ children }) => (
    <td className="border-b border-r border-line px-[11px] py-[7px] text-left">
      {children}
    </td>
  ),
  img: ({ src, alt }) => (
    <img
      src={src}
      alt={alt ?? ""}
      loading="lazy"
      decoding="async"
      draggable={false}
      className="max-w-full rounded-[10px] border border-line"
    />
  ),
  input: ({ node: _node, ...props }) => (
    <input {...props} className="mr-[0.45em]" />
  ),
};

const STREAMING_COMPONENTS: Components = {
  ...SHARED_COMPONENTS,
  pre: StreamPre,
};

const STATIC_COMPONENTS: Components = {
  ...SHARED_COMPONENTS,
  pre: StaticPre,
};

const PLAIN_PARAGRAPH_UNSAFE = /[\n\r*_`[\]<#>|~\\&@]|https?:\/\/|www\./;
const PLAIN_LINE_SPECIAL =
  /^(?: {4}|\t| {0,3}(?:[-+*]|\d+[.)])\s| {0,3}(?:-[ \t]*){3,}$| {0,3}=+[ \t]*$)/;

function isPlainParagraph(block: string): boolean {
  if (!block || PLAIN_PARAGRAPH_UNSAFE.test(block)) return false;
  return !PLAIN_LINE_SPECIAL.test(block);
}

/**
 * 检测未闭合围栏代码块（``` / ~~~）。流式期间命中时直接绕过 remark-gfm
 * 渲染纯文本代码块，长代码输出也能稳跑 120Hz。
 */
export function parseOpenFence(
  block: string,
): { text: string; language?: string } | null {
  const match = /^ {0,3}(`{3,}|~{3,})([^\n]*)(?:\n([\s\S]*))?$/.exec(block);
  if (!match) return null;
  const fenceChar = match[1][0];
  const fenceLen = match[1].length;
  const info = match[2];
  if (fenceChar === "`" && info.includes("`")) return null;
  const body = match[3] ?? "";
  if (body) {
    const lines = body.split("\n");
    for (let i = 0; i < lines.length; i += 1) {
      const closeMatch = /^ {0,3}(`{3,}|~{3,})[ \t]*\r?$/.exec(lines[i]);
      if (
        closeMatch &&
        closeMatch[1][0] === fenceChar &&
        closeMatch[1].length >= fenceLen
      ) {
        return null;
      }
    }
  }
  const langMatch = /^[\w+#-]+/.exec(info.trim());
  return {
    text: body.replace(/\n$/, ""),
    language: langMatch ? langMatch[0] : undefined,
  };
}

const MarkdownBlock = memo(function MarkdownBlock({
  text,
  streaming,
}: {
  text: string;
  streaming?: boolean;
}) {
  if (streaming) {
    const openFence = parseOpenFence(text);
    if (openFence !== null) {
      return <PlainCodeBlock text={openFence.text} language={openFence.language} />;
    }
    if (isPlainParagraph(text)) {
      return <SharedP>{text}</SharedP>;
    }
  }
  return (
    <ReactMarkdown
      remarkPlugins={REMARK_PLUGINS}
      components={streaming ? STREAMING_COMPONENTS : STATIC_COMPONENTS}
    >
      {text}
    </ReactMarkdown>
  );
});

function splitMarkdownBlocksWithCut(text: string): {
  blocks: string[];
  lastBlockStart: number;
} {
  if (!text) return { blocks: [], lastBlockStart: 0 };
  const lines = text.split("\n");
  const lineOffsets = new Array<number>(lines.length);
  let pos = 0;
  for (let k = 0; k < lines.length; k += 1) {
    lineOffsets[k] = pos;
    pos += lines[k].length + 1;
  }

  const blocks: string[] = [];
  let start = 0;
  let fenceChar = "";
  let fenceLength = 0;
  let blockIsList = false;
  let blockIsQuote = false;

  const isBlank = (line: string) => line.trim().length === 0;
  const isListLine = (line: string) => /^ {0,3}(?:[-+*]|\d+[.)])\s/.test(line);
  const isQuoteLine = (line: string) => /^ {0,3}>/.test(line);

  let i = 0;
  while (i < lines.length) {
    const line = lines[i];

    if (fenceChar) {
      const closeMatch = /^ {0,3}(`{3,}|~{3,})[ \t]*\r?$/.exec(line);
      if (
        closeMatch &&
        closeMatch[1][0] === fenceChar &&
        closeMatch[1].length >= fenceLength
      ) {
        fenceChar = "";
        fenceLength = 0;
      }
      i += 1;
      continue;
    }

    const openMatch = /^ {0,3}(`{3,}|~{3,})/.exec(line);
    if (openMatch) {
      const char = openMatch[1][0];
      const len = openMatch[1].length;
      const rest = line.slice(openMatch[0].length);
      if (char !== "`" || !rest.includes("`")) {
        fenceChar = char;
        fenceLength = len;
        i += 1;
        continue;
      }
    }

    if (isBlank(line)) {
      let nextNonBlank = i + 1;
      while (nextNonBlank < lines.length && isBlank(lines[nextNonBlank])) {
        nextNonBlank += 1;
      }

      if (nextNonBlank >= lines.length) {
        break;
      }

      const nextLine = lines[nextNonBlank];
      const continuesList =
        blockIsList &&
        (/^(?: {2,}|\t)/.test(nextLine) || /^ {0,3}(?:[-+*]|\d)/.test(nextLine));
      const continuesQuote = blockIsQuote && isQuoteLine(nextLine);

      if (continuesList || continuesQuote) {
        i = nextNonBlank;
        continue;
      }

      if (i > start) {
        const chunk = lines.slice(start, i).join("\n");
        if (chunk.trim().length > 0) {
          blocks.push(chunk);
        }
        start = nextNonBlank;
        blockIsList = false;
        blockIsQuote = false;
      } else {
        start = nextNonBlank;
      }
      i = nextNonBlank;
      continue;
    }

    if (i === start) {
      blockIsList = isListLine(line);
      blockIsQuote = isQuoteLine(line);
    } else {
      if (isListLine(line)) blockIsList = true;
      if (isQuoteLine(line)) blockIsQuote = true;
    }
    i += 1;
  }

  const tail = lines.slice(start).join("\n");
  if (tail.trim().length > 0) {
    blocks.push(tail);
    return { blocks, lastBlockStart: lineOffsets[start] ?? 0 };
  }
  return { blocks, lastBlockStart: text.length };
}

export function splitMarkdownBlocks(text: string): string[] {
  return splitMarkdownBlocksWithCut(text).blocks;
}

function isAsciiWordChar(code: number): boolean {
  return (
    (code >= 48 && code <= 57) ||
    (code >= 65 && code <= 90) ||
    (code >= 97 && code <= 122)
  );
}

/**
 * 面向 120Hz（8.33ms 帧预算）的连续分数累加平滑器：
 * - 挂载时以当前长度起步，切回进行中的对话不会重头播放；
 * - 使用头部指纹 + 局部锚点 O(1) 校验单调追加，避免每分片拷贝比对整篇正文；
 * - 以分数字符累加器在 120Hz 网格上均匀吐字（不足 1 字的帧零 React 更新）；
 * - 结束时对少量残余积压快速排空，消除结尾瞬跳；
 * - 仅对非快路径的复杂长尾块自适应降频提交。
 */
function useSmoothStream(
  target: string,
  streaming: boolean,
  tailCommitDelayRef: MutableRefObject<number>,
): { text: string; draining: boolean } {
  const reduced = useReducedMotionPreference();
  const [displayedLength, setDisplayedLength] = useState(target.length);
  const [draining, setDraining] = useState(false);

  const displayedRef = useRef(target.length);
  const targetRef = useRef(target);
  const prevLenRef = useRef(target.length);
  const prevHeadRef = useRef(target.slice(0, 64));
  const anchorRef = useRef(target.slice(Math.max(0, target.length - 32)));
  const wasStreamingRef = useRef(streaming);
  const drainingRef = useRef(false);
  const drainStartRef = useRef(0);
  const rafRef = useRef<number | null>(null);
  const prevFrameRef = useRef(0);
  const frameMsRef = useRef(8.33);
  const creditRef = useRef(0);
  const lastCommitRef = useRef(0);

  targetRef.current = target;

  const shouldDrain =
    !reduced &&
    !streaming &&
    (draining ||
      (wasStreamingRef.current &&
        target.length > displayedLength &&
        target.length - displayedLength <= 600));

  useEffect(() => {
    const cancelRaf = () => {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };

    const snapToEnd = () => {
      cancelRaf();
      drainingRef.current = false;
      creditRef.current = 0;
      displayedRef.current = target.length;
      prevLenRef.current = target.length;
      prevHeadRef.current = target.slice(0, 64);
      anchorRef.current = target.slice(Math.max(0, target.length - 32));
      setDisplayedLength(target.length);
      setDraining(false);
    };

    const prevStreaming = wasStreamingRef.current;
    wasStreamingRef.current = streaming;

    if (reduced) {
      snapToEnd();
      return;
    }

    if (streaming && drainingRef.current) {
      drainingRef.current = false;
      setDraining(false);
    }

    if (!streaming) {
      const backlog = target.length - displayedRef.current;
      const enterDrain =
        (prevStreaming || drainingRef.current) && backlog > 0 && backlog <= 600;
      if (!enterDrain) {
        snapToEnd();
        return;
      }
      if (!drainingRef.current) {
        drainingRef.current = true;
        drainStartRef.current = performance.now();
        setDraining(true);
      }
    }

    const curDisplayed = displayedRef.current;
    const prevLen = prevLenRef.current;
    const prevHead = prevHeadRef.current;
    const headLen = Math.min(64, prevHead.length, target.length);
    const headMatches = target.slice(0, headLen) === prevHead.slice(0, headLen);
    const anchorStart = Math.max(0, curDisplayed - 32);
    const anchorMatches =
      curDisplayed === 0 ||
      target.slice(anchorStart, curDisplayed) === anchorRef.current;

    prevLenRef.current = target.length;
    prevHeadRef.current = target.slice(0, 64);

    if (
      target.length < curDisplayed ||
      target.length < prevLen ||
      !headMatches ||
      !anchorMatches
    ) {
      snapToEnd();
      return;
    }

    if (target.length === curDisplayed || rafRef.current !== null) {
      return;
    }

    const stepFrame = (now: number) => {
      const curTarget = targetRef.current;
      const curShown = displayedRef.current;
      const backlog = curTarget.length - curShown;
      if (backlog <= 0) {
        rafRef.current = null;
        creditRef.current = 0;
        if (drainingRef.current) {
          drainingRef.current = false;
          setDraining(false);
        }
        return;
      }

      const rawDt = prevFrameRef.current
        ? now - prevFrameRef.current
        : frameMsRef.current;
      const dt =
        rawDt > 120 ? frameMsRef.current : Math.min(48, Math.max(2, rawDt));
      if (rawDt > 2 && rawDt <= 40) {
        frameMsRef.current = frameMsRef.current * 0.8 + rawDt * 0.2;
      }
      prevFrameRef.current = now;

      if (drainingRef.current && now - drainStartRef.current >= 140) {
        const end = curTarget.length;
        creditRef.current = 0;
        displayedRef.current = end;
        anchorRef.current = curTarget.slice(Math.max(0, end - 32), end);
        lastCommitRef.current = now;
        rafRef.current = null;
        drainingRef.current = false;
        setDisplayedLength(end);
        setDraining(false);
        return;
      }

      const tau = drainingRef.current ? 22 : 55;
      creditRef.current += (backlog * dt) / tau;

      const commitDelay = drainingRef.current ? 0 : tailCommitDelayRef.current;
      const delayReady =
        commitDelay === 0 || now - lastCommitRef.current >= commitDelay;

      if (creditRef.current >= 1 && delayReady) {
        const step = Math.min(backlog, Math.floor(creditRef.current));
        creditRef.current -= step;
        let next = Math.min(curTarget.length, curShown + step);

        if (
          step >= 2 &&
          next < curTarget.length &&
          isAsciiWordChar(curTarget.charCodeAt(next - 1)) &&
          isAsciiWordChar(curTarget.charCodeAt(next))
        ) {
          const limit = Math.min(curTarget.length, next + 4);
          for (let j = next + 1; j <= limit; j += 1) {
            if (j === curTarget.length || !isAsciiWordChar(curTarget.charCodeAt(j))) {
              creditRef.current = Math.max(0, creditRef.current - (j - next));
              next = j;
              break;
            }
          }
        }

        if (next < curTarget.length) {
          const code = curTarget.charCodeAt(next - 1);
          if (code >= 0xd800 && code <= 0xdbff) {
            next += 1;
          }
        }

        if (next < curTarget.length) {
          const prevCh = curTarget[next - 1];
          if (
            prevCh === "*" ||
            prevCh === "_" ||
            prevCh === "`" ||
            prevCh === "~"
          ) {
            while (next < curTarget.length && curTarget[next] === prevCh) {
              next += 1;
            }
          }
        }

        displayedRef.current = next;
        anchorRef.current = curTarget.slice(Math.max(0, next - 32), next);
        lastCommitRef.current = now;
        setDisplayedLength(next);

        if (next >= curTarget.length) {
          rafRef.current = null;
          creditRef.current = 0;
          if (drainingRef.current) {
            drainingRef.current = false;
            setDraining(false);
          }
          return;
        }
      }

      rafRef.current = window.requestAnimationFrame(stepFrame);
    };

    rafRef.current = window.requestAnimationFrame(stepFrame);
  }, [target, reduced, streaming, tailCommitDelayRef]);

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, []);

  if (reduced || (!streaming && !shouldDrain)) {
    return { text: target, draining: false };
  }
  return {
    text: displayedLength >= target.length ? target : target.slice(0, displayedLength),
    draining: shouldDrain,
  };
}

const markdownCache = new Map<string, ReactNode>();
const MARKDOWN_CACHE_LIMIT = 80;
const MARKDOWN_CACHE_CHARS = 240_000;
let markdownCacheChars = 0;

function renderMarkdown(text: string): ReactNode {
  return (
    <ReactMarkdown remarkPlugins={REMARK_PLUGINS} components={STATIC_COMPONENTS}>
      {text}
    </ReactMarkdown>
  );
}

const BLOCK_RENDER_MIN_CHARS = 8_000;
const DOCUMENT_CONTEXT = /(^|\n) {0,3}\[[^\]]+\]:/;

interface BlockCache {
  frozenSource: string;
  frozenBlocks: string[];
  frozenOffset: number;
}

function updateTailCommitDelay(
  ref: MutableRefObject<number>,
  tail: string,
) {
  if (tail.length < 1200 || parseOpenFence(tail) !== null || isPlainParagraph(tail)) {
    ref.current = 0;
  } else if (tail.length < 3000) {
    ref.current = 16;
  } else {
    ref.current = 32;
  }
}

function MarkdownBlocks({
  text,
  streaming,
  onRender,
}: {
  text: string;
  streaming: boolean;
  onRender?: () => void;
}) {
  const tailCommitDelayRef = useRef(0);
  const { text: visibleText, draining } = useSmoothStream(
    text,
    streaming,
    tailCommitDelayRef,
  );
  const activeStreaming = streaming || draining;
  const [highlightReady, setHighlightReady] = useState(!streaming);
  const blockCacheRef = useRef<BlockCache>({
    frozenSource: "",
    frozenBlocks: [],
    frozenOffset: 0,
  });

  useEffect(() => {
    if (activeStreaming) {
      setHighlightReady(false);
      return;
    }
    startTransition(() => {
      setHighlightReady(true);
    });
  }, [activeStreaming]);

  const blocks = useMemo(() => {
    const cache = blockCacheRef.current;
    const canReuse =
      cache.frozenOffset > 0 &&
      visibleText.length >= cache.frozenOffset &&
      visibleText.slice(0, cache.frozenOffset) === cache.frozenSource;

    const baseBlocks = canReuse ? cache.frozenBlocks : [];
    const baseOffset = canReuse ? cache.frozenOffset : 0;
    const slice = baseOffset > 0 ? visibleText.slice(baseOffset) : visibleText;
    const { blocks: tailBlocks, lastBlockStart } = splitMarkdownBlocksWithCut(slice);

    if (tailBlocks.length > 1) {
      const newlyFrozen = tailBlocks.slice(0, -1);
      const nextOffset = baseOffset + lastBlockStart;
      cache.frozenBlocks = baseBlocks.concat(newlyFrozen);
      cache.frozenOffset = nextOffset;
      cache.frozenSource = visibleText.slice(0, nextOffset);
      const activeTail = tailBlocks[tailBlocks.length - 1];
      updateTailCommitDelay(tailCommitDelayRef, activeTail);
      return cache.frozenBlocks.concat(activeTail);
    }

    if (!canReuse) {
      cache.frozenBlocks = [];
      cache.frozenOffset = 0;
      cache.frozenSource = "";
    }
    const activeTail = tailBlocks[tailBlocks.length - 1] ?? "";
    updateTailCommitDelay(tailCommitDelayRef, activeTail);
    return baseBlocks.length > 0 ? baseBlocks.concat(tailBlocks) : tailBlocks;
  }, [visibleText]);

  useLayoutEffect(() => {
    if (activeStreaming && onRender) onRender();
  }, [visibleText, activeStreaming, onRender]);

  return (
    <div className={cx(MD_WRAPPER, activeStreaming && "mina-streaming-caret")}>
      {blocks.map((block, index) => (
        <MarkdownBlock
          key={index}
          text={block}
          streaming={!highlightReady}
        />
      ))}
    </div>
  );
}

export const MarkdownView = memo(function MarkdownView({
  text,
  streaming = false,
  onRender,
}: {
  text: string;
  streaming?: boolean;
  onRender?: () => void;
}) {
  const streamedRef = useRef(streaming);
  if (streaming) streamedRef.current = true;
  const documentContext = streaming ? false : DOCUMENT_CONTEXT.test(text);

  if (streaming || (streamedRef.current && !documentContext)) {
    return (
      <MarkdownBlocks text={text} streaming={streaming} onRender={onRender} />
    );
  }

  if (text.length >= BLOCK_RENDER_MIN_CHARS && !documentContext) {
    return <MarkdownBlocks text={text} streaming={false} />;
  }

  let body = markdownCache.get(text);
  if (body === undefined) {
    body = renderMarkdown(text);
    markdownCache.set(text, body);
    markdownCacheChars += text.length;
    while (
      markdownCache.size > MARKDOWN_CACHE_LIMIT ||
      markdownCacheChars > MARKDOWN_CACHE_CHARS
    ) {
      const oldest = markdownCache.keys().next().value;
      if (oldest === undefined) break;
      markdownCache.delete(oldest);
      markdownCacheChars -= oldest.length;
    }
  }
  return <div className={MD_WRAPPER}>{body}</div>;
});
