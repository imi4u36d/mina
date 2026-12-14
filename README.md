[![CI](https://github.com/imi4u36d/mina/actions/workflows/ci.yml/badge.svg)](https://github.com/imi4u36d/mina/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

# mina

一个内置 Pi Agent 的桌面 AI 客户端（Tauri + Web 前端）。开箱即用内置 `pi` 引擎，自动同步本机 OpenAI 兼容推理服务（Splash / LM Studio / Ollama / vLLM 等）到 Pi，获得工具调用、多标签与会话管理能力。

## 功能

- 内置 Pi Agent 引擎：应用内打包独立 `pi` 二进制，无需本机额外安装 Node.js 或 `pi` CLI；通过 `pi --mode rpc` 子进程对话，支持流式文本、思考过程、工具调用/结果卡片、重试与压缩状态
- 本地模型服务自动同步：内置 Splash / LM Studio / Ollama 等端点配置（也可自由增删任意 OpenAI 兼容服务），自动探测可用模型并合并写入 `~/.pi/agent/models.json`，与云端模型统一在 Pi 中选择使用
- 流式对话与 Markdown 渲染（代码块、列表、表格等），支持日夜间模式（自动跟随系统 / 手动切换）
- 多 Agent 标签页：每个标签独立运行一个 pi 进程，后台继续流式生成；支持切换、重命名与关闭，标签列表在重启后保留
- 会话面板：最近会话列表与搜索、切换、重命名、从消息分叉、复制分支、手动压缩、导出 HTML
- 会话统计：上下文用量、输入/输出 token、费用、自动压缩与自动重试开关
- pi 模型与思考级别切换，模型选择器、设置页与聊天栏同步；上下文用量快捷键
- 流式引导/跟进：运行中继续输入可加入 steer 或 follow-up 队列，显示队列，停止时自动把队列消息放回输入框
- 图片附件：选择、拖拽或粘贴图片，随 prompt 发送并在用户消息中回显
- 工具卡片：edit 差异视图、write 文件预览、bash/read 输出，错误与耗时展示
- 扩展 UI：confirm / select / input / editor 对话框，以及通知
- 斜杠命令面板：自动加载 pi 的 skills、prompt templates 与扩展命令，支持键盘选择
- 权限与审计：只读 / 标准 / 自动编辑 / 全自动四种模式，确定性策略、逐工具确认、敏感路径保护与本机审计日志
- 检查点与回滚：发送前用独立影子 Git 仓库快照工作区，支持整轮恢复、单文件差异与逐块反向回退，不污染用户 Git index
- 验证闭环：`.mina/checks.json` 配置测试 / 类型检查 / Lint，检查器展示结果、耗时与失败输出，可作为完成门禁
- 计划模式与阶段条：只读计划标签先给方案，批准后自动执行；底部显示计划中/执行中/验证中/已完成/需修复
- 快速打开与搜索：⌘P 模糊打开文件、⌘⇧F 全文搜索、`@` 引用路径，输入框与文件树联动
- 项目上下文：编辑 AGENTS.md、CLAUDE.md 与 Pi 系统提示，查看 token 估算，保存后下一轮生效
- Git 交付：按文件选择性提交、查看分支并切换分支、显式确认后推送；提交不会带入未勾选的文件
- 隔离 worktree 与子代理：命令面板可把输入框任务交给独立 worktree 的子代理，完成后汇总结果，避免并行修改互相覆盖
- MCP 与扩展：直接编辑用户级/项目级 MCP 配置，重启引擎后生效；技能与命令统一在技能页
- 预算与诊断：会话费用上限确认、复制脱敏诊断信息、打开应用数据目录、检查 GitHub 最新 Release
- Enter 发送 / Shift+Enter 换行；⌘K 命令面板、⌘P 快速打开、⌘⇧F 搜索、⌘⇧S 会话面板、⌘N 新建会话

## 开发运行

```bash
npm install
npm run fetch:pi   # 下载对应平台的内置 pi 二进制到 src-tauri/resources/pi/
npm run build:js   # 用 esbuild 打包前端（含 marked/dompurify）
npm run tauri dev
```

`npm run tauri dev` 会先启动零缓存静态服务器（`scripts/dev-server.mjs`），再拉起 Tauri；前端改动重新打包后刷新窗口即可。测试：

```bash
npm test          # 前端纯逻辑单测
cargo test --manifest-path src-tauri/Cargo.toml
```

## 构建打包

```bash
npm run fetch:pi
npm run build:js:prod   # 生产压缩 + sourcemap
npm run tauri build
```

产物在 `src-tauri/target/release/bundle/`。

## 架构

- `scripts/fetch-pi.mjs`：从 `earendil-works/pi` GitHub Releases 下载并校验当前平台独立 `pi` 二进制及资源到 `src-tauri/resources/pi/`
- `src-tauri/src/lib.rs`：Rust 后端命令注册与生命周期管理
- `src-tauri/src/pi.rs`：内置 pi RPC 子进程管理。解析随包打包的 `pi` 二进制，维护 JSONL 命令/响应关联，转发会话事件，并在窗口关闭时优雅停止进程
  - `pi_info` / `pi_start` / `pi_stop` / `pi_stop_all` / `pi_status`
  - `pi_request`（关联 id 的命令请求）/ `pi_write`（扩展 UI 回复）
- `src-tauri/src/pi_models.rs`：并发探测配置的 OpenAI 兼容端点，将可用模型安全合并到 `~/.pi/agent/models.json`（保留用户手动配置的条目）
  - `sync_pi_backends`
- `src-tauri/src/pi_sessions.rs`：扫描 pi 会话目录，返回最近会话摘要（名称、cwd、首条用户消息、消息数、更新时间）
- `src-tauri/src/policy.rs`：权限模式、规则、项目信任与 JSONL 审计；策略文件与 guard 扩展共享
- `src-tauri/src/checkpoint.rs`：应用数据目录下的影子 Git 仓库，逐轮快照、恢复与差异
- `src-tauri/src/checks.rs`：读取 `.mina/checks.json`、自动探测项目命令、带超时执行并返回结果
- `src-tauri/src/search.rs`：尊重 `.gitignore` 的文件列表与全文搜索，供 ⌘P / ⌘⇧F 使用
- `src-tauri/src/git_ops.rs`：选择性 stage / commit、分支列表与切换，全部参数数组调用
- `src-tauri/src/mcp.rs`：读写用户级/项目级 MCP 配置，Pi 负责连接、OAuth 与工具暴露
- `src-tauri/src/rules.rs`：读取/保存 AGENTS.md、CLAUDE.md 与 Pi 系统提示
- `src-tauri/src/release.rs`：检查 GitHub 最新 Release，不自动安装
- `src-tauri/src/worktree.rs`：在应用数据目录创建隔离 Git worktree，供并行线程使用
- `src-tauri/resources/extensions/mina-guard.ts`：随包分发的 Pi 扩展，在 `tool_call` 执行前按策略拦截或确认
- `src/main.js`：前端源码（ESM，import marked/dompurify），由 esbuild 打包成 `src/main.bundle.js` 供页面加载
- `src/pi-attachments.js` / `src/pi-diff.js` / `src/pi-command-palette.js`：附件、diff 与斜杠命令面板模块
- `src/pi-tabs.js` / `src/pi-tabs.css`：多 Agent 标签栏（选择、关闭、新建、内联重命名）
- `src/security-center.js` / `src/checks-panel.js` / `src/checkpoints-panel.js`：安全、验证与检查点 UI
- `src/quick-open.js` / `src/git-commit.js`：快速打开、全文搜索与选择性提交对话框
- `src/unified-diff.js` / `src/hunk-review.js`：解析检查点 diff、勾选 hunk 并反向应用补丁
- `src/mcp-settings.js`：MCP 配置编辑、重启引擎与技能入口
- `src/project-rules.js`：项目上下文编辑与 token 估算
- `src/`：HTML/CSS + 打包后的 JS，通过 `window.__TAURI__` 调用后端命令、监听事件

## 默认模型服务

| 名称 | 地址 |
|------|------|
| Splash (本地) | http://127.0.0.1:8000 |
| LM Studio | http://127.0.0.1:1234 |
| Ollama | http://127.0.0.1:11434 |

可在界面右上角 ⚙ → **模型服务** 中增删并重新同步。

## Pi Agent

mina 启动时会自动拉起内置的 Pi Agent，并复用 `~/.pi/agent/` 下的认证、扩展、技能与历史会话。

1. 在设置 → **Pi Agent** 中可配置工作目录、默认模型、思考级别，以及「启动时恢复上次会话」「信任项目资源」等选项。
2. 工作目录留空时使用当前目录（开发运行为项目目录），打包运行时回退到用户主目录。
3. 在模型选择器或「Pi Agent」设置中选择模型与思考级别；聊天栏与设置页同步。
4. 「启动时恢复上次会话」会在启动时恢复上下文并重新载入历史消息；「新建会话」会开启空白会话。
5. 顶部标签栏的 `+` 新建一个独立 Agent 标签；每个标签对应独立的 pi 进程与会话，后台标签继续运行，切换时恢复该标签的历史。双击标签可重命名，`×` 关闭。
6. 顶部工具栏的会话按钮（或 ⌘⇧S）打开会话面板：搜索/切换最近会话、重命名、从用户消息分叉、复制分支、压缩上下文、导出 HTML，并查看 token/费用/上下文统计。
7. 运行中继续输入并回车会按「引导 / 跟进」模式排队；停止按钮会先清空队列并把消息放回输入框。⌘K 打开命令面板，直接调用 pi 的 skills/命令或切换模型。
8. 图片可用回形针、拖拽或粘贴加入，支持随消息发送。

pi 在本机拥有文件与命令工具权限。只有可信目录才建议开启「信任项目资源」（`--approve`，加载项目级 AGENTS.md、扩展与技能）。不开启时 pi 在 RPC 模式下会跳过未信任的项目资源。

## 安全模型

- 权限判断由本地确定性策略完成，不让模型决定是否放行。
- `mina-guard` 在 Pi 的 `tool_call` 阶段拦截：只读模式拒绝写入/命令，敏感路径直接拒绝，高风险命令要求显式授权。
- 授权选项为「允许一次 / 本会话允许 / 始终允许 / 拒绝」，始终允许会写入项目策略。
- 审计日志保存在应用数据目录的 `audit.jsonl`，可在设置 → 安全中查看、刷新或清空。
- 审批减少误操作，但不是 OS 级沙箱。对不可信仓库仍建议使用容器/虚拟机，并保持只读模式。
- 检查点使用独立影子 Git 仓库，不会执行 `git stash`、`reset` 或修改你的 index；`.env`、`.ssh`、密钥等默认排除在快照之外。
- 策略与审计文件在 Unix 上以 `0600` 权限写入，避免同机其他用户读取。

## 项目检查配置

在仓库根目录创建 `.mina/checks.json`：

```json
{
  "version": 1,
  "checks": [
    { "id": "test", "name": "测试", "command": "npm test", "timeoutMs": 300000 },
    { "id": "typecheck", "name": "类型检查", "command": "npm run typecheck", "timeoutMs": 120000 }
  ],
  "autoRun": ["typecheck"],
  "doneGate": true
}
```

未配置时，检查器会从 `package.json`、`Cargo.toml`、`pyproject.toml`、`go.mod` 自动探测候选命令。

## License

[MIT](LICENSE)