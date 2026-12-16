import { marked } from "marked";
import DOMPurify from "dompurify";
import { createAttachments } from "./pi-attachments.js";
import { buildToolDetails } from "./pi-diff.js";
import { createCommandPalette } from "./pi-command-palette.js";
import { createCodexSidebar } from "./codex-sidebar.js";
import { createCodexInspector } from "./codex-inspector.js";
import { closeAppContextMenu, isAppContextMenuOpen, openAppContextMenu } from "./context-menu.js";
import { iconSvg } from "./icons.js";
import {
  ACCENT_PRESETS,
  DEFAULT_ACCENT_PRESET,
  applyAccent,
  loadAccentPref,
  saveAccentPref,
} from "./accent.js";
import { createFamilyMark } from "./family-mark.js";
import { createTypedTextarea } from "./typed-textarea.js";
import { createThinkingSlider } from "./thinking-slider.js";
import { createToastHost } from "./toast.js";
import { createModelPickerModal } from "./model-picker.js";
import { createGlobalCommandModal } from "./command-modal.js";
import { createSecurityCenter } from "./security-center.js";
import {
  DEFAULT_SECURITY_MODE,
  SECURITY_MODES,
  normalizeSecurityMode,
  securityModeMeta,
} from "./security-modes.js";
import { createChecksPanel } from "./checks-panel.js";
import { createCheckpointsPanel } from "./checkpoints-panel.js";
import { createQuickOpen } from "./quick-open.js";
import { createGitCommitDialog } from "./git-commit.js";
import { createProjectRules } from "./project-rules.js";
import { createHunkReview } from "./hunk-review.js";
import { createModalController, shouldReduceMotion } from "./ui-motion.js";
import {
  compactModelName,
  hostOfUrl,
  pickThinkingLevel,
  resolveThinkingLevels,
  thinkingMeta,
} from "./model-catalog.js";

// ---------------------------------------------------------------------------
// Tauri Bridge (safe dynamic access)
// ---------------------------------------------------------------------------
function invoke(command, args) {
  const fn = window.__TAURI__?.core?.invoke;
  if (typeof fn !== "function") {
    return Promise.reject(new Error("当前不在 Tauri 桌面环境中"));
  }
  return fn(command, args);
}

function listen(eventName, handler) {
  const fn = window.__TAURI__?.event?.listen;
  if (typeof fn !== "function") {
    return Promise.resolve(() => {});
  }
  return fn(eventName, handler);
}

// ---------------------------------------------------------------------------
// Storage Keys & State
// ---------------------------------------------------------------------------
const APP_VERSION = "0.1.0";
const STORAGE_KEY = "mina.backends";
const PI_KEY = "mina.pi";
const TABS_KEY = "mina.tabs";
const THEME_KEY = "mina.theme";
const FONT_PX_KEY = "mina.uiFontPx";
const REDUCE_MOTION_KEY = "mina.reduceMotion";
const SIDEBAR_OPEN_KEY = "mina.sidebarOpen";
const INSPECTOR_OPEN_KEY = "mina.inspectorOpen";
const INSPECTOR_TAB_KEY = "mina.inspectorTab";
const SIDEBAR_WIDTH_KEY = "mina.sidebarWidth";
const INSPECTOR_WIDTH_KEY = "mina.inspectorWidth";
const PROJECTS_KEY = "mina.projects";
const ARCHIVED_SESSIONS_KEY = "mina.archivedSessions";
const ARCHIVED_PROJECTS_KEY = "mina.archivedProjects";

const DEFAULT_BACKENDS = [];
const LEGACY_DEFAULT_BACKEND_IDS = new Set(["default-0", "default-1", "default-2"]);

const DEFAULT_PI_SETTINGS = {
  cwd: "",
  model: "",
  thinking: "",
  thinkingPreference: "",
  resume: true,
  approveProject: false,
  autoRetry: true,
  budgetUsd: 0,
  importSessions: false,
  autoSuspendIdle: true,
  sessionFile: "",
};

let backends = loadBackends();
const backendSyncMap = new Map(); // backendId -> BackendSyncStatus
let pendingBackendReload = false;
let piBundleVersion = "";

// Pi Agent multi-tab state
let CURRENT_TAB_ID = "";
let piTabs = [];
let activeTabId = null;
let tabSwitchToken = 0;
let tabsReady = false;
let piSettings = loadPiSettings();
if (!piSettings.thinkingPreference && piSettings.thinking) {
  piSettings.thinkingPreference = piSettings.thinking;
}
let pinnedProjects = [];
let archivedProjects = new Set();
let archivedSessions = new Set();
let resolvedDefaultDir = "";

const pi = {
  connected: false,
  connecting: false,
  stopping: false,
  pid: null,
  state: null,
  models: [],
  levels: [],
  stderr: "",
  historyLoaded: false,
};

const piRun = {
  active: false,
  msg: null,
  statusEl: null,
  abortTimer: null,
  preRenderedUser: false,
};

const piTools = new Map();
const piExtStatuses = new Map();
const piUiQueue = [];
let piUiActive = null;

let piStats = null;
let piSessions = [];
let piCommands = [];
let piCommandsLoading = false;
let piSteerMode = "steer";
let piQueue = { steering: [], followUp: [] };
let piSessionInput = null;

let piConnectPromise = null;

// Shared UI & Streaming State
let currentPage = "chat"; // "chat" | "skills" | "settings"
let lastSettingsPanel = "appearance";
let sidebarOpen = true;
let inspectorOpen = false;
let inspectorTab = "diff"; // "diff" | "files" | "checks" | "checkpoints" | "session"
let historyOpen = false;
let codexSidebar = null;
let codexInspector = null;
let gitSummaryState = null;
let gitRefreshTimer = null;
let skillsFilter = "all";
let skillsQuery = "";
let securityCenter = null;
let checksPanel = null;
let checkpointsPanel = null;
let checkpointWarned = false;
let quickOpen = null;
let gitCommitDialog = null;
let projectRules = null;
let hunkReview = null;
const piEventLog = [];
let threadTitleInput = null;
let stickToBottom = true;
let threadTitleFallback = "";
let streaming = false;
let lastEngineStatus = { state: "idle", label: "内置 Pi", title: "内置 Pi 就绪" };

// ---------------------------------------------------------------------------
// DOM References
// ---------------------------------------------------------------------------
const appEl = document.querySelector(".app");
const codexSidebarEl = document.getElementById("codex-sidebar");
const sidebarResizerEl = document.getElementById("sidebar-resizer");
const codexInspectorEl = document.getElementById("codex-inspector");
const inspectorResizerEl = document.getElementById("inspector-resizer");

const topbarSubpageBar = document.getElementById("topbar-subpage-bar");
const topbarBackBtn = document.getElementById("topbar-back-btn");
const topbarSubpageTitle = document.getElementById("topbar-subpage-title");
const topbarChatContext = document.getElementById("topbar-chat-context");

const workspacePill = document.getElementById("workspace-pill");
const workspacePillLabel = document.getElementById("workspace-pill-label");
const workspaceMenu = document.getElementById("workspace-menu");
const topbarOpenBtn = document.getElementById("topbar-open-btn");
const topbarOpenMenu = document.getElementById("topbar-open-menu");
const inspectorToggleBtn = document.getElementById("inspector-toggle-btn");
const sidebarRevealBtn = document.getElementById("sidebar-reveal-btn");
const drawerScrimEl = document.getElementById("drawer-scrim");

const viewChat = document.getElementById("view-chat");
const viewSettings = document.getElementById("view-settings");

const skillsRefreshBtn = document.getElementById("skills-refresh-btn");
const skillsSearchInput = document.getElementById("skills-search-input");
const skillsFilterPills = document.getElementById("skills-filter-pills");
const skillsGridEl = document.getElementById("skills-grid");

const sessionInspectorMount = document.getElementById("session-inspector-mount");
const piSessionSummary = document.getElementById("pi-session-summary");
const drawerName = document.getElementById("drawer-name");
const drawerRename = document.getElementById("drawer-rename");
const drawerCwd = document.getElementById("drawer-cwd");
const drawerModel = document.getElementById("drawer-model");
const drawerMsgCount = document.getElementById("drawer-msg-count");
const drawerContextLabel = document.getElementById("drawer-context-label");
const drawerContextFill = document.getElementById("drawer-context-fill");
const drawerTokensIn = document.getElementById("drawer-tokens-in");
const drawerTokensOut = document.getElementById("drawer-tokens-out");
const drawerCost = document.getElementById("drawer-cost");
const drawerAutoCompact = document.getElementById("drawer-auto-compact");
const drawerAutoRetry = document.getElementById("drawer-auto-retry");
const drawerFork = document.getElementById("drawer-fork");
const drawerClone = document.getElementById("drawer-clone");
const drawerCompact = document.getElementById("drawer-compact");
const drawerExport = document.getElementById("drawer-export");
const drawerArchive = document.getElementById("drawer-archive");
const drawerDelete = document.getElementById("drawer-delete");
const drawerForks = document.getElementById("drawer-forks");
const drawerForksClose = document.getElementById("drawer-forks-close");
const drawerForkList = document.getElementById("drawer-fork-list");
const drawerFoot = document.getElementById("drawer-foot");

const chatTitleEl = document.getElementById("chat-title");
const chatNewBtn = document.getElementById("chat-new-btn");
const chatHistoryBtn = document.getElementById("chat-history-btn");
const chatEl = document.getElementById("chat");
const emptyStateEl = document.getElementById("empty-state");
const emptyTitleEl = document.getElementById("empty-title");
const chatInner = document.getElementById("chat-inner");
const chatStageSpacer = document.getElementById("chat-stage-spacer");
const jumpBottomBtn = document.getElementById("jump-bottom");

const composerColumn = document.getElementById("composer-column");
const composerWorkspacePicker = document.getElementById("composer-workspace-picker");
const composerShell = document.getElementById("composer-shell");
const composerBannerCollapse = document.getElementById("composer-banner-collapse");
const extensionStatusEl = document.getElementById("extension-status");
const queueStrip = document.getElementById("queue-strip");
const attachmentStrip = document.getElementById("attachment-strip");
const composerField = document.getElementById("composer-field");
const composerMirror = document.getElementById("composer-mirror");
const inputEl = document.getElementById("input");

const attachBtn = document.getElementById("attach-btn");
const queueModeBtn = document.getElementById("queue-mode-btn");
const securityModeAnchor = document.getElementById("security-mode-anchor");
const securityModeBtn = document.getElementById("security-mode-btn");
const securityModeMenu = document.getElementById("security-mode-menu");
const securityModeIcon = document.getElementById("security-mode-icon");
const securityModeLabelEl = document.getElementById("security-mode-label");
const queueModeLabel = document.getElementById("queue-mode-label");

const modelPickerBtn = document.getElementById("model-picker-btn");
const modelPickerMark = document.getElementById("model-picker-mark");
const modelLabelEl = document.getElementById("model-label");
const thinkingSep = document.getElementById("thinking-sep");
const thinkingSliderHost = document.getElementById("thinking-slider-host");
const sendBtn = document.getElementById("send-btn");

// Settings DOM
const settingsNavItems = [...document.querySelectorAll(".settings-nav-item")];
const settingsPanels = [...document.querySelectorAll(".settings-panel")];
const settingsScrollEl = document.querySelector(".settings-scroll");
const themeSegmentedEl = document.getElementById("theme-segmented");
const fontSizeInput = document.getElementById("font-size-input");
const accentSwatchesEl = document.getElementById("accent-swatches");
const accentColorInput = document.getElementById("accent-color-input");
const accentCustomPill = document.getElementById("accent-custom-pill");
const accentResetBtn = document.getElementById("accent-reset-btn");
const reduceMotionInput = document.getElementById("reduce-motion");

const piStatusRow = document.querySelector(".pi-status-row");
const piStatusText = document.getElementById("pi-status-text");
const piVersionEl = document.getElementById("pi-version");
const piSessionIdEl = document.getElementById("pi-session-id");
const piReconnectBtn = document.getElementById("pi-reconnect");
const piNewSessionBtn = document.getElementById("pi-new-session");
const piSessionFileEl = document.getElementById("pi-session-file");
const piResumeInput = document.getElementById("pi-resume");
const piApproveInput = document.getElementById("pi-approve");
const piBudgetInput = document.getElementById("pi-budget");
const piImportSessionsInput = document.getElementById("pi-import-sessions");
const piAutoSuspendInput = document.getElementById("pi-auto-suspend");
const diagCopyBtn = document.getElementById("diag-copy");
const diagOpenBtn = document.getElementById("diag-open");
const checkUpdateBtn = document.getElementById("check-update");

const backendListEl = document.getElementById("backend-list");
const backendsSyncBtn = document.getElementById("backends-sync-btn");
const backendForm = document.getElementById("backend-form");
const backendError = document.getElementById("backend-error");
const bName = document.getElementById("b-name");
const bUrl = document.getElementById("b-url");
const bKey = document.getElementById("b-key");

// Overlays & Modals
const toastStack = document.getElementById("toast-stack");
const piUiModal = document.getElementById("pi-ui-modal");
const piUiScrim = document.getElementById("pi-ui-scrim");
const piUiTitle = document.getElementById("pi-ui-title");
const piUiMessage = document.getElementById("pi-ui-message");
const piUiOptions = document.getElementById("pi-ui-options");
const piUiInput = document.getElementById("pi-ui-input");
const piUiEditor = document.getElementById("pi-ui-editor");
const piUiCancel = document.getElementById("pi-ui-cancel");
const piUiConfirm = document.getElementById("pi-ui-confirm");

const confirmModalEl = document.getElementById("confirm-modal");
const confirmScrimEl = document.getElementById("confirm-scrim");
const confirmTitleEl = document.getElementById("confirm-title");
const confirmMessageEl = document.getElementById("confirm-message");
const confirmNoteEl = document.getElementById("confirm-note");
const confirmCancelBtn = document.getElementById("confirm-cancel");
const confirmOkBtn = document.getElementById("confirm-ok");

const modelPickerModalEl = document.getElementById("model-picker-modal");
const globalCommandModalEl = document.getElementById("global-command-modal");
const quickOpenModalEl = document.getElementById("quick-open-modal");
const gitCommitModalEl = document.getElementById("git-commit-modal");

// ---------------------------------------------------------------------------
// Core Utilities & Clipboard
// ---------------------------------------------------------------------------
function copyText(text) {
  if (navigator.clipboard?.writeText) {
    return navigator.clipboard.writeText(text).catch(() => fallbackCopy(text));
  }
  return fallbackCopy(text);
}

function fallbackCopy(text) {
  const area = document.createElement("textarea");
  area.value = text;
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.appendChild(area);
  area.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch (_) {}
  document.body.removeChild(area);
  return ok ? Promise.resolve() : Promise.reject(new Error("copy failed"));
}

const toastHost = createToastHost(toastStack, { copyText });

function toast(message, type = "info", duration = 3600) {
  toastHost.show(stripAnsi(message), type, duration);
}

const ANSI_PATTERN = /\u001b\[[0-9;?]*[ -/]*[@-~]/g;
function stripAnsi(value) {
  return String(value ?? "").replace(ANSI_PATTERN, "");
}

function errorText(error) {
  return stripAnsi(
    typeof error === "string" ? error : error?.message || String(error)
  );
}

function modelShortName(id) {
  if (!id) return "mina";
  return compactModelName(id) || "mina";
}

function formatTime(createdAt) {
  if (!createdAt) return "";
  const date = new Date(createdAt * 1000);
  return `${String(date.getHours()).padStart(2, "0")}:${String(
    date.getMinutes()
  ).padStart(2, "0")}`;
}

function formatTokenCount(value) {
  if (!Number.isFinite(value) || value <= 0) return "";
  if (value >= 1000) return `${(value / 1000).toFixed(value >= 10000 ? 0 : 1)}k`;
  return String(value);
}

function formatCost(cost) {
  if (!Number.isFinite(cost) || cost <= 0) return "$0";
  return `$${cost < 0.01 ? cost.toFixed(5) : cost.toFixed(3)}`;
}

function formatRelativeTime(unixSeconds) {
  if (!unixSeconds) return "";
  const diff = Math.max(0, Date.now() / 1000 - unixSeconds);
  if (diff < 60) return "刚刚";
  if (diff < 3600) return `${Math.floor(diff / 60)}分钟`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}小时`;
  if (diff < 86400 * 30) return `${Math.floor(diff / 86400)}天`;
  return new Date(unixSeconds * 1000).toLocaleDateString();
}

function prefersReducedMotion() {
  return shouldReduceMotion({
    system: Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches),
    manual: document.documentElement.classList.contains("reduce-motion"),
  });
}

// ---------------------------------------------------------------------------
// Initialize Modular UI Components
// ---------------------------------------------------------------------------
const attachments = createAttachments({
  container: attachmentStrip,
  dropTarget: composerShell,
  pasteTarget: inputEl,
  onError: (message) => toast(message, "warning"),
});
attachments.setEnabled(true);

if (typeof MutationObserver === "function") {
  new MutationObserver(() => updateSendEnabled()).observe(attachmentStrip, {
    childList: true,
    subtree: true,
    attributes: true,
  });
}

const commandPalette = createCommandPalette({
  container: composerShell,
  onSelect: (command) => {
    const name = command.name?.startsWith("/")
      ? command.name
      : `/${command.name || ""}`;
    typedInput.setValue(`${name} `);
    typedInput.focus();
    commandPalette.close();
    updateSendEnabled();
  },
});

const typedInput = createTypedTextarea({
  container: composerField,
  textarea: inputEl,
  mirrorEl: composerMirror,
  onInput: () => {
    updateCommandPalette();
    updateSendEnabled();
  },
  onKeyDown: (e) => {
    if (commandPalette.isOpen() && commandPalette.handleKeydown(e)) {
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (e.metaKey || e.ctrlKey) insertComposerNewline();
      else send();
    }
  },
});

function insertComposerNewline() {
  const start = inputEl.selectionStart ?? inputEl.value.length;
  const end = inputEl.selectionEnd ?? inputEl.value.length;
  const next = `${inputEl.value.slice(0, start)}\n${inputEl.value.slice(end)}`;
  typedInput.setValue(next);
  inputEl.setSelectionRange(start + 1, start + 1);
  inputEl.focus();
  updateSendEnabled();
}

const thinkingSlider = createThinkingSlider({
  container: thinkingSliderHost,
  onChange: (level) => {
    applyPiThinking(level);
  },
  onOpenModel: () => {
    openModelPicker();
  },
});

const modelPickerModal = createModelPickerModal({
  modalEl: modelPickerModalEl,
  onSelect: (id) => {
    selectModel(id);
  },
  onRefresh: async () => {
    await refreshModels();
    return { models: buildModelPickerItems(), selectedId: currentModelId() };
  },
  onOpenSettings: () => {
    openSettings("backends");
  },
});

const globalCommandModal = createGlobalCommandModal({
  modalEl: globalCommandModalEl,
  getItems: buildGlobalCommandItems,
});

// ---------------------------------------------------------------------------
// Theme, Accent, Font Size & Reduce Motion
// ---------------------------------------------------------------------------
function currentTheme() {
  try {
    return localStorage.getItem(THEME_KEY) || "auto";
  } catch (_) {
    return "auto";
  }
}

function isDarkEffective(theme = currentTheme()) {
  if (theme === "dark") return true;
  if (theme === "light") return false;
  return window.matchMedia("(prefers-color-scheme: dark)").matches;
}

function applyThemeAndAccent(theme = currentTheme()) {
  const dark = isDarkEffective(theme);
  document.documentElement.classList.toggle("dark", dark);
  const accentPref = loadAccentPref();
  applyAccent(accentPref.preset, accentPref.seed, dark);
  renderThemeSegmented(theme);
  renderAccentPicker(accentPref);
  thinkingSlider?.refreshTheme();
  renderSidebar?.();
}

function setTheme(theme) {
  try {
    localStorage.setItem(THEME_KEY, theme);
  } catch (_) {}
  applyThemeAndAccent(theme);
}

window
  .matchMedia("(prefers-color-scheme: dark)")
  .addEventListener("change", () => {
    if (currentTheme() === "auto") applyThemeAndAccent("auto");
  });

function renderThemeSegmented(active) {
  if (!themeSegmentedEl) return;
  const thumb = themeSegmentedEl.querySelector(".segmented-thumb");
  const btns = [...themeSegmentedEl.querySelectorAll(".segmented-btn")];
  let activeBtn = null;
  for (const btn of btns) {
    const selected = btn.dataset.theme === active;
    btn.classList.toggle("is-active", selected);
    btn.setAttribute("aria-pressed", selected ? "true" : "false");
    if (selected) activeBtn = btn;
  }
  if (thumb && activeBtn && activeBtn.offsetWidth > 0) {
    thumb.style.width = `${activeBtn.offsetWidth}px`;
    thumb.style.transform = `translateX(${activeBtn.offsetLeft}px)`;
    thumb.style.opacity = "1";
  } else if (thumb) {
    thumb.style.opacity = "0";
  }
}

if (themeSegmentedEl) {
  themeSegmentedEl.addEventListener("click", (e) => {
    const btn = e.target.closest(".segmented-btn");
    if (!btn) return;
    setTheme(btn.dataset.theme);
  });
  if (typeof ResizeObserver === "function") {
    let segRaf = 0;
    new ResizeObserver(() => {
      window.cancelAnimationFrame(segRaf);
      segRaf = window.requestAnimationFrame(() => renderThemeSegmented(currentTheme()));
    }).observe(themeSegmentedEl);
  }
}

function renderAccentPicker(pref = loadAccentPref()) {
  if (!accentSwatchesEl) return;
  accentSwatchesEl.innerHTML = "";
  for (const preset of ACCENT_PRESETS) {
    const selected = pref.preset === preset.id;
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `accent-swatch${selected ? " is-selected" : ""}`;
    btn.title = preset.label;
    btn.setAttribute("aria-label", `主题色：${preset.label}`);
    btn.style.background = preset.color;
    if (selected) {
      const check = document.createElement("span");
      check.className = "accent-swatch-check animate-pop-in";
      check.innerHTML = iconSvg("check", { size: 9, strokeWidth: 3 });
      btn.appendChild(check);
    }
    btn.addEventListener("click", () => {
      saveAccentPref(preset.id, null);
      applyThemeAndAccent(currentTheme());
      toast(`已切换主题色：${preset.label}`, "success", 1800);
    });
    accentSwatchesEl.appendChild(btn);
  }
  if (accentCustomPill) {
    accentCustomPill.classList.toggle("is-selected", pref.preset === "custom");
  }
  if (accentColorInput && typeof pref.seed === "number") {
    accentColorInput.value = `#${pref.seed.toString(16).padStart(6, "0")}`;
  }
}

accentColorInput?.addEventListener("input", () => {
  const hex = accentColorInput.value.replace(/^#/, "");
  const seed = Number.parseInt(hex, 16);
  if (Number.isFinite(seed)) {
    saveAccentPref("custom", seed);
    applyThemeAndAccent(currentTheme());
  }
});

accentResetBtn?.addEventListener("click", () => {
  saveAccentPref(DEFAULT_ACCENT_PRESET, null);
  applyThemeAndAccent(currentTheme());
  toast("已恢复默认主题色", "success", 1800);
});

function loadFontPx() {
  try {
    const n = Number(localStorage.getItem(FONT_PX_KEY));
    if (Number.isFinite(n) && n >= 12 && n <= 18) return Math.round(n);
  } catch (_) {}
  return 15;
}

function applyFontPx(px) {
  const clamped = Math.min(18, Math.max(12, Math.round(px)));
  document.documentElement.style.fontSize = `${clamped}px`;
  if (fontSizeInput) fontSizeInput.value = String(clamped);
  try {
    localStorage.setItem(FONT_PX_KEY, String(clamped));
  } catch (_) {}
}

fontSizeInput?.addEventListener("blur", () => {
  const parsed = Number(fontSizeInput.value);
  applyFontPx(Number.isFinite(parsed) ? parsed : loadFontPx());
});
fontSizeInput?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    const parsed = Number(fontSizeInput.value);
    applyFontPx(Number.isFinite(parsed) ? parsed : loadFontPx());
    fontSizeInput.blur();
  }
});

function applyReduceMotion(enabled) {
  document.documentElement.classList.toggle("reduce-motion", !!enabled);
  if (reduceMotionInput) reduceMotionInput.checked = !!enabled;
}

function initReduceMotion() {
  let stored = false;
  try {
    stored = localStorage.getItem(REDUCE_MOTION_KEY) === "true";
  } catch (_) {}
  applyReduceMotion(stored);
}

reduceMotionInput?.addEventListener("change", () => {
  const enabled = reduceMotionInput.checked;
  try {
    localStorage.setItem(REDUCE_MOTION_KEY, String(enabled));
  } catch (_) {}
  applyReduceMotion(enabled);
});

// ---------------------------------------------------------------------------
// Backends & Pi Settings Persistence
// ---------------------------------------------------------------------------
function loadBackends() {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed) && parsed.length) {
        const cleaned = parsed.filter(
          (b) => !(LEGACY_DEFAULT_BACKEND_IDS.has(b?.id) && !b?.apiKey)
        );
        if (cleaned.length !== parsed.length) {
          localStorage.setItem(STORAGE_KEY, JSON.stringify(cleaned));
        }
        if (cleaned.length) return cleaned;
      }
    }
  } catch (_) {}
  return DEFAULT_BACKENDS.map((b) => ({ ...b }));
}

function saveBackends() {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(backends));
  } catch (_) {}
}

function loadPiSettings() {
  const settings = { ...DEFAULT_PI_SETTINGS };
  try {
    const raw = localStorage.getItem(PI_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (parsed && typeof parsed === "object") {
        for (const key of Object.keys(DEFAULT_PI_SETTINGS)) {
          if (parsed[key] !== undefined && parsed[key] !== null) {
            settings[key] = parsed[key];
          }
        }
      }
    }
  } catch (_) {}
  return settings;
}

function savePiSettings() {
  try {
    localStorage.setItem(PI_KEY, JSON.stringify(piSettings));
  } catch (_) {}
}

function piModelKey(model) {
  if (!model) return "";
  return `${model.provider ?? ""}::${model.id ?? ""}`;
}

function splitPiModelKey(key) {
  if (!key) return { provider: "", modelId: "" };
  const separator = key.indexOf("::");
  if (separator >= 0) {
    return {
      provider: key.slice(0, separator),
      modelId: key.slice(separator + 2),
    };
  }
  const current = pi.state?.model;
  if (current && `${current.provider}/${current.id}` === key) {
    return { provider: current.provider, modelId: current.id };
  }
  const legacy = pi.models.find((m) => `${m.provider}/${m.id}` === key);
  if (legacy) {
    return { provider: legacy.provider, modelId: legacy.id };
  }
  const index = key.indexOf("/");
  if (index < 0) return { provider: "", modelId: key };
  return { provider: key.slice(0, index), modelId: key.slice(index + 1) };
}

function currentPiModel() {
  const stateModel = pi.state?.model;
  const validStateModel =
    stateModel && stateModel.id !== "unknown" && stateModel.provider !== "unknown"
      ? stateModel
      : null;
  if (piSettings.model) {
    const { provider, modelId } = splitPiModelKey(piSettings.model);
    const found = pi.models.find(
      (m) => m.provider === provider && m.id === modelId
    );
    if (found) return found;
    // Never synthesize a model from localStorage: if Pi did not report it as
    // available, it does not exist in the current provider configuration.
    if (validStateModel && piModelKey(validStateModel) === piSettings.model) {
      return validStateModel;
    }
    return null;
  }
  return validStateModel;
}

// ---------------------------------------------------------------------------
// Engine Status
// ---------------------------------------------------------------------------
function setStatus(state, label, title) {
  lastEngineStatus = {
    state: state || "idle",
    label: label || "内置 Pi",
    title:
      title ||
      (state === "busy"
        ? "正在初始化内置引擎"
        : state === "warn"
          ? "未配置模型 · 点击刷新"
          : state === "error"
            ? "内置 Pi 异常 · 点击重启"
            : "检测本地模型"),
  };
}

// ---------------------------------------------------------------------------
// Page Navigation
// ---------------------------------------------------------------------------
function setPage(page) {
  const target = page === "settings" ? "settings" : "chat";
  const previous = currentPage;
  if (previous === target) return;
  currentPage = target;
  closeAllTopbarMenus();
  const targetView = target === "settings" ? viewSettings : viewChat;
  const previousView = target === "settings" ? viewChat : viewSettings;
  previousView?.classList.add("hidden");
  targetView?.classList.remove("hidden");
  if (targetView && !prefersReducedMotion()) {
    targetView.dataset.pageDirection = target === "settings" ? "forward" : "back";
    targetView.classList.remove("animate-page-enter");
    void targetView.offsetWidth;
    targetView.classList.add("animate-page-enter");
  }

  topbarChatContext?.classList.toggle("hidden", target !== "chat");
  topbarSubpageBar?.classList.toggle("hidden", target === "chat");
  if (topbarSubpageTitle) {
    topbarSubpageTitle.textContent = "设置";
  }
  codexSidebar?.setSettingsActive(target === "settings");

  if (target === "settings") {
    renderBackendList();
    renderThemeSegmented(currentTheme());
    renderAccentPicker(loadAccentPref());
    applyFontPx(loadFontPx());
    renderPiSettings();
    securityCenter?.loadAll();
  } else {
    requestAnimationFrame(() => typedInput.focus());
  }
  renderSidebar();
}

function activateSettingsPanel(panel) {
  if (!["appearance", "security", "verification", "context", "skills", "backends", "about"].includes(panel)) {
    panel = "appearance";
  }
  const previousPanel = lastSettingsPanel;
  lastSettingsPanel = panel;
  const order = ["appearance", "security", "verification", "context", "skills", "backends", "about"];
  const direction = order.indexOf(panel) >= order.indexOf(previousPanel) ? "forward" : "back";
  for (const item of settingsNavItems) {
    const active = item.dataset.panel === panel;
    item.classList.toggle("is-active", active);
    item.setAttribute("aria-selected", active ? "true" : "false");
    item.tabIndex = active ? 0 : -1;
  }
  for (const sec of settingsPanels) {
    const active = sec.dataset.panel === panel;
    sec.classList.toggle("hidden", !active);
    if (active && panel !== previousPanel && !prefersReducedMotion()) {
      sec.dataset.tabDirection = direction;
      sec.classList.remove("animate-page-enter");
      void sec.offsetWidth;
      sec.classList.add("animate-page-enter");
    }
  }
  if (settingsScrollEl) settingsScrollEl.scrollTop = 0;
  if (panel === "appearance") {
    requestAnimationFrame(() => renderThemeSegmented(currentTheme()));
  }
  if (panel === "security" || panel === "verification") {
    securityCenter?.loadAll();
  }
  if (panel === "context") {
    projectRules?.loadAll();
  }
  if (panel === "skills") {
    renderSkillsPage();
    if (!piCommands.length && pi.connected && !piCommandsLoading) {
      refreshPiCommands().then(renderSkillsPage);
    }
  }
}

function openSettings(panel) {
  activateSettingsPanel(panel ?? lastSettingsPanel);
  setPage("settings");
}

for (const [index, item] of settingsNavItems.entries()) {
  item.addEventListener("click", () => activateSettingsPanel(item.dataset.panel));
  item.addEventListener("keydown", (event) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    let nextIndex = index;
    if (event.key === "ArrowDown") nextIndex = (index + 1) % settingsNavItems.length;
    else if (event.key === "ArrowUp") {
      nextIndex = (index - 1 + settingsNavItems.length) % settingsNavItems.length;
    } else if (event.key === "Home") nextIndex = 0;
    else if (event.key === "End") nextIndex = settingsNavItems.length - 1;
    else return;
    event.preventDefault();
    const next = settingsNavItems[nextIndex];
    activateSettingsPanel(next.dataset.panel);
    next.focus();
  });
}

topbarBackBtn?.addEventListener("click", () => setPage("chat"));

// ---------------------------------------------------------------------------
// Welcome, Empty State, Title & Scroll Stickiness
// ---------------------------------------------------------------------------
const WELCOME_QUESTIONS = [
  "今天想做点什么？",
  "有什么想法要落地？",
  "想从哪儿开始？",
  "需要我帮你看点什么？",
  "聊点什么好呢？",
];
let lastWelcomeIndex = -1;

function pickWelcomeIndex() {
  const count = WELCOME_QUESTIONS.length;
  let index = Math.floor(Math.random() * count);
  if (index === lastWelcomeIndex) {
    index = (index + 1 + Math.floor(Math.random() * (count - 1))) % count;
  }
  lastWelcomeIndex = index;
  return index;
}

function renderEmptyTitle() {
  if (!emptyTitleEl) return;
  const phrase = WELCOME_QUESTIONS[pickWelcomeIndex()];
  const chars = Array.from(phrase);
  const stagger =
    chars.length > 1
      ? Math.min(34, Math.max(16, Math.round(500 / (chars.length - 1))))
      : 34;
  emptyTitleEl.textContent = "";
  emptyTitleEl.setAttribute("aria-label", phrase);
  emptyTitleEl.style.setProperty("--stagger", `${stagger}ms`);
  chars.forEach((char, index) => {
    const span = document.createElement("span");
    span.className = "welcome-char";
    span.style.setProperty("--i", String(index));
    span.setAttribute("aria-hidden", "true");
    span.textContent = char;
    emptyTitleEl.appendChild(span);
  });
}

function updateChatTitle() {
  if (!chatTitleEl || threadTitleInput) return;
  const tab = activeTab();
  const summary = currentSessionSummary();
  const raw =
    (tab ? tab.customTitle || tab.sessionName || tab.titleFallback : "") ||
    threadTitleFallback ||
    summary?.firstUserText ||
    "";
  const autoTitle =
    tab?.title && tab.title !== "新会话" && !/^会话\s*\d+$/.test(tab.title)
      ? tab.title
      : "";
  const hasTitle = Boolean(raw || autoTitle);
  const title = displayThreadTitle(raw || autoTitle || "新会话");
  chatTitleEl.textContent = hasTitle ? title : "";
  chatTitleEl.title = hasTitle ? `${title}（点击重命名）` : "";
  chatTitleEl.classList.toggle("hidden", !hasTitle);
}

function hideEmptyUi() {
  appEl?.classList.remove("is-empty");
  if (emptyStateEl) {
    emptyStateEl.hidden = false;
    emptyStateEl.classList.add("hidden");
  }
  if (chatInner) {
    chatInner.hidden = false;
    chatInner.classList.remove("hidden");
  }
  composerColumn?.classList.remove("composer-column-compact");
  chatStageSpacer?.classList.remove("chat-stage-spacer-active");
  updateJumpButton();
}

function showEmptyUi() {
  appEl?.classList.add("is-empty");
  if (emptyStateEl) {
    emptyStateEl.hidden = false;
    emptyStateEl.classList.remove("hidden");
  }
  if (chatInner) {
    chatInner.hidden = false;
    chatInner.classList.add("hidden");
  }
  composerColumn?.classList.add("composer-column-compact");
  chatStageSpacer?.classList.add("chat-stage-spacer-active");
  jumpBottomBtn?.classList.add("hidden");
  renderEmptyTitle();
  updateChatTitle();
}

function scrollToBottom(smooth = false) {
  if (!chatEl) return;
  if (smooth && !prefersReducedMotion()) {
    chatEl.scrollTo({ top: chatEl.scrollHeight, behavior: "smooth" });
  } else {
    chatEl.scrollTop = chatEl.scrollHeight;
  }
}

function updateJumpButton() {
  if (!jumpBottomBtn || !chatEl) return;
  const distance = chatEl.scrollHeight - chatEl.scrollTop - chatEl.clientHeight;
  stickToBottom = distance < 90;
  const isEmpty = appEl?.classList.contains("is-empty");
  jumpBottomBtn.classList.toggle("hidden", Boolean(isEmpty) || distance < 200);
}

chatEl?.addEventListener("scroll", updateJumpButton);
jumpBottomBtn?.addEventListener("click", () => {
  stickToBottom = true;
  scrollToBottom(true);
  jumpBottomBtn.classList.add("hidden");
});

// ---------------------------------------------------------------------------
// Collapsible Helper
// ---------------------------------------------------------------------------
function setCollapsibleOpen(el, open) {
  if (!el) return;
  el.classList.toggle("is-open", Boolean(open));
  el.setAttribute("aria-hidden", open ? "false" : "true");
  el.inert = !open;
}

// ---------------------------------------------------------------------------
// Agent Tabs
// ---------------------------------------------------------------------------
function makeTabId() {
  return `tab-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

function createTabRecord({
  id,
  title,
  kind,
  parentId,
  customTitle,
  sessionFile,
  sessionName,
  titleFallback,
  cwd,
  model,
  thinking,
  securityMode,
  queue,
  suspended,
  lastActiveAt,
  interrupted,
  updatedAt,
} = {}) {
  return {
    id: id || makeTabId(),
    title: title || "",
    kind: kind === "subagent" ? "subagent" : "chat",
    parentId: parentId || "",
    customTitle: customTitle || "",
    sessionName: sessionName || "",
    titleFallback: titleFallback || "",
    sessionFile: sessionFile || "",
    cwd: normalizeDirPath(cwd || ""),
    model: model || "",
    thinking: thinking === undefined ? "" : thinking,
    securityMode: normalizeSecurityMode(securityMode || DEFAULT_SECURITY_MODE),
    suspended: !!suspended,
    lastActiveAt: lastActiveAt || Date.now(),
    interrupted: !!interrupted,
    queue: queue && typeof queue === "object"
      ? {
          steering: Array.isArray(queue.steering) ? queue.steering : [],
          followUp: Array.isArray(queue.followUp) ? queue.followUp : [],
        }
      : { steering: [], followUp: [] },
    updatedAt: updatedAt || Math.floor(Date.now() / 1000),
    runtime: null,
    activeRun: false,
    status: "idle",
    subtitle: "",
    pendingUi: [],
  };
}

function normalizeDirPath(dirPath) {
  const raw = String(dirPath || "").trim();
  if (!raw) return "";
  if (raw === "/") return "/";
  return raw.replace(/\/+$/, "");
}

function loadPinnedProjects() {
  try {
    const raw = localStorage.getItem(PROJECTS_KEY);
    const parsed = JSON.parse(raw || "[]");
    if (Array.isArray(parsed)) {
      return [...new Set(parsed.map(normalizeDirPath).filter(Boolean))];
    }
  } catch (_) {}
  return [];
}

function savePinnedProjects() {
  try {
    localStorage.setItem(PROJECTS_KEY, JSON.stringify(pinnedProjects));
  } catch (_) {}
}

function loadStoredSet(key) {
  try {
    const raw = localStorage.getItem(key);
    const parsed = JSON.parse(raw || "[]");
    if (Array.isArray(parsed)) {
      return new Set(parsed.filter((item) => typeof item === "string" && item.trim().length > 0));
    }
  } catch (_) {}
  return new Set();
}

function saveStoredSet(key, set) {
  try {
    localStorage.setItem(key, JSON.stringify([...set]));
  } catch (_) {}
}

function rememberPinnedProject(dir) {
  const norm = normalizeDirPath(dir);
  if (!norm) return;
  if (archivedProjects.delete(norm)) {
    saveStoredSet(ARCHIVED_PROJECTS_KEY, archivedProjects);
  }
  if (!pinnedProjects.includes(norm)) {
    pinnedProjects = [norm, ...pinnedProjects];
    savePinnedProjects();
  }
}

function removePinnedProject(dir) {
  const norm = normalizeDirPath(dir);
  pinnedProjects = pinnedProjects.filter((p) => p !== norm);
  savePinnedProjects();
  renderSidebar();
}

function displayThreadTitle(text) {
  return String(text || "").replace(/^线程\s*(\d+)$/, "会话 $1");
}

function effectiveTabCwd(tab) {
  return normalizeDirPath(tab?.cwd || "");
}

function tabTitle(tab) {
  return displayThreadTitle(
    tab?.customTitle ||
      tab?.sessionName ||
      tab?.titleFallback ||
      tab?.title ||
      "新会话"
  );
}

function findTab(id) {
  return piTabs.find((tab) => tab.id === id) || null;
}

function activeTab() {
  return findTab(activeTabId);
}

function renderSidebar() {
  renderComposerWorkspacePicker();
  if (!codexSidebar) return;
  const active = activeTab();
  codexSidebar.render({
    projects: pinnedProjects,
    archivedProjects,
    archivedSessions,
    tabs: piTabs,
    sessions: piSessions,
    activeTabId,
    activeSessionFile: pi.state?.sessionFile || active?.sessionFile || "",
    activeCwd: effectiveTabCwd(active),
    activePage: currentPage,
    settingsPanel: lastSettingsPanel,
    inspectorOpen,
    inspectorTab,
  });
}

function renderTabs() {
  renderSidebar();
}
function persistTabs() {
  if (!tabsReady) return;
  try {
    localStorage.setItem(
      TABS_KEY,
      JSON.stringify({
        activeId: activeTabId,
        tabs: piTabs.map((tab) => ({
          id: tab.id,
          title: tab.title,
          kind: tab.kind,
          parentId: tab.parentId,
          customTitle: tab.customTitle,
          sessionFile: tab.sessionFile,
          sessionName: tab.sessionName,
          titleFallback: tab.titleFallback,
          cwd: tab.cwd,
          model: tab.model,
          thinking: tab.thinking,
          securityMode: normalizeSecurityMode(tab.securityMode),
          queue: tab.queue,
          interrupted: !!tab.interrupted,
          suspended: !!tab.suspended,
          lastActiveAt: tab.lastActiveAt,
          updatedAt: tab.updatedAt,
        })),
      })
    );
  } catch (_) {}
}

function initTabs() {
  tabsReady = true;
  let saved = null;
  try {
    saved = JSON.parse(localStorage.getItem(TABS_KEY) || "null");
  } catch (_) {}

  const records = Array.isArray(saved?.tabs) ? saved.tabs : [];
  for (const [index, raw] of records.entries()) {
    if (!raw || !raw.id || findTab(raw.id)) continue;
    piTabs.push(
      createTabRecord({
        ...raw,
        title: displayThreadTitle(raw.title) || `会话 ${index + 1}`,
        cwd: raw.cwd || "",
        model: raw.model || piSettings.model,
        thinking: raw.thinking ?? piSettings.thinking,
      })
    );
  }

  if (!piTabs.length) {
    piTabs.push(
      createTabRecord({
        title: "会话 1",
        sessionFile: piSettings.sessionFile || "",
        cwd: "",
        model: piSettings.model,
        thinking: piSettings.thinking,
      })
    );
  }

  activeTabId = piTabs.some((tab) => tab.id === saved?.activeId)
    ? saved.activeId
    : piTabs[0].id;
  CURRENT_TAB_ID = activeTabId;
  const active = activeTab();
  piSettings.sessionFile = active?.sessionFile || "";
  piSettings.cwd = active?.cwd || "";
  if (active?.model) piSettings.model = active.model;
  if (active?.thinking) piSettings.thinking = active.thinking;
  threadTitleFallback = active?.titleFallback || "";

  persistTabs();
}

function snapshotActiveTab() {
  const tab = activeTab();
  if (!tab) return;
  tab.lastActiveAt = Date.now();
  tab.runtime = {
    connected: pi.connected,
    pid: pi.pid,
    state: pi.state,
    models: pi.models,
    levels: pi.levels,
    stderr: pi.stderr,
    historyLoaded: pi.historyLoaded,
  };
  tab.sessionFile =
    pi.state?.sessionFile || piSettings.sessionFile || tab.sessionFile;
  tab.sessionName = pi.state?.sessionName || tab.sessionName;
  tab.titleFallback = threadTitleFallback || tab.titleFallback;
  tab.model =
    piSettings.model || piModelKey(pi.state?.model) || tab.model || "";
  tab.thinking = piSettings.thinking ?? tab.thinking ?? "";
  tab.activeRun = !!(piRun.active || streaming);
  tab.queue = {
    steering: [...piQueue.steering],
    followUp: [...piQueue.followUp],
  };
  if (tab.activeRun) {
    tab.status = "streaming";
    tab.subtitle = "";
  } else if (tab.pendingUi.length || piUiActive) {
    tab.status = "busy";
    tab.subtitle = "等待输入";
  } else if (tab.status === "streaming" || tab.status === "busy") {
    tab.status = pi.connected ? "ok" : "idle";
    tab.subtitle = "";
  }
}

function resetTransientTabState() {
  if (piUiActive) {
    const request = piUiActive;
    const owner = findTab(request.tabId) || activeTab();
    if (owner) owner.pendingUi.push(request);
    piUiActive = null;
    piUiModalController?.close();
  }
  piUiQueue.length = 0;
  clearTimeout(piRun.abortTimer);
  piRun.active = false;
  piRun.msg = null;
  piRun.statusEl = null;
  piRun.abortTimer = null;
  piRun.preRenderedUser = false;
  streaming = false;
  piTools.clear();
  piExtStatuses.clear();
  renderExtensionStatus();
  piQueue = { steering: [], followUp: [] };
  renderQueue();
  piStats = null;
  piCommands = [];
  piCommandsLoading = false;
  clearPiRunStatus();
  resetSendButton();
  attachments.clear();
  commandPalette.close();
  modelPickerModal.close();
}

function applyTabRuntime(tab) {
  CURRENT_TAB_ID = tab.id;
  const runtime = tab.runtime;
  pi.connected = !!runtime?.connected;
  pi.connecting = false;
  pi.stopping = false;
  pi.pid = runtime?.pid ?? null;
  pi.state = runtime?.state ?? null;
  pi.models = runtime?.models || [];
  pi.levels = runtime?.levels || [];
  pi.stderr = runtime?.stderr || "";
  pi.historyLoaded = false;
  piSettings.sessionFile = tab.sessionFile || "";
  piSettings.cwd = tab.cwd || "";
  if (tab.model) piSettings.model = tab.model;
  if (tab.thinking !== undefined) piSettings.thinking = tab.thinking;
  piQueue = {
    steering: Array.isArray(tab.queue?.steering) ? [...tab.queue.steering] : [],
    followUp: Array.isArray(tab.queue?.followUp) ? [...tab.queue.followUp] : [],
  };
  renderQueue();
  threadTitleFallback = tab.titleFallback || "";
}

function syncActiveTabFromPi() {
  const tab = activeTab();
  if (!tab) return;
  tab.sessionFile =
    pi.state?.sessionFile || piSettings.sessionFile || tab.sessionFile;
  tab.sessionName = pi.state?.sessionName || tab.sessionName;
  tab.titleFallback = threadTitleFallback || tab.titleFallback;
  tab.model =
    piSettings.model || piModelKey(pi.state?.model) || tab.model || "";
  tab.thinking = piSettings.thinking ?? tab.thinking ?? "";
  tab.runtime = {
    connected: pi.connected,
    pid: pi.pid,
    state: pi.state,
    models: pi.models,
    levels: pi.levels,
    stderr: pi.stderr,
    historyLoaded: pi.historyLoaded,
  };
  if (!tab.activeRun && tab.status !== "error" && tab.status !== "busy") {
    tab.status = "idle";
    tab.subtitle = "";
  }
  savePiSettings();
  persistTabs();
  updateChatTitle();
}

function noteActivePiRecord(record) {
  const tab = activeTab();
  if (!tab) return;
  switch (record.type) {
    case "agent_start":
      tab.activeRun = true;
      tab.status = "streaming";
      tab.subtitle = "";
      break;
    case "agent_settled":
      tab.activeRun = false;
      if (tab.status !== "error") tab.status = "idle";
      tab.subtitle = "";
      syncActiveTabFromPi();
      break;
    case "auto_retry_end":
      if (!record.success) {
        tab.status = "error";
      }
      break;
    case "extension_error":
      tab.status = "error";
      break;
    case "extension_ui_request":
      if (
        record.method === "select" ||
        record.method === "confirm" ||
        record.method === "input" ||
        record.method === "editor"
      ) {
        tab.status = "busy";
        tab.subtitle = "等待输入";
      }
      break;
    case "session_info_changed":
      tab.sessionName = record.name || "";
      tab.titleFallback = threadTitleFallback || tab.titleFallback;
      syncActiveTabFromPi();
      break;
    case "thinking_level_changed":
      tab.thinking = record.level || "";
      persistTabs();
      break;
    default:
      break;
  }
}

function handleBackgroundPiEvent(tabId, record) {
  const tab = findTab(tabId);
  if (!tab || !record) return;
  tab.lastActiveAt = Date.now();
  recordPiEvent(record, tabId);
  switch (record.type) {
    case "agent_start":
      tab.activeRun = true;
      tab.interrupted = true;
      tab.status = "streaming";
      tab.subtitle = "";
      break;
    case "agent_end":
    case "agent_settled":
      tab.activeRun = false;
      tab.interrupted = false;
      tab.status = tab.status === "error" ? "error" : "ok";
      tab.subtitle = "";
      break;
    case "auto_retry_end":
      if (!record.success) tab.status = "error";
      break;
    case "extension_error":
      tab.status = "error";
      break;
    case "extension_ui_request":
      if (
        record.method === "select" ||
        record.method === "confirm" ||
        record.method === "input" ||
        record.method === "editor"
      ) {
        tab.pendingUi.push({ ...record, tabId });
        tab.status = "busy";
        tab.subtitle = "等待输入";
      }
      break;
    case "session_info_changed":
      tab.sessionName = record.name || "";
      persistTabs();
      break;
    case "thinking_level_changed":
      tab.thinking = record.level || "";
      persistTabs();
      break;
    default:
      return;
  }
  persistTabs();
}

async function switchTab(id, { force = false } = {}) {
  if (!tabsReady) return;
  const target = findTab(id);
  if (!target || target.id === activeTabId) {
    return;
  }
  if (!force && pi.connecting) {
    toast("内置引擎初始化中，请稍候再切换。", "warning");
    return;
  }

  const token = ++tabSwitchToken;
  snapshotActiveTab();
  resetTransientTabState();
  setSecurityModeMenuOpen(false);

  activeTabId = target.id;
  target.lastActiveAt = Date.now();
  applyTabRuntime(target);
  clearChatUi();
  threadTitleFallback = target.titleFallback || "";
  pi.historyLoaded = false;
  target.subtitle = target.pendingUi.length ? "等待输入" : "";
  if (!target.activeRun && target.status === "ok" && !target.pendingUi.length) {
    target.status = "idle";
  }
  const targetDir = effectiveTabCwd(target);
  if (targetDir) {
    updateWorkspaceChrome(targetDir);
    codexInspector?.setRootDir(targetDir).catch(() => {});
  } else {
    updateWorkspaceChrome("");
    updateGitChrome(null);
    codexInspector?.setRootDir("").catch(() => {});
  }
  updateChatTitle();
  renderPiSettings();
  renderModelDisplay();
  updateComposerControls();
  persistTabs();

  if (!pi.connected) {
    const needsEngine = Boolean(
      target.sessionFile ||
        target.activeRun ||
        target.pendingUi.length ||
        target.queue?.steering?.length ||
        target.queue?.followUp?.length
    );
    if (!needsEngine) {
      target.status = "idle";
      target.subtitle = "";
      showEmptyUi();
      setPiStatus("idle", targetDir ? "未启动" : "未选择工作目录");
      renderPiSettings();
      renderModelDisplay();
      updateComposerControls();
      persistTabs();
      return;
    }
    setPiStatus("busy", "初始化中…");
    showEmptyUi();
    await connectPi({ restoreHistory: true });
    if (token !== tabSwitchToken) return;
    target.status = pi.connected ? "idle" : "error";
    persistTabs();
    return;
  }

  try {
    pi.state = (await piRequest({ type: "get_state" })) || pi.state;
  } catch (_) {
    pi.connected = false;
  }
  if (token !== tabSwitchToken) return;

  if (!pi.connected) {
    await connectPi({ restoreHistory: true });
    if (token !== tabSwitchToken) return;
    target.status = pi.connected ? "idle" : "error";
    persistTabs();
    return;
  }

  await restorePiHistory();
  if (token !== tabSwitchToken) return;
  setPiStatus("ok", "运行中");
  renderPiSettings();
  renderModelDisplay();
  updateComposerControls();
  if (target.activeRun) {
    streaming = true;
    piRun.active = true;
    setSendStop();
    setPiRunStatus("Pi 正在后台运行…");
  } else {
    streaming = false;
    resetSendButton();
  }
  syncActiveTabFromPi();
  if (historyOpen) refreshHistoryPanel();
  if (target.pendingUi.length) {
    piUiQueue.push(...target.pendingUi.splice(0));
    showNextPiUi();
  }
}

async function createAgentTab({
  cwd = null,
  sessionFile = "",
  sessionName = "",
  titleFallback = "",
  kind = "chat",
  title = "",
  parentId = "",
} = {}) {
  setPage("chat");
  if (pi.connecting) {
    toast("内置引擎初始化中，请稍候。", "warning");
    return null;
  }
  const dir = normalizeDirPath(cwd || "");
  if (dir) rememberPinnedProject(dir);
  const tab = createTabRecord({
    title: title || `会话 ${piTabs.length + 1}`,
    kind,
    parentId,
    cwd: dir,
    sessionFile,
    sessionName,
    titleFallback,
    model: piSettings.model,
    thinking: piSettings.thinking,
  });
  piTabs.push(tab);
  persistTabs();
  await switchTab(tab.id);
  return tab;
}

async function suspendTabProcess(tab) {
  if (!tab || tab.id === activeTabId) return false;
  if (tab.activeRun || tab.status === "streaming" || tab.pendingUi?.length) return false;
  if (tab.queue?.steering?.length || tab.queue?.followUp?.length) return false;
  if (!tab.runtime?.connected) return false;
  tab.suspending = true;
  await invoke("pi_stop", { tabId: tab.id }).catch(() => {});
  tab.suspending = false;
  tab.runtime = null;
  tab.suspended = true;
  tab.status = "idle";
  tab.subtitle = "已休眠";
  persistTabs();
  return true;
}

async function suspendIdleTabs() {
  if (piSettings.autoSuspendIdle === false || pi.connecting) return;
  const cutoff = Date.now() - 10 * 60 * 1000;
  let count = 0;
  for (const tab of piTabs) {
    if (tab.id === activeTabId || (tab.lastActiveAt || 0) > cutoff) continue;
    if (await suspendTabProcess(tab)) count += 1;
  }
  if (count) toast(`已休眠 ${count} 个后台会话，释放内存`, "info", 2600);
}

async function suspendBackgroundTabs() {
  let count = 0;
  for (const tab of piTabs) {
    if (await suspendTabProcess(tab)) count += 1;
  }
  toast(count ? `已休眠 ${count} 个后台会话` : "没有可休眠的后台会话", "info", 2200);
}

let threadCreationPromise = null;

async function createThreadInProject(dir) {
  if (threadCreationPromise) return threadCreationPromise;
  threadCreationPromise = (async () => {
    setPage("chat");
    const targetDir = normalizeDirPath(dir || "");
    if (targetDir) rememberPinnedProject(targetDir);

    const cur = activeTab();
    const curDir = effectiveTabCwd(cur);
    const curIsEmpty =
      cur &&
      !streaming &&
      !piRun.active &&
      !cur.activeRun &&
      !chatInner?.querySelector(".msg, .tool-calls") &&
      curDir === targetDir;

    if (curIsEmpty) {
      typedInput.focus();
      renderSidebar();
      return;
    }

    await createAgentTab({ cwd: targetDir });
  })();
  try {
    await threadCreationPromise;
  } finally {
    threadCreationPromise = null;
  }
}

async function createWorktreeThread() {
  const root = effectiveTabCwd(activeTab());
  if (!root) {
    toast("请先选择工作目录", "error");
    return;
  }
  const name = `task-${Date.now().toString(36)}`;
  try {
    const result = await invoke("worktree_create", { root, name });
    if (!result?.path) throw new Error("未返回 worktree 路径");
    rememberPinnedProject(result.path);
    await createAgentTab({
      cwd: result.path,
      title: `隔离 ${name}`,
    });
    toast(`已在 ${result.branch} 创建隔离 worktree`, "success", 3200);
  } catch (error) {
    toast(`创建隔离 worktree 失败：${errorText(error)}`, "error", 3600);
  }
}

async function delegateToSubagent() {
  const task = typedInput.getValue().trim();
  if (!task) {
    toast("请先在输入框写下子任务目标", "warning");
    return;
  }
  const root = effectiveTabCwd(activeTab());
  if (!root) {
    toast("请先选择工作目录", "error");
    return;
  }
  const parentId = activeTabId;
  const name = `sub-${Date.now().toString(36)}`;
  try {
    const result = await invoke("worktree_create", { root, name });
    if (!result?.path) throw new Error("未返回 worktree 路径");
    rememberPinnedProject(result.path);
    const tab = await createAgentTab({
      cwd: result.path,
      title: `子任务 ${name}`,
      kind: "subagent",
      parentId,
    });
    if (!tab) return;
    typedInput.setValue(
      `你是子任务代理，在独立 worktree 中完成以下任务。只修改当前 worktree，完成后给出摘要、变更文件与验证结果。\n\n${task}`
    );
    updateSendEnabled();
    typedInput.focus();
    await sendPi();
    toast(`已把任务交给子代理 · ${result.branch}`, "success", 3200);
  } catch (error) {
    toast(`创建子代理失败：${errorText(error)}`, "error", 3600);
  }
}

async function collectSubagentResults() {
  const parent = activeTab();
  if (!parent) return;
  const children = piTabs.filter((tab) => tab.parentId === parent.id);
  if (!children.length) {
    toast("当前会话没有子任务", "info");
    return;
  }
  const parts = [];
  for (const child of children) {
    try {
      const data = await invoke("pi_request", {
        tabId: child.id,
        command: { type: "get_last_assistant_text" },
      });
      const text = String(data?.data?.text || data?.text || "").trim();
      if (text) parts.push(`## ${tabTitle(child)}\n${text}`);
    } catch (_) {
      // A child that was never started has no last message; skip it.
    }
  }
  if (!parts.length) {
    toast("子任务还没有可汇总的结果", "info");
    return;
  }
  typedInput.setValue(`以下是从子代理汇总的结果，请评估、合并或继续追问：\n\n${parts.join("\n\n")}`);
  typedInput.focus();
  updateSendEnabled();
  toast(`已汇总 ${parts.length} 个子任务结果`, "success", 2400);
}

async function openSessionFromSidebar(session, { inNewTab = false } = {}) {
  if (!session?.path) return;
  setPage("chat");

  const existingTab = piTabs.find((t) => t.sessionFile === session.path);
  if (existingTab) {
    await switchTab(existingTab.id);
    return;
  }

  const sessCwd = normalizeDirPath(session.cwd || "");
  if (sessCwd) rememberPinnedProject(sessCwd);

  const cur = activeTab();
  const curCwd = effectiveTabCwd(cur);
  const curIsBlank = Boolean(
    cur && !cur.sessionFile && !streaming && !piRun.active && !cur.activeRun
  );
  const sameDir = !sessCwd || sessCwd === curCwd;
  if (
    !inNewTab &&
    curIsBlank &&
    !pi.connected &&
    !pi.connecting &&
    sameDir
  ) {
    cur.cwd = sessCwd || curCwd;
    cur.sessionFile = session.path;
    cur.sessionName = session.name || "";
    cur.titleFallback = session.firstUserText || "";
    piSettings.sessionFile = session.path;
    if (cur.cwd) {
      piSettings.cwd = cur.cwd;
      updateWorkspaceChrome(cur.cwd);
      codexInspector?.setRootDir(cur.cwd).catch(() => {});
    }
    persistTabs();
    clearChatUi();
    await connectPi({ restoreHistory: true });
    return;
  }

  const canSwitchInPlace =
    !inNewTab &&
    pi.connected &&
    !streaming &&
    !piRun.active &&
    sameDir;

  if (canSwitchInPlace) {
    await switchPiSession(session.path);
    return;
  }

  await createAgentTab({
    cwd: sessCwd || curCwd,
    sessionFile: session.path,
    sessionName: session.name || "",
    titleFallback: session.firstUserText || "",
  });
}

async function closeAgentTab(id, { silent = false } = {}) {
  const index = piTabs.findIndex((tab) => tab.id === id);
  if (index < 0) return;
  if (piTabs.length <= 1) {
    if (!silent) toast("至少保留一个会话标签。", "warning");
    return;
  }
  if (id === activeTabId && pi.connecting) {
    if (!silent) toast("内置引擎初始化中，请稍候再关闭。", "warning");
    return;
  }

  const wasActive = id === activeTabId;
  const tab = piTabs[index];
  if (wasActive) {
    pi.stopping = true;
    piUiQueue.length = 0;
    if (piUiActive) {
      piUiActive = null;
      piUiModalController?.close();
    }
  }
  if (wasActive || tab.runtime?.connected) {
    await invoke("pi_stop", { tabId: id }).catch(() => {});
  }
  piTabs.splice(index, 1);
  if (wasActive) {
    activeTabId = null;
    CURRENT_TAB_ID = "";
  }
  persistTabs();

  if (wasActive) {
    const next = piTabs[Math.min(index, piTabs.length - 1)];
    await switchTab(next.id, { force: true });
  }
  if (!silent) toast("已关闭会话标签", "info", 1600);
}

function renameAgentTab(id, title) {
  const tab = findTab(id);
  if (!tab) return;
  const value = String(title || "").trim();
  if (!value) return;
  tab.customTitle = value;
  tab.title = value;
  persistTabs();
  if (id === activeTabId) {
    updateChatTitle();
    if (pi.connected) {
      piRequest({ type: "set_session_name", name: value }).catch(() => {});
    }
  }
}

// ---------------------------------------------------------------------------
// Markdown & Streaming Renderer
// ---------------------------------------------------------------------------
marked.setOptions({ breaks: true, gfm: true });

function renderMarkdown(text) {
  const html = marked.parse(text);
  return DOMPurify.sanitize(html, { USE_PROFILES: { html: true } });
}

function enhanceMarkdownDom(body) {
  for (const pre of body.querySelectorAll("pre")) {
    const code = pre.querySelector("code");
    if (!code) continue;
    if (pre.parentElement?.classList.contains("code-card")) continue;

    const langMatch = /language-([\w+#-]+)/.exec(code.className || "");
    const lang = langMatch ? langMatch[1] : "text";
    const text = code.textContent.replace(/\n$/, "");

    const card = document.createElement("div");
    card.className = "code-card";
    const head = document.createElement("div");
    head.className = "code-card-head";

    const langLabel = document.createElement("span");
    langLabel.className = "code-card-lang";
    langLabel.textContent = lang;

    const copyBtn = document.createElement("button");
    copyBtn.type = "button";
    copyBtn.className = "code-card-copy tactile";
    copyBtn.title = "复制代码";
    copyBtn.setAttribute("aria-label", "复制代码");
    copyBtn.innerHTML = iconSvg("copy", { size: 12 });
    copyBtn.addEventListener("click", async () => {
      try {
        await copyText(text);
        copyBtn.classList.add("is-copied");
        copyBtn.innerHTML = iconSvg("check", { size: 12 });
        window.setTimeout(() => {
          copyBtn.classList.remove("is-copied");
          copyBtn.innerHTML = iconSvg("copy", { size: 12 });
        }, 1400);
      } catch (_) {}
    });

    head.append(langLabel, copyBtn);
    pre.parentNode.insertBefore(card, pre);
    card.append(head, pre);
  }

  for (const table of body.querySelectorAll("table")) {
    if (table.parentElement?.classList.contains("md-table-wrap")) continue;
    const wrap = document.createElement("div");
    wrap.className = "md-table-wrap";
    table.parentNode.insertBefore(wrap, table);
    wrap.appendChild(table);
  }
}

function splitMarkdownBlocks(text) {
  if (!text) return [];
  const lines = text.split("\n");
  const blocks = [];
  let start = 0;
  let fenceChar = "";
  let fenceLength = 0;
  let blockIsList = false;
  let blockIsQuote = false;

  const isBlank = (line) => line.trim().length === 0;
  const isListLine = (line) => /^ {0,3}(?:[-+*]|\d+[.)])\s/.test(line);
  const isQuoteLine = (line) => /^ {0,3}>/.test(line);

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
      if (nextNonBlank >= lines.length) break;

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
        if (chunk.trim().length > 0) blocks.push(chunk);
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
  if (tail.trim().length > 0) blocks.push(tail);
  return blocks;
}

function renderBlocksInto(body, blockEls, text) {
  const blocks = splitMarkdownBlocks(text);
  while (blockEls.length > blocks.length) {
    const el = blockEls.pop();
    el.remove();
  }
  for (let i = 0; i < blocks.length; i++) {
    const existing = blockEls[i];
    if (existing && existing.dataset.source === blocks[i]) continue;
    const el = document.createElement("div");
    el.dataset.source = blocks[i];
    el.innerHTML = renderMarkdown(blocks[i]);
    enhanceMarkdownDom(el);
    if (existing) {
      existing.replaceWith(el);
      blockEls[i] = el;
    } else {
      body.appendChild(el);
      blockEls[i] = el;
    }
  }
  return blockEls;
}

// ---------------------------------------------------------------------------
// Message UI Components (MIMI Editorial Layout + Smooth Collapsibles)
// ---------------------------------------------------------------------------
function makeCopyButton(text, label) {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.className = "msg-meta-btn tactile";
  btn.title = label;
  btn.setAttribute("aria-label", label);
  btn.innerHTML = iconSvg("copy", { size: 11 });
  btn.addEventListener("click", async () => {
    try {
      await copyText(text);
      btn.classList.add("is-copied");
      btn.innerHTML = iconSvg("check", { size: 11 });
      window.setTimeout(() => {
        btn.classList.remove("is-copied");
        btn.innerHTML = iconSvg("copy", { size: 11 });
      }, 1400);
    } catch (_) {}
  });
  return btn;
}

function addUserMessage(content, createdAt, images = []) {
  hideEmptyUi();
  const wrap = document.createElement("div");
  wrap.className = "msg msg-user";

  if (images.length) {
    const grid = document.createElement("div");
    grid.className = "user-images";
    for (const image of images) {
      const img = document.createElement("img");
      img.className = "user-image";
      img.alt = image.name || "图片";
      img.src =
        image.previewUrl ||
        (image.data ? `data:${image.mimeType};base64,${image.data}` : "");
      img.loading = "lazy";
      grid.appendChild(img);
    }
    wrap.appendChild(grid);
  }

  if (content) {
    const bubble = document.createElement("div");
    bubble.className = "user-bubble selectable";
    bubble.textContent = content;
    wrap.appendChild(bubble);
  }

  const meta = document.createElement("div");
  meta.className = "msg-meta";
  const time = document.createElement("span");
  time.className = "msg-meta-time";
  time.textContent = formatTime(createdAt);
  meta.append(time, makeCopyButton(content || "[图片]", "复制这条消息"));
  wrap.appendChild(meta);

  chatInner.appendChild(wrap);
  if (!threadTitleFallback && content) {
    threadTitleFallback = content.replace(/\s+/g, " ").trim().slice(0, 40);
    const tab = activeTab();
    if (tab && !tab.titleFallback) tab.titleFallback = threadTitleFallback;
    if (tab) {
      persistTabs();
    }
  }
  updateChatTitle();
  if (stickToBottom) scrollToBottom();
  updateJumpButton();
  return wrap;
}

function createAssistantFrame(modelId) {
  hideEmptyUi();
  const wrap = document.createElement("div");
  wrap.className = "msg msg-assistant";

  const head = document.createElement("div");
  head.className = "msg-assistant-head";
  head.title = modelId || "";

  const mark = createFamilyMark(modelId || "", { size: 20 });
  const name = document.createElement("span");
  name.className = "model-name";
  name.textContent = modelShortName(modelId);
  const pulse = document.createElement("span");
  pulse.className = "pulse-dot";
  pulse.innerHTML =
    '<span class="pulse-dot-ring"></span><span class="pulse-dot-core"></span>';
  head.append(mark, name, pulse);

  // Smooth Collapsible Reasoning Block
  const thinkingBlock = document.createElement("div");
  thinkingBlock.className = "thinking-block hidden";
  const thinkingToggle = document.createElement("button");
  thinkingToggle.type = "button";
  thinkingToggle.className = "thinking-toggle";
  thinkingToggle.setAttribute("aria-expanded", "false");
  thinkingToggle.innerHTML = `
    <span class="thinking-chevron">${iconSvg("chevronRight", { size: 10 })}</span>
    <span class="thinking-label shimmer-label">正在思考</span>
    <span class="thinking-duration num hidden"></span>
    <span class="thinking-preview"></span>
  `;
  const thinkingCollapse = document.createElement("div");
  thinkingCollapse.className = "collapsible";
  thinkingCollapse.setAttribute("aria-hidden", "true");
  thinkingCollapse.inert = true;
  const thinkingCollapseInner = document.createElement("div");
  thinkingCollapseInner.className = "collapsible-inner";
  const thinkingBodyWrap = document.createElement("div");
  thinkingBodyWrap.className = "thinking-body-wrap";
  const thinkingText = document.createElement("div");
  thinkingText.className = "thinking-text";
  thinkingBodyWrap.appendChild(thinkingText);
  thinkingCollapseInner.appendChild(thinkingBodyWrap);
  thinkingCollapse.appendChild(thinkingCollapseInner);
  thinkingBlock.append(thinkingToggle, thinkingCollapse);

  let thinkingOpen = false;
  const setThinkingOpen = (next) => {
    thinkingOpen = Boolean(next);
    thinkingBlock.classList.toggle("is-open", thinkingOpen);
    thinkingToggle.setAttribute("aria-expanded", thinkingOpen ? "true" : "false");
    setCollapsibleOpen(thinkingCollapse, thinkingOpen);
  };
  thinkingToggle.addEventListener("click", () => setThinkingOpen(!thinkingOpen));

  const toolGroup = createToolGroup();

  const body = document.createElement("div");
  body.className = "msg-assistant-body md md-streaming";

  const working = document.createElement("div");
  working.className = "working-row hidden";
  working.innerHTML = `
    <span class="working-row-icon working-spinner" aria-hidden="true"></span>
    <span class="working-label shimmer-label">工作中</span>
    <span class="working-time num">0.0s</span>
  `;

  const error = document.createElement("div");
  error.className = "msg-error hidden";

  const meta = document.createElement("div");
  meta.className = "msg-meta hidden";

  wrap.append(head, thinkingBlock, toolGroup.wrap, body, working, error, meta);
  chatInner.appendChild(wrap);
  if (stickToBottom) scrollToBottom();
  updateJumpButton();

  return {
    wrap,
    head,
    name,
    pulse,
    thinkingBlock,
    thinkingLabel: thinkingToggle.querySelector(".thinking-label"),
    thinkingDuration: thinkingToggle.querySelector(".thinking-duration"),
    thinkingPreview: thinkingToggle.querySelector(".thinking-preview"),
    thinkingText,
    setThinkingOpen,
    toolGroup,
    body,
    working,
    workingTime: working.querySelector(".working-time"),
    error,
    meta,
  };
}

function addAssistantError(text) {
  hideEmptyUi();
  const wrap = document.createElement("div");
  wrap.className = "msg msg-assistant";
  const err = document.createElement("div");
  err.className = "msg-error";
  err.textContent = text;
  wrap.appendChild(err);
  chatInner.appendChild(wrap);
  if (stickToBottom) scrollToBottom();
  updateJumpButton();
}

function formatWorkingDuration(seconds) {
  if (!Number.isFinite(seconds)) return "—";
  if (seconds < 1) return `${Math.round(seconds * 1000)} ms`;
  if (seconds < 60) return `${seconds.toFixed(1)} s`;
  const total = Math.round(seconds);
  return `${Math.floor(total / 60)}m ${total % 60}s`;
}

function startWorkingRow(ui, startedAt) {
  if (!ui?.working) return;
  stopWorkingRow(ui);
  ui.workingStopped = false;
  ui.workingStartedAt = startedAt && startedAt > 0 ? startedAt : performance.now();
  ui.workingVisibleTimer = window.setTimeout(() => {
    if (!ui.working || ui.workingStopped) return;
    ui.working.classList.remove("hidden");
    const tick = () => {
      if (!ui.working || !ui.workingTime) return;
      ui.workingTime.textContent = formatWorkingDuration(
        Math.max(0, (performance.now() - ui.workingStartedAt) / 1000)
      );
    };
    tick();
    ui.workingTicker = window.setInterval(tick, 500);
  }, 350);
}

function stopWorkingRow(ui) {
  if (!ui) return;
  ui.workingStopped = true;
  window.clearTimeout(ui.workingVisibleTimer);
  window.clearInterval(ui.workingTicker);
  ui.workingVisibleTimer = 0;
  ui.workingTicker = 0;
  ui.working?.classList.add("hidden");
}

function lastThinkingLine(text) {
  const lines = String(text || "")
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
  return lines.length ? lines[lines.length - 1].slice(0, 160) : "";
}

function applyThinkingState(ui, { text, live, seconds }) {
  if (!text) return;
  ui.thinkingBlock.classList.remove("hidden");
  ui.thinkingText.textContent = text;
  if (live) {
    ui.thinkingLabel.textContent = "正在思考";
    ui.thinkingLabel.classList.add("shimmer-label");
    ui.thinkingDuration.textContent = "";
    ui.thinkingDuration.classList.add("hidden");
    ui.thinkingPreview.textContent = lastThinkingLine(text);
  } else {
    ui.thinkingLabel.textContent = "思考过程";
    ui.thinkingLabel.classList.remove("shimmer-label");
    const show = seconds > 0;
    ui.thinkingDuration.textContent = show ? `${seconds.toFixed(1)}s` : "";
    ui.thinkingDuration.classList.toggle("hidden", !show);
    ui.thinkingPreview.textContent = "";
  }
}

function setAssistantMeta(ui, text, details, { interrupted = false, limit = false } = {}) {
  ui.meta.innerHTML = "";
  if (text) ui.meta.appendChild(makeCopyButton(text, "复制回答"));
  if (limit) {
    const pill = document.createElement("span");
    pill.className = "msg-pill";
    pill.textContent = "达到输出上限";
    ui.meta.appendChild(pill);
  }
  if (interrupted) {
    const stopped = document.createElement("span");
    stopped.className = "msg-stopped";
    stopped.textContent = "已停止";
    ui.meta.appendChild(stopped);
  }
  if (details) {
    const span = document.createElement("span");
    span.className = "msg-usage num";
    span.textContent = details;
    ui.meta.appendChild(span);
  }
  ui.meta.classList.toggle("hidden", !text && !details && !limit && !interrupted);
}

// ---------------------------------------------------------------------------
// Codex Shell: Left Sidebar, Right Inspector, Topbar Menus, Git & Skills
// ---------------------------------------------------------------------------
function clampPaneWidth(value, min, max, fallback) {
  const n = Number(value);
  if (!Number.isFinite(n)) return fallback;
  return Math.min(max, Math.max(min, Math.round(n)));
}

function applyPaneWidths() {
  try {
    const sbW = clampPaneWidth(localStorage.getItem(SIDEBAR_WIDTH_KEY), 216, 380, 264);
    const inspW = clampPaneWidth(localStorage.getItem(INSPECTOR_WIDTH_KEY), 260, 540, 340);
    appEl?.style.setProperty("--codex-sidebar-width", `${sbW}px`);
    appEl?.style.setProperty("--codex-inspector-width", `${inspW}px`);
  } catch (_) {}
}

function setupPaneResizer({
  resizerEl,
  cssVar,
  storageKey,
  min,
  max,
  side,
  defaultValue,
  label,
}) {
  if (!resizerEl || !appEl) return;
  let dragging = false;
  let storedWidth = null;
  try {
    storedWidth = localStorage.getItem(storageKey);
  } catch (_) {}
  let currentWidth = clampPaneWidth(
    storedWidth,
    min,
    max,
    defaultValue
  );

  const syncResizerA11y = () => {
    resizerEl.setAttribute("aria-valuemin", String(min));
    resizerEl.setAttribute("aria-valuemax", String(max));
    resizerEl.setAttribute("aria-valuenow", String(currentWidth));
    resizerEl.setAttribute("aria-valuetext", `${label}宽度 ${currentWidth} 像素`);
  };

  const setWidth = (value, { persist = false } = {}) => {
    currentWidth = clampPaneWidth(value, min, max, defaultValue);
    appEl.style.setProperty(cssVar, `${currentWidth}px`);
    syncResizerA11y();
    if (persist) {
      try {
        localStorage.setItem(storageKey, String(currentWidth));
      } catch (_) {}
    }
    return currentWidth;
  };

  setWidth(currentWidth);

  resizerEl.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    dragging = true;
    resizerEl.classList.add("is-dragging");
    appEl.classList.add("is-resizing");
    resizerEl.setPointerCapture(e.pointerId);
  });

  resizerEl.addEventListener("pointermove", (e) => {
    if (!dragging) return;
    const rect = appEl.getBoundingClientRect();
    const raw = side === "left" ? e.clientX - rect.left : rect.right - e.clientX;
    setWidth(raw);
  });

  const endDrag = (e) => {
    if (!dragging) return;
    dragging = false;
    resizerEl.classList.remove("is-dragging");
    appEl.classList.remove("is-resizing");
    if (resizerEl.hasPointerCapture(e.pointerId)) {
      resizerEl.releasePointerCapture(e.pointerId);
    }
    setWidth(currentWidth, { persist: true });
  };

  resizerEl.addEventListener("pointerup", endDrag);
  resizerEl.addEventListener("pointercancel", endDrag);
  resizerEl.addEventListener("lostpointercapture", (e) => {
    if (dragging) endDrag(e);
  });
  resizerEl.addEventListener("dblclick", () => {
    setWidth(defaultValue, { persist: true });
    resizerEl.classList.remove("is-reset");
    void resizerEl.offsetWidth;
    resizerEl.classList.add("is-reset");
  });
  resizerEl.addEventListener("animationend", () => {
    resizerEl.classList.remove("is-reset");
  });
  resizerEl.addEventListener("keydown", (e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    const step = e.shiftKey ? 48 : 16;
    let next = currentWidth;
    const growKey = side === "left" ? "ArrowRight" : "ArrowLeft";
    const shrinkKey = side === "left" ? "ArrowLeft" : "ArrowRight";
    if (e.key === growKey) next += step;
    else if (e.key === shrinkKey) next -= step;
    else if (e.key === "Home") next = min;
    else if (e.key === "End") next = max;
    else if (e.key === "PageUp") next += 64;
    else if (e.key === "PageDown") next -= 64;
    else return;
    e.preventDefault();
    setWidth(next, { persist: true });
  });
}

function persistSidebarPrefs() {
  try {
    localStorage.setItem(SIDEBAR_OPEN_KEY, String(sidebarOpen));
    localStorage.setItem(INSPECTOR_OPEN_KEY, String(inspectorOpen));
    localStorage.setItem(INSPECTOR_TAB_KEY, inspectorTab);
  } catch (_) {}
}

function syncSidebarUi() {
  historyOpen = inspectorOpen && inspectorTab === "session";
  appEl?.classList.toggle("is-sidebar-collapsed", !sidebarOpen);
  appEl?.classList.toggle("is-inspector-open", inspectorOpen);
  inspectorResizerEl?.classList.toggle("hidden", !inspectorOpen);

  codexSidebarEl?.setAttribute("aria-hidden", sidebarOpen ? "false" : "true");
  if (codexSidebarEl) codexSidebarEl.inert = !sidebarOpen;

  codexInspectorEl?.setAttribute("aria-hidden", inspectorOpen ? "false" : "true");
  if (codexInspectorEl) codexInspectorEl.inert = !inspectorOpen;

  inspectorToggleBtn?.classList.toggle("is-active", inspectorOpen);
  inspectorToggleBtn?.setAttribute("aria-pressed", inspectorOpen ? "true" : "false");
  sidebarRevealBtn?.setAttribute("aria-expanded", sidebarOpen ? "true" : "false");

  if (chatHistoryBtn) {
    chatHistoryBtn.classList.toggle("is-active", sidebarOpen);
    chatHistoryBtn.setAttribute("aria-pressed", sidebarOpen ? "true" : "false");
    chatHistoryBtn.title = sidebarOpen ? "收起侧边栏" : "展开侧边栏";
  }
  syncDrawerScrim();
}

function isSidebarDrawerMode() {
  return Boolean(window.matchMedia?.("(max-width: 720px)").matches);
}

function isInspectorDrawerMode() {
  return Boolean(window.matchMedia?.("(max-width: 960px)").matches);
}

function syncDrawerScrim() {
  const sidebarDrawer = sidebarOpen && isSidebarDrawerMode();
  const inspectorDrawer = inspectorOpen && isInspectorDrawerMode();
  const active = sidebarDrawer ? "sidebar" : inspectorDrawer ? "inspector" : "";
  appEl?.setAttribute("data-drawer", active);
  const mainShell = appEl?.querySelector(".main-shell");
  const mainStage = appEl?.querySelector(".main-stage");
  const topbar = document.getElementById("topbar");
  if (mainShell) mainShell.inert = active === "sidebar";
  if (mainStage) mainStage.inert = active === "inspector";
  if (topbar) topbar.inert = active === "inspector";
  if (codexSidebarEl) {
    codexSidebarEl.inert =
      active === "inspector" ? true : !sidebarOpen;
  }
  if (codexInspectorEl) {
    codexInspectorEl.inert =
      active === "sidebar" ? true : !inspectorOpen;
  }
  if (!drawerScrimEl) return;
  const show = Boolean(active);
  const wasHidden = drawerScrimEl.classList.contains("hidden");
  drawerScrimEl.classList.toggle("hidden", !show);
  drawerScrimEl.setAttribute("aria-hidden", show ? "false" : "true");
  if (show && wasHidden && !prefersReducedMotion()) {
    drawerScrimEl.classList.remove("animate-backdrop-in");
    void drawerScrimEl.offsetWidth;
    drawerScrimEl.classList.add("animate-backdrop-in");
  }
}

function closeSidebarDrawer() {
  if (sidebarOpen && isSidebarDrawerMode()) closeSidebar();
}

function closeInspectorDrawer() {
  if (inspectorOpen && isInspectorDrawerMode()) closeInspector();
}

function openSidebar() {
  if (isSidebarDrawerMode() && inspectorOpen) {
    inspectorOpen = false;
    drawerForks?.classList.add("hidden");
  }
  sidebarOpen = true;
  persistSidebarPrefs();
  syncSidebarUi();
  if (isSidebarDrawerMode()) {
    requestAnimationFrame(() => {
      if (!sidebarOpen) return;
      const target =
        codexSidebarEl?.querySelector(".codex-thread-row.is-active") ||
        codexSidebarEl?.querySelector(".codex-project-head") ||
        codexSidebarEl?.querySelector("[data-sb-settings]");
      target?.focus({ preventScroll: true });
    });
  }
}

function closeSidebar() {
  const wasDrawer = sidebarOpen && isSidebarDrawerMode();
  sidebarOpen = false;
  persistSidebarPrefs();
  syncSidebarUi();
  if (wasDrawer) {
    requestAnimationFrame(() => {
      if (!sidebarOpen) sidebarRevealBtn?.focus({ preventScroll: true });
    });
  }
}

function toggleSidebar() {
  if (sidebarOpen) closeSidebar();
  else openSidebar();
}

function openInspector(tab) {
  if (isSidebarDrawerMode() && sidebarOpen) {
    sidebarOpen = false;
  }
  if (["diff", "files", "checks", "checkpoints", "session"].includes(tab)) {
    inspectorTab = tab;
    codexInspector?.setTab(tab);
  }
  inspectorOpen = true;
  persistSidebarPrefs();
  syncSidebarUi();
  if (inspectorTab === "session") {
    renderSessionDrawer();
    refreshSessionDrawer();
  } else if (inspectorTab === "files") {
    codexInspector?.refreshFiles();
  } else if (inspectorTab === "checks") {
    checksPanel?.refresh();
  } else if (inspectorTab === "checkpoints") {
    checkpointsPanel?.refresh();
  } else {
    codexInspector?.refreshGit({ silent: true });
  }
  renderSidebar();
  if (isInspectorDrawerMode() && inspectorOpen) {
    requestAnimationFrame(() => {
      if (!inspectorOpen) return;
      codexInspectorEl
        ?.querySelector("[data-insp-close]")
        ?.focus({ preventScroll: true });
    });
  }
}

function closeInspector() {
  const wasDrawer = inspectorOpen && isInspectorDrawerMode();
  if (piSessionInput) {
    piSessionInput.remove();
    piSessionInput = null;
    drawerName?.classList.remove("is-editing");
  }
  inspectorOpen = false;
  persistSidebarPrefs();
  syncSidebarUi();
  drawerForks?.classList.add("hidden");
  renderSidebar();
  if (wasDrawer) {
    requestAnimationFrame(() => {
      if (!inspectorOpen) inspectorToggleBtn?.focus({ preventScroll: true });
    });
  }
}

function toggleInspector(tab) {
  if (tab && (!inspectorOpen || inspectorTab !== tab)) {
    openInspector(tab);
    return;
  }
  if (inspectorOpen) closeInspector();
  else openInspector(tab || inspectorTab);
}

function closeHistoryPanel() {
  closeInspector();
}

sidebarRevealBtn?.addEventListener("click", openSidebar);
drawerScrimEl?.addEventListener("click", () => {
  if (isSidebarDrawerMode() && sidebarOpen) closeSidebar();
  else if (isInspectorDrawerMode() && inspectorOpen) closeInspector();
});
window.addEventListener("resize", () => {
  if (!appEl) return;
  if (isSidebarDrawerMode() && sidebarOpen && inspectorOpen) {
    inspectorOpen = false;
    drawerForks?.classList.add("hidden");
    syncSidebarUi();
    return;
  }
  syncDrawerScrim();
});

function dirBaseName(dirPath) {
  if (!dirPath) return "工作目录";
  if (dirPath === "/") return "/";
  const cleaned = String(dirPath).replace(/\/+$/, "");
  const idx = cleaned.lastIndexOf("/");
  return idx >= 0 ? cleaned.slice(idx + 1) || "/" : cleaned;
}

function updateWorkspaceChrome(dirPath) {
  const path = String(dirPath || "").trim();
  const label = path ? dirBaseName(path) : "工作目录";
  if (workspacePillLabel) workspacePillLabel.textContent = label;
  if (workspacePill) workspacePill.title = path ? `项目目录：${path}（点击切换）` : "切换项目目录";
  renderComposerWorkspacePicker();
}

async function selectComposerWorkspace(dir) {
  const target = normalizeDirPath(dir || "");
  if (!target) return;
  if (streaming || piRun.active) {
    toast("请先停止当前回答再切换工作目录。", "warning");
    return;
  }
  rememberPinnedProject(target);
  const tab = activeTab();
  if (tab) tab.cwd = target;
  piSettings.cwd = target;
  savePiSettings();
  persistTabs();
  await codexInspector?.setRootDir(target);
  updateWorkspaceChrome(target);
  securityCenter?.loadChecks();
  projectRules?.load();
  renderSidebar();
  typedInput.focus();
}

async function pickComposerWorkspace() {
  try {
    const initialDir = effectiveTabCwd(activeTab()) || resolvedDefaultDir || null;
    const picked = await invoke("workspace_pick_folder", { initialDir });
    if (picked) await selectComposerWorkspace(picked);
  } catch (err) {
    toast(`选择目录失败：${errorText(err)}`, "error");
  }
}

function renderComposerWorkspacePicker() {
  if (!composerWorkspacePicker) return;
  const workspaceSelected = Boolean(effectiveTabCwd(activeTab()));
  composerWorkspacePicker.classList.toggle("hidden", workspaceSelected);
  composerColumn?.classList.toggle("has-workspace-picker", !workspaceSelected);
  if (workspaceSelected) return;

  composerWorkspacePicker.replaceChildren();

  const defaultDir = normalizeDirPath(resolvedDefaultDir);
  const projects = [...new Set(pinnedProjects.map(normalizeDirPath).filter(Boolean))]
    .filter((dir) => dir !== defaultDir)
    .slice(0, 3);
  const hasShortcut = Boolean(defaultDir || projects.length);

  if (defaultDir) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "composer-workspace-chip tactile";
    btn.title = `使用默认目录：${defaultDir}`;
    btn.innerHTML = `<span class="composer-workspace-chip-icon">${iconSvg("computer", { size: 13 })}</span><span>此计算机</span>`;
    btn.addEventListener("click", () => {
      selectComposerWorkspace(defaultDir);
    });
    composerWorkspacePicker.appendChild(btn);
  }

  for (const dir of projects) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "composer-workspace-chip tactile";
    btn.title = dir;
    btn.innerHTML = `<span class="composer-workspace-chip-icon">${iconSvg("folder", { size: 13 })}</span><span class="composer-workspace-chip-label"></span>`;
    btn.querySelector(".composer-workspace-chip-label").textContent = dirBaseName(dir);
    btn.addEventListener("click", () => {
      selectComposerWorkspace(dir);
    });
    composerWorkspacePicker.appendChild(btn);
  }

  const moreBtn = document.createElement("button");
  moreBtn.type = "button";
  moreBtn.className = `composer-workspace-chip tactile${
    hasShortcut ? " composer-workspace-more" : " composer-workspace-cta"
  }`;
  moreBtn.title = "选择项目或目录作为工作区";
  moreBtn.setAttribute("aria-label", "选择工作区");
  moreBtn.innerHTML = hasShortcut
    ? iconSvg("more", { size: 14 })
    : `${iconSvg("folderPlus", { size: 13.5 })}<span>选择工作区</span>`;
  moreBtn.addEventListener("click", () => {
    const items = [...new Set(pinnedProjects.map(normalizeDirPath).filter(Boolean))].map((dir) => ({
      icon: "folder",
      label: dirBaseName(dir),
      run: () => selectComposerWorkspace(dir),
    }));
    if (items.length) items.push({ separator: true });
    items.push({
      icon: "folderPlus",
      label: "选择其他目录…",
      run: () => pickComposerWorkspace(),
    });
    openAppContextMenu({ anchorEl: moreBtn, items });
  });
  composerWorkspacePicker.appendChild(moreBtn);

  const hint = document.createElement("span");
  hint.className = "composer-workspace-hint";
  hint.textContent = hasShortcut ? "未绑定项目" : "选择项目和目录后开始对话";
  composerWorkspacePicker.appendChild(hint);
}

function updateGitChrome(summary) {
  gitSummaryState = summary || null;
  const isRepo = Boolean(summary?.isRepo);
  const branch = summary?.branch || "";
  if (workspacePill) {
    workspacePill.title = isRepo && branch
      ? `项目目录：${effectiveTabCwd(activeTab()) || "未选择"} · 分支 ${branch}（点击切换）`
      : effectiveTabCwd(activeTab())
        ? `项目目录：${effectiveTabCwd(activeTab())}（点击切换）`
        : "切换项目目录";
  }
}

async function showBranchMenu(anchorEl) {
  const dir = effectiveTabCwd(activeTab());
  if (!dir) return;
  try {
    const branches = await invoke("git_branches", { root: dir });
    const items = branches.map((branch) => ({
      icon: branch.current ? "check" : "gitBranch",
      label: branch.current ? `${branch.name}（当前）` : branch.name,
      disabled: branch.current,
      run: async () => {
        try {
          await invoke("git_checkout", {
            root: dir,
            branch: branch.name,
            create: false,
          });
          toast(`已切换到分支 ${branch.name}`, "success", 2000);
          codexInspector?.refreshGit({ silent: false });
          codexInspector?.refreshFiles();
          checkpointsPanel?.refresh();
        } catch (error) {
          toast(`切换分支失败：${errorText(error)}`, "error", 3600);
        }
      },
    }));
    if (!items.length) {
      toast("没有可切换的分支", "info");
      return;
    }
    items.push({ separator: true }, {
      icon: "refresh",
      label: "刷新分支",
      run: () => codexInspector?.refreshGit({ silent: false }),
    });
    openAppContextMenu({ anchorEl, items });
  } catch (error) {
    toast(`读取分支失败：${errorText(error)}`, "error");
  }
}

function scheduleGitRefresh() {
  clearTimeout(gitRefreshTimer);
  gitRefreshTimer = setTimeout(() => {
    codexInspector?.refreshGit({ silent: true });
  }, 250);
}

function insertWorkspacePath(relPath) {
  if (!relPath) return;
  setPage("chat");
  const token = /\s/.test(relPath) ? `@"${relPath}" ` : `@${relPath} `;
  const current = typedInput.getValue();
  const sep = current && !/\s$/.test(current) ? " " : "";
  typedInput.setValue(`${current}${sep}${token}`);
  typedInput.focus();
  updateSendEnabled();
}

async function setWorkspaceDir(newDir, { restart = true, silent = false } = {}) {
  const target = normalizeDirPath(newDir || "");
  const previous = normalizeDirPath(piSettings.cwd || "");
  if (streaming || piRun.active) {
    toast("请先停止当前回答再切换工作目录。", "warning");
    return false;
  }

  piSettings.cwd = target;
  const tab = activeTab();
  if (tab) tab.cwd = target;
  savePiSettings();
  persistTabs();

  if (!target) {
    if (pi.connected) {
      await invoke("pi_stop", { tabId: CURRENT_TAB_ID }).catch(() => {});
    }
    pi.connected = false;
    pi.connecting = false;
    pi.state = null;
    pi.pid = null;
    piSettings.sessionFile = "";
    if (tab) {
      tab.sessionFile = "";
      tab.sessionName = "";
      tab.titleFallback = "";
      tab.status = "idle";
      tab.subtitle = "";
    }
    savePiSettings();
    persistTabs();
    updateWorkspaceChrome("");
    clearChatUi();
    setPiStatus("idle", "未选择工作目录");
    renderPiSettings();
    toast("已清除工作目录", "info", 2000);
    return true;
  }

  const resolvedDir = target;
  rememberPinnedProject(resolvedDir);
  if (tab && !tab.cwd) tab.cwd = normalizeDirPath(resolvedDir);
  await codexInspector?.setRootDir(resolvedDir);
  updateWorkspaceChrome(resolvedDir);
  securityCenter?.loadChecks();
  projectRules?.load();

  if (restart && target !== previous) {
    piSettings.sessionFile = "";
    if (tab) {
      tab.sessionFile = "";
      tab.sessionName = "";
      tab.titleFallback = "";
    }
    savePiSettings();
    persistTabs();
    clearChatUi();
    await connectPi({ restart: true, restoreHistory: false });
    if (pi.connected && !silent) {
      toast(`已切换项目：${dirBaseName(resolvedDir || target)}`, "success", 2000);
    }
  } else {
    renderSessionDrawer();
  }
  renderSidebar();
  return true;
}

async function pickWorkspaceFolder({ createThread = false, silent = false } = {}) {
  try {
    const initialDir =
      effectiveTabCwd(activeTab()) || resolvedDefaultDir || null;
    const picked = await invoke("workspace_pick_folder", { initialDir });
    if (picked) {
      const norm = normalizeDirPath(picked);
      rememberPinnedProject(norm);
      if (createThread) {
        await createThreadInProject(norm);
      } else {
        await setWorkspaceDir(norm, { restart: true, silent });
      }
      return norm;
    }
  } catch (err) {
    toast(`选择目录失败：${errorText(err)}`, "error");
  }
  return "";
}

function initCodexShell() {
  applyPaneWidths();
  setupPaneResizer({
    resizerEl: sidebarResizerEl,
    cssVar: "--codex-sidebar-width",
    storageKey: SIDEBAR_WIDTH_KEY,
    min: 216,
    max: 380,
    side: "left",
    defaultValue: 264,
    label: "侧边栏",
  });
  setupPaneResizer({
    resizerEl: inspectorResizerEl,
    cssVar: "--codex-inspector-width",
    storageKey: INSPECTOR_WIDTH_KEY,
    min: 260,
    max: 540,
    side: "right",
    defaultValue: 340,
    label: "检查器",
  });

  if (codexSidebarEl) {
    codexSidebar = createCodexSidebar({
      rootEl: codexSidebarEl,
      onOpenSettings: () => {
        closeSidebarDrawer();
        if (currentPage === "settings") setPage("chat");
        else openSettings();
      },
      onNewThread: (dir) => {
        closeSidebarDrawer();
        if (dir) createThreadInProject(dir);
        else startNewChat();
      },
      onAddProject: () => {
        closeSidebarDrawer();
        pickWorkspaceFolder({ createThread: true });
      },
      onArchiveProject: (dir) => archiveProjectDir(dir),
      onUnarchiveProject: (dir) => unarchiveProjectDir(dir),
      onDeleteProject: (dir, count) => deleteProjectWorkspace(dir, count),
      onOpenProjectExternal: (dir) => openExternalTarget("finder", dir),
      onOpenProjectTerminal: (dir) => openExternalTarget("terminal", dir),
      onCopyProjectPath: async (dir) => {
        if (dir) {
          await copyText(dir);
          toast(`已复制 ${dir}`, "success", 1600);
        }
      },
      onSelectTab: (id) => {
        closeSidebarDrawer();
        setPage("chat");
        switchTab(id);
      },
      onOpenSession: (session, opts) => {
        closeSidebarDrawer();
        openSessionFromSidebar(session, opts);
      },
      onCloseTab: (id) => closeAgentTab(id),
      onRenameTab: (id, value) => renameAgentTab(id, value),
      onArchiveTab: (id) => archiveLiveTab(id),
      onDeleteTab: (id) => deleteLiveTab(id),
      onArchiveSession: (session) => archiveSessionItem(session),
      onUnarchiveSession: (path) => unarchiveSessionItem(path),
      onDeleteSession: (session) => deleteSessionFile(session),
      onRefreshSessions: () => refreshSessionDrawer(),
    });
  }

  if (codexInspectorEl) {
    codexInspector = createCodexInspector({
      rootEl: codexInspectorEl,
      invoke,
      sessionPanelEl: sessionInspectorMount,
      checksPanelEl: checksPanel?.rootEl,
      checkpointsPanelEl: checkpointsPanel?.rootEl,
      onChecksOpen: () => checksPanel?.refresh(),
      onCheckpointsOpen: () => checkpointsPanel?.refresh(),
      onCommit: (summary) => gitCommitDialog?.open(summary),
      onBranchClick: (anchorEl) => showBranchMenu(anchorEl),
      onClose: () => closeInspector(),
      onTabChange: (tab) => {
        inspectorTab = tab;
        persistSidebarPrefs();
        syncSidebarUi();
        if (tab === "session") {
          renderSessionDrawer();
          refreshSessionDrawer();
        }
        renderSidebar();
      },
      onInsertPath: (relPath) => insertWorkspacePath(relPath),
      onAskReviewChanges: (summary) => {
        const files = (summary?.files || []).slice(0, 12).map((f) => `- ${f.path} (${f.status}, +${f.additions}/-${f.deletions})`);
        const prompt = files.length
          ? `请审查当前工作区的代码变更，指出潜在 bug、边界条件或可改进之处：\n${files.join("\n")}`
          : "请检查当前 Git 工作区的代码变更并提供审查建议。";
        setPage("chat");
        typedInput.setValue(prompt);
        typedInput.focus();
        updateSendEnabled();
      },
      onChangeDir: (dir) => setWorkspaceDir(dir, { restart: true }),
      onToast: (msg, type, duration) => toast(msg, type, duration),
      onGitSummaryUpdate: (summary) => updateGitChrome(summary),
    });
    codexInspector.setTab(inspectorTab);
  }
}

// ---------------------------------------------------------------------------
// Topbar Popover Menus (Project Switcher, Open External)
// ---------------------------------------------------------------------------
const topbarMenuCloseTimers = new Map();

function isTopbarMenuOpen(menu) {
  return Boolean(
    menu &&
      !menu.classList.contains("hidden") &&
      !menu.classList.contains("is-closing")
  );
}

function menuFocusableItems(menu) {
  if (!menu) return [];
  return [...menu.querySelectorAll('[role="menuitem"]:not(:disabled)')];
}

function handleTopbarMenuKeydown(event, menu, trigger) {
  if (!isTopbarMenuOpen(menu)) return;
  if (event.metaKey || event.ctrlKey || event.altKey) return;
  const items = menuFocusableItems(menu);
  if (!items.length) return;
  const activeIndex = Math.max(0, items.indexOf(document.activeElement));
  if (event.key === "ArrowDown" || event.key === "ArrowUp") {
    event.preventDefault();
    const delta = event.key === "ArrowDown" ? 1 : -1;
    items[(activeIndex + delta + items.length) % items.length].focus();
  } else if (event.key === "Home" || event.key === "End") {
    event.preventDefault();
    items[event.key === "Home" ? 0 : items.length - 1].focus();
  } else if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    closeAllTopbarMenus({ restoreFocus: true });
  } else if (event.key === "Tab") {
    closeAllTopbarMenus();
  }
}

function hideTopbarMenu(menu, { instant = false } = {}) {
  if (!menu || menu.classList.contains("hidden")) return;
  const pending = topbarMenuCloseTimers.get(menu);
  if (pending) window.clearTimeout(pending);
  topbarMenuCloseTimers.delete(menu);
  const finish = () => {
    menu.classList.add("hidden");
    menu.classList.remove("is-closing");
    topbarMenuCloseTimers.delete(menu);
  };
  if (instant || prefersReducedMotion()) {
    finish();
    return;
  }
  menu.classList.add("is-closing");
  const timer = window.setTimeout(finish, 110);
  topbarMenuCloseTimers.set(menu, timer);
}

function showTopbarMenu(menu, trigger) {
  if (!menu) return;
  const pending = topbarMenuCloseTimers.get(menu);
  if (pending) window.clearTimeout(pending);
  topbarMenuCloseTimers.delete(menu);
  menu.classList.remove("hidden", "is-closing");
  trigger?.setAttribute("aria-expanded", "true");
  requestAnimationFrame(() => {
    if (!isTopbarMenuOpen(menu)) return;
    menuFocusableItems(menu)[0]?.focus({ preventScroll: true });
  });
}

function closeAllTopbarMenus({ restoreFocus = false, instant = false } = {}) {
  const focusTarget =
    workspaceMenu?.contains(document.activeElement)
      ? workspacePill
      : topbarOpenMenu?.contains(document.activeElement)
        ? topbarOpenBtn
        : null;
  for (const menu of [workspaceMenu, topbarOpenMenu]) {
    hideTopbarMenu(menu, { instant });
  }
  workspacePill?.setAttribute("aria-expanded", "false");
  topbarOpenBtn?.setAttribute("aria-expanded", "false");
  if (restoreFocus) focusTarget?.focus({ preventScroll: true });
}

function toggleWorkspaceMenu() {
  if (!workspaceMenu) return;
  const willOpen = !isTopbarMenuOpen(workspaceMenu);
  closeAllTopbarMenus();
  if (!willOpen) return;

  const curDir = effectiveTabCwd(activeTab());
  workspaceMenu.innerHTML = "";

  const head = document.createElement("div");
  head.className = "codex-popover-label";
  head.textContent = "切换当前项目目录";
  workspaceMenu.appendChild(head);

  const dirs = [...new Set([curDir, ...pinnedProjects].filter(Boolean))];
  for (const dir of dirs.slice(0, 8)) {
    const active = dir === curDir;
    const item = document.createElement("button");
    item.type = "button";
    item.className = `codex-popover-item${active ? " is-active" : ""}`;
    item.setAttribute("role", "menuitem");
    item.title = dir;
    item.innerHTML = `
      ${iconSvg(active ? "folderOpen" : "folder", { size: 13 })}
      <span class="codex-popover-item-text"></span>
      ${active ? iconSvg("check", { size: 12 }) : ""}
    `;
    item.querySelector(".codex-popover-item-text").textContent = dirBaseName(dir);
    item.addEventListener("click", () => {
      closeAllTopbarMenus();
      if (!active) setWorkspaceDir(dir, { restart: true });
    });
    workspaceMenu.appendChild(item);
  }

  const sep = document.createElement("div");
  sep.className = "codex-popover-sep";
  workspaceMenu.appendChild(sep);

  const pickItem = document.createElement("button");
  pickItem.type = "button";
  pickItem.className = "codex-popover-item";
  pickItem.setAttribute("role", "menuitem");
  pickItem.innerHTML = `${iconSvg("folderPlus", { size: 13 })}<span class="codex-popover-item-text">选择其他目录…</span>`;
  pickItem.addEventListener("click", () => {
    closeAllTopbarMenus();
    pickWorkspaceFolder({ createThread: false });
  });
  workspaceMenu.appendChild(pickItem);

  showTopbarMenu(workspaceMenu, workspacePill);
}

async function openExternalTarget(target, customDir = null) {
  const dir = customDir || effectiveTabCwd(activeTab());
  if (!dir) {
    toast("当前没有可用的工作目录", "warning");
    return;
  }
  try {
    await invoke("workspace_open_external", { path: dir, target });
  } catch (err) {
    toast(`打开失败：${errorText(err)}`, "error");
  }
}

function toggleTopbarOpenMenu() {
  if (!topbarOpenMenu) return;
  const willOpen = !isTopbarMenuOpen(topbarOpenMenu);
  closeAllTopbarMenus();
  if (!willOpen) return;

  const dir = effectiveTabCwd(activeTab());
  topbarOpenMenu.innerHTML = "";
  const entries = [
    { label: "在 Finder 中显示", icon: "folderOpen", run: () => openExternalTarget("finder") },
    { label: "在终端中打开", icon: "terminal", run: () => openExternalTarget("terminal") },
    { label: "在 Cursor 中打开", icon: "externalLink", run: () => openExternalTarget("cursor") },
    { label: "在 VS Code 中打开", icon: "code", run: () => openExternalTarget("vscode") },
  ];
  for (const entry of entries) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "codex-popover-item";
    btn.setAttribute("role", "menuitem");
    btn.innerHTML = `${iconSvg(entry.icon, { size: 13 })}<span class="codex-popover-item-text">${entry.label}</span>`;
    btn.addEventListener("click", () => {
      closeAllTopbarMenus();
      entry.run();
    });
    topbarOpenMenu.appendChild(btn);
  }

  const sep = document.createElement("div");
  sep.className = "codex-popover-sep";
  topbarOpenMenu.appendChild(sep);

  const copyItem = document.createElement("button");
  copyItem.type = "button";
  copyItem.className = "codex-popover-item";
  copyItem.setAttribute("role", "menuitem");
  copyItem.innerHTML = `${iconSvg("copy", { size: 13 })}<span class="codex-popover-item-text">复制工作目录路径</span>`;
  copyItem.addEventListener("click", async () => {
    closeAllTopbarMenus();
    if (dir) {
      await copyText(dir);
      toast(`已复制 ${dir}`, "success", 1800);
    }
  });
  topbarOpenMenu.appendChild(copyItem);

  showTopbarMenu(topbarOpenMenu, topbarOpenBtn);
}

workspaceMenu?.addEventListener("keydown", (event) =>
  handleTopbarMenuKeydown(event, workspaceMenu, workspacePill)
);
topbarOpenMenu?.addEventListener("keydown", (event) =>
  handleTopbarMenuKeydown(event, topbarOpenMenu, topbarOpenBtn)
);

function startTopbarThreadRename() {
  if (threadTitleInput || !chatTitleEl) return;
  const tab = activeTab();
  const original = tabTitle(tab);
  const input = document.createElement("input");
  input.type = "text";
  input.className = "chat-title-rename";
  input.value = original;
  input.setAttribute("aria-label", "重命名会话");
  input.spellcheck = false;
  input.autocomplete = "off";
  threadTitleInput = input;

  let done = false;
  const finish = async (save) => {
    if (done) return;
    done = true;
    threadTitleInput = null;
    const next = input.value.replace(/\s+/g, " ").trim();
    if (input.parentNode) input.replaceWith(chatTitleEl);
    if (save && next && next !== original && tab) {
      renameAgentTab(tab.id, next);
    } else {
      updateChatTitle();
    }
  };

  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      finish(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  });
  input.addEventListener("blur", () => finish(true));

  chatTitleEl.replaceWith(input);
  input.focus();
  input.select();
}

// ---------------------------------------------------------------------------
// Skills & Commands Catalog Page
// ---------------------------------------------------------------------------
function skillSourceLabel(source) {
  const s = String(source || "").toLowerCase();
  if (s === "skill") return "技能";
  if (s === "extension") return "扩展";
  if (s === "prompt") return "提示词";
  return source || "命令";
}

function renderSkillsPage() {
  if (!skillsGridEl) return;
  const q = skillsQuery.trim().toLowerCase();
  const filtered = piCommands.filter((cmd) => {
    const src = String(cmd.source || "").toLowerCase();
    if (skillsFilter !== "all" && src !== skillsFilter) return false;
    if (!q) return true;
    const hay = `${cmd.name || ""} ${cmd.description || ""} ${src}`.toLowerCase();
    return hay.includes(q);
  });

  if (skillsFilterPills) {
    for (const pill of skillsFilterPills.querySelectorAll("[data-skill-filter]")) {
      pill.classList.toggle("is-active", pill.dataset.skillFilter === skillsFilter);
    }
  }

  skillsGridEl.innerHTML = "";
  if (!filtered.length) {
    const empty = document.createElement("div");
    empty.className = "skills-empty";
    empty.textContent = pi.connected
      ? q
        ? "没有匹配的命令或技能"
        : "当前工作目录暂无已加载的命令或技能"
      : "内置 Pi 引擎初始化后会自动加载命令与技能";
    skillsGridEl.appendChild(empty);
    return;
  }

  for (const cmd of filtered) {
    const name = String(cmd.name || "").replace(/^\/+/, "");
    const src = String(cmd.source || "command").toLowerCase();
    const card = document.createElement("div");
    card.className = "skill-card";

    const head = document.createElement("div");
    head.className = "skill-card-head";
    const title = document.createElement("span");
    title.className = "skill-card-name";
    title.textContent = `/${name}`;
    const badge = document.createElement("span");
    badge.className = "skill-card-badge";
    badge.dataset.source = src;
    badge.textContent = skillSourceLabel(src);
    head.append(title, badge);

    const desc = document.createElement("div");
    desc.className = "skill-card-desc";
    desc.textContent = cmd.description || "Pi 斜杠命令";
    desc.title = desc.textContent;

    const foot = document.createElement("div");
    foot.className = "skill-card-foot";
    const useBtn = document.createElement("button");
    useBtn.type = "button";
    useBtn.className = "btn btn-xs";
    useBtn.textContent = "在对话中使用";
    useBtn.addEventListener("click", () => {
      setPage("chat");
      typedInput.setValue(`/${name} `);
      typedInput.focus();
      updateSendEnabled();
    });
    foot.appendChild(useBtn);

    card.append(head, desc, foot);
    skillsGridEl.appendChild(card);
  }
}

function renderHistoryList() {
  renderSidebar();
}

// ---------------------------------------------------------------------------
// Confirm Dialog & Archive / Delete Actions (Workspaces & Sessions)
// ---------------------------------------------------------------------------
let activeConfirmResolve = null;

const confirmModalController = confirmModalEl
  ? createModalController({
      rootEl: confirmModalEl,
      panelEl: confirmModalEl.querySelector(".confirm-card"),
      scrimEl: confirmScrimEl,
      onEscape: () => closeConfirmModal(false),
      trapFocus: true,
      restoreFocus: true,
    })
  : null;

function closeConfirmModal(result = false) {
  if (!confirmModalController) return;
  if (
    !activeConfirmResolve &&
    !confirmModalController.isOpen() &&
    !confirmModalController.isClosing()
  ) {
    return;
  }
  const resolve = activeConfirmResolve;
  activeConfirmResolve = null;
  resolve?.(Boolean(result));
  confirmModalController.close();
}

function openConfirmModal({
  title = "确认操作",
  message = "",
  note = "",
  confirmLabel = "确定",
  cancelLabel = "取消",
  danger = false,
} = {}) {
  if (!confirmModalEl) return Promise.resolve(true);
  if (activeConfirmResolve) closeConfirmModal(false);

  if (confirmTitleEl) confirmTitleEl.textContent = title;
  if (confirmMessageEl) confirmMessageEl.textContent = message;
  if (confirmNoteEl) {
    confirmNoteEl.textContent = note || "";
    confirmNoteEl.hidden = !note;
  }
  if (confirmOkBtn) {
    confirmOkBtn.textContent = confirmLabel;
    confirmOkBtn.classList.toggle("btn-danger-solid", Boolean(danger));
  }
  if (confirmCancelBtn) confirmCancelBtn.textContent = cancelLabel;
  confirmModalEl.dataset.danger = danger ? "true" : "false";

  return new Promise((resolve) => {
    activeConfirmResolve = resolve;
    confirmModalController.open({
      initialFocus: () =>
        danger ? confirmCancelBtn : confirmOkBtn || confirmCancelBtn,
    });
  });
}

confirmScrimEl?.addEventListener("click", () => closeConfirmModal(false));
confirmCancelBtn?.addEventListener("click", () => closeConfirmModal(false));
confirmOkBtn?.addEventListener("click", () => closeConfirmModal(true));

async function archiveSessionItem(session) {
  const path = session?.path;
  if (!path) return;
  archivedSessions.add(path);
  saveStoredSet(ARCHIVED_SESSIONS_KEY, archivedSessions);
  renderSidebar();
  toast("已归档会话（可在「已归档」中恢复）", "info", 2200);
}

async function unarchiveSessionItem(sessionPath) {
  if (!sessionPath) return;
  archivedSessions.delete(sessionPath);
  saveStoredSet(ARCHIVED_SESSIONS_KEY, archivedSessions);
  const sess = piSessions.find((s) => s.path === sessionPath);
  const sessCwd = normalizeDirPath(sess?.cwd || "");
  if (sessCwd && archivedProjects.has(sessCwd)) {
    archivedProjects.delete(sessCwd);
    saveStoredSet(ARCHIVED_PROJECTS_KEY, archivedProjects);
    rememberPinnedProject(sessCwd);
  }
  renderSidebar();
  toast("已恢复会话", "success", 1800);
}

async function resetActiveTabToCleanSession(nextCwd = null) {
  const tab = activeTab();
  if (!tab) return;
  const changeCwd = nextCwd !== null;
  const targetCwd = changeCwd ? normalizeDirPath(nextCwd) : tab.cwd;
  if (changeCwd) {
    tab.cwd = targetCwd;
    piSettings.cwd = targetCwd;
    updateWorkspaceChrome(targetCwd);
    updateGitChrome(null);
    codexInspector?.setRootDir(targetCwd).catch(() => {});
    securityCenter?.loadChecks();
    projectRules?.load();
  }
  tab.sessionFile = "";
  tab.sessionName = "";
  tab.titleFallback = "";
  tab.customTitle = "";
  tab.title = "会话 1";
  tab.activeRun = false;
  tab.status = "idle";
  tab.subtitle = "";
  tab.suspended = false;
  tab.suspending = false;
  tab.queue = { steering: [], followUp: [] };
  piSettings.sessionFile = "";
  piQueue = { steering: [], followUp: [] };
  clearChatUi();
  savePiSettings();
  persistTabs();

  if (changeCwd && !targetCwd) {
    if (pi.connected || pi.connecting) {
      await invoke("pi_stop", { tabId: CURRENT_TAB_ID }).catch(() => {});
    }
    pi.connected = false;
    pi.connecting = false;
    pi.state = null;
    pi.pid = null;
    pi.historyLoaded = false;
    pi.stderr = "";
    tab.runtime = null;
    savePiSettings();
    persistTabs();
    showEmptyUi();
    setPiStatus("idle", "未选择工作目录");
    renderPiSettings();
    renderModelDisplay();
    updateComposerControls();
    return;
  }
  await connectPi({ restart: true, restoreHistory: false });
}

async function archiveLiveTab(tabId) {
  const tab = findTab(tabId);
  if (!tab) return;
  if (tab.activeRun || tab.status === "streaming" || (tab.id === activeTabId && streaming)) {
    toast("请先停止当前正在运行的生成，再归档会话。", "warning");
    return;
  }

  const sessionFile =
    tab.sessionFile || (tab.id === activeTabId ? pi.state?.sessionFile : "") || "";
  if (sessionFile) {
    archivedSessions.add(sessionFile);
    saveStoredSet(ARCHIVED_SESSIONS_KEY, archivedSessions);
  }

  if (piTabs.length > 1) {
    await closeAgentTab(tab.id, { silent: true });
  } else {
    await resetActiveTabToCleanSession();
  }
  await fetchPiSessionList();
  renderSidebar();
  toast(sessionFile ? "已归档会话（可在「已归档」中恢复）" : "已归档并重置空会话", "info", 2200);
}

async function deleteSessionFile(session, { skipConfirm = false } = {}) {
  const path = session?.path;
  if (!path) return false;
  const label = session.name || session.firstUserText || "未命名会话";

  if (!skipConfirm) {
    const ok = await openConfirmModal({
      title: "永久删除会话",
      message: `确定永久删除会话「${label}」吗？`,
      note: "此操作将从磁盘删除该会话的 .jsonl 记录文件，无法恢复。",
      confirmLabel: "永久删除",
      danger: true,
    });
    if (!ok) return false;
  }

  const matchingTabs = piTabs.filter(
    (t) =>
      t.sessionFile === path ||
      (t.id === activeTabId && pi.state?.sessionFile === path)
  );
  if (
    matchingTabs.some(
      (t) => t.activeRun || t.status === "streaming" || (t.id === activeTabId && streaming)
    )
  ) {
    toast("该会话正在运行中，请先停止生成后再删除。", "warning");
    return false;
  }

  for (const tab of matchingTabs) {
    if (piTabs.length > 1) {
      await closeAgentTab(tab.id, { silent: true });
    } else {
      await invoke("pi_stop", { tabId: tab.id }).catch(() => {});
      pi.connected = false;
      await resetActiveTabToCleanSession();
    }
  }

  try {
    await invoke("pi_delete_session", { path });
  } catch (err) {
    if (!String(err).includes("不存在")) {
      toast(`删除会话失败：${errorText(err)}`, "error");
      return false;
    }
  }

  archivedSessions.delete(path);
  saveStoredSet(ARCHIVED_SESSIONS_KEY, archivedSessions);
  piSessions = piSessions.filter((s) => s.path !== path);
  renderSessionDrawer();
  renderSidebar();
  if (!skipConfirm) toast("已永久删除会话", "success", 2000);
  return true;
}

async function deleteLiveTab(tabId) {
  const tab = findTab(tabId);
  if (!tab) return;
  if (tab.activeRun || tab.status === "streaming" || (tab.id === activeTabId && streaming)) {
    toast("请先停止当前生成后再删除。", "warning");
    return;
  }

  const label = tabTitle(tab);
  const sessionFile =
    tab.sessionFile || (tab.id === activeTabId ? pi.state?.sessionFile : "") || "";

  const ok = await openConfirmModal({
    title: sessionFile ? "永久删除会话" : "关闭空白会话",
    message: sessionFile
      ? `确定永久删除「${label}」及其会话记录吗？`
      : `确定关闭会话「${label}」吗？`,
    note: sessionFile ? "此操作会删除该会话的磁盘记录文件，无法恢复。" : "",
    confirmLabel: sessionFile ? "永久删除" : "关闭",
    danger: Boolean(sessionFile),
  });
  if (!ok) return;

  if (piTabs.length > 1) {
    await closeAgentTab(tab.id, { silent: true });
  } else {
    await invoke("pi_stop", { tabId: tab.id }).catch(() => {});
    pi.connected = false;
    await resetActiveTabToCleanSession();
  }

  if (sessionFile) {
    try {
      await invoke("pi_delete_session", { path: sessionFile });
    } catch (err) {
      if (!String(err).includes("不存在")) {
        toast(`删除会话文件失败：${errorText(err)}`, "error");
      }
    }
    archivedSessions.delete(sessionFile);
    saveStoredSet(ARCHIVED_SESSIONS_KEY, archivedSessions);
    piSessions = piSessions.filter((s) => s.path !== sessionFile);
  }

  renderSessionDrawer();
  renderSidebar();
  toast(sessionFile ? "已永久删除会话" : "已重置会话", "success", 1800);
}

async function relocateOrCloseTabsForProject(normCwd) {
  const matching = piTabs.filter((t) => effectiveTabCwd(t) === normCwd);
  if (!matching.length) return;

  for (const tab of matching) {
    if (piTabs.length > 1) {
      await closeAgentTab(tab.id, { silent: true });
    } else {
      await resetActiveTabToCleanSession("");
    }
  }
}

async function archiveProjectDir(cwd) {
  const norm = normalizeDirPath(cwd);
  if (!norm) return;
  const busy = piTabs.some(
    (t) =>
      effectiveTabCwd(t) === norm &&
      (t.activeRun || t.status === "streaming" || (t.id === activeTabId && streaming))
  );
  if (busy) {
    toast("该工作区有会话正在生成回答，请先停止后再归档。", "warning");
    return;
  }

  archivedProjects.add(norm);
  saveStoredSet(ARCHIVED_PROJECTS_KEY, archivedProjects);
  pinnedProjects = pinnedProjects.filter((p) => p !== norm);
  savePinnedProjects();

  await relocateOrCloseTabsForProject(norm);
  renderSidebar();
  toast(`已归档工作区「${dirBaseName(norm)}」（本地文件不受影响）`, "info", 2400);
}

async function unarchiveProjectDir(cwd) {
  const norm = normalizeDirPath(cwd);
  if (!norm) return;
  archivedProjects.delete(norm);
  saveStoredSet(ARCHIVED_PROJECTS_KEY, archivedProjects);
  rememberPinnedProject(norm);
  renderSidebar();
  toast(`已恢复工作区「${dirBaseName(norm)}」`, "success", 1800);
}

async function deleteProjectWorkspace(cwd, countHint = 0) {
  const norm = normalizeDirPath(cwd);
  if (!norm) return;
  const busy = piTabs.some(
    (t) =>
      effectiveTabCwd(t) === norm &&
      (t.activeRun || t.status === "streaming" || (t.id === activeTabId && streaming))
  );
  if (busy) {
    toast("该工作区有会话正在生成回答，请先停止后再删除。", "warning");
    return;
  }

  const matchedSessions = piSessions.filter(
    (s) => normalizeDirPath(s.cwd) === norm
  );
  const totalCount = Math.max(matchedSessions.length, countHint || 0);
  const name = dirBaseName(norm);

  const ok = await openConfirmModal({
    title: totalCount > 0 ? "移除工作区并删除会话" : "移除工作区",
    message:
      totalCount > 0
        ? `确定从 mina 移除工作区「${name}」，并永久删除其关联的 ${totalCount} 条会话记录吗？`
        : `确定从 mina 侧边栏移除工作区「${name}」吗？`,
    note: "仅清理 mina 中的工作区记录与会话历史，不会删除你电脑磁盘上的项目文件夹或代码。",
    confirmLabel: totalCount > 0 ? "移除并删除会话" : "移除工作区",
    danger: totalCount > 0,
  });
  if (!ok) return;

  await relocateOrCloseTabsForProject(norm);

  for (const sess of matchedSessions) {
    if (!sess.path) continue;
    await invoke("pi_delete_session", { path: sess.path }).catch(() => {});
    archivedSessions.delete(sess.path);
  }
  saveStoredSet(ARCHIVED_SESSIONS_KEY, archivedSessions);

  piSessions = piSessions.filter((s) => normalizeDirPath(s.cwd) !== norm);
  pinnedProjects = pinnedProjects.filter((p) => p !== norm);
  savePinnedProjects();
  archivedProjects.delete(norm);
  saveStoredSet(ARCHIVED_PROJECTS_KEY, archivedProjects);
  codexInspector?.forgetRecentDir(norm);

  renderSessionDrawer();
  renderSidebar();
  toast(
    totalCount > 0
      ? `已移除工作区「${name}」并清理 ${matchedSessions.length} 条会话`
      : `已从侧边栏移除工作区「${name}」`,
    "success",
    2200
  );
}

// ---------------------------------------------------------------------------
// Model Picker & Composer Controls
// ---------------------------------------------------------------------------
function currentModelId() {
  const m = currentPiModel();
  return m ? piModelKey(m) : "";
}

function currentModelDisplayName() {
  const m = currentPiModel();
  if (m?.name || m?.id) return compactModelName(m.name || m.id);
  if (pi.connected && pi.models.length === 0) return "未检测到模型";
  return "选择模型";
}

function renderModelDisplay() {
  const id = currentModelId();
  const display = currentModelDisplayName();
  const model = currentPiModel();
  if (modelLabelEl) modelLabelEl.textContent = display;
  if (modelPickerBtn) {
    modelPickerBtn.title = model
      ? `${model.name || model.id} · ${model.provider || ""} — 点击切换模型`
      : id || "选择模型";
  }
  if (modelPickerMark) {
    modelPickerMark.replaceChildren(
      id
        ? createFamilyMark(display, { size: 16 })
        : (() => {
            const span = document.createElement("span");
            span.innerHTML = iconSvg("models", { size: 13 });
            return span;
          })()
    );
  }
}

function buildModelPickerItems() {
  return pi.models.map((m) => ({
    id: piModelKey(m),
    rawId: m.id,
    label: m.name || m.id,
    subtitle: m.id,
    provider: m.provider,
    badge: m.provider,
    host: hostOfUrl(m.baseUrl),
    model: m,
  }));
}

let modelPickerOpening = false;

async function openModelPicker() {
  if (modelPickerOpening) return;
  // A fresh tab has no running Pi process yet, so the model list is empty
  // until we connect once. Load it before opening instead of showing "0 个模型".
  if (!pi.models.length) {
    modelPickerOpening = true;
    try {
      await refreshPi();
    } catch (_) {
    } finally {
      modelPickerOpening = false;
    }
  }
  modelPickerModal.open({
    models: buildModelPickerItems(),
    selectedId: currentModelId(),
    mode: "Pi Agent",
    emptyHint: effectiveTabCwd(activeTab())
      ? ""
      : "先选择一个工作区，Pi 会在该项目目录启动并读取可用模型；也可以先去模型设置配置提供方。",
  });
}

function selectModel(id) {
  piSettings.model = id;
  savePiSettings();
  renderModelDisplay();
  renderPiSettings();
  applyPiModel(id);
}

modelPickerBtn?.addEventListener("click", openModelPicker);

function updateSendEnabled() {
  if (!sendBtn) return;
  if (streaming) {
    sendBtn.disabled = false;
    return;
  }
  sendBtn.disabled = !(
    inputEl.value.trim().length > 0 || attachments.hasImages()
  );
}

function updateComposerBannerVisibility() {
  const hasExt = extensionStatusEl && !extensionStatusEl.classList.contains("hidden");
  const hasQueue = queueStrip && !queueStrip.classList.contains("hidden");
  setCollapsibleOpen(composerBannerCollapse, Boolean(hasExt || hasQueue));
}

let securityModeMenuOpen = false;
let securityModeCloseTimer = 0;

function renderSecurityModeMenu() {
  if (!securityModeMenu) return;
  const current = normalizeSecurityMode(activeTab()?.securityMode);
  securityModeMenu.innerHTML = `<div class="composer-mode-head">运行模式</div>`;
  for (const mode of SECURITY_MODES) {
    const active = mode.id === current;
    const item = document.createElement("button");
    item.type = "button";
    item.className = `composer-mode-item${active ? " is-active" : ""}`;
    item.dataset.securityMode = mode.id;
    item.title = mode.hint;
    item.setAttribute("role", "menuitemradio");
    item.setAttribute("aria-checked", active ? "true" : "false");
    item.innerHTML = `
      <span class="composer-mode-item-icon">${iconSvg(mode.icon, { size: 13 })}</span>
      <span class="composer-mode-item-title">${mode.label}</span>
      ${active ? `<span class="composer-mode-item-check">${iconSvg("check", { size: 12.5 })}</span>` : ""}
    `;
    item.addEventListener("mouseenter", () => item.focus({ preventScroll: true }));
    securityModeMenu.appendChild(item);
  }
}

function updateSecurityModeControl() {
  const current = securityModeMeta(activeTab()?.securityMode);
  if (securityModeBtn) {
    securityModeBtn.dataset.mode = current.id;
    securityModeBtn.classList.toggle("is-open", securityModeMenuOpen);
    securityModeBtn.setAttribute("aria-expanded", securityModeMenuOpen ? "true" : "false");
    securityModeBtn.setAttribute("aria-label", `当前会话运行模式：${current.label}`);
    securityModeBtn.title = `运行模式：${current.label}（仅当前会话生效）\n${current.hint}`;
  }
  if (securityModeIcon) {
    securityModeIcon.innerHTML = iconSvg(current.icon, { size: 12.5 });
  }
  if (securityModeLabelEl) securityModeLabelEl.textContent = current.label;
  if (securityModeMenu) {
    if (securityModeMenuOpen) {
      if (securityModeCloseTimer) window.clearTimeout(securityModeCloseTimer);
      securityModeCloseTimer = 0;
      securityModeMenu.classList.remove("hidden", "is-closing");
    } else if (securityModeMenu.classList.contains("is-closing")) {
      renderSecurityModeMenu();
      return;
    } else if (!securityModeMenu.classList.contains("hidden") && !prefersReducedMotion()) {
      if (securityModeCloseTimer) window.clearTimeout(securityModeCloseTimer);
      securityModeMenu.classList.add("is-closing");
      securityModeCloseTimer = window.setTimeout(() => {
        securityModeCloseTimer = 0;
        if (!securityModeMenuOpen) {
          securityModeMenu.classList.add("hidden");
          securityModeMenu.classList.remove("is-closing");
        }
      }, 110);
    } else {
      securityModeMenu.classList.add("hidden");
      securityModeMenu.classList.remove("is-closing");
    }
    renderSecurityModeMenu();
  }
}

function setSecurityModeMenuOpen(open, { focusItem = false, restoreFocus = false } = {}) {
  const next = Boolean(open);
  if (next === securityModeMenuOpen) return;
  securityModeMenuOpen = next;
  updateSecurityModeControl();
  if (next && focusItem) {
    requestAnimationFrame(() => {
      const items = securityModeMenu
        ? [...securityModeMenu.querySelectorAll("[data-security-mode]")]
        : [];
      const active = items.find((item) => item.getAttribute("aria-checked") === "true");
      (active || items[0])?.focus({ preventScroll: true });
    });
  } else if (!next && restoreFocus) {
    securityModeBtn?.focus({ preventScroll: true });
  }
}

async function setTabSecurityMode(mode) {
  const tab = activeTab();
  if (!tab) return;
  const next = normalizeSecurityMode(mode);
  if (next === normalizeSecurityMode(tab.securityMode)) return;
  if (streaming || piRun.active || pi.connecting) {
    toast("请先停止当前回答，再切换运行模式。", "warning");
    return;
  }
  tab.securityMode = next;
  persistTabs();
  updateSecurityModeControl();
  const meta = securityModeMeta(next);
  toast(`当前会话运行模式：${meta.label}`, "success", 2400);
  if (pi.connected) {
    await connectPi({ restart: true, restoreHistory: true });
  }
}

function updateComposerControls() {
  const levels = resolveThinkingLevels(pi.levels, currentPiModel());
  const showThinking = pi.connected && levels.length > 1;

  thinkingSep?.classList.toggle("hidden", !showThinking);
  thinkingSliderHost?.classList.toggle("hidden", !showThinking);
  if (showThinking) {
    const level = pickThinkingLevel(
      pi.state?.thinkingLevel || piSettings.thinking || "off",
      levels
    );
    thinkingSlider.setLevel(level, levels, currentModelDisplayName());
  }

  queueModeBtn?.classList.toggle("hidden", !streaming);
  if (queueModeLabel) {
    queueModeLabel.textContent = piSteerMode === "steer" ? "引导" : "跟进";
  }
  if (queueModeBtn) queueModeBtn.dataset.mode = piSteerMode;

  attachments.setEnabled(true);
  renderPiStats();
  updateSecurityModeControl();
  updateSendEnabled();
}

function setSendStop() {
  if (!sendBtn) return;
  sendBtn.disabled = false;
  sendBtn.classList.add("stop");
  sendBtn.title = "停止生成";
  sendBtn.setAttribute("aria-label", "停止生成");
  sendBtn.innerHTML = `<span class="stop-square" aria-hidden="true"></span>`;
  updateComposerControls();
}

function resetSendButton() {
  if (!sendBtn) return;
  sendBtn.classList.remove("stop");
  sendBtn.title = "发送";
  sendBtn.setAttribute("aria-label", "发送消息");
  sendBtn.innerHTML = `<span class="send-btn-bg" aria-hidden="true"></span>${iconSvg("arrowUp", { size: 14.5, strokeWidth: 2.2 })}`;
  updateComposerControls();
}

// ---------------------------------------------------------------------------
// Custom Model Services Synced to Built-in Pi (models.json)
// ---------------------------------------------------------------------------
function renderBackendList() {
  if (!backendListEl) return;
  backendListEl.innerHTML = "";
  if (!backends.length) {
    const empty = document.createElement("div");
    empty.className = "backend-empty";
    empty.textContent = "还没有添加模型";
    backendListEl.appendChild(empty);
    return;
  }
  for (const b of backends) {
    const status = backendSyncMap.get(b.id);
    const reachable = !!(status?.reachable && status.modelCount > 0);

    const row = document.createElement("div");
    row.className = `backend-row${reachable ? " is-active" : ""}`;

    const avatar = document.createElement("span");
    avatar.className = "backend-avatar";
    avatar.setAttribute("aria-hidden", "true");
    avatar.textContent = (b.name || "?").trim().charAt(0);

    const info = document.createElement("div");
    info.className = "backend-info";
    const nameLine = document.createElement("div");
    nameLine.className = "backend-name-line";
    const name = document.createElement("span");
    name.className = "backend-name";
    name.textContent = b.name;
    nameLine.appendChild(name);

    if (status) {
      const badge = document.createElement("span");
      if (reachable) {
        badge.className = "pill pill-good";
        badge.textContent = `${status.modelCount} 个模型`;
      } else if (status.reachable) {
        badge.className = "pill";
        badge.textContent = "无可用模型";
      } else {
        badge.className = "pill";
        badge.textContent = "未运行";
        if (status.error) badge.title = status.error;
      }
      nameLine.appendChild(badge);
    }

    const url = document.createElement("div");
    url.className = "backend-url";
    url.textContent = b.baseUrl;
    info.append(nameLine, url);

    const del = document.createElement("button");
    del.type = "button";
    del.className = "backend-del";
    del.title = `删除 ${b.name}`;
    del.setAttribute("aria-label", `删除服务 ${b.name}`);
    del.innerHTML = iconSvg("trash", { size: 14 });
    del.addEventListener("click", async () => {
      backends = backends.filter((x) => x.id !== b.id);
      backendSyncMap.delete(b.id);
      saveBackends();
      renderBackendList();
      await syncBackendsToPi({ silent: true, reloadPi: true });
    });

    row.append(avatar, info, del);
    backendListEl.appendChild(row);
  }
}

async function syncBackendsToPi({ silent = false, reloadPi = true } = {}) {
  if (backendsSyncBtn) {
    backendsSyncBtn.disabled = true;
    backendsSyncBtn.textContent = "同步中…";
  }
  try {
    const payload = backends.map((b) => ({
      id: b.id,
      name: b.name,
      baseUrl: b.baseUrl,
      apiKey: b.apiKey || null,
      headers: null,
    }));
    const result = await invoke("sync_pi_backends", { backends: payload });
    backendSyncMap.clear();
    for (const s of result?.statuses || []) {
      backendSyncMap.set(s.id, s);
    }
    renderBackendList();

    const reachableCount = (result?.statuses || []).filter(
      (s) => s.reachable && s.modelCount > 0
    ).length;

    if (reloadPi && result?.changed && pi.connected) {
      if (streaming || piRun.active || pi.connecting) {
        pendingBackendReload = true;
        if (!silent) {
          toast("模型配置已更新，将在当前回答结束后重载。", "info", 2800);
        }
      } else {
        pendingBackendReload = false;
        await connectPi({ restart: true, restoreHistory: true });
      }
    }

    if (!silent) {
      toast(
        reachableCount > 0
          ? `已同步 ${reachableCount} 个本地服务到 Pi`
          : "已检测配置，当前暂无运行中的本地服务",
        reachableCount > 0 ? "success" : "info",
        2400
      );
    }
    return result;
  } catch (err) {
    if (!silent) toast(`同步模型失败：${errorText(err)}`, "error");
    return null;
  } finally {
    if (backendsSyncBtn) {
      backendsSyncBtn.disabled = false;
      backendsSyncBtn.textContent = "重新同步";
    }
  }
}

async function refreshModels() {
  await syncBackendsToPi({ silent: true, reloadPi: true });
  await refreshPi();
}

// ---------------------------------------------------------------------------
// Pi Agent Connection, Stats, Queue & Events
// ---------------------------------------------------------------------------
async function piRequest(command) {
  const response = await invoke("pi_request", {
    tabId: CURRENT_TAB_ID,
    command,
  });
  if (!response || response.success !== true) {
    throw new Error(response?.error || "Pi 请求失败");
  }
  return response.data ?? null;
}

function setPiStatus(state, text) {
  updateChatTitle();
  if (piStatusRow) piStatusRow.dataset.state = state;
  if (piStatusText) piStatusText.textContent = text || "就绪";
  if (piSessionIdEl) {
    piSessionIdEl.textContent = pi.state?.sessionId
      ? `#${String(pi.state.sessionId).slice(0, 8)}`
      : "";
    piSessionIdEl.title = pi.state?.sessionId || "";
  }
  if (state === "ok") {
    const model = currentPiModel();
    const hasModels = pi.models.length > 0;
    if (hasModels) {
      setStatus(
        "ok",
        model ? modelShortName(model.name || model.id) : "内置 Pi 就绪",
        model ? `${model.name || model.id} · 内置 Pi 运行中（点击刷新模型）` : "内置 Pi 运行中"
      );
    } else {
      setStatus(
        "warn",
        "未配置模型",
        "内置 Pi 已就绪，但尚未配置模型 · 点击刷新"
      );
    }
  } else if (state === "busy") {
    setStatus("busy", "初始化中…", "正在启动内置 Pi 引擎");
  } else if (state === "error") {
    setStatus("error", "引擎异常", "内置 Pi 异常，点击重启");
  } else {
    const title =
      text === "未启动"
        ? "发送消息或打开会话后启动内置 Pi"
        : text === "未选择工作目录"
          ? "选择工作目录后启动内置 Pi"
          : "内置 Pi 就绪 · 点击刷新模型";
    setStatus("idle", "内置 Pi", title);
  }
}

function renderPiSettings() {
  if (piResumeInput) piResumeInput.checked = !!piSettings.resume;
  if (piApproveInput) piApproveInput.checked = !!piSettings.approveProject;
  if (piImportSessionsInput) piImportSessionsInput.checked = piSettings.importSessions === true;
  if (piAutoSuspendInput) piAutoSuspendInput.checked = piSettings.autoSuspendIdle !== false;
  if (piBudgetInput && document.activeElement !== piBudgetInput) {
    piBudgetInput.value = String(Number(piSettings.budgetUsd) || 0);
  }
  if (piVersionEl) {
    piVersionEl.textContent = piBundleVersion ? `内置 ${piBundleVersion}` : "内置引擎";
  }
  if (piSessionFileEl) {
    if (pi.state?.sessionFile) {
      piSessionFileEl.textContent = pi.state.sessionFile;
      piSessionFileEl.title = pi.state.sessionFile;
    } else {
      piSessionFileEl.textContent = "尚未建立会话，首次对话时创建";
      piSessionFileEl.title = "";
    }
  }

  if (pi.connected) {
    setPiStatus(
      "ok",
      pi.models.length > 0 ? "运行中" : "引擎就绪（暂无可用模型）"
    );
  } else if (pi.connecting) {
    setPiStatus("busy", "初始化中…");
  } else if (pi.stderr) {
    setPiStatus("error", "启动失败");
  } else {
    setPiStatus(
      "idle",
      effectiveTabCwd(activeTab()) ? "未启动" : "未选择工作目录"
    );
  }
}

async function loadPiModelsAndLevels() {
  const [modelsData, levelsData] = await Promise.all([
    piRequest({ type: "get_available_models" }).catch(() => ({ models: [] })),
    piRequest({ type: "get_available_thinking_levels" }).catch(() => ({
      levels: [],
    })),
  ]);
  pi.models = Array.isArray(modelsData?.models) ? modelsData.models : [];
  pi.levels = Array.isArray(levelsData?.levels) ? levelsData.levels : [];
}

function hasAvailablePiModel(key) {
  if (!key) return false;
  const { provider, modelId } = splitPiModelKey(key);
  if (!provider || !modelId || modelId === "unknown" || provider === "unknown") {
    return false;
  }
  return pi.models.some((m) => m.provider === provider && m.id === modelId);
}

function pickBestPiModel(stateModel) {
  if (hasAvailablePiModel(piSettings.model)) {
    return piSettings.model;
  }
  if (stateModel && stateModel.id !== "unknown" && stateModel.provider !== "unknown") {
    const key = piModelKey(stateModel);
    if (hasAvailablePiModel(key)) return key;
  }
  const reachableProviders = new Set();
  for (const s of backendSyncMap.values()) {
    if (s?.reachable && s.modelCount > 0 && s.providerKey) {
      reachableProviders.add(s.providerKey);
    }
  }
  const localMatch = pi.models.find((m) => reachableProviders.has(m.provider));
  if (localMatch) return piModelKey(localMatch);
  return pi.models.length ? piModelKey(pi.models[0]) : "";
}

async function syncPiThinkingForModel(model, { silent = true } = {}) {
  const targetModel = model || currentPiModel();
  let rpcLevels = null;
  if (pi.connected) {
    try {
      const data = await piRequest({ type: "get_available_thinking_levels" });
      if (Array.isArray(data?.levels)) rpcLevels = data.levels;
    } catch (_) {}
  }
  pi.levels = resolveThinkingLevels(rpcLevels, targetModel);
  const preference =
    piSettings.thinkingPreference ||
    piSettings.thinking ||
    pi.state?.thinkingLevel ||
    "off";
  const desired = pickThinkingLevel(preference, pi.levels);
  let applied = pi.state?.thinkingLevel || "";
  if (pi.connected && desired && applied !== desired) {
    try {
      await piRequest({ type: "set_thinking_level", level: desired });
      applied = desired;
    } catch (error) {
      if (!silent) toast(`设置思考级别失败：${errorText(error)}`, "error");
      if (!pi.levels.includes(applied)) applied = pi.levels[0] || "off";
    }
  }
  if (pi.state) pi.state.thinkingLevel = applied || desired;
  piSettings.thinking = applied || desired;
  if (activeTab()) activeTab().thinking = piSettings.thinking;
  persistTabs();
  savePiSettings();
  updateComposerControls();
  return piSettings.thinking;
}

async function applyPiModel(key, { silent = false } = {}) {
  if (!key) return;
  const { provider, modelId } = splitPiModelKey(key);
  if (!provider || !modelId || provider === "unknown" || modelId === "unknown") return;
  piSettings.model = key;
  if (activeTab()) activeTab().model = key;
  persistTabs();
  savePiSettings();
  if (!pi.connected) {
    renderPiSettings();
    renderModelDisplay();
    return;
  }
  try {
    const model = await piRequest({
      type: "set_model",
      provider,
      modelId,
    });
    if (model && model.id !== "unknown" && model.provider !== "unknown") {
      piSettings.model = piModelKey(model);
      if (pi.state) pi.state.model = model;
      if (activeTab()) activeTab().model = piSettings.model;
      persistTabs();
      savePiSettings();
    }
    // A new model can support a different set of thinking levels. Re-read the
    // live list, then clamp the user's preferred level to what it accepts.
    await syncPiThinkingForModel(currentPiModel(), { silent: true });
    renderPiSettings();
    renderModelDisplay();
  } catch (error) {
    if (
      pi.state?.model &&
      pi.state.model.id !== "unknown" &&
      pi.state.model.provider !== "unknown"
    ) {
      piSettings.model = piModelKey(pi.state.model);
      if (activeTab()) activeTab().model = piSettings.model;
      persistTabs();
      savePiSettings();
    }
    renderPiSettings();
    renderModelDisplay();
    if (!silent) toast(`切换模型失败：${errorText(error)}`, "error");
  }
}

async function applyPiThinking(level, { silent = false } = {}) {
  const previousLevel = pi.state?.thinkingLevel || piSettings.thinking || "off";
  const previousPreference = piSettings.thinkingPreference;
  const levels = resolveThinkingLevels(pi.levels, currentPiModel());
  const nextLevel = pickThinkingLevel(level, levels);
  piSettings.thinkingPreference = nextLevel;
  piSettings.thinking = nextLevel;
  if (activeTab()) activeTab().thinking = nextLevel;
  persistTabs();
  savePiSettings();
  if (!pi.connected || !nextLevel) {
    renderPiSettings();
    updateComposerControls();
    return;
  }
  try {
    await piRequest({ type: "set_thinking_level", level: nextLevel });
    if (pi.state) pi.state.thinkingLevel = nextLevel;
    renderPiSettings();
    updateComposerControls();
  } catch (error) {
    // Keep the UI honest: the engine rejected the change, so fall back to the
    // level it actually confirmed.
    piSettings.thinkingPreference = previousPreference;
    piSettings.thinking = previousLevel;
    if (activeTab()) activeTab().thinking = previousLevel;
    persistTabs();
    savePiSettings();
    renderPiSettings();
    updateComposerControls();
    if (!silent) toast(`设置思考级别失败：${errorText(error)}`, "error");
  }
}

async function connectPi(
  { restart = false, restoreHistory = true } = {},
  allowFreshRetry = true
) {
  if (!restart && piConnectPromise) {
    return piConnectPromise;
  }

  const run = (async () => {
    const tab = activeTab();
    if (!tab) return false;
    const cwd = effectiveTabCwd(tab);
    if (!cwd) {
      setPiStatus("idle", "未选择工作目录");
      tab.status = "idle";
      tab.subtitle = "";
      return false;
    }
    piSettings.sessionFile = tab.sessionFile || "";
    const securityMode = normalizeSecurityMode(tab.securityMode);
    const readOnlyTools = securityMode === "read-only";
    const resumeSession = !!(piSettings.resume && piSettings.sessionFile);
    pi.connecting = true;
    pi.stderr = "";
    tab.status = "busy";
    tab.subtitle = "";
    clearExtensionStatuses();
    setPiStatus("busy", "初始化中…");

    try {
      if (restart) {
        pi.stopping = true;
        await invoke("pi_stop", { tabId: CURRENT_TAB_ID }).catch(() => {});
        pi.stopping = false;
        pi.connected = false;
        pi.historyLoaded = false;
      }
      pi.connected = false;
      const state = await invoke("pi_start", {
        tabId: CURRENT_TAB_ID,
        opts: {
          cwd,
          sessionFile:
            piSettings.resume && piSettings.sessionFile
              ? piSettings.sessionFile
              : null,
          approveProject: !!piSettings.approveProject,
          tools: readOnlyTools ? "read,grep,find,ls" : null,
          mode: securityMode,
        },
      });
      const status = await invoke("pi_status", {
        tabId: CURRENT_TAB_ID,
      }).catch(() => null);
      pi.pid = status?.pid ?? null;
      pi.state = state || null;
      pi.connected = true;
      tab.suspended = false;
      if (state?.sessionFile) {
        piSettings.sessionFile = state.sessionFile;
        tab.sessionFile = state.sessionFile;
        savePiSettings();
      }
      if (!resumeSession) {
        tab.sessionName = "";
        tab.titleFallback = "";
        if (tab.id === activeTabId) threadTitleFallback = "";
        updateChatTitle();
      }

      await loadPiModelsAndLevels();
      const stateModel =
        state?.model && state.model.id !== "unknown" && state.model.provider !== "unknown"
          ? state.model
          : null;
      const desiredModel = pickBestPiModel(stateModel);
      if (desiredModel) {
        piSettings.model = desiredModel;
        savePiSettings();
        if (!stateModel || piModelKey(stateModel) !== desiredModel) {
          await applyPiModel(desiredModel, { silent: true });
        } else {
          await syncPiThinkingForModel(stateModel, { silent: true });
        }
      } else {
        piSettings.model = "";
        tab.model = "";
        pi.levels = [];
        savePiSettings();
      }

      pi.state = (await piRequest({ type: "get_state" })) || pi.state;
      await piRequest({
        type: "set_auto_retry",
        enabled: piSettings.autoRetry !== false,
      }).catch(() => {});
      await refreshPiCommands();
      await refreshPiStats();
      updateComposerControls();
      setPiStatus("ok", pi.models.length > 0 ? "运行中" : "引擎就绪（暂无可用模型）");
      renderPiSettings();
      renderModelDisplay();
      if (restoreHistory) await restorePiHistory();
      if (historyOpen) refreshSessionDrawer();
      tab.status = "idle";
      tab.subtitle = "";
      syncActiveTabFromPi();
      return true;
    } catch (error) {
      pi.connected = false;
      tab.status = "error";
      tab.subtitle = "";
      tab.runtime = { connected: false, stderr: errorText(error) };
      persistTabs();
      const message = errorText(error);
      pi.stderr = message;
      setPiStatus("error", "启动失败");

      if (allowFreshRetry && piSettings.resume && piSettings.sessionFile) {
        piSettings.sessionFile = "";
        tab.sessionFile = "";
        tab.sessionName = "";
        tab.titleFallback = "";
        savePiSettings();
        pi.connecting = false;
        return false;
      }
      toast(`内置 Pi 启动失败：${message.split("\n")[0]}`, "error", 6500);
      return false;
    } finally {
      pi.connecting = false;
      renderPiSettings();
      renderModelDisplay();
    }
  })();

  piConnectPromise = run;
  let ok = false;
  try {
    ok = await run;
  } finally {
    if (piConnectPromise === run) {
      piConnectPromise = null;
    }
  }
  if (!ok && allowFreshRetry && !piSettings.sessionFile && !pi.connected) {
    return connectPi({ restart: true, restoreHistory }, false);
  }
  return ok;
}

async function ensurePiReady({ restoreHistory = false } = {}) {
  if (pi.connected) return true;
  return connectPi({ restoreHistory });
}

async function refreshPi() {
  if (!pi.connected) {
    await ensurePiReady({ restoreHistory: false });
    return;
  }
  setPiStatus("busy", "同步中…");
  try {
    pi.state = (await piRequest({ type: "get_state" })) || pi.state;
    if (pi.state?.sessionFile) {
      piSettings.sessionFile = pi.state.sessionFile;
      const tab = activeTab();
      if (tab) tab.sessionFile = pi.state.sessionFile;
      savePiSettings();
    }
    await loadPiModelsAndLevels();
    const best = pickBestPiModel(pi.state?.model);
    if (best && best !== piSettings.model) {
      await applyPiModel(best, { silent: true });
    } else if (best) {
      await syncPiThinkingForModel(pi.state?.model || currentPiModel(), { silent: true });
    } else if (!best) {
      piSettings.model = "";
      pi.levels = [];
      savePiSettings();
    }
    await refreshPiCommands();
    await refreshPiStats();
    updateComposerControls();
    setPiStatus("ok", pi.models.length > 0 ? "运行中" : "引擎就绪（暂无可用模型）");
    renderPiSettings();
    renderModelDisplay();
    if (historyOpen) refreshSessionDrawer();
    syncActiveTabFromPi();
  } catch (error) {
    pi.connected = false;
    const tab = activeTab();
    if (tab) {
      tab.status = "error";
      tab.runtime = { connected: false, stderr: errorText(error) };
      persistTabs();
    }
    setPiStatus("error", "同步失败");
    toast(`刷新模型失败：${errorText(error)}`, "error");
    renderPiSettings();
    renderModelDisplay();
  }
}

function renderPiStats() {
  const usage = piStats?.contextUsage;
  const percent = Number.isFinite(usage?.percent)
    ? Math.max(0, Math.min(100, usage.percent))
    : null;
  if (drawerContextFill) {
    drawerContextFill.style.width = percent === null ? "0%" : `${percent}%`;
    drawerContextFill.classList.toggle("is-warn", percent !== null && percent >= 75 && percent < 92);
    drawerContextFill.classList.toggle("is-danger", percent !== null && percent >= 92);
  }
  if (drawerContextLabel) {
    drawerContextLabel.textContent =
      percent === null
        ? "--"
        : `${Math.round(percent)}% · ${formatTokenCount(usage?.tokens)} / ${formatTokenCount(usage?.contextWindow)}`;
  }
  if (drawerTokensIn) drawerTokensIn.textContent = formatTokenCount(piStats?.tokens?.input) || "0";
  if (drawerTokensOut) drawerTokensOut.textContent = formatTokenCount(piStats?.tokens?.output) || "0";
  if (drawerCost) drawerCost.textContent = formatCost(piStats?.cost);

}

async function refreshPiStats() {
  if (!pi.connected) {
    piStats = null;
    renderPiStats();
    return;
  }
  try {
    piStats = await piRequest({ type: "get_session_stats" });
  } catch (_) {
    piStats = null;
  }
  renderPiStats();
  if (historyOpen) renderSessionDrawer();
}

async function refreshPiCommands() {
  if (!pi.connected || piCommandsLoading) {
    if (!pi.connected) {
      piCommands = [];
      commandPalette?.setCommands([]);
    }
    return;
  }
  piCommandsLoading = true;
  try {
    const data = await piRequest({ type: "get_commands" });
    piCommands = Array.isArray(data?.commands) ? data.commands : [];
  } catch (_) {
    piCommands = [];
  } finally {
    piCommandsLoading = false;
  }
  commandPalette?.setCommands(piCommands);
  if (currentPage === "settings" && lastSettingsPanel === "skills") renderSkillsPage();
}

function renderQueue() {
  if (!queueStrip) return;
  const items = [
    ...piQueue.steering.map((text) => ({ kind: "引导", text })),
    ...piQueue.followUp.map((text) => ({ kind: "跟进", text })),
  ];
  queueStrip.innerHTML = "";
  if (!items.length) {
    queueStrip.classList.add("hidden");
    updateComposerBannerVisibility();
    return;
  }
  queueStrip.classList.remove("hidden");
  for (const item of items) {
    const chip = document.createElement("div");
    chip.className = "queue-chip";
    const kind = document.createElement("span");
    kind.className = "queue-kind";
    kind.textContent = item.kind;
    const text = document.createElement("span");
    text.className = "queue-text";
    text.textContent = item.text;
    text.title = item.text;
    chip.append(kind, text);
    queueStrip.appendChild(chip);
  }
  const clear = document.createElement("button");
  clear.type = "button";
  clear.className = "queue-clear";
  clear.textContent = "清空并放回输入框";
  clear.addEventListener("click", () => clearQueuedMessages(true));
  queueStrip.appendChild(clear);
  updateComposerBannerVisibility();
}

function queueItemText(item) {
  if (typeof item === "string") return item;
  return item?.message || item?.text || "";
}

function restoreQueueTexts(data) {
  const texts = [
    ...(Array.isArray(data?.steering) ? data.steering : []),
    ...(Array.isArray(data?.followUp) ? data.followUp : []),
  ]
    .map(queueItemText)
    .filter(Boolean);
  if (!texts.length) return false;
  const existing = typedInput.getValue().trim();
  typedInput.setValue([...texts, existing].filter(Boolean).join("\n\n"));
  typedInput.focus();
  updateSendEnabled();
  return true;
}

async function clearQueuedMessages(restore) {
  let data = null;
  try {
    data = await piRequest({ type: "clear_queue" });
  } catch (error) {
    toast(`清空队列失败：${errorText(error)}`, "error");
    return;
  }
  piQueue = { steering: [], followUp: [] };
  renderQueue();
  if (restore && restoreQueueTexts(data)) {
    toast("队列消息已放回输入框", "info", 2200);
  }
}

async function queuePiMessage(text, images) {
  const hasImages = images.length > 0;
  if (!text && !hasImages) return;
  const mode = piSteerMode;
  const label = mode === "steer" ? "引导" : "跟进";
  const command = {
    type: mode === "steer" ? "steer" : "follow_up",
    message: text || "请查看图片。",
  };
  if (hasImages) {
    command.images = images.map((image) => ({
      type: "image",
      data: image.data,
      mimeType: image.mimeType,
    }));
  }
  try {
    const response = await invoke("pi_request", {
      tabId: CURRENT_TAB_ID,
      command,
    });
    if (!response || response.success !== true) {
      throw new Error(response?.error || "队列消息被拒绝");
    }
    typedInput.setValue("");
    attachments.clear();
    updateSendEnabled();
    toast(`已加入${label}队列`, "info", 2000);
    typedInput.focus();
  } catch (error) {
    toast(`加入队列失败：${errorText(error)}`, "error");
  }
}

// ---------------------------------------------------------------------------
// Pi Session Drawer Actions
// ---------------------------------------------------------------------------
function currentSessionSummary() {
  if (!pi.state?.sessionFile) return null;
  return piSessions.find((s) => s.path === pi.state.sessionFile) ?? null;
}

function renderSessionDrawer() {
  updateChatTitle();
  const state = pi.state;
  const summary = currentSessionSummary();
  const name = state?.sessionName || "";
  if (!piSessionInput && drawerName) {
    drawerName.textContent = name || "未命名会话";
    drawerName.title = name ? "点击重命名" : "点击命名会话";
  }
  if (drawerCwd) {
    drawerCwd.textContent = summary?.cwd || piSettings.cwd || "当前工作目录";
    drawerCwd.title = drawerCwd.textContent;
  }
  const model = currentPiModel();
  const level = state?.thinkingLevel || piSettings.thinking || "off";
  if (drawerModel) {
    drawerModel.textContent = model
      ? `${model.name || model.id} · 思考 ${thinkingMeta(level).label}`
      : pi.connected
        ? "未选择模型"
        : "初始化中…";
    drawerModel.title = model ? `${model.provider}/${model.id}` : "";
  }
  const messageCount = piStats?.totalMessages ?? state?.messageCount ?? 0;
  if (drawerMsgCount) drawerMsgCount.textContent = `${messageCount} 条消息`;
  if (drawerAutoCompact) drawerAutoCompact.checked = !!state?.autoCompactionEnabled;
  if (drawerAutoRetry) drawerAutoRetry.checked = piSettings.autoRetry !== false;
  if (drawerFoot) drawerFoot.textContent = state?.sessionFile || "尚未建立会话文件";
  renderPiStats();
  renderHistoryList();
}

async function enableSessionImport() {
  piSettings.importSessions = true;
  savePiSettings();
  await fetchPiSessionList();
  renderPiSettings();
  renderSidebar();
  if (historyOpen) refreshSessionDrawer();
  toast("已导入本机 Pi 会话", "success", 2000);
}

async function fetchPiSessionList() {
  if (piSettings.importSessions !== true) {
    piSessions = [];
    return;
  }
  try {
    const sessions = await invoke("pi_list_sessions", { limit: 120 });
    piSessions = Array.isArray(sessions) ? sessions : [];
  } catch (_) {
    piSessions = [];
  }
}

async function refreshHistoryPanel() {
  await refreshSessionDrawer();
}

async function refreshSessionDrawer() {
  if (pi.connected) {
    try {
      pi.state = (await piRequest({ type: "get_state" })) || pi.state;
    } catch (_) {}
    await refreshPiStats();
  }
  await fetchPiSessionList();
  renderSessionDrawer();
}

async function adoptPiSession({ prefill = "" } = {}) {
  clearChatUi();
  pi.historyLoaded = false;
  piQueue = { steering: [], followUp: [] };
  renderQueue();
  const tab = activeTab();
  if (tab) {
    tab.titleFallback = "";
    tab.activeRun = false;
    tab.subtitle = "";
    tab.status = "idle";
  }
  try {
    pi.state = (await piRequest({ type: "get_state" })) || pi.state;
  } catch (_) {}
  if (pi.state?.sessionFile) {
    piSettings.sessionFile = pi.state.sessionFile;
    if (tab) tab.sessionFile = pi.state.sessionFile;
  }
  if (pi.state?.sessionName && tab) {
    tab.sessionName = pi.state.sessionName;
  }
  if (pi.state?.model) {
    piSettings.model = piModelKey(pi.state.model);
    if (tab) tab.model = piSettings.model;
  }
  if (pi.state?.thinkingLevel) {
    piSettings.thinking = pi.state.thinkingLevel;
    if (tab) tab.thinking = piSettings.thinking;
  }
  savePiSettings();
  await restorePiHistory();
  syncActiveTabFromPi();
  renderPiSettings();
  renderModelDisplay();
  renderSessionDrawer();
  updateComposerControls();
  await refreshSessionDrawer();
  if (prefill) {
    typedInput.setValue(prefill);
    typedInput.focus();
    updateSendEnabled();
  }
}

async function switchPiSession(path) {
  if (!pi.connected) {
    const ok = await ensurePiReady({ restoreHistory: false });
    if (!ok) {
      toast("内置 Pi 引擎尚未就绪", "error");
      return;
    }
  }
  if (streaming) {
    toast("请先停止当前回答。", "warning");
    return;
  }
  if (path === pi.state?.sessionFile) {
    closeHistoryPanel();
    return;
  }
  try {
    const data = await piRequest({ type: "switch_session", sessionPath: path });
    if (data?.cancelled) {
      toast("会话切换被扩展取消。", "warning");
      return;
    }
    await adoptPiSession();
    toast("已切换会话", "success", 2000);
  } catch (error) {
    toast(`切换会话失败：${errorText(error)}`, "error");
  }
}

function startRenameSession() {
  if (piSessionInput) return;
  const input = document.createElement("input");
  input.className = "drawer-name-input";
  input.value = pi.state?.sessionName || "";
  input.placeholder = "会话名称";
  input.autocomplete = "off";
  input.spellcheck = false;
  drawerName.classList.add("is-editing");
  drawerName.parentElement.insertBefore(input, drawerName.nextSibling);
  piSessionInput = input;
  let done = false;
  const finish = async (save) => {
    if (done) return;
    done = true;
    const name = input.value.trim();
    input.remove();
    drawerName.classList.remove("is-editing");
    piSessionInput = null;
    if (!save) {
      renderSessionDrawer();
      return;
    }
    try {
      await piRequest({ type: "set_session_name", name });
      if (pi.state) pi.state.sessionName = name;
      const tab = activeTab();
      if (tab) tab.sessionName = name;
      await fetchPiSessionList();
      syncActiveTabFromPi();
      updateChatTitle();
      renderSessionDrawer();
      toast("会话已重命名", "success", 1800);
    } catch (error) {
      toast(`重命名失败：${errorText(error)}`, "error");
      renderSessionDrawer();
    }
  };
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      finish(true);
    } else if (e.key === "Escape") {
      e.preventDefault();
      finish(false);
    }
  });
  input.addEventListener("blur", () => finish(true));
  input.focus();
  input.select();
}

async function showForkMessages() {
  try {
    const data = await piRequest({ type: "get_fork_messages" });
    const list = Array.isArray(data?.messages) ? data.messages : [];
    drawerForkList.innerHTML = "";
    if (!list.length) {
      const empty = document.createElement("div");
      empty.className = "history-empty-detail";
      empty.style.padding = "8px";
      empty.style.textAlign = "center";
      empty.textContent = "暂无可分叉的用户消息";
      drawerForkList.appendChild(empty);
    } else {
      for (const message of list) {
        const row = document.createElement("div");
        row.className = "drawer-fork-row";
        const text = document.createElement("span");
        text.className = "drawer-fork-text";
        text.textContent = message.text || "";
        text.title = message.text || "";
        const button = document.createElement("button");
        button.type = "button";
        button.className = "btn btn-xs";
        button.textContent = "分叉";
        button.addEventListener("click", () => forkPiAt(message.entryId));
        row.append(text, button);
        drawerForkList.appendChild(row);
      }
    }
    drawerForks.classList.remove("hidden");
  } catch (error) {
    toast(`读取分叉点失败：${errorText(error)}`, "error");
  }
}

async function forkPiAt(entryId) {
  if (streaming) {
    toast("请先停止当前回答。", "warning");
    return;
  }
  try {
    const data = await piRequest({ type: "fork", entryId });
    if (data?.cancelled) {
      toast("分叉被扩展取消。", "warning");
      return;
    }
    drawerForks.classList.add("hidden");
    await adoptPiSession({ prefill: data?.text || "" });
    toast("已创建分叉会话", "success", 2200);
  } catch (error) {
    toast(`分叉失败：${errorText(error)}`, "error");
  }
}

async function clonePiSession() {
  if (streaming) {
    toast("请先停止当前回答。", "warning");
    return;
  }
  try {
    const data = await piRequest({ type: "clone" });
    if (data?.cancelled) {
      toast("复制被扩展取消。", "warning");
      return;
    }
    await adoptPiSession();
    toast("已复制当前分支", "success", 2200);
  } catch (error) {
    toast(`复制分支失败：${errorText(error)}`, "error");
  }
}

async function compactPiSession() {
  if (!pi.connected) {
    toast("内置 Pi 引擎尚未就绪", "error");
    return;
  }
  if (streaming) {
    toast("请先停止当前回答。", "warning");
    return;
  }
  setPiRunStatus("正在压缩上下文…");
  const originalLabel = drawerCompact.textContent;
  drawerCompact.disabled = true;
  drawerCompact.textContent = "压缩中…";
  try {
    const data = await piRequest({ type: "compact" });
    clearPiRunStatus();
    await refreshPiStats();
    const before = data?.tokensBefore;
    const after = data?.estimatedTokensAfter;
    toast(
      before && after
        ? `上下文已压缩：${formatTokenCount(before)} → ${formatTokenCount(after)}`
        : "上下文已压缩",
      "success",
      3000
    );
    if (historyOpen) refreshSessionDrawer();
  } catch (error) {
    clearPiRunStatus();
    toast(`压缩失败：${errorText(error)}`, "error");
  } finally {
    drawerCompact.disabled = false;
    drawerCompact.textContent = originalLabel;
  }
}

async function exportPiSession() {
  try {
    let outputPath = "";
    try {
      const dir = await window.__TAURI__?.path?.downloadDir?.();
      if (dir) {
        const id = pi.state?.sessionId || `session-${Date.now()}`;
        outputPath = `${dir}/mina-${id}.html`;
      }
    } catch (_) {}
    const command = { type: "export_html" };
    if (outputPath) command.outputPath = outputPath;
    const data = await piRequest(command);
    const path = data?.path || outputPath;
    toast(path ? `已导出：${path}` : "已导出会话", "success", 5000);
  } catch (error) {
    toast(`导出失败：${errorText(error)}`, "error");
  }
}

// ---------------------------------------------------------------------------
// Pi Chat Rendering & Tool Cards
// ---------------------------------------------------------------------------
function clearChatUi() {
  chatInner.replaceChildren();
  threadTitleFallback = "";
  showEmptyUi();
  piRun.msg = null;
  piRun.statusEl = null;
  piTools.clear();
  pi.historyLoaded = false;
  piQueue = { steering: [], followUp: [] };
  renderQueue();
  attachments.clear();
  commandPalette.close();
  chatEl.scrollTop = 0;
}

function setPiRunStatus(text, kind = "info") {
  if (!text) {
    clearPiRunStatus();
    return;
  }
  text = stripAnsi(text);
  if (!piRun.statusEl) {
    piRun.statusEl = document.createElement("div");
    piRun.statusEl.className = "run-status";
    chatInner.appendChild(piRun.statusEl);
    hideEmptyUi();
  }
  piRun.statusEl.textContent = text;
  piRun.statusEl.classList.toggle("is-error", kind === "error");
  if (stickToBottom) scrollToBottom();
}

function clearPiRunStatus() {
  if (piRun.statusEl) {
    piRun.statusEl.remove();
    piRun.statusEl = null;
  }
}

function piModelName(model) {
  if (!model) return "Pi Agent";
  return model.name || model.id || "Pi Agent";
}

function ensurePiMessageUi(msg) {
  if (msg.ui) return msg.ui;
  msg.ui = createAssistantFrame(
    piModelName(currentPiModel()) || msg.model || "Pi Agent"
  );
  startWorkingRow(msg.ui, msg.startedAt || performance.now());
  return msg.ui;
}

function startPiMessage(message) {
  if (piRun.msg?.fromHistory && piRun.msg.ui && !piRun.msg.finalized) {
    piRun.msg.usage = message?.usage || piRun.msg.usage;
    return;
  }
  piRun.msg = {
    model: message?.model || "",
    provider: message?.provider || "",
    text: "",
    thinking: "",
    usage: message?.usage || null,
    ui: null,
    blocks: [],
    raf: 0,
    finalized: false,
    aborted: false,
    startedAt: performance.now(),
    firstTokenAt: 0,
    thinkingStartedAt: 0,
    thinkingEndedAt: 0,
  };
}

function schedulePiRender(msg) {
  if (msg.raf || !msg.ui) return;
  msg.raf = requestAnimationFrame(() => {
    msg.raf = 0;
    if (!msg.ui) return;
    msg.blocks = renderBlocksInto(msg.ui.body, msg.blocks, msg.text);
    if (stickToBottom) scrollToBottom();
    updateJumpButton();
  });
}

function updatePiThinkingUi(msg) {
  if (!msg.thinkingStartedAt) msg.thinkingStartedAt = performance.now();
  applyThinkingState(msg.ui, { text: msg.thinking, live: true, seconds: 0 });
  if (stickToBottom) scrollToBottom();
}

function piDetailLine(msg, message) {
  const usage = msg?.usage || message?.usage || null;
  const tokens = Number(usage?.output ?? usage?.outputTokens ?? 0);
  const startedAt = msg?.startedAt || 0;
  const firstTokenAt = msg?.firstTokenAt || 0;
  const totalSeconds = startedAt
    ? Math.max(0, (performance.now() - startedAt) / 1000)
    : Number.isFinite(message?.durationMs)
      ? message.durationMs / 1000
      : 0;
  const firstSeconds =
    startedAt && firstTokenAt
      ? Math.max(0, (firstTokenAt - startedAt) / 1000)
      : null;
  const parts = [];
  if (tokens > 0 && totalSeconds > 0) {
    const decodeSeconds = Math.max(0.05, totalSeconds - (firstSeconds || 0));
    parts.push(`${(tokens / decodeSeconds).toFixed(1)} tok/s`);
  }
  if (tokens > 0) parts.push(`${formatTokenCount(tokens)} tokens`);
  if (firstSeconds !== null) parts.push(`首字 ${firstSeconds.toFixed(1)} 秒`);
  if (parts.length) return parts.join(" · ");

  const fallback = [];
  const input = formatTokenCount(usage?.input);
  const output = formatTokenCount(usage?.output);
  if (input) fallback.push(`↑${input}`);
  if (output) fallback.push(`↓${output}`);
  const cost = usage?.cost?.total;
  if (Number.isFinite(cost) && cost > 0) fallback.push(formatCost(cost));
  return fallback.join(" · ");
}

function finalizePiMessage(msg, message) {
  const ui = msg.ui;
  if (!ui || msg.finalized) return;
  msg.finalized = true;
  if (msg.raf) {
    cancelAnimationFrame(msg.raf);
    msg.raf = 0;
  }
  msg.blocks = [];

  const content = Array.isArray(message?.content) ? message.content : [];
  const finalText = content
    .filter((b) => b?.type === "text")
    .map((b) => b.text || "")
    .join("");
  const finalThinking = content
    .filter((b) => b?.type === "thinking")
    .map((b) => b.thinking || "")
    .join("");
  if (finalText) msg.text = finalText;
  if (finalThinking) msg.thinking = finalThinking;

  stopWorkingRow(ui);
  if (msg.thinking) {
    const thinkingEnd = msg.thinkingEndedAt || performance.now();
    const secs = msg.thinkingStartedAt
      ? Math.max(0, (thinkingEnd - msg.thinkingStartedAt) / 1000)
      : 0;
    applyThinkingState(ui, { text: msg.thinking, live: false, seconds: secs });
  }

  if (msg.text) {
    ui.body.innerHTML = renderMarkdown(msg.text);
    enhanceMarkdownDom(ui.body);
  }
  ui.body.classList.remove("md-streaming");
  ui.pulse.classList.add("hidden");

  const limitReached = message?.stopReason === "length";
  setAssistantMeta(ui, msg.text, piDetailLine(msg, message), {
    interrupted: !!msg.aborted,
    limit: limitReached,
  });

  if (message?.stopReason === "error" && message.errorMessage) {
    ui.error.textContent = stripAnsi(message.errorMessage);
    ui.error.classList.remove("hidden");
  }
  if (stickToBottom) scrollToBottom();
  updateJumpButton();
}

function handlePiMessageUpdate(record) {
  const msg = piRun.msg;
  if (!msg) return;
  if (record.usage) msg.usage = record.usage;
  const event = record.assistantMessageEvent || {};
  switch (event.type) {
    case "text_start":
    case "text_delta":
      if (event.type === "text_delta") {
        msg.text += event.delta || "";
        if (!msg.firstTokenAt) msg.firstTokenAt = performance.now();
        if (msg.thinkingStartedAt && !msg.thinkingEndedAt) {
          msg.thinkingEndedAt = performance.now();
        }
      }
      ensurePiMessageUi(msg);
      clearPiRunStatus();
      schedulePiRender(msg);
      break;
    case "thinking_start":
    case "thinking_delta":
      if (!msg.thinkingStartedAt) msg.thinkingStartedAt = performance.now();
      if (event.type === "thinking_delta") msg.thinking += event.delta || "";
      ensurePiMessageUi(msg);
      clearPiRunStatus();
      updatePiThinkingUi(msg);
      break;
    case "text_end":
      if (event.content) msg.text = event.content;
      break;
    case "thinking_end":
      if (event.content) {
        msg.thinking = event.content;
        if (msg.ui) updatePiThinkingUi(msg);
      }
      break;
    default:
      break;
  }
}

function handlePiMessageEnd(message) {
  if (!message || message.role !== "assistant") return;
  const msg = piRun.msg;
  if (!msg) return;
  msg.usage = message.usage || msg.usage;
  if (msg.ui) {
    finalizePiMessage(msg, message);
  } else if (message.stopReason === "error") {
    addAssistantError(
      stripAnsi(message.errorMessage || "模型请求失败，请检查模型是否正常运行。")
    );
  }
  piRun.msg = null;
}

function clipText(value, limit = 20000) {
  const text = stripAnsi(value);
  return text.length > limit
    ? `${text.slice(0, limit)}\n…（已截断，共 ${text.length} 字符）`
    : text;
}

function toolArgsText(args) {
  if (!args || typeof args !== "object") return "";
  if (typeof args.command === "string") return `$ ${args.command}`;
  return clipText(JSON.stringify(args, null, 2), 2000);
}

function toolPath(args) {
  return args?.path || args?.file_path || args?.filePath || "";
}

function toolSummaryText(toolName, args) {
  if (!args || typeof args !== "object") return "";
  if (toolName === "edit") {
    const edits = Array.isArray(args.edits)
      ? args.edits
      : args.oldText !== undefined || args.newText !== undefined
        ? [args]
        : [];
    return [toolPath(args), edits.length ? `${edits.length} 处修改` : ""]
      .filter(Boolean)
      .join(" · ");
  }
  if (toolName === "write") {
    const length = typeof args.content === "string" ? args.content.length : 0;
    return [toolPath(args), length ? `${length} 字符` : ""]
      .filter(Boolean)
      .join(" · ");
  }
  if (toolName === "read") return toolPath(args);
  return toolArgsText(args);
}

function toolResultText(result) {
  const content = result?.content;
  if (Array.isArray(content)) {
    const text = content
      .filter((b) => b?.type === "text")
      .map((b) => b.text || "")
      .join("\n");
    if (text) return clipText(text);
    if (!result?.structuredContent) return "";
  }
  if (result?.structuredContent) {
    return clipText(JSON.stringify(result.structuredContent, null, 2));
  }
  if (result) return clipText(JSON.stringify(result, null, 2));
  return "";
}

/// MIMI ToolCalls: one collapsible group per assistant turn; every call sits
/// inside the same left-accent panel instead of stacking separate cards.
function createToolGroup() {
  const wrap = document.createElement("div");
  wrap.className = "tool-calls hidden";

  const toggle = document.createElement("button");
  toggle.type = "button";
  toggle.className = "tool-group-toggle";
  toggle.setAttribute("aria-expanded", "false");
  toggle.innerHTML = `
    <span class="tool-chevron">${iconSvg("chevronRight", { size: 10 })}</span>
    <span class="tool-icon">${iconSvg("tool", { size: 11.5 })}</span>
    <span class="tool-group-label">工具调用</span>
    <span class="tool-group-count num hidden"></span>
    <span class="tool-group-summary"></span>
  `;

  const collapse = document.createElement("div");
  collapse.className = "collapsible";
  collapse.setAttribute("aria-hidden", "true");
  collapse.inert = true;
  const collapseInner = document.createElement("div");
  collapseInner.className = "collapsible-inner";
  const body = document.createElement("div");
  body.className = "tool-group-body";
  collapseInner.appendChild(body);
  collapse.appendChild(collapseInner);
  wrap.append(toggle, collapse);

  let open = false;
  const items = [];
  const labelEl = toggle.querySelector(".tool-group-label");
  const countEl = toggle.querySelector(".tool-group-count");
  const summaryEl = toggle.querySelector(".tool-group-summary");

  const syncHeader = () => {
    const total = items.length;
    wrap.classList.toggle("hidden", total === 0);
    if (!total) return;
    const active = items.find((item) => item.card.dataset.state === "running");
    if (active) {
      labelEl.textContent = "正在调用";
      labelEl.classList.add("shimmer-label");
    } else {
      labelEl.textContent = "工具调用";
      labelEl.classList.remove("shimmer-label");
    }
    countEl.textContent = `${total} 项`;
    countEl.classList.remove("hidden");
    const summary = active
      ? active.toolName || "tool"
      : [...new Set(items.map((item) => item.toolName || "tool"))].join(" · ");
    summaryEl.textContent = summary;
    summaryEl.title = summary;
  };

  const setOpen = (next) => {
    open = Boolean(next);
    wrap.classList.toggle("is-open", open);
    toggle.setAttribute("aria-expanded", open ? "true" : "false");
    setCollapsibleOpen(collapse, open);
  };
  toggle.addEventListener("click", () => setOpen(!open));

  return {
    wrap,
    body,
    items,
    syncHeader,
    setOpen,
    add(item) {
      items.push(item);
      body.appendChild(item.card);
      syncHeader();
    },
  };
}

function createPiToolCard(toolName, args, toolCallId, hostUi = null) {
  let target = hostUi || piRun.msg?.ui || null;
  if (!target && piRun.msg) target = ensurePiMessageUi(piRun.msg);
  if (target && !target.toolGroup) {
    const created = createToolGroup();
    if (target.wrap?.parentElement && target.body) {
      target.wrap.insertBefore(created.wrap, target.body);
    }
    target.toolGroup = created;
  }
  let group = target?.toolGroup || null;
  if (!group) {
    group = createToolGroup();
    chatInner.appendChild(group.wrap);
  }

  const card = document.createElement("div");
  card.className = "tool-item";
  card.dataset.state = "running";
  card.dataset.toolId = toolCallId;

  const head = document.createElement("div");
  head.className = "tool-item-head";
  head.innerHTML = `
    <span class="tool-item-mark"><span class="working-spinner small" aria-hidden="true"></span></span>
    <span class="tool-tag"></span>
    <span class="tool-item-summary"></span>
    <span class="tool-item-duration num"></span>
  `;
  const toolTag = head.querySelector(".tool-tag");
  toolTag.textContent = toolName || "tool";
  toolTag.title = toolName || "tool";
  const summaryText = toolSummaryText(toolName, args);
  const summaryEl = head.querySelector(".tool-item-summary");
  summaryEl.textContent = summaryText;
  summaryEl.title = summaryText;

  const body = document.createElement("div");
  body.className = "tool-item-body";
  const isFileTool =
    toolName === "edit" || toolName === "write" || toolName === "read" || toolName === "bash";
  if (!isFileTool) {
    const argsText = toolArgsText(args);
    if (argsText) {
      const argsEl = document.createElement("pre");
      argsEl.className = "tool-args";
      argsEl.textContent = argsText;
      body.appendChild(argsEl);
    }
  }

  let diffHost = null;
  const initialDiff = buildToolDetails(toolName, args, null);
  if (initialDiff) {
    diffHost = document.createElement("div");
    diffHost.className = "tool-diff-host";
    diffHost.appendChild(initialDiff);
    body.appendChild(diffHost);
  }

  const resultWrap = document.createElement("div");
  resultWrap.className = "tool-result hidden";
  const output = document.createElement("pre");
  output.className = "tool-output";
  resultWrap.appendChild(output);
  body.appendChild(resultWrap);

  card.append(head, body);

  hideEmptyUi();
  const ui = {
    card,
    icon: head.querySelector(".tool-item-mark"),
    duration: head.querySelector(".tool-item-duration"),
    resultWrap,
    output,
    diffHost,
    toolName,
    args,
    group,
  };
  group.add(ui);
  if (stickToBottom) scrollToBottom();
  updateJumpButton();
  piTools.set(toolCallId, ui);
  return ui;
}

function applyPiToolResult(ui, result, isError, durationMs) {
  if (!ui) return;
  const text = toolResultText(result);
  ui.card.dataset.state = isError ? "error" : "done";
  ui.icon.innerHTML = isError
    ? iconSvg("close", { size: 11, strokeWidth: 2.2 })
    : iconSvg("check", { size: 11 });
  ui.icon.classList.toggle("is-error", isError);
  if (Number.isFinite(durationMs) && ui.duration) {
    ui.duration.textContent =
      durationMs >= 1000
        ? `${(durationMs / 1000).toFixed(2)}s`
        : `${Math.round(durationMs)}ms`;
  }
  const isFileEdit = ui.toolName === "edit" || ui.toolName === "write";
  if (text && (!isFileEdit || isError)) {
    ui.output.textContent = text;
    ui.resultWrap.classList.remove("hidden");
  }
  if (isError) ui.group?.setOpen(true);
  const detailed = buildToolDetails(ui.toolName, ui.args, result);
  if (detailed) {
    if (!ui.diffHost) {
      ui.diffHost = document.createElement("div");
      ui.diffHost.className = "tool-diff-host";
      ui.resultWrap.parentElement.insertBefore(ui.diffHost, ui.resultWrap);
    }
    ui.diffHost.replaceChildren(detailed);
  }
  ui.group?.syncHeader();
  if (stickToBottom) scrollToBottom();
}

function addPiTool(record) {
  clearPiRunStatus();
  createPiToolCard(record.toolName, record.args, record.toolCallId);
}

function updatePiTool(record) {
  const ui = piTools.get(record.toolCallId);
  if (!ui || ui.toolName === "edit" || ui.toolName === "write") return;
  const text = toolResultText(record.partialResult);
  if (text) {
    ui.output.textContent = text;
    ui.resultWrap.classList.remove("hidden");
  }
}

function finishPiTool(record) {
  const ui = piTools.get(record.toolCallId);
  applyPiToolResult(ui, record.result, !!record.isError, record.durationMs);
  if (
    record.toolName === "edit" ||
    record.toolName === "write" ||
    record.toolName === "bash"
  ) {
    codexInspector?.refreshFiles();
    scheduleGitRefresh();
  }
}

function extractMessageText(content) {
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .filter((b) => b?.type === "text")
    .map((b) => b.text || "")
    .join("");
}

function extractMessageThinking(content) {
  if (!Array.isArray(content)) return "";
  return content
    .filter((b) => b?.type === "thinking")
    .map((b) => b.thinking || "")
    .join("");
}

function addPiHistoryAssistant(message) {
  const known =
    pi.models.find(
      (m) => m.provider === message.provider && m.id === message.model
    ) ||
    (pi.state?.model &&
    pi.state.model.provider === message.provider &&
    pi.state.model.id === message.model
      ? pi.state.model
      : null);
  const ui = createAssistantFrame(
    piModelName(
      known || {
        id: message.model,
        provider: message.provider,
        name: message.model,
      }
    )
  );
  ui.pulse.classList.add("hidden");
  const text = extractMessageText(message.content);
  const thinking = extractMessageThinking(message.content);
  if (thinking) {
    applyThinkingState(ui, { text: thinking, live: false, seconds: 0 });
  }
  if (text) {
    ui.body.innerHTML = renderMarkdown(text);
    enhanceMarkdownDom(ui.body);
  }
  ui.body.classList.remove("md-streaming");
  setAssistantMeta(ui, text, piDetailLine(null, message), {
    limit: message.stopReason === "length",
    interrupted: message.stopReason === "aborted",
  });
  if (message.stopReason === "error" && message.errorMessage) {
    ui.error.textContent = stripAnsi(message.errorMessage);
    ui.error.classList.remove("hidden");
  }
  return ui;
}

async function restorePiHistory() {
  if (pi.historyLoaded) return;
  pi.historyLoaded = true;
  if (chatInner.querySelector(".msg, .tool-calls")) return;
  let data = null;
  try {
    data = await piRequest({ type: "get_messages" });
  } catch (_) {
    return;
  }
  const list = Array.isArray(data?.messages) ? data.messages : [];
  if (!list.length) return;
  const calls = new Map();
  let lastAssistantUi = null;
  for (const message of list) {
    if (message.role === "user") {
      const images = Array.isArray(message.content)
        ? message.content
            .filter((b) => b?.type === "image" && b.data)
            .map((b) => ({
              type: "image",
              data: b.data,
              mimeType: b.mimeType || "image/png",
              previewUrl: `data:${b.mimeType || "image/png"};base64,${b.data}`,
            }))
        : [];
      addUserMessage(
        extractMessageText(message.content),
        (message.timestamp || Date.now()) / 1000,
        images
      );
    } else if (message.role === "assistant") {
      if (Array.isArray(message.content)) {
        for (const block of message.content) {
          if (block?.type === "toolCall") calls.set(block.id, block);
        }
      }
      const isLast = message === list[list.length - 1];
      const hasToolCalls =
        Array.isArray(message.content) &&
        message.content.some((block) => block?.type === "toolCall");
      if (
        extractMessageText(message.content) ||
        extractMessageThinking(message.content) ||
        hasToolCalls ||
        (isLast && activeTab()?.activeRun)
      ) {
        lastAssistantUi = addPiHistoryAssistant(message);
      }
    } else if (message.role === "toolResult") {
      const call = calls.get(message.toolCallId);
      const ui = createPiToolCard(
        call?.name || message.toolName || "tool",
        call?.arguments,
        message.toolCallId,
        lastAssistantUi
      );
      applyPiToolResult(ui, message, !!message.isError);
    }
  }
  const last = list[list.length - 1];
  if (
    activeTab()?.activeRun &&
    last?.role === "assistant" &&
    !last.stopReason &&
    lastAssistantUi
  ) {
    const thinking = extractMessageThinking(last.content);
    const text = extractMessageText(last.content);
    piRun.msg = {
      model: last.model || "",
      provider: last.provider || "",
      text,
      thinking,
      usage: last.usage || null,
      ui: lastAssistantUi,
      blocks: [],
      raf: 0,
      finalized: false,
      fromHistory: true,
      startedAt: 0,
      firstTokenAt: 0,
      thinkingStartedAt: 0,
      thinkingEndedAt: 0,
    };
    lastAssistantUi.body.classList.add("md-streaming");
    lastAssistantUi.pulse.classList.remove("hidden");
    lastAssistantUi.body.innerHTML = "";
    piRun.msg.blocks = renderBlocksInto(lastAssistantUi.body, [], piRun.msg.text);
    lastAssistantUi.workingStopped = false;
    startWorkingRow(lastAssistantUi, performance.now());
  }
  scrollToBottom();
  updateJumpButton();
}

// ---------------------------------------------------------------------------
// Sending & Streaming (Built-in Pi Agent)
// ---------------------------------------------------------------------------
async function sendPi() {
  const text = typedInput.getValue().trim();
  const images = attachments.getImages();
  if (!text && !images.length) return;
  if (!effectiveTabCwd(activeTab())) {
    renderComposerWorkspacePicker();
    composerWorkspacePicker?.classList.remove("is-prompting");
    if (composerWorkspacePicker) {
      void composerWorkspacePicker.offsetWidth;
      composerWorkspacePicker.classList.add("is-prompting");
    }
    toast("请先在上方选择工作区", "info", 2200);
    return;
  }
  if (streaming) {
    await queuePiMessage(text, images);
    return;
  }

  const budget = Number(piSettings.budgetUsd) || 0;
  const spent = Number(piStats?.cost) || 0;
  if (budget > 0 && spent >= budget) {
    const ok = await openConfirmModal({
      title: "已达到会话预算",
      message: `本会话已花费 ${formatCost(spent)}，超过预算上限 ${formatCost(budget)}。`,
      note: "继续发送会产生额外费用；可在设置 → 模型 中调整上限。",
      confirmLabel: "仍然发送",
      danger: true,
    });
    if (!ok) return;
  }
 
  const protocolImages = images.map((image) => ({
    type: "image",
    data: image.data,
    mimeType: image.mimeType,
  }));
  typedInput.setValue("");
  stickToBottom = true;
  addUserMessage(text, Date.now() / 1000, images);
  attachments.clear();

  streaming = true;
  piRun.active = true;
  piRun.msg = null;
  piRun.preRenderedUser = true;
  piTools.clear();
  const active = activeTab();
  if (active) {
    active.activeRun = true;
    active.status = "streaming";
    active.subtitle = "";
  }
  setSendStop();

  const command = {
    type: "prompt",
    message: text || "请查看图片。",
  };
  if (protocolImages.length) command.images = protocolImages;

  try {
    if (!pi.connected) {
      setPiRunStatus("正在初始化内置引擎…");
      const ok = await ensurePiReady({ restoreHistory: false });
      if (!ok) {
        throw new Error(pi.stderr || "内置 Pi 引擎启动失败");
      }
    }

    if (!hasAvailablePiModel(piSettings.model)) {
      setPiRunStatus("正在读取已配置模型…");
      await loadPiModelsAndLevels();
      const best = pickBestPiModel(pi.state?.model);
      if (best) {
        await applyPiModel(best, { silent: true });
      }
    }

    if (!hasAvailablePiModel(piSettings.model)) {
      throw new Error(
        "未配置可用模型。请在设置 → 模型 中手动添加 OpenAI 兼容端点，或先在 Pi 中配置模型。"
      );
    }

    const activeStateModelKey =
      pi.state?.model &&
      pi.state.model.id !== "unknown" &&
      pi.state.model.provider !== "unknown"
        ? piModelKey(pi.state.model)
        : "";
    if (activeStateModelKey !== piSettings.model) {
      await applyPiModel(piSettings.model, { silent: true });
    }

    const checkpointRoot = effectiveTabCwd(activeTab());
    if (checkpointRoot) {
      try {
        await invoke("checkpoint_create", {
          root: checkpointRoot,
          tabId: CURRENT_TAB_ID,
          reason: "before_prompt",
          label: "发送前",
        });
        checkpointsPanel?.refresh();
      } catch (error) {
        if (!checkpointWarned) {
          checkpointWarned = true;
          toast(`检查点创建失败：${errorText(error)}`, "warning", 3600);
        }
      }
    }

    setPiRunStatus("正在思考…");
    const response = await invoke("pi_request", {
      tabId: CURRENT_TAB_ID,
      command,
    });
    if (!response || response.success !== true) {
      throw new Error(response?.error || "Pi 拒绝了该消息");
    }
    if (response.data?.disposition === "handled") {
      clearPiRunStatus();
      finishPiRun(false);
    }
  } catch (error) {
    addAssistantError(errorText(error));
    finishPiRun(false);
  }
}

async function abortPi() {
  if (!piRun.active) return;
  setPiRunStatus("正在停止…");
  clearTimeout(piRun.abortTimer);
  piRun.abortTimer = setTimeout(() => finishPiRun(true), 10000);
  try {
    const data = await piRequest({ type: "clear_queue" }).catch(() => null);
    piQueue = { steering: [], followUp: [] };
    renderQueue();
    if (data) restoreQueueTexts(data);
    await piRequest({ type: "abort" });
  } catch (error) {
    toast(`停止失败：${errorText(error)}`, "error");
    finishPiRun(true);
  }
}

function finishPiRun(aborted = false) {
  clearTimeout(piRun.abortTimer);
  piRun.abortTimer = null;
  if (piRun.msg && !piRun.msg.finalized) {
    piRun.msg.aborted = !!aborted;
    finalizePiMessage(piRun.msg);
  }
  piRun.msg = null;
  piRun.active = false;
  piRun.preRenderedUser = false;
  streaming = false;
  piQueue = { steering: [], followUp: [] };
  renderQueue();
  resetSendButton();
  clearPiRunStatus();
  if (pi.connected) {
    setPiStatus(
      "ok",
      pi.models.length > 0 ? "运行中" : "引擎就绪（暂无可用模型）"
    );
  }
  const tab = activeTab();
  if (tab) {
    tab.activeRun = false;
    if (tab.status !== "error") tab.status = "idle";
    tab.subtitle = "";
    tab.queue = { steering: [], followUp: [] };
  }
  syncActiveTabFromPi();
  refreshPiStats();
  codexInspector?.refreshFiles();
  scheduleGitRefresh();
  if (historyOpen) refreshSessionDrawer();
  if (aborted) {
    toast("已停止生成", "info", 1800);
  }
  if (pendingBackendReload && !pi.connecting) {
    pendingBackendReload = false;
    connectPi({ restart: true, restoreHistory: true });
  }
}

function send() {
  sendPi();
}

async function startNewChat() {
  await createThreadInProject(effectiveTabCwd(activeTab()));
}

async function newPiSession() {
  if (streaming) {
    toast("请先停止当前回答。", "warning");
    return;
  }
  if (!pi.connected) {
    const ok = await ensurePiReady({ restoreHistory: false });
    if (!ok) return;
  }
  try {
    const data = await piRequest({ type: "new_session" });
    if (data?.cancelled) {
      toast("新会话被扩展取消。", "warning");
      return;
    }
    const tab = activeTab();
    clearChatUi();
    pi.historyLoaded = true;
    piSettings.sessionFile = "";
    if (tab) {
      tab.sessionFile = "";
      tab.sessionName = "";
      tab.titleFallback = "";
      tab.activeRun = false;
      tab.status = "idle";
      tab.subtitle = "";
    }
    savePiSettings();
    pi.state = (await piRequest({ type: "get_state" })) || pi.state;
    if (pi.state?.sessionFile) {
      piSettings.sessionFile = pi.state.sessionFile;
      if (tab) tab.sessionFile = pi.state.sessionFile;
      savePiSettings();
    }
    piQueue = { steering: [], followUp: [] };
    renderQueue();
    await refreshPiStats();
    updateComposerControls();
    if (historyOpen) refreshSessionDrawer();
    renderPiSettings();
    renderModelDisplay();
    syncActiveTabFromPi();
    toast("已新建 Pi 会话", "success", 2000);
  } catch (error) {
    toast(`新建会话失败：${errorText(error)}`, "error");
  }
}

// ---------------------------------------------------------------------------
// Pi Extension UI Requests & Events
// ---------------------------------------------------------------------------
function renderExtensionStatus() {
  if (!extensionStatusEl) return;
  const active = [...piExtStatuses.values()].filter(Boolean);
  if (!active.length) {
    extensionStatusEl.classList.add("hidden");
    extensionStatusEl.textContent = "";
    updateComposerBannerVisibility();
    return;
  }
  const text = stripAnsi(active[active.length - 1]);
  extensionStatusEl.textContent = text;
  extensionStatusEl.title = text;
  extensionStatusEl.classList.remove("hidden");
  updateComposerBannerVisibility();
}

function clearExtensionStatuses() {
  piExtStatuses.clear();
  renderExtensionStatus();
}

function handlePiUiRequest(request) {
  if (!request.tabId) request.tabId = CURRENT_TAB_ID;
  switch (request.method) {
    case "notify":
      toast(
        request.message || "",
        request.notifyType === "warning" || request.notifyType === "error"
          ? request.notifyType
          : "info"
      );
      return;
    case "set_editor_text":
      typedInput.setValue(request.text || "");
      updateSendEnabled();
      return;
    case "setTitle":
      if (request.title) document.title = request.title;
      return;
    case "setStatus": {
      const statusKey = String(request.statusKey || "");
      const statusText = request.statusText ? stripAnsi(request.statusText) : "";
      if (
        statusKey &&
        (/(^|[^a-z0-9])mcp([^a-z0-9]|$)/i.test(statusKey) ||
          /(^|[^a-z0-9])mcp([^a-z0-9]|$)/i.test(statusText))
      ) {
        return;
      }
      if (statusKey) piExtStatuses.set(statusKey, statusText);
      renderExtensionStatus();
      return;
    }
    case "select":
    case "confirm":
    case "input":
    case "editor":
      piUiQueue.push(request);
      if (!piUiActive) showNextPiUi();
      return;
    default:
      return;
  }
}

const piUiModalController = createModalController({
  rootEl: piUiModal,
  panelEl: piUiModal.querySelector(".pi-ui-card"),
  scrimEl: piUiScrim,
  onEscape: () => cancelPiUi(),
  trapFocus: true,
  restoreFocus: true,
});

function showNextPiUi() {
  const request = piUiQueue.shift();
  if (!request) {
    piUiActive = null;
    return;
  }
  piUiActive = request;
  const isPermission = /^需要授权/.test(request.title || "");
  piUiModal.classList.toggle("is-permission", isPermission);
  piUiTitle.textContent = request.title || "Pi 请求";
  piUiMessage.textContent = request.message || "";
  piUiMessage.hidden = !request.message;
  piUiOptions.innerHTML = "";
  piUiOptions.hidden = true;
  piUiInput.hidden = true;
  piUiEditor.hidden = true;
  piUiInput.value = "";
  piUiEditor.value = "";
  piUiConfirm.hidden = false;
  piUiCancel.hidden = false;
  piUiConfirm.textContent = "确定";

  if (request.method === "select") {
    piUiOptions.hidden = false;
    piUiConfirm.hidden = true;
    for (const option of request.options || []) {
      const button = document.createElement("button");
      button.type = "button";
      button.className = "pi-ui-option";
      button.textContent = option;
      if (option === "拒绝") button.classList.add("is-deny");
      button.addEventListener("click", () => respondPiUi({ value: option }));
      piUiOptions.appendChild(button);
    }
  } else if (request.method === "input") {
    piUiInput.hidden = false;
    piUiInput.placeholder = request.placeholder || "";
  } else if (request.method === "editor") {
    piUiEditor.hidden = false;
    piUiEditor.value = request.prefill || "";
  }

  piUiModalController.open({
    initialFocus: () => {
      if (request.method === "select") {
        return piUiOptions.querySelector("button");
      }
      if (request.method === "input") return piUiInput;
      if (request.method === "editor") return piUiEditor;
      return piUiConfirm;
    },
  });
}

function respondPiUi(payload) {
  const request = piUiActive;
  if (!request) return;
  piUiActive = null;
  piUiModalController.close();
  const tab = activeTab();
  if (tab && tab.status === "busy" && tab.subtitle === "等待输入") {
    tab.status = piRun.active ? "streaming" : "idle";
    tab.subtitle = "";
  }
  invoke("pi_write", {
    tabId: CURRENT_TAB_ID,
    command: {
      type: "extension_ui_response",
      id: request.id,
      ...payload,
    },
  }).catch((error) => toast(`回复 Pi 失败：${errorText(error)}`, "error"));
  if (piUiQueue.length) showNextPiUi();
}

function cancelPiUi() {
  respondPiUi({ cancelled: true });
}

function confirmPiUi() {
  const request = piUiActive;
  if (!request) return;
  if (request.method === "confirm") respondPiUi({ confirmed: true });
  else if (request.method === "input") respondPiUi({ value: piUiInput.value });
  else if (request.method === "editor") respondPiUi({ value: piUiEditor.value });
}

function handlePiUserMessage(message) {
  if (piRun.preRenderedUser) {
    piRun.preRenderedUser = false;
    return;
  }
  const content = message?.content;
  const text = extractMessageText(content);
  const images = Array.isArray(content)
    ? content
        .filter((b) => b?.type === "image" && b.data)
        .map((b) => ({
          type: "image",
          data: b.data,
          mimeType: b.mimeType || "image/png",
          previewUrl: `data:${b.mimeType || "image/png"};base64,${b.data}`,
        }))
    : [];
  if (text || images.length) {
    addUserMessage(text, (message?.timestamp || Date.now()) / 1000, images);
  }
}

function recordPiEvent(record, tabId = CURRENT_TAB_ID) {
  if (!record || typeof record !== "object") return;
  const entry = {
    at: Date.now(),
    tabId,
    type: record.type || "",
  };
  if (record.toolName) entry.toolName = record.toolName;
  if (record.toolCallId) entry.toolCallId = record.toolCallId;
  if (record.message?.role) entry.role = record.message.role;
  if (record.method) entry.method = record.method;
  if (record.error) entry.error = String(record.error).slice(0, 300);
  if (record.finalError) entry.error = String(record.finalError).slice(0, 300);
  if (record.success !== undefined) entry.success = Boolean(record.success);
  if (record.attempt !== undefined) entry.attempt = record.attempt;
  piEventLog.push(entry);
  if (piEventLog.length > 600) piEventLog.splice(0, piEventLog.length - 600);
}

function handlePiEvent(record) {
  recordPiEvent(record);
  if (!record || typeof record !== "object") return;
  switch (record.type) {
    case "agent_start":
      piRun.active = true;
      if (activeTab()) {
        activeTab().interrupted = true;
        persistTabs();
      }
      break;
    case "message_start":
      if (record.message?.role === "assistant") startPiMessage(record.message);
      else if (record.message?.role === "user") handlePiUserMessage(record.message);
      break;
    case "message_update":
      handlePiMessageUpdate(record);
      break;
    case "message_end":
      if (record.message?.role === "assistant") handlePiMessageEnd(record.message);
      break;
    case "tool_execution_start":
      addPiTool(record);
      break;
    case "tool_execution_update":
      updatePiTool(record);
      break;
    case "tool_execution_end":
      finishPiTool(record);
      break;
    case "auto_retry_start":
      setPiRunStatus(
        `请求失败，${Math.max(1, Math.round((record.delayMs || 0) / 1000))} 秒后重试（${record.attempt}/${record.maxAttempts}）`
      );
      break;
    case "auto_retry_end":
      if (record.success) clearPiRunStatus();
      else setPiRunStatus(`重试失败：${record.finalError || "未知错误"}`, "error");
      break;
    case "compaction_start":
      setPiRunStatus("正在压缩上下文…");
      break;
    case "compaction_end":
      if (record.errorMessage) setPiRunStatus(`压缩失败：${record.errorMessage}`, "error");
      else clearPiRunStatus();
      refreshPiStats();
      break;
    case "extension_error":
      setPiRunStatus(`扩展错误：${record.error || "未知错误"}`, "error");
      break;
    case "session_info_changed":
      if (pi.state) pi.state.sessionName = record.name || "";
      updateChatTitle();
      if (historyOpen) refreshSessionDrawer();
      break;
    case "queue_update":
      piQueue = {
        steering: (Array.isArray(record.steering) ? record.steering : [])
          .map(queueItemText)
          .filter(Boolean),
        followUp: (Array.isArray(record.followUp) ? record.followUp : [])
          .map(queueItemText)
          .filter(Boolean),
      };
      if (activeTab()) activeTab().queue = {
        steering: [...piQueue.steering],
        followUp: [...piQueue.followUp],
      };
      persistTabs();
      renderQueue();
      updateComposerControls();
      break;
    case "thinking_level_changed":
      if (pi.state) pi.state.thinkingLevel = record.level || "";
      piSettings.thinking = record.level || "";
      savePiSettings();
      renderPiSettings();
      updateComposerControls();
      break;
    case "extension_ui_request":
      handlePiUiRequest(record);
      break;
    case "agent_settled":
      if (activeTab()) {
        activeTab().interrupted = false;
        persistTabs();
      }
      if (piRun.active || streaming) finishPiRun(!!record.aborted);
      {
        const run = securityCenter?.maybeAutoRun();
        run?.then?.((results) => {
          const tab = activeTab();
          if (!tab) return;
          if (record.aborted) {
            return;
          }
          if (!Array.isArray(results) || !results.length) {
            return;
          }
          const failed = results.filter((result) => result.status !== "passed");
          if (!failed.length) {
            return;
          }
          if (securityCenter?.getChecks?.().doneGate) {
            setPiRunStatus(
              `验证未通过：${failed.map((result) => result.name).join("、")}`,
              "error"
            );
          } else {
            toast(`${failed.length} 项检查未通过`, "warning", 2600);
          }
        });
      }
      break;
    default:
      break;
  }
}

function handlePiExit(payload) {
  const exitPid = payload?.pid;
  if (exitPid != null && pi.pid != null && exitPid !== pi.pid) return false;
  if (exitPid != null && exitPid === pi.pid) pi.pid = null;
  pi.connected = false;
  pi.state = null;
  if (payload?.stopped) {
    pi.stopping = false;
    renderPiSettings();
    renderModelDisplay();
    return false;
  }
  if (pi.stopping || pi.connecting) {
    pi.stopping = false;
    renderPiSettings();
    renderModelDisplay();
    return false;
  }
  pi.stderr = payload?.stderr || "";
  setPiStatus("error", "已退出");
  const reason = (payload?.stderr || "")
    .split("\n")
    .map((l) => l.trim())
    .find((l) => l && !l.startsWith("[stdout]"));
  toast(`内置 Pi 进程已退出${reason ? `：${reason}` : ""}`, "error", 6500);
  if (piRun.active || streaming) {
    setPiRunStatus("内置 Pi 进程已退出", "error");
    finishPiRun(true);
  }
  piStats = null;
  piCommands = [];
  piQueue = { steering: [], followUp: [] };
  clearExtensionStatuses();
  attachments.clear();
  commandPalette.close();
  renderQueue();
  updateComposerControls();
  renderPiSettings();
  renderModelDisplay();
  return true;
}

// ---------------------------------------------------------------------------
// Global ⌘K Command Palette Items
// ---------------------------------------------------------------------------
function buildGlobalCommandItems() {
  const items = [
    {
      group: "快捷操作",
      icon: "compose",
      label: "新建会话",
      subtitle: "在当前项目中开启新会话",
      keywords: "new chat thread 新建 会话",
      shortcut: "⌘N",
      run: () => startNewChat(),
    },
    {
      group: "快捷操作",
      icon: "moon",
      label: "休眠后台会话",
      subtitle: "停止后台 Pi 进程以释放内存；切回时自动恢复",
      keywords: "sleep suspend memory 休眠 后台 内存",
      run: () => suspendBackgroundTabs(),
    },
    {
      group: "快捷操作",
      icon: "search",
      label: "快速打开文件",
      subtitle: "按路径模糊搜索并引用 @文件",
      keywords: "quick open file 快速打开 文件 搜索",
      shortcut: "⌘P",
      run: () => quickOpen?.open("files"),
    },
    {
      group: "快捷操作",
      icon: "code",
      label: "搜索工作区内容",
      subtitle: "全文搜索并插入引用",
      keywords: "grep search text 搜索 内容 全文",
      shortcut: "⌘⇧F",
      run: () => quickOpen?.open("text"),
    },
    {
      group: "快捷操作",
      icon: "check",
      label: "运行验证检查",
      subtitle: "测试、类型检查与 Lint",
      keywords: "checks test lint typecheck 检查 测试 验证",
      run: () => {
        setPage("chat");
        openInspector("checks");
        securityCenter?.runChecks();
      },
    },
    {
      group: "快捷操作",
      icon: "gitBranch",
      label: "推送当前分支…",
      subtitle: "推送到已配置的远端",
      keywords: "git push 推送 远端",
      run: async () => {
        const dir = effectiveTabCwd(activeTab());
        if (!dir) return;
        const ok = await openConfirmModal({
          title: "推送当前分支",
          message: "将当前分支推送到已配置的远端。",
          note: "推送不会自动执行，需要显式确认。",
          confirmLabel: "推送",
        });
        if (!ok) return;
        try {
          await invoke("git_push", { root: dir });
          toast("已推送当前分支", "success", 2400);
          codexInspector?.refreshGit({ silent: true });
        } catch (error) {
          toast(`推送失败：${errorText(error)}`, "error", 3600);
        }
      },
    },
    {
      group: "快捷操作",
      icon: "gitBranch",
      label: "提交 Git 变更…",
      subtitle: "选择文件并写提交信息",
      keywords: "git commit 提交 变更",
      run: () => {
        setPage("chat");
        openInspector("diff");
        setTimeout(() => {
          gitCommitDialog?.open(codexInspector?.getGitSummary?.());
        }, 180);
      },
    },
    {
      group: "快捷操作",
      icon: "restore",
      label: "查看检查点与回滚",
      keywords: "checkpoint restore undo 检查点 回滚 撤销",
      run: () => {
        setPage("chat");
        openInspector("checkpoints");
      },
    },
    {
      group: "快捷操作",
      icon: "file",
      label: "编辑项目规则",
      subtitle: "AGENTS.md / CLAUDE.md / Pi 系统提示",
      keywords: "rules agents memory 规则 记忆 上下文",
      run: () => openSettings("context"),
    },
    {
      group: "快捷操作",
      icon: "folderPlus",
      label: "在隔离 worktree 中新开会话",
      subtitle: "为并行任务创建独立 Git 工作树",
      keywords: "worktree parallel branch 隔离 并行 分支",
      run: () => createWorktreeThread(),
    },
    {
      group: "快捷操作",
      icon: "persona",
      label: "把输入框任务交给子代理",
      subtitle: "在独立 worktree 中运行，完成后可汇总",
      keywords: "subagent delegate 子代理 委托 并行",
      run: () => delegateToSubagent(),
    },
    {
      group: "快捷操作",
      icon: "file",
      label: "汇总子任务结果",
      subtitle: "把当前会话的子代理结果放回输入框",
      keywords: "subagent collect 汇总 子任务 结果",
      run: () => collectSubagentResults(),
    },
    {
      group: "快捷操作",
      icon: "sidebar",
      label: sidebarOpen ? "收起左侧边栏" : "展开左侧边栏",
      keywords: "sidebar left 侧边栏",
      shortcut: "⌘B",
      run: () => toggleSidebar(),
    },
    {
      group: "快捷操作",
      icon: "sidebarRight",
      label: inspectorOpen ? "收起右侧检查器" : "打开右侧检查器",
      keywords: "inspector right 检查器",
      shortcut: "⌘\\",
      run: () => {
        setPage("chat");
        toggleInspector();
      },
    },
    {
      group: "快捷操作",
      icon: "gitDiff",
      label: "查看 Git 代码变更",
      keywords: "git diff changes 变更 差异",
      shortcut: "⌘⇧D",
      run: () => {
        setPage("chat");
        openInspector("diff");
      },
    },
    {
      group: "快捷操作",
      icon: "folderOpen",
      label: "浏览工作区文件",
      keywords: "files explorer 文件 工作区",
      shortcut: "⌘⇧E",
      run: () => {
        setPage("chat");
        openInspector("files");
      },
    },
    {
      group: "快捷操作",
      icon: "clock",
      label: "会话统计与分叉",
      keywords: "history session stats 会话 分叉 压缩",
      shortcut: "⌘⇧S",
      run: () => {
        setPage("chat");
        openInspector("session");
      },
    },
    {
      group: "快捷操作",
      icon: "spark",
      label: "命令与技能目录",
      keywords: "skills commands 技能 命令",
      run: () => openSettings("skills"),
    },
    {
      group: "快捷操作",
      icon: "folderPlus",
      label: "添加或切换项目目录…",
      keywords: "workspace folder cwd 目录 文件夹 项目",
      run: () => {
        setPage("chat");
        pickWorkspaceFolder({ createThread: false });
      },
    },
    {
      group: "快捷操作",
      icon: "externalLink",
      label: "在 Finder 中显示当前项目",
      keywords: "finder open 打开 目录",
      run: () => openExternalTarget("finder"),
    },
    {
      group: "快捷操作",
      icon: "terminal",
      label: "在终端中打开当前项目",
      keywords: "terminal open 终端",
      run: () => openExternalTarget("terminal"),
    },
    {
      group: "快捷操作",
      icon: "refresh",
      label: "同步并刷新模型列表",
      keywords: "refresh models sync 刷新 模型 同步",
      run: () => refreshModels(),
    },
    {
      group: "快捷操作",
      icon: "sliders",
      label: "外观：跟随系统 / 日间 / 夜间",
      subtitle: `当前：${
        currentTheme() === "auto" ? "跟随系统" : currentTheme() === "light" ? "日间" : "夜间"
      }`,
      keywords: "theme appearance light dark 主题 日间 夜间",
      run: () => {
        const order = ["auto", "light", "dark"];
        const next = order[(order.indexOf(currentTheme()) + 1) % order.length];
        setTheme(next);
        toast(
          `外观已切换为${next === "auto" ? "跟随系统" : next === "light" ? "日间" : "夜间"}`,
          "success",
          1800
        );
      },
    },
    {
      group: "快捷操作",
      icon: "settings",
      label: "打开设置",
      keywords: "settings preferences 设置 偏好",
      shortcut: "⌘,",
      run: () => openSettings(),
    },
  ];

  const curId = currentModelId();
  for (const m of pi.models) {
    const key = piModelKey(m);
    items.push({
      group: "切换模型",
      modelId: m.name || m.id,
      label: modelShortName(m.name || m.id),
      subtitle: `${m.provider} · ${m.id}`,
      keywords: `${m.id} ${m.name || ""} ${m.provider}`,
      active: key === curId,
      run: () => {
        setPage("chat");
        selectModel(key);
      },
    });
  }
  for (const cmd of piCommands) {
    const name = String(cmd.name || "").replace(/^\/+/, "");
    items.push({
      group: "Pi 命令与技能",
      icon: "slash",
      label: `/${name}`,
      subtitle: cmd.description || cmd.source || "",
      keywords: `${name} ${cmd.description || ""} ${cmd.source || ""}`,
      run: () => {
        setPage("chat");
        typedInput.setValue(`/${name} `);
        typedInput.focus();
        updateSendEnabled();
      },
    });
  }

  return items;
}

// ---------------------------------------------------------------------------
// Slash Command Palette
// ---------------------------------------------------------------------------
function updateCommandPalette() {
  if (!pi.connected) {
    commandPalette.close();
    return;
  }
  const value = typedInput.getValue();
  if (!value.startsWith("/") || value.includes("\n") || value.includes(" ")) {
    commandPalette.close();
    return;
  }
  if (!piCommands.length && !piCommandsLoading) refreshPiCommands();
  commandPalette.setCommands(piCommands);
  commandPalette.open(value.slice(1));
}

// ---------------------------------------------------------------------------
// Rust Event Listeners
// ---------------------------------------------------------------------------
listen("pi-event", (event) => {
  const payload = event.payload;
  const record = payload?.record ?? payload;
  const tabId = payload?.tabId || CURRENT_TAB_ID;
  if (!tabId) return;
  if (tabId !== CURRENT_TAB_ID) {
    handleBackgroundPiEvent(tabId, record);
    return;
  }
  if (record?.type === "extension_ui_request" && !record.tabId) {
    record.tabId = CURRENT_TAB_ID;
  }
  handlePiEvent(record);
  noteActivePiRecord(record);
});

listen("pi-exit", (event) => {
  const payload = event.payload;
  const tabId = payload?.tabId || CURRENT_TAB_ID;
  if (!tabId) return;
  if (tabId !== CURRENT_TAB_ID) {
    const tab = findTab(tabId);
    if (tab) {
      tab.runtime = { connected: false, stderr: payload?.stderr || "" };
      tab.activeRun = false;
      tab.pendingUi = [];
      const intentional = !!payload?.stopped || !!tab.suspending || !!tab.suspended;
      tab.status = intentional ? "idle" : "error";
      tab.subtitle = intentional ? "已休眠" : "引擎已退出";
      if (intentional) tab.suspended = true;
      persistTabs();
    }
    return;
  }
  const unexpected = handlePiExit(payload);
  if (!unexpected) return;
  const tab = activeTab();
  if (tab) {
    tab.runtime = { connected: false, stderr: payload?.stderr || "" };
    tab.activeRun = false;
    tab.pendingUi = [];
    tab.status = "error";
    tab.subtitle = "引擎已退出";
    persistTabs();
  }
});

// ---------------------------------------------------------------------------
// DOM Event Wiring
// ---------------------------------------------------------------------------
chatTitleEl?.addEventListener("click", () => startTopbarThreadRename());
workspacePill?.addEventListener("click", (e) => {
  e.stopPropagation();
  toggleWorkspaceMenu();
});
topbarOpenBtn?.addEventListener("click", (e) => {
  e.stopPropagation();
  toggleTopbarOpenMenu();
});
inspectorToggleBtn?.addEventListener("click", () => {
  setPage("chat");
  toggleInspector();
});

document.addEventListener("click", (e) => {
  if (!e.target.closest(".topbar-menu-anchor")) {
    closeAllTopbarMenus();
  }
});

// Suppress WKWebView's default Reload / Inspect Element context menu everywhere
// except editable fields and intentional text selections.
document.addEventListener("contextmenu", (e) => {
  if (e.defaultPrevented) return;
  const target = e.target;
  const isEditable =
    target &&
    typeof target.closest === "function" &&
    Boolean(target.closest("input, textarea, [contenteditable='true']"));
  if (isEditable) return;

  const selection = window.getSelection?.();
  const hasSelection = Boolean(selection && selection.toString().trim().length > 0);
  const inSelectable =
    hasSelection &&
    target &&
    typeof target.closest === "function" &&
    Boolean(target.closest(".selectable, .md, pre, code, .diff-code, .file-preview-body"));
  if (inSelectable) return;

  e.preventDefault();
  closeAppContextMenu();
});

chatNewBtn?.addEventListener("click", () => {
  setPage("chat");
  startNewChat();
});
chatHistoryBtn?.addEventListener("click", () => {
  setPage("chat");
  toggleSidebar();
});
securityModeBtn?.addEventListener("click", (e) => {
  e.stopPropagation();
  setSecurityModeMenuOpen(!securityModeMenuOpen, {
    focusItem: !securityModeMenuOpen,
    restoreFocus: securityModeMenuOpen,
  });
});
securityModeMenu?.addEventListener("click", (e) => {
  const item = e.target.closest("[data-security-mode]");
  if (!item) return;
  setSecurityModeMenuOpen(false);
  setTabSecurityMode(item.dataset.securityMode);
  securityModeBtn?.focus({ preventScroll: true });
});
securityModeMenu?.addEventListener("keydown", (e) => {
  if (!securityModeMenuOpen || e.metaKey || e.ctrlKey || e.altKey) return;
  const items = [...securityModeMenu.querySelectorAll("[data-security-mode]")];
  if (!items.length) return;
  const activeIndex = Math.max(0, items.indexOf(document.activeElement));
  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    const delta = e.key === "ArrowDown" ? 1 : -1;
    items[(activeIndex + delta + items.length) % items.length].focus();
  } else if (e.key === "Home" || e.key === "End") {
    e.preventDefault();
    items[e.key === "Home" ? 0 : items.length - 1].focus();
  } else if (e.key === "Escape") {
    e.preventDefault();
    e.stopPropagation();
    setSecurityModeMenuOpen(false, { restoreFocus: true });
  } else if (e.key === "Tab") {
    setSecurityModeMenuOpen(false);
  }
});
document.addEventListener("pointerdown", (e) => {
  if (!securityModeMenuOpen) return;
  if (e.target.closest("#security-mode-anchor")) return;
  setSecurityModeMenuOpen(false);
});

skillsRefreshBtn?.addEventListener("click", async () => {
  await refreshPiCommands();
  renderSkillsPage();
  toast("已刷新命令与技能列表", "success", 1600);
});
skillsSearchInput?.addEventListener("input", () => {
  skillsQuery = skillsSearchInput.value;
  renderSkillsPage();
});
skillsFilterPills?.addEventListener("click", (e) => {
  const pill = e.target.closest("[data-skill-filter]");
  if (!pill) return;
  skillsFilter = pill.dataset.skillFilter || "all";
  renderSkillsPage();
});

sendBtn?.addEventListener("click", () => {
  if (streaming) {
    abortPi();
    return;
  }
  send();
});

attachBtn?.addEventListener("click", () => {
  attachments.openPicker();
});

queueModeBtn?.addEventListener("click", () => {
  piSteerMode = piSteerMode === "steer" ? "followUp" : "steer";
  updateComposerControls();
});

composerShell?.addEventListener("click", (e) => {
  if (e.target.closest("button, input, textarea, [role='slider'], [role='dialog']")) return;
  typedInput.focus();
});

// Backend Form
function clearBackendError() {
  if (backendError) backendError.hidden = true;
  for (const input of [bName, bUrl]) {
    input?.classList.remove("is-invalid");
    input?.removeAttribute("aria-invalid");
  }
}

for (const input of [bName, bUrl]) {
  input?.addEventListener("input", clearBackendError);
}

backendsSyncBtn?.addEventListener("click", () => {
  syncBackendsToPi({ silent: false, reloadPi: true });
});

backendForm?.addEventListener("submit", async (e) => {
  e.preventDefault();
  const name = bName.value.trim();
  const baseUrl = bUrl.value.trim();
  if (!name || !baseUrl) {
    const missing = [];
    if (!name) missing.push(bName);
    if (!baseUrl) missing.push(bUrl);
    clearBackendError();
    for (const input of missing) {
      input.classList.add("is-invalid");
      input.setAttribute("aria-invalid", "true");
    }
    backendError.hidden = false;
    missing[0].focus();
    return;
  }
  clearBackendError();
  const id = `b-${Date.now()}`;
  backends.push({ id, name, baseUrl, apiKey: bKey.value.trim() });
  saveBackends();
  renderBackendList();
  bName.value = "";
  bUrl.value = "";
  bKey.value = "";
  bName.focus();
  await syncBackendsToPi({ silent: true, reloadPi: true });
  toast(`已添加服务「${name}」并同步到 Pi`, "success", 2200);
});

// Pi Settings Wiring
piResumeInput?.addEventListener("change", () => {
  piSettings.resume = piResumeInput.checked;
  savePiSettings();
});
piApproveInput?.addEventListener("change", () => {
  piSettings.approveProject = piApproveInput.checked;
  savePiSettings();
});
piAutoSuspendInput?.addEventListener("change", () => {
  piSettings.autoSuspendIdle = piAutoSuspendInput.checked;
  savePiSettings();
  if (piSettings.autoSuspendIdle) suspendIdleTabs();
  toast(
    piSettings.autoSuspendIdle ? "已开启后台会话自动休眠" : "已关闭后台会话自动休眠",
    "info",
    1800
  );
});
piImportSessionsInput?.addEventListener("change", async () => {
  if (piImportSessionsInput.checked) {
    await enableSessionImport();
    return;
  }
  piSettings.importSessions = false;
  savePiSettings();
  piSessions = [];
  renderSidebar();
  if (historyOpen) refreshSessionDrawer();
  toast("已隐藏本机 Pi 会话", "info", 2000);
});
piBudgetInput?.addEventListener("change", () => {
  const value = Math.max(0, Number(piBudgetInput.value) || 0);
  piSettings.budgetUsd = value;
  piBudgetInput.value = String(value);
  savePiSettings();
});
piReconnectBtn?.addEventListener("click", async () => {
  await syncBackendsToPi({ silent: true, reloadPi: false });
  const ok = await connectPi({ restart: true, restoreHistory: true });
  if (ok) toast("已重启内置 Pi 引擎", "success", 2000);
});
piNewSessionBtn?.addEventListener("click", newPiSession);

diagCopyBtn?.addEventListener("click", async () => {
  try {
    const [info, status, paths, audit, checkpoints] = await Promise.all([
      invoke("pi_info").catch(() => null),
      invoke("pi_status", { tabId: CURRENT_TAB_ID }).catch(() => null),
      invoke("policy_paths").catch(() => null),
      invoke("policy_audit_list", { limit: 20 }).catch(() => []),
      invoke("checkpoint_list", {
        root: effectiveTabCwd(activeTab()),
      }).catch(() => []),
    ]);
    const diagnosis = {
      app: "mina",
      version: APP_VERSION,
      platform: navigator.userAgent,
      pi: info,
      piStatus: status,
      model: pi.state?.model ? piModelKey(pi.state.model) : piSettings.model,
      thinking: pi.state?.thinkingLevel || piSettings.thinking,
      safetyMode: normalizeSecurityMode(activeTab()?.securityMode),
      checks: securityCenter?.getChecks?.() || null,
      checkResults: securityCenter?.getResults?.() || [],
      checkpointCount: Array.isArray(checkpoints) ? checkpoints.length : null,
      recentAudit: audit,
      recentEvents: piEventLog.slice(-160),
      stderr: String(pi.stderr || "").slice(-4000),
      paths,
    };
    await copyText(JSON.stringify(diagnosis, null, 2));
    toast("诊断信息已复制到剪贴板", "success", 2400);
  } catch (error) {
    toast(`生成诊断信息失败：${errorText(error)}`, "error");
  }
});
checkUpdateBtn?.addEventListener("click", async () => {
  checkUpdateBtn.disabled = true;
  checkUpdateBtn.textContent = "检查中…";
  try {
    const info = await invoke("check_update");
    const latest = String(info?.tag || "").replace(/^v/, "");
    if (!latest || latest === APP_VERSION) {
      toast(`已是最新版本 v${APP_VERSION}`, "success", 2200);
      return;
    }
    const ok = await openConfirmModal({
      title: `发现新版本 ${info.tag || latest}`,
      message: info.name || latest,
      note: String(info.body || "").slice(0, 500),
      confirmLabel: "打开发布页",
    });
    if (!ok) return;
    const openUrl = window.__TAURI__?.opener?.openUrl;
    if (typeof openUrl === "function") {
      await openUrl(info.url);
    } else {
      await copyText(info.url);
      toast("发布页链接已复制到剪贴板", "info", 2400);
    }
  } catch (error) {
    toast(`检查更新失败：${errorText(error)}`, "error", 3200);
  } finally {
    checkUpdateBtn.disabled = false;
    checkUpdateBtn.textContent = "检查更新";
  }
});

diagOpenBtn?.addEventListener("click", async () => {
try {
  const paths = await invoke("policy_paths");
  if (paths?.dataDir) {
    await invoke("workspace_open_external", {
      path: paths.dataDir,
      target: "finder",
    });
  }
} catch (error) {
  toast(`打开数据目录失败：${errorText(error)}`, "error");
}
});

// Pi Drawer Wiring
drawerRename?.addEventListener("click", startRenameSession);
drawerName?.addEventListener("click", startRenameSession);
drawerFork?.addEventListener("click", showForkMessages);
drawerClone?.addEventListener("click", clonePiSession);
drawerCompact?.addEventListener("click", compactPiSession);
drawerExport?.addEventListener("click", exportPiSession);
drawerArchive?.addEventListener("click", () => {
  if (activeTabId) archiveLiveTab(activeTabId);
});
drawerDelete?.addEventListener("click", () => {
  if (activeTabId) deleteLiveTab(activeTabId);
});
drawerForksClose?.addEventListener("click", () => drawerForks.classList.add("hidden"));

drawerAutoCompact?.addEventListener("change", async () => {
  const enabled = drawerAutoCompact.checked;
  try {
    await piRequest({ type: "set_auto_compaction", enabled });
    if (pi.state) pi.state.autoCompactionEnabled = enabled;
  } catch (error) {
    drawerAutoCompact.checked = !enabled;
    toast(`设置自动压缩失败：${errorText(error)}`, "error");
  }
});

drawerAutoRetry?.addEventListener("change", async () => {
  const enabled = drawerAutoRetry.checked;
  piSettings.autoRetry = enabled;
  savePiSettings();
  if (!pi.connected) return;
  try {
    await piRequest({ type: "set_auto_retry", enabled });
  } catch (error) {
    drawerAutoRetry.checked = !enabled;
    piSettings.autoRetry = !enabled;
    savePiSettings();
    toast(`设置自动重试失败：${errorText(error)}`, "error");
  }
});

// Pi Extension UI Modal Wiring
piUiCancel?.addEventListener("click", cancelPiUi);
piUiConfirm?.addEventListener("click", confirmPiUi);
piUiScrim?.addEventListener("click", cancelPiUi);
piUiInput?.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    confirmPiUi();
  }
});
piUiEditor?.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
    e.preventDefault();
    confirmPiUi();
  }
});

// Global Keyboard Shortcuts
document.addEventListener("keydown", (e) => {
   if (e.isComposing) return;
   if (e.defaultPrevented) return;
   if (quickOpen?.isOpen()) return;

   if (e.key === "Escape") {
    if (securityModeMenuOpen) {
      e.preventDefault();
      setSecurityModeMenuOpen(false, { restoreFocus: true });
      return;
    }
    const restoreTopbarFocus =
      Boolean(workspaceMenu?.contains(document.activeElement)) ||
      Boolean(topbarOpenMenu?.contains(document.activeElement));
    closeAllTopbarMenus({ restoreFocus: restoreTopbarFocus });
    if (isAppContextMenuOpen()) {
      e.preventDefault();
      closeAppContextMenu({ restoreFocus: true });
      return;
    }
    if (activeConfirmResolve) {
      e.preventDefault();
      closeConfirmModal(false);
      return;
    }
    if (piUiActive) {
      e.preventDefault();
      cancelPiUi();
      return;
    }
    if (modelPickerModal.isOpen()) {
      e.preventDefault();
      modelPickerModal.close();
      return;
    }
    if (globalCommandModal.isOpen()) {
      e.preventDefault();
      globalCommandModal.close();
      return;
    }
    if (thinkingSlider.isOpen()) {
      e.preventDefault();
      thinkingSlider.close();
      return;
    }
    if (commandPalette.isOpen()) {
      e.preventDefault();
      commandPalette.close();
      return;
    }
    if (sidebarOpen && isSidebarDrawerMode()) {
      e.preventDefault();
      closeSidebar();
      return;
    }
    if (inspectorOpen && isInspectorDrawerMode()) {
      e.preventDefault();
      closeInspector();
      return;
    }
    if (currentPage !== "chat") {
      e.preventDefault();
      setPage("chat");
      return;
    }
    if (inspectorOpen) {
      e.preventDefault();
      closeInspector();
      return;
    }
  }

  if (piUiActive || modelPickerModal.isOpen()) return;
  if (activeConfirmResolve) {
    if (e.key === "Enter") {
      e.preventDefault();
      closeConfirmModal(true);
    }
    return;
  }

  if ((e.metaKey || e.ctrlKey) && (e.key === "k" || e.key === "K")) {
    e.preventDefault();
    if (globalCommandModal.isOpen()) globalCommandModal.close();
    else globalCommandModal.open();
    return;
  }

  if (globalCommandModal.isOpen()) return;

  if ((e.metaKey || e.ctrlKey) && !e.shiftKey && (e.key === "p" || e.key === "P")) {
    e.preventDefault();
    quickOpen?.open("files");
    return;
  }

  if ((e.metaKey || e.ctrlKey) && e.shiftKey && (e.key === "F" || e.key === "f")) {
    e.preventDefault();
    quickOpen?.open("text");
    return;
  }

  if ((e.metaKey || e.ctrlKey) && !e.shiftKey && (e.key === "b" || e.key === "B")) {
    e.preventDefault();
    toggleSidebar();
    return;
  }

  if ((e.metaKey || e.ctrlKey) && !e.shiftKey && e.key === "\\") {
    e.preventDefault();
    setPage("chat");
    toggleInspector();
    return;
  }

  if ((e.metaKey || e.ctrlKey) && e.shiftKey && (e.key === "D" || e.key === "d")) {
    e.preventDefault();
    setPage("chat");
    toggleInspector("diff");
    return;
  }

  if ((e.metaKey || e.ctrlKey) && e.shiftKey && (e.key === "E" || e.key === "e")) {
    e.preventDefault();
    setPage("chat");
    toggleInspector("files");
    return;
  }

  if ((e.metaKey || e.ctrlKey) && e.shiftKey && (e.key === "S" || e.key === "s")) {
    e.preventDefault();
    setPage("chat");
    toggleInspector("session");
    return;
  }

  if ((e.metaKey || e.ctrlKey) && !e.shiftKey && (e.key === "n" || e.key === "N")) {
    e.preventDefault();
    setPage("chat");
    startNewChat();
    return;
  }

  if ((e.metaKey || e.ctrlKey) && e.key === ",") {
    e.preventDefault();
    if (currentPage === "settings") setPage("chat");
    else openSettings();
  }
});

// ---------------------------------------------------------------------------
// Init
// ---------------------------------------------------------------------------
async function bootstrap() {
  applyThemeAndAccent(currentTheme());
  applyFontPx(loadFontPx());
  initReduceMotion();
  renderEmptyTitle();

  pinnedProjects = loadPinnedProjects();
  archivedProjects = loadStoredSet(ARCHIVED_PROJECTS_KEY);
  archivedSessions = loadStoredSet(ARCHIVED_SESSIONS_KEY);
  initTabs();
  const restoredQueue = activeTab()?.queue;
  const queuedTexts = [
    ...(restoredQueue?.steering || []),
    ...(restoredQueue?.followUp || []),
  ].filter(Boolean);
  if (queuedTexts.length) {
    typedInput.setValue(queuedTexts.join("\n\n"));
    if (activeTab()) activeTab().queue = { steering: [], followUp: [] };
    persistTabs();
    toast("已把上次未发送的队列放回输入框", "info", 2600);
  }
  const interruptedTabs = piTabs.filter((tab) => tab.interrupted);
  if (interruptedTabs.length) {
    for (const tab of interruptedTabs) tab.interrupted = false;
    persistTabs();
    toast(
      `检测到 ${interruptedTabs.length} 个上次运行中断的会话，可在检查点中回滚`,
      "warning",
      4200
    );
  }

  try {
    const savedOpen = localStorage.getItem(SIDEBAR_OPEN_KEY);
    sidebarOpen = savedOpen !== "false";
    const savedInspOpen = localStorage.getItem(INSPECTOR_OPEN_KEY);
    inspectorOpen = savedInspOpen === "true";
    const savedInspTab = localStorage.getItem(INSPECTOR_TAB_KEY);
    inspectorTab = ["files", "checks", "checkpoints", "session"].includes(savedInspTab)
      ? savedInspTab
      : "diff";
  } catch (_) {
    sidebarOpen = true;
    inspectorOpen = false;
    inspectorTab = "diff";
  }
  if (window.matchMedia?.("(max-width: 720px)").matches) {
    sidebarOpen = false;
    inspectorOpen = false;
  }

  securityCenter = createSecurityCenter({
    invoke,
    toast,
    getRoot: () => effectiveTabCwd(activeTab()),
    onChecksUpdate: () => checksPanel?.refresh(),
  });
  checksPanel = createChecksPanel({
    securityCenter,
    onOpenSettings: () => openSettings("verification"),
    onSendToAgent: (text) => {
      if (!text) return;
      setPage("chat");
      typedInput.setValue(text);
      typedInput.focus();
      updateSendEnabled();
    },
  });
  hunkReview = createHunkReview({
    invoke,
    toast,
    getRoot: () => effectiveTabCwd(activeTab()),
    getTabId: () => activeTabId,
    requestConfirm: openConfirmModal,
    onReverted: () => {
      codexInspector?.refreshGit({ silent: false });
      codexInspector?.refreshFiles();
      checkpointsPanel?.refresh();
      securityCenter?.loadChecks();
    },
  });
  projectRules = createProjectRules({
    invoke,
    toast,
    getRoot: () => effectiveTabCwd(activeTab()),
  });
  gitCommitDialog = createGitCommitDialog({
    rootEl: gitCommitModalEl,
    invoke,
    getRoot: () => effectiveTabCwd(activeTab()),
    onCommitted: () => {
      codexInspector?.refreshGit({ silent: true });
      codexInspector?.refreshFiles();
      checkpointsPanel?.refresh();
      securityCenter?.loadChecks();
    },
    onToast: toast,
  });
  quickOpen = createQuickOpen({
    rootEl: quickOpenModalEl,
    invoke,
    getRoot: () => effectiveTabCwd(activeTab()),
    onInsertPath: (rel) => insertWorkspacePath(rel),
    onOpenFile: (rel, line) => {
      setPage("chat");
      openInspector("files");
      codexInspector?.openFile?.(rel, line);
    },
    onToast: toast,
  });
  checkpointsPanel = createCheckpointsPanel({
    invoke,
    toast,
    getRoot: () => effectiveTabCwd(activeTab()),
    getTabId: () => activeTabId,
    requestConfirm: openConfirmModal,
    isBusy: () => !!(streaming || piRun.active),
    onReviewHunks: async (item) => {
      const dir = effectiveTabCwd(activeTab());
      if (!dir) return;
      try {
        const diff = await invoke("checkpoint_diff", { root: dir, id: item.id });
        hunkReview?.openFromCheckpoint({ root: dir, id: item.id, diff });
      } catch (error) {
        toast(`读取检查点差异失败：${errorText(error)}`, "error");
      }
    },
    onRestored: () => {
      codexInspector?.refreshGit({ silent: true });
      codexInspector?.refreshFiles();
      securityCenter?.loadChecks();
    },
  });
  initCodexShell();
  securityCenter.loadAll();
  syncSidebarUi();
  renderBackendList();
  renderPiSettings();
  renderModelDisplay();
  updateComposerControls();
  showEmptyUi();

  resolvedDefaultDir = normalizeDirPath(
    await invoke("workspace_default_dir").catch(() => "")
  );
  const initialDir = normalizeDirPath(activeTab()?.cwd || "");
  updateWorkspaceChrome(initialDir);
  if (initialDir) {
    codexInspector?.setRootDir(initialDir).catch(() => {});
    securityCenter?.loadChecks();
  } else {
    setPiStatus("idle", "未选择工作目录");
  }

  // Populate sidebar history immediately without waiting for Pi RPC
  fetchPiSessionList().then(() => renderSidebar());

  invoke("pi_info")
    .then((info) => {
      if (info?.version) {
        piBundleVersion = info.version;
        renderPiSettings();
      }
    })
    .catch(() => {});

  const restoredTab = activeTab();
  if (initialDir && piSettings.resume && restoredTab?.sessionFile) {
    await connectPi({ restoreHistory: true });
  } else if (initialDir) {
    setPiStatus("idle", "未启动");
  }
  window.setInterval(() => {
    if (piSettings.autoSuspendIdle !== false) {
      suspendIdleTabs().catch(() => {});
    }
  }, 60_000);
}

bootstrap();
