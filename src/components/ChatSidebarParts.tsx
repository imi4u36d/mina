// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// mina 自持的对话侧栏家族，全部用 midou-ui 导出的通用原子组装。
/// 忠实复刻此前由 midou-ui ai/chat-sidebar 家族提供的 UI，渲染与迁移前逐像素一致；
/// midou-ui 不再下发这些业务复合组件。

import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type FocusEvent as ReactFocusEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type RefObject,
} from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import {
  Collapsible,
  cx,
  Icon,
  type IconName,
  MenuDivider,
  MenuItem,
  ScrollArea,
  SearchInput,
  springs,
  Tooltip,
  useOverlayEscape,
  useReducedMotionPreference,
} from "midou-ui";

/// midou-ui@0.4.9 的根未导出 focusableElements，这里按 0.4.9 源码（core/utils.ts）
/// 本地复刻，供 ChatSidebarLayout 的模态焦点陷阱做 Tab 循环；行为与库实现一致。
const FOCUSABLE_SELECTOR = [
  "a[href]",
  "button:not([disabled])",
  "input:not([disabled])",
  "select:not([disabled])",
  "textarea:not([disabled])",
  "[tabindex]:not([tabindex='-1'])",
].join(",");

function focusableElements(root: HTMLElement): HTMLElement[] {
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR)).filter(
    (element) =>
      element.getAttribute("aria-hidden") !== "true" &&
      element.getClientRects().length > 0,
  );
}


/* ——— 公开类型 ——— */

export type ChatSessionStatus =
  | "idle"
  | "running"
  | "needsApproval"
  | "unread"
  | "error";

export type ChatSidebarFilter = "all" | "running" | "needsApproval" | "pinned";

export interface ChatSidebarStatusSummary {
  needsApproval?: number;
  running?: number;
  unread?: number;
  error?: number;
}

export interface ChatSidebarLabels {
  close?: ReactNode;
  newChat?: ReactNode;
  filterToggle?: string;
  filterAll?: ReactNode;
  filterNeedsApproval?: ReactNode;
  filterRunning?: ReactNode;
  filterPinned?: ReactNode;
  newInGroup?: string;
  moreActions?: string;
  pin?: ReactNode;
  unpin?: ReactNode;
  rename?: ReactNode;
  delete?: ReactNode;
  confirmDelete?: ReactNode;
  defaultStatusApproval?: ReactNode;
}

export interface ChatSidebarLayoutProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  sidebar: ReactNode;
  /** 受控宽度（px）。不传时为非受控模式，初始取 defaultWidth。 */
  width?: number;
  /** 非受控默认宽度（px），同时也是双击分隔条重置目标。 */
  defaultWidth?: number;
  onWidthChange?: (width: number) => void;
  minWidth?: number;
  maxWidth?: number;
  /** 是否开启右缘拖拽调宽，默认 true。 */
  resizable?: boolean;
  /** 容器宽度小于该值（px）时自动降级为 Overlay 抽屉，默认 640。 */
  overlayBreakpoint?: number;
  /** 收起态悬浮触发器，通常传入 <ChatSidebarFloatingTrigger />。 */
  floatingTrigger?: ReactNode;
  /** 自定义拖拽分隔条无障碍提示文案。 */
  resizeLabel?: string;
  /** 侧边栏语义标签。 */
  sidebarAriaLabel?: string;
  className?: string;
  style?: CSSProperties;
  children: ReactNode;
}

export interface ChatSidebarFloatingTriggerProps {
  onOpen: () => void;
  onNewChat?: () => void;
  statusSummary?: ChatSidebarStatusSummary;
  /** 默认 "horizontal" 横向双键，可选 "vertical" 竖向双键。 */
  orientation?: "horizontal" | "vertical";
  openLabel?: ReactNode;
  openShortcut?: string;
  newChatLabel?: ReactNode;
  newChatShortcut?: string;
  statusTextFormatter?: (summary: ChatSidebarStatusSummary) => string | undefined;
  className?: string;
}

export interface ChatSidebarProps {
  title?: ReactNode;
  onClose?: () => void;
  onNewChat?: () => void;
  /** 顶部工具栏右侧扩展动作（例如「按时间 / 按工作区」切换钮）。 */
  headerActions?: ReactNode;
  searchValue?: string;
  onSearchChange?: (query: string) => void;
  searchPlaceholder?: string;
  searchClearLabel?: string;
  filter?: ChatSidebarFilter;
  onFilterChange?: (filter: ChatSidebarFilter) => void;
  filterCounts?: Partial<Record<ChatSidebarFilter, number>>;
  /** 当存在待确认或运行中会话时自动展开筛选胶囊条，默认 true。 */
  autoShowFilters?: boolean;
  /** 可选底部常驻插槽（默认不渲染）。 */
  footer?: ReactNode;
  /** 列表为空时的占位内容。 */
  empty?: ReactNode;
  labels?: ChatSidebarLabels;
  closeShortcut?: string;
  newChatShortcut?: string;
  className?: string;
  children: ReactNode;
}

export interface ChatSessionGroupProps {
  id: string;
  title: ReactNode;
  /** "section" 为时间/置顶分组，"workspace" 为带文件夹图标的项目分组。 */
  variant?: "section" | "workspace";
  icon?: IconName;
  /** 可选路径或补充说明（通过原生 title 避免滚动容器裁切）。 */
  subtitle?: string;
  collapsible?: boolean;
  defaultOpen?: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  /** 折叠态在分组头右侧透出的最高优先级状态。 */
  collapsedStatus?: ChatSessionStatus;
  /** 折叠态状态数量或总数徽标。 */
  collapsedCount?: number;
  /** 工作区组 hover 时右侧显示「+」新建会话按钮。 */
  onNewInGroup?: () => void;
  newInGroupLabel?: string;
  /** 分组头右侧自定义扩展动作（hover/focus-within 显露）。 */
  actions?: ReactNode;
  className?: string;
  children: ReactNode;
}

export interface ChatSessionItemProps {
  id: string;
  title: string;
  active?: boolean;
  pinned?: boolean;
  status?: ChatSessionStatus;
  /** 右侧静默元信息（如 "18m"、"刚刚"）。 */
  meta?: ReactNode;
  /** needsApproval 态在右侧优先显示的微标签，默认 "待确认"。 */
  statusLabel?: ReactNode;
  onSelect?: () => void;
  /** 传入即启用双击 / 菜单 / F2 行内原地重命名。 */
  onRename?: (nextTitle: string) => void;
  onTogglePin?: () => void;
  onDelete?: () => void;
  /** 是否启用菜单内二次点击确认防误删，默认 true。 */
  confirmDelete?: boolean;
  /** 扩展菜单项（渲染在内置项与删除分隔线之间）。 */
  extraMenuItems?: ReactNode;
  labels?: Pick<
    ChatSidebarLabels,
    "moreActions" | "pin" | "unpin" | "rename" | "delete" | "confirmDelete" | "defaultStatusApproval"
  >;
  className?: string;
}

/* ——— 内部上下文与样式常量 ——— */

const GHOST_ICON_BTN =
  "inline-flex h-[28px] w-[28px] shrink-0 cursor-pointer items-center justify-center rounded-[8px] border border-transparent bg-transparent text-ink2 transition-[background-color,color] duration-150 outline-none hover:bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] hover:text-ink focus-visible:ring-2 focus-visible:ring-accent-ring/65 dark:hover:bg-white/[0.07] disabled:cursor-not-allowed disabled:opacity-45";

const GHOST_ICON_BTN_ACTIVE =
  "inline-flex h-[28px] w-[28px] shrink-0 cursor-pointer items-center justify-center rounded-[8px] border border-transparent bg-[color-mix(in_oklab,var(--accent-fill)_12%,transparent)] text-accent transition-[background-color,color] duration-150 outline-none hover:bg-[color-mix(in_oklab,var(--accent-fill)_18%,transparent)] focus-visible:ring-2 focus-visible:ring-accent-ring/65 dark:bg-[color-mix(in_oklab,var(--accent-fill)_17%,transparent)]";

const STATUS_PRIORITY: Record<ChatSessionStatus, number> = {
  needsApproval: 4,
  running: 3,
  error: 2,
  unread: 1,
  idle: 0,
};

function resolveTopStatus(summary?: ChatSidebarStatusSummary): ChatSessionStatus {
  if (!summary) return "idle";
  if ((summary.needsApproval ?? 0) > 0) return "needsApproval";
  if ((summary.running ?? 0) > 0) return "running";
  if ((summary.error ?? 0) > 0) return "error";
  if ((summary.unread ?? 0) > 0) return "unread";
  return "idle";
}

function defaultFormatStatusSummary(summary: ChatSidebarStatusSummary): string | undefined {
  const parts: string[] = [];
  if ((summary.needsApproval ?? 0) > 0) parts.push(`${summary.needsApproval} 待确认`);
  if ((summary.running ?? 0) > 0) parts.push(`${summary.running} 运行中`);
  if ((summary.error ?? 0) > 0) parts.push(`${summary.error} 异常`);
  if ((summary.unread ?? 0) > 0) parts.push(`${summary.unread} 未读`);
  return parts.length > 0 ? parts.join(" · ") : undefined;
}

interface ChatSidebarContextValue {
  layoutId: string;
  editingId: string | null;
  setEditingId: (id: string | null) => void;
  openMenuId: string | null;
  setOpenMenuId: (id: string | null) => void;
  labels: ChatSidebarLabels;
  listRef: RefObject<HTMLDivElement | null>;
}

const ChatSidebarContext = createContext<ChatSidebarContextValue | null>(null);

function useChatSidebarContext() {
  return useContext(ChatSidebarContext);
}

/* ——— 内部：状态微点 / 旋转弧环 ——— */

function StatusGlyph({
  status,
  pinned,
  reduced,
  compact = false,
}: {
  status: ChatSessionStatus;
  pinned?: boolean;
  reduced: boolean;
  compact?: boolean;
}) {
  if (status === "needsApproval") {
    return (
      <span className="relative flex h-2.5 w-2.5 items-center justify-center" aria-hidden="true">
        {!reduced ? (
          <span
            className="animate-pulse-ring pointer-events-none absolute inset-0 rounded-full bg-warn/55"
          />
        ) : null}
        <span className={cx("relative rounded-full bg-warn", compact ? "h-1.5 w-1.5" : "h-[6.5px] w-[6.5px]")} />
      </span>
    );
  }

  if (status === "running") {
    const dim = compact ? 11 : 12;
    return (
      <svg
        width={dim}
        height={dim}
        viewBox="0 0 24 24"
        fill="none"
        aria-hidden="true"
        className={cx("text-accent", !reduced && "working-orbit")}
      >
        <circle
          cx="12"
          cy="12"
          r="9"
          stroke="currentColor"
          strokeOpacity="0.22"
          strokeWidth="2.8"
        />
        <path
          d="M12 3a9 9 0 0 1 9 9"
          stroke="currentColor"
          strokeWidth="2.8"
          strokeLinecap="round"
        />
      </svg>
    );
  }

  if (status === "error") {
    return (
      <span
        aria-hidden="true"
        className={cx("rounded-full bg-bad", compact ? "h-1.5 w-1.5" : "h-[6px] w-[6px]")}
      />
    );
  }

  if (status === "unread") {
    return (
      <motion.span
        initial={reduced ? false : { scale: 0, opacity: 0 }}
        animate={{ scale: 1, opacity: 1 }}
        exit={reduced ? undefined : { scale: 0, opacity: 0 }}
        transition={springs.bouncy}
        aria-hidden="true"
        className={cx("rounded-full bg-accent-fill", compact ? "h-1.5 w-1.5" : "h-[6px] w-[6px]")}
      />
    );
  }

  if (pinned) {
    return (
      <Icon
        name="pin"
        size={11.5}
        weight="regular"
        className="text-ink3/80"
      />
    );
  }

  return null;
}

/* ——— 1. ChatSidebarLayout：推开式布局壳 + 窄屏抽屉降级 + 拖拽调宽 ——— */

export function ChatSidebarLayout({
  open,
  onOpenChange,
  sidebar,
  width,
  defaultWidth = 264,
  onWidthChange,
  minWidth = 220,
  maxWidth = 340,
  resizable = true,
  overlayBreakpoint = 640,
  floatingTrigger,
  resizeLabel = "拖拽调整侧边栏宽度，双击重置",
  sidebarAriaLabel = "对话侧边栏",
  className,
  style,
  children,
}: ChatSidebarLayoutProps) {
  const reduced = useReducedMotionPreference();
  const rootRef = useRef<HTMLDivElement | null>(null);
  const desktopAsideRef = useRef<HTMLElement | null>(null);
  const overlayAsideRef = useRef<HTMLElement | null>(null);
  const floatingRef = useRef<HTMLDivElement | null>(null);
  const previouslyFocusedRef = useRef<HTMLElement | null>(null);
  const wasOpenRef = useRef(open);
  const overlayOpenRef = useRef(false);
  const overlayFocusActiveRef = useRef(false);
  const [containerWidth, setContainerWidth] = useState(0);
  const [internalWidth, setInternalWidth] = useState(defaultWidth);
  const [dragging, setDragging] = useState(false);
  const dragRef = useRef<{ startX: number; startWidth: number } | null>(null);

  const clampWidth = useCallback(
    (raw: number) => Math.min(maxWidth, Math.max(minWidth, Math.round(raw))),
    [maxWidth, minWidth],
  );

  const currentWidth = clampWidth(width ?? internalWidth);

  const setWidth = useCallback(
    (nextRaw: number) => {
      const next = clampWidth(nextRaw);
      if (width === undefined) setInternalWidth(next);
      onWidthChange?.(next);
    },
    [clampWidth, onWidthChange, width],
  );

  // 使用容器自身宽度判断是否降级为 Overlay 抽屉，兼容嵌入模拟窗与 Demo 容器
  useEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const sync = () => setContainerWidth(el.getBoundingClientRect().width);
    sync();
    const observer = new ResizeObserver((entries) => {
      const entry = entries[0];
      if (entry) setContainerWidth(entry.contentRect.width);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const isOverlay = containerWidth > 0 && containerWidth < overlayBreakpoint;
  const effectiveWidth = isOverlay
    ? Math.min(currentWidth, Math.max(220, Math.round(containerWidth * 0.84)))
    : currentWidth;

  const isOverlayTop = useOverlayEscape(open && isOverlay, () => onOpenChange(false));

  // Overlay 打开时记录来源焦点；关闭时归还焦点（触发器已卸载则回落悬浮触发器）
  useLayoutEffect(() => {
    if (!open || !isOverlay) return;
    const active = document.activeElement;
    previouslyFocusedRef.current =
      active instanceof HTMLElement &&
      active !== document.body &&
      !overlayAsideRef.current?.contains(active)
        ? active
        : null;
  }, [open, isOverlay]);

  useLayoutEffect(() => {
    if (!open || !isOverlay) return;
    const panel = overlayAsideRef.current;
    if (!panel) return;
    panel.inert = false;
    overlayFocusActiveRef.current = true;
    if (!panel.contains(document.activeElement)) {
      panel.focus({ preventScroll: true });
    }
    return () => {
      overlayFocusActiveRef.current = false;
    };
  }, [open, isOverlay]);

  // Overlay 关闭时归还焦点：优先回到打开前元素，否则回落悬浮触发器
  useLayoutEffect(() => {
    const wasOpenOverlay = overlayOpenRef.current;
    const isOpenOverlay = open && isOverlay;
    overlayOpenRef.current = isOpenOverlay;
    if (!wasOpenOverlay || isOpenOverlay) return;
    const panel = overlayAsideRef.current;
    const active = document.activeElement;
    const focusWasInside =
      !active || active === document.body || (panel !== null && panel.contains(active));
    if (focusWasInside) {
      const previous = previouslyFocusedRef.current;
      if (previous?.isConnected) {
        previous.focus({ preventScroll: true });
      } else {
        const trigger = floatingRef.current;
        const fallback = trigger ? focusableElements(trigger)[0] : null;
        fallback?.focus({ preventScroll: true });
      }
    }
    if (panel) panel.inert = true;
    previouslyFocusedRef.current = null;
  }, [open, isOverlay]);

  // Overlay 模态焦点陷阱：焦点逃逸时拉回抽屉，Tab 在抽屉内循环
  useEffect(() => {
    if (!open || !isOverlay) return;
    const onFocusIn = (event: FocusEvent) => {
      if (!overlayFocusActiveRef.current || !isOverlayTop()) return;
      const panel = overlayAsideRef.current;
      const target = event.target;
      if (!panel || !(target instanceof Node) || panel.contains(target)) return;
      panel.focus({ preventScroll: true });
    };
    document.addEventListener("focusin", onFocusIn);
    return () => document.removeEventListener("focusin", onFocusIn);
  }, [open, isOverlay, isOverlayTop]);

  // 桌面推开模式：从悬浮触发器打开时带入焦点，侧栏收起时归还触发器
  useLayoutEffect(() => {
    const wasOpen = wasOpenRef.current;
    wasOpenRef.current = open;
    if (isOverlay) return;
    if (!wasOpen && open) {
      const trigger = floatingRef.current;
      const active = document.activeElement;
      if (trigger && active instanceof Node && trigger.contains(active)) {
        const aside = desktopAsideRef.current;
        const target = aside ? focusableElements(aside)[0] : null;
        (target ?? aside)?.focus({ preventScroll: true });
      }
      return;
    }
    if (wasOpen && !open && floatingTrigger) {
      const active = document.activeElement;
      const aside = desktopAsideRef.current;
      const focusWasInside =
        !active || active === document.body || (aside !== null && aside.contains(active));
      if (!focusWasInside) return;
      const trigger = floatingRef.current;
      const target = trigger ? focusableElements(trigger)[0] : null;
      target?.focus({ preventScroll: true });
    }
  }, [open, isOverlay, floatingTrigger]);

  const handleOverlayKeyDown = (event: ReactKeyboardEvent<HTMLElement>) => {
    if (event.key !== "Tab" || event.nativeEvent.isComposing) return;
    if (!isOverlayTop()) return;
    const panel = overlayAsideRef.current;
    if (!panel) return;
    const items = focusableElements(panel);
    if (items.length === 0) {
      event.preventDefault();
      panel.focus({ preventScroll: true });
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (event.shiftKey) {
      if (active === panel || active === first || !panel.contains(active)) {
        event.preventDefault();
        last.focus();
      }
    } else if (active === last || !panel.contains(active)) {
      event.preventDefault();
      first.focus();
    }
  };

  const onResizePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    dragRef.current = { startX: event.clientX, startWidth: currentWidth };
    setDragging(true);
  };

  const onResizePointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragging || !dragRef.current) return;
    const delta = event.clientX - dragRef.current.startX;
    setWidth(dragRef.current.startWidth + delta);
  };

  const onResizePointerEnd = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!dragging) return;
    dragRef.current = null;
    setDragging(false);
    try {
      if (event.currentTarget.hasPointerCapture(event.pointerId)) {
        event.currentTarget.releasePointerCapture(event.pointerId);
      }
    } catch {
      // ignore if capture was already released
    }
  };

  const slideTransition = dragging || reduced ? { duration: 0 } : springs.gentle;

  return (
    <div
      ref={rootRef}
      className={cx("relative flex h-full w-full overflow-hidden", className, dragging && "select-none")}
      style={style}
    >
      {/* 桌面 Push 推开式侧栏 */}
      {!isOverlay ? (
        <>
          <motion.aside
            ref={desktopAsideRef}
            initial={false}
            animate={{
              width: open ? currentWidth : 0,
              opacity: open ? 1 : 0,
            }}
            transition={slideTransition}
            aria-label={sidebarAriaLabel}
            aria-hidden={!open}
            inert={!open ? true : undefined}
            tabIndex={-1}
            className={cx(
              "relative h-full shrink-0 overflow-hidden bg-well/45 outline-none dark:bg-black/15",
              open ? "border-r border-line" : "border-r border-transparent pointer-events-none",
            )}
          >
            <div className="h-full" style={{ width: currentWidth }}>
              {sidebar}
            </div>
          </motion.aside>

          {/* 右缘拖拽调宽热区 */}
          {open && resizable ? (
            <div
              role="separator"
              aria-orientation="vertical"
              aria-label={resizeLabel}
              aria-valuemin={minWidth}
              aria-valuemax={maxWidth}
              aria-valuenow={currentWidth}
              title={resizeLabel}
              onPointerDown={onResizePointerDown}
              onPointerMove={onResizePointerMove}
              onPointerUp={onResizePointerEnd}
              onPointerCancel={onResizePointerEnd}
              onDoubleClick={() => setWidth(defaultWidth)}
              className="group relative z-20 -ml-[3px] h-full w-[7px] shrink-0 cursor-col-resize touch-none select-none"
            >
              <span
                aria-hidden="true"
                className={cx(
                  "pointer-events-none absolute inset-y-0 left-1/2 w-[2px] -translate-x-1/2 transition-[background-color,opacity] duration-150",
                  dragging
                    ? "bg-accent-fill opacity-100"
                    : "bg-accent-line opacity-0 group-hover:opacity-100",
                )}
              />
            </div>
          ) : null}
        </>
      ) : null}

      {/* 窄容器 Overlay 抽屉降级 */}
      <AnimatePresence initial={false}>
        {isOverlay && open ? (
          <>
            <motion.div
              key="chat-sidebar-scrim"
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={reduced ? { duration: 0 } : { duration: 0.18, ease: "easeOut" }}
              onClick={() => onOpenChange(false)}
              className="glass-scrim absolute inset-0 z-30"
            />
            <motion.aside
              key="chat-sidebar-drawer"
              ref={overlayAsideRef}
              initial={{ x: -effectiveWidth, opacity: 0.92 }}
              animate={{ x: 0, opacity: 1 }}
              exit={{ x: -effectiveWidth, opacity: 0.92 }}
              transition={reduced ? { duration: 0 } : springs.gentle}
              role="dialog"
              aria-modal="true"
              aria-label={sidebarAriaLabel}
              tabIndex={-1}
              onKeyDown={handleOverlayKeyDown}
              style={{ width: effectiveWidth }}
              className="absolute inset-y-0 left-0 z-40 h-full overflow-hidden border-r border-line bg-surface shadow-[var(--shadow-float)] outline-none"
            >
              {sidebar}
            </motion.aside>
          </>
        ) : null}
      </AnimatePresence>

      {/* 主对话区域 */}
      <div
        className="relative flex min-w-0 flex-1 flex-col overflow-hidden"
        inert={isOverlay && open ? true : undefined}
      >
        <AnimatePresence initial={false}>
          {!open && floatingTrigger ? (
            <motion.div
              key="chat-sidebar-floating"
              ref={floatingRef}
              initial={reduced ? false : { opacity: 0, x: -6, scale: 0.94 }}
              animate={{ opacity: 1, x: 0, scale: 1 }}
              exit={reduced ? undefined : { opacity: 0, x: -6, scale: 0.94 }}
              transition={reduced ? { duration: 0 } : springs.snappy}
              className="absolute left-3.5 top-3.5 z-20"
            >
              {floatingTrigger}
            </motion.div>
          ) : null}
        </AnimatePresence>

        {children}
      </div>
    </div>
  );
}

/* ——— 2. ChatSidebarFloatingTrigger：收起态悬浮锚点（默认横向双键） ——— */

export function ChatSidebarFloatingTrigger({
  onOpen,
  onNewChat,
  statusSummary,
  orientation = "horizontal",
  openLabel = "展开会话栏",
  openShortcut,
  newChatLabel = "新对话",
  newChatShortcut,
  statusTextFormatter = defaultFormatStatusSummary,
  className,
}: ChatSidebarFloatingTriggerProps) {
  const reduced = useReducedMotionPreference();
  const topStatus = resolveTopStatus(statusSummary);
  const summaryText = statusSummary ? statusTextFormatter(statusSummary) : undefined;
  const openTooltipContent = summaryText ? (
    <span className="inline-flex items-center gap-1.5">
      <span>{openLabel}</span>
      <span className="text-ink3">·</span>
      <span
        className={cx(
          topStatus === "needsApproval"
            ? "text-warn"
            : topStatus === "error"
              ? "text-bad"
              : "text-accent",
        )}
      >
        {summaryText}
      </span>
    </span>
  ) : (
    openLabel
  );

  return (
    <div
      className={cx(
        "flex items-center gap-0.5 rounded-[12px] border border-line bg-surface/85 p-1 shadow-[var(--shadow-control)] backdrop-blur-md",
        orientation === "vertical" ? "flex-col" : "flex-row",
        className,
      )}
    >
      <Tooltip content={openTooltipContent} shortcut={openShortcut} side="right">
        <button
          type="button"
          onClick={onOpen}
          aria-label={typeof openLabel === "string" ? openLabel : "展开会话栏"}
          className={cx(GHOST_ICON_BTN, "relative")}
        >
          <Icon name="sidebar" size={15} weight="regular" />
          <AnimatePresence initial={false}>
            {topStatus !== "idle" ? (
              <motion.span
                key={topStatus}
                initial={reduced ? false : { scale: 0, opacity: 0 }}
                animate={{ scale: 1, opacity: 1 }}
                exit={reduced ? undefined : { scale: 0, opacity: 0 }}
                transition={springs.bouncy}
                aria-hidden="true"
                className="pointer-events-none absolute right-[3px] top-[3px] flex h-[8px] w-[8px] items-center justify-center rounded-full ring-[1.5px] ring-surface"
              >
                {(topStatus === "needsApproval" || topStatus === "running") && !reduced ? (
                  <span
                    className={cx(
                      "animate-pulse-ring absolute inset-0 rounded-full",
                      topStatus === "needsApproval" ? "bg-warn/65" : "bg-accent-fill/65",
                    )}
                  />
                ) : null}
                <span
                  className={cx(
                    "relative h-[6px] w-[6px] rounded-full",
                    topStatus === "needsApproval"
                      ? "bg-warn"
                      : topStatus === "error"
                        ? "bg-bad"
                        : "bg-accent-fill",
                  )}
                />
              </motion.span>
            ) : null}
          </AnimatePresence>
        </button>
      </Tooltip>

      {onNewChat ? (
        <Tooltip content={newChatLabel} shortcut={newChatShortcut} side="right">
          <button
            type="button"
            onClick={onNewChat}
            aria-label={typeof newChatLabel === "string" ? newChatLabel : "新对话"}
            className={GHOST_ICON_BTN}
          >
            <Icon name="compose" size={15} weight="regular" />
          </button>
        </Tooltip>
      ) : null}
    </div>
  );
}

/* ——— 3. ChatSidebar：四分区侧栏容器 ——— */

export function ChatSidebar({
  title,
  onClose,
  onNewChat,
  headerActions,
  searchValue,
  onSearchChange,
  searchPlaceholder = "搜索会话…",
  searchClearLabel = "清除搜索",
  filter = "all",
  onFilterChange,
  filterCounts,
  autoShowFilters = true,
  footer,
  empty,
  labels,
  closeShortcut,
  newChatShortcut,
  className,
  children,
}: ChatSidebarProps) {
  const layoutId = useId();
  const listRef = useRef<HTMLDivElement | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [openMenuId, setOpenMenuId] = useState<string | null>(null);
  /** 用户显式展开/收起筛选条；null 时交给自动展开策略决定。 */
  const [filtersExpanded, setFiltersExpanded] = useState<boolean | null>(null);

  const mergedLabels: ChatSidebarLabels = {
    close: "收起会话栏",
    newChat: "新对话",
    filterToggle: "筛选状态",
    filterAll: "全部",
    filterNeedsApproval: "待确认",
    filterRunning: "运行中",
    filterPinned: "已置顶",
    newInGroup: "在此新建会话",
    moreActions: "更多操作",
    pin: "置顶",
    unpin: "取消置顶",
    rename: "重命名",
    delete: "删除会话",
    confirmDelete: "再次点击确认删除",
    defaultStatusApproval: "待确认",
    ...labels,
  };

  const hasActiveSignal =
    (filterCounts?.needsApproval ?? 0) > 0 || (filterCounts?.running ?? 0) > 0;
  const autoFiltersVisible = filter !== "all" || (autoShowFilters && hasActiveSignal);
  const showFilters = Boolean(onFilterChange && (filtersExpanded ?? autoFiltersVisible));

  const hasZoneB = onSearchChange !== undefined || onFilterChange !== undefined;

  const handleSearchKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key !== "Escape") return;
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (searchValue) {
      event.preventDefault();
      event.stopPropagation();
      onSearchChange?.("");
    } else {
      event.currentTarget.blur();
    }
  };

  const handleListKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (editingId || openMenuId) return;
    const target = event.target;
    if (!(target instanceof HTMLElement)) return;
    if (target.tagName === "INPUT" || target.tagName === "TEXTAREA") return;
    if (!target.hasAttribute("data-chat-session-item")) return;

    const listEl = listRef.current;
    if (!listEl) return;
    const items = Array.from(
      listEl.querySelectorAll<HTMLElement>("[data-chat-session-item]"),
    ).filter((el) => el.offsetParent !== null);
    if (items.length === 0) return;

    const currentIdx = items.indexOf(target);
    let nextIdx = -1;
    if (event.key === "ArrowDown") {
      nextIdx = currentIdx < 0 ? 0 : (currentIdx + 1) % items.length;
    } else if (event.key === "ArrowUp") {
      nextIdx = currentIdx < 0 ? items.length - 1 : (currentIdx - 1 + items.length) % items.length;
    } else if (event.key === "Home") {
      nextIdx = 0;
    } else if (event.key === "End") {
      nextIdx = items.length - 1;
    } else {
      return;
    }
    event.preventDefault();
    items[nextIdx]?.focus();
  };

  const filterChips: Array<{
    key: ChatSidebarFilter;
    label: ReactNode;
    count?: number;
    dot?: "warn" | "accent";
  }> = [
    { key: "all", label: mergedLabels.filterAll, count: filterCounts?.all },
  ];
  if ((filterCounts?.needsApproval ?? 0) > 0 || filter === "needsApproval") {
    filterChips.push({
      key: "needsApproval",
      label: mergedLabels.filterNeedsApproval,
      count: filterCounts?.needsApproval,
      dot: "warn",
    });
  }
  filterChips.push({
    key: "running",
    label: mergedLabels.filterRunning,
    count: filterCounts?.running,
    dot: (filterCounts?.running ?? 0) > 0 ? "accent" : undefined,
  });
  filterChips.push({
    key: "pinned",
    label: mergedLabels.filterPinned,
    count: filterCounts?.pinned,
  });

  return (
    <ChatSidebarContext.Provider
      value={{
        layoutId,
        editingId,
        setEditingId,
        openMenuId,
        setOpenMenuId,
        labels: mergedLabels,
        listRef,
      }}
    >
      <div className={cx("flex h-full w-full flex-col overflow-hidden", className)}>
        {/* Zone A：44px 顶部操作栏 */}
        <div className="flex h-[44px] shrink-0 items-center justify-between gap-2 px-2.5">
          <div className="flex min-w-0 items-center gap-1.5">
            {onClose ? (
              <Tooltip content={mergedLabels.close} shortcut={closeShortcut} side="right">
                <button
                  type="button"
                  onClick={onClose}
                  aria-label={typeof mergedLabels.close === "string" ? mergedLabels.close : "收起会话栏"}
                  className={GHOST_ICON_BTN}
                >
                  <Icon name="sidebar" size={15} weight="regular" />
                </button>
              </Tooltip>
            ) : null}
            {title ? (
              <span className="truncate text-[12.5px] font-semibold tracking-[-0.01em] text-ink">
                {title}
              </span>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-0.5">
            {headerActions}
            {onNewChat ? (
              <Tooltip content={mergedLabels.newChat} shortcut={newChatShortcut} side="left">
                <button
                  type="button"
                  onClick={onNewChat}
                  aria-label={typeof mergedLabels.newChat === "string" ? mergedLabels.newChat : "新对话"}
                  className={GHOST_ICON_BTN}
                >
                  <Icon name="compose" size={15} weight="regular" />
                </button>
              </Tooltip>
            ) : null}
          </div>
        </div>

        {/* Zone B：内联搜索 + 可折叠筛选条 */}
        {hasZoneB ? (
          <div className="shrink-0 px-2.5 pb-2">
            <div className="flex items-center gap-1">
              {onSearchChange !== undefined ? (
                <SearchInput
                  size="sm"
                  value={searchValue ?? ""}
                  onChange={onSearchChange}
                  onKeyDown={handleSearchKeyDown}
                  placeholder={searchPlaceholder}
                  clearLabel={searchClearLabel}
                  containerClassName="min-w-0 flex-1"
                  className="!border-line !bg-surface/75 dark:!bg-white/[0.04] focus:!bg-surface dark:focus:!bg-raised/75 focus:!border-accent-line"
                />
              ) : null}
              {onFilterChange ? (
                <Tooltip content={mergedLabels.filterToggle} side="left">
                  <button
                    type="button"
                    aria-label={mergedLabels.filterToggle}
                    aria-pressed={showFilters}
                    onClick={() => setFiltersExpanded(!showFilters)}
                    className={cx(
                      showFilters ? GHOST_ICON_BTN_ACTIVE : GHOST_ICON_BTN,
                      onSearchChange === undefined && "ml-auto",
                    )}
                  >
                    <span className="relative inline-flex items-center justify-center">
                      <Icon name="filter" size={14.5} weight="regular" />
                      {filter !== "all" && !showFilters ? (
                        <span
                          aria-hidden="true"
                          className="absolute -right-[3px] -top-[3px] h-[5px] w-[5px] rounded-full bg-accent-fill"
                        />
                      ) : null}
                    </span>
                  </button>
                </Tooltip>
              ) : null}
            </div>

            {onFilterChange ? (
              <Collapsible open={showFilters}>
                <div className="flex flex-wrap items-center gap-1 pt-2">
                  {filterChips.map((chip) => {
                    const active = filter === chip.key;
                    return (
                      <button
                        key={chip.key}
                        type="button"
                        onClick={() => {
                          setFiltersExpanded(true);
                          onFilterChange(chip.key);
                        }}
                        className={cx(
                          "inline-flex h-[22px] cursor-pointer items-center gap-1 rounded-full px-2 text-[11px] font-medium transition-colors duration-150 outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65",
                          active
                            ? "bg-accent-soft text-ink"
                            : "bg-transparent text-ink3 hover:bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] hover:text-ink2",
                        )}
                      >
                        {chip.dot ? (
                          <span
                            aria-hidden="true"
                            className={cx(
                              "h-[5px] w-[5px] rounded-full",
                              chip.dot === "warn" ? "bg-warn" : "bg-accent-fill",
                            )}
                          />
                        ) : null}
                        <span>{chip.label}</span>
                        {chip.count !== undefined && chip.count > 0 && chip.key !== "all" ? (
                          <span className="num font-mono text-[10px] text-ink3">
                            {chip.count}
                          </span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>
              </Collapsible>
            ) : null}
          </div>
        ) : null}

        {/* Zone C：滚动列表区 */}
        <ScrollArea size="sm" fade="vertical" className="min-h-0 flex-1">
          <div
            ref={listRef}
            onKeyDown={handleListKeyDown}
            className="flex flex-col gap-3 px-2 pb-3 pt-0.5"
          >
            {empty ?? children}
          </div>
        </ScrollArea>

        {/* Zone D：可选底部常驻槽 */}
        {footer ? (
          <div className="shrink-0 border-t border-line/70 px-2.5 py-2">{footer}</div>
        ) : null}
      </div>
    </ChatSidebarContext.Provider>
  );
}

/* ——— 4. ChatSessionGroup：时间分组 / 工作区折叠分组 ——— */

export function ChatSessionGroup({
  title,
  variant = "section",
  icon = "folder",
  subtitle,
  collapsible = true,
  defaultOpen = true,
  open,
  onOpenChange,
  collapsedStatus = "idle",
  collapsedCount,
  onNewInGroup,
  newInGroupLabel,
  actions,
  className,
  children,
}: ChatSessionGroupProps) {
  const ctx = useChatSidebarContext();
  const reduced = useReducedMotionPreference();
  const [internalOpen, setInternalOpen] = useState(defaultOpen);
  const isOpen = open ?? internalOpen;

  const toggleOpen = () => {
    if (!collapsible) return;
    const next = !isOpen;
    if (open === undefined) setInternalOpen(next);
    onOpenChange?.(next);
  };

  const resolvedNewLabel = newInGroupLabel ?? ctx?.labels.newInGroup ?? "在此新建会话";
  const showCollapsedSignal = !isOpen && collapsedStatus !== "idle";

  return (
    <div className={cx("flex flex-col", className)}>
      {variant === "workspace" ? (
        <div
          className="group/ws flex h-[30px] items-center gap-1 rounded-[8px] px-1.5 transition-colors duration-150 hover:bg-[color-mix(in_oklab,var(--ink)_4.5%,transparent)]"
          title={subtitle}
        >
          <button
            type="button"
            onClick={toggleOpen}
            aria-expanded={collapsible ? isOpen : undefined}
            className={cx(
              "flex min-w-0 flex-1 items-center gap-1.5 text-left outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65 rounded-[6px] py-0.5",
              collapsible ? "cursor-pointer" : "cursor-default",
            )}
          >
            {collapsible ? (
              <motion.span
                animate={{ rotate: isOpen ? 90 : 0 }}
                transition={reduced ? { duration: 0 } : springs.snappy}
                className="inline-flex h-[14px] w-[14px] shrink-0 items-center justify-center text-ink3"
              >
                <Icon name="chevronRight" size={11.5} weight="regular" />
              </motion.span>
            ) : null}
            <Icon name={icon} size={14} weight="regular" className="shrink-0 text-ink3" />
            <span className="min-w-0 flex-1 truncate text-[12px] font-medium text-ink2 group-hover/ws:text-ink">
              {title}
            </span>
          </button>

          {/* 右侧：折叠态状态透出 vs Hover 快捷操作 */}
          <div className="relative flex h-[24px] shrink-0 items-center justify-end gap-0.5">
            {showCollapsedSignal || (!isOpen && collapsedCount !== undefined && collapsedCount > 0) ? (
              <div
                className={cx(
                  "flex items-center gap-1 pr-1 transition-opacity duration-150",
                  Boolean(onNewInGroup || actions) &&
                    "group-hover/ws:opacity-0 group-focus-within/ws:opacity-0",
                )}
              >
                {showCollapsedSignal ? (
                  <StatusGlyph status={collapsedStatus} reduced={reduced} compact />
                ) : null}
                {collapsedCount !== undefined && collapsedCount > 0 ? (
                  <span className="num font-mono text-[10px] text-ink3">
                    {collapsedCount}
                  </span>
                ) : null}
              </div>
            ) : null}

            {onNewInGroup || actions ? (
              <div
                className={cx(
                  "flex items-center gap-0.5 transition-opacity duration-150",
                  showCollapsedSignal || (!isOpen && collapsedCount !== undefined && collapsedCount > 0)
                    ? "absolute right-0 top-1/2 -translate-y-1/2 opacity-0 group-hover/ws:opacity-100 group-focus-within/ws:opacity-100"
                    : "opacity-0 group-hover/ws:opacity-100 group-focus-within/ws:opacity-100",
                )}
              >
                {onNewInGroup ? (
                  <button
                    type="button"
                    aria-label={resolvedNewLabel}
                    title={resolvedNewLabel}
                    onClick={(e) => {
                      e.stopPropagation();
                      onNewInGroup();
                    }}
                    className="inline-flex h-[22px] w-[22px] cursor-pointer items-center justify-center rounded-[6px] text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--ink)_7%,transparent)] hover:text-ink outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65"
                  >
                    <Icon name="plus" size={13} weight="regular" />
                  </button>
                ) : null}
                {actions}
              </div>
            ) : null}
          </div>
        </div>
      ) : (
        <button
          type="button"
          onClick={toggleOpen}
          aria-expanded={collapsible ? isOpen : undefined}
          className={cx(
            "group/sec flex h-[26px] w-full items-center gap-1 rounded-[6px] px-2 text-left text-[11px] font-medium text-ink3 transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65",
            collapsible ? "cursor-pointer hover:text-ink2" : "cursor-default",
          )}
        >
          <span className="min-w-0 flex-1 truncate">{title}</span>
          {showCollapsedSignal ? (
            <StatusGlyph status={collapsedStatus} reduced={reduced} compact />
          ) : null}
          {collapsible ? (
            <motion.span
              animate={{ rotate: isOpen ? 90 : 0 }}
              transition={reduced ? { duration: 0 } : springs.snappy}
              className={cx(
                "inline-flex shrink-0 items-center justify-center text-ink3/75 transition-opacity duration-150",
                isOpen ? "opacity-0 group-hover/sec:opacity-100 group-focus-visible/sec:opacity-100" : "opacity-100",
              )}
            >
              <Icon name="chevronRight" size={11} weight="regular" />
            </motion.span>
          ) : null}
        </button>
      )}

      <Collapsible open={isOpen}>
        <div
          className={cx(
            "flex flex-col gap-0.5 pt-0.5",
            variant === "workspace" && "pl-2.5",
          )}
        >
          {children}
        </div>
      </Collapsible>
    </div>
  );
}

/* ——— 5. ChatSessionItem：单行锁定 32px + 5 态 + 原地重命名 + Portal 菜单 ——— */

interface MenuAnchor {
  top: number;
  left: number;
  transformOrigin: string;
}

function computeMenuAnchor(
  anchor: { x: number; y: number } | DOMRect,
  menuWidth = 176,
  estimatedHeight = 160,
): MenuAnchor {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const margin = 8;

  const isRect = "bottom" in anchor;
  const baseLeft = isRect ? anchor.right - menuWidth : anchor.x;
  const left = Math.min(vw - menuWidth - margin, Math.max(margin, baseLeft));

  const spaceBelow = isRect ? vh - anchor.bottom - margin : vh - anchor.y - margin;
  const flipUp = spaceBelow < estimatedHeight;
  const top = flipUp
    ? Math.max(margin, (isRect ? anchor.top : anchor.y) - 4)
    : Math.min(vh - margin, (isRect ? anchor.bottom : anchor.y) + 4);

  return {
    top,
    left,
    transformOrigin: flipUp ? "bottom right" : "top right",
  };
}

export function ChatSessionItem({
  id,
  title,
  active = false,
  pinned = false,
  status = "idle",
  meta,
  statusLabel,
  onSelect,
  onRename,
  onTogglePin,
  onDelete,
  confirmDelete = true,
  extraMenuItems,
  labels,
  className,
}: ChatSessionItemProps) {
  const ctx = useChatSidebarContext();
  const reduced = useReducedMotionPreference();
  const fallbackLayoutId = useId();
  const activeRailId = `${ctx?.layoutId ?? fallbackLayoutId}-active-rail`;

  const rowBtnRef = useRef<HTMLButtonElement | null>(null);
  const moreBtnRef = useRef<HTMLButtonElement | null>(null);
  const titleSpanRef = useRef<HTMLSpanElement | null>(null);
  const inputRef = useRef<HTMLInputElement | null>(null);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const restoreFocusRef = useRef(false);
  const cancelRenameRef = useRef(false);

  const [localEditing, setLocalEditing] = useState(false);
  const [localMenuOpen, setLocalMenuOpen] = useState(false);
  const [draft, setDraft] = useState(title);
  const [isTruncated, setIsTruncated] = useState(false);
  const [menuAnchor, setMenuAnchor] = useState<MenuAnchor | null>(null);
  const [confirmingDelete, setConfirmingDelete] = useState(false);

  const isEditing = ctx ? ctx.editingId === id : localEditing;
  const menuOpen = ctx ? ctx.openMenuId === id : localMenuOpen;

  const setEditing = useCallback(
    (next: boolean) => {
      if (ctx) {
        ctx.setEditingId(next ? id : ctx.editingId === id ? null : ctx.editingId);
      } else {
        setLocalEditing(next);
      }
    },
    [ctx, id],
  );

  const setMenuOpen = useCallback(
    (next: boolean) => {
      if (ctx) {
        ctx.setOpenMenuId(next ? id : ctx.openMenuId === id ? null : ctx.openMenuId);
      } else {
        setLocalMenuOpen(next);
      }
    },
    [ctx, id],
  );

  const mergedLabels = {
    moreActions: labels?.moreActions ?? ctx?.labels.moreActions ?? "更多操作",
    pin: labels?.pin ?? ctx?.labels.pin ?? "置顶",
    unpin: labels?.unpin ?? ctx?.labels.unpin ?? "取消置顶",
    rename: labels?.rename ?? ctx?.labels.rename ?? "重命名",
    delete: labels?.delete ?? ctx?.labels.delete ?? "删除会话",
    confirmDelete: labels?.confirmDelete ?? ctx?.labels.confirmDelete ?? "再次点击确认删除",
    defaultStatusApproval:
      labels?.defaultStatusApproval ?? ctx?.labels.defaultStatusApproval ?? "待确认",
  };

  const closeMenu = useCallback(
    (restoreFocus = false) => {
      restoreFocusRef.current = restoreFocus;
      setMenuOpen(false);
      setConfirmingDelete(false);
    },
    [setMenuOpen],
  );

  useOverlayEscape(menuOpen, () => closeMenu(true), { preventDefault: true });

  // 菜单关闭后归还焦点
  useEffect(() => {
    if (!menuOpen && restoreFocusRef.current) {
      restoreFocusRef.current = false;
      (moreBtnRef.current ?? rowBtnRef.current)?.focus();
    }
  }, [menuOpen]);

  // 菜单打开时：外部点击、窗口尺寸变化、外层滚动自动关闭；自动聚焦首项
  useEffect(() => {
    if (!menuOpen) return;

    const handleMouseDown = (event: MouseEvent) => {
      const target = event.target as Node;
      if (menuRef.current?.contains(target)) return;
      if (moreBtnRef.current?.contains(target)) return;
      closeMenu(false);
    };
    const handleScroll = (event: Event) => {
      if (menuRef.current && event.target instanceof Node && menuRef.current.contains(event.target)) {
        return;
      }
      closeMenu(false);
    };
    const handleResize = () => closeMenu(false);

    document.addEventListener("mousedown", handleMouseDown);
    window.addEventListener("scroll", handleScroll, true);
    window.addEventListener("resize", handleResize);

    const frame = window.requestAnimationFrame(() => {
      const firstBtn = menuRef.current?.querySelector<HTMLButtonElement>("button:not(:disabled)");
      firstBtn?.focus();
    });

    return () => {
      window.cancelAnimationFrame(frame);
      document.removeEventListener("mousedown", handleMouseDown);
      window.removeEventListener("scroll", handleScroll, true);
      window.removeEventListener("resize", handleResize);
    };
  }, [menuOpen, closeMenu]);

  // 进入原地重命名时同步文案并全选聚焦
  useLayoutEffect(() => {
    if (!isEditing) return;
    cancelRenameRef.current = false;
    setDraft(title);
    const input = inputRef.current;
    if (input) {
      input.focus();
      input.select();
    }
  }, [isEditing, title]);

  const startRename = useCallback(() => {
    if (!onRename) return;
    setMenuOpen(false);
    setConfirmingDelete(false);
    setEditing(true);
  }, [onRename, setEditing, setMenuOpen]);

  const commitRename = useCallback(() => {
    if (cancelRenameRef.current) {
      cancelRenameRef.current = false;
      setEditing(false);
      return;
    }
    const trimmed = draft.trim();
    setEditing(false);
    if (trimmed && trimmed !== title) {
      onRename?.(trimmed);
    }
    window.requestAnimationFrame(() => rowBtnRef.current?.focus());
  }, [draft, onRename, setEditing, title]);

  const handleInputKeyDown = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Enter") {
      event.preventDefault();
      commitRename();
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      cancelRenameRef.current = true;
      setDraft(title);
      setEditing(false);
      window.requestAnimationFrame(() => rowBtnRef.current?.focus());
    }
  };

  const handleRowKeyDown = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (event.key === "F2" && onRename) {
      event.preventDefault();
      startRename();
    }
  };

  const openMenuAt = (anchor: { x: number; y: number } | DOMRect) => {
    setConfirmingDelete(false);
    setMenuAnchor(computeMenuAnchor(anchor));
    setMenuOpen(true);
  };

  const handleContextMenu = (event: ReactMouseEvent<HTMLDivElement>) => {
    if (!hasMenu) return;
    event.preventDefault();
    openMenuAt({ x: event.clientX, y: event.clientY });
  };

  const handleMenuKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const buttons = Array.from(
      menuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? [],
    );
    if (buttons.length === 0) return;
    const idx = buttons.indexOf(document.activeElement as HTMLButtonElement);
    let next = -1;
    if (event.key === "ArrowDown") next = idx < 0 ? 0 : (idx + 1) % buttons.length;
    else if (event.key === "ArrowUp") next = idx < 0 ? buttons.length - 1 : (idx - 1 + buttons.length) % buttons.length;
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = buttons.length - 1;
    else return;
    event.preventDefault();
    buttons[next]?.focus();
  };

  const handleMenuBlur = (event: ReactFocusEvent<HTMLDivElement>) => {
    const related = event.relatedTarget as Node | null;
    if (related && (menuRef.current?.contains(related) || moreBtnRef.current?.contains(related))) {
      return;
    }
    closeMenu(false);
  };

  const handleTitleMouseEnter = () => {
    const el = titleSpanRef.current;
    if (!el) return;
    setIsTruncated(el.scrollWidth > el.clientWidth + 1);
  };

  const hasMenu = Boolean(onTogglePin || onRename || extraMenuItems || onDelete);
  const resolvedRightText =
    status === "needsApproval" ? (statusLabel ?? mergedLabels.defaultStatusApproval) : meta;

  const isFlipUp = menuAnchor?.transformOrigin.startsWith("bottom") ?? false;

  const menuPortal =
    typeof document !== "undefined"
      ? createPortal(
          <AnimatePresence>
            {menuOpen && menuAnchor ? (
              <motion.div
                ref={menuRef}
                role="menu"
                data-native-overlay=""
                tabIndex={-1}
                onContextMenu={(event) => event.stopPropagation()}
                onKeyDown={handleMenuKeyDown}
                onBlur={handleMenuBlur}
                initial={{ opacity: 0, scale: 0.95, y: isFlipUp ? 5 : -5 }}
                animate={{ opacity: 1, scale: 1, y: 0 }}
                exit={{ opacity: 0, scale: 0.96, y: isFlipUp ? 3 : -3 }}
                transition={reduced ? { duration: 0 } : springs.popover}
                style={{
                  position: "fixed",
                  top: menuAnchor.top,
                  left: menuAnchor.left,
                  width: 176,
                  transformOrigin: menuAnchor.transformOrigin,
                  translate: isFlipUp ? "0 -100%" : undefined,
                  zIndex: 60,
                }}
                className="glass-panel overflow-hidden rounded-[12px] p-1"
              >
                {onTogglePin ? (
                  <MenuItem
                    role="menuitem"
                    icon="pin"
                    label={pinned ? mergedLabels.unpin : mergedLabels.pin}
                    onClick={() => {
                      onTogglePin();
                      closeMenu(true);
                    }}
                  />
                ) : null}
                {onRename ? (
                  <MenuItem
                    role="menuitem"
                    icon="compose"
                    label={mergedLabels.rename}
                    onClick={startRename}
                  />
                ) : null}
                {extraMenuItems ? (
                  <div
                    onClick={() => {
                      closeMenu(true);
                    }}
                  >
                    {extraMenuItems}
                  </div>
                ) : null}
                {onDelete && (onTogglePin || onRename || extraMenuItems) ? <MenuDivider /> : null}
                {onDelete ? (
                  <MenuItem
                    role="menuitem"
                    icon={confirmingDelete ? "alertCircle" : "trash"}
                    label={confirmingDelete ? mergedLabels.confirmDelete : mergedLabels.delete}
                    danger
                    className={
                      confirmingDelete
                        ? "bg-[color-mix(in_oklab,var(--bad)_12%,transparent)] font-medium text-bad"
                        : undefined
                    }
                    onClick={() => {
                      if (confirmDelete && !confirmingDelete) {
                        setConfirmingDelete(true);
                        return;
                      }
                      closeMenu(false);
                      onDelete();
                    }}
                  />
                ) : null}
              </motion.div>
            ) : null}
          </AnimatePresence>,
          document.body,
        )
      : null;

  return (
    <div
      onContextMenu={handleContextMenu}
      className={cx(
        "group/item relative flex h-[32px] items-center rounded-[8px] px-2 transition-[background-color,box-shadow,color] duration-150",
        active
          ? "bg-surface text-ink shadow-[var(--shadow-control)] dark:bg-raised/90"
          : menuOpen
            ? "bg-[color-mix(in_oklab,var(--ink)_6.5%,transparent)] text-ink"
            : "text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)] hover:text-ink",
        className,
      )}
    >
      {/* 共享 layoutId 左侧光轨 */}
      {active ? (
        <motion.span
          layoutId={activeRailId}
          transition={reduced ? { duration: 0 } : springs.smooth}
          aria-hidden="true"
          className="pointer-events-none absolute left-[2px] top-1/2 h-[14px] w-[2.5px] -translate-y-1/2 rounded-full bg-accent-fill"
        />
      ) : null}

      {/* 左槽（固定 14px 对齐轨）+ 中槽（标题 / 原地重命名） */}
      {isEditing ? (
        <div className="flex min-w-0 flex-1 items-center gap-1.5">
          <span className="flex h-[14px] w-[14px] shrink-0 items-center justify-center">
            <StatusGlyph status={status} pinned={pinned} reduced={reduced} />
          </span>
          <input
            ref={inputRef}
            type="text"
            value={draft}
            aria-label={typeof mergedLabels.rename === "string" ? mergedLabels.rename : "重命名"}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={handleInputKeyDown}
            onBlur={commitRename}
            className="h-[24px] min-w-0 flex-1 rounded-[5px] border border-accent-line bg-canvas px-1.5 text-[12.5px] text-ink outline-none"
          />
        </div>
      ) : (
        <button
          ref={rowBtnRef}
          type="button"
          data-chat-session-item=""
          aria-current={active ? "page" : undefined}
          onClick={onSelect}
          onDoubleClick={onRename ? startRename : undefined}
          onKeyDown={handleRowKeyDown}
          onMouseEnter={handleTitleMouseEnter}
          className="flex h-full min-w-0 flex-1 cursor-pointer items-center gap-1.5 rounded-[6px] text-left outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65"
        >
          <span className="flex h-[14px] w-[14px] shrink-0 items-center justify-center">
            <AnimatePresence mode="wait" initial={false}>
              <motion.span
                key={`${status}-${pinned ? "p" : "n"}`}
                initial={reduced ? false : { scale: 0.7, opacity: 0 }}
                animate={{ scale: 1, opacity: 1 }}
                exit={reduced ? undefined : { scale: 0.7, opacity: 0 }}
                transition={reduced ? { duration: 0 } : springs.snappy}
                className="inline-flex items-center justify-center"
              >
                <StatusGlyph status={status} pinned={pinned} reduced={reduced} />
              </motion.span>
            </AnimatePresence>
          </span>
          <span
            ref={titleSpanRef}
            title={isTruncated ? title : undefined}
            className={cx(
              "min-w-0 flex-1 truncate text-[12.5px] leading-none",
              active || status === "unread" || status === "needsApproval"
                ? "font-medium text-ink"
                : "font-normal",
            )}
          >
            {title}
          </span>
        </button>
      )}

      {/* 右槽：静默元信息 ↔ Hover 快捷操作原位切换（零位移） */}
      {!isEditing ? (
        <div className="relative ml-1 flex h-[24px] shrink-0 items-center justify-end">
          {resolvedRightText !== undefined ? (
            <span
              className={cx(
                "whitespace-nowrap text-[10.5px] leading-none transition-opacity duration-150",
                status === "needsApproval"
                  ? "font-medium text-warn"
                  : "num font-mono text-ink3/75",
                hasMenu &&
                  (menuOpen
                    ? "opacity-0"
                    : "group-hover/item:opacity-0 group-focus-within/item:opacity-0"),
              )}
            >
              {resolvedRightText}
            </span>
          ) : (
            <span className="w-[24px]" aria-hidden="true" />
          )}

          {hasMenu ? (
            <button
              ref={moreBtnRef}
              type="button"
              aria-label={mergedLabels.moreActions}
              aria-haspopup="menu"
              aria-expanded={menuOpen}
              onClick={(event) => {
                event.stopPropagation();
                if (menuOpen) {
                  closeMenu(true);
                } else {
                  openMenuAt(event.currentTarget.getBoundingClientRect());
                }
              }}
              className={cx(
                "absolute right-0 top-1/2 flex h-[24px] w-[24px] -translate-y-1/2 cursor-pointer items-center justify-center rounded-[6px] text-ink3 transition-[opacity,background-color,color] duration-150 outline-none hover:bg-[color-mix(in_oklab,var(--ink)_7.5%,transparent)] hover:text-ink focus-visible:opacity-100 focus-visible:ring-2 focus-visible:ring-accent-ring/65",
                menuOpen
                  ? "bg-[color-mix(in_oklab,var(--ink)_7.5%,transparent)] text-ink opacity-100"
                  : "opacity-0 group-hover/item:opacity-100 group-focus-within/item:opacity-100",
              )}
            >
              <Icon name="more" size={14} weight="regular" />
            </button>
          ) : null}
        </div>
      ) : null}

      {menuPortal}
    </div>
  );
}

/* ——— 辅助工具：计算会话组最高优先级状态 ——— */

export function getHighestSessionStatus(statuses: readonly ChatSessionStatus[]): ChatSessionStatus {
  let best: ChatSessionStatus = "idle";
  let bestRank = 0;
  for (const st of statuses) {
    const rank = STATUS_PRIORITY[st] ?? 0;
    if (rank > bestRank) {
      bestRank = rank;
      best = st;
    }
  }
  return best;
}
