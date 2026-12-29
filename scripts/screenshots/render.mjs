// 用真实前端代码渲染应用截图：构建产物 `dist/` 原样起静态服务，注入
// mock-bridge.js 替掉 Tauri 桥，Playwright 按真机窗口尺寸出图。
//
//   node scripts/screenshots/render.mjs                 # 全部截图
//   node scripts/screenshots/render.mjs --only overview,chat
//   node scripts/screenshots/render.mjs --out /tmp/shots --scale 1
//
// 产物写到 `shots/app/<name>.png`（2x，1320×860 视口），供 README 与发布材料
// 使用。界面改版后跑一遍即可重新出图，不再需要 screencapture 真窗口。

import { chromium } from "playwright";
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { buildFixtures, message } from "./fixtures.mjs";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const DIST = path.join(ROOT, "dist");
const BRIDGE = path.join(ROOT, "scripts/screenshots/mock-bridge.js");

async function assertChatQueue(page) {
  const msg1 = "第一条排队消息：补充单元测试";
  const msg2 = "第二条排队消息：检查深色模式边框";
  const msg3 = "第三条排队消息：顺便整理变更说明";
  const seedTurnId = "queue-seed-turn-1";

  const started = await page.evaluate((turnId) => {
    const chat = window.__MINA_FIXTURES__.snapshot.chat;
    const threadId = chat.activeThreadId ?? chat.threads[0]?.id;
    if (!threadId) return null;
    const now = Date.now() / 1000;
    const base = {
      model: "gpt-4.1-mini",
      personaId: null,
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
      interrupted: false,
      error: null,
      toolCalls: [],
      toolResults: [],
      toolProtocol: null,
      attachmentNames: [],
      userImagePaths: [],
      userFiles: [],
      imagePaths: [],
      imagePath: null,
      imageNote: null,
      videoPath: null,
      videoNote: null,
      speechPaths: [],
      speechPath: null,
      speechNote: null,
    };
    const ok = window.__MINA_MOCK__.fire("chat://start", {
      threadId,
      turnId,
      workspaceId: null,
      personaId: null,
      voiceReplies: false,
      title: "",
      user: { ...base, id: `${turnId}-u`, role: "user", content: "先帮我看下当前实现", streaming: false },
      assistant: { ...base, id: turnId, role: "assistant", content: "正在整理方案…", streaming: true },
      engine: "provider:openai-main",
      model: "gpt-4.1-mini",
      kind: "chat",
    });
    return ok ? threadId : null;
  }, seedTurnId);
  if (!started) throw new Error("chat://start 没有送达或缺少 activeThreadId");

  const textarea = page.locator("textarea");
  await textarea.waitFor({ timeout: 3000 });
  await textarea.fill(msg1);
  await textarea.press("Enter");
  await page.getByText("待发送队列").waitFor({ timeout: 3000 });
  await page.getByText(msg1).waitFor({ timeout: 3000 });
  if ((await page.getByRole("button", { name: "立即发送" }).count()) !== 1) {
    throw new Error("第一条排队后立即发送按钮数量不为 1");
  }
  if ((await textarea.inputValue()) !== "") {
    throw new Error("排队后输入框未清空");
  }

  await textarea.fill(msg2);
  await page.getByRole("button", { name: "排队" }).click();
  await page.getByText(msg2).waitFor({ timeout: 3000 });
  if ((await page.getByRole("button", { name: "立即发送" }).count()) !== 2) {
    throw new Error("第二条排队后立即发送按钮数量不为 2");
  }

  await textarea.focus();
  await textarea.press("ArrowUp");
  await page.waitForTimeout(100);
  if ((await textarea.inputValue()) !== msg2) {
    throw new Error(`ArrowUp 未召回队尾消息：${await textarea.inputValue()}`);
  }
  await page
    .waitForFunction(
      () =>
        [...document.querySelectorAll("button")].filter((button) =>
          button.textContent?.includes("立即发送"),
        ).length === 1,
      { timeout: 2000 },
    )
    .catch(() => {
      throw new Error("ArrowUp 召回后队列数量未减为 1");
    });
  await textarea.press("Enter");
  await page
    .waitForFunction(
      () =>
        [...document.querySelectorAll("button")].filter((button) =>
          button.textContent?.includes("立即发送"),
        ).length === 2,
      { timeout: 2000 },
    )
    .catch(() => {
      throw new Error("重新排队后队列数量未恢复为 2");
    });

  await page.getByRole("button", { name: "立即发送" }).nth(1).click();
  await page.waitForTimeout(120);
  if (!(await page.getByRole("button", { name: "移出队列" }).nth(1).isDisabled())) {
    throw new Error("立即发送等待期间该项删除按钮未禁用");
  }
  const stopped = await page.evaluate(
    (turnId) =>
      window.__MINA_MOCK__.calls.some(
        (call) => call.command === "stop_message" && call.args?.turnId === turnId,
      ),
    seedTurnId,
  );
  if (!stopped) throw new Error("点击立即发送未调用 stop_message");

  await page.evaluate(
    ({ threadId, turnId }) => {
      const now = Date.now() / 1000;
      window.__MINA_MOCK__.fire("chat://done", {
        threadId,
        turnId,
        interrupted: true,
        duration: 0.4,
        message: {
          id: turnId,
          role: "assistant",
          content: "正在整理方案…",
          model: "gpt-4.1-mini",
          personaId: null,
          createdAt: now,
          promptTokens: null,
          completionTokens: null,
          reasoningTokens: null,
          cachedTokens: null,
          finishReason: "stop",
          seconds: 0.4,
          tokensPerSecond: null,
          firstTokenSeconds: null,
          thinkingSeconds: null,
          reasoning: null,
          streaming: false,
          interrupted: true,
          error: null,
          toolCalls: [],
          toolResults: [],
          toolProtocol: null,
          attachmentNames: [],
          userImagePaths: [],
          userFiles: [],
          imagePaths: [],
          imagePath: null,
          imageNote: null,
          videoPath: null,
          videoNote: null,
          speechPaths: [],
          speechPath: null,
          speechNote: null,
        },
      });
    },
    { threadId: started, turnId: seedTurnId },
  );
  await page.waitForTimeout(180);

  const dispatched = await page.evaluate(
    ({ threadId, text }) =>
      window.__MINA_MOCK__.calls.some(
        (call) =>
          call.command === "send_message" &&
          call.args?.threadId === threadId &&
          call.args?.text === text,
      ),
    { threadId: started, text: msg2 },
  );
  if (!dispatched) {
    throw new Error("当前回合取消后未立即派发目标排队消息");
  }
  if ((await page.getByRole("button", { name: "立即发送" }).count()) !== 1) {
    throw new Error("立即发送后未保留其余排队消息");
  }
  await page.getByText(msg1).waitFor({ timeout: 2000 });

  await textarea.fill(msg3);
  await textarea.press("Enter");
  await page.getByText(msg3).waitFor({ timeout: 3000 });
  await page
    .waitForFunction(
      () =>
        [...document.querySelectorAll("button")].filter((button) =>
          button.textContent?.includes("立即发送"),
        ).length === 2,
      { timeout: 2000 },
    )
    .catch(() => {
      throw new Error("截图前队列未包含 2 条消息");
    });
  await page.waitForTimeout(450);
}

const SHOTS = [
  { name: "chat", page: "chat", theme: "light" },
  {
    name: "resources",
    page: "resources",
    theme: "light",
    // 18+ 徽标、打码遮罩与开关的断言；并模拟「后台生成完成」：fire
    // chat://threads 把一件已标记的新产物送进目录，它必须立刻带徽标与遮罩。
    assert: async (page) => {
      const counts = () =>
        page.evaluate(() => ({
          badges: [...document.querySelectorAll("span")].filter(
            (el) => el.textContent === "18+",
          ).length,
          overlays: document.querySelectorAll(
            'span[aria-hidden].backdrop-blur-xl',
          ).length,
        }));
      const initial = await counts();
      if (initial.badges !== 2 || initial.overlays !== 2) {
        throw new Error(`初始状态不符：${JSON.stringify(initial)}`);
      }
      const fired = await page.evaluate(() => {
        const extraImage = window.__MINA_FIXTURES__.extraImage;
        const chat = window.__MINA_FIXTURES__.snapshot.chat;
        const now = Date.now() / 1000;
        const thread = {
          id: "thread-extra",
          title: "新生成",
          updatedAt: now,
          pinnedAt: null,
          workspaceId: null,
          personaId: null,
          voiceReplies: false,
          messages: [
            {
              id: "x1",
              role: "assistant",
              content: "",
              model: "gpt-4.1-mini",
              personaId: null,
              createdAt: now,
              streaming: false,
              interrupted: false,
              error: null,
              toolCalls: [],
              toolResults: [],
              attachmentNames: [],
              userImagePaths: [],
              imagePaths: [extraImage],
              imagePath: extraImage,
              imageNote: "1024×1024 · seed 1",
              imageModel: null,
              videoPath: null,
              videoNote: null,
              speechPaths: [],
              speechPath: null,
              speechNote: null,
            },
          ],
        };
        return window.__MINA_MOCK__.fire("chat://threads", {
          ...chat,
          threads: [...chat.threads, thread],
        });
      });
      if (!fired) {
        throw new Error("chat://threads 没有监听者，事件未送达");
      }
      await page.waitForTimeout(600);
      const after = await counts();
      if (after.badges !== 3 || after.overlays !== 3) {
        throw new Error(`新产物未立即带标记：${JSON.stringify(after)}`);
      }
      // 标记变更事件：后端检查/删除命中后推 adult://flags，store 必须立刻反映。
      const firedFlags = await page.evaluate(() => {
        const flags = window.__MINA_FIXTURES__.adultFlags;
        const reduced = {};
        for (const [key, value] of Object.entries(flags)) {
          if (key !== window.__MINA_FIXTURES__.extraImage) reduced[key] = value;
        }
        return window.__MINA_MOCK__.fire("adult://flags", reduced);
      });
      if (!firedFlags) {
        throw new Error("adult://flags 没有监听者，事件未送达");
      }
      await page.waitForTimeout(300);
      const removed = await counts();
      if (removed.badges !== 2 || removed.overlays !== 2) {
        throw new Error(`标记变更事件未生效：${JSON.stringify(removed)}`);
      }
      const checked = await page
        .getByRole("switch", { name: "18+ 打码" })
        .getAttribute("aria-checked");
      if (checked !== "true") {
        throw new Error(`打码开关未默认开启：${checked}`);
      }
    },
  },
  { name: "settings", page: "settings", theme: "light" },
  { name: "providers", page: "settings", theme: "light", section: "模型提供商" },
  { name: "personas", page: "settings", theme: "light", section: "身份预设" },
  { name: "voice", page: "settings", theme: "light", section: "语音" },
  {
    name: "omp",
    page: "settings",
    theme: "light",
    section: "编码 Agent",
    // 探测结果来自 mock 的 omp_status 路由：版本 pill 必须渲染出来。
    assert: async (page) => {
      if ((await page.getByText("v19.8.6").count()) === 0) {
        throw new Error("omp 版本未渲染");
      }
    },
  },
  {
    name: "omp-chat",
    page: "chat",
    theme: "light",
    fixtures: { ompChat: true },
    // omp 模式：顶栏的引擎切换（Mina / code）与 composer 的「取消本轮/
    // 工作目录」控件必须渲染。引擎切换在顶栏红绿灯行（见 CHANGELOG
    // [Unreleased]「切换按钮移到顶栏」），断言范围随之从 aside 改为 header。
    assert: async (page) => {
      if ((await page.locator("header").getByText("code", { exact: true }).count()) === 0) {
        throw new Error("code 引擎切换未渲染");
      }
      // code 模式的模型选择器读取 omp 自身模型目录，不显示 Mina 的提供商模型。
      if ((await page.getByText("DeepSeek V4.1 Flash · OpenCode Go").count()) === 0) {
        throw new Error("omp 模型选择器未显示 omp 当前模型");
      }
      // 选中 omp 模型必须真正触发切换并更新当前值（再切回默认，保持截图稳定）。
      const picker = page.getByRole("button", { name: "选择模型" });
      await picker.click();
      await page.getByRole("option", { name: /Qwen4-35B-A3B-GSQ-RCO-Q3_K_XL/ }).click();
      await page.waitForTimeout(150);
      if (!((await picker.textContent()) ?? "").includes("Qwen4-35B")) {
        throw new Error("omp 模型切换后选择器未更新");
      }
      await picker.click();
      await page.getByRole("option", { name: /DeepSeek V4\.1 Flash/ }).click();
      await page.waitForTimeout(150);
      if (!((await picker.textContent()) ?? "").includes("DeepSeek V4.1 Flash")) {
        throw new Error("omp 模型无法切回默认模型");
      }
      // code 模式输入框下方状态行：工作区名 + git 分支（mock 首屏为 main）。
      if ((await page.locator("span.font-mono", { hasText: "main" }).count()) === 0) {
        throw new Error("工作区分支状态行未渲染");
      }
      // 模拟一轮生成结束（chat://start → chat://done）：branchEpoch 必须
      // 触发重取，状态行显示 mock 重取返回的新分支——删掉重取逻辑就会
      // 停在 main。
      const probeNow = Date.now() / 1000;
      const probeUser = message({
        id: "probe-user",
        role: "user",
        content: "分支探针",
        createdAt: probeNow,
      });
      const probeAssistant = message({
        id: "probe-assistant",
        role: "assistant",
        content: "探针回复",
        model: "omp",
        createdAt: probeNow,
      });
      const fireRound = async (turnId) => {
        const firedStart = await page.evaluate(
          ([user, assistant, id]) =>
            window.__MINA_MOCK__.fire("chat://start", {
              threadId: "thread-omp",
              turnId: id,
              user,
              assistant,
              engine: "omp",
              model: "omp",
            }),
          [probeUser, probeAssistant, turnId],
        );
        if (!firedStart) throw new Error("chat://start 没有监听者，事件未送达");
        await page.waitForTimeout(150);
        const firedDone = await page.evaluate(
          ([assistant, id]) =>
            window.__MINA_MOCK__.fire("chat://done", {
              threadId: "thread-omp",
              turnId: id,
              message: assistant,
              interrupted: false,
              duration: 0.15,
            }),
          [probeAssistant, turnId],
        );
        if (!firedDone) throw new Error("chat://done 没有监听者，事件未送达");
        await page.waitForTimeout(250);
      };
      await fireRound("turn-branch-probe-1");
      if (
        (await page.locator("span.font-mono", { hasText: "feature/branch-refetch" })
          .count()) === 0
      ) {
        throw new Error("轮末未重取分支");
      }
      // mock 下一次重取回 null：分支片必须隐藏，工作区名仍在——「为 null
      // 时隐藏」的守卫被改坏时分支片会残留。
      await fireRound("turn-branch-probe-2");
      if ((await page.locator('span[title="~/zhuo/mina"]').count()) === 0) {
        throw new Error("分支为空时工作区名未渲染");
      }
      const statusLine = page.locator('span[title="~/zhuo/mina"]').locator("..");
      if ((await statusLine.locator("span.font-mono").count()) !== 0) {
        throw new Error("分支为 null 时分支片未隐藏");
      }
      // 第三次重取再回非空：分支片必须重新出现——截图终态保留分支片，
      // 与真机状态行一致。
      await fireRound("turn-branch-probe-3");
      if (
        (await statusLine.locator("span.font-mono", { hasText: "main" }).count()) === 0
      ) {
        throw new Error("分支片未随非空分支恢复显示");
      }
      // 用 chat://threads 恢复原始会话，探针消息不进截图。
      const restored = await page.evaluate(() =>
        window.__MINA_MOCK__.fire("chat://threads", window.__MINA_FIXTURES__.snapshot.chat),
      );
      if (!restored) throw new Error("chat://threads 没有监听者，事件未送达");
      await page.waitForTimeout(150);
    },
  },
  {
    name: "omp-permission",
    page: "chat",
    theme: "light",
    fixtures: { ompChat: true },
    // 模拟后端推来权限请求：模态框必须出现并列出选项。
    assert: async (page) => {
      const fired = await page.evaluate(() =>
        window.__MINA_MOCK__.fire("acp://permission", {
          threadId: "thread-omp",
          requestId: 7,
          title: "运行 shell 命令",
          options: [
            { optionId: "allow_once", name: "允许一次" },
            { optionId: "allow_always", name: "始终允许" },
            { optionId: "reject_once", name: "拒绝" },
          ],
        }),
      );
      if (!fired) throw new Error("fire acp://permission 失败");
      await page.getByText("omp 请求权限").waitFor({ timeout: 3000 });
      await page.waitForTimeout(450);
    },
  },
  {
    name: "omp-permission-background",
    page: "chat",
    theme: "light",
    fixtures: { ompChat: true },
    // 后台会话的权限请求不跨会话弹窗：侧边栏会话行出现「待确认」，点进
    // 该会话后弹窗才在它自己里面弹出。
    assert: async (page) => {
      const fired = await page.evaluate(() =>
        window.__MINA_MOCK__.fire("acp://permission", {
          threadId: "thread-omp-2",
          requestId: 9,
          title: "运行 shell 命令：npm test",
          options: [
            { optionId: "allow_once", name: "允许一次" },
            { optionId: "reject_once", name: "拒绝" },
          ],
        }),
      );
      if (!fired) throw new Error("fire acp://permission 失败");
      await page.waitForTimeout(300);
      if ((await page.getByText("omp 请求权限").count()) !== 0) {
        throw new Error("后台会话的权限请求不应弹窗");
      }
      // 断言限定到会话行 DOM：胶囊文案同为「待确认」，全局 getByText 会先
      // 命中胶囊，证明不了会话行本身进入 needsApproval 样式。行内琥珀脉冲点
      // 在行按钮里，「待确认」微标签在按钮外的右槽，经父节点取。
      const pendingRow = page
        .locator("[data-chat-session-item]")
        .filter({ hasText: "跑一遍测试脚本" });
      await pendingRow.locator(".bg-warn").waitFor({ timeout: 3000 });
      await pendingRow
        .locator("xpath=..")
        .getByText("待确认")
        .waitFor({ timeout: 3000 });
      await pendingRow.click();
      await page.getByText("omp 请求权限").waitFor({ timeout: 3000 });
    },
  },
  {
    name: "omp-permission-collapsed",
    page: "chat",
    theme: "light",
    fixtures: { ompChat: true },
    // 收起态：后台权限请求不自动弹窗、不自动展开；悬浮锚点出现，点锚点
    // 展开侧边栏后「待确认」信号可见，展开本身也不弹窗。
    assert: async (page) => {
      await page.getByRole("button", { name: "收起侧边栏" }).click();
      const fired = await page.evaluate(() =>
        window.__MINA_MOCK__.fire("acp://permission", {
          threadId: "thread-omp-2",
          requestId: 11,
          title: "运行 shell 命令：npm test",
          options: [{ optionId: "allow_once", name: "允许一次" }],
        }),
      );
      if (!fired) throw new Error("fire acp://permission 失败");
      await page.waitForTimeout(300);
      if ((await page.getByText("omp 请求权限").count()) !== 0) {
        throw new Error("收起态的后台权限请求不应弹窗");
      }
      // 顶栏折叠键 + 收起态悬浮锚点展开键：两个「展开侧边栏」按钮。
      const expandButtons = page.getByRole("button", { name: "展开侧边栏" });
      const expandCount = await expandButtons.count();
      if (expandCount !== 2) {
        throw new Error(`收起态应出现悬浮锚点：展开按钮 ${expandCount} 个`);
      }
      await expandButtons.last().click();
      const pendingRow = page
        .locator("[data-chat-session-item]")
        .filter({ hasText: "跑一遍测试脚本" });
      await pendingRow.locator(".bg-warn").waitFor({ timeout: 3000 });
      await pendingRow
        .locator("xpath=..")
        .getByText("待确认")
        .waitFor({ timeout: 3000 });
      if ((await page.getByText("omp 请求权限").count()) !== 0) {
        throw new Error("展开侧边栏不应弹窗");
      }
    },
  },
  {
    name: "omp-permission-modes",
    page: "chat",
    theme: "light",
    fixtures: { ompChat: true },
    assert: async (page) => {
      await page.getByRole("button", { name: "权限模式" }).click();
      await page.waitForTimeout(450);
      const options = page.getByRole("option");
      await options.first().waitFor({ timeout: 3000 });
      const labels = await options.allTextContents();
      for (const label of ["请求批准", "自主审批", "完全访问"]) {
        if (!labels.some((text) => text.includes(label))) {
          throw new Error(`权限模式缺少 ${label}：${JSON.stringify(labels)}`);
        }
      }
      // 触发器是开关：先收回弹层，再逐个切换模式。
      const trigger = page.getByRole("button", { name: "权限模式" });
      await trigger.click();
      await page.waitForTimeout(300);
      // 切换权限模式后触发器图标必须随之变化（盾牌→闪烁→警告），并出现
      // 对应提示；切回「请求批准」后图标恢复初始状态。
      const iconSig = async () =>
        (await trigger.locator("svg").first().innerHTML()).replace(/\s+/g, "");
      const initial = await iconSig();
      let previous = initial;
      for (const [label, toastText] of [
        ["自主审批", "已开启自主审批"],
        ["完全访问", "已开启完全访问"],
        ["请求批准", null],
      ]) {
        await trigger.click();
        await page.waitForTimeout(400);
        await page.getByRole("option", { name: label }).click();
        await page.waitForTimeout(500);
        const current = await iconSig();
        if (current === previous) {
          throw new Error(`切换到「${label}」后触发器图标未变化`);
        }
        if (toastText && (await page.getByText(toastText).count()) === 0) {
          throw new Error(`切换到「${label}」后未出现提示`);
        }
        previous = current;
      }
      if (previous !== initial) {
        throw new Error("切回「请求批准」后触发器图标未恢复初始状态");
      }
    },
  },
  { name: "chat-dark", page: "chat", theme: "dark" },
  { name: "chat-queue", page: "chat", theme: "light", assert: assertChatQueue },
  { name: "chat-queue-dark", page: "chat", theme: "dark", assert: assertChatQueue },
  { name: "settings-dark", page: "settings", theme: "dark" },
];

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json",
  ".png": "image/png",
  ".webp": "image/webp",
  ".svg": "image/svg+xml",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
};

function parseArgs(argv) {
  const args = { out: "shots/app", only: null, scale: 2, width: 1320, height: 860 };
  for (let i = 0; i < argv.length; i++) {
    const key = argv[i];
    if (key === "--out") args.out = argv[++i];
    else if (key === "--only") args.only = argv[++i].split(",").map((s) => s.trim());
    else if (key === "--scale") args.scale = Number(argv[++i]);
    else if (key === "--width") args.width = Number(argv[++i]);
    else if (key === "--height") args.height = Number(argv[++i]);
    else throw new Error(`unknown argument: ${key}`);
  }
  return args;
}

function serveDist(port) {
  const server = http.createServer((req, res) => {
    const urlPath = decodeURIComponent((req.url ?? "/").split("?")[0]);
    const file = path.join(DIST, urlPath === "/" ? "index.html" : urlPath);
    if (!file.startsWith(DIST) || !fs.existsSync(file) || !fs.statSync(file).isFile()) {
      res.writeHead(404).end("not found");
      return;
    }
    res.writeHead(200, { "content-type": MIME[path.extname(file)] ?? "application/octet-stream" });
    fs.createReadStream(file).pipe(res);
  });
  return new Promise((resolve) => server.listen(port, "127.0.0.1", () => resolve(server)));
}

async function main() {
  const args = parseArgs(process.argv.slice(2));
  if (!fs.existsSync(path.join(DIST, "index.html"))) {
    throw new Error("dist/index.html 不存在，先跑 npm run build");
  }
  const shots = SHOTS.filter((shot) => !args.only || args.only.includes(shot.name));
  if (shots.length === 0) throw new Error(`--only 没有匹配到任何截图：${args.only?.join(",")}`);

  const version = fs.readFileSync(path.join(ROOT, "VERSION"), "utf8").trim();
  const outDir = path.resolve(args.out);
  fs.mkdirSync(outDir, { recursive: true });

  const server = await serveDist(4823);
  const bridgeSource = fs.readFileSync(BRIDGE, "utf8");
  const browser = await chromium.launch();
  const problems = [];

  for (const shot of shots) {
    const context = await browser.newContext({
      viewport: { width: args.width, height: args.height },
      deviceScaleFactor: args.scale,
      locale: "zh-CN",
      colorScheme: shot.theme === "dark" ? "dark" : "light",
    });
    const page = await context.newPage();
    page.on("pageerror", (error) => problems.push(`${shot.name}: pageerror ${error.message}`));
    const fixtures = buildFixtures({
      theme: shot.theme,
      page: shot.page,
      version,
      ...shot.fixtures,
    });
    await page.addInitScript({
      content: `window.__MINA_FIXTURES__ = ${JSON.stringify(fixtures)};\n${bridgeSource}`,
    });
    await page.goto("http://127.0.0.1:4823/", { waitUntil: "networkidle" });
    // 等启动完成（loading 消失）+ 数字补间与每秒一拍稳定下来。
    await page.waitForFunction(() => !document.querySelector(".animate-page-enter") || true);
    if (shot.section) {
      await page.getByRole("button", { name: shot.section }).click();
    }
    await page.waitForTimeout(1400);

    if (shot.assert) {
      try {
        await shot.assert(page);
      } catch (error) {
        problems.push(`${shot.name}: ${error.message}`);
      }
    }

    const unknown = await page.evaluate(() =>
      window.__MINA_MOCK__ ? [...window.__MINA_MOCK__.unknown] : ["bridge missing"],
    );
    if (unknown.length > 0) problems.push(`${shot.name}: unhandled commands ${unknown.join(", ")}`);

    const out = path.join(outDir, `${shot.name}.png`);
    await page.screenshot({ path: out });
    console.log(`${shot.name} -> ${path.relative(process.cwd(), out)}`);
    await context.close();
  }

  await browser.close();
  server.close();

  if (problems.length > 0) {
    console.error("\n渲染问题：");
    for (const problem of problems) console.error(`  ${problem}`);
    process.exitCode = 1;
  }
}

main().catch((error) => {
  console.error(error.message);
  process.exit(1);
});
