import { iconSvg } from "./icons.js";

const POLICY_MODE_HINTS = {
  "read-only": "只读工具可用；写入与命令执行会被拒绝",
  standard: "工作区编辑自动允许，高风险操作需要确认",
  auto: "工作区编辑与常见命令自动允许，高风险操作仍确认",
  full: "不弹确认；硬拒绝规则仍然生效，仅对可信项目使用",
};

const DEFAULT_TIMEOUT_MS = 180000;

function element(id) {
  return document.getElementById(id);
}

function makeId(prefix) {
  return `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
}

function decisionLabel(value) {
  return value === "deny" ? "拒绝" : value === "allow" ? "允许" : "询问";
}

function statusLabel(result) {
  if (!result) return "未运行";
  if (result.status === "passed") return "通过";
  if (result.status === "timeout") return "超时";
  if (result.status === "error") return "错误";
  return "失败";
}

function formatTime(seconds) {
  if (!seconds) return "--:--";
  return new Date(seconds * 1000).toLocaleTimeString([], {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

/**
 * Drives the Security and Verification settings panels plus the checks data
 * shared with the right inspector. Kept out of main.js so the UI module owns
 * its own state and event wiring.
 */
export function createSecurityCenter({ invoke, toast, getRoot, onChecksUpdate, onModeChange } = {}) {
  const dom = {
    mode: element("policy-mode"),
    modeHint: element("policy-mode-hint"),
    rules: element("policy-rules"),
    ruleCount: element("policy-rule-count"),
    ruleForm: element("policy-rule-form"),
    ruleTool: element("policy-rule-tool"),
    rulePattern: element("policy-rule-pattern"),
    ruleDecision: element("policy-rule-decision"),
    ruleError: element("policy-rule-error"),
    audit: element("policy-audit-list"),
    auditRefresh: element("policy-audit-refresh"),
    auditClear: element("policy-audit-clear"),
    checks: element("checks-config-list"),
    detect: element("checks-detect-btn"),
    checkForm: element("check-add-form"),
    checkName: element("check-name"),
    checkCommand: element("check-command"),
    checkError: element("check-form-error"),
    autoRun: element("checks-auto-run"),
    doneGate: element("checks-done-gate"),
    save: element("checks-save-btn"),
    run: element("checks-run-btn"),
    status: element("checks-settings-status"),
  };

  let policy = null;
  let audit = [];
  let checks = { configured: false, checks: [], autoRun: [], doneGate: false };
  let results = [];
  let busy = false;
  let runToken = 0;
  let statusText = "";
  let initialized = false;

  const root = () => String(getRoot?.() || "").trim();

  function notifyChecks() {
    onChecksUpdate?.({
      checks,
      results,
      busy,
      statusText,
    });
  }

  function renderPolicy() {
    if (!policy) return;
    if (dom.mode && document.activeElement !== dom.mode) {
      dom.mode.value = policy.mode || "standard";
    }
    if (dom.modeHint) {
      dom.modeHint.textContent = POLICY_MODE_HINTS[policy.mode] || POLICY_MODE_HINTS.standard;
    }
    const rules = Array.isArray(policy.rules) ? policy.rules : [];
    if (dom.ruleCount) dom.ruleCount.textContent = `${rules.length} 条`;
    if (!dom.rules) return;
    dom.rules.innerHTML = "";
    if (!rules.length) {
      const empty = document.createElement("div");
      empty.className = "policy-empty";
      empty.textContent = "暂无自定义规则，使用模式默认策略。";
      dom.rules.appendChild(empty);
      return;
    }
    for (const rule of rules) {
      const row = document.createElement("div");
      row.className = "policy-rule";
      row.dataset.decision = rule.decision || "ask";

      const tool = document.createElement("span");
      tool.className = "policy-rule-tool";
      tool.textContent = rule.tool || "*";

      const pattern = document.createElement("code");
      pattern.className = "policy-rule-pattern";
      pattern.textContent = rule.pattern || "（任意）";
      pattern.title = rule.note || "";

      const decision = document.createElement("span");
      decision.className = "policy-decision";
      decision.dataset.decision = rule.decision || "ask";
      decision.textContent = decisionLabel(rule.decision);

      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "icon-btn icon-btn-xs";
      remove.title = "删除规则";
      remove.setAttribute("aria-label", "删除规则");
      remove.innerHTML = iconSvg("close", { size: 12 });
      remove.addEventListener("click", async () => {
        policy.rules = policy.rules.filter((item) => item.id !== rule.id);
        await savePolicy("规则已删除");
      });

      row.append(tool, pattern, decision, remove);
      dom.rules.appendChild(row);
    }
  }

  function renderAudit() {
    if (!dom.audit) return;
    dom.audit.innerHTML = "";
    if (!audit.length) {
      const empty = document.createElement("div");
      empty.className = "policy-empty";
      empty.textContent = "暂无工具调用记录。";
      dom.audit.appendChild(empty);
      return;
    }
    for (const entry of audit) {
      const row = document.createElement("div");
      row.className = "policy-audit-row";
      row.dataset.decision = entry.decision || "allow";

      const time = document.createElement("span");
      time.className = "policy-audit-time num";
      time.textContent = formatTime(entry.timestamp);

      const tool = document.createElement("span");
      tool.className = "policy-audit-tool";
      tool.textContent = entry.tool || "tool";

      const summary = document.createElement("span");
      summary.className = "policy-audit-summary";
      summary.textContent = entry.summary || "";
      summary.title = entry.summary || "";

      const decision = document.createElement("span");
      decision.className = "policy-decision";
      decision.dataset.decision = entry.decision || "allow";
      decision.textContent = decisionLabel(entry.decision);

      row.append(time, tool, summary, decision);
      dom.audit.appendChild(row);
    }
  }

  function renderChecks() {
    if (!dom.checks) return;
    const resultMap = new Map(results.map((result) => [result.id, result]));
    dom.checks.innerHTML = "";
    if (!checks.checks.length) {
      const empty = document.createElement("div");
      empty.className = "policy-empty";
      empty.textContent = "尚未配置检查。点击“自动探测”或手动添加一条命令。";
      dom.checks.appendChild(empty);
    }
    for (const check of checks.checks) {
      const row = document.createElement("div");
      row.className = "check-config-row";

      const main = document.createElement("div");
      main.className = "check-config-main";
      const name = document.createElement("span");
      name.className = "check-config-name";
      name.textContent = check.name || check.id;
      const command = document.createElement("code");
      command.className = "check-config-command";
      command.textContent = check.command;
      main.append(name, command);

      const status = document.createElement("span");
      const result = resultMap.get(check.id);
      status.className = "check-config-status";
      if (busy) {
        status.textContent = "运行中";
        status.dataset.state = "running";
      } else {
        status.textContent = statusLabel(result);
        status.dataset.state = result?.status || "idle";
      }

      const remove = document.createElement("button");
      remove.type = "button";
      remove.className = "icon-btn icon-btn-xs";
      remove.title = "删除检查";
      remove.setAttribute("aria-label", "删除检查");
      remove.innerHTML = iconSvg("close", { size: 12 });
      remove.addEventListener("click", () => {
        checks.checks = checks.checks.filter((item) => item.id !== check.id);
        checks.autoRun = (checks.autoRun || []).filter((id) => id !== check.id);
        renderChecks();
        notifyChecks();
      });

      row.append(main, status, remove);
      dom.checks.appendChild(row);
    }
    if (dom.autoRun) dom.autoRun.checked = (checks.autoRun || []).length > 0;
    if (dom.doneGate) dom.doneGate.checked = !!checks.doneGate;
    renderStatus();
  }

  function renderStatus() {
    if (!dom.status) return;
    if (busy) {
      dom.status.textContent = statusText || "正在运行检查…";
      dom.status.dataset.state = "running";
      return;
    }
    if (!results.length) {
      dom.status.textContent = checks.configured ? "检查已配置，尚未运行" : "尚未配置检查";
      dom.status.dataset.state = "idle";
      return;
    }
    const passed = results.filter((result) => result.status === "passed").length;
    const failed = results.length - passed;
    dom.status.textContent = failed
      ? `${results.length} 个检查：${passed} 通过，${failed} 未通过`
      : `${results.length} 个检查全部通过`;
    dom.status.dataset.state = failed ? "failed" : "passed";
  }

  async function savePolicy(message = "") {
    if (!policy) return;
    try {
      policy = await invoke("policy_set", { policy });
      renderPolicy();
      if (message) toast(message, "success", 1800);
      return policy;
    } catch (error) {
      toast(`保存安全策略失败：${error}`, "error");
    }
  }

  async function loadPolicy({ silent = true } = {}) {
    try {
      policy = await invoke("policy_get");
      renderPolicy();
    } catch (error) {
      if (!silent) toast(`读取安全策略失败：${error}`, "error");
    }
  }

  async function loadAudit({ silent = true } = {}) {
    try {
      audit = await invoke("policy_audit_list", { limit: 120 });
      renderAudit();
    } catch (error) {
      if (!silent) toast(`读取审计日志失败：${error}`, "error");
    }
  }

  async function loadChecks({ silent = true } = {}) {
    const dir = root();
    if (!dir) return;
    try {
      const payload = await invoke("checks_get", { root: dir });
      checks = {
        configured: !!payload?.configured,
        checks: Array.isArray(payload?.checks) ? payload.checks : [],
        autoRun: Array.isArray(payload?.autoRun) ? payload.autoRun : [],
        doneGate: !!payload?.doneGate,
      };
      renderChecks();
      notifyChecks();
    } catch (error) {
      if (!silent) toast(`读取检查配置失败：${error}`, "error");
    }
  }

  async function saveChecks({ silent = false } = {}) {
    const dir = root();
    if (!dir) {
      toast("请先选择工作目录", "error");
      return false;
    }
    const autoRun = dom.autoRun?.checked
      ? checks.checks.map((check) => check.id)
      : [];
    try {
      const payload = await invoke("checks_save", {
        root: dir,
        checks: checks.checks,
        autoRun,
        doneGate: !!dom.doneGate?.checked,
      });
      checks = {
        configured: true,
        checks: payload?.checks || [],
        autoRun: payload?.autoRun || [],
        doneGate: !!payload?.doneGate,
      };
      renderChecks();
      notifyChecks();
      if (!silent) toast("检查配置已保存", "success", 1800);
      return true;
    } catch (error) {
      toast(`保存检查配置失败：${error}`, "error");
      return false;
    }
  }

  async function detectChecks() {
    const dir = root();
    if (!dir) {
      toast("请先选择工作目录", "error");
      return;
    }
    try {
      const detected = await invoke("checks_detect", { root: dir });
      if (!Array.isArray(detected) || !detected.length) {
        toast("没有探测到可用的检查命令", "info");
        return;
      }
      const existing = new Set(checks.checks.map((check) => check.id));
      for (const check of detected) {
        if (!existing.has(check.id)) checks.checks.push(check);
      }
      renderChecks();
      notifyChecks();
      toast(`已加入 ${detected.length} 个探测结果，保存后生效`, "success", 2400);
    } catch (error) {
      toast(`探测检查命令失败：${error}`, "error");
    }
  }

  function addCheck() {
    const name = dom.checkName?.value.trim() || "";
    const command = dom.checkCommand?.value.trim() || "";
    if (!name || !command) {
      if (dom.checkError) dom.checkError.hidden = false;
      return;
    }
    if (dom.checkError) dom.checkError.hidden = true;
    checks.checks.push({
      id: makeId("check"),
      name,
      command,
      timeoutMs: DEFAULT_TIMEOUT_MS,
    });
    if (dom.checkName) dom.checkName.value = "";
    if (dom.checkCommand) dom.checkCommand.value = "";
    renderChecks();
    notifyChecks();
  }

  async function runChecks({ silent = false } = {}) {
    const dir = root();
    if (!dir) {
      if (!silent) toast("请先选择工作目录", "error");
      return results;
    }
    if (!checks.checks.length) {
      if (!silent) toast("请先配置检查命令", "info");
      return results;
    }
    if (busy) return results;
    busy = true;
    const token = ++runToken;
    statusText = "正在运行检查…";
    renderChecks();
    notifyChecks();
    try {
      const next = await invoke("checks_run", {
        root: dir,
        checks: checks.checks,
      });
      if (token !== runToken) return results;
      results = Array.isArray(next) ? next : [];
      const failed = results.filter((result) => result.status !== "passed");
      if (!silent) {
        toast(
          failed.length
            ? `${failed.length} 个检查未通过`
            : `${results.length} 个检查全部通过`,
          failed.length ? "warning" : "success",
          2600
        );
      }
      return results;
    } catch (error) {
      if (!silent) toast(`运行检查失败：${error}`, "error");
      return [];
    } finally {
      if (token === runToken) {
        busy = false;
        statusText = "";
        renderChecks();
        notifyChecks();
      }
    }
  }

  async function maybeAutoRun() {
    const autoIds = checks.autoRun?.length
      ? checks.autoRun
      : checks.doneGate
        ? checks.checks.map((check) => check.id)
        : [];
    if (!autoIds.length) return [];
    const selected = checks.checks.filter((check) => autoIds.includes(check.id));
    if (!selected.length) return [];
    const previous = checks.checks;
    checks.checks = selected;
    const results = await runChecks({ silent: true });
    checks.checks = previous;
    renderChecks();
    notifyChecks();
    return results;
  }

  function bind() {
    if (initialized) return;
    initialized = true;
    dom.mode?.addEventListener("change", async () => {
      if (!policy) return;
      policy.mode = dom.mode.value;
      const saved = await savePolicy("权限模式已更新");
      if (saved) onModeChange?.(saved.mode);
    });
    dom.ruleForm?.addEventListener("submit", async (event) => {
      event.preventDefault();
      const pattern = dom.rulePattern?.value.trim() || "";
      if (!pattern) {
        if (dom.ruleError) dom.ruleError.hidden = false;
        return;
      }
      if (dom.ruleError) dom.ruleError.hidden = true;
      if (!policy) policy = { version: 1, mode: "standard", rules: [], projectTrust: {} };
      policy.rules = Array.isArray(policy.rules) ? policy.rules : [];
      policy.rules.unshift({
        id: makeId("rule"),
        tool: dom.ruleTool?.value || "*",
        pattern,
        decision: dom.ruleDecision?.value || "ask",
        scope: "global",
        note: "用户自定义",
      });
      if (dom.rulePattern) dom.rulePattern.value = "";
      await savePolicy("规则已添加");
    });
    dom.auditRefresh?.addEventListener("click", () => loadAudit({ silent: false }));
    dom.auditClear?.addEventListener("click", async () => {
      try {
        await invoke("policy_audit_clear");
        audit = [];
        renderAudit();
        toast("审计日志已清空", "success", 1600);
      } catch (error) {
        toast(`清空审计日志失败：${error}`, "error");
      }
    });
    dom.detect?.addEventListener("click", detectChecks);
    dom.checkForm?.addEventListener("submit", (event) => {
      event.preventDefault();
      addCheck();
    });
    dom.save?.addEventListener("click", () => saveChecks());
    dom.run?.addEventListener("click", async () => {
      if (checks.checks.length) await runChecks();
      else await detectChecks();
    });
    dom.autoRun?.addEventListener("change", () => {
      checks.autoRun = dom.autoRun.checked ? checks.checks.map((check) => check.id) : [];
      notifyChecks();
    });
    dom.doneGate?.addEventListener("change", () => {
      checks.doneGate = !!dom.doneGate.checked;
      notifyChecks();
    });
  }

  function loadAll() {
    bind();
    loadPolicy();
    loadAudit();
    loadChecks();
  }

  return {
    loadAll,
    loadPolicy,
    loadAudit,
    loadChecks,
    runChecks,
    maybeAutoRun,
    getChecks: () => checks,
    getResults: () => results,
    isBusy: () => busy,
    getStatusText: () => statusText,
    getMode: () => policy?.mode || "standard",
  };
}
