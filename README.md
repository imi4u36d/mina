[![CI](https://github.com/imi4u36d/mina/actions/workflows/ci.yml/badge.svg)](https://github.com/imi4u36d/mina/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

<img src="src-tauri/icons/128x128.png" width="88" align="right" alt="mina" />

# mina

一个内置 Pi Agent 的桌面 AI 客户端（Tauri + Web 前端）。开箱即用内置 `pi` 引擎，手动添加 OpenAI 兼容模型端点，获得工具调用、多会话与本地优先的工程工作流。

## 功能

- 内置 Pi Agent 引擎：应用内打包独立 `pi` 二进制，无需本机额外安装 Node.js 或 `pi` CLI；通过 `pi --mode rpc` 子进程对话，支持流式文本、思考过程、工具调用/结果卡片、重试与压缩状态
- 手动模型配置：不内置默认端点；在设置 → 模型 中添加 OpenAI 兼容服务，点击同步后才写入 `~/.pi/agent/models.json`，不自动导入本机发现的服务
- 流式对话与 Markdown 渲染（代码块、列表、表格等），支持日夜间模式（自动跟随系统 / 手动切换）
- 多会话标签页：每个会话独立运行一个 pi 进程，后台继续流式生成；支持切换、重命名、休眠与关闭，标签列表在重启后保留
- Codex 风格三栏交互：项目/会话树、文件与 Diff 检查器、可拖拽或键盘调节分栏、窄屏抽屉与统一弹层转场；支持系统及手动「减少动态效果」
- 会话面板：最近会话列表与搜索、切换、重命名、从消息分叉、复制分支、手动压缩、导出 HTML
- 会话统计：上下文用量、输入/输出 token、费用、自动压缩与自动重试开关
- pi 模型与思考级别切换，模型选择器、设置页与聊天栏同步；上下文用量快捷键
- 流式引导/跟进：运行中继续输入可加入 steer 或 follow-up 队列，显示队列，停止时自动把队列消息放回输入框
- 图片附件：选择、拖拽或粘贴图片，随 prompt 发送并在用户消息中回显
- 工具卡片：edit 差异视图、write 文件预览、bash/read 输出，错误与耗时展示
- 扩展 UI：confirm / select / input / editor 对话框，以及通知
- 斜杠命令面板：自动加载 pi 的 skills、prompt templates 与扩展命令，支持键盘选择
- 权限与审计：每个会话独立选择只读 / 标准 / 自动编辑 / 全自动运行模式（输入栏切换，不在全局设置中），确定性策略、逐工具确认、敏感路径保护与本机审计日志
- 检查点与回滚：发送前用独立影子 Git 仓库快照工作区，支持整轮恢复、单文件差异与逐块反向回退，不污染用户 Git index
- 验证闭环：`.mina/checks.json` 配置测试 / 类型检查 / Lint，检查器展示结果、耗时与失败输出，可作为完成门禁
- 阶段条：底部显示执行中/验证中/已完成/需修复
- 快速打开与搜索：⌘P 模糊打开文件、⌘⇧F 全文搜索、`@` 引用路径，输入框与文件树联动
- 项目上下文：编辑 AGENTS.md、CLAUDE.md 与 Pi 系统提示，查看 token 估算，保存后下一轮生效
- Git 交付：按文件选择性提交、查看分支并切换分支、显式确认后推送；提交不会带入未勾选的文件
- 隔离 worktree 与子代理：命令面板可把输入框任务交给独立 worktree 的子代理，完成后汇总结果，避免并行修改互相覆盖
- 技能与命令：统一在设置的「命令与技能」中查看，并可直接填入对话使用
- 预算与诊断：会话费用上限确认、复制脱敏诊断信息、打开应用数据目录、检查 GitHub 最新 Release
- Enter 发送 / ⌘Enter 换行；⌘K 命令面板、⌘P 快速打开、⌘⇧F 搜索、⌘⇧S 会话面板、⌘N 新建会话

## 开发运行

```bash
npm install
npm run fetch:pi   # 下载对应平台的内置 pi 二进制到 src-tauri/resources/pi/
npm run build:js   # 用 esbuild 打包前端（含 marked/dompurify）
npm run tauri dev
```

`npm run tauri dev` 会先启动零缓存静态服务器（`scripts/dev-server.mjs`），再拉起 Tauri；前端改动重新打包后刷新窗口即可。提交前本地验证：

```bash
npm test                                                         # 前端纯逻辑单测
npm run build:js:prod                                            # esbuild 生产打包
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
./scripts/check-version.sh                                       # 清单版本与 VERSION 一致
```

开发规范、架构规矩与提交要求见 [CONTRIBUTING.md](CONTRIBUTING.md)；AI 助手与自动化代理的额外约束见 [AGENTS.md](AGENTS.md)。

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
- `src-tauri/src/policy.rs`：规则、项目信任与 JSONL 审计；运行模式按会话通过 `MINA_POLICY_MODE` 传给 guard 扩展
- `src-tauri/src/checkpoint.rs`：应用数据目录下的影子 Git 仓库，逐轮快照、恢复与差异
- `src-tauri/src/checks.rs`：读取 `.mina/checks.json`、自动探测项目命令、带超时执行并返回结果
- `src-tauri/src/search.rs`：尊重 `.gitignore` 的文件列表与全文搜索，供 ⌘P / ⌘⇧F 使用
- `src-tauri/src/git_ops.rs`：选择性 stage / commit、分支列表与切换，全部参数数组调用
- `src-tauri/src/rules.rs`：读取/保存 AGENTS.md、CLAUDE.md 与 Pi 系统提示
- `src-tauri/src/release.rs`：检查 GitHub 最新 Release，不自动安装
- `src-tauri/src/worktree.rs`：在应用数据目录创建隔离 Git worktree，供并行会话使用
- `src-tauri/resources/extensions/mina-guard.ts`：随包分发的 Pi 扩展，在 `tool_call` 执行前按策略拦截或确认
- `src/main.js`：前端源码（ESM，import marked/dompurify），由 esbuild 打包成 `src/main.bundle.js` 供页面加载
- `src/pi-attachments.js` / `src/pi-diff.js` / `src/pi-command-palette.js`：附件、diff 与斜杠命令面板模块
- `src/pi-tabs.js` / `src/pi-tabs.css`：会话标签栏（选择、关闭、新建、内联重命名）
- `src/security-center.js` / `src/checks-panel.js` / `src/checkpoints-panel.js`：安全、验证与检查点 UI
- `src/quick-open.js` / `src/git-commit.js`：快速打开、全文搜索与选择性提交对话框
- `src/unified-diff.js` / `src/hunk-review.js`：解析检查点 diff、勾选 hunk 并反向应用补丁
- `src/project-rules.js`：项目上下文编辑与 token 估算
- `src/`：HTML/CSS + 打包后的 JS，通过 `window.__TAURI__` 调用后端命令、监听事件

## 模型配置

首次使用不绑定任何工作目录，也不预置模型。打开设置 → **模型**，手动填写名称与 Base URL（可选 API Key），添加后点击 **重新同步**。mina 只探测你添加的端点，不会自动把本机发现的服务加入列表。

## Pi Agent

mina 启动时不会预先拉起 Pi Agent；只有恢复已有会话、打开会话或首次发送消息时才按需启动内置 pi 进程，并复用 `~/.pi/agent/` 下的认证、扩展、技能与历史会话。

1. 工作目录由顶部项目选择器设置，左侧边栏按工作区展示项目与会话结构，右侧检查器的「文件」页签显示当前工作目录的文件浏览器；首次使用和顶部「新建会话」不绑定目录，发送时会直接弹出目录选择器，选好后再发送。
2. 模型与思考级别在输入栏切换；首次使用不预置模型端点，需要时在设置 → 模型 中手动添加。
3. 「启动时恢复上次会话」在设置 → 通用中；「新建会话」会开启空白会话。
4. 顶部标签栏的 `+` 新建一个独立会话；每个会话对应独立的 pi 进程，后台会话继续运行，切换时恢复该会话的历史。后台空闲会话默认在 10 分钟后休眠，切回时自动恢复；也可在命令面板手动休眠。双击标签可重命名，`×` 关闭。
5. 顶部工具栏的会话按钮（或 ⌘⇧S）打开会话面板：搜索/切换最近会话、重命名、从用户消息分叉、复制分支、压缩上下文、导出 HTML，并查看 token/费用/上下文统计。
6. 运行中继续输入并回车会按「引导 / 跟进」模式排队；停止按钮会先清空队列并把消息放回输入框。⌘K 打开命令面板，直接调用 pi 的 skills/命令或切换模型。
7. 图片可用回形针、拖拽或粘贴加入，支持随消息发送。

pi 在本机拥有文件与命令工具权限。只有可信目录才建议开启「信任项目资源」（`--approve`，加载项目级 AGENTS.md、扩展与技能）。不开启时 pi 在 RPC 模式下会跳过未信任的项目资源。

## 安全模型

- 权限判断由本地确定性策略完成，不让模型决定是否放行。
- `mina-guard` 在 Pi 的 `tool_call` 阶段拦截：每个会话独立选择只读 / 标准 / 自动编辑 / 全自动运行模式（输入栏切换，仅当前会话生效）；只读模式拒绝写入/命令，敏感路径直接拒绝，高风险命令要求显式授权。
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

## 官方形象

<img src="docs/assets/mascot/mina-chibi.jpg" width="120" align="right" alt="米娜娘" />

**米娜娘（MINA）** 是 mina 的官方紫罗兰星芒猫娘（默认主题色 `#7c3aed`）：月光白渐变薰衣草紫长发配四角星芒发卡 ✦，掌管影子 Git 检查点回滚、`mina-guard` 安全策略与 `.mina/checks.json` 验证闭环。

完整设定集、角色三视图、四宫格表情、色板规范与初代橙色图标存档见 [docs/mascot.md](docs/mascot.md)。

<br clear="right" />

## License

[MIT](LICENSE)
