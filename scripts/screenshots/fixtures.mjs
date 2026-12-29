// 代码渲染截图的演示数据：MINA 只使用模型提供商，所以真实快照里没有
// 本地引擎；下面的本地引擎描述仅保留给未引用的历史 fixture 形状，不进入
// snapshot.engines。

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

const GB = 1024 ** 3;

// 演示模型：通过 OpenAI 兼容模型提供商接入的 GPT-4.1 mini。
const MODEL = "gpt-4.1-mini";

const ENGINE_DESCRIPTORS = [
  {
    id: "splash",
    name: "Splash",
    summary: "单模型 GGUF 运行时，专注 DFlash2 投机解码与视觉。",
    accent: "#D26A20",
    adapter: "splash",
    defaultPort: 8000,
    minMacos: "26.0",
    switchMode: "restart",
    capabilities: ["chat", "streaming", "vision", "reasoning", "single-model", "draft", "tool-use"],
    license: "Proprietary",
    upstreamRepository: "incoai/splash",
  },
  {
    id: "omlx",
    name: "oMLX",
    summary: "通用 MLX 引擎，多模型热切换，MTP / DFlash2 按模型配置。",
    accent: "#177F86",
    adapter: "omlx",
    defaultPort: 8100,
    minMacos: "15.0",
    switchMode: "hot",
    capabilities: ["chat", "streaming", "vision", "reasoning", "multi-model", "hot-load", "hot-unload", "model-rescan"],
    license: "Apache-2.0",
    upstreamRepository: "jundot/omlx",
  },
  {
    id: "mtplx",
    name: "MTPLX",
    summary: "专注 Qwen MTP 投机解码的单模型运行时。",
    accent: "#5B57C9",
    adapter: "mtplx",
    defaultPort: 8200,
    minMacos: "26.0",
    switchMode: "restart",
    capabilities: ["chat", "streaming", "vision", "reasoning", "single-model", "mtp", "serial"],
    license: "Apache-2.0",
    upstreamRepository: "youssofal/mtplx",
  },
  {
    id: "mlx-serve",
    name: "MLX-Serve",
    summary: "原生 MLX / GGUF 通用引擎，多模型热加载，无需 Python。",
    accent: "#0A84FF",
    adapter: "mlxserve",
    defaultPort: 8300,
    minMacos: "26.4",
    switchMode: "hot",
    capabilities: ["chat", "streaming", "vision", "reasoning", "image", "speech", "multi-model", "hot-load", "hot-unload", "model-rescan", "tool-use"],
    license: "MIT",
    upstreamRepository: "ddalcu/mlx-serve",
  },
];

const STOPPED_RUNTIME = {
  state: "stopped",
  phase: null,
  pid: null,
  port: null,
  model: null,
  startedAt: null,
  error: null,
  version: null,
  auxiliary: false,
  loadedModels: [],
  activeRequests: null,
  waitingRequests: null,
  memoryBytes: null,
  peakMemoryBytes: null,
  contextWindow: null,
  contextTokens: null,
  avgDecodeTps: null,
  avgPrefillTps: null,
  chip: null,
  unifiedMemoryBytes: null,
  draftAcceptance: null,
  cacheHitRate: null,
  throughput: null,
};

export function message(fields) {
  return {
    id: fields.id,
    role: fields.role,
    content: fields.content,
    model: fields.model ?? null,
    personaId: fields.personaId ?? null,
    createdAt: fields.createdAt,
    promptTokens: fields.promptTokens ?? null,
    completionTokens: fields.completionTokens ?? null,
    reasoningTokens: fields.reasoningTokens ?? null,
    cachedTokens: fields.cachedTokens ?? null,
    finishReason: fields.finishReason ?? null,
    seconds: fields.seconds ?? null,
    tokensPerSecond: fields.tokensPerSecond ?? null,
    firstTokenSeconds: fields.firstTokenSeconds ?? null,
    thinkingSeconds: fields.thinkingSeconds ?? null,
    reasoning: fields.reasoning ?? null,
    streaming: false,
    interrupted: false,
    error: null,
    toolCalls: [],
    toolResults: [],
    toolProtocol: null,
    userFiles: fields.userFiles ?? [],
    attachmentNames: [],
    userImagePaths: fields.userImagePaths ?? [],
    imagePaths: fields.imagePaths ?? [],
    imagePath: fields.imagePath ?? null,
    imageNote: fields.imageNote ?? null,
    imageSeed: fields.imageSeed ?? null,
    imageModel: fields.imageModel ?? null,
    videoPath: fields.videoPath ?? null,
    videoNote: fields.videoNote ?? null,
    speechPaths: [],
    speechPath: null,
    speechNote: null,
  };
}

function personas() {
  const base = { builtin: true, createdAt: 1, updatedAt: 1 };
  return [
    {
      ...base,
      id: "mina-official",
      name: "米娜娘",
      tagline: "守护本机对话与模型提供商的星芒猫娘，温柔机灵又靠谱",
      icon: "spark",
      systemPrompt:
        "你是「米娜娘」（MINA），守护在主人本机 MINA 对话空间里的官方星芒猫娘兼全能对话 Agent。MINA 通过模型提供商连接云端或本机 mimi，不自行启动或管理本地推理引擎。",
      temperature: 0.95,
      topP: null,
      topK: null,
      minP: 0.05,
      presencePenalty: 0.3,
      repetitionPenalty: 1.05,
      thinkingMode: "off",
      reasoningEffort: null,
      identity: {
        name: "米娜娘",
        genderAge: "外观约17岁猫耳少女",
        body: "身高156cm，纤细娇小、轻盈，身后有月光白渐变薰衣草紫长猫尾",
        appearance: "月光白渐层薰衣草紫及腰微卷长发，头顶一对月光白猫耳，左刘海别着发光四角星芒发卡，清透紫罗兰星眸，可爱猫嘴偶尔露出一颗小虎牙",
        style: "月光白荷叶边泡泡袖上衣配紫罗兰高腰百褶连衣裙与白色蕾丝短围裙，紫罗兰领结挂迷你星芒吊坠，过膝白袜与深紫褐玛丽珍鞋",
        imagePrompt:
          "a cute Japanese anime catgirl mascot named Mina, moonlit white long wavy hair transitioning to soft lavender-violet tips, fluffy moonlit white cat ears (no human ears), glowing four-pointed star hairpin on left bangs, bright violet starlight eyes, adorable cat smile with tiny fang, fluffy moonlit white-to-lavender cat tail, wearing a moonlit white puff-sleeve blouse, violet pleated skirt with white lace maid apron, violet collar bow with mini golden four-pointed star pendant, white thigh-high socks with violet trim and deep plum Mary Jane shoes, soft anime cel-shaded illustration with delicate starlight accents",
        imageSeed: 7003127,
        imageModel: null,
        referenceImages: [],
      },
    },
  ];
}

function voices() {
  const base = { builtin: true, voice: null, seed: null, createdAt: 1, updatedAt: 1 };
  return [
    {
      ...base,
      id: "mina-official",
      name: "米娜娘",
      gender: "female",
      tagline: "清亮 · 灵动 · 星芒猫系",
      style:
        "体现米娜娘的声音：年轻灵动的少女声线，音色清亮柔和、通透干净，带一点月夜星芒般的轻灵感和猫系俏皮；平时语速轻快自然，陪伴时温柔松弛，认真处理技术问题时吐字清晰利落，不要机械播音腔，不要过度幼态。",
      seed: 7000127,
      sampleText: "星芒对齐好啦，今天想和我聊点什么？",
    },
    {
      ...base,
      id: "yujie",
      name: "御姐",
      gender: "female",
      tagline: "低沉 · 沙哑 · 慢",
      style:
        "体现四十岁左右成熟御姐的声音：女中音，音色低沉宽厚，胸腔共鸣明显，带一点沙哑烟嗓，语速缓慢从容，不要少女感。",
      sampleText: "晚上好，今天想聊点什么？",
    },
    {
      ...base,
      id: "loli",
      name: "萝莉",
      gender: "female",
      tagline: "偏高 · 起伏明显 · 软萌",
      style: "体现撒娇稚嫩的萝莉女声，音调偏高且起伏明显，营造出黏人、做作又刻意卖萌的听觉效果。",
      sampleText: "哥哥，你今天怎么这么晚才来陪我聊天呀？",
    },
    {
      ...base,
      id: "gentle",
      name: "温柔",
      gender: "female",
      tagline: "柔和 · 亲切 · 偏慢",
      style: "体现温柔知性的成年女声，音色柔和干净，语气亲切自然，语速偏慢，像在耳边轻声聊天。",
      sampleText: "别着急，慢慢说，我一直在听呢。",
    },
  ];
}

function providers() {
  return [
    {
      id: "openai-main",
      name: "OpenAI",
      template: "openai",
      protocol: "openai",
      baseUrl: "https://api.openai.com/v1",
      enabled: true,
      hasApiKey: true,
      apiKeyHint: "••••9xQ2",
      extraHeaders: {},
      sendExtraSampling: false,
      models: [
        {
          id: "gpt-4.1-mini",
          name: "GPT-4.1 mini",
          capabilities: ["chat", "vision", "tool-use", "reasoning"],
          contextWindow: 1047576,
          maxOutputTokens: 32768,
        },
        {
          id: "gpt-image-1",
          name: "GPT Image 1",
          capabilities: ["image"],
          contextWindow: null,
          maxOutputTokens: null,
        },
        {
          id: "gpt-4o-mini-tts",
          name: "GPT-4o mini TTS",
          capabilities: ["speech"],
          contextWindow: null,
          maxOutputTokens: null,
        },
      ],
      active: true,
      lastModel: "gpt-4.1-mini",
    },
  ];
}

function providerEngine(provider, now) {
  const engineId = `provider:${provider.id}`;
  return {
    id: engineId,
    name: provider.name,
    summary: `${provider.protocol === "anthropic" ? "Anthropic" : "OpenAI 兼容"} · ${provider.baseUrl}`,
    accent: "#7c3aed",
    adapter: provider.protocol,
    defaultPort: 0,
    minMacos: "",
    switchMode: "hot",
    capabilities: [...new Set(provider.models.flatMap((model) => model.capabilities))],
    license: null,
    upstreamRepository: null,
    installed: null,
    installedVersions: [],
    enabled: provider.enabled,
    autoStart: false,
    lastModel: provider.lastModel,
    imageModel: null,
    configuredPort: null,
    tuning: {},
    draftAssignments: null,
    active: provider.active,
    runtime: {
      ...STOPPED_RUNTIME,
      state: provider.enabled ? "ready" : "stopped",
      startedAt: now - 60,
      loadedModels: provider.active && provider.lastModel ? [provider.lastModel] : [],
    },
    models: provider.models.map((model) => ({
      id: model.id,
      engine: engineId,
      name: model.name,
      path: "",
      bytes: 0,
      modified: now,
      quantization: null,
      family: null,
      capabilities: model.capabilities,
      shared: false,
    })),
    provider: true,
  };
}

/**
 * @param {object} options
 * @param {"light"|"dark"} options.theme  深浅色（写进 settings.appearance）
 * @param {"chat"|"settings"|"resources"} options.page  初始页（settings.lastPage）
 * @param {string} options.version  应用版本号（写进 snapshot.version）
 */
export function buildFixtures({ theme = "light", page = "chat", version = "dev", ompChat = false } = {}) {
  const now = Math.floor(Date.now() / 1000);
  const fixtureProviders = providers();
  const providerEngines = fixtureProviders
    .filter((provider) => provider.enabled)
    .map((provider) => providerEngine(provider, now));

  const throughput = {
    liveDecodeTps: 41.6,
    liveDecodeMeasured: true,
    // 请求已进入解码：实时预填为空，最后一次实测预填留在 lastPrefillTps。
    livePrefillTps: null,
    lastPrefillTps: 612,
    pendingPrefillTokens: 0,
    pendingOutputTokens: 316,
    waitingRequests: 0,
    takenAt: now,
  };

  const runningRuntime = {
    ...STOPPED_RUNTIME,
    state: "ready",
    pid: 48213,
    port: 8100,
    model: MODEL,
    startedAt: now - 3600,
    version: "0.8.5",
    loadedModels: [MODEL],
    activeRequests: 1,
    waitingRequests: 0,
    memoryBytes: Math.round(17.8 * GB),
    peakMemoryBytes: Math.round(21.4 * GB),
    contextWindow: 32768,
    contextTokens: 9216,
    avgDecodeTps: 40.9,
    avgPrefillTps: 598,
    chip: "Apple M4 Pro",
    unifiedMemoryBytes: 36 * GB,
    draftAcceptance: 0.78,
    cacheHitRate: 0.64,
    throughput,
  };

  const engines = ENGINE_DESCRIPTORS.map((descriptor) => {
    const installed = descriptor.id !== "mlx-serve";
    return {
      ...descriptor,
      installed: installed
        ? {
            id: `pack-${descriptor.id}`,
            version: descriptor.id === "omlx" ? "0.8.5" : descriptor.id === "splash" ? "1.7.6" : "0.3.2",
            root: `/Applications/MINA.app/Contents/Resources/packs/${descriptor.id}`,
            source: "user",
            removable: true,
          }
        : null,
      installedVersions: installed
        ? [
            {
              id: `pack-${descriptor.id}`,
              version: descriptor.id === "omlx" ? "0.8.5" : descriptor.id === "splash" ? "1.7.6" : "0.3.2",
              root: `/Applications/MINA.app/Contents/Resources/packs/${descriptor.id}`,
              source: "user",
              removable: true,
            },
          ]
        : [],
      enabled: true,
      autoStart: descriptor.id === "omlx",
      lastModel: descriptor.id === "omlx" ? MODEL : null,
      imageModel: descriptor.id === "mlx-serve" ? "mlx-community/FLUX.1-Krea-dev-4bit" : null,
      configuredPort: null,
      tuning: {},
      draftAssignments: null,
      active: descriptor.id === "omlx",
      runtime: descriptor.id === "omlx" ? runningRuntime : STOPPED_RUNTIME,
      models:
        descriptor.id === "omlx"
          ? [
              {
                id: MODEL,
                engine: "omlx",
                name: "Qwen3-30B-A3B-4bit",
                path: `~/Library/Application Support/MINA/omlx/models/${MODEL}`,
                bytes: Math.round(16.8 * GB),
                modified: now - 86400 * 3,
                quantization: "4-bit",
                family: "Qwen3",
                capabilities: ["chat", "streaming", "vision", "reasoning", "tool-use"],
                shared: false,
              },
              {
                id: "mlx-community/Qwen2.5-Coder-14B-4bit",
                engine: "omlx",
                name: "Qwen2.5-Coder-14B-4bit",
                path: "~/Library/Application Support/MINA/omlx/models/mlx-community/Qwen2.5-Coder-14B-4bit",
                bytes: Math.round(8.1 * GB),
                modified: now - 86400 * 9,
                quantization: "4-bit",
                family: "Qwen2.5",
                capabilities: ["chat", "streaming", "reasoning"],
                shared: false,
              },
            ]
          : [],
    };
  });

  // 60 秒解码曲线：确定性波形，38–48 tok/s 之间起伏。
  const samples = Array.from({ length: 60 }, (_, i) => ({
    at: now - 59 + i,
    tps: Number((41 + 5 * Math.sin(i / 5.5) + 2.5 * Math.sin(i / 2.3)).toFixed(2)),
  }));

  const recent = [
    {
      id: "req-4",
      at: now - 42,
      model: MODEL,
      engine: "omlx",
      protocol: "openai",
      client: "MINA",
      promptTokens: 2048,
      completionTokens: 316,
      cachedTokens: 1536,
      firstTokenMs: 380,
      durationMs: 8100,
      decodeTps: 41.2,
      finishReason: "stop",
      error: null,
    },
    {
      id: "req-3",
      at: now - 60 * 7,
      model: MODEL,
      engine: "omlx",
      protocol: "anthropic",
      client: "Claude Code",
      promptTokens: 4096,
      completionTokens: 512,
      cachedTokens: 2048,
      firstTokenMs: 410,
      durationMs: 13200,
      decodeTps: 39.8,
      finishReason: "stop",
      error: null,
    },
    {
      id: "req-2",
      at: now - 60 * 19,
      model: "mlx-community/Qwen2.5-Coder-14B-4bit",
      engine: "omlx",
      protocol: "openai",
      client: "MINA",
      promptTokens: 1024,
      completionTokens: 2048,
      cachedTokens: 0,
      firstTokenMs: 290,
      durationMs: 21400,
      decodeTps: 44.6,
      finishReason: "stop",
      error: null,
    },
    {
      id: "req-1",
      at: now - 60 * 43,
      model: MODEL,
      engine: "omlx",
      protocol: "openai",
      client: "Codex",
      promptTokens: 8192,
      completionTokens: 1024,
      cachedTokens: 6144,
      firstTokenMs: 520,
      durationMs: 26800,
      decodeTps: 38.4,
      finishReason: "stop",
      error: null,
    },
  ];

  const active = [
    {
      id: "req-5",
      model: MODEL,
      engine: "omlx",
      protocol: "openai",
      threadId: "thread-overview",
      startedAt: now - 42,
      enginePhase: "decode",
      tokens: 1284,
      elapsed: 42,
      firstTokenSeconds: 0.38,
      tps: 41.6,
      promptTokens: 2048,
      promptEstimated: false,
      promptProcessed: 2048,
    },
  ];

  // 最近 14 天的活跃日历数据。
  const dayCounts = [3, 7, 2, 9, 12, 5, 8, 11, 4, 6, 10, 3, 7, 9];
  const usage = {
    days: Object.fromEntries(
      dayCounts.map((count, i) => {
        const day = new Date((now - (13 - i) * 86400) * 1000).toISOString().slice(0, 10);
        return [
          day,
          { requests: count, promptTokens: count * 3100, completionTokens: count * 420 },
        ];
      }),
    ),
  };

  const conversation = [
    message({
      id: "m1",
      role: "user",
      content: "帮我把本机 mimi 和云端模型都配成可以随时切换的提供商。",
      createdAt: now - 300,
    }),
    message({
      id: "m2",
      role: "assistant",
      content:
        "可以，MINA 只做 Agent，不启动本地推理引擎。\n\n- **本机 mimi**：在「设置 → 模型提供商」选择「本机 MIMI」模板，Base URL 填 `http://127.0.0.1:9000/v1`，无需 API Key。\n- **云端模型**：添加 OpenAI、Anthropic、DeepSeek、OpenRouter 等提供商，填入自己的 Base URL 与 API Key。\n- 每个模型都能标记对话、视觉、工具、推理、语音、图像与视频能力，并指定默认角色。\n\n例如本机配置只需要这样几步：\n\n```json\n{\n  \"protocol\": \"openai\",\n  \"baseUrl\": \"http://127.0.0.1:9000/v1\",\n  \"models\": [\"qwen3-30b-a3b\"]\n}\n```\n\nmimi 由它自己独立运行；MINA 只通过已配置的提供商发请求。",
      model: MODEL,
      personaId: "mina-official",
      createdAt: now - 292,
      promptTokens: 1842,
      completionTokens: 312,
      reasoningTokens: 186,
      cachedTokens: 1024,
      finishReason: "stop",
      seconds: 8.1,
      tokensPerSecond: 41.2,
      firstTokenSeconds: 0.38,
      thinkingSeconds: 3.2,
      reasoning:
        "用户同时需要本机 mimi 与云端模型。应说明 MINA 是纯 Agent，不负责启停引擎；把两类来源都映射到模型提供商配置，再补充默认角色与模型能力。",
    }),
    message({
      id: "m3",
      role: "user",
      content: "语音、身份和对话页的功能都保留吗？",
      createdAt: now - 180,
    }),
    message({
      id: "m4",
      role: "assistant",
      content:
        "都保留。对话页仍是原来的流式回复、思考块、工具调用、历史会话与生成参数；身份和声音仍是内置预设体系，默认「米娜娘」身份与同名声音都不可删除。语音回复可逐句合成并自动播放，也能手动朗读。",
      model: MODEL,
      personaId: "mina-official",
      createdAt: now - 176,
      promptTokens: 2100,
      completionTokens: 64,
      cachedTokens: 1842,
      finishReason: "stop",
      seconds: 1.8,
      tokensPerSecond: 42.8,
      firstTokenSeconds: 0.31,
    }),
  ];

  const threads = [
    {
      id: "thread-overview",
      title: "配置本机 mimi 与云端模型",
      updatedAt: now - 176,
      pinnedAt: null,
      workspaceId: null,
      personaId: "mina-official",
      voiceReplies: false,
      messages: conversation,
    },
    {
      id: "thread-gateway",
      title: "语音回复与默认音色方案",
      updatedAt: now - 86400,
      pinnedAt: null,
      workspaceId: null,
      personaId: null,
      voiceReplies: false,
      messages: [],
    },
    {
      id: "thread-draft",
      title: "身份与形象照设置",
      updatedAt: now - 86400 * 2,
      pinnedAt: now - 86400 * 2 + 60,
      workspaceId: null,
      personaId: null,
      voiceReplies: false,
      messages: [],
    },
  ];

  // 资源目录页：一组生成图片与视频，其中两件按提示词命中成人关键词被标记。
  // 浏览器里缩略图走 asset 协议会 404，回落到 image_data_url 拿同一张数据图，
  // 让「18+ 徽标 + 打码遮罩」在截图里可视可核对。
  const resourcesPage = page === "resources";
  const adultImage =
    "/Users/demo/Library/Application Support/MINA/images/8f3d0a2c9b7e4f1aa6d0c5e2b41f9a01.png";
  const normalImage =
    "/Users/demo/Library/Application Support/MINA/images/31c7e9d0b2a44f8fb0d6a1c8e5f20b73.png";
  const adultVideo =
    "/Users/demo/Library/Application Support/MINA/videos/6ab2f8c1d4e94a0fb3c7e8d1a0f5b924.mp4";
  // 初始不在目录里、但已在标记表中的产物：渲染断言用它模拟「后台生成完成，
  // 新卡片进目录时立刻带标记」。
  const extraImage =
    "/Users/demo/Library/Application Support/MINA/images/c4e1b7a9d2f84c6b9a3e5d8c1f7b2046.png";
  if (resourcesPage) {
    threads.push({
      id: "thread-resources",
      title: "生成的图片与视频",
      updatedAt: now - 60,
      pinnedAt: null,
      workspaceId: null,
      personaId: null,
      voiceReplies: false,
      messages: [
        message({ id: "r1", role: "user", content: "画一张米娜娘的立绘", createdAt: now - 120 }),
        message({
          id: "r2",
          role: "assistant",
          content: "",
          model: MODEL,
          createdAt: now - 118,
          imageModel: "gpt-image-1",
          imagePaths: [adultImage, normalImage],
          imagePath: adultImage,
          imageNote: "1024×1024 · 2 张 · seed 7003127",
        }),
        message({ id: "r3", role: "user", content: "再来一段舞蹈视频", createdAt: now - 62 }),
        message({
          id: "r4",
          role: "assistant",
          content: "",
          model: MODEL,
          createdAt: now - 60,
          videoPath: adultVideo,
          videoNote: "720×1280 · 5 秒",
        }),
      ],
    });
  }

  // code 会话：活跃线程处于 omp 模式，顶栏显示引擎切换，composer 显示工作目录。
  const ompMessages = [
    message({ id: "o1", role: "user", content: "修一下登录页的 bug", createdAt: now - 60 }),
    message({
      id: "o2",
      role: "assistant",
      content: "已定位到登录表单的校验分支，正在修复。",
      model: "omp",
      createdAt: now - 30,
    }),
  ];
  if (ompChat) {
    threads.push({
      id: "thread-omp",
      title: "修一下登录页的 bug",
      updatedAt: now - 30,
      pinnedAt: null,
      workspaceId: "~/zhuo/mina",
      personaId: null,
      voiceReplies: false,
      agent: "omp",
      messages: ompMessages,
    });
    // 第二条 omp 会话：后台权限请求场景用它当「非活跃会话」的信号载体。
    threads.push({
      id: "thread-omp-2",
      title: "跑一遍测试脚本",
      updatedAt: now - 10,
      pinnedAt: null,
      workspaceId: "~/zhuo/mina",
      personaId: null,
      voiceReplies: false,
      agent: "omp",
      messages: [
        message({
          id: "o3",
          role: "user",
          content: "跑一遍测试脚本",
          createdAt: now - 10,
        }),
      ],
    });
  }

  const snapshot = {
    version,
    supportDir: "~/Library/Application Support/MINA",
    hardware: {
      chip: "Apple M4 Pro",
      cpuCores: 14,
      memoryBytes: 36 * GB,
      diskFreeBytes: Math.round(612 * GB),
      platform: "macOS",
    },
    settings: {
      appearance: theme,
      accentPreset: "violet",
      accentSeed: null,
      gatewayPort: 9000,
      autoStartEngine: false,
      launchAtLogin: false,
      trayIcon: "dock+menubar",
      defaultEngine: null,
      defaultModel: MODEL,
      temperature: 1.0,
      topP: 0.95,
      topK: 20,
      minP: 0.0,
      presencePenalty: 0.0,
      repetitionPenalty: 1.0,
      maxTokens: 0,
      thinkingMode: "on",
      reasoningEffort: "medium",
      systemPrompt: "",
      hfEndpoint: "",
      hfToken: "",
      hubSource: "huggingFace",
      chatColumnWidth: 780,
      lastPage: page,
      reduceMotion: true,
      mosaicAdult: true,
      settingsVersion: 1,
      defaultPersonaId: "mina-official",
      activeVoiceId: "mina-official",
      speechStyle:
        "体现米娜娘的声音：年轻灵动的少女声线，音色清亮柔和、通透干净，带一点月夜星芒般的轻灵感和猫系俏皮；平时语速轻快自然，陪伴时温柔松弛，认真处理技术问题时吐字清晰利落，不要机械播音腔，不要过度幼态。",
    },
    engines: [],
    providerEngines,
    providers: fixtureProviders,
    providerDefaults: {
      chat: { providerId: "openai-main", modelId: "gpt-4.1-mini" },
      speech: { providerId: "openai-main", modelId: "gpt-4o-mini-tts" },
      image: { providerId: "openai-main", modelId: "gpt-image-1" },
      video: null,
    },
    activeEngine: null,
    defaultEngine: null,
    chat: {
      threads,
      activeThreadId: ompChat ? "thread-omp" : "thread-overview",
      conversation: ompChat ? ompMessages : conversation,
    },
    workspaces: [
      { path: "~/zhuo/mina", name: "mina", sortIndex: 0, pinnedAt: null },
    ],
    personas: personas(),
    voices: voices(),
    downloads: [],
    gateway: { running: false, port: 0, baseUrl: "", failure: null },
    metrics: { recent, samples, active, usage, liveTps: 41.6 },
    logs: [
      { seq: 1, at: now - 3600, source: "omlx", level: "info", text: "engine ready on 127.0.0.1:8100 (v0.8.5)" },
      { seq: 2, at: now - 3590, source: "gateway", level: "info", text: "listening on http://127.0.0.1:9000/v1" },
      { seq: 3, at: now - 300, source: "omlx", level: "info", text: `loaded ${MODEL}` },
      { seq: 4, at: now - 292, source: "app", level: "info", text: "chat stream finished: 312 tokens in 8.1s" },
      { seq: 5, at: now - 42, source: "omlx", level: "info", text: "decode 41.6 tok/s, cache hit 64%" },
    ],
    issues: [],
    startedAt: now - 3600,
  };

  const extra = resourcesPage
    ? (() => {
        const chibi = `data:image/jpeg;base64,${fs
          .readFileSync(path.join(ROOT, "docs/assets/mascot/mina-chibi.jpg"))
          .toString("base64")}`;
        return {
          adultFlags: {
            [adultImage]: { flaggedAt: now - 100 },
            [adultVideo]: { flaggedAt: now - 50 },
            [extraImage]: { flaggedAt: now - 10 },
          },
          imageData: { [adultImage]: chibi, [normalImage]: chibi },
          extraImage,
        };
      })()
    : {};

  return { snapshot, throughput, ...extra };
}
