// 浏览器里的 Tauri 桥替身：让 `dist/` 里的真实前端在没有 Rust 后端的
// Playwright 浏览器里跑起来。`@tauri-apps/api` 只依赖
// `window.__TAURI_INTERNALS__` 上的 invoke / transformCallback /
// convertFileSrc / metadata，这里逐一实现；命令路由到 fixtures.mjs 生成的
// 数据，未登记的命令记进 `window.__MINA_MOCK__.unknown` 并返回 null，
// 渲染脚本会把它们报出来，缺哪个补哪个。
//
// 另注入一组 macOS 红绿灯：真实窗口里它们由系统绘制（titleBarStyle
// Overlay，顶栏左侧预留 pl-[84px]），浏览器里没有，这里按系统样式补上，
// 让渲染图和真机窗口一致。它们只是窗口装饰，不是应用 UI。

(() => {
  const fixtures = window.__MINA_FIXTURES__ ?? {};
  const snapshot = fixtures.snapshot ?? {};

  const callbacks = new Map();
  // 事件名 → listen 注册的回调 id；配合 __MINA_MOCK__.fire 让渲染脚本
  // 模拟后端向已挂载的页面推事件（如后台生成完成后的 chat://threads）。
  const listeners = new Map();
  const calls = [];
  let callbackId = 1;
  let eventId = 1;
  let mockTurnSeq = 1;

  const allModels = () => snapshot.engines?.flatMap((engine) => engine.models ?? []) ?? [];

  const routes = {
    // 启动与刷新：整个应用状态都从这两个命令来。
    bootstrap: () => snapshot,
    refresh: () => snapshot,
    // 每秒一拍的吞吐轮询与指标 / 日志刷新。
    engine_throughput: () => fixtures.throughput ?? null,
    metrics: () => snapshot.metrics ?? null,
    system_memory_usage: () => {
      const totalBytes = snapshot.hardware?.memoryBytes ?? 36 * 1024 * 1024 * 1024;
      return { usedBytes: Math.round(totalBytes * 0.62), totalBytes };
    },
    logs: () => snapshot.logs ?? [],
    // 顶栏与窗口。
    fullscreen_mode: () => "none",
    gateway_info: () => snapshot.gateway ?? null,
    // 设置页各分区与命令面板会顺手拉的列表。
    all_models: allModels,
    models: allModels,
    personas: () => snapshot.personas ?? [],
    voices: () => snapshot.voices ?? [],
    providers: () => snapshot.providers ?? [],
    provider_presets: () => [],
    save_provider: (args) => snapshot.providers ?? [],
    delete_provider: () => snapshot.providers ?? [],
    test_provider: () => ({
      ok: true,
      status: 200,
      latencyMs: 186,
      modelCount: 3,
      message: "连接成功，发现 3 个模型",
    }),
    refresh_provider_models: () => snapshot.providers ?? [],
    set_provider_default: () => snapshot.providerDefaults,
    workspaces: () => snapshot.workspaces ?? [],
    // code 模式输入框下方状态行的工作区 git 分支：首屏回 main，重取
    // （轮末/切工作区）依次换一个分支、回 null、再回 main——渲染脚本据此
    // 断言 branchEpoch 重取生效、null 时隐藏分支片、非空时恢复；截图终态
    // 保留分支片，与真机状态行一致。
    workspace_branch: (() => {
      let calls = 0;
      return () => ["main", "feature/branch-refetch", null, "main"][calls++] ?? null;
    })(),
    download_tasks: () => snapshot.downloads ?? [],
    pack_tasks: () => [],
    // 编码 Agent 分区：omp 探测结果，演示值与 OmpStatus 形状一致。
    omp_status: () => ({
      installed: true,
      path: "/Users/demo/.local/bin/omp",
      version: "19.8.6",
      busy: false,
      note: null,
    }),
    // omp ACP 会话命令：与其余写操作一致，截图里一律落空。
    acp_send: (args) => ({
      threadId: "thread-omp",
      turnId: "turn-omp-1",
      workspaceId: args.workspaceId ?? null,
      personaId: null,
      user: null,
      assistant: null,
    }),
    // 打开会话：切活跃线程并带出它的消息；截图场景靠它验证「点侧边栏会话
    // → 弹窗在该会话内弹出」的闭环。
    open_chat: (args) => {
      const thread =
        snapshot.chat.threads.find((row) => row.id === args.threadId) ??
        snapshot.chat.threads[0];
      return JSON.parse(
        JSON.stringify({
          ...snapshot.chat,
          activeThreadId: thread.id,
          conversation: thread.messages,
        }),
      );
    },
    set_chat_agent: () => JSON.parse(JSON.stringify(snapshot.chat)),
    // 权限模式切换与真实后端同语义：就地更新线程 permissionMode 并返回深克隆，
    // 避免未登记命令返回 null 把前端 chat 状态打空。
    set_chat_permission_mode: (args) => {
      const thread = (snapshot.chat.threads ?? []).find(
        (item) => item.id === args.threadId,
      );
      if (thread) thread.permissionMode = args.mode;
      return JSON.parse(JSON.stringify(snapshot.chat));
    },
    move_chat: () => JSON.parse(JSON.stringify(snapshot.chat)),
    acp_cancel: () => null,
    acp_stop: () => null,
    acp_respond_permission: () => null,
    send_message: (args) => {
      const now = Date.now() / 1000;
      const turnId = `mock-turn-${mockTurnSeq++}`;
      const threadId = args?.threadId ?? snapshot.chat?.activeThreadId ?? "thread-1";
      const user = {
        id: `${turnId}-u`,
        role: "user",
        content: args?.text ?? "",
        model: args?.model ?? null,
        personaId: args?.personaId ?? null,
        createdAt: now,
        promptTokens: null,
        completionTokens: null,
        reasoningTokens: null,
        cachedTokens: null,
        finishReason: null,
        seconds: null,
        tokensPerSecond: null,
        firstTokenSeconds: null,
        thinkingSeconds: null,
        reasoning: null,
        streaming: false,
        interrupted: false,
        error: null,
        toolCalls: [],
        toolResults: [],
        toolProtocol: null,
        attachmentNames: [],
        userImagePaths: args?.images ?? [],
        userFiles: args?.files ?? [],
        imagePaths: [],
        imagePath: null,
        imageNote: null,
        videoPath: null,
        videoNote: null,
        speechPaths: [],
        speechPath: null,
        speechNote: null,
      };
      const assistant = {
        ...user,
        id: turnId,
        role: "assistant",
        content: "",
        userImagePaths: [],
        userFiles: [],
        streaming: true,
      };
      return {
        threadId,
        turnId,
        workspaceId: args?.workspaceId ?? null,
        personaId: args?.personaId ?? null,
        user,
        assistant,
      };
    },
    stop_message: () => true,
    // omp 模型目录与切换：code 模式模型选择器读取 omp ACP configOptions。
    acp_models: () => ({
      current: "magpie/opencode-go/deepseek-v4.1-flash",
      options: [
        {
          value: "magpie/opencode-go/deepseek-v4.1-flash",
          name: "DeepSeek V4.1 Flash · OpenCode Go",
          description: "magpie/opencode-go/deepseek-v4.1-flash",
        },
        {
          value:
            "magpie/mimi/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF--Qwen4-35B-A3B-GSQ-RCO-Q3_K_XL",
          name: "Qwen4-35B-A3B-GSQ-RCO-Q3_K_XL · mimi",
          description:
            "magpie/mimi/ISTA-DASLab/Qwen4-35B-A3B-GSQ-RCO-GGUF--Qwen4-35B-A3B-GSQ-RCO-Q3_K_XL",
        },
      ],
    }),
    acp_set_model: (args) => args.model,
    choose_workspace: () => null,
    pack_index: () => ({
      engines: {},
      installed: {},
      source: "mock",
      sourceNote: null,
      updatedAt: Math.floor(Date.now() / 1000),
      available: false,
      error: null,
      cached: false,
    }),
    check_upstream_updates: () => [],
    repo_installs: () => [],
    draft_options: () => ({
      model: null,
      editable: false,
      note: null,
      automatic: null,
      options: [],
      current: "off",
      selectedPath: null,
    }),
    // 写操作在截图里一律落空：不写盘、不生效，界面保持 fixtures 的样子。
    update_settings: () => snapshot.settings ?? null,
    set_page: () => null,
    log_js: () => null,
    // 资源目录页的删除：与后端语义一致——就地摘掉 snapshot.chat 里的全部引用
    // （连续删除互不复活），返回深克隆避免与 store 状态同引用。
    delete_media: (args) => {
      const strip = (message) => {
        message.imagePaths = (message.imagePaths ?? []).filter((p) => p !== args.path);
        if (message.imagePath === args.path) message.imagePath = null;
        if (message.videoPath === args.path) message.videoPath = null;
      };
      for (const thread of snapshot.chat.threads) {
        for (const message of thread.messages) strip(message);
      }
      for (const message of snapshot.chat.conversation) strip(message);
      return JSON.parse(JSON.stringify(snapshot.chat));
    },
    reveal_path: () => null,
    open_path: () => null,
    // 资源目录页：18+ 标记全表；缩略图 asset 协议失败后回落到数据 URL。
    adult_flags: () => fixtures.adultFlags ?? {},
    image_data_url: (args) => fixtures.imageData?.[args.path] ?? null,
    // 对话附件：「添加图片」走系统文件选择器，harness 用 fixtures.attachmentPaths 注入路径列表。
    pick_images: () => fixtures.attachmentPaths ?? [],
    pick_attachments: () => [],
    save_pasted_text: () => null,
    save_image_as: () => null,
    // 事件订阅：记录事件名到回调的映射，供 __MINA_MOCK__.fire 使用。
    "plugin:event|listen": (args) => {
      if (args?.event && args?.handler !== undefined) {
        listeners.set(args.event, args.handler);
      }
      return eventId++;
    },
    "plugin:event|unlisten": () => null,
  };

  window.__TAURI_INTERNALS__ = {
    // `getCurrentWindow()` 读这里；标签与 tauri.conf.json 的主窗口一致。
    metadata: { currentWindow: { label: "main" } },
    invoke(command, args) {
      calls.push({ command, args });
      const route = routes[command];
      if (route) return Promise.resolve(route(args));
      window.__MINA_MOCK__.unknown.add(command);
      console.warn(`[mina-mock] unhandled command: ${command}`);
      return Promise.resolve(null);
    },
    transformCallback(callback) {
      const id = callbackId++;
      callbacks.set(id, callback);
      return id;
    },
    unregisterCallback(id) {
      callbacks.delete(id);
    },
    convertFileSrc(filePath) {
      return filePath;
    },
  };

  window.__MINA_MOCK__ = {
    unknown: new Set(),
    calls,
    commands: Object.keys(routes),
    // 渲染脚本钩子：按 Tauri 事件的载荷形状（{ payload }）调用已注册的
    // 监听回调；没有监听者时返回 false，便于断言区分「没订阅」与「订阅了」。
    fire: (event, payload) => {
      const handler = listeners.get(event);
      if (handler === undefined) return false;
      callbacks.get(handler)?.({ payload });
      return true;
    },
  };

  // macOS 红绿灯（系统窗口装饰的替身）。
  const style = document.createElement("style");
  style.textContent = `
    .mina-os-lights {
      position: fixed; left: 18px; top: 20px; z-index: 9999;
      display: flex; gap: 8px; pointer-events: none;
    }
    .mina-os-lights span {
      width: 12px; height: 12px; border-radius: 50%;
      box-shadow: inset 0 0 0 0.5px rgba(0, 0, 0, 0.12);
    }
  `;
  const lights = document.createElement("div");
  lights.className = "mina-os-lights";
  lights.setAttribute("aria-hidden", "true");
  for (const color of ["#ff5f57", "#febc2e", "#28c840"]) {
    const dot = document.createElement("span");
    dot.style.background = color;
    lights.appendChild(dot);
  }
  document.addEventListener("DOMContentLoaded", () => {
    document.body.appendChild(style);
    document.body.appendChild(lights);
  });
})();
