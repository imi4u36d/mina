/**
 * mina-guard
 *
 * Runs inside the bundled Pi process and enforces the policy written by the
 * Mina host. It is intentionally dependency-free: only Node built-ins and the
 * extension API are used, so it can load in a packaged app without npm install.
 */
import { appendFileSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { isAbsolute, relative, resolve, sep } from "node:path";

type Rule = {
  id?: string;
  tool?: string;
  pattern?: string;
  decision?: "allow" | "ask" | "deny";
  scope?: "global" | "project" | "session";
  note?: string;
};

type Policy = {
  mode?: "read-only" | "standard" | "auto" | "full";
  rules?: Rule[];
  projectTrust?: Record<string, string>;
};

const POLICY_PATH = process.env.MINA_POLICY_PATH || "";
const AUDIT_PATH = process.env.MINA_AUDIT_PATH || "";
const TAB_ID = process.env.MINA_TAB_ID || "";
const sessionAllowed = new Set<string>();
const PROCESS_MODE = ["read-only", "standard", "auto", "full"].includes(
  String(process.env.MINA_POLICY_MODE || "")
)
  ? String(process.env.MINA_POLICY_MODE)
  : "";

function readPolicyFile(): Policy {
  if (!POLICY_PATH) return { mode: "standard", rules: [] };
  try {
    const parsed = JSON.parse(readFileSync(POLICY_PATH, "utf8"));
    return parsed && typeof parsed === "object" ? parsed : { mode: "standard", rules: [] };
  } catch {
    return { mode: "standard", rules: [] };
  }
}

function readPolicy(): Policy {
  const policy = readPolicyFile();
  // Each Pi process owns one session; the mode comes from that session, never
  // from the shared policy file's legacy global mode.
  if (PROCESS_MODE) policy.mode = PROCESS_MODE as Policy["mode"];
  return policy;
}

function writePolicy(policy: Policy) {
  if (!POLICY_PATH) return;
  try {
    const tmp = `${POLICY_PATH}.tmp-${process.pid}`;
    writeFileSync(tmp, JSON.stringify(policy, null, 2) + "\n", "utf8");
    renameSync(tmp, POLICY_PATH);
  } catch {
    // A read-only app data directory must not break the agent; the decision
    // still applies for this call.
  }
}

function redact(value: string): string {
  return value
    .replace(/\b(sk-[A-Za-z0-9_-]{12,})\b/g, "sk-***")
    .replace(/\b(gh[pousr]_[A-Za-z0-9]{12,})\b/g, "gh***")
    .replace(/\b(Bearer\s+)[A-Za-z0-9._-]+/gi, "$1***")
    .replace(/\b(api[_-]?key\s*[=:]\s*)[^\s"']+/gi, "$1***")
    .slice(0, 400);
}

function audit(record: Record<string, unknown>) {
  if (!AUDIT_PATH) return;
  try {
    const line = JSON.stringify({
      id: `audit-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      timestamp: Math.floor(Date.now() / 1000),
      tabId: TAB_ID,
      ...record,
    });
    appendFileSync(AUDIT_PATH, line + "\n", "utf8");
  } catch {
    // Auditing is best-effort; never block a tool call because the log failed.
  }
}

function filePathOf(input: Record<string, unknown>): string {
  for (const key of ["path", "file_path", "filePath", "target"]) {
    const value = input?.[key];
    if (typeof value === "string" && value.trim()) return value.trim();
  }
  return "";
}

function summarize(tool: string, input: Record<string, unknown>): string {
  if (tool === "bash") {
    const command = typeof input?.command === "string" ? input.command : "";
    return redact(command.replace(/\s+/g, " ").trim());
  }
  const path = filePathOf(input);
  if (path) return redact(path);
  try {
    return redact(JSON.stringify(input ?? {}));
  } catch {
    return tool;
  }
}

function expandHome(value: string): string {
  const home = process.env.HOME || process.env.USERPROFILE || "";
  if (value === "~") return home;
  if (value.startsWith("~/")) return resolve(home, value.slice(2));
  return value;
}

function isOutsideCwd(path: string, cwd: string): boolean {
  if (!path) return false;
  const target = resolve(cwd, expandHome(path));
  const rel = relative(cwd, target);
  return rel === ".." || rel.startsWith(`..${sep}`) || isAbsolute(rel);
}

function isSensitive(path: string): boolean {
  const p = expandHome(path).replace(/\\/g, "/").toLowerCase();
  return (
    /(^|\/)\.env(\.|$)/.test(p) ||
    /(^|\/)\.ssh(\/|$)/.test(p) ||
    /(^|\/)\.aws(\/|$)/.test(p) ||
    /(^|\/)\.gnupg(\/|$)/.test(p) ||
    /(^|\/)(id_rsa|id_ed25519|credentials)(\.|$)/.test(p) ||
    /\.(pem|p12|pfx)$/.test(p) ||
    p.includes("library/keychains") ||
    p.includes("/etc/passwd") ||
    p.includes("/etc/shadow")
  );
}

function matchesRule(rule: Rule, tool: string, summary: string): boolean {
  if (!rule) return false;
  if (rule.tool && rule.tool !== "*" && rule.tool !== tool) return false;
  const pattern = (rule.pattern || "").trim();
  if (!pattern) return true;
  try {
    return new RegExp(pattern, "i").test(summary);
  } catch {
    return summary.toLowerCase().includes(pattern.toLowerCase());
  }
}

function decideFromRules(policy: Policy, tool: string, summary: string): "allow" | "ask" | "deny" | "" {
  const rules = Array.isArray(policy.rules) ? policy.rules : [];
  const hits = rules.filter((rule) => matchesRule(rule, tool, summary));
  if (hits.some((rule) => rule.decision === "deny")) return "deny";
  if (hits.some((rule) => rule.decision === "ask")) return "ask";
  if (hits.some((rule) => rule.decision === "allow")) return "allow";
  return "";
}

function classify(tool: string, input: Record<string, unknown>, policy: Policy) {
  const cwd = process.cwd();
  const path = filePathOf(input);
  const summary = summarize(tool, input);
  const ruleDecision = decideFromRules(policy, tool, summary);
  const mode = policy.mode || "standard";
  let level = 1;
  let reason = "工具调用";

  if (tool === "read" || tool === "grep" || tool === "find" || tool === "ls") {
    level = 0;
    reason = "只读操作";
  } else if (tool === "write" || tool === "edit") {
    level = 1;
    reason = "工作区编辑";
  } else if (tool === "bash") {
    const command = String(input?.command || "");
    level = 1;
    reason = "命令执行";
    if (
      /(^|[\s"'=])(\.env|\.ssh|\.aws|\.gnupg|id_rsa|id_ed25519|credentials)([\s"'/]|$)/i.test(command) ||
      /\/etc\/(passwd|shadow)/i.test(command)
    ) {
      return { level: 3, decision: "deny", reason: "命令访问受保护的敏感路径", summary, path: "" };
    }
    if (/^\s*(ls|pwd|cat|head|tail|wc|rg|grep|find|git\s+(status|diff|log|show)|npm\s+(test|run\s+(test|typecheck|lint))|pnpm\s+(test|run)|cargo\s+(test|check|build|clippy))\b/i.test(command)) {
      level = 0;
      reason = "常规只读或验证命令";
    }
    if (/\b(rm\s+-[^\s]*r[^\s]*f|rm\s+-[^\s]*f[^\s]*r|git\s+clean\s+-[^\s]*f|git\s+reset\s+--hard|git\s+checkout\s+--\s+\.)/i.test(command)) {
      level = 2;
      reason = "可能删除或覆盖工作区内容";
    }
    if (/\b(sudo|mkfs|shutdown|reboot|kill\s+-9\s+-1|dd\s+if=|:\(\)\s*\{|chmod\s+777\s+\/)/i.test(command)) {
      level = 3;
      reason = "高风险系统命令";
    }
    if (/\b(curl|wget)\b[^|]*\|\s*(sh|bash|zsh)\b/i.test(command)) {
      level = 3;
      reason = "从网络下载并直接执行";
    }
    if (/\bgit\s+push\b.*(--force|-f)\b/i.test(command)) {
      level = 3;
      reason = "强制推送会改写远端历史";
    }
    if (/\b(npm|pnpm|yarn|bun)\s+(install|add|remove|uninstall)\b|\b(pip|pip3|brew|apt|apt-get)\s+(install|uninstall)\b/i.test(command)) {
      level = 2;
      reason = "安装或移除依赖会修改环境";
    }
    if (path && isOutsideCwd(path, cwd)) {
      level = Math.max(level, 2);
      reason = "访问工作目录之外的路径";
    }
  } else {
    level = 1;
    reason = tool.startsWith("mcp__") ? "MCP 工具调用" : "工具调用";
  }

  if (path && isSensitive(path)) {
    return { level: 3, decision: "deny", reason: "受保护的敏感路径", summary, path };
  }
  if (path && isOutsideCwd(path, cwd)) {
    level = Math.max(level, 2);
    reason = "访问工作目录之外的路径";
  }
  if (mode === "read-only" && (tool === "bash" || tool === "write" || tool === "edit")) {
    return { level, decision: "deny", reason: "只读模式禁止写入或执行命令", summary, path };
  }

  let decision: "allow" | "ask" | "deny" = ruleDecision || "allow";
  if (!ruleDecision) {
    if (mode === "standard") decision = level >= 2 ? "ask" : "allow";
    else if (mode === "auto") decision = level >= 3 ? "ask" : "allow";
    else if (mode === "full") decision = "allow";
    else if (mode === "read-only") decision = level === 0 ? "allow" : "ask";
  }
  if (sessionAllowed.has(`${tool}:${summary}`)) decision = "allow";
  return { level, decision, reason, summary, path };
}

export default function (pi) {
  pi.on("tool_call", async (event, ctx) => {
    const tool = String(event?.toolName || "");
    const input = (event?.input || {}) as Record<string, unknown>;
    const policy = readPolicy();
    const risk = classify(tool, input, policy);
    if (risk.decision === "allow") {
      audit({
        tool,
        summary: risk.summary,
        level: risk.level,
        decision: "allow",
        scope: "mode",
        note: risk.reason,
      });
      return;
    }
    if (risk.decision === "deny") {
      audit({
        tool,
        summary: risk.summary,
        level: risk.level,
        decision: "deny",
        scope: "policy",
        note: risk.reason,
      });
      ctx.ui.notify(`mina 已阻止：${risk.reason}`, "warning");
      return { block: true, reason: `mina 已阻止：${risk.reason}` };
    }

    const title = `需要授权：${tool} · ${risk.reason}\n${risk.summary}`;
    const choice = await ctx.ui.select(
      title,
      ["允许一次", "本会话允许", "始终允许", "拒绝"],
      { blockedKind: "permission" }
    );
    if (!choice || choice === "拒绝") {
      audit({
        tool,
        summary: risk.summary,
        level: risk.level,
        decision: "deny",
        scope: "user",
        note: "用户在授权对话框中拒绝",
      });
      return { block: true, reason: "用户拒绝了该工具调用" };
    }
    if (choice === "本会话允许") {
      sessionAllowed.add(`${tool}:${risk.summary}`);
      audit({
        tool,
        summary: risk.summary,
        level: risk.level,
        decision: "allow",
        scope: "session",
        note: "用户允许本会话",
      });
      return;
    }
    if (choice === "始终允许") {
      const next = readPolicyFile();
      next.rules = Array.isArray(next.rules) ? next.rules : [];
      next.rules.unshift({
        id: `user-${Date.now()}`,
        tool,
        pattern: `^${risk.summary.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`,
        decision: "allow",
        scope: "project",
        note: "由用户在授权对话框中添加",
      });
      writePolicy(next);
      audit({
        tool,
        summary: risk.summary,
        level: risk.level,
        decision: "allow",
        scope: "always",
        note: "用户选择始终允许",
      });
      return;
    }
    audit({
      tool,
      summary: risk.summary,
      level: risk.level,
      decision: "allow",
      scope: "once",
      note: "用户允许一次",
    });
  });
}
