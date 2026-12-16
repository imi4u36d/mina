// SPDX-License-Identifier: MIT
// Namespace: common — flat key -> string. zh is the source of truth.
export default {
  // Chrome.tsx — Topbar
  settings: "设置",
  settingsTooltip: "设置  ⌘,",
  engineStarting: "{{name}} 正在启动",
  engineStopped: "{{name}} 已停止",
  overview: "概览",
  chat: "对话",
  pageSwitch: "页面切换",
  decodeRate: "实时解码速度",
  // Chrome.tsx — engine status glyph
  noEngineInstalled: "还没有安装引擎",
  stateRunning: "运行中",
  switching: "切换中",
  stateStarting: "启动中",
  stateFailed: "异常",
  stateStopped: "未运行",
  notInstalled: "未安装",
  stop: "停止",
  restart: "重启",
  start: "启动",
  goInstall: "去安装",
  statusAria: "{{name}}{{state}}，点击{{action}}",
  statusTitle: "{{name}} · {{state}}，点击{{action}}",
  // Chrome.tsx — BootScreen
  bootFatal: "界面没有连上 Rust 后端",
  retry: "重试",
  bootLoading: "正在读取引擎、模型与会话…",
  // ui.tsx — shared primitives
  search: "搜索",
  clearSearch: "清除搜索",
  selectPlaceholder: "请选择",
  close: "关闭",
  copy: "复制",
  copied: "已复制",
  attachment: "附件",
  // ToastHost.tsx
  copyErrorDetails: "复制错误详情",
  copyDetails: "复制详情",
  dismissNotification: "关闭通知",
  clickToDismiss: "点击关闭",
  notifications: "通知",
};
