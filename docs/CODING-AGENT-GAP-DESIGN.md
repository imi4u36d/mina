# Mina 作为 Coding Agent 的能力差距与改进设计

> 评估对象：Mina v0.1.0（Tauri 2 + 内置 Pi v1.10.0 RPC）
> 评估视角：一次真实工程任务，能否 **安全开始、可控执行、可验证完成、失败可恢复**
>
> 核心判断：Mina 已经是一个完成度很高的 Pi 桌面客户端；距离成熟 coding agent，缺的不是聊天功能，而是 **Agent Harness（代理运行外壳）**。

---

## 0. 摘要

### 0.1 已经做得好的部分

这些是继续演进的基础，不建议推翻：

- **流式会话体验完整**：文本、思考、工具卡片、重试、压缩、中断、steer/follow-up 队列。
- **多标签与后台运行**：每个标签独立 pi 进程，后台标签继续生成；标签持久化。
- **会话管理完整**：最近会话、搜索、重命名、分叉、复制、压缩、导出 HTML。
- **工具结果可视化**：`edit`/`write` 的 diff、`bash`/`read` 输出、错误与耗时。
- **工作区检查器**：Git 变更列表与只读 diff、文件树、文件预览、`@路径` 插入。
- **模型服务管理**：本地 OpenAI 兼容端点探测与同步，模型/思考级别统一切换。
- **基础安全意识到位**：文件预览做了工作区路径约束；项目资源信任有显式开关；危险操作有确认弹窗。
- **后端有单测**：`workspace.rs`、`pi_sessions.rs`、`pi_models.rs` 共 15 个 Rust 单测。

### 0.2 三个结构性空洞

| 空洞 | 当前表现 | 真实后果 |
|---|---|---|
| **控制空洞** | 只有启动参数 `--approve`；工具调用开始后前端才收到事件；没有逐次审批、没有策略、没有审计 | Agent 可以执行 `rm -rf`、改任意文件、访问工作区外路径，用户只能事后看结果 |
| **恢复空洞** | 只有只读 `git diff`；没有快照、没有回滚、没有“撤销上一轮” | Agent 改错 12 个文件后，只能靠用户自己 `git checkout`；未提交工作可能丢失 |
| **验证空洞** | 工具卡片只展示 `bash` 输出；没有测试/lint/typecheck 执行、结果面板、失败跳转、完成门槛 | Agent 说“已完成”，但测试可能失败；用户无法快速证明任务真的完成 |

### 0.3 另外两个关键空洞

- **工作流空洞**：没有计划模式、任务清单、变更审查/接受、Git 写操作、子代理与 worktree 隔离。当前是“单线程聊天 + 只读侧栏”，不是“可监督的任务执行”。
- **上下文空洞**：没有仓库级代码搜索、模糊文件打开、符号大纲、`@` 引用补全、项目记忆/规则可见性。Agent 只能靠模型自己 `read`/`grep`，用户也无法快速把正确上下文喂进去。

### 0.4 优先级建议

| 优先级 | 能力 | 理由 |
|---|---|---|
| **P0** | 权限与审批 | 没有它，其他自动化能力都不该开放 |
| **P0** | 检查点与回滚 | 没有它，Agent 的自主编辑不可接受 |
| **P0** | 验证闭环 | 没有它，“完成”不可证明 |
| **P0** | 计划模式与任务清单 | 没有它，Agent 容易在错误方向上狂奔 |
| P1 | 上下文/搜索/项目记忆 | 决定 Agent 找不找得到正确代码 |
| P1 | 变更审查与 Git 交付 | 决定产出能否直接进入真实工作流 |
| P1 | 多 Agent / worktree | 决定能否并行处理真实任务 |
| P1 | MCP/扩展管理 | Pi 已具备，Mina 没产品化 |
| P1 | 可靠性与预算 | 决定长时间使用是否可信 |
| P1 | 可观测与诊断 | 出问题时能否定位 |
| P1 | 工程质量与安全基线 | 决定迭代速度和信任 |
| P2 | 终端、编辑器、快捷键、i18n、发布更新 | 体验与分发层 |

---

## 1. 能力基线矩阵

成熟度按 0–3 主观评分：0 缺失，1 只读/雏形，2 可用但不完整，3 成熟。

| 能力域 | 关键能力 | 当前实现与证据 | 成熟度 | 优先级 |
|---|---|---|---|---|
| 会话 | 流式文本/思考/工具卡片 | `main.js:5218` 事件处理；`main.js:4526` 工具卡片 | 3 | — |
| 会话 | 多标签、后台运行、持久化 | `main.js:1126` `persistTabs`；每标签独立 pi 进程 | 3 | — |
| 会话 | 分叉/复制/压缩/导出/统计 | 会话面板 + `pi_sessions.rs` | 3 | — |
| 会话 | 队列持久化与崩溃恢复 | `piQueue` 仅在内存（`main.js:118`），标签只存元数据 | 1 | P1 |
| 执行 | bash/read/write/edit 工具可视化 | `createPiToolCard`、`applyPiToolResult` | 2.5 | — |
| 执行 | 集成终端/后台进程管理 | 无 PTY、无进程面板，只有 `open -a Terminal` | 0 | P2 |
| 安全 | 逐工具审批/允许列表 | 无；仅启动时 `--approve`（`pi.rs:283`） | 0.5 | **P0** |
| 安全 | 危险命令拦截与审计 | 无策略、无审计日志 | 0 | **P0** |
| 安全 | OS 级沙箱/容器 | 无；pi 文档明确“不自带沙箱” | 0 | P2 |
| 安全 | 路径约束 | 文件预览有 root 约束（`workspace.rs:708`） | 2 | — |
| 安全 | CSP / 能力最小化 | `tauri.conf.json:25` `csp: null`；`withGlobalTauri: true` | 0.5 | P1 |
| 恢复 | 检查点/回滚/撤销上一轮 | 无；只有只读 diff | 0 | **P0** |
| 验证 | 测试/lint/typecheck 运行与结果 | 无；只能靠 Agent 自己跑 bash | 0.5 | **P0** |
| 验证 | 失败定位、诊断、完成门槛 | 无 | 0 | **P0** |
| 规划 | 计划模式/任务清单/阶段状态 | 无；`pi` README 明确跳过 plan mode | 0 | **P0** |
| 上下文 | 模糊文件打开、仓库搜索 | 只有文件树过滤；无 `⌘P`、无全文搜索 UI | 1 | P1 |
| 上下文 | 符号/仓库地图/引用补全 | 无 tree-sitter/LSP；`@` 只能从文件树按钮插入 | 0.5 | P1 |
| 上下文 | 项目规则/记忆可见性 | pi 会加载 AGENTS.md，但 Mina 不展示、不编辑 | 1 | P1 |
| 审查 | Diff 查看 | 只读 unified diff（`workspace.rs:676`） | 2 | — |
| 审查 | 变更前预览、接受/拒绝、hunk 级应用 | 无；工具直接执行 | 0 | P1 |
| Git | 状态与 diff | `workspace_git_summary` / `workspace_git_diff` | 2 | — |
| Git | stage/commit/branch/push/PR/冲突 | 无写操作 | 0 | P1 |
| 并行 | 子代理、任务 DAG、worktree 隔离 | 无；pi 明确跳过 sub-agents | 0 | P1 |
| 扩展 | Skills/斜杠命令 | 有命令面板与技能页，走 `get_commands` | 2 | — |
| 扩展 | MCP 服务器管理/状态/OAuth | pi 已支持，Mina 无 UI | 0.5 | P1 |
| 成本 | token/费用统计、自动压缩/重试 | 有统计与开关 | 2 | — |
| 成本 | 预算上限、模型 fallback、按角色路由 | 无硬上限、无 fallback | 0.5 | P1 |
| 可观测 | RPC 日志、turn 时间线、诊断包 | 无 | 0.5 | P1 |
| 工程 | Rust 单测 | 15 个单测 | 2 | — |
| 工程 | 前端单测/CI/lint/format | 无 `npm test`、无 CI、无 lint 配置 | 0.5 | P1 |
| 发布 | 自动更新/签名/崩溃上报 | 无 updater 插件、无签名流程 | 0 | P2 |
| 体验 | 快捷键/主题/减少动效 | 基础快捷键与主题完整 | 2 | — |
| 体验 | 快捷键自定义/i18n/a11y | 硬编码中文；无键位配置 | 1 | P2 |

---

## 2. P0：先补齐“可控、可逆、可证、可计划”

### 2.1 权限与审批系统

#### 问题

当前 Mina 对 Agent 的控制只有启动参数：

- `src-tauri/src/pi.rs:262` 的 `spawn_pi` 只拼 `--session`、`--approve`。
- 设置里只有“信任项目资源”开关（`index.html` 的 Pi 面板）。
- 前端 `handlePiUiRequest`（`main.js:5075`）已经能处理 `confirm/select/input/editor`，但这是 **扩展主动发起** 的对话框，不是宿主对工具调用的策略拦截。
- 工具调用事件 `tool_execution_start` 到达时，工具已经开始执行；宿主无法用 RPC 事件阻止它。

Pi 官方安全文档也明确：工具以 pi 进程的 OS 权限运行，不会在每次工具调用前询问；项目信任只控制加载哪些项目资源，不是执行边界。

#### 设计目标

把“权限”做成产品能力，而不是一个布尔开关：

1. **四种运行模式**
   - `只读`：只允许 `read/grep/find/ls` 等只读工具；适合陌生仓库、代码评审。
   - `标准`：工作区内编辑自动允许；删除、安装、网络、工作区外访问需要确认。
   - `自动编辑`：工作区内编辑与常见构建命令自动允许；高风险操作仍确认。
   - `全自动`：不弹确认，但硬拒绝列表仍然生效；仅对可信项目开放。

2. **策略模型**（确定性，不用模型判断权限）
   ```json
   {
     "version": 1,
     "mode": "standard",
     "rules": [
       { "tool": "bash", "match": "rm -rf *", "decision": "deny", "scope": "global" },
       { "tool": "bash", "match": "npm test*", "decision": "allow", "scope": "project" },
       { "tool": "write", "path": ".env*", "decision": "deny", "scope": "global" },
       { "tool": "bash", "match": "git push*", "decision": "ask", "scope": "project" }
     ],
     "projectTrust": { "/path/to/repo": "trusted" }
   }
   ```
   解析顺序：会话临时规则 > 项目规则 > 全局规则 > 模式默认；更具体的规则优先；未命中按模式默认。

3. **风险分级**（用于 UI 展示与默认策略）
   | 级别 | 例子 | 默认 |
   |---|---|---|
   | L0 只读 | `read`、`grep`、`find`、`git status`、`git diff` | 允许 |
   | L1 工作区编辑 | `edit`/`write` 工作区内、`npm test`、`cargo check` | 标准模式允许 |
   | L2 中等风险 | 安装依赖、网络请求、工作区外读写、`git checkout/reset` | 确认 |
   | L3 高风险 | `sudo`、`rm -rf` 非临时目录、`curl \| sh`、force push、`.ssh`/`.env`/Keychain | 硬确认或拒绝 |

4. **执行点：内置 Pi 扩展 `mina-guard`**
   - 监听 `tool_call`，在工具执行前读取策略文件并计算决策。
   - 需要确认时通过 `confirm()` / `select()` 发起 `extension_ui_request`，带 `blockedKind: "permission"`；宿主现有对话框可直接复用。
   - 宿主把“允许一次 / 本会话允许 / 始终允许 / 拒绝”写回策略文件；扩展下一次调用读取。
   - 粗粒度兜底：宿主按模式传 `--tools` 预设。只读模式直接不暴露写工具；但这只是第一层，不能替代 `tool_call` 拦截。

5. **审计**
   - 每条工具调用记录：时间、tab、工具、参数摘要（脱敏）、决策、批准范围、耗时、退出码。
   - 存储为 JSONL，按天轮转；设置页可查看/导出/清空。
   - 默认本地保存，不上传。

6. **秘密保护**
   - 审批弹窗对命令中的 token、Authorization、key 做掩码。
   - 审计日志默认不记录完整环境变量与长文本。
   - 对 `.env`、`.ssh`、`.aws`、Keychain 相关路径默认拒绝读取/写入。

#### 实现落点

| 模块 | 职责 |
|---|---|
| `extensions/mina-guard.ts` | `tool_call` 拦截、风险分级、发起确认、读取策略 |
| `src-tauri/src/policy.rs` | 策略 CRUD、路径规范化、审计写入、项目信任 |
| `src/approval.js` | 审批抽屉：工具、路径、命令、风险原因、diff 入口 |
| `src/index.html` 设置新增“安全”分组 | 模式、规则列表、审计、项目信任 |

#### 验收标准

- 只读模式下，模型无法调用 `write/edit/bash`；强行调用被拒绝。
- `rm -rf ./src` 在标准模式弹出确认；拒绝后工具不执行；允许一次后执行。
- “始终允许 `npm test`”写入项目策略，下次不再询问。
- 工作区外路径写入被拒绝，且审计日志有记录。
- 审批弹窗可一键打开该文件的 diff/预览。
- 关闭弹窗或按 Esc 等价于拒绝，不会默认放行。

#### 边界说明

正则/模式匹配不是安全边界。真正的隔离仍应依赖容器/沙箱；Mina 的第一阶段目标是 **把“未经确认的高风险操作”变成默认不可能**，并在文档中明确这一限制。

---

### 2.2 检查点与回滚

#### 问题

- 当前只有 `workspace_git_summary` 和 `workspace_git_diff`（`workspace.rs:550`、`workspace.rs:676`），没有写操作、没有快照。
- Agent 的 `edit`/`write` 直接落盘；工具卡片只展示 diff。
- 用户想撤销，只能自己 `git checkout`；未跟踪文件、未提交修改、非 Git 目录都没有安全网。

#### 设计目标

每次用户发起一个 turn 之前，自动创建一份不污染用户仓库的工作区快照；支持按 turn 回滚。

1. **影子 Git 仓库**
   - 位置：应用数据目录下 `checkpoints/<sha256(projectRoot)>/repo.git`。
   - 通过 `GIT_DIR=<shadow> GIT_WORK_TREE=<projectRoot>` 操作，不碰用户 `.git/index`。
   - 快照内容：`git add -A` 后 `git commit`，包含未跟踪但未忽略的文件；不强行加入 `node_modules`、`.git`、构建产物。
   - 引用：`refs/mina/<checkpoint-id>`；commit message 记录 tab、turn、触发原因。

2. **触发时机**
   - 宿主在发送 prompt 前创建快照（保证在任何工具写文件之前）。
   - 可配置“仅首次编辑前快照”以减少大仓库开销；MVP 建议每个用户 turn 一次。
   - 恢复/合并前也创建快照，保证操作可逆。

3. **恢复粒度**
   - 恢复整个 turn：把快照中的文件写回工作区，并删除该 turn 新增的文件。
   - 恢复单文件：只还原选中路径。
   - 恢复前必须展示“将修改/删除哪些文件”的预览；恢复过程禁止 Agent 同时运行。

4. **元数据**
   ```json
   {
     "id": "ck_20261214_153012_ab12",
     "tabId": "tab-3",
     "turnId": "turn-9",
     "cwd": "/Users/me/project",
     "createdAt": 1765774212,
     "fileCount": 14,
     "reason": "before_prompt",
     "ref": "refs/mina/ck_20261214_153012_ab12"
   }
   ```

5. **保留策略**
   - 每个项目保留最近 50 个 turn 快照；超过后按时间清理。
   - 大文件（> 5 MB）默认跳过并在元数据标记 `skippedLarge`；恢复时提示不完整。
   - 影子仓库不参与用户 Git 状态；`.gitignore` 中的文件不纳入快照，避免把密钥/产物写进快照。

6. **UI**
   - 检查器新增“检查点”页签：时间线、涉及文件、`恢复此轮`、`只看差异`。
   - 工具卡片与 diff 视图提供“回到本轮开始”。
   - 顶部状态显示“已创建检查点 / 快照失败”，失败时禁止进入全自动模式。

#### 实现落点

| 模块 | 职责 |
|---|---|
| `src-tauri/src/checkpoint.rs` | 影子仓库初始化、快照、恢复、清理、元数据 |
| `src-tauri/src/lib.rs` | 注册 `checkpoint_create/list/restore/prune` |
| `src/checkpoint-panel.js` | 时间线与恢复 UI |
| `src/main.js` | 发送 prompt 前调用快照；`agent_settled` 后刷新列表 |

#### 验收标准

- 在非 Git 目录中修改 3 个文件（含 1 个新文件），恢复后内容逐字节一致，新文件被删除。
- 恢复不会改变用户原有 staged/unstaged 状态（影子仓库隔离）。
- 恢复前弹出文件变更预览；取消不产生任何写入。
- 快照失败时 UI 明确提示，并阻止“全自动”模式继续。
- 大文件被跳过时有标记，不会静默丢数据。

---

### 2.3 验证闭环

#### 问题

- 当前 Agent 是否“完成”，完全取决于模型自己的判断。
- `bash` 工具卡片只显示输出；没有项目级检查定义、没有结果聚合、没有失败跳转。
- 没有“测试失败后自动把失败摘要交给 Agent 修复”的闭环。

#### 设计目标

让“完成”有可执行的证据：项目定义检查命令，Mina 负责运行、展示、回传、门禁。

1. **检查配置**
   - 项目级 `.mina/checks.json`：
     ```json
     {
       "version": 1,
       "checks": [
         { "id": "typecheck", "name": "类型检查", "command": "npm run typecheck", "timeoutMs": 120000 },
         { "id": "test", "name": "单元测试", "command": "npm test -- --run", "timeoutMs": 300000 },
         { "id": "lint", "name": "Lint", "command": "npm run lint", "timeoutMs": 120000 }
       ],
       "autoRun": ["typecheck"],
       "doneGate": true
     }
     ```
   - 无配置时自动探测：`package.json` 的 `test/lint/typecheck/build`、`Cargo.toml`、`pyproject.toml`、`go.mod`、`Makefile`；探测结果让用户确认后写入。
   - 支持“本次只跑某个检查”“全部运行”“取消”。

2. **运行器**
   - Rust 侧 `checks.rs` 使用异步进程，流式输出事件（`check_output`），限制单检查输出（例如 1 MB，保留头尾）。
   - 记录退出码、耗时、工作目录、命令。
   - 登录 shell 环境复用 pi 的 PATH 策略，避免 GUI 启动找不到 `node`。
   - 并发上限 2，避免多个检查同时吃满 CPU。

3. **结果展示**
   - 检查器新增“检查”页签：状态（未运行/运行中/通过/失败/超时）、耗时、输出。
   - 解析常见 `file:line:col`、`FAIL src/x.test.ts`、Rust `--> src/x.rs:10:5`，生成可点击条目；点击打开文件预览并定位行。
   - 失败时提供“发送给 Agent 修复”：只发送失败摘要（检查名、命令、退出码、最后 N 行、关键错误），不发送整段日志。

4. **阶段与门禁**
   - turn 状态增加 `verifying`：Agent `agent_settled` 后，如果存在改动且配置了检查，自动/手动进入验证。
   - `doneGate: true` 时，检查失败则 turn 标记“未通过验证”，不显示“已完成”徽标；用户可强制标记完成，但会记录。
   - 可选“自动修复一轮”：失败后自动把摘要发给 Agent，最多 N 次，避免死循环。

5. **后续扩展**
   - `diagnostics`：接入 `tsc --noEmit`、`cargo check --message-format=json`、`eslint -f json`，把结构化诊断映射到文件/行。
   - LSP 作为 P2：不要第一阶段就上完整 LSP 客户端，成本高、收益慢。

#### 实现落点

| 模块 | 职责 |
|---|---|
| `src-tauri/src/checks.rs` | 配置读取/探测、执行、流式输出、超时、取消 |
| `src/checks-panel.js` | 检查列表、运行、结果、失败跳转 |
| `src/main.js` | `agent_settled` 后触发验证；把失败摘要注入草稿/发送 |
| `src/index.html` 设置新增“验证”分组 | 自动运行、门禁、超时、命令编辑 |

#### 验收标准

- 配置一个必失败测试，运行后显示失败、退出码、可点击的 `file:line`。
- 修复后重跑变绿，turn 徽标从“未验证”变为“已验证”。
- 超时检查被终止，状态为“超时”，不会卡住 UI。
- “发送给 Agent 修复”只包含失败摘要，不包含完整日志。
- 未配置检查时，UI 不假装“已验证”，而是明确“未配置验证”。

---

### 2.4 计划模式与任务清单

#### 问题

- 当前 Agent 收到 prompt 就直接开始改文件；没有“先调研、给计划、等批准”的阶段。
- 标签状态只有 idle/busy/streaming；没有 planning/verifying/reviewing。
- 没有任务清单，长任务执行到一半无法判断进度。
- Pi 官方 README 明确：pi 跳过 plan mode 和 sub-agents；这两项需要宿主补。

#### 设计目标

用“只读计划标签页 → 批准 → 执行标签页”的方式，低风险地引入计划阶段，不依赖未标准化的 Pi 内部 API。

1. **两种标签**
   - `plan` 标签：以只读工具启动（`--tools read,grep,find,ls`），提示词要求输出结构化计划，不允许写文件。
   - `exec` 标签：批准后创建，带完整工具，注入计划作为上下文。

2. **计划格式**
   ```json
   {
     "goal": "给会话面板加导出 Markdown",
     "assumptions": ["导出使用现有 session 文件"],
     "steps": [
       { "id": 1, "title": "读取 session 格式与导出实现", "files": ["src-tauri/src/pi_sessions.rs"], "risk": "low" },
       { "id": 2, "title": "实现 Markdown 导出命令", "files": ["src-tauri/src/pi_sessions.rs"], "risk": "medium" },
       { "id": 3, "title": "接入会话面板按钮并验证", "files": ["src/main.js", "src/index.html"], "risk": "low" }
     ],
     "checks": ["npm test", "cargo test"],
     "rollback": "每个执行 turn 自动创建检查点"
   }
   ```
   前端解析失败时降级为 Markdown 展示，不阻塞。

3. **交互**
   - Composer 增加模式切换：`计划` / `执行`。
   - 计划标签页输出后，右侧显示“计划”面板：步骤、涉及文件、风险、验证命令。
   - 用户可以编辑步骤、删除步骤、调整顺序，然后“批准并执行”。
   - 批准后创建执行标签，首条消息包含计划与“按步骤执行，每步完成后更新清单”。
   - 执行中，计划面板显示当前步骤；Agent 可通过自定义 `update_todo` 工具更新状态（P1），MVP 可由宿主根据工具调用粗略推进。

4. **阶段状态机**
   ```text
   idle
     └─(发送计划请求)→ planning
          └─(计划生成)→ plan_review
               ├─(批准)→ executing
               │     └─(agent_settled)→ verifying
               │           ├─(检查通过)→ done
               │           └─(检查失败)→ needs_fix → executing
               └─(拒绝/修改)→ planning
   ```
   UI 至少显示 `计划中 / 待批准 / 执行中 / 验证中 / 待审查 / 已完成 / 失败`，不要只用“忙”。

5. **与权限的关系**
   - 计划标签天然只读，不需要审批弹窗。
   - 执行标签继承项目的权限模式；批准计划不等于批准所有高风险命令。

#### 实现落点

| 模块 | 职责 |
|---|---|
| `src/plan-panel.js` | 计划解析、编辑、批准、步骤状态 |
| `src/main.js` | 标签类型、模式切换、阶段状态、批准后创建执行标签 |
| `src-tauri/src/pi.rs` | `PiStartOptions` 增加 `tools` / `label`（只读预设） |
| `extensions/mina-todo.ts`（P1） | `update_todo` 工具，写回宿主计划状态 |

#### 验收标准

- 计划模式下，模型无法写文件；尝试写会被工具层拒绝。
- 计划生成后可编辑步骤并批准；执行标签首条消息包含计划。
- 执行中计划面板高亮当前步骤；完成后状态为“待验证”。
- 计划标签关闭不影响已创建的执行标签。
- 解析失败时仍可阅读原始计划，不会白屏。

---

## 3. P1：把“能跑”变成“能交付”

### 3.1 上下文获取：搜索、模糊打开、符号、项目记忆

**缺口**

- 只有左侧文件树过滤；没有 `⌘P` 快速打开、没有仓库全文搜索 UI、没有符号大纲。
- `@` 只能从文件预览按钮插入；输入框里打 `@` 没有补全。
- pi 会加载 `AGENTS.md`，但 Mina 不展示加载了哪些规则、不能编辑、不能查看 token 占用。

**设计**

- `⌘P` 模糊文件打开：Rust 侧用 `ignore` crate 遍历（尊重 `.gitignore`），缓存文件名列表；前端做 fuzzy 匹配；回车插入 `@相对路径` 或打开预览。
- `⌘⇧F` 仓库搜索：`ignore` + `grep` crate，支持大小写/正则/文件类型过滤；结果按文件分组，点击跳行。
- 符号大纲：先做轻量正则/tree-sitter（按语言逐步接入），列出函数/类/导出；点击插入 `@path#symbol`。
- `@` 补全：Composer 监听 `@`，弹出文件/符号选择器；选择后插入相对路径，并可在发送前展开为文件摘要（受 token 预算限制）。
- 项目规则面板：
  - 展示 `AGENTS.md`、`CLAUDE.md`、`.pi/SYSTEM.md`、`.pi/APPEND_SYSTEM.md` 的加载状态与内容。
  - 允许编辑项目级 `AGENTS.md`，保存前 diff 预览。
  - 显示“本次会话注入了哪些规则/技能”，避免黑盒。
- 仓库地图（P2）：文件 + 导出符号 + 依赖边的压缩索引，按 token 预算选取；不要一开始做全量 embedding。

**验收**

- 10k 文件仓库中 `⌘P` 输入 3 个字符能在 100ms 内出结果（缓存后）。
- 搜索 `TODO` 返回分组结果，点击打开文件并定位。
- 输入 `@` 出现文件候选；选择后发送的消息包含正确相对路径。
- 规则面板能看出 `AGENTS.md` 是否被加载；编辑保存后下一次会话生效。

---

### 3.2 变更审查与接受

**缺口**

- 工具执行前没有预览；执行后只有只读 diff。
- 没有“接受/拒绝本次修改”“按文件回滚”“hunk 级应用”。

**设计（分阶段）**

- **MVP：整次工具审批 + 文件级回滚**
  - `mina-guard` 对 `edit`/`write` 展示：文件、增删行数、关键 diff 摘要、风险。
  - 批准后执行；拒绝则不落盘。
  - 检查点面板支持“还原此文件到此轮开始”。
- **第二阶段：hunk 级接受/拒绝**
  - 不直接使用 pi 的 `edit`/`write`，而是提供自定义 `apply_patch` 工具（扩展注册），把补丁按 hunk 暂存；宿主展示勾选，确认后一次性写入。
  - 这是较大的工具层改造，不建议放在 P0。
- **审查入口**
  - diff 视图增加“打开文件”“复制补丁”“让 Agent 解释此变更”。
  - 多文件变更支持按文件折叠、只看未审查文件。
- **风险**
  - pi 的 `edit` 参数在不同版本可能变化；扩展需要兼容参数结构，解析失败时降级为整文件审批。

**验收**

- `write` 新文件前弹出预览；拒绝后文件不存在。
- 一次修改 5 个文件后，可只回滚其中 1 个。
- diff 中点击文件能在预览器打开并定位。

---

### 3.3 Git 交付闭环

**缺口**

- 只有 `git status`/`diff` 读取；没有 stage、commit、branch、push、PR、冲突处理。
- 检查器只显示分支名，不能切换。

**设计**

- 新增 Rust `git_ops.rs`，全部通过参数数组调用 `git`，禁止 shell 拼接。
- 能力：
  - stage/unstage 文件或 hunk（hunk 依赖 3.2）。
  - commit：Agent 生成提交信息 → 用户编辑 → 只提交选中文件。
  - 分支：创建/切换/删除（删除需确认）；展示 ahead/behind。
  - push：默认不自动；需要显式确认；force push 归入 L3。
  - PR：检测 `gh`，生成标题/正文，确认后创建；无 `gh` 时给出 compare URL。
  - 冲突：列出冲突文件，提供“让 Agent 解决”，解决后必须跑检查。
- 所有写操作接入审批与审计；默认策略“commit 允许、push 询问、force push 拒绝”。

**验收**

- 只提交选中文件，不误带其他 Agent/用户的改动。
- 提交信息可编辑；取消不产生 commit。
- 冲突文件能被识别，解决后检查通过才允许继续。

---

### 3.4 多 Agent 与 worktree 隔离

**缺口**

- 当前“多标签”只是多个独立 pi 进程；它们共享同一个工作区，并行编辑会互相覆盖。
- 没有子代理、任务 DAG、结果汇总、成本归集。
- Pi 明确不内置 sub-agents，需要宿主或扩展实现。

**设计**

- **Worktree 管理**：`git worktree add <appData>/worktrees/<id> <base>`；每个执行标签绑定一个 worktree；完成后展示 diff，用户选择合并/丢弃。
- **子代理协议**：
  - 父任务生成子任务（目标、范围、验收、可用工具、预算）。
  - 子代理在独立 worktree + 独立 session 中运行；只回传摘要、diff、检查结果、成本。
  - 父代理不能直接读子代理全部上下文，避免上下文爆炸。
- **编排 UI**：
  - 任务板：待办/运行中/待审查/完成；显示依赖关系。
  - 每个任务有独立日志、diff、检查、成本。
  - 合并需要人工确认；冲突走 3.3。
- **风险**：
  - 并行写入同一文件必须禁止或串行化；MVP 先做“只读探索子代理 + 单写者”。
  - 不要用“多开标签”冒充多 Agent；没有隔离就没有并行收益。

**验收**

- 两个子任务在独立 worktree 修改同一文件，互不影响。
- 父任务能收到子任务摘要与 diff，不包含完整 transcript。
- 合并冲突被阻止并提示；丢弃 worktree 不污染主工作区。

---

### 3.5 MCP、扩展与技能管理

**缺口**

- pi 已内置 MCP、`/mcp`、`pi mcp list`；Mina 没有服务器列表、状态、OAuth、工具暴露控制。
- Skills 页能看/用命令，但没有启用/禁用、来源、信任提示。
- 项目级 `.pi/mcp.json` 与用户级 `mcp.json` 的合并结果不可见。

**设计**

- 设置新增“扩展”分组：
  - MCP 服务器：名称、命令、状态、工具数、错误、启用开关；读取用户级与项目级配置，展示合并结果与来源。
  - OAuth：调用 `pi mcp login <server>` 或引导用户在终端完成；显示“需要登录”。
  - 工具暴露：按服务器/工具启用，映射到 `--tools` 与审批策略；MCP 的 `destructiveHint` 接入风险分级。
  - 扩展/包：列出已安装包、版本、来源、信任状态；启用/禁用；更新提示。
  - Skills：按来源（用户/项目/包）分组，启用/禁用，查看 SKILL.md。
- 安全：安装/启用扩展前明确警告“扩展以完整权限运行”；默认不自动加载项目扩展。

**验收**

- 新增一个 MCP 服务器后能看到连接状态与工具列表；错误可见。
- 禁用某服务器后，模型不再看到其工具。
- 项目级配置被信任前不加载；信任决定有记录。

---

### 3.6 可靠性与预算

**缺口**

- 队列只在内存（`main.js:118`），刷新/崩溃丢失。
- 标签只持久化元数据；运行中的 turn 无法恢复，重启后只能看到“断了”。
- 有 token/费用统计，但没有预算上限、没有模型 fallback。
- 自动重试只重试当前模型。

**设计**

- **状态持久化**：把 tabs、队列、计划、检查结果、审批待办写入应用数据目录的 `state.json`（临时文件 + rename 原子写），带 schema version；localStorage 只保留 UI 偏好。
- **崩溃恢复**：
  - 启动时读取“运行中”快照，标记 `interrupted`；展示“上次会话在工具 X 中断”。
  - 提供“继续会话”“重试上一轮”“回滚到检查点”，不自动重发。
  - 未完成的工具调用在 UI 上有明确状态，不假装成功。
- **预算**：
  - 每会话/每日 token 与费用上限；80% 警告，100% 阻止新请求或要求确认。
  - 本地模型可配置费用为 0。
  - 统计按模型/任务归集，支持导出。
- **模型 fallback**：
  - 有序模型链：主模型失败/超时/限流后切换；记录切换原因。
  - 按角色路由（规划/执行/审查可用不同模型），但不要过度设计。
- **重试策略**：区分网络错误、限流、上下文超限；上下文超限走压缩而不是盲目重试。

**验收**

- 运行中强制退出，重启后能看到中断点与“重试/回滚”选项。
- 队列中的 steer/follow-up 在重启后仍在。
- 预算到 100% 后新请求被阻止，提示可调整上限。
- 主模型 429 后自动切换备用模型，并在 UI 标注。

---

### 3.7 可观测与诊断

**缺口**

- 只有 stderr tail 和零散 toast；没有 RPC 日志、turn 时间线、诊断包。
- 出问题时很难判断是模型、pi、工具还是 UI 的问题。

**设计**

- **开发者模式**（设置中开启）：
  - 每个 tab 的 RPC 入/出记录环形缓冲（默认 2000 条），敏感字段脱敏。
  - 导出 JSONL；一键复制诊断包：应用版本、pi 版本、OS、模型、stderr tail、最近错误、脱敏日志路径。
- **Turn 时间线**：
  - 用户消息 → 模型首 token → 工具调用序列 → 检查 → diff → 完成/失败；显示耗时、token、费用。
  - 工具失败聚合，按错误类型分组。
- **性能指标**：TTFT、tokens/s、工具耗时 P50/P95、检查耗时；本地展示，不上传。
- **错误边界**：前端 `unhandledrejection`/`error` 统一记录并 toast；Rust 命令错误保留上下文。

**验收**

- 开启开发者模式后能导出最近一次失败的完整 RPC 记录（无密钥）。
- 诊断包能定位“模型返回 401”与“工具超时”的差异。
- 时间线能看出每个工具耗时与总耗时。

---

### 3.8 工程质量与安全基线

**缺口**

- 前端没有自动化测试；`package.json` 只有 build/watch/tauri 脚本。
- 没有 CI、没有 lint/format 配置。
- `main.js` 约 187 KB，单文件承载过多职责；`styles.css` 约 95 KB。
- `tauri.conf.json` 的 CSP 为 `null`；`withGlobalTauri: true` 把完整 API 暴露给页面。
- 打包没有 minify/sourcemap 配置；`main.bundle.js` 约 515 KB。
- localStorage 状态没有 schema version/migration。

**设计**

- **测试**：
  - 前端用 Vitest + happy-dom（或 node:test + 轻量 DOM），优先覆盖纯逻辑：diff 解析、命令过滤、tab 持久化迁移、模型 key、格式化。
  - Rust 保持 `cargo test`；新增 policy/checkpoint/checks 的纯函数单测。
  - CI：`npm ci && npm run build:js && npm test`，`cargo fmt --check && cargo clippy -- -D warnings && cargo test`；Tauri 打包可只在 tag 跑。
- **拆模块**：把 `main.js` 按职责拆为 `session-store.js`、`pi-runtime.js`、`tool-render.js`、`composer.js`、`settings.js`；先抽纯函数，不强行上框架。
- **安全基线**：
  - 配置 CSP（按 Tauri 文档验证 `ipc:`/`http://ipc.localhost` 等来源）。
  - 评估是否关闭 `withGlobalTauri`，改用显式 `@tauri-apps/api` 调用。
  - 统一外部链接处理，禁止 `javascript:`/`data:` 导航。
  - 工具输出继续用 `textContent`；Markdown 保持 DOMPurify 白名单。
- **构建**：esbuild 开启 `--minify` 与 sourcemap（开发不压缩）；CI 校验 bundle 大小阈值。
- **迁移**：`mina.schemaVersion` + 迁移函数；未知版本降级而不是崩溃。

**验收**

- `npm test` 与 `cargo test` 在 CI 通过。
- 新增纯函数有对应测试；覆盖率不强制 100%，但核心解析/持久化必须有。
- CSP 生效后应用功能不退化；外部链接仍可打开。
- 旧版本 localStorage 能平滑迁移。

---

## 4. P2：体验与分发

| 能力 | 设计要点 |
|---|---|
| 集成终端 | `portable-pty` + xterm.js；支持后台任务、端口、进程终止；与检查运行器复用进程管理 |
| 快速打开/编辑器 | `⌘P` 文件、`⌘⇧F` 搜索、行号跳转；轻量编辑或“在外部编辑器打开到行” |
| 快捷键自定义 | 键位表、冲突检测、导入/导出；命令面板显示当前键位 |
| i18n | 抽取硬编码中文；至少中/英；日期/数字本地化 |
| 可访问性 | 焦点陷阱、aria-live、键盘可达、对比度；已有 `prefers-reduced-motion` 基础 |
| 多模态 | 截图/标注后附加；图片输出预览；附件大小与类型限制 |
| 提示词配置 | 项目/用户级系统提示、角色、审查模板；展示注入内容与 token 预算 |
| 会话检索 | 跨会话全文搜索、按项目/时间过滤、导出 Markdown/JSON |
| 自动更新 | `tauri-plugin-updater` + 签名清单 + stable/beta 通道；失败回滚 |
| 崩溃上报 | 本地 crash dump 优先；远程上报必须 opt-in、脱敏 |
| 签名分发 | macOS notarization、Windows 签名、Linux 包；版本兼容矩阵 |

---

## 5. 架构落点

### 5.1 分层

```text
┌──────────────────────────────────────────────────────────────┐
│ 前端 (src/*.js, index.html, styles.css)                      │
│ 会话/工具卡片 · 审批抽屉 · 计划面板 · 检查面板 · 检查点时间线 │
│ 搜索/快速打开 · 设置（安全/验证/扩展） · 诊断视图             │
└───────────────────────────┬──────────────────────────────────┘
                            │ Tauri commands / events
┌───────────────────────────▼──────────────────────────────────┐
│ Agent Host (Rust, src-tauri/src)                             │
│ policy · checkpoint · checks · search · git_ops · state      │
│ diagnostics · mcp · pty(optional) · worktree(optional)       │
└───────────────────────────┬──────────────────────────────────┘
                            │ JSONL RPC (stdin/stdout)
┌───────────────────────────▼──────────────────────────────────┐
│ Pi 执行内核 (bundled pi v1.10.0)                              │
│ 模型循环 · 工具执行 · 会话/压缩/分叉 · MCP · extensions       │
└───────────────────────────┬──────────────────────────────────┘
                            │ --extension
┌───────────────────────────▼──────────────────────────────────┐
│ Mina 内置 Pi 扩展                                             │
│ mina-guard(权限) · mina-todo(任务清单) · 可选 apply_patch     │
└──────────────────────────────────────────────────────────────┘
```

### 5.2 宿主 vs 扩展 vs Pi 的边界

| 关注点 | 放在哪里 | 原因 |
|---|---|---|
| 模型循环、工具实现、压缩、会话树 | Pi | 不要重造；升级跟随上游 |
| 启动参数（cwd、tools、session、extension） | 宿主 | `pi.rs` 已控制 spawn，最适合 |
| 逐工具拦截/审批 | Pi 扩展 | RPC 事件是事后的；只有 `tool_call` 能阻止执行 |
| 检查点、验证、搜索、Git 写、状态持久化 | 宿主 Rust | 需要文件系统/进程/持久化，且不应塞进模型进程 |
| 计划生成 | 只读 Pi 标签 + 宿主提示词 | 不需要扩展 API，风险最低 |
| 计划进度更新 | Pi 扩展工具（P1） | 让模型显式更新，而不是解析自然语言 |
| 多 Agent/worktree | 宿主编排 | 需要进程、工作树、预算与结果汇总 |

### 5.3 新增模块建议

| 模块 | 关键命令/事件 | 说明 |
|---|---|---|
| `src-tauri/src/policy.rs` | `policy_get/set/list_audit` | 策略、项目信任、审计 |
| `src-tauri/src/checkpoint.rs` | `checkpoint_create/list/restore/prune` | 影子 Git 快照 |
| `src-tauri/src/checks.rs` | `checks_detect/run/cancel`、`check_output` | 检查运行器 |
| `src-tauri/src/search.rs` | `search_files/grep/symbols` | 文件/全文/符号 |
| `src-tauri/src/git_ops.rs` | `git_stage/commit/branch/push/pr` | Git 写操作，参数数组调用 |
| `src-tauri/src/state.rs` | `state_load/save` | 原子状态持久化与迁移 |
| `src-tauri/src/diagnostics.rs` | `diag_export` | RPC 日志、诊断包 |
| `src-tauri/src/mcp.rs` | `mcp_list/status/login` | 包装 pi MCP 配置与命令 |
| `extensions/mina-guard.ts` | `tool_call` | 权限门 |
| `extensions/mina-todo.ts` | `update_todo` | 任务清单同步 |

### 5.4 阶段状态机

```text
                 ┌──────────────┐
                 │     idle     │
                 └──────┬───────┘
        plan request    │    exec request
                 ┌──────▼───────┐
                 │   planning   │
                 └──────┬───────┘
                        │ plan ready
                 ┌──────▼───────┐
                 │ plan_review  │
                 └───┬──────┬───┘
             approve │      │ reject/edit
                 ┌───▼──┐   └──────► planning
                 │execut│
                 │ ing  │
                 └───┬──┘
                     │ agent_settled
                 ┌───▼───────┐
                 │ verifying │
                 └───┬───┬───┘
              pass   │   │ fail
                 ┌───▼┐ ┌▼────────┐
                 │done│ │ needs_fix│
                 └────┘ └────┬─────┘
                             │ retry/edit
                          executing
```

UI 必须显示阶段，而不是只显示“忙/空闲”；阶段决定按钮可用性（例如计划阶段不能“接受变更”，验证失败不能“完成”）。

### 5.5 状态与存储

| 数据 | 位置 | 说明 |
|---|---|---|
| UI 偏好（主题、宽度） | localStorage | 可丢失，不需要迁移复杂度 |
| tabs、队列、计划、审批待办 | 应用数据目录 `state.json` | 原子写、schema version、崩溃恢复 |
| 策略与项目信任 | 应用数据目录 `policy.json` | 审计与策略分离 |
| 检查点 | 应用数据目录 `checkpoints/` | 影子 Git 仓库 |
| 审计日志 | 应用数据目录 `audit/YYYY-MM-DD.jsonl` | 按天轮转 |
| 会话 | `~/.pi/agent/sessions` | 继续复用 pi，不复制 |
| 规则/技能 | `AGENTS.md`、`~/.pi/agent/skills` | 展示与编辑，不另建体系 |

### 5.6 安全边界

- 宿主侧路径约束（文件预览已有）应扩展到所有文件读写命令。
- 审批是“减少误操作”，不是“对抗恶意代码”；文档与 UI 都要明确。
- 对不可信仓库，推荐“只读模式 + 容器/沙箱”；Mina 不应宣称自己提供 OS 级隔离。
- 扩展以完整权限运行；内置扩展必须随包签名/校验，项目扩展默认不自动加载。
- 审计日志与诊断包必须脱敏；远程上报默认关闭。

### 5.7 界面改动清单

不新增“设置里再塞一堆开关”，而是把关键状态放在用户执行任务时会看的地方。

| 位置 | 新增/调整 | 目的 |
|---|---|---|
| Composer 左侧 | 模式切换：`计划` / `执行`、权限模式徽标（只读/标准/自动/全自动） | 发送前就知道 Agent 能做什么 |
| Composer 下方 | 阶段条：`计划中 / 待批准 / 执行中 / 验证中 / 待审查 / 已完成 / 失败`；检查状态 | 不再只有“忙/空闲” |
| Composer 上方 | 待审批条：工具、路径、风险、`允许一次 / 本会话 / 始终 / 拒绝` | 高风险操作不藏在弹窗里 |
| 顶栏 | 检查点状态（最近快照时间/失败）、预算余量 | 随时知道能否回滚、是否接近上限 |
| 右侧检查器 | 页签改为：`变更` / `文件` / `检查` / `检查点` / `会话` | 验证与恢复进入主工作流 |
| 左侧边栏 | P1 增加任务/子代理视图，与项目分组并列 | 多任务不再只是标签堆叠 |
| 设置 | 新增分组：`安全`（模式/规则/审计）、`验证`（检查命令/门禁）、`扩展`（MCP/技能/包）、`高级`（诊断/开发者模式） | 与现有“通用/内置 Pi/模型服务/关于”并列 |
| 计划面板 | 步骤列表、涉及文件、风险、检查命令、批准/编辑 | 方向对齐后再消耗 token |
| 审批抽屉 | 命令/路径/风险原因/相关 diff 入口/记住选择 | 可审计的确认，不是“确定/取消” |
| 检查点时间线 | 每轮时间、文件数、恢复/查看差异 | 一键回到坏改动之前 |
| 检查面板 | 状态、耗时、输出、`file:line` 跳转、发送给 Agent | 让“完成”可证明 |
| 诊断页 | RPC 日志、turn 时间线、导出诊断包 | 出问题能定位 |

原则：

- 所有危险操作都必须有 **拒绝路径**，不能只有“继续”。
- 所有自动行为都必须有 **可见状态**（快照、检查、重试、fallback）。
- 所有“完成”都必须能追溯到 **检查结果或用户显式确认**。

### 5.8 与现有代码的接入点

| 现有位置 | 改动 |
|---|---|
| `src-tauri/src/pi.rs` `spawn_pi`（`:262`） | `PiStartOptions` 增加 `tools`、`extensions`、`label`；按权限/计划模式拼参数 |
| `src/main.js` `connectPi`（`:3549`） | 传入模式与工具预设；记录启动时的策略版本 |
| `src/main.js` `sendPi`（`:4842`） | 发送 prompt 前 `await checkpoint_create`；失败时阻止发送或降级提示 |
| `src/main.js` `handlePiEvent`（`:5218`） | 增加阶段状态机；`agent_settled` 后触发验证；`tool_execution_start` 记录待审批/中断 |
| `src/main.js` `finishPiTool`（`:4682`） | 写操作后刷新检查点、检查、Git；触发 debounce 验证 |
| `src/main.js` `handlePiUiRequest`（`:5075`） | 新增 `permission` 语义：展示风险、记住选择、写审计 |
| `src/main.js` `persistTabs`（`:1126`） | 迁移到 `state_save`；队列/计划/审批待办一起持久化 |
| `src/index.html` 设置导航（`:422`） | 增加安全/验证/扩展/高级四组；保留现有四组 |
| `src-tauri/src/lib.rs`（`:20`） | 注册 checkpoint/checks/policy/search/git_ops/state/diagnostics 命令 |
| `src-tauri/tauri.conf.json`（`:25`） | 配置 CSP；评估关闭 `withGlobalTauri` |
| `package.json`（`:6`） | 增加 `test`、`lint`、`format`、`check` 脚本；esbuild 生产压缩 |

---

## 6. 实施路线

### Phase 0：地基（约 1 周）

- `policy.rs` + `mina-guard` + 设置“安全”分组 + 审批抽屉。
- `checkpoint.rs` + 发送 prompt 前快照 + 检查点面板。
- 状态持久化 `state.json`（tabs/队列/计划），带迁移。
- CSP、`npm test` 骨架、CI 初版。
- 退出标准：高风险命令必须确认；任意一轮可回滚；运行中退出可恢复队列；CI 绿。

### Phase 1：可信完成（约 2 周）

- `checks.rs` + 检查面板 + 失败跳转 + 发送失败摘要。
- 计划模式（只读计划标签 + 批准执行）。
- 整文件审批 + 文件级回滚；diff 打开/复制。
- Git stage/commit/branch（push 仅确认）。
- 退出标准：每个代码 turn 有“已验证/未验证”状态；计划批准后才能执行；可只提交选中文件。

### Phase 2：上下文与并行（约 2–3 周）

- `⌘P`、`⌘⇧F`、`@` 补全、符号大纲、规则面板。
- MCP/扩展管理页、OAuth 引导、工具暴露控制。
- 子代理 + worktree 隔离（先只读探索，再单写者）。
- 预算上限、fallback、turn 时间线、诊断包。
- 退出标准：10k 文件仓库可快速打开/搜索；子任务互不污染；预算可阻止失控调用。

### Phase 3：体验与分发

- 集成终端、快速编辑器、快捷键自定义、i18n、a11y。
- 自动更新、签名、崩溃上报、发布通道。
- 退出标准：可稳定分发；升级可回滚；崩溃可诊断。

---

## 7. 衡量指标

| 维度 | 指标 | 目标 |
|---|---|---|
| 可控 | 高风险工具调用审批覆盖率 | 100% |
| 可控 | 未审批的高风险执行次数 | 0 |
| 可逆 | 检查点创建成功率 | > 99% |
| 可逆 | 恢复后文件一致性 | 100%（抽样逐字节） |
| 可证 | 有检查配置的 turn 验证率 | > 90% |
| 可证 | “声称完成但检查失败”的比例 | 持续下降，目标 < 5% |
| 效率 | 首 token 延迟 P50 | 不因新增能力明显退化 |
| 效率 | 每任务 token/费用 | 可见、可预算 |
| 稳定 | 崩溃后可恢复的会话比例 | 100% |
| 体验 | 10k 文件 `⌘P` 首次结果 | < 100ms（缓存后） |
| 工程 | 前端纯逻辑测试覆盖 | 核心模块 > 70% |
| 工程 | CI 通过率 | > 95% |

---

## 8. 不做什么

- **不重造 Pi 的模型循环、工具系统和会话格式**：Mina 的竞争力在 harness，不在替代上游。
- **不做完整 IDE**：终端、编辑器、LSP 都按需接入，不追求 VS Code 平替。
- **不用模型判断权限**：权限必须确定性、可审计；模型只能提供风险解释。
- **不把“多开标签”当多 Agent**：没有 worktree/上下文隔离就没有并行价值。
- **不做默认云端同步/遥测**：本地优先；远程能力必须 opt-in。
- **不先做 hunk 级编辑**：整文件审批 + 检查点回滚已能覆盖大部分风险，hunk 级需要自定义工具，放到 P1 后段。
- **不为了“智能”自动批准**：自动批准必须以明确策略和审计为前提。

---

## 9. 结论

Mina 现在最缺的不是更多聊天功能，而是 **让 Agent 可以被信任地放手工作** 的四件基础设施：

1. **审批**：知道它要做什么，并能拒绝。
2. **检查点**：做错了能一键回去。
3. **验证**：完成有证据，不是模型自述。
4. **计划**：先对齐方向，再消耗 token 和文件修改。

这四件事补齐后，搜索、Git 交付、MCP、子代理、终端才有意义；否则只是把更多高权限工具交给一个不可控、不可逆、不可验证的执行体。

---

## 附录 A：现状证据索引

| 主题 | 证据 |
|---|---|
| 启动参数只有 session/approve | `src-tauri/src/pi.rs:262-286` |
| 后端命令集以只读为主 | `src-tauri/src/lib.rs:20-37` |
| Git 只读摘要/diff | `src-tauri/src/workspace.rs:550`、`:676` |
| 文件预览路径约束 | `src-tauri/src/workspace.rs:708-713` |
| 工具卡片只展示 | `src/main.js:4526`、`:4638` |
| 扩展 UI 只有 confirm/select/input/editor | `src/main.js:5075-5108` |
| 事件处理无审批拦截 | `src/main.js:5218-5290` |
| 队列只在内存 | `src/main.js:118`、`:5269` |
| 标签只持久化元数据 | `src/main.js:1126-1150` |
| 设置仅 4 组 | `src/index.html:422-486` |
| CSP 为 null | `src-tauri/tauri.conf.json:25` |
| 无前端测试脚本 | `package.json:6-18` |
| Rust 依赖精简 | `src-tauri/Cargo.toml:20-27` |
| Pi 不自带沙箱/逐次审批 | `src-tauri/resources/pi/docs/security.md` |
| Pi 跳过 plan mode / sub-agents | `src-tauri/resources/pi/README.md:19` |
| Pi 扩展可做权限门/检查点/计划/子代理 | `src-tauri/resources/pi/docs/extensions.md:3341-3387` |

## 附录 B：术语

- **Harness**：代理运行外壳，负责权限、隔离、状态、验证、可观测，不负责模型推理。
- **Checkpoint**：某一轮开始前的工作区快照，用于回滚。
- **Hunk**：diff 中一个连续的变更块。
- **Worktree**：Git 的独立工作树，用于并行任务隔离。
- **MCP**：Model Context Protocol，外部工具/资源协议。
- **Done gate**：未通过验证则不允许标记完成的 UI/流程约束。
