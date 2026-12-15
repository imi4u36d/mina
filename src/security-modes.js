// 运行模式是会话级状态：每个会话标签独立保存并传给自己的 Pi 进程。
export const DEFAULT_SECURITY_MODE = "standard";

export const SECURITY_MODES = [
  {
    id: "read-only",
    label: "只读",
    hint: "只读工具可用；写入与命令执行会被拒绝",
    icon: "eye",
  },
  {
    id: "standard",
    label: "标准",
    hint: "工作区编辑自动允许，高风险操作需要确认",
    icon: "shield",
  },
  {
    id: "auto",
    label: "自动编辑",
    hint: "工作区编辑与常见命令自动允许，高风险操作仍确认",
    icon: "sliders",
  },
  {
    id: "full",
    label: "全自动",
    hint: "不弹确认；硬拒绝规则仍然生效，仅对可信项目使用",
    icon: "zap",
  },
];

export function normalizeSecurityMode(value) {
  const id = String(value || "").trim();
  return SECURITY_MODES.some((mode) => mode.id === id)
    ? id
    : DEFAULT_SECURITY_MODE;
}

export function securityModeMeta(value) {
  const id = normalizeSecurityMode(value);
  return SECURITY_MODES.find((mode) => mode.id === id) || SECURITY_MODES[1];
}
