// Clean SVG icon helper ported from MIMI's Icon system.

const ICON_PATHS = {
  overview:
    '<rect x="3.5" y="3.5" width="6.5" height="6.5" rx="1.6" /><rect x="14" y="3.5" width="6.5" height="6.5" rx="1.6" /><rect x="3.5" y="14" width="6.5" height="6.5" rx="1.6" /><rect x="14" y="14" width="6.5" height="6.5" rx="1.6" />',
  computer:
    '<rect x="4" y="4.5" width="16" height="11" rx="2" /><path d="M2.5 18.5h19" />',
  chat:
    '<path d="M20 12.2c0 3.6-3.6 6.5-8 6.5-1 0-2-.15-2.9-.42L4.5 20l1.2-3.5A6.2 6.2 0 0 1 4 12.2C4 8.6 7.6 5.7 12 5.7s8 2.9 8 6.5Z" />',
  models:
    '<path d="m12 3 8 4.5v9L12 21l-8-4.5v-9L12 3Z" /><path d="m4.4 7.7 7.6 4.4 7.6-4.4M12 12.1V21" />',
  engines:
    '<rect x="6" y="6" width="12" height="12" rx="2.2" /><path d="M9.5 9.5h5v5h-5zM9 2.8v3.2M15 2.8v3.2M9 18v3.2M15 18v3.2M2.8 9h3.2M2.8 15h3.2M18 9h3.2M18 15h3.2" />',
  settings:
    '<circle cx="12" cy="12" r="3.1" /><path d="M19.2 12c0-.5.3-1 .6-1.4l1.1-1.1-1.8-3.1-1.5.5c-.4.2-.9.1-1.3-.1-.4-.3-.7-.6-.8-1.1L15.2 4h-3.6l-.3 1.7c-.1.5-.4.8-.8 1.1-.4.2-.9.3-1.3.1l-1.5-.5-1.8 3.1 1.1 1.1c.3.4.6.9.6 1.4s-.3 1-.6 1.4l-1.1 1.1 1.8 3.1 1.5-.5c.4-.2.9-.1 1.3.1.4.3.7.6.8 1.1l.3 1.7h3.6l.3-1.7c.1-.5.4-.8.8-1.1.4-.2.9-.3 1.3-.1l1.5.5 1.8-3.1-1.1-1.1c-.3-.4-.6-.9-.6-1.4Z" />',
  search:
    '<circle cx="10.8" cy="10.8" r="6.2" /><path d="m15.4 15.4 4.1 4.1" />',
  plus: '<path d="M12 5v14M5 12h14" />',
  close: '<path d="m6 6 12 12M18 6 6 18" />',
  chevronDown: '<path d="m6 9.5 6 6 6-6" />',
  chevronRight: '<path d="m9.5 6 6 6-6 6" />',
  arrowUp: '<path d="M12 19V5m0 0-6 6m6-6 6 6" />',
  arrowDown: '<path d="M12 5v14m0 0 6-6m-6 6-6-6" />',
  stop: '<rect x="7" y="7" width="10" height="10" rx="1.6" fill="currentColor" stroke="none" />',
  refresh:
    '<path d="M20 11a8 8 0 0 0-14.4-4.4L4 8.6" /><path d="M4 4.6v4h4M4 13a8 8 0 0 0 14.4 4.4L20 15.4" /><path d="M20 19.4v-4h-4" />',
  copy:
    '<rect x="8.5" y="8.5" width="11" height="11" rx="2" /><path d="M15.5 8.5v-2a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2" />',
  check: '<path d="m5 12.5 4.2 4.2L19 7" />',
  warning:
    '<path d="M12 4.2 21 19H3L12 4.2Z" /><path d="M12 9v4.6M12 16.7v.2" />',
  info:
    '<circle cx="12" cy="12" r="8.6" /><path d="M12 10.6v5.4M12 7.7v.2" />',
  trash:
    '<path d="M4.5 7h15M9 7V4.8c0-.5.4-.8.9-.8h4.2c.5 0 .9.3.9.8V7M6.5 7l.8 12.1c0 .5.5.9 1 .9h7.4c.5 0 1-.4 1-.9L17.5 7" /><path d="M10 10.5v6M14 10.5v6" />',
  pin: '<path d="M9.2 4h5.6l-.7 5 3.1 3.1H6.8L9.9 9l-.7-5Z" /><path d="M12 12.1V21" />',
  folder:
    '<path d="M3.5 7.2c0-1 .8-1.7 1.8-1.7h4l1.8 2h7.6c1 0 1.8.8 1.8 1.8v8.2c0 1-.8 1.7-1.8 1.7H5.3c-1 0-1.8-.8-1.8-1.7V7.2Z" />',
  more:
    '<circle cx="5.5" cy="12" r="1.2" fill="currentColor" stroke="none" /><circle cx="12" cy="12" r="1.2" fill="currentColor" stroke="none" /><circle cx="18.5" cy="12" r="1.2" fill="currentColor" stroke="none" />',
  image:
    '<rect x="3.5" y="4.5" width="17" height="15" rx="2.2" /><circle cx="8.6" cy="9.5" r="1.4" /><path d="m4.5 17 4.7-4.7 3.3 3.3 2.6-2.6 4.4 4.4" />',
  clock:
    '<circle cx="12" cy="12" r="8.6" /><path d="M12 7.6V12l3.1 2" />',
  tool:
    '<path d="M14.5 5.2a4 4 0 0 0-5 5L4 15.7 8.3 20l5.5-5.5a4 4 0 0 0 5-5l-2.4 2.4-2.6-.7-.7-2.6 2.4-2.4Z" />',
  spark:
    '<path d="M12 3.2c.4 4.4 2.4 6.4 6.8 6.8-4.4.4-6.4 2.4-6.8 6.8-.4-4.4-2.4-6.4-6.8-6.8 4.4-.4 6.4-2.4 6.8-6.8Z" fill="currentColor" stroke="none" />',
  compose:
    '<path d="M12.5 5.5H6.6c-1 0-1.8.8-1.8 1.8v10c0 1 .8 1.8 1.8 1.8h10c1 0 1.8-.8 1.8-1.8v-5.9" /><path d="m10.2 13.8.6-2.6L17.2 5a1.7 1.7 0 0 1 2.4 2.4l-6.4 6.4-3 .9Z" />',
  terminal:
    '<rect x="3.5" y="4.5" width="17" height="15" rx="2.2" /><path d="m7 9 3 3-3 3M12.5 15H17" />',
  sliders:
    '<path d="M4 7h9M17 7h3M4 17h3M11 17h9" /><circle cx="15" cy="7" r="2" /><circle cx="9" cy="17" r="2" />',
  restore:
    '<path d="M4 10a8 8 0 1 1 2 6.4" /><path d="M4 4.6V10h5.4" />',
  slash:
    '<rect x="4" y="4.5" width="16" height="15" rx="3.5" /><path d="M14.2 8.5 9.8 15.5" />',
  persona:
    '<circle cx="12" cy="8.2" r="3.4" /><path d="M5.2 19.6c0-3.3 3-5.6 6.8-5.6s6.8 2.3 6.8 5.6" />',
  sidebar:
    '<rect x="3.5" y="4.5" width="17" height="15" rx="2.2" /><path d="M9.5 4.5v15" />',
  sidebarRight:
    '<rect x="3.5" y="4.5" width="17" height="15" rx="2.2" /><path d="M14.5 4.5v15" />',
  gitBranch:
    '<circle cx="7" cy="6.5" r="2.2" /><circle cx="17" cy="8.5" r="2.2" /><circle cx="7" cy="17.5" r="2.2" /><path d="M7 8.7v6.6M17 10.7c0 3-2.2 4.3-6 4.3H9.2" />',
  gitDiff:
    '<rect x="4" y="4" width="16" height="16" rx="2.5" /><path d="M9 9.5h4M11 7.5v4M9 15.5h6" />',
  folderPlus:
    '<path d="M3.5 7.2c0-1 .8-1.7 1.8-1.7h4l1.8 2h7.6c1 0 1.8.8 1.8 1.8v8.2c0 1-.8 1.7-1.8 1.7H5.3c-1 0-1.8-.8-1.8-1.7V7.2Z" /><path d="M12 10.5v5M9.5 13h5" />',
  externalLink:
    '<path d="M14 4.5h5.5V10M10 14l9.5-9.5M18 13.5v4.3c0 1-.8 1.7-1.7 1.7H6.2c-1 0-1.7-.7-1.7-1.7V7.7c0-1 .7-1.7 1.7-1.7h4.3" />',
  arrowLeft:
    '<path d="M19 12H5m0 0 6-6m-6 6 6 6" />',
  sun:
    '<circle cx="12" cy="12" r="4" /><path d="M12 3v2M12 19v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M3 12h2M19 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" />',
  moon:
    '<path d="M19.5 14.5A7.5 7.5 0 0 1 9.5 4.5a7.5 7.5 0 1 0 10 10Z" />',
  thread:
    '<path d="M5.5 7.5h13M5.5 12h9.5M5.5 16.5h6" />',
  edit:
    '<path d="M12.5 5.5H6.6c-1 0-1.8.8-1.8 1.8v10c0 1 .8 1.8 1.8 1.8h10c1 0 1.8-.8 1.8-1.8v-5.9" /><path d="m10.2 13.8.6-2.6L17.2 5a1.7 1.7 0 0 1 2.4 2.4l-6.4 6.4-3 .9Z" />',
  code:
    '<path d="m8.5 8-4 4 4 4M15.5 8l4 4-4 4M13 5.5 11 18.5" />',
  archive:
    '<rect x="3.5" y="4.5" width="17" height="4.2" rx="1.2" /><path d="M5.2 8.7v9.2c0 1 .8 1.8 1.8 1.8h10c1 0 1.8-.8 1.8-1.8V8.7M10 13h4" />',
  folderOpen:
    '<path d="M3.5 7.2c0-1 .8-1.7 1.8-1.7h4l1.8 2h7.6c1 0 1.8.8 1.8 1.8v1.2H5.6l-2.1 7V7.2Z" /><path d="M5.6 10.5h14.7l-1.9 7.1c-.2.7-.8 1.2-1.5 1.2H4.8c-.9 0-1.5-.8-1.3-1.7l2.1-6.6Z" />',
  file:
    '<path d="M7 4.2h6.8L18 8.4v10.4c0 1-.8 1.7-1.7 1.7H7c-1 0-1.7-.7-1.7-1.7V5.9c0-1 .7-1.7 1.7-1.7Z" /><path d="M13.5 4.2v4.5H18" />',
  cornerUp:
    '<path d="M9 14 4 9l5-5" /><path d="M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5v4.5" />',
  eye:
    '<path d="M2.6 12s3.4-6 9.4-6 9.4 6 9.4 6-3.4 6-9.4 6-9.4-6-9.4-6Z" /><circle cx="12" cy="12" r="2.6" />',
  at:
    '<circle cx="12" cy="12" r="3.6" /><path d="M15.6 8.4v4.4a2.2 2.2 0 0 0 4.4 0V12a8 8 0 1 0-3.2 6.4" />',
  shield:
    '<path d="M12 3.5 19 6v5.5c0 4.2-2.8 7.4-7 9-4.2-1.6-7-4.8-7-9V6l7-2.5Z" /><path d="m9.2 12 1.9 1.9 4-4" />',
  zap:
    '<path d="M13 2.5 4.5 13.5H11l-1 8 8.5-11H12l1-8Z" />',
};

/**
 * Return an SVG markup string for a named icon.
 */
export function iconSvg(
  name,
  { size = 16, strokeWidth = 1.7, className = "" } = {}
) {
  const inner = ICON_PATHS[name] || "";
  const cls = className ? ` class="${className}"` : "";
  return `<svg${cls} width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${strokeWidth}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${inner}</svg>`;
}

/**
 * Create an SVG DOM element for a named icon.
 */
export function iconEl(name, opts = {}) {
  const tpl = document.createElement("template");
  tpl.innerHTML = iconSvg(name, opts);
  return tpl.content.firstElementChild;
}
