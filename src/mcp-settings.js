const EMPTY = { mcpServers: {} };

function serverNames(config) {
  const servers = config?.mcpServers;
  return servers && typeof servers === "object" ? Object.keys(servers) : [];
}

/**
 * Raw MCP config editor. Pi owns validation, OAuth, and tool exposure; this
 * module only exposes the two config files and a restart action.
 */
export function createMcpSettings({ invoke, toast, getRoot, onRestart, onOpenSkills } = {}) {
  const dom = {
    count: document.getElementById("mcp-count"),
    userPath: document.getElementById("mcp-user-path"),
    projectPath: document.getElementById("mcp-project-path"),
    user: document.getElementById("mcp-user-json"),
    project: document.getElementById("mcp-project-json"),
    userSave: document.getElementById("mcp-user-save"),
    projectSave: document.getElementById("mcp-project-save"),
    openUser: document.getElementById("mcp-open-user"),
    restart: document.getElementById("mcp-restart"),
    skills: document.getElementById("open-skills-settings"),
    error: document.getElementById("mcp-error"),
  };

  let bound = false;
  let payload = null;

  function showError(message) {
    if (!dom.error) return;
    dom.error.textContent = message || "";
    dom.error.hidden = !message;
  }

  function render() {
    if (!payload) return;
    dom.userPath.textContent = payload.userPath || "";
    dom.projectPath.textContent = payload.projectPath || "";
    dom.user.value = JSON.stringify(payload.user || EMPTY, null, 2);
    dom.project.value = JSON.stringify(payload.project || EMPTY, null, 2);
    const names = new Set([...serverNames(payload.user), ...serverNames(payload.project)]);
    dom.count.textContent = `${names.size} 个服务`;
    if (!payload.projectExists) {
      dom.projectPath.title = "项目配置尚不存在，保存后创建";
    }
  }

  async function load({ silent = true } = {}) {
    const root = String(getRoot?.() || "").trim();
    if (!root) return;
    try {
      payload = await invoke("mcp_config_get", { root });
      render();
      showError("");
    } catch (error) {
      if (!silent) toast?.(`读取 MCP 配置失败：${error}`, "error");
      showError(String(error));
    }
  }

  async function save(scope) {
    const root = String(getRoot?.() || "").trim();
    const textarea = scope === "project" ? dom.project : dom.user;
    let parsed;
    try {
      parsed = JSON.parse(textarea.value || "{}");
    } catch (error) {
      showError(`JSON 格式错误：${error.message}`);
      return false;
    }
    try {
      await invoke("mcp_config_save", { scope, root, config: parsed });
      showError("");
      await load({ silent: false });
      toast?.(scope === "project" ? "项目 MCP 配置已保存" : "用户 MCP 配置已保存", "success", 1800);
      return true;
    } catch (error) {
      showError(String(error));
      toast?.(`保存 MCP 配置失败：${error}`, "error");
      return false;
    }
  }

  function bind() {
    if (bound) return;
    bound = true;
    dom.userSave?.addEventListener("click", () => save("user"));
    dom.projectSave?.addEventListener("click", () => save("project"));
    dom.restart?.addEventListener("click", async () => {
      await onRestart?.();
      toast?.("已重启引擎，MCP 配置重新加载", "success", 2200);
    });
    dom.openUser?.addEventListener("click", async () => {
      if (!payload?.userPath) return;
      try {
        await invoke("workspace_open_external", {
          path: payload.userPath,
          target: "finder",
        });
      } catch (error) {
        toast?.(`打开配置目录失败：${error}`, "error");
      }
    });
    dom.skills?.addEventListener("click", () => onOpenSkills?.());
  }

  function loadAll() {
    bind();
    load();
  }

  return { loadAll, load, save };
}
