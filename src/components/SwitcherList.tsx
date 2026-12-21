// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import type { ReactNode } from "react";

import { cx } from "../lib/format";
import { Icon } from "./Icon";

/// 分组切换列表本体：分组头（图标 + 名称 + 徽章）+ 行（名称 + 右侧元信息 +
/// 选中对勾）。对话页模型下拉列表使用这份样式。
export interface SwitcherRow {
  key: string;
  label: ReactNode;
  icon?: ReactNode;
  meta?: ReactNode;
  note?: ReactNode;
  actions?: ReactNode;
  selected?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

export interface SwitcherGroup {
  key: string;
  icon?: ReactNode;
  name?: string;
  badge?: ReactNode;
  rows: SwitcherRow[];
}

export function SwitcherList({
  label,
  groups,
  empty,
  listClassName = "max-h-[320px] overflow-y-auto",
}: {
  label?: ReactNode;
  groups: SwitcherGroup[];
  empty?: ReactNode;
  listClassName?: string;
}) {
  // 空分组（无行）不渲染组头与分隔线。
  const visibleGroups = groups.filter((group) => group.rows.length > 0);
  return (
    <div className="flex min-h-0 flex-col">
      {label ? (
        <div className="px-2 pb-1 pt-0.5 text-[10.5px] font-medium tracking-[0.04em] text-ink3">
          {label}
        </div>
      ) : null}
      <div
        className={listClassName}
        role="listbox"
        aria-label={typeof label === "string" ? label : undefined}
      >
        {visibleGroups.length === 0 ? (
          empty ?? null
        ) : (
          visibleGroups.map((group, index) => {
            const selectedIdx = group.rows.findIndex((row) => row.selected);
            return (
              <div
                key={group.key}
                className={cx(
                  "pb-0.5",
                  index > 0 && "mt-0.5 border-t border-line/70 pt-0.5",
                )}
              >
                {group.icon || group.name || group.badge ? (
                  <div className="flex items-center gap-1.5 px-2 pb-1 pt-1.5 text-[10.5px] font-medium text-ink3">
                    {group.icon}
                    {group.name ? (
                      <span className="truncate">{group.name}</span>
                    ) : null}
                    {group.badge ? (
                      <span className="ml-auto shrink-0 rounded-[5px] bg-well px-1.5 py-px text-[9.5px]">
                        {group.badge}
                      </span>
                    ) : null}
                  </div>
                ) : null}
                {group.rows.map((row, rowIndex) => (
                  <div
                    key={row.key}
                    className={cx(
                      "group/row flex items-center gap-2 rounded-[8px] px-2 py-1.5 text-[12px] transition-colors duration-150",
                      row.selected
                        ? "bg-accent-soft text-accent"
                        : "text-ink2 hover:bg-well/70 hover:text-ink",
                    )}
                  >
                    <button
                      type="button"
                      role="option"
                      aria-checked={Boolean(row.selected)}
                      tabIndex={
                        rowIndex === (selectedIdx === -1 ? 0 : selectedIdx)
                          ? 0
                          : -1
                      }
                      data-switcher-row=""
                      disabled={row.disabled}
                      onClick={row.onSelect}
                      className="flex min-w-0 flex-1 items-center gap-2 text-left"
                    >
                      {row.icon}
                      <span className="min-w-0 flex-1 truncate">{row.label}</span>
                      {row.meta}
                    </button>
                    {row.note ??
                      (row.selected ? (
                        <Icon name="check" size={11} className="shrink-0" />
                      ) : null)}
                    {row.actions}
                  </div>
                ))}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}