// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

/// MINA 自持的对话输入区控件，全部用 midou-ui 0.5.0 导出的通用原子与 motion 组装。
/// 同步 mimi v3.1.6 的 Ghost-first 质感、深靛紫主题 streaming 停止按钮与 120Hz
/// 轻量呼吸渐变边框，并保留 MINA 所需的 ComposerAction / PermissionPicker。

import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type FocusEvent as ReactFocusEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type RefObject,
  type SetStateAction,
} from "react";
import { AnimatePresence, motion } from "motion/react";
import {
  Icon,
  Popover,
  Spinner,
  Tooltip,
  cx,
  easings,
  springs,
  useClickOutside,
  useOverlayEscape,
  type IconName,
} from "midou-ui";

/* ——— 内部共享工具栏样式（Ghost-first + 克制着墨 + 同心圆角） ——— */

const TOOLBAR_GHOST =
  "border border-transparent bg-transparent text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5.5%,transparent)] hover:text-ink dark:hover:bg-white/[0.07]";

const TOOLBAR_ACTIVE =
  "border border-transparent bg-[color-mix(in_oklab,var(--accent-fill)_11%,transparent)] text-ink hover:bg-[color-mix(in_oklab,var(--accent-fill)_17%,transparent)] dark:bg-[color-mix(in_oklab,var(--accent-fill)_16%,transparent)] dark:hover:bg-[color-mix(in_oklab,var(--accent-fill)_23%,transparent)]";

const TOOLBAR_ACTIVE_ICON =
  "border border-transparent bg-[color-mix(in_oklab,var(--accent-fill)_12%,transparent)] text-accent";

const TOOLBAR_FOCUS =
  "outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65";

/* ——— 1. SendButton：多态发送与停止按钮 ——— */

export type SendButtonState = "idle" | "ready" | "streaming" | "loading";
export type SendButtonSize = "sm" | "md" | "lg";

const sendHeights: Record<SendButtonSize, string> = {
  sm: "h-[28px]",
  md: "h-[30px]",
  lg: "h-[34px]",
};

const sendWidths: Record<SendButtonSize, string> = {
  sm: "w-[28px]",
  md: "w-[30px]",
  lg: "w-[34px]",
};

const sendIconPx: Record<SendButtonSize, number> = {
  sm: 13.5,
  md: 15,
  lg: 16.5,
};

export interface SendButtonProps {
  state?: SendButtonState;
  size?: SendButtonSize;
  shape?: "circle" | "pill";
  label?: string;
  stopLabel?: string;
  tooltip?: string;
  shortcut?: string;
  disabled?: boolean;
  onClick?: () => void;
  className?: string;
}

export function SendButton({
  state = "ready",
  size = "md",
  shape = "circle",
  label = "发送",
  stopLabel = "停止生成",
  tooltip,
  shortcut,
  disabled,
  onClick,
  className,
}: SendButtonProps) {
  const isIdle = state === "idle";
  const isReady = state === "ready";
  const isStreaming = state === "streaming";
  const isLoading = state === "loading";
  const isDisabled = Boolean(disabled || isIdle || isLoading);
  const isPill = shape === "pill";
  const iconSize = sendIconPx[size];

  const ariaLabel = isStreaming ? stopLabel : label;

  const button = (
    <motion.button
      type="button"
      disabled={isDisabled}
      aria-label={ariaLabel}
      onClick={onClick}
      whileHover={isDisabled ? undefined : { scale: 1.045 }}
      whileTap={isDisabled ? undefined : { scale: 0.92 }}
      transition={springs.tactile}
      className={cx(
        "group/send relative inline-flex shrink-0 items-center justify-center rounded-full font-medium transition-[background-color,border-color,color,box-shadow,opacity] duration-150",
        TOOLBAR_FOCUS,
        sendHeights[size],
        isPill ? "gap-1.5 px-3 text-[12px]" : sendWidths[size],
        isIdle &&
          "cursor-not-allowed border border-transparent bg-[color-mix(in_oklab,var(--ink)_6.5%,transparent)] text-ink3/55 dark:bg-white/[0.07] dark:text-ink3/50",
        isReady && "btn-primary cursor-pointer border border-transparent text-on-accent",
        isStreaming &&
          "cursor-pointer border border-transparent bg-[color-mix(in_oklab,var(--accent-fill)_58%,var(--ink))] text-canvas shadow-[0_2px_8px_rgba(0,0,0,0.2)] hover:opacity-90 dark:bg-[color-mix(in_oklab,var(--accent-fill)_85%,var(--ink))]",
        isLoading && cx("cursor-wait", TOOLBAR_ACTIVE_ICON),
        className,
      )}
    >
      {isStreaming && !isPill ? (
        <span
          aria-hidden="true"
          className="working-orbit pointer-events-none absolute -inset-[2.5px] rounded-full border-[1.5px] border-accent-fill/75 border-t-accent-fill"
        />
      ) : null}

      <AnimatePresence mode="popLayout" initial={false}>
        {isLoading ? (
          <motion.span
            key="loading"
            initial={{ opacity: 0, scale: 0.5 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.5 }}
            transition={springs.snappy}
            className="inline-flex items-center justify-center"
          >
            <Spinner size={iconSize} />
          </motion.span>
        ) : isStreaming ? (
          <motion.span
            key="stop"
            initial={{ opacity: 0, scale: 0.5, rotate: -15 }}
            animate={{ opacity: 1, scale: 1, rotate: 0 }}
            exit={{ opacity: 0, scale: 0.5, rotate: 15 }}
            transition={springs.snappy}
            className="inline-flex items-center justify-center"
          >
            <span
              className="block rounded-[2px] bg-current"
              style={{
                width: Math.max(8, iconSize - 5.5),
                height: Math.max(8, iconSize - 5.5),
              }}
            />
          </motion.span>
        ) : (
          <motion.span
            key="arrow"
            initial={{ opacity: 0, y: 4, scale: 0.7 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: -4, scale: 0.7 }}
            transition={springs.snappy}
            className={cx(
              "inline-flex items-center justify-center transition-transform duration-150",
              isReady && "group-hover/send:-translate-y-[1px]",
            )}
          >
            <Icon name="arrowUp" size={iconSize} weight="bold" />
          </motion.span>
        )}
      </AnimatePresence>

      {isPill ? (
        <span className="whitespace-nowrap">{isStreaming ? stopLabel : label}</span>
      ) : null}
    </motion.button>
  );

  if (tooltip && !isDisabled) {
    return (
      <Tooltip content={tooltip} shortcut={shortcut} side="top">
        {button}
      </Tooltip>
    );
  }
  return button;
}

/* ——— 2. AttachButton：附件按钮（打开时 + 旋转 45° + 数量徽标） ——— */

export interface AttachButtonProps {
  open?: boolean;
  count?: number;
  size?: "sm" | "md";
  icon?: "plus" | "paperclip";
  label?: string;
  tooltip?: string;
  disabled?: boolean;
  onClick?: () => void;
  className?: string;
}

export function AttachButton({
  open = false,
  count = 0,
  size = "md",
  icon = "plus",
  label = "添加附件",
  tooltip,
  disabled,
  onClick,
  className,
}: AttachButtonProps) {
  const dim =
    size === "sm"
      ? "h-[28px] w-[28px] rounded-[8px]"
      : "h-[30px] w-[30px] rounded-[9px]";
  const iconPx = size === "sm" ? 15 : 16;

  const button = (
    <motion.button
      type="button"
      disabled={disabled}
      aria-label={label}
      aria-expanded={open}
      onClick={onClick}
      whileHover={disabled ? undefined : { scale: 1.04 }}
      whileTap={disabled ? undefined : { scale: 0.92 }}
      transition={springs.tactile}
      className={cx(
        "relative inline-flex shrink-0 cursor-pointer items-center justify-center transition-[background-color,border-color,color,box-shadow] duration-150 disabled:cursor-not-allowed disabled:opacity-45",
        TOOLBAR_FOCUS,
        dim,
        open ? TOOLBAR_ACTIVE_ICON : TOOLBAR_GHOST,
        className,
      )}
    >
      <motion.span
        animate={{ rotate: icon === "plus" && open ? 45 : 0 }}
        transition={springs.bouncy}
        className="inline-flex items-center justify-center"
      >
        <Icon name={icon} size={iconPx} weight="regular" />
      </motion.span>
      <AnimatePresence>
        {count > 0 ? (
          <motion.span
            key="count"
            initial={{ scale: 0, opacity: 0 }}
            animate={{ scale: 1, opacity: 1 }}
            exit={{ scale: 0, opacity: 0 }}
            transition={springs.bouncy}
            className="num pointer-events-none absolute -right-0.5 -top-0.5 flex h-[15px] min-w-[15px] items-center justify-center rounded-full bg-accent px-1 text-[9.5px] font-bold leading-none text-on-accent ring-[1.5px] ring-surface shadow-[0_1px_3px_rgba(0,0,0,0.18)]"
          >
            {count > 9 ? "9+" : count}
          </motion.span>
        ) : null}
      </AnimatePresence>
    </motion.button>
  );

  if (tooltip) {
    return (
      <Tooltip content={tooltip} side="top" disabled={disabled || open}>
        {button}
      </Tooltip>
    );
  }
  return button;
}

/* ——— 3. ComposerToggle：输入框能力开关胶囊 ——— */

export function ComposerToggle({
  icon,
  label,
  active,
  onChange,
  badge,
  size = "md",
  disabled,
  className,
}: {
  icon?: IconName;
  label: ReactNode;
  active: boolean;
  onChange: (next: boolean) => void;
  badge?: ReactNode;
  size?: "sm" | "md";
  disabled?: boolean;
  className?: string;
}) {
  return (
    <motion.button
      type="button"
      aria-pressed={active}
      disabled={disabled}
      onClick={() => onChange(!active)}
      whileTap={disabled ? undefined : { scale: 0.95 }}
      transition={springs.tactile}
      className={cx(
        "group/toggle inline-flex shrink-0 cursor-pointer items-center gap-1.5 font-medium whitespace-nowrap transition-[background-color,border-color,color,box-shadow] duration-150 disabled:cursor-not-allowed disabled:opacity-45",
        TOOLBAR_FOCUS,
        size === "sm"
          ? "h-[28px] rounded-[8px] px-2 text-[11.5px]"
          : "h-[30px] rounded-[9px] px-2.5 text-[12px]",
        active ? TOOLBAR_ACTIVE : TOOLBAR_GHOST,
        className,
      )}
    >
      {icon ? (
        <Icon
          name={icon}
          size={14.5}
          weight={active ? "duotone" : "regular"}
          className={cx(
            "shrink-0 transition-colors",
            active ? "text-accent" : "text-ink2 group-hover/toggle:text-ink",
          )}
        />
      ) : null}
      <span>{label}</span>
      {badge !== undefined ? (
        <span
          className={cx(
            "num rounded-full px-1.5 py-px text-[10px] leading-none font-medium",
            active
              ? "bg-[color-mix(in_oklab,var(--accent-fill)_16%,transparent)] text-accent"
              : "bg-[color-mix(in_oklab,var(--ink)_7%,transparent)] text-ink3",
          )}
        >
          {badge}
        </span>
      ) : null}
    </motion.button>
  );
}

/* ——— 4. ComposerAction：统一工具栏图标按钮 / 上下文下拉触发器（身份、项目等） ——— */

export interface ComposerActionProps {
  icon?: IconName;
  leading?: ReactNode;
  label?: ReactNode;
  chevron?: boolean;
  hasPopup?: "listbox" | "menu" | "dialog" | boolean;
  open?: boolean;
  active?: boolean;
  badge?: ReactNode;
  size?: "sm" | "md";
  tooltip?: string;
  disabled?: boolean;
  ariaLabel?: string;
  onClick?: () => void;
  className?: string;
}

export function ComposerAction({
  icon,
  leading,
  label,
  chevron = false,
  hasPopup = "listbox",
  open = false,
  active = false,
  badge,
  size = "md",
  tooltip,
  disabled,
  ariaLabel,
  onClick,
  className,
}: ComposerActionProps) {
  const highlighted = active || open;
  const isIconOnly = !label && !chevron;

  const button = (
    <motion.button
      type="button"
      disabled={disabled}
      aria-label={ariaLabel ?? (isIconOnly ? tooltip : undefined)}
      aria-haspopup={chevron ? hasPopup : undefined}
      aria-expanded={chevron || open ? open : undefined}
      aria-pressed={!chevron && active ? true : undefined}
      onClick={onClick}
      whileHover={disabled ? undefined : isIconOnly ? { scale: 1.04 } : undefined}
      whileTap={disabled ? undefined : { scale: 0.94 }}
      transition={springs.tactile}
      className={cx(
        "group/action inline-flex shrink-0 cursor-pointer items-center justify-center font-medium whitespace-nowrap transition-[background-color,border-color,color,box-shadow] duration-150 disabled:cursor-not-allowed disabled:opacity-45",
        TOOLBAR_FOCUS,
        isIconOnly
          ? size === "sm"
            ? "h-[28px] w-[28px] rounded-[8px]"
            : "h-[30px] w-[30px] rounded-[9px]"
          : size === "sm"
            ? "h-[28px] gap-1.5 rounded-[8px] px-2 text-[11.5px]"
            : "h-[30px] gap-1.5 rounded-[9px] px-2.5 text-[12px]",
        highlighted ? TOOLBAR_ACTIVE : TOOLBAR_GHOST,
        className,
      )}
    >
      {leading ? (
        <span className="inline-flex shrink-0 items-center justify-center">
          {leading}
        </span>
      ) : icon ? (
        <Icon
          name={icon}
          size={isIconOnly ? (size === "sm" ? 15 : 16) : 14.5}
          weight={highlighted ? "duotone" : "regular"}
          className={cx(
            "shrink-0 transition-colors",
            highlighted ? "text-accent" : "text-ink2 group-hover/action:text-ink",
          )}
        />
      ) : null}
      {label ? <span>{label}</span> : null}
      {badge !== undefined ? (
        <span
          className={cx(
            "num rounded-full px-1.5 py-px text-[10px] leading-none font-medium",
            highlighted
              ? "bg-[color-mix(in_oklab,var(--accent-fill)_16%,transparent)] text-accent"
              : "bg-[color-mix(in_oklab,var(--ink)_7%,transparent)] text-ink3",
          )}
        >
          {badge}
        </span>
      ) : null}
      {chevron ? (
        <motion.span
          animate={{ rotate: open ? 180 : 0 }}
          transition={springs.snappy}
          className="inline-flex shrink-0 text-ink3"
        >
          <Icon name="chevronDown" size={11} weight="regular" />
        </motion.span>
      ) : null}
    </motion.button>
  );

  if (tooltip) {
    return (
      <Tooltip content={tooltip} side="top" disabled={disabled || open}>
        {button}
      </Tooltip>
    );
  }
  return button;
}

/* ——— 5. PermissionPicker：omp 会话权限模式选择器 ——— */

export type PermissionTone =
  | "neutral"
  | "info"
  | "good"
  | "accent"
  | "warn"
  | "bad";

export interface PermissionOption<T extends string> {
  value: T;
  label: ReactNode;
  description?: ReactNode;
  icon?: IconName;
  tone?: PermissionTone;
  badge?: ReactNode;
}

export interface PermissionPickerProps<T extends string> {
  value: T;
  options: Array<PermissionOption<T>>;
  onChange: (value: T) => void;
  showLabel?: boolean;
  chevron?: boolean;
  title?: ReactNode;
  tooltip?: ReactNode | false;
  ariaLabel?: string;
  direction?: "up" | "down";
  align?: "left" | "right";
  size?: "sm" | "md";
  disabled?: boolean;
  className?: string;
}

const permissionButtonTone: Record<PermissionTone, string> = {
  neutral: TOOLBAR_GHOST,
  accent: TOOLBAR_ACTIVE,
  info: "border border-transparent bg-[color-mix(in_oklab,var(--info)_11%,transparent)] text-ink hover:bg-[color-mix(in_oklab,var(--info)_17%,transparent)] dark:bg-[color-mix(in_oklab,var(--info)_16%,transparent)] dark:hover:bg-[color-mix(in_oklab,var(--info)_23%,transparent)]",
  good: "border border-transparent bg-[color-mix(in_oklab,var(--good)_11%,transparent)] text-ink hover:bg-[color-mix(in_oklab,var(--good)_17%,transparent)] dark:bg-[color-mix(in_oklab,var(--good)_16%,transparent)] dark:hover:bg-[color-mix(in_oklab,var(--good)_23%,transparent)]",
  warn: "border border-transparent bg-[color-mix(in_oklab,var(--warn)_13%,transparent)] text-ink hover:bg-[color-mix(in_oklab,var(--warn)_20%,transparent)] dark:bg-[color-mix(in_oklab,var(--warn)_16%,transparent)] dark:hover:bg-[color-mix(in_oklab,var(--warn)_23%,transparent)]",
  bad: "border border-transparent bg-[color-mix(in_oklab,var(--bad)_11%,transparent)] text-ink hover:bg-[color-mix(in_oklab,var(--bad)_17%,transparent)] dark:bg-[color-mix(in_oklab,var(--bad)_16%,transparent)] dark:hover:bg-[color-mix(in_oklab,var(--bad)_23%,transparent)]",
};

const permissionIconTone: Record<PermissionTone, string> = {
  neutral: "text-ink2",
  accent: "text-accent",
  info: "text-info",
  good: "text-good",
  warn: "text-warn",
  bad: "text-bad",
};

const permissionOptionActiveBg: Record<PermissionTone, string> = {
  neutral: "bg-[color-mix(in_oklab,var(--accent-fill)_11%,transparent)] text-ink",
  accent: "bg-[color-mix(in_oklab,var(--accent-fill)_11%,transparent)] text-ink",
  info: "bg-[color-mix(in_oklab,var(--info)_11%,transparent)] text-ink",
  good: "bg-[color-mix(in_oklab,var(--good)_11%,transparent)] text-ink",
  warn: "bg-[color-mix(in_oklab,var(--warn)_13%,transparent)] text-ink",
  bad: "bg-[color-mix(in_oklab,var(--bad)_11%,transparent)] text-ink",
};

const permissionBadgeTone: Record<PermissionTone, string> = {
  neutral: "bg-[color-mix(in_oklab,var(--ink)_7%,transparent)] text-ink3",
  accent: "bg-[color-mix(in_oklab,var(--accent-fill)_15%,transparent)] text-accent",
  info: "bg-[color-mix(in_oklab,var(--info)_14%,transparent)] text-info",
  good: "bg-[color-mix(in_oklab,var(--good)_14%,transparent)] text-good",
  warn: "bg-[color-mix(in_oklab,var(--warn)_16%,transparent)] text-warn",
  bad: "bg-[color-mix(in_oklab,var(--bad)_14%,transparent)] text-bad",
};

function useListboxPopup(
  open: boolean,
  setOpen: Dispatch<SetStateAction<boolean>>,
  triggerRef: RefObject<HTMLButtonElement | null>,
) {
  const optionRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const restoreFocusRef = useRef(false);

  const close = useCallback(() => setOpen(false), [setOpen]);
  const closeAndRestoreFocus = useCallback(() => {
    restoreFocusRef.current = true;
    setOpen(false);
  }, [setOpen]);

  const scopeRef = useClickOutside<HTMLDivElement>(close);
  useOverlayEscape(open, closeAndRestoreFocus);

  useEffect(() => {
    if (open) {
      const activeEl = scopeRef.current?.querySelector<HTMLButtonElement>(
        '[aria-selected="true"]',
      );
      (activeEl ?? optionRefs.current[0])?.focus();
    } else if (restoreFocusRef.current) {
      restoreFocusRef.current = false;
      triggerRef.current?.focus();
    }
  }, [open, scopeRef, triggerRef]);

  const onListboxKeyDown = useCallback(
    (event: ReactKeyboardEvent<HTMLDivElement>) => {
      const items = optionRefs.current.filter(
        (el): el is HTMLButtonElement => el !== null,
      );
      if (items.length === 0) return;
      const current = items.indexOf(
        document.activeElement as HTMLButtonElement,
      );
      let next = -1;
      if (event.key === "ArrowDown") {
        next = current < 0 ? 0 : (current + 1) % items.length;
      } else if (event.key === "ArrowUp") {
        next =
          current < 0
            ? items.length - 1
            : (current - 1 + items.length) % items.length;
      } else if (event.key === "Home") {
        next = 0;
      } else if (event.key === "End") {
        next = items.length - 1;
      } else {
        return;
      }
      event.preventDefault();
      items[next]?.focus();
    },
    [],
  );

  const onScopeBlur = useCallback(
    (event: ReactFocusEvent<HTMLDivElement>) => {
      if (!event.currentTarget.contains(event.relatedTarget as Node)) close();
    },
    [close],
  );

  return {
    scopeRef,
    optionRefs,
    closeAndRestoreFocus,
    onListboxKeyDown,
    onScopeBlur,
  };
}

export function PermissionPicker<T extends string>({
  value,
  options,
  onChange,
  showLabel = false,
  chevron = false,
  title,
  tooltip,
  ariaLabel,
  direction = "up",
  align = "left",
  size = "md",
  disabled,
  className,
}: PermissionPickerProps<T>) {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const {
    scopeRef,
    optionRefs,
    closeAndRestoreFocus,
    onListboxKeyDown,
    onScopeBlur,
  } = useListboxPopup(open, setOpen, triggerRef);

  const selected = options.find((opt) => opt.value === value) ?? options[0];
  const tone: PermissionTone = selected?.tone ?? "neutral";
  const isNeutral = tone === "neutral";
  const iconName: IconName = selected?.icon ?? "shield";
  const iconSize = showLabel ? 14.5 : size === "sm" ? 15 : 16;

  const selectedLabel = selected?.label;
  const computedAriaLabel =
    ariaLabel ??
    (typeof selectedLabel === "string" && selectedLabel
      ? selectedLabel
      : undefined);
  const showSrOnlyLabel =
    !showLabel && computedAriaLabel === undefined && selectedLabel !== undefined;
  const tooltipContent =
    tooltip === false
      ? undefined
      : (tooltip ?? (!showLabel ? selectedLabel : undefined));

  const triggerBtn = (
    <motion.button
      ref={triggerRef}
      type="button"
      disabled={disabled}
      aria-label={computedAriaLabel}
      aria-haspopup="listbox"
      aria-expanded={open}
      whileHover={disabled ? undefined : !showLabel ? { scale: 1.04 } : undefined}
      whileTap={disabled ? undefined : { scale: 0.94 }}
      transition={springs.tactile}
      onClick={() => setOpen((prev) => !prev)}
      className={cx(
        "group/perm inline-flex shrink-0 cursor-pointer items-center justify-center font-medium whitespace-nowrap transition-[background-color,border-color,color,box-shadow] duration-150 disabled:cursor-not-allowed disabled:opacity-45",
        TOOLBAR_FOCUS,
        !showLabel
          ? size === "sm"
            ? "h-[28px] w-[28px] rounded-[8px]"
            : "h-[30px] w-[30px] rounded-[9px]"
          : size === "sm"
            ? "h-[28px] gap-1.5 rounded-[8px] px-2 text-[11.5px]"
            : "h-[30px] gap-1.5 rounded-[9px] px-2.5 text-[12px]",
        isNeutral && open ? TOOLBAR_ACTIVE : permissionButtonTone[tone],
      )}
    >
      <Icon
        name={iconName}
        size={iconSize}
        weight={isNeutral && !open ? "regular" : "duotone"}
        className={cx(
          "shrink-0 transition-colors",
          isNeutral
            ? open
              ? "text-accent"
              : "text-ink2 group-hover/perm:text-ink"
            : permissionIconTone[tone],
        )}
      />
      {showSrOnlyLabel ? <span className="sr-only">{selectedLabel}</span> : null}
      {showLabel ? <span>{selected?.label}</span> : null}
      {showLabel && chevron ? (
        <motion.span
          animate={{ rotate: open ? 180 : 0 }}
          transition={springs.snappy}
          className="inline-flex shrink-0 text-ink3"
        >
          <Icon name="chevronDown" size={11} weight="regular" />
        </motion.span>
      ) : null}
    </motion.button>
  );

  return (
    <div
      ref={scopeRef}
      onBlur={onScopeBlur}
      className={cx("relative inline-flex", className)}
    >
      {tooltipContent ? (
        <Tooltip content={tooltipContent} side="top" disabled={disabled || open}>
          {triggerBtn}
        </Tooltip>
      ) : (
        triggerBtn
      )}

      <Popover
        open={open}
        direction={direction}
        className={cx(
          "absolute z-50 w-[244px]",
          align === "left" ? "left-0" : "right-0",
          direction === "up" ? "bottom-[calc(100%+8px)]" : "top-[calc(100%+8px)]",
        )}
      >
        {title ? (
          <div className="px-2.5 pb-1 pt-1.5 text-[10.5px] font-medium text-ink3">
            {title}
          </div>
        ) : null}
        <div
          role="listbox"
          aria-label={computedAriaLabel}
          onKeyDown={onListboxKeyDown}
          className="space-y-0.5 p-1"
        >
          {options.map((opt, index) => {
            const active = opt.value === value;
            const optTone: PermissionTone = opt.tone ?? "neutral";
            return (
              <button
                key={opt.value}
                ref={(el) => {
                  optionRefs.current[index] = el;
                }}
                type="button"
                role="option"
                aria-selected={active}
                onClick={() => {
                  onChange(opt.value);
                  closeAndRestoreFocus();
                }}
                className={cx(
                  "flex w-full cursor-pointer items-start gap-2.5 rounded-[9px] px-2.5 py-2 text-left transition-colors outline-none focus-visible:ring-2 focus-visible:ring-accent-ring/65",
                  active
                    ? permissionOptionActiveBg[optTone]
                    : "text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_5%,transparent)] hover:text-ink",
                )}
              >
                <Icon
                  name={opt.icon ?? "shield"}
                  size={15}
                  weight={active ? "duotone" : "regular"}
                  className={cx(
                    "mt-0.5 shrink-0",
                    optTone === "neutral"
                      ? active
                        ? "text-accent"
                        : "text-ink3"
                      : permissionIconTone[optTone],
                  )}
                />
                <span className="min-w-0 flex-1">
                  <span className="flex items-center gap-1.5 text-[12px] font-medium text-ink">
                    <span className="truncate">{opt.label}</span>
                    {opt.badge ? (
                      <span
                        className={cx(
                          "shrink-0 rounded-full px-1.5 py-px text-[9.5px] font-medium",
                          permissionBadgeTone[optTone],
                        )}
                      >
                        {opt.badge}
                      </span>
                    ) : null}
                  </span>
                  {opt.description ? (
                    <span className="mt-0.5 block text-[11px] leading-[1.45] text-ink3">
                      {opt.description}
                    </span>
                  ) : null}
                </span>
                {active ? (
                  <Icon
                    name="check"
                    size={13}
                    className={cx(
                      "mt-0.5 shrink-0",
                      optTone === "neutral"
                        ? "text-accent"
                        : permissionIconTone[optTone],
                    )}
                  />
                ) : null}
              </button>
            );
          })}
        </div>
      </Popover>
    </div>
  );
}

/* ——— 6. AttachmentChip：附件胶囊 ——— */

export type AttachmentKind = "image" | "file" | "code" | "audio";

const attachmentIcon: Record<AttachmentKind, IconName> = {
  image: "image",
  file: "fileText",
  code: "code",
  audio: "waveform",
};

export function AttachmentChip({
  name,
  meta,
  kind = "file",
  thumbnail,
  preview,
  loading,
  onRemove,
  className,
}: {
  name: string;
  meta?: string;
  kind?: AttachmentKind;
  thumbnail?: string;
  preview?: ReactNode;
  loading?: boolean;
  onRemove?: () => void;
  className?: string;
}) {
  return (
    <motion.div
      layout
      initial={{ opacity: 0, scale: 0.9, y: 4 }}
      animate={{ opacity: 1, scale: 1, y: 0 }}
      exit={{ opacity: 0, scale: 0.88, y: 2, transition: { duration: 0.14 } }}
      transition={springs.snappy}
      className={cx(
        "group/chip inline-flex max-w-[220px] items-center gap-2 rounded-[10px] border border-line bg-well/75 py-1.5 pl-1.5 pr-2 text-[11.5px] shadow-[var(--shadow-control)]",
        className,
      )}
    >
      {preview ? (
        <span className="shrink-0">{preview}</span>
      ) : thumbnail ? (
        <img
          src={thumbnail}
          alt={name}
          className="h-7 w-7 shrink-0 rounded-[7px] border border-line object-cover"
        />
      ) : (
        <span className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[7px] border border-line bg-surface text-accent">
          {loading ? (
            <Spinner size={13} />
          ) : (
            <Icon name={attachmentIcon[kind]} size={15} />
          )}
        </span>
      )}
      <div className="min-w-0 flex-1">
        <div className="truncate font-medium leading-tight text-ink">{name}</div>
        {meta ? (
          <div className="mt-0.5 truncate font-mono text-[10px] leading-tight text-ink3">
            {meta}
          </div>
        ) : null}
      </div>
      {onRemove ? (
        <button
          type="button"
          aria-label={`移除 ${name}`}
          onClick={onRemove}
          className="flex h-5 w-5 shrink-0 cursor-pointer items-center justify-center rounded-full text-ink3 transition-colors hover:bg-surface hover:text-ink"
        >
          <Icon name="close" size={11} weight="bold" />
        </button>
      ) : null}
    </motion.div>
  );
}

/* ——— 7. ComposerQueue：停靠在输入框正上方的待发送队列托盘 ——— */

export interface ComposerQueueItem {
  id: string;
  preview: string;
  fullText: string;
  imageCount: number;
  fileNames: string[];
  videoMode?: boolean;
}

export interface ComposerQueueProps {
  items: ComposerQueueItem[];
  streaming: boolean;
  dispatchingId: string | null;
  title: string;
  statusHint: string;
  sendNowLabel: string;
  sendingNowLabel: string;
  sendNowTooltip: string;
  editTooltip: string;
  removeTooltip: string;
  clearAllLabel: string;
  imageCountLabel: (count: number) => string;
  fileCountLabel: (count: number) => string;
  videoLabel: string;
  onSendNow: (id: string) => void;
  onEdit: (id: string) => void;
  onRemove: (id: string) => void;
  onClearAll: () => void;
  className?: string;
}

export function ComposerQueue({
  items,
  streaming,
  dispatchingId,
  title,
  statusHint,
  sendNowLabel,
  sendingNowLabel,
  sendNowTooltip,
  editTooltip,
  removeTooltip,
  clearAllLabel,
  imageCountLabel,
  fileCountLabel,
  videoLabel,
  onSendNow,
  onEdit,
  onRemove,
  onClearAll,
  className,
}: ComposerQueueProps) {
  const hasDispatching = Boolean(dispatchingId);
  return (
    <div className={cx("flex flex-col", className)}>
      <div className="flex items-center justify-between gap-2 border-b border-line/60 px-3 py-1.5">
        <div className="flex min-w-0 items-center gap-1.5">
          {hasDispatching ? (
            <Spinner size={12} className="shrink-0 text-accent" />
          ) : streaming ? (
            <Icon
              name="clock"
              size={12.5}
              weight="duotone"
              className="shrink-0 text-accent"
            />
          ) : (
            <Icon
              name="pause"
              size={12.5}
              weight="duotone"
              className="shrink-0 text-warn"
            />
          )}
          <span className="shrink-0 text-[11.5px] font-medium text-ink">
            {title}
          </span>
          <span className="num inline-flex h-[17px] min-w-[17px] shrink-0 items-center justify-center rounded-full bg-[color-mix(in_oklab,var(--accent-fill)_14%,transparent)] px-1.5 text-[10px] font-semibold leading-none text-accent">
            {items.length}
          </span>
          <span className="min-w-0 truncate text-[11px] text-ink3">
            {statusHint}
          </span>
        </div>
        {items.length > 1 ? (
          <button
            type="button"
            disabled={hasDispatching}
            onClick={onClearAll}
            className={cx(
              "shrink-0 cursor-pointer rounded-[6px] px-1.5 py-0.5 text-[11px] font-medium text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink disabled:cursor-not-allowed disabled:opacity-45",
              TOOLBAR_FOCUS,
            )}
          >
            {clearAllLabel}
          </button>
        ) : null}
      </div>

      <div className="max-h-[164px] space-y-0.5 overflow-y-auto px-1.5 py-1">
        <AnimatePresence initial={false}>
          {items.map((item, index) => {
            const isDispatching = dispatchingId === item.id;
            const isNext = index === 0 || isDispatching;
            const attachmentLabel =
              item.fileNames.length === 1
                ? item.fileNames[0]
                : fileCountLabel(item.fileNames.length);
            return (
              <motion.div
                key={item.id}
                layout="position"
                initial={{ opacity: 0, y: 6 }}
                animate={{ opacity: 1, y: 0 }}
                exit={{ opacity: 0, y: -4, transition: { duration: 0.14 } }}
                transition={springs.snappy}
                className={cx(
                  "group/qitem flex items-center gap-2 rounded-[9px] px-2 py-1.5 transition-colors",
                  isDispatching
                    ? "bg-[color-mix(in_oklab,var(--accent-fill)_8%,transparent)]"
                    : "hover:bg-[color-mix(in_oklab,var(--ink)_4%,transparent)]",
                )}
              >
                <span
                  className={cx(
                    "num inline-flex h-[18px] min-w-[18px] shrink-0 items-center justify-center rounded-[6px] font-mono text-[10px] font-semibold leading-none",
                    isNext
                      ? "bg-[color-mix(in_oklab,var(--accent-fill)_14%,transparent)] text-accent"
                      : "bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] text-ink3",
                  )}
                >
                  {isDispatching ? <Spinner size={10} /> : index + 1}
                </span>

                <div
                  title={item.fullText}
                  onDoubleClick={() => {
                    if (!isDispatching) onEdit(item.id);
                  }}
                  className="flex min-w-0 flex-1 items-center gap-1.5"
                >
                  {item.preview ? (
                    <span className="min-w-0 truncate text-[12.5px] leading-[1.4] text-ink">
                      {item.preview}
                    </span>
                  ) : null}
                  {item.videoMode ? (
                    <span className="inline-flex shrink-0 items-center gap-1 rounded-[5px] border border-line/70 bg-surface/80 px-1.5 py-px text-[10px] font-medium text-accent">
                      <Icon name="film" size={10} />
                      <span>{videoLabel}</span>
                    </span>
                  ) : null}
                  {item.imageCount > 0 ? (
                    <span className="inline-flex shrink-0 items-center gap-1 rounded-[5px] border border-line/70 bg-surface/80 px-1.5 py-px text-[10px] text-ink2">
                      <Icon name="image" size={10} />
                      <span>{imageCountLabel(item.imageCount)}</span>
                    </span>
                  ) : null}
                  {item.fileNames.length > 0 ? (
                    <span className="inline-flex max-w-[140px] shrink-0 items-center gap-1 rounded-[5px] border border-line/70 bg-surface/80 px-1.5 py-px text-[10px] text-ink2">
                      <Icon name="fileText" size={10} className="shrink-0" />
                      <span className="truncate">{attachmentLabel}</span>
                    </span>
                  ) : null}
                </div>

                <div className="flex shrink-0 items-center gap-1">
                  <Tooltip content={sendNowTooltip} side="top" disabled={hasDispatching}>
                    <button
                      type="button"
                      disabled={hasDispatching}
                      onClick={() => onSendNow(item.id)}
                      className={cx(
                        "inline-flex h-[24px] shrink-0 cursor-pointer items-center gap-1 rounded-[7px] px-2 text-[11px] font-medium whitespace-nowrap transition-colors disabled:cursor-not-allowed disabled:opacity-50",
                        "bg-[color-mix(in_oklab,var(--accent-fill)_12%,transparent)] text-accent hover:bg-[color-mix(in_oklab,var(--accent-fill)_19%,transparent)] dark:bg-[color-mix(in_oklab,var(--accent-fill)_18%,transparent)] dark:hover:bg-[color-mix(in_oklab,var(--accent-fill)_26%,transparent)]",
                        TOOLBAR_FOCUS,
                      )}
                    >
                      {isDispatching ? (
                        <Spinner size={11} />
                      ) : (
                        <Icon name="arrowUp" size={11} weight="bold" />
                      )}
                      <span>{isDispatching ? sendingNowLabel : sendNowLabel}</span>
                    </button>
                  </Tooltip>
                  <Tooltip content={editTooltip} side="top" disabled={isDispatching}>
                    <button
                      type="button"
                      aria-label={editTooltip}
                      disabled={isDispatching}
                      onClick={() => onEdit(item.id)}
                      className={cx(
                        "inline-flex h-[24px] w-[24px] shrink-0 cursor-pointer items-center justify-center rounded-[7px] transition-colors disabled:cursor-not-allowed disabled:opacity-45",
                        TOOLBAR_GHOST,
                        TOOLBAR_FOCUS,
                      )}
                    >
                      <Icon name="compose" size={12.5} weight="regular" />
                    </button>
                  </Tooltip>
                  <Tooltip content={removeTooltip} side="top" disabled={isDispatching}>
                    <button
                      type="button"
                      aria-label={removeTooltip}
                      disabled={isDispatching}
                      onClick={() => onRemove(item.id)}
                      className={cx(
                        "inline-flex h-[24px] w-[24px] shrink-0 cursor-pointer items-center justify-center rounded-[7px] border border-transparent bg-transparent text-ink3 transition-colors hover:bg-[color-mix(in_oklab,var(--bad)_10%,transparent)] hover:text-bad disabled:cursor-not-allowed disabled:opacity-45",
                        TOOLBAR_FOCUS,
                      )}
                    >
                      <Icon name="close" size={11.5} weight="bold" />
                    </button>
                  </Tooltip>
                </div>
              </motion.div>
            );
          })}
        </AnimatePresence>
      </div>
    </div>
  );
}

/* ——— 8. Composer：统一对话输入容器（120Hz 轻量呼吸边框） ——— */

export type ComposerGlowMode = "always" | "active" | "streaming" | "off";

export function Composer({
  queue,
  attachments,
  left,
  right,
  streaming = false,
  glow = "always",
  dragging = false,
  dropLabel = "松开以添加附件",
  className,
  children,
}: {
  queue?: ReactNode;
  attachments?: ReactNode;
  left?: ReactNode;
  right?: ReactNode;
  streaming?: boolean;
  glow?: ComposerGlowMode;
  dragging?: boolean;
  dropLabel?: ReactNode;
  className?: string;
  children: ReactNode;
}) {
  const [focused, setFocused] = useState(false);

  const glowActive =
    glow === "always"
      ? true
      : glow === "active"
        ? focused || streaming
        : glow === "streaming"
          ? streaming
          : false;

  return (
    <div
      onFocus={() => setFocused(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          setFocused(false);
        }
      }}
      className={cx("w-full", className)}
    >
      <AnimatePresence initial={false}>
        {queue ? (
          <motion.div
            key="queue-tray"
            initial={{ opacity: 0, height: 0, y: 8 }}
            animate={{ opacity: 1, height: "auto", y: 0 }}
            exit={{ opacity: 0, height: 0, y: 6 }}
            transition={{ duration: 0.22, ease: easings.smooth }}
            className="overflow-hidden px-5"
          >
            <div
              className={cx(
                "relative rounded-t-[14px] border border-b-0 bg-[color-mix(in_oklab,var(--surface)_68%,var(--well))] backdrop-blur-sm shadow-[inset_0_-6px_10px_-8px_rgba(0,0,0,0.12)] transition-colors duration-200 dark:shadow-[inset_0_-6px_12px_-8px_rgba(0,0,0,0.45)]",
                streaming
                  ? "border-accent-line/70"
                  : focused
                    ? "border-accent-line/45"
                    : "border-line-strong/75",
              )}
            >
              {queue}
            </div>
          </motion.div>
        ) : null}
      </AnimatePresence>

      <div className="relative rounded-[20px] p-[1.5px]">
        {/* 轻量流式呼吸边框：静态渐变 + 纯 opacity 合成器动画，替代旋转
            conic-gradient 大图层，避免流式期间争抢 GPU。 */}
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 rounded-[20px] bg-line-strong/75"
        />
        <span
          aria-hidden="true"
          className={cx(
            "pointer-events-none absolute inset-0 rounded-[20px] transition-opacity duration-300",
            glowActive ? "mina-streaming-border" : "opacity-0",
          )}
          style={{
            background:
              "linear-gradient(135deg, var(--accent-line), var(--accent-fill), var(--accent-line))",
          }}
        />
        <div className="relative z-10 flex flex-col rounded-[18.5px] bg-surface">
          <AnimatePresence initial={false}>
            {attachments ? (
              <motion.div
                key="attachments"
                initial={{ opacity: 0, height: 0 }}
                animate={{ opacity: 1, height: "auto" }}
                exit={{ opacity: 0, height: 0 }}
                transition={{ duration: 0.2, ease: easings.smooth }}
                className="overflow-hidden"
              >
                <div className="flex flex-wrap items-center gap-2 border-b border-line/70 px-3 py-2">
                  {attachments}
                </div>
              </motion.div>
            ) : null}
          </AnimatePresence>

          <div className="px-3.5 pb-1.5 pt-3">{children}</div>

          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-1.5 px-2.5 pb-2.5 pt-1">
            <div className="flex min-w-0 flex-wrap items-center gap-1">{left}</div>
            <div className="flex min-w-0 flex-wrap items-center gap-1.5">{right}</div>
          </div>

          <AnimatePresence>
            {dragging ? (
              <motion.div
                key="drop"
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                transition={{ duration: 0.14 }}
                className="pointer-events-none absolute inset-0 z-20 flex items-center justify-center gap-2 rounded-[18.5px] border-2 border-dashed border-accent-line bg-[color-mix(in_oklab,var(--surface)_90%,var(--accent-soft))] text-[13px] font-semibold text-accent"
              >
                <Icon name="download" size={18} />
                <span>{dropLabel}</span>
              </motion.div>
            ) : null}
          </AnimatePresence>
        </div>
      </div>
    </div>
  );
}
