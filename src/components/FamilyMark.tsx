// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import type { ReactNode } from "react";

import brandQwen from "../assets/brand-qwen.png";
import { resolveFamily, type ModelFamilyId } from "../lib/modelFamily";
import { cx } from "./ui";

/// 品牌字形是 alpha 遮罩，用家族色染色；没有品牌图的家族用下面的线性图标。
const brandArt: Partial<Record<ModelFamilyId, string>> = {
  qwen: brandQwen,
};

const glyphs: Partial<Record<ModelFamilyId, ReactNode>> = {
  mimo: (
    <g fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round">
      <path d="M12 5a3 3 0 1 0-5.997.125 4 4 0 0 0-2.526 5.77 4 4 0 0 0 .556 6.588A4 4 0 1 0 12 18Z" />
      <path d="M12 5a3 3 0 1 1 5.997.125 4 4 0 0 1 2.526 5.77 4 4 0 0 1-.556 6.588A4 4 0 1 1 12 18Z" />
      <path d="M15 13a4.5 4.5 0 0 1-3-4 4.5 4.5 0 0 1-3 4" />
    </g>
  ),
  deepseek: (
    <g fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round">
      <path d="M3.3 7.4c1.9-1.9 3.8-1.9 5.7 0s3.8 1.9 5.7 0 3.8-1.9 5.7 0" />
      <path d="M3.3 12.1c1.9-1.9 3.8-1.9 5.7 0s3.8 1.9 5.7 0 3.8-1.9 5.7 0" />
      <path d="M3.3 16.8c1.9-1.9 3.8-1.9 5.7 0s3.8 1.9 5.7 0 3.8-1.9 5.7 0" />
    </g>
  ),
  llama: (
    <g fill="currentColor">
      <ellipse cx="9.7" cy="6.6" rx="1.5" ry="4.3" transform="rotate(-13 9.7 6.6)" />
      <ellipse cx="13.9" cy="6.6" rx="1.5" ry="4.3" transform="rotate(13 13.9 6.6)" />
      <circle cx="11.8" cy="14" r="5.4" />
      <circle cx="17.1" cy="17.4" r="1.5" />
    </g>
  ),
  mistral: (
    <g fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round">
      <path d="M3.2 8.2h9.9a2.2 2.2 0 1 0-2.2-2.2" />
      <path d="M3.2 12.2h13.2a2.3 2.3 0 1 1-2.3 2.3" />
      <path d="M3.2 16.2h6.4a2.2 2.2 0 1 1-2.2 2.2" />
    </g>
  ),
  gemma: <path fill="currentColor" d="M12 2.5 21.5 12 12 21.5 2.5 12 12 2.5Z" />,
  phi: (
    <g fill="currentColor">
      <circle cx="8" cy="8" r="3.6" />
      <circle cx="16" cy="8" r="3.6" />
      <circle cx="8" cy="16" r="3.6" />
      <circle cx="16" cy="16" r="3.6" />
    </g>
  ),
  gpt: (
    <path
      fill="currentColor"
      fillRule="evenodd"
      clipRule="evenodd"
      d="M12 2.6 20.6 7.6v9L12 21.4 3.4 16.6v-9L12 2.6Zm0 4.3L7 9.5v5L12 17.5l5-2.9v-5L12 6.9Z"
    />
  ),
  nemotron: (
    <g fill="currentColor">
      <path
        fillRule="evenodd"
        clipRule="evenodd"
        d="M7.4 4.5h9.2c1.6 0 2.9 1.3 2.9 2.9v9.2c0 1.6-1.3 2.9-2.9 2.9H7.4a2.9 2.9 0 0 1-2.9-2.9V7.4c0-1.6 1.3-2.9 2.9-2.9Zm2.2 5.1c-.5 0-.9.4-.9.9v3.4c0 .5.4.9.9.9h4.8c.5 0 .9-.4.9-.9v-3.4c0-.5-.4-.9-.9-.9H9.6Z"
      />
      <path d="M9.2 2.2h1.1v2.1H9.2zM13.7 2.2h1.1v2.1h-1.1zM9.2 19.7h1.1v2.1H9.2zM13.7 19.7h1.1v2.1h-1.1zM2.2 9.2h2.1v1.1H2.2zM2.2 13.7h2.1v1.1H2.2zM19.7 9.2h2.1v1.1h-2.1zM19.7 13.7h2.1v1.1h-2.1z" />
    </g>
  ),
  granite: (
    <g fill="currentColor">
      <path d="M12 2.6 20.9 7.3 12 12 3.1 7.3 12 2.6Z" />
      <path d="M3.1 10.7 12 15.4l8.9-4.7v2.1L12 17.5l-8.9-4.7v-2.1Z" />
      <path d="M3.1 15.1 12 19.8l8.9-4.7v1.2c0 .3-.2.6-.5.8L12 21.6l-8.4-4.5a.9.9 0 0 1-.5-.8v-1.2Z" />
    </g>
  ),
  glm: (
    <path
      fill="currentColor"
      d="M12 2.2c.55 5.3 3.9 8.65 9.2 9.2-5.3.55-8.65 3.9-9.2 9.2-.55-5.3-3.9-8.65-9.2-9.2 5.3-.55 8.65-3.9 9.2-9.2Z"
    />
  ),
  kimi: (
    <g fill="currentColor">
      <path d="M20.4 14.6A8.9 8.9 0 0 1 9.4 3.6a8.9 8.9 0 1 0 11 11Z" />
      <path d="M17.9 4.1c.13 1.05.78 1.7 1.83 1.83-1.05.13-1.7.78-1.83 1.83-.13-1.05-.78-1.7-1.83-1.83 1.05-.13 1.7-.78 1.83-1.83Z" />
    </g>
  ),
  flux: (
    <g fill="currentColor">
      <path d="m14.6 2.9 6.5 6.5-8.2 8.2-6.5-6.5 8.2-8.2Z" />
      <path d="m5.9 12.5 5.6 5.6-2.1 2.1a3.6 3.6 0 0 1-5.1 0l-.5-.5a3.6 3.6 0 0 1 0-5.1l2.1-2.1Z" />
    </g>
  ),
  liquid: (
    <path
      fill="currentColor"
      d="M12 2.4c3.5 4.5 6.6 7.9 6.6 11.5a6.6 6.6 0 1 1-13.2 0C5.4 10.3 8.5 6.9 12 2.4Z"
    />
  ),
  minimax: (
    <g>
      <circle cx="12" cy="12" r="8.8" fill="none" stroke="currentColor" strokeWidth="1.7" />
      <g fill="currentColor">
        <rect x="7" y="9.4" width="1.7" height="5.2" rx=".85" />
        <rect x="9.9" y="7" width="1.7" height="10" rx=".85" />
        <rect x="12.8" y="8.6" width="1.7" height="6.8" rx=".85" />
        <rect x="15.7" y="10.2" width="1.7" height="3.6" rx=".85" />
      </g>
    </g>
  ),
  other: (
    <g fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinejoin="round">
      <path d="m12 2.8 8 4.5v9.4l-8 4.5-8-4.5V7.3l8-4.5Z" />
      <path d="m4.3 7.4 7.7 4.4 7.7-4.4M12 11.8v9.2" />
    </g>
  ),
};

export function FamilyMark({
  id,
  hint,
  tags,
  size = 30,
  className,
  bare = false,
}: {
  id: string;
  hint?: string | null;
  tags?: readonly string[] | null;
  size?: number;
  className?: string;
  bare?: boolean;
}) {
  const family = resolveFamily(id, hint, tags);
  const color = `var(${family.colorVar})`;
  const brand = brandArt[family.id];
  return (
    <span
      className={cx(
        "inline-flex shrink-0 select-none items-center justify-center",
        className,
      )}
      title={family.name}
      role="img"
      aria-label={family.name}
      style={{
        width: size,
        height: size,
        borderRadius: Math.round(size * 0.3),
        color,
        ...(bare
          ? {}
          : {
              border: `1px solid color-mix(in oklab, ${color} 16%, transparent)`,
              background: `color-mix(in oklab, ${color} 11%, var(--well))`,
            }),
      }}
    >
      {brand ? (
        <span
          aria-hidden="true"
          style={{
            display: "inline-block",
            width: size * 0.56,
            height: size * 0.56,
            backgroundColor: "currentColor",
            WebkitMaskImage: `url(${brand})`,
            maskImage: `url(${brand})`,
            WebkitMaskSize: "contain",
            maskSize: "contain",
            WebkitMaskRepeat: "no-repeat",
            maskRepeat: "no-repeat",
            WebkitMaskPosition: "center",
            maskPosition: "center",
          }}
        />
      ) : (
        <svg
          aria-hidden="true"
          width={size * 0.56}
          height={size * 0.56}
          viewBox="0 0 24 24"
        >
          {glyphs[family.id]}
        </svg>
      )}
    </span>
  );
}
