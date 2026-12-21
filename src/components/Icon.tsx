// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import type { ReactNode, SVGProps } from "react";

export type IconName =
  | "overview"
  | "chat"
  | "models"
  | "engines"
  | "logs"
  | "settings"
  | "search"
  | "plus"
  | "close"
  | "chevronDown"
  | "chevronRight"
  | "chevronLeft"
  | "arrowUp"
  | "arrowDown"
  | "arrowLeft"
  | "play"
  | "speaker"
  | "stop"
  | "power"
  | "refresh"
  | "copy"
  | "check"
  | "warning"
  | "info"
  | "trash"
  | "pin"
  | "download"
  | "pause"
  | "folder"
  | "external"
  | "more"
  | "send"
  | "image"
  | "clock"
  | "bolt"
  | "shield"
  | "hand"
  | "tool"
  | "eye"
  | "link"
  | "spark"
  | "compose"
  | "film"
  | "chip"
  | "globe"
  | "terminal"
  | "book"
  | "sliders"
  | "restore"
  | "thermometer"
  | "transfer"
  | "pulse"
  | "circleDashed"
  | "dots"
  | "filter"
  | "slash"
  | "heart"
  | "persona";

interface IconProps extends Omit<SVGProps<SVGSVGElement>, "name"> {
  name: IconName;
  size?: number;
  strokeWidth?: number;
}

const paths: Record<IconName, ReactNode> = {
  overview: (
    <>
      <rect x="3.5" y="3.5" width="6.5" height="6.5" rx="1.6" />
      <rect x="14" y="3.5" width="6.5" height="6.5" rx="1.6" />
      <rect x="3.5" y="14" width="6.5" height="6.5" rx="1.6" />
      <rect x="14" y="14" width="6.5" height="6.5" rx="1.6" />
    </>
  ),
  chat: (
    <path d="M20 12.2c0 3.6-3.6 6.5-8 6.5-1 0-2-.15-2.9-.42L4.5 20l1.2-3.5A6.2 6.2 0 0 1 4 12.2C4 8.6 7.6 5.7 12 5.7s8 2.9 8 6.5Z" />
  ),
  models: (
    <>
      <path d="m12 3 8 4.5v9L12 21l-8-4.5v-9L12 3Z" />
      <path d="m4.4 7.7 7.6 4.4 7.6-4.4M12 12.1V21" />
    </>
  ),
  engines: (
    <>
      <rect x="6" y="6" width="12" height="12" rx="2.2" />
      <path d="M9.5 9.5h5v5h-5zM9 2.8v3.2M15 2.8v3.2M9 18v3.2M15 18v3.2M2.8 9h3.2M2.8 15h3.2M18 9h3.2M18 15h3.2" />
    </>
  ),
  logs: (
    <>
      <path d="M8 6.5h12M8 12h12M8 17.5h12" />
      <circle cx="4" cy="6.5" r="0.9" fill="currentColor" stroke="none" />
      <circle cx="4" cy="12" r="0.9" fill="currentColor" stroke="none" />
      <circle cx="4" cy="17.5" r="0.9" fill="currentColor" stroke="none" />
    </>
  ),
  settings: (
    <>
      <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
      <circle cx="12" cy="12" r="3" />
    </>
  ),
  search: (
    <>
      <circle cx="10.8" cy="10.8" r="6.2" />
      <path d="m15.4 15.4 4.1 4.1" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
  close: <path d="m6 6 12 12M18 6 6 18" />,
  chevronDown: <path d="m6 9.5 6 6 6-6" />,
  chevronRight: <path d="m9.5 6 6 6-6 6" />,
  chevronLeft: <path d="m14.5 6-6 6 6 6" />,
  arrowUp: <path d="M12 19V5m0 0-6 6m6-6 6 6" />,
  arrowDown: <path d="M12 5v14m0 0 6-6m-6 6-6-6" />,
  arrowLeft: <path d="M19 12H5m0 0 6-6m-6 6 6 6" />,
  play: <path d="M8 5.6v12.8c0 .7.8 1.1 1.4.7l10-6.4a.85.85 0 0 0 0-1.4l-10-6.4A.85.85 0 0 0 8 5.6Z" fill="currentColor" stroke="none" />,
  speaker: (
    <>
      <path d="M4 9.4h3.1l4.1-3.3a.7.7 0 0 1 1.1.55v10.7a.7.7 0 0 1-1.1.55L7.1 14.6H4a.7.7 0 0 1-.7-.7V10.1a.7.7 0 0 1 .7-.7Z" />
      <path d="M15.2 9.1a4 4 0 0 1 0 5.8M17.7 6.7a7.4 7.4 0 0 1 0 10.6" />
    </>
  ),
  stop: <rect x="7" y="7" width="10" height="10" rx="1.6" fill="currentColor" stroke="none" />,
  power: (
    <>
      <path d="M12 3.5v8" />
      <path d="M6.7 6.9a7.4 7.4 0 1 0 10.6 0" />
    </>
  ),
  refresh: (
    <>
      <path d="M20 11a8 8 0 0 0-14.4-4.4L4 8.6" />
      <path d="M4 4.6v4h4M4 13a8 8 0 0 0 14.4 4.4L20 15.4" />
      <path d="M20 19.4v-4h-4" />
    </>
  ),
  copy: (
    <>
      <rect x="8.5" y="8.5" width="11" height="11" rx="2" />
      <path d="M15.5 8.5v-2a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2" />
    </>
  ),
  check: <path d="m5 12.5 4.2 4.2L19 7" />,
  warning: (
    <>
      <path d="M12 4.2 21 19H3L12 4.2Z" />
      <path d="M12 9v4.6M12 16.7v.2" />
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="8.6" />
      <path d="M12 10.6v5.4M12 7.7v.2" />
    </>
  ),
  trash: (
    <>
      <path d="M4.5 7h15M9 7V4.8c0-.5.4-.8.9-.8h4.2c.5 0 .9.3.9.8V7M6.5 7l.8 12.1c0 .5.5.9 1 .9h7.4c.5 0 1-.4 1-.9L17.5 7" />
      <path d="M10 10.5v6M14 10.5v6" />
    </>
  ),
  pin: (
    <>
      <path d="M9.2 4h5.6l-.7 5 3.1 3.1H6.8L9.9 9l-.7-5Z" />
      <path d="M12 12.1V21" />
    </>
  ),
  download: <path d="M12 4v11m0 0 4.2-4.2M12 15l-4.2-4.2M5 19.5h14" />,
  pause: (
    <>
      <rect x="7" y="5.5" width="3.4" height="13" rx="1" fill="currentColor" stroke="none" />
      <rect x="13.6" y="5.5" width="3.4" height="13" rx="1" fill="currentColor" stroke="none" />
    </>
  ),
  folder: (
    <path d="M3.5 7.2c0-1 .8-1.7 1.8-1.7h4l1.8 2h7.6c1 0 1.8.8 1.8 1.8v8.2c0 1-.8 1.7-1.8 1.7H5.3c-1 0-1.8-.8-1.8-1.7V7.2Z" />
  ),
  external: (
    <>
      <path d="M14 4h6v6M20 4l-8.4 8.4" />
      <path d="M18 13.5v4.3c0 1-.8 1.7-1.8 1.7H5.8c-1 0-1.8-.8-1.8-1.7V7.3c0-1 .8-1.7 1.8-1.7h4.4" />
    </>
  ),
  more: (
    <>
      <circle cx="5.5" cy="12" r="1.2" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.2" fill="currentColor" stroke="none" />
      <circle cx="18.5" cy="12" r="1.2" fill="currentColor" stroke="none" />
    </>
  ),
  dots: (
    <>
      <circle cx="6" cy="12" r="1.05" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.05" fill="currentColor" stroke="none" />
      <circle cx="18" cy="12" r="1.05" fill="currentColor" stroke="none" />
    </>
  ),
  send: <path d="M12 19V5m0 0-6 6m6-6 6 6" />,
  image: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2.2" />
      <circle cx="8.6" cy="9.5" r="1.4" />
      <path d="m4.5 17 4.7-4.7 3.3 3.3 2.6-2.6 4.4 4.4" />
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="8.6" />
      <path d="M12 7.6V12l3.1 2" />
    </>
  ),
  bolt: <path d="M13.2 2.8 5 13.4h5.6L10 21.2l8.4-10.8h-5.8l.6-7.6Z" />,
  shield: (
    <path d="M12 3.2 19 6v5.3c0 4.2-2.9 7.6-7 9.5-4.1-1.9-7-5.3-7-9.5V6l7-2.8Z" />
  ),
  hand: (
    <>
      <path d="M18 11V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2" />
      <path d="M14 10V4a2 2 0 0 0-2-2a2 2 0 0 0-2 2v2" />
      <path d="M10 10.5V6a2 2 0 0 0-2-2a2 2 0 0 0-2 2v8" />
      <path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15" />
    </>
  ),
  tool: (
    <path d="M14.5 5.2a4 4 0 0 0-5 5L4 15.7 8.3 20l5.5-5.5a4 4 0 0 0 5-5l-2.4 2.4-2.6-.7-.7-2.6 2.4-2.4Z" />
  ),
  eye: (
    <>
      <path d="M2.8 12S6 6.4 12 6.4 21.2 12 21.2 12 18 17.6 12 17.6 2.8 12 2.8 12Z" />
      <circle cx="12" cy="12" r="2.7" />
    </>
  ),
  link: (
    <>
      <path d="M10 14a4 4 0 0 0 5.7 0l2.6-2.6a4 4 0 0 0-5.7-5.7l-1.2 1.2" />
      <path d="M14 10a4 4 0 0 0-5.7 0l-2.6 2.6a4 4 0 0 0 5.7 5.7l1.2-1.2" />
    </>
  ),
  spark: (
    <path d="M12 3.2c.4 4.4 2.4 6.4 6.8 6.8-4.4.4-6.4 2.4-6.8 6.8-.4-4.4-2.4-6.4-6.8-6.8 4.4-.4 6.4-2.4 6.8-6.8Z" fill="currentColor" stroke="none" />
  ),
  compose: (
    <>
      <path d="M12.5 5.5H6.6c-1 0-1.8.8-1.8 1.8v10c0 1 .8 1.8 1.8 1.8h10c1 0 1.8-.8 1.8-1.8v-5.9" />
      <path d="m10.2 13.8.6-2.6L17.2 5a1.7 1.7 0 0 1 2.4 2.4l-6.4 6.4-3 .9Z" />
    </>
  ),
  film: (
    <>
      <rect x="3.5" y="5.5" width="17" height="13" rx="2.2" />
      <path d="M8 5.5v13M16 5.5v13M3.5 10h4.5M3.5 14h4.5M16 10h4.5M16 14h4.5" />
    </>
  ),
  chip: (
    <>
      <rect x="6.5" y="6.5" width="11" height="11" rx="2" />
      <path d="M9.8 9.8h4.4v4.4H9.8z" />
    </>
  ),
  globe: (
    <>
      <circle cx="12" cy="12" r="8.6" />
      <path d="M3.6 12h16.8M12 3.4c2.2 2.4 3.3 5.3 3.3 8.6s-1.1 6.2-3.3 8.6c-2.2-2.4-3.3-5.3-3.3-8.6S9.8 5.8 12 3.4Z" />
    </>
  ),
  terminal: (
    <>
      <rect x="3.5" y="4.5" width="17" height="15" rx="2.2" />
      <path d="m7 9 3 3-3 3M12.5 15H17" />
    </>
  ),
  book: (
    <path d="M4.5 5.2c0-.9.7-1.6 1.6-1.6H19v15.8H6.3c-1 0-1.8.8-1.8 1.8V5.2Z M4.5 19.4c0-1 .8-1.8 1.8-1.8H19" />
  ),
  sliders: (
    <>
      <path d="M4 7h9M17 7h3M4 17h3M11 17h9" />
      <circle cx="15" cy="7" r="2" />
      <circle cx="9" cy="17" r="2" />
    </>
  ),
  restore: (
    <>
      <path d="M4 10a8 8 0 1 1 2 6.4" />
      <path d="M4 4.6V10h5.4" />
    </>
  ),
  thermometer: (
    <>
      <path d="M10.5 14.3V5.2a1.9 1.9 0 1 1 3.8 0v9.1a3.6 3.6 0 1 1-3.8 0Z" />
      <path d="M12.4 9.5v5.6" />
    </>
  ),
  transfer: (
    <path d="M4 8.2h13M17 8.2l-3.4-3.4M17 8.2l-3.4 3.4M20 15.8H7M7 15.8l3.4-3.4M7 15.8l3.4 3.4" />
  ),
  pulse: <path d="M2.6 12h4.1l2.1-5.2 3.5 10.4 2.3-5.2h6.8" />,
  circleDashed: <circle cx="12" cy="12" r="8.2" strokeDasharray="3 3.2" />,
  filter: <path d="M4 6.5h16M7 12h10M10 17.5h4" />,
  slash: (
    <>
      <rect x="4" y="4.5" width="16" height="15" rx="3.5" />
      <path d="M14.2 8.5 9.8 15.5" />
    </>
  ),
  heart: (
    <path d="M12 20.2s-7.2-4.6-8.6-9.2C2.4 7.7 4.5 4.8 7.6 4.8c1.9 0 3.5 1 4.4 2.5.9-1.5 2.5-2.5 4.4-2.5 3.1 0 5.2 2.9 4.2 6.2-1.4 4.6-8.6 9.2-8.6 9.2Z" />
  ),
  persona: (
    <>
      <circle cx="12" cy="8.2" r="3.4" />
      <path d="M5.2 19.6c0-3.3 3-5.6 6.8-5.6s6.8 2.3 6.8 5.6" />
    </>
  ),
};

export function Icon({
  name,
  size = 16,
  strokeWidth = 1.7,
  ...rest
}: IconProps) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      {...rest}
    >
      {paths[name]}
    </svg>
  );
}
