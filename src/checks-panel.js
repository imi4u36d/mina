import { iconSvg } from "./icons.js";

function statusText(result, busy) {
  if (busy) return "运行中";
  if (!result) return "未运行";
  if (result.status === "passed") return "通过";
  if (result.status === "timeout") return "超时";
  if (result.status === "error") return "错误";
  return "失败";
}

function formatDuration(ms) {
  const value = Number(ms) || 0;
  if (value >= 1000) return `${(value / 1000).toFixed(value >= 10000 ? 0 : 1)}s`;
  return `${Math.round(value)}ms`;
}

/**
 * Right-inspector verification panel. It reads state from the security center
 * so the settings page and inspector never disagree about configured checks.
 */
export function createChecksPanel({ securityCenter, onOpenSettings, onSendToAgent } = {}) {
  const root = document.createElement("div");
  root.className = "checks-panel";
  root.innerHTML = `
    <div class="checks-panel-head">
      <div class="checks-panel-title">
        <span>验证</span>
        <span class="checks-panel-state" data-checks-state>未配置</span>
      </div>
      <div class="checks-panel-actions">
        <button type="button" class="btn btn-xs" data-checks-run>运行</button>
        <button type="button" class="btn btn-xs" data-checks-settings>配置</button>
      </div>
    </div>
    <div class="checks-panel-list" data-checks-list></div>
    <div class="checks-panel-summary hidden" data-checks-summary>
      <span data-checks-summary-text></span>
      <button type="button" class="btn btn-xs btn-ghost" data-checks-send>发送给 Agent</button>
    </div>
  `;

  const stateEl = root.querySelector("[data-checks-state]");
  const runBtn = root.querySelector("[data-checks-run]");
  const settingsBtn = root.querySelector("[data-checks-settings]");
  const listEl = root.querySelector("[data-checks-list]");
  const summaryEl = root.querySelector("[data-checks-summary]");
  const summaryText = root.querySelector("[data-checks-summary-text]");
  const sendBtn = root.querySelector("[data-checks-send]");

  function failureSummary(results) {
    return results
      .filter((result) => result.status !== "passed")
      .map((result) => {
        const status = statusText(result, false);
        const output = String(result.output || "").trim().split("\n").slice(-40).join("\n");
        return `检查「${result.name}」${status}（exit ${result.exitCode ?? "?"}）\n$ ${result.command}\n${output}`;
      })
      .join("\n\n");
  }

  function refresh() {
    const snapshot = securityCenter?.getChecks?.() || { checks: [], configured: false };
    const results = securityCenter?.getResults?.() || [];
    const busy = !!securityCenter?.isBusy?.();
    const resultMap = new Map(results.map((result) => [result.id, result]));
    const failed = results.filter((result) => result.status !== "passed");

    stateEl.textContent = busy
      ? securityCenter.getStatusText?.() || "运行中"
      : results.length
        ? failed.length
          ? `${failed.length} 项未通过`
          : "全部通过"
        : snapshot.configured
          ? "待运行"
          : "未配置";
    stateEl.dataset.state = busy ? "running" : failed.length ? "failed" : results.length ? "passed" : "idle";
    runBtn.disabled = busy || !snapshot.checks.length;
    runBtn.textContent = busy ? "运行中…" : "运行";

    listEl.innerHTML = "";
    if (!snapshot.checks.length) {
      const empty = document.createElement("div");
      empty.className = "checks-empty";
      empty.innerHTML = `
        <span class="checks-empty-icon">${iconSvg("check", { size: 18 })}</span>
        <strong>还没有检查命令</strong>
        <span>添加测试、类型检查或 Lint，让“完成”有证据。</span>
      `;
      const button = document.createElement("button");
      button.type = "button";
      button.className = "btn btn-xs";
      button.textContent = "配置检查";
      button.addEventListener("click", () => onOpenSettings?.());
      empty.appendChild(button);
      listEl.appendChild(empty);
      summaryEl.classList.add("hidden");
      return;
    }

    for (const check of snapshot.checks) {
      const result = resultMap.get(check.id);
      const row = document.createElement("div");
      row.className = "checks-row";
      row.dataset.state = busy ? "running" : result?.status || "idle";

      const head = document.createElement("button");
      head.type = "button";
      head.className = "checks-row-head";
      head.setAttribute("aria-expanded", "false");
      head.innerHTML = `
        <span class="checks-row-dot" aria-hidden="true"></span>
        <span class="checks-row-name"></span>
        <span class="checks-row-status">${statusText(result, busy)}</span>
        <span class="checks-row-duration num">${result ? formatDuration(result.durationMs) : ""}</span>
        <span class="checks-row-chevron">${iconSvg("chevronRight", { size: 10 })}</span>
      `;
      head.querySelector(".checks-row-name").textContent = check.name || check.command;

      const body = document.createElement("div");
      body.className = "checks-row-body hidden";
      const command = document.createElement("code");
      command.className = "checks-row-command";
      command.textContent = check.command;
      body.appendChild(command);
      if (result) {
        const output = document.createElement("pre");
        output.className = "checks-row-output";
        output.textContent = result.output || "(无输出)";
        body.appendChild(output);
        if (result.truncated) {
          const note = document.createElement("div");
          note.className = "checks-row-note";
          note.textContent = "输出过长，已省略中间部分";
          body.appendChild(note);
        }
      }
      head.addEventListener("click", () => {
        const open = body.classList.toggle("hidden") === false;
        head.setAttribute("aria-expanded", open ? "true" : "false");
      });
      row.append(head, body);
      listEl.appendChild(row);
    }

    if (failed.length) {
      summaryEl.classList.remove("hidden");
      summaryText.textContent = `${failed.length} 项检查未通过`;
      sendBtn.onclick = () => onSendToAgent?.(failureSummary(results));
    } else {
      summaryEl.classList.add("hidden");
      sendBtn.onclick = null;
    }
  }

  runBtn.addEventListener("click", async () => {
    runBtn.disabled = true;
    try {
      await securityCenter?.runChecks?.();
    } finally {
      refresh();
    }
  });
  settingsBtn.addEventListener("click", () => onOpenSettings?.());

  return { rootEl: root, refresh };
}
