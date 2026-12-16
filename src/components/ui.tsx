// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import {
  forwardRef,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
  type TextareaHTMLAttributes,
} from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";

import { api } from "../lib/api";
import { copyText, cx } from "../lib/format";
import { Icon, type IconName } from "./Icon";

function isReducedMotion(): boolean {
  if (typeof document === "undefined") return false;
  return (
    document.documentElement.classList.contains("reduce-motion") ||
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

export function usePresence(open: boolean, exitMs = 180) {
  const [mounted, setMounted] = useState(open);
  const [state, setState] = useState<"open" | "closing">(open ? "open" : "closing");

  useEffect(() => {
    if (open) {
      setMounted(true);
      setState("open");
      return;
    }
    if (!mounted) return;
    if (isReducedMotion()) {
      setMounted(false);
      return;
    }
    setState("closing");
    const timer = window.setTimeout(() => setMounted(false), exitMs);
    return () => window.clearTimeout(timer);
  }, [open, mounted, exitMs]);

  return { mounted, state };
}

type ButtonVariant = "primary" | "secondary" | "ghost" | "soft" | "danger";
type ButtonSize = "xs" | "sm" | "md" | "icon" | "iconSm" | "iconXs";

interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: IconName;
  loading?: boolean;
  pill?: boolean;
}

const buttonVariants: Record<ButtonVariant, string> = {
  primary:
    "btn-primary text-on-accent border border-transparent",
  secondary:
    "bg-white/90 text-ink border border-black/[0.11] shadow-[0_1px_2px_rgba(0,0,0,0.04)] hover:bg-well/70 hover:border-black/[0.16] dark:bg-white/[0.045] dark:border-white/[0.10] dark:shadow-[inset_0_1px_0_rgba(255,255,255,0.05)] dark:hover:bg-white/[0.08] dark:hover:border-white/[0.16]",
  ghost:
    "bg-transparent text-ink2 border border-transparent hover:bg-[color-mix(in_oklab,var(--ink)_8%,transparent)] hover:text-ink",
  soft:
    "bg-accent-soft text-accent border border-accent-line/65 hover:bg-[color-mix(in_oklab,var(--accent-fill)_15%,transparent)] hover:border-accent-line",
  danger:
    "bg-[color-mix(in_oklab,var(--bad)_10%,transparent)] text-bad border border-[color-mix(in_oklab,var(--bad)_24%,transparent)] hover:bg-[color-mix(in_oklab,var(--bad)_16%,transparent)]",
};

const buttonSizes: Record<ButtonSize, string> = {
  xs: "h-[26px] px-2.5 text-[11.5px] rounded-[7px] gap-1",
  sm: "h-[30px] px-3 text-[12px] rounded-[8px] gap-1.5",
  md: "h-[34px] px-3.5 text-[13px] rounded-[9px] gap-1.5",
  icon: "h-[34px] w-[34px] rounded-[9px] justify-center",
  iconSm: "h-[28px] w-[28px] rounded-[8px] justify-center",
  iconXs: "h-[24px] w-[24px] rounded-[7px] justify-center",
};

function buttonIconSize(size: ButtonSize): number {
  if (size === "xs" || size === "iconXs") return 12;
  if (size === "sm" || size === "iconSm") return 13.5;
  return 15;
}

export function Button({
  variant = "secondary",
  size = "md",
  icon,
  loading,
  pill,
  className,
  children,
  disabled,
  ...rest
}: ButtonProps) {
  const iconPx = buttonIconSize(size);
  return (
    <button
      className={cx(
        "inline-flex shrink-0 items-center justify-center font-medium whitespace-nowrap transition-[background-color,border-color,color,filter,transform,box-shadow] duration-150 ease-[var(--ease-spring)] outline-none active:scale-[0.975]",
        "focus-visible:ring-2 focus-visible:ring-accent/25 disabled:opacity-45 disabled:pointer-events-none",
        buttonVariants[variant],
        buttonSizes[size],
        pill && "!rounded-full",
        className,
      )}
      disabled={disabled || loading}
      {...rest}
    >
      {loading ? (
        <Spinner size={Math.max(11, iconPx - 1)} />
      ) : icon ? (
        <Icon name={icon} size={iconPx} className="shrink-0" />
      ) : null}
      {children}
    </button>
  );
}

export function IconButton({
  icon,
  label,
  size = "iconSm",
  variant = "ghost",
  ...rest
}: Omit<ButtonProps, "children" | "icon"> & { icon: IconName; label: string }) {
  return (
    <Button
      size={size}
      variant={variant}
      icon={icon}
      title={label}
      aria-label={label}
      {...rest}
    />
  );
}

export function Card({
  className,
  interactive = false,
  children,
  ...rest
}: React.HTMLAttributes<HTMLDivElement> & { interactive?: boolean }) {
  return (
    <div
      className={cx(
        "rounded-[12px] border border-line bg-canvas",
        interactive && "interactive-card",
        className,
      )}
      {...rest}
    >
      {children}
    </div>
  );
}

export function SectionHeader({
  title,
  detail,
  actions,
  className,
}: {
  title: ReactNode;
  detail?: ReactNode;
  actions?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx("mb-3 flex items-end justify-between gap-4", className)}>
      <div className="min-w-0">
        <h2 className="text-[14px] font-semibold tracking-[-0.01em] text-ink">{title}</h2>
        {detail ? (
          <p className="mt-0.5 text-[12px] leading-[1.45] text-ink3">{detail}</p>
        ) : null}
      </div>
      {actions ? <div className="flex shrink-0 items-center gap-1.5">{actions}</div> : null}
    </div>
  );
}

/// 设置内页（引擎、模型、画廊）的顶栏：左边一行状态或分区，右边动作。
/// 页面名已经在左侧导航里，正文不再重复一遍大标题与图标徽章。
export function PanelToolbar({
  children,
  actions,
  className,
}: {
  children?: ReactNode;
  actions?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "settings-card flex flex-wrap items-center justify-between gap-x-4 gap-y-2 rounded-[14px] px-4 py-2.5",
        className,
      )}
    >
      {children ? (
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-[11.5px] text-ink3">
          {children}
        </div>
      ) : null}
      {actions ? (
        <div className="ml-auto flex shrink-0 items-center gap-1.5">{actions}</div>
      ) : null}
    </div>
  );
}

type Tone = "neutral" | "accent" | "good" | "bad" | "warn" | "info";

const toneClasses: Record<Tone, string> = {
  neutral: "bg-well text-ink2 border-line",
  accent: "bg-accent-soft text-accent border-accent-line",
  good:
    "bg-[color-mix(in_oklab,var(--good)_11%,transparent)] text-good border-[color-mix(in_oklab,var(--good)_24%,transparent)]",
  bad:
    "bg-[color-mix(in_oklab,var(--bad)_10%,transparent)] text-bad border-[color-mix(in_oklab,var(--bad)_24%,transparent)]",
  warn:
    "bg-[color-mix(in_oklab,var(--warn)_12%,transparent)] text-warn border-[color-mix(in_oklab,var(--warn)_24%,transparent)]",
  info:
    "bg-[color-mix(in_oklab,var(--info)_10%,transparent)] text-info border-[color-mix(in_oklab,var(--info)_24%,transparent)]",
};

export function Pill({
  children,
  tone = "neutral",
  dot,
  className,
}: {
  children: ReactNode;
  tone?: Tone;
  dot?: boolean;
  className?: string;
}) {
  return (
    <span
      className={cx(
        "inline-flex h-[22px] items-center gap-1.5 rounded-full border px-2.5 text-[11px] font-medium whitespace-nowrap",
        toneClasses[tone],
        className,
      )}
    >
      {dot ? <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-current" /> : null}
      {children}
    </span>
  );
}

export function Switch({
  checked,
  onChange,
  disabled,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
  label?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cx(
        "group relative h-[22px] w-[38px] shrink-0 rounded-full border transition-[background-color,border-color,box-shadow] duration-200 ease-[var(--ease-spring)] outline-none",
        "focus-visible:ring-2 focus-visible:ring-accent/30 disabled:opacity-40",
        checked
          ? "border-transparent bg-accent-fill shadow-[0_0_0_2px_var(--accent-soft)]"
          : "border-line-strong bg-[color-mix(in_oklab,var(--ink3)_32%,transparent)] shadow-[inset_0_1px_2px_rgba(0,0,0,0.10)] dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.35)]",
      )}
    >
      <span
        className={cx(
          "absolute left-[2px] top-[2px] h-[16px] w-[16px] rounded-full bg-white shadow-[0_1px_3px_rgba(0,0,0,0.22)] transition-transform duration-[240ms] ease-[var(--ease-spring-snappy)] group-active:scale-x-110",
          checked ? "translate-x-[16px] origin-right" : "translate-x-0 origin-left",
        )}
      />
    </button>
  );
}

export function Segmented<T extends string>({
  value,
  options,
  onChange,
  className,
  size = "md",
  variant = "surface",
}: {
  value: T;
  options: Array<{ value: T; label: ReactNode; icon?: IconName }>;
  onChange: (value: T) => void;
  className?: string;
  size?: "sm" | "md";
  variant?: "surface" | "accent";
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const itemRefs = useRef<Record<string, HTMLButtonElement | null>>({});
  const [indicator, setIndicator] = useState<{ left: number; width: number; ready: boolean }>({
    left: 0,
    width: 0,
    ready: false,
  });

  useLayoutEffect(() => {
    const update = () => {
      const activeEl = itemRefs.current[value];
      if (!activeEl) return;
      setIndicator((prev) => ({
        left: activeEl.offsetLeft,
        width: activeEl.offsetWidth,
        ready: prev.ready || prev.width > 0,
      }));
    };
    update();
    // Enable spring transition after the first non-zero paint so it doesn't slide from 0px on mount.
    const raf = requestAnimationFrame(() => {
      const activeEl = itemRefs.current[value];
      if (activeEl) {
        setIndicator({
          left: activeEl.offsetLeft,
          width: activeEl.offsetWidth,
          ready: true,
        });
      }
    });
    const node = containerRef.current;
    if (!node) return () => cancelAnimationFrame(raf);
    const observer = new ResizeObserver(update);
    observer.observe(node);
    return () => {
      cancelAnimationFrame(raf);
      observer.disconnect();
    };
  }, [value, options.length, size]);

  return (
    <div
      ref={containerRef}
      className={cx(
        "tactile-trough relative inline-flex items-center gap-0.5 rounded-[11px] p-[3px]",
        className,
      )}
    >
      {indicator.width > 0 ? (
        <span
          aria-hidden="true"
          className={cx(
            "pointer-events-none absolute top-[3px] bottom-[3px] left-0 rounded-[8px]",
            indicator.ready &&
              "transition-[transform,width,opacity] duration-[250ms] ease-[var(--ease-spring)]",
            variant === "accent"
              ? "btn-primary"
              : "tactile-keycap",
          )}
          style={{
            width: indicator.width,
            transform: `translateX(${indicator.left}px)`,
          }}
        />
      ) : null}
      {options.map((option) => {
        const active = value === option.value;
        return (
          <button
            key={option.value}
            ref={(el) => {
              itemRefs.current[option.value] = el;
            }}
            type="button"
            onClick={() => onChange(option.value)}
            className={cx(
              "relative z-10 inline-flex items-center gap-1.5 rounded-[7px] font-medium whitespace-nowrap transition-colors duration-150 tactile",
              size === "sm" ? "h-[24px] px-2.5 text-[11.5px]" : "h-[28px] px-3 text-[12.5px]",
              active
                ? variant === "accent"
                  ? "text-on-accent"
                  : "text-ink"
                : "text-ink2 hover:text-ink",
            )}
          >
            {option.icon ? <Icon name={option.icon} size={12.5} /> : null}
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

export function Collapsible({
  open,
  children,
  className,
}: {
  open: boolean;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "grid transition-[grid-template-rows,opacity] duration-[240ms] ease-[var(--ease-spring)]",
        open ? "grid-rows-[1fr] opacity-100" : "grid-rows-[0fr] opacity-0",
        className,
      )}
      aria-hidden={!open || undefined}
      inert={!open}
    >
      <div className="min-h-0 overflow-hidden">{children}</div>
    </div>
  );
}

export const Popover = forwardRef<
  HTMLDivElement,
  {
    open: boolean;
    direction?: "down" | "up";
    className?: string;
    children: ReactNode;
  }
>(function Popover({ open, direction = "down", className, children }, ref) {
  const { mounted, state } = usePresence(open, 140);
  if (!mounted) return null;
  const enterAnim = direction === "up" ? "animate-popover-up-in" : "animate-popover-in";
  return (
    <div
      ref={ref}
      data-native-overlay=""
      className={cx(
        "glass-panel overflow-hidden rounded-[12px] p-1",
        state === "closing" ? "animate-popover-out pointer-events-none" : enterAnim,
        className,
      )}
    >
      {children}
    </div>
  );
});

export function MenuItem({
  icon,
  label,
  onClick,
  active,
  danger,
  disabled,
  shortcut,
  className,
}: {
  icon?: IconName;
  label: ReactNode;
  onClick: () => void;
  active?: boolean;
  danger?: boolean;
  disabled?: boolean;
  shortcut?: string;
  className?: string;
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={cx(
        "flex h-[30px] w-full items-center gap-2 rounded-[7px] px-2.5 text-left text-[12px] transition-colors duration-100",
        disabled
          ? "cursor-not-allowed text-ink3/45"
          : danger
            ? "text-bad hover:bg-[color-mix(in_oklab,var(--bad)_10%,transparent)]"
            : active
              ? "bg-accent-soft font-medium text-ink"
              : "text-ink2 hover:bg-[color-mix(in_oklab,var(--ink)_6%,transparent)] hover:text-ink",
        className,
      )}
    >
      {icon ? (
        <Icon
          name={icon}
          size={13}
          className={cx(
            "shrink-0",
            danger ? "text-bad" : active ? "text-accent" : "text-ink3",
          )}
        />
      ) : null}
      <span className="min-w-0 flex-1 truncate">{label}</span>
      {active ? <Icon name="check" size={12} className="shrink-0 text-accent" /> : null}
      {shortcut ? (
        <kbd className="shrink-0 rounded-[4px] border border-line bg-well px-1 py-px font-mono text-[10px] text-ink3">
          {shortcut}
        </kbd>
      ) : null}
    </button>
  );
}

export function MenuDivider() {
  return <div className="mx-1.5 my-1 h-px bg-line" />;
}

export function MenuLabel({ children }: { children: ReactNode }) {
  return (
    <div className="px-2.5 py-1 text-[10.5px] font-medium tracking-[0.02em] text-ink3">
      {children}
    </div>
  );
}

export function PulseDot({
  color = "var(--good)",
  size = 6,
  active = true,
  className,
}: {
  color?: string;
  size?: number;
  active?: boolean;
  className?: string;
}) {
  return (
    <span
      className={cx("relative inline-flex shrink-0 items-center justify-center", className)}
      style={{ width: size, height: size }}
    >
      {active ? (
        <span
          className="animate-pulse-ring absolute inset-0 rounded-full"
          style={{ backgroundColor: color }}
        />
      ) : null}
      <span
        className="relative rounded-full"
        style={{ width: size, height: size, backgroundColor: color }}
      />
    </span>
  );
}

export const Input = forwardRef<
  HTMLInputElement,
  InputHTMLAttributes<HTMLInputElement>
>(function Input({ className, ...rest }, ref) {
  return (
    <input
      ref={ref}
      className={cx(
        "h-[34px] w-full rounded-[9px] border border-line-strong/70 bg-[#fafafa] px-3 text-[13px] text-ink shadow-[inset_0_1px_1px_rgba(0,0,0,0.025)] transition-[border-color,box-shadow,background-color] duration-150 dark:bg-black/25 dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.28)]",
        "placeholder:text-ink3 focus:border-accent-fill focus:bg-canvas focus:outline-none focus:ring-2 focus:ring-accent/20 dark:focus:bg-well/60",
        className,
      )}
      {...rest}
    />
  );
});

export const SearchInput = forwardRef<
  HTMLInputElement,
  Omit<InputHTMLAttributes<HTMLInputElement>, "onChange" | "size"> & {
    value: string;
    onChange: (value: string) => void;
    size?: "sm" | "md";
    containerClassName?: string;
  }
>(function SearchInput(
  { value, onChange, size = "md", containerClassName, className, placeholder, ...rest },
  ref,
) {
  const { t } = useTranslation();
  return (
    <div className={cx("relative", containerClassName)}>
      <Icon
        name="search"
        size={size === "sm" ? 13 : 14}
        className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-ink3"
      />
      <Input
        ref={ref}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder={placeholder ?? t("common.search")}
        className={cx(
          size === "sm" ? "h-[30px] rounded-[8px] pl-8 text-[12px]" : "h-[34px] pl-8.5",
          value ? "pr-7" : "pr-3",
          className,
        )}
        {...rest}
      />
      {value ? (
        <button
          type="button"
          onClick={() => onChange("")}
          aria-label={t("common.clearSearch")}
          className="absolute right-1.5 top-1/2 flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded-full text-ink3 transition-colors hover:bg-well hover:text-ink"
        >
          <Icon name="close" size={11} />
        </button>
      ) : null}
    </div>
  );
});

export function Select<T extends string>({
  value,
  options,
  onChange,
  icon,
  placeholder,
  size = "md",
  className,
  menuWidth,
}: {
  value: T;
  options: Array<{ value: T; label: ReactNode; disabled?: boolean }>;
  onChange: (value: T) => void;
  icon?: IconName;
  placeholder?: string;
  size?: "sm" | "md";
  className?: string;
  menuWidth?: number | string;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const close = useCallback(() => setOpen(false), []);
  const ref = useClickOutside<HTMLDivElement>(close);
  useOverlayEscape(open, close);

  const selected = options.find((item) => item.value === value);

  return (
    <div className={cx("relative inline-block", className)} ref={ref}>
      <button
        type="button"
        onClick={() => setOpen((prev) => !prev)}
        aria-expanded={open}
        aria-haspopup="listbox"
        className={cx(
          "inline-flex w-full items-center justify-between gap-2 border border-line-strong/75 bg-[#fafafa] text-left text-ink shadow-[inset_0_1px_1px_rgba(0,0,0,0.025)] transition-[border-color,box-shadow,background-color] duration-150 outline-none hover:border-line-strong hover:bg-well/50 focus-visible:ring-2 focus-visible:ring-accent/20 dark:bg-black/25 dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.28)] tactile",
          size === "sm"
            ? "h-[30px] rounded-[8px] px-2.5 text-[12px]"
            : "h-[34px] rounded-[9px] px-3 text-[13px]",
          open && "border-accent-line ring-2 ring-accent/15",
        )}
      >
        <span className="flex min-w-0 items-center gap-1.5">
          {icon ? <Icon name={icon} size={size === "sm" ? 12.5 : 13.5} className="shrink-0 text-ink3" /> : null}
          <span className={cx("truncate", selected ? "text-ink" : "text-ink3")}>
            {selected ? selected.label : placeholder ?? t("common.selectPlaceholder")}
          </span>
        </span>
        <Icon
          name="chevronDown"
          size={11}
          className={cx(
            "shrink-0 text-ink3 transition-transform duration-200 ease-[var(--ease-spring)]",
            open && "rotate-180",
          )}
        />
      </button>
      <Popover
        open={open}
        className="absolute left-0 top-[calc(100%+5px)] z-40 min-w-full !origin-top-left"
      >
        <div
          role="listbox"
          className="max-h-[240px] overflow-y-auto"
          style={menuWidth ? { width: menuWidth } : undefined}
        >
          {options.map((option) => (
            <MenuItem
              key={option.value}
              label={option.label}
              active={option.value === value}
              disabled={option.disabled}
              onClick={() => {
                onChange(option.value);
                setOpen(false);
              }}
            />
          ))}
        </div>
      </Popover>
    </div>
  );
}

export function Slider({
  value,
  min,
  max,
  step = 0.01,
  onChange,
  label,
  className,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (value: number) => void;
  label?: string;
  className?: string;
}) {
  const span = max - min || 1;
  const pct = Math.min(100, Math.max(0, ((value - min) / span) * 100));
  return (
    <div className={cx("group relative flex h-6 w-full items-center", className)}>
      <div className="relative h-[5px] w-full overflow-hidden rounded-full bg-well shadow-[var(--shadow-inset)]">
        <div
          className="h-full rounded-full bg-accent-fill transition-[width] duration-75"
          style={{ width: `${pct}%` }}
        />
      </div>
      <div
        aria-hidden="true"
        className="pointer-events-none absolute top-1/2 h-[15px] w-[15px] -translate-x-1/2 -translate-y-1/2 rounded-full border border-line-strong/70 bg-white shadow-[0_1px_4px_rgba(0,0,0,0.22)] transition-transform duration-150 ease-[var(--ease-spring-snappy)] group-hover:scale-110 group-active:scale-115"
        style={{ left: `clamp(7.5px, ${pct}%, calc(100% - 7.5px))` }}
      />
      <input
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-label={label}
        onChange={(event) => onChange(Number(event.target.value))}
        className="absolute inset-0 h-full w-full cursor-pointer opacity-0"
      />
    </div>
  );
}

export { cx } from "../lib/format";

export function Textarea({
  className,
  ...rest
}: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return (
    <textarea
      className={cx(
        "w-full resize-none rounded-[10px] border border-line-strong/70 bg-[#fafafa] px-3 py-2.5 text-[13px] leading-5 text-ink shadow-[inset_0_1px_1px_rgba(0,0,0,0.025)] transition-[border-color,box-shadow,background-color] duration-150 dark:bg-black/25 dark:shadow-[inset_0_1px_2px_rgba(0,0,0,0.28)]",
        "placeholder:text-ink3 focus:border-accent-fill focus:bg-canvas focus:outline-none focus:ring-2 focus:ring-accent/20 dark:focus:bg-well/60",
        className,
      )}
      {...rest}
    />
  );
}

export function Field({
  label,
  hint,
  children,
  className,
}: {
  label: ReactNode;
  hint?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <label className={cx("block", className)}>
      <span className="mb-1.5 flex items-baseline justify-between gap-3">
        <span className="text-[12.5px] font-medium text-ink2">{label}</span>
        {hint ? <span className="text-[11px] text-ink3">{hint}</span> : null}
      </span>
      {children}
    </label>
  );
}

export function Row({
  title,
  detail,
  children,
  className,
}: {
  title: ReactNode;
  detail?: ReactNode;
  children?: ReactNode;
  className?: string;
}) {
  return (
    <div
      className={cx(
        "flex items-center justify-between gap-6 border-b border-line py-3.5 last:border-b-0",
        className,
      )}
    >
      <div className="min-w-0">
        <div className="text-[13px] font-medium text-ink">{title}</div>
        {detail ? (
          <div className="mt-0.5 text-[11.5px] leading-[1.45] text-ink3">{detail}</div>
        ) : null}
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

export function Modal({
  open,
  onClose,
  title,
  children,
  width = 560,
  footer,
}: {
  open: boolean;
  onClose: () => void;
  title?: ReactNode;
  children: ReactNode;
  width?: number;
  footer?: ReactNode;
}) {
  const { t } = useTranslation();
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const isTop = useOverlayEscape(open, onClose);
  const { mounted, state } = usePresence(open, 190);

  // Remember the element that opened the dialog so focus can go back to it.
  // Content that receives autoFocus on mount is not a restore target.
  useLayoutEffect(() => {
    if (!open) return;
    const active = document.activeElement;
    previousFocusRef.current =
      active instanceof HTMLElement && !dialogRef.current?.contains(active)
        ? active
        : null;
  }, [open]);

  useLayoutEffect(() => {
    if (!open || !mounted) return;
    const dialog = dialogRef.current;
    if (!dialog) return;
    const previous = previousFocusRef.current;
    // Content mounted with autoFocus keeps its own target; everything else
    // lands on the dialog itself and Tabs into the content from there.
    if (!dialog.contains(document.activeElement)) {
      dialog.focus({ preventScroll: true });
    }
    return () => {
      const active = document.activeElement;
      if (
        previous?.isConnected &&
        (!active || active === document.body || dialog.contains(active))
      ) {
        previous.focus({ preventScroll: true });
      }
    };
  }, [open, mounted]);

  // Keep keyboard focus inside the topmost dialog: anything behind the modal
  // (or focus dropped to the page after a stacked overlay closes) is unreachable.
  useEffect(() => {
    if (!open || !mounted) return;
    const onFocusIn = (event: FocusEvent) => {
      if (!isTop()) return;
      const dialog = dialogRef.current;
      const target = event.target;
      if (!dialog || !(target instanceof Node) || dialog.contains(target)) return;
      dialog.focus({ preventScroll: true });
    };
    document.addEventListener("focusin", onFocusIn);
    return () => document.removeEventListener("focusin", onFocusIn);
  }, [open, mounted, isTop]);

  const trapTab = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Tab" || event.nativeEvent.isComposing) return;
    const dialog = dialogRef.current;
    const target = event.target;
    if (!dialog || !(target instanceof HTMLElement)) return;
    // A nested dialog owns the keystroke; this one must not steal its focus.
    if (target.closest('[role="dialog"]') !== dialog) return;
    const items = focusableElements(dialog);
    if (items.length === 0) {
      event.preventDefault();
      dialog.focus({ preventScroll: true });
      return;
    }
    const first = items[0];
    const last = items[items.length - 1];
    const active = document.activeElement;
    if (event.shiftKey) {
      if (active === dialog || active === first || !dialog.contains(active)) {
        event.preventDefault();
        last.focus();
      }
    } else if (active === last || !dialog.contains(active)) {
      event.preventDefault();
      first.focus();
    }
  };

  if (!mounted) return null;
  const closing = state === "closing";
  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center p-6">
      <div
        className={cx(
          "glass-scrim absolute inset-0",
          closing ? "animate-backdrop-out" : "animate-backdrop-in",
        )}
        onClick={closing ? undefined : onClose}
      />
      <div
        ref={dialogRef}
        tabIndex={-1}
        onKeyDown={trapTab}
        className={cx(
          "relative flex max-h-[82vh] w-full flex-col overflow-hidden rounded-[18px] border border-line bg-surface shadow-[var(--shadow-float)] outline-none",
          closing ? "animate-modal-out pointer-events-none" : "animate-modal-in",
        )}
        style={{ maxWidth: width }}
        role="dialog"
        aria-modal="true"
      >
        {title ? (
          <div className="flex h-[52px] shrink-0 items-center justify-between border-b border-line px-5">
            <div className="text-[14px] font-semibold tracking-[-0.01em] text-ink">{title}</div>
            <IconButton icon="close" label={t("common.close")} onClick={onClose} />
          </div>
        ) : null}
        <div className="min-h-0 flex-1 overflow-auto p-5">{children}</div>
        {footer ? (
          <div className="flex shrink-0 items-center justify-end gap-2 border-t border-line bg-well/45 px-5 py-3.5">
            {footer}
          </div>
        ) : null}
      </div>
    </div>
  );
}


// Overlay layers: Escape may only reach the topmost overlay, otherwise one
// press closes a whole stack of them (command palette over a modal, a select
// over a dialog, ...). Layers register while they are open and pop on unmount.
const overlayStack: string[] = [];
let overlaySeq = 0;

function useOverlayLayer(active: boolean): () => boolean {
  const idRef = useRef("");
  if (!idRef.current) idRef.current = `overlay-${(overlaySeq += 1)}`;
  useLayoutEffect(() => {
    if (!active) return;
    const id = idRef.current;
    overlayStack.push(id);
    return () => {
      const index = overlayStack.lastIndexOf(id);
      if (index !== -1) overlayStack.splice(index, 1);
    };
  }, [active]);
  return useCallback(
    () => overlayStack[overlayStack.length - 1] === idRef.current,
    [],
  );
}

export function useOverlayEscape(
  active: boolean,
  onClose: () => void,
  options?: { preventDefault?: boolean },
): () => boolean {
  const isTop = useOverlayLayer(active);
  const preventDefault = options?.preventDefault ?? false;
  useEffect(() => {
    if (!active) return;
    const handler = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented) return;
      // An IME candidate window uses Escape to cancel the composition; that
      // keystroke must not bubble up as a dismiss gesture.
      if (event.isComposing || event.keyCode === 229) return;
      if (!isTop()) return;
      if (preventDefault) event.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [active, isTop, onClose, preventDefault]);
  return isTop;
}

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

export function Spinner({ size = 14 }: { size?: number }) {
  return (
    <span
      className="working-orbit inline-block shrink-0 rounded-full border-[1.6px] border-current border-r-transparent"
      style={{ width: size, height: size }}
    />
  );
}

export function CopyButton({
  text,
  label,
  size = "iconSm",
  className,
}: {
  text: string;
  label?: string;
  size?: ButtonSize;
  className?: string;
}) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const resolvedLabel = label ?? t("common.copy");
  const iconPx = buttonIconSize(size);
  const hasLabel = size === "xs" || size === "sm" || size === "md";
  return (
    <Button
      variant="ghost"
      size={size}
      title={resolvedLabel}
      aria-label={resolvedLabel}
      className={cx(copied && "text-good hover:text-good", className)}
      onClick={async () => {
        if (await copyText(text)) {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1400);
        }
      }}
    >
      {copied ? (
        <span key="check" className="inline-flex animate-pop-in">
          <Icon name="check" size={iconPx} />
        </span>
      ) : (
        <Icon name="copy" size={iconPx} />
      )}
      {hasLabel ? (copied ? t("common.copied") : resolvedLabel) : null}
    </Button>
  );
}

export function Metric({
  label,
  value,
  unit,
  className,
}: {
  label: ReactNode;
  value: ReactNode;
  unit?: ReactNode;
  className?: string;
}) {
  const dim = value === "—" || value === null || value === undefined;
  return (
    <div className={cx("flex h-full min-w-0 flex-col items-start", className)}>
      <div className="w-full truncate text-[12px] font-medium text-ink3">{label}</div>
      <div className="mt-auto flex max-w-full items-baseline gap-1.5">
        <span
          className={cx(
            "num truncate text-[28px] leading-none font-bold tracking-[-0.5px]",
            dim ? "text-ink3/60" : "text-ink",
          )}
        >
          {value}
        </span>
        {unit ? (
          <span className="shrink-0 text-[12px] font-medium text-ink3">{unit}</span>
        ) : null}
      </div>
    </div>
  );
}

import appIcon from "../assets/app-icon.png";
import splashLogo from "../assets/engine-splash.png";
import omlxLogo from "../assets/engine-omlx.png";
import mtplxLogo from "../assets/engine-mtplx.png";
import mlxserveLogo from "../assets/engine-mlxserve.png";

export function AppMark({
  size = 44,
  className,
}: {
  size?: number;
  className?: string;
}) {
  return (
    <span
      className={cx("inline-flex shrink-0 select-none items-center justify-center", className)}
      style={{ width: size, height: size }}
    >
      <img
        src={appIcon}
        alt="MINA"
        draggable={false}
        className="h-full w-full scale-[1.2] object-contain"
      />
    </span>
  );
}

const engineLogos: Record<string, string> = {
  splash: splashLogo,
  omlx: omlxLogo,
  mtplx: mtplxLogo,
  "mlx-serve": mlxserveLogo,
};

const engineAccents: Record<string, string> = {
  splash: "var(--engine-splash)",
  omlx: "var(--engine-omlx)",
  mtplx: "var(--engine-mtplx)",
  "mlx-serve": "var(--engine-mlx-serve)",
};

export function engineColor(id: string, provided?: string | null): string {
  return provided || engineAccents[id] || "var(--ink3)";
}

export function EngineMark({
  engine,
  accent,
  size = 32,
  className,
}: {
  engine: string;
  accent?: string | null;
  size?: number;
  className?: string;
}) {
  const color = engineColor(engine, accent);
  if (engine.startsWith("provider:")) {
    return (
      <span
        className={cx(
          "inline-flex shrink-0 select-none items-center justify-center rounded-[9px] font-semibold text-white",
          className,
        )}
        style={{
          width: size,
          height: size,
          fontSize: size * 0.46,
          background: `linear-gradient(145deg, ${color}, color-mix(in oklab, ${color} 72%, black))`,
        }}
        title={engine}
      >
        ✦
      </span>
    );
  }
  if (engineLogos[engine]) {
    return (
      <img
        src={engineLogos[engine]}
        alt={engine}
        title={engine}
        draggable={false}
        className={cx("shrink-0 select-none object-contain", className)}
        style={{ width: size, height: size }}
      />
    );
  }
  const letter = engine === "mlx-serve" ? "M" : engine.slice(0, 1).toUpperCase();
  return (
    <span
      className={cx(
        "inline-flex shrink-0 items-center justify-center rounded-[9px] font-semibold text-white",
        className,
      )}
      style={{
        width: size,
        height: size,
        fontSize: size * 0.42,
        background: `linear-gradient(145deg, ${color}, color-mix(in oklab, ${color} 72%, black))`,
      }}
      title={engine}
    >
      {letter}
    </span>
  );
}

export function Progress({
  value,
  tone = "accent",
  animated,
  className,
}: {
  value: number;
  tone?: "accent" | "good";
  animated?: boolean;
  className?: string;
}) {
  const pct = Math.min(100, Math.max(0, value * 100));
  const sheen = animated ?? (value > 0 && value < 1);
  return (
    <div className={cx("h-1.5 w-full overflow-hidden rounded-full bg-well shadow-[var(--shadow-inset)]", className)}>
      <div
        className={cx(
          "relative h-full overflow-hidden rounded-full transition-[width] duration-300 ease-[var(--ease-spring)]",
          tone === "good" ? "bg-good" : "bg-accent-fill",
        )}
        style={{ width: `${pct}%` }}
      >
        {sheen ? (
          <span
            aria-hidden="true"
            className="animate-progress-sheen pointer-events-none absolute inset-y-0 left-0 w-1/2 bg-gradient-to-r from-transparent via-white/35 to-transparent"
          />
        ) : null}
      </div>
    </div>
  );
}

export function Empty({
  icon = "spark",
  title,
  detail,
  action,
  className,
}: {
  icon?: IconName;
  title: ReactNode;
  detail?: ReactNode;
  action?: ReactNode;
  className?: string;
}) {
  return (
    <div className={cx("flex flex-col items-center justify-center px-6 py-16 text-center", className)}>
      <div className="mb-3 flex h-10 w-10 items-center justify-center text-ink3">
        <Icon name={icon} size={24} />
      </div>
      <div className="text-[14px] font-semibold text-ink">{title}</div>
      {detail ? <div className="mt-1.5 max-w-[380px] text-[12.5px] leading-5 text-ink3">{detail}</div> : null}
      {action ? <div className="mt-4">{action}</div> : null}
    </div>
  );
}

export function Tag({ children, className }: { children: ReactNode; className?: string }) {
  return (
    <span
      className={cx(
        "inline-flex h-[20px] items-center rounded-[5px] bg-well px-1.5 font-mono text-[11px] text-ink2",
        className,
      )}
    >
      {children}
    </span>
  );
}

// 只有 asset 协议范围外的附件才需要 data URL；缓存这份兜底，别缓存正常加载的图。
const imageCache = new Map<string, string>();

// 图片优先走 asset 协议：WebKit 直接读盘、自己解码和缓存，不经过 IPC。
// 之前每张图都在主线程读文件 + base64（画廊 55 张 ≈ 130 MB 字符串），
// 切页时整段同步 IPC 把主线程堵死。协议拒绝（用户从支持目录外选的附件）
// 或文件读取失败时才回落到异步的 data URL 命令。
export function LocalImage({
  path,
  alt,
  className,
}: {
  path: string;
  alt?: string;
  className?: string;
}) {
  const { t } = useTranslation();
  const [fallback, setFallback] = useState<{ path: string; url: string } | null>(() => {
    const cached = imageCache.get(path);
    return cached ? { path, url: cached } : null;
  });
  const [assetFailed, setAssetFailed] = useState(false);
  const [failed, setFailed] = useState(false);
  const cached = fallback?.path === path ? fallback.url : null;

  useEffect(() => {
    setFallback((current) => {
      if (current?.path === path) return current;
      const data = imageCache.get(path);
      return data ? { path, url: data } : null;
    });
    setAssetFailed(false);
    setFailed(false);
  }, [path]);

  // asset 协议拒绝（scope 外的用户附件）时才发一次 IPC，别在 onError 里重复发。
  useEffect(() => {
    if (!assetFailed) return;
    let cancelled = false;
    api
      .imageDataUrl(path)
      .then((data) => {
        if (cancelled) return;
        imageCache.set(path, data);
        setFallback({ path, url: data });
      })
      .catch(() => {
        if (!cancelled) setFailed(true);
      });
    return () => {
      cancelled = true;
    };
  }, [assetFailed, path]);

  if (failed) {
    return (
      <div
        className={cx(
          "flex items-center justify-center bg-well text-ink3",
          className ?? "h-24 w-24 rounded-lg",
        )}
      >
        <Icon name="image" size={18} />
      </div>
    );
  }
  if (assetFailed && !cached) {
    return (
      <div
        className={cx(
          "animate-pulse bg-well",
          className ?? "h-24 w-24 rounded-lg",
        )}
      />
    );
  }
  return (
    <img
      src={cached ?? convertFileSrc(path)}
      alt={alt ?? t("common.attachment")}
      className={className}
      loading="lazy"
      decoding="async"
      draggable={false}
      onError={() => {
        if (cached) setFailed(true);
        else setAssetFailed(true);
      }}
    />
  );
}

export function Checkbox({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label?: ReactNode;
}) {
  const id = useId();
  return (
    <label htmlFor={id} className="flex cursor-pointer items-center gap-2 text-[12.5px] text-ink2">
      <span
        className={cx(
          "flex h-[17px] w-[17px] items-center justify-center rounded-[5px] border transition-[background-color,border-color,transform] duration-150 tactile",
          checked
            ? "border-transparent bg-accent-fill text-on-accent-fill shadow-[0_1px_2px_rgba(0,0,0,0.12)]"
            : "border-line-strong bg-surface text-transparent shadow-[var(--shadow-inset)]",
        )}
      >
        {checked ? (
          <span key="check" className="inline-flex animate-pop-in">
            <Icon name="check" size={11} strokeWidth={2.5} />
          </span>
        ) : null}
      </span>
      <input
        id={id}
        type="checkbox"
        className="hidden"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      {label}
    </label>
  );
}

export function useClickOutside<T extends HTMLElement>(onClose: () => void) {
  const ref = useRef<T | null>(null);
  useEffect(() => {
    const handler = (event: MouseEvent) => {
      if (ref.current && !ref.current.contains(event.target as Node)) onClose();
    };
    document.addEventListener("mousedown", handler);
    return () => document.removeEventListener("mousedown", handler);
  }, [onClose]);
  return ref;
}
