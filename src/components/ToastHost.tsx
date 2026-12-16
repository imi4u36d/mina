// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { copyText, cx } from "../lib/format";
import { useApp, type Toast } from "../store";
import { Icon } from "./Icon";

const TONE_COLOR: Record<Toast["kind"], string> = {
  success: "var(--good)",
  error: "var(--bad)",
  warning: "var(--warn)",
  info: "var(--info)",
};

function ToastGlyph({ kind }: { kind: Toast["kind"] }) {
  const color = TONE_COLOR[kind];

  return (
    <svg
      width={16}
      height={16}
      viewBox="0 0 16 16"
      fill="none"
      aria-hidden="true"
      className="shrink-0"
    >
      {kind === "success" ? (
        <>
          <circle cx="8" cy="8" r="7" fill={color} />
          <path
            d="M4.9 8.2L7 10.25L11.2 5.9"
            stroke="var(--toast-glyph-fg)"
            strokeWidth="1.65"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </>
      ) : kind === "error" ? (
        <>
          <circle cx="8" cy="8" r="7" fill={color} />
          <path
            d="M5.65 5.65L10.35 10.35M10.35 5.65L5.65 10.35"
            stroke="var(--toast-glyph-fg)"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </>
      ) : kind === "warning" ? (
        <>
          <path
            d="M7.06 2.38C7.48 1.65 8.52 1.65 8.94 2.38L14.37 11.79C14.79 12.52 14.27 13.42 13.43 13.42H2.57C1.73 13.42 1.21 12.52 1.63 11.79L7.06 2.38Z"
            fill={color}
          />
          <path
            d="M8 5.6V8.65"
            stroke="var(--toast-glyph-fg)"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
          <circle cx="8" cy="10.95" r="0.88" fill="var(--toast-glyph-fg)" />
        </>
      ) : (
        <>
          <circle cx="8" cy="8" r="7" fill={color} />
          <circle cx="8" cy="4.95" r="0.9" fill="var(--toast-glyph-fg)" />
          <path
            d="M8 7.35V11.25"
            stroke="var(--toast-glyph-fg)"
            strokeWidth="1.6"
            strokeLinecap="round"
          />
        </>
      )}
    </svg>
  );
}

function ToastItem({
  toast,
  rank,
  hovered,
  onDismiss,
}: {
  toast: Toast;
  rank: number;
  hovered: boolean;
  onDismiss: (id: string) => void;
}) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);
  const copyTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
    };
  }, []);

  const isCard =
    toast.kind === "error" ||
    toast.kind === "warning" ||
    toast.message.length > 36 ||
    toast.message.includes("\n");

  const stackScale = hovered || rank <= 0 ? 1 : rank === 1 ? 0.96 : 0.92;
  const stackOpacity = hovered || rank <= 0 ? 1 : rank === 1 ? 0.88 : 0.72;

  const handleCopy = () => {
    void copyText(toast.message).then((ok) => {
      if (!ok) return;
      setCopied(true);
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
      }
      copyTimerRef.current = window.setTimeout(() => {
        copyTimerRef.current = null;
        setCopied(false);
      }, 1500);
    });
  };

  return (
    <div
      className="pb-2 last:pb-0 origin-top transition-[transform,opacity] duration-[240ms] ease-[var(--ease-spring)]"
      style={{
        transform: `scale(${stackScale})`,
        opacity: stackOpacity,
      }}
    >
      {isCard ? (
        <div
          role={toast.kind === "error" || toast.kind === "warning" ? "alert" : "status"}
          aria-live={toast.kind === "error" ? "assertive" : "polite"}
          className={cx(
            "toast-surface pointer-events-auto flex w-fit min-w-[260px] max-w-[min(440px,calc(100vw-32px))] items-start gap-2.5 rounded-[14px] pl-3.5 pr-2.5 py-2.5 text-[12.5px] leading-[1.48] text-ink",
            toast.leaving ? "animate-toast-out pointer-events-none" : "animate-toast-in",
          )}
        >
          <span className="mt-[2px] shrink-0">
            <ToastGlyph kind={toast.kind} />
          </span>
          <div className="selectable min-w-0 flex-1 break-words max-h-[120px] overflow-y-auto pr-0.5 text-ink">
            {toast.message}
          </div>
          {toast.count > 1 ? (
            <span
              key={toast.count}
              className="animate-toast-bump num mt-[1px] shrink-0 rounded-full bg-well px-1.5 py-0.5 text-[10.5px] font-semibold leading-none text-ink2"
            >
              ×{toast.count}
            </span>
          ) : null}
          <div className="-mt-0.5 flex shrink-0 items-center gap-0.5">
            {toast.kind === "error" ? (
              <button
                type="button"
                onClick={handleCopy}
                aria-label={t("common.copyErrorDetails")}
                title={copied ? t("common.copied") : t("common.copyDetails")}
                className={cx(
                  "flex h-6 w-6 items-center justify-center rounded-full transition-colors hover:bg-well tactile",
                  copied ? "text-good" : "text-ink3/75 hover:text-ink",
                )}
              >
                <Icon name={copied ? "check" : "copy"} size={12} />
              </button>
            ) : null}
            <button
              type="button"
              onClick={() => onDismiss(toast.id)}
              aria-label={t("common.dismissNotification")}
              title={t("common.close")}
              className="flex h-6 w-6 items-center justify-center rounded-full text-ink3/75 transition-colors hover:bg-well hover:text-ink tactile"
            >
              <Icon name="close" size={12} />
            </button>
          </div>
        </div>
      ) : (
        <div
          role="status"
          aria-live="polite"
          title={t("common.clickToDismiss")}
          onClick={() => onDismiss(toast.id)}
          className={cx(
            "toast-surface pointer-events-auto inline-flex min-h-[34px] max-w-[min(460px,calc(100vw-32px))] cursor-pointer select-none items-center gap-2 rounded-full pl-2.5 pr-3.5 py-1.5 text-[12.5px] font-medium leading-[1.35] tracking-[-0.01em] text-ink",
            toast.leaving ? "animate-toast-out pointer-events-none" : "animate-toast-in",
          )}
        >
          <ToastGlyph kind={toast.kind} />
          <span className="truncate">{toast.message}</span>
          {toast.count > 1 ? (
            <span
              key={toast.count}
              className="animate-toast-bump num shrink-0 rounded-full bg-well px-1.5 py-0.5 text-[10.5px] font-semibold leading-none text-ink2"
            >
              ×{toast.count}
            </span>
          ) : null}
        </div>
      )}
    </div>
  );
}

export function ToastHost() {
  const { t } = useTranslation();
  const toasts = useApp((state) => state.toasts);
  const dismiss = useApp((state) => state.dismissToast);
  const pauseToasts = useApp((state) => state.pauseToasts);
  const resumeToasts = useApp((state) => state.resumeToasts);

  const [hovered, setHovered] = useState(false);
  const leaveTimerRef = useRef<number | null>(null);

  useEffect(() => {
    if (toasts.length === 0) {
      if (leaveTimerRef.current !== null) {
        window.clearTimeout(leaveTimerRef.current);
        leaveTimerRef.current = null;
      }
      setHovered(false);
    }
  }, [toasts.length]);

  useEffect(() => {
    return () => {
      if (leaveTimerRef.current !== null) {
        window.clearTimeout(leaveTimerRef.current);
      }
    };
  }, []);

  if (!toasts.length) return null;

  const handlePointerEnter = () => {
    if (leaveTimerRef.current !== null) {
      window.clearTimeout(leaveTimerRef.current);
      leaveTimerRef.current = null;
    }
    setHovered(true);
    pauseToasts();
  };

  const handlePointerLeave = () => {
    if (leaveTimerRef.current !== null) {
      window.clearTimeout(leaveTimerRef.current);
    }
    leaveTimerRef.current = window.setTimeout(() => {
      leaveTimerRef.current = null;
      setHovered(false);
      resumeToasts();
    }, 100);
  };

  let activeRank = 0;

  return (
    <div
      className="pointer-events-none fixed left-0 right-0 top-[62px] z-[90] flex justify-center px-4"
    >
      <div
        role="region"
        aria-label={t("common.notifications")}
        onMouseEnter={handlePointerEnter}
        onMouseLeave={handlePointerLeave}
        className="flex max-w-full flex-col items-center"
      >
        {toasts.map((toast) => {
          const rank = toast.leaving ? 0 : activeRank++;
          return (
            <ToastItem
              key={toast.id}
              toast={toast}
              rank={rank}
              hovered={hovered}
              onDismiss={dismiss}
            />
          );
        })}
      </div>
    </div>
  );
}
