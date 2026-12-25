// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  Children,
  isValidElement,
  memo,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import { CopyButton, copyText, cx } from "midou-ui";

import i18n from "../i18n";
import { api, errorMessage } from "../lib/api";
import { useApp } from "../store";

const REMARK_PLUGINS = [remarkGfm];

/// 正文排版基线：旧版 .md 私有样式的 token 等价物（字号 / 行高 / 墨色），
/// 各 Markdown 元素的具体样式全部落在 components 映射里。
/// overflow-wrap:anywhere 继承到全部后代：长 URL / 行内代码在列宽内折行，
/// 不撑出横向滚动条。
const PROSE = "text-[13.5px] leading-[1.7] text-ink [overflow-wrap:anywhere]";

function CodeBlock({ children }: { children?: ReactNode }) {
  const { t } = useTranslation();
  const child = Children.toArray(children)[0];
  const shell =
    "my-2.5 overflow-hidden rounded-[10px] border border-line bg-well";
  if (!isValidElement(child)) {
    return (
      <pre
        className={`${shell} max-h-[520px] overflow-auto p-3.5 font-mono text-[12.5px] leading-5 text-ink`}
      >
        {children}
      </pre>
    );
  }
  const props = child.props as { className?: string; children?: ReactNode };
  const text = String(props.children ?? "").replace(/\n$/, "");
  const language = /language-([\w+#-]+)/.exec(props.className ?? "")?.[1];
  return (
    <div className={shell}>
      <div className="flex h-8 items-center justify-between border-b border-line/70 px-3">
        <span className="font-mono text-[10.5px] font-medium tracking-[0.03em] text-ink3">
          {language ?? "text"}
        </span>
        <CopyButton text={text} label={t("chat.copyCode")} size="iconXs" />
      </div>
      <pre className="max-h-[520px] overflow-auto bg-transparent p-3.5 font-mono text-[12.5px] leading-5 text-ink">
        <code>{text}</code>
      </pre>
    </div>
  );
}

const MARKDOWN_COMPONENTS: Components = {
  h1: ({ children }) => (
    <h1 className="mb-2 mt-4 text-[17px] font-semibold tracking-[-0.01em] text-ink first:mt-0">
      {children}
    </h1>
  ),
  h2: ({ children }) => (
    <h2 className="mb-2 mt-4 text-[15.5px] font-semibold tracking-[-0.01em] text-ink first:mt-0">
      {children}
    </h2>
  ),
  h3: ({ children }) => (
    <h3 className="mb-1.5 mt-3.5 text-[14px] font-semibold text-ink first:mt-0">
      {children}
    </h3>
  ),
  h4: ({ children }) => (
    <h4 className="mb-1.5 mt-3 text-[13.5px] font-semibold text-ink first:mt-0">
      {children}
    </h4>
  ),
  h5: ({ children }) => (
    <h5 className="mb-1 mt-3 text-[13px] font-semibold text-ink first:mt-0">
      {children}
    </h5>
  ),
  h6: ({ children }) => (
    <h6 className="mb-1 mt-3 text-[12.5px] font-semibold text-ink first:mt-0">
      {children}
    </h6>
  ),
  p: ({ children }) => (
    <p className="my-2 first:mt-0 last:mb-0">{children}</p>
  ),
  ul: ({ children }) => (
    <ul className="my-2 list-disc space-y-1 pl-5 marker:text-ink3">
      {children}
    </ul>
  ),
  ol: ({ children }) => (
    <ol className="my-2 list-decimal space-y-1 pl-5 marker:text-ink3">
      {children}
    </ol>
  ),
  li: ({ children }) => <li className="text-ink">{children}</li>,
  blockquote: ({ children }) => (
    <blockquote className="my-2 border-l-2 border-line-strong/70 pl-3 text-ink2">
      {children}
    </blockquote>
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
      className="cursor-pointer text-accent underline-offset-2 hover:underline"
    >
      {children}
    </a>
  ),
  strong: ({ children }) => (
    <strong className="font-semibold text-ink">{children}</strong>
  ),
  em: ({ children }) => (
    <em className="italic">{children}</em>
  ),
  del: ({ children }) => (
    <del className="text-ink3 line-through">{children}</del>
  ),
  hr: () => <hr className="my-3 border-line" />,
  img: ({ src, alt }) => (
    <img
      src={src}
      alt={alt ?? ""}
      loading="lazy"
      decoding="async"
      draggable={false}
      className="my-2 max-w-full rounded-[10px] border border-line"
    />
  ),
  table: ({ children }) => (
    <div className="my-2.5 overflow-x-auto rounded-[10px] border border-line bg-surface/50">
      <table className="m-0 w-full border-collapse text-[12.5px]">
        {children}
      </table>
    </div>
  ),
  thead: ({ children }) => <thead className="bg-well/70">{children}</thead>,
  tbody: ({ children }) => <tbody>{children}</tbody>,
  tr: ({ children }) => (
    <tr className="border-t border-line/70 first:border-t-0">{children}</tr>
  ),
  th: ({ children }) => (
    <th className="px-2.5 py-1.5 text-left font-medium text-ink">{children}</th>
  ),
  td: ({ children }) => (
    <td className="px-2.5 py-1.5 align-top text-ink2">{children}</td>
  ),
  // 行内代码；围栏代码块由 pre（CodeBlock）接管，这里透传 className 是为了
  // CodeBlock 仍能从 code 元素上解析出 language-* 标记。
  code: ({ className, children }) => (
    <code
      className={cx(
        "rounded-[5px] border border-line/70 bg-well px-1 py-px font-mono text-[0.92em] text-ink",
        className,
      )}
    >
      {children}
    </code>
  ),
  pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
  input: ({ type, checked }) => (
    <input
      type={type ?? "checkbox"}
      checked={Boolean(checked)}
      disabled
      readOnly
      className="mr-1.5 size-3.5 shrink-0 translate-y-px cursor-default accent-[var(--accent)] align-middle"
    />
  ),
};

const MarkdownBlock = memo(function MarkdownBlock({ text }: { text: string }) {
  return (
    <ReactMarkdown remarkPlugins={REMARK_PLUGINS} components={MARKDOWN_COMPONENTS}>
      {text}
    </ReactMarkdown>
  );
});

/**
 * 将流式 Markdown 按顶层块切分，使已完成的块保持引用稳定，仅尾部活跃块随增量更新：
 * - 跟踪围栏代码块（``` / ~~~），避免块内空行拆段；
 * - 遇到松散列表或跨段引用时，根据下一非空行延续特征保持同一块；
 * - 末尾悬挂空行不提前封块，直到后续非空行开始新块才切分。
 */
export function splitMarkdownBlocks(text: string): string[] {
  if (!text) return [];
  const lines = text.split("\n");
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
  }
  return blocks;
}

function isReducedMotion(): boolean {
  if (typeof document === "undefined") return false;
  return (
    document.documentElement.classList.contains("reduce-motion") ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

/**
 * 按屏幕刷新率（VSync）自适应追赶流式输出，抹平引擎分片抖动：
 * - 挂载时以当前长度起步，切回进行中的对话不会重头播放；
 * - 积压越长推进越快（约 75ms 时间常数），同时保证代理对与 Markdown 重复定界符不半截撕裂。
 */
function useSmoothStream(target: string, streaming: boolean): string {
  const reduced = isReducedMotion();
  const [displayedLength, setDisplayedLength] = useState(target.length);
  const displayedRef = useRef(target.length);
  const targetRef = useRef(target);
  const prevTargetRef = useRef(target);
  const rafRef = useRef<number | null>(null);
  const prevFrameRef = useRef(0);

  targetRef.current = target;

  useEffect(() => {
    if (!streaming || reduced) {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
      prevFrameRef.current = 0;
      displayedRef.current = target.length;
      prevTargetRef.current = target;
      setDisplayedLength(target.length);
      return;
    }

    const prevShown = prevTargetRef.current.slice(0, displayedRef.current);
    prevTargetRef.current = target;

    if (
      target.length < displayedRef.current ||
      !target.startsWith(prevShown)
    ) {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
      prevFrameRef.current = 0;
      displayedRef.current = target.length;
      setDisplayedLength(target.length);
      return;
    }

    if (target.length === displayedRef.current || rafRef.current !== null) {
      return;
    }

    const stepFrame = (now: number) => {
      const curTarget = targetRef.current;
      const curDisplayed = displayedRef.current;
      if (curDisplayed >= curTarget.length) {
        rafRef.current = null;
        prevFrameRef.current = 0;
        return;
      }

      const dt = prevFrameRef.current
        ? Math.min(48, Math.max(4, now - prevFrameRef.current))
        : 16.67;
      prevFrameRef.current = now;

      const backlog = curTarget.length - curDisplayed;
      const step = Math.max(1, Math.ceil((backlog * dt) / 75));
      let next = Math.min(curTarget.length, curDisplayed + step);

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
      setDisplayedLength(next);

      if (next < curTarget.length) {
        rafRef.current = window.requestAnimationFrame(stepFrame);
      } else {
        rafRef.current = null;
        prevFrameRef.current = 0;
      }
    };

    rafRef.current = window.requestAnimationFrame(stepFrame);
  }, [target, reduced, streaming]);

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
        rafRef.current = null;
      }
    };
  }, []);

  if (!streaming || reduced) return target;
  return displayedLength >= target.length ? target : target.slice(0, displayedLength);
}

// 会话来回切换时同一段正文会被重新解析。React 元素是不可变描述，
// 按正文缓存渲染结果可以把切回旧会话的 Markdown 解析成本降到零。
// 条数与字符数双上限：几十条长文或几百条短文都不至于把整棵元素树
// 一直留在 WebView 堆里。
const markdownCache = new Map<string, ReactNode>();
const MARKDOWN_CACHE_LIMIT = 80;
const MARKDOWN_CACHE_CHARS = 240_000;
let markdownCacheChars = 0;

function renderMarkdown(text: string): ReactNode {
  return (
    <ReactMarkdown remarkPlugins={REMARK_PLUGINS} components={MARKDOWN_COMPONENTS}>
      {text}
    </ReactMarkdown>
  );
}

/// 历史长正文按块渲染的下限。流式正文本来就按块渲染，完成的瞬间只要外层组件不变，
/// 块列表与文本都能原样复用；这条下限只决定从未流式过的长消息是否也拆块。
const BLOCK_RENDER_MIN_CHARS = 8_000;

/// 引用式链接定义与脚注定义依赖整篇文档的上下文：按块解析会把定义留在自己那一块，
/// 落到结果上就是链接/脚注不再解析。这类正文一律整段解析（它们也极少出现在长回答里）。
const DOCUMENT_CONTEXT = /(^|\n) {0,3}\[[^\]]+\]:/;

/**
 * 流式与已完成消息共用同一棵块树。流式结束只把外层排版类去掉，
 * `MarkdownBlock` 的 props 与 key 都没变，memo 命中、DOM 原地复用，不再整段重解析。
 */
function MarkdownBlocks({
  text,
  streaming,
  onRender,
}: {
  text: string;
  streaming: boolean;
  onRender?: () => void;
}) {
  const visibleText = useSmoothStream(text, streaming);
  const blocks = useMemo(() => splitMarkdownBlocks(visibleText), [visibleText]);

  useLayoutEffect(() => {
    if (streaming) onRender?.();
  }, [visibleText, streaming, onRender]);

  return (
    <div className={PROSE}>
      {blocks.map((block, index) => (
        <MarkdownBlock key={index} text={block} />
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
  // 一旦在流式态挂载过，完成后继续留在块渲染路径上，确保 React 复用同一棵树；
  // 只有引用式定义这种依赖整篇上下文的正文才回退到整段渲染。
  const streamedRef = useRef(streaming);
  if (streaming) streamedRef.current = true;
  const documentContext = DOCUMENT_CONTEXT.test(text);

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
  return <div className={PROSE}>{body}</div>;
});