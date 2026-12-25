# Agent.md — 仓库内 AI 编码 Agent 的工作规则

**简体中文**

本文件约束 AI 编码 Agent 在本仓库的**工作方式**：怎么开分支、怎么验证、怎么提交、
怎么发 PR。仓库级规则（架构边界、代码风格、测试范围、版本与品牌）以
[CONTRIBUTING.md](CONTRIBUTING.md) 为准，此处不重复。

## 任务流程

1. **一个任务一个分支。** 从最新 `origin/main` 新建分支
   （`feat/<slug>`、`fix/<slug>`、`docs/<slug>`、`chore/<slug>`）；不直接修改或推送 `main`。
2. **完成任务之后必须提交 PR。** 跑完下面的验证清单 → 提交 → 推送 → `gh pr create`。
   PR 说明写三件事：改了什么、怎么验证的、未验证的项与原因。没有 PR 不算完成。
3. **一个提交只做一件事。** 新功能、修复、机械重命名、纯格式化分开提交。
   Conventional Commits，scope 用模块名（`feat(chat): …`、`fix(providers): …`），说明用中文。
4. **提交范围干净。** 只提交与当前任务相关的改动；不夹带工作区里无关的改动；
   生成物（`dist/`、`src-tauri/target/`、`node_modules/`）不入库。

## 验证清单（提交 PR 前全过）

| 改动范围 | 必须跑 |
| --- | --- |
| 前端（`src/`） | `npm run build`（tsc --noEmit + vite build）；纯逻辑补 `npm run test:web`（node:test 单测） |
| Rust（`src-tauri/`） | `cd src-tauri && cargo test`；只想先确认编译再 `cargo check` |
| UI / 交互 | `make dev` 真窗口点一遍，或 `scripts/screenshots/render.mjs` 渲染后检查输出 |
| 版本清单 | `./scripts/check-version.sh` |
| 完整回归 | `make test` |

- 不带着未验证的改动发 PR；环境跑不了某项检查时，在 PR 说明里写明并给原因。
- 只能在真窗口验证的平台行为（WKWebView 拖放、剪贴板等）：先读依赖源码确认机制，
  把推断依据写进 PR 说明，不假称验证过。

## 代码约定

- **i18n**：用户可见文案走 `src/i18n/`；zh 是源（`locales/zh/`），en 键同步补齐；
  组件里不硬编码文案。
- **注释**：设计说明写中文，对外接口文档写英文，同文件不混；注释解释「为什么」。
- **状态与桥**：页面从 `src/store.ts` 读快照、只订阅需要的字段；后端调用一律走
  `src/lib/api.ts` 的 `invoke`，新 Tauri 命令在 `src-tauri/src/commands.rs` 注册。
- **样式**：视觉原件一律用 `midou-ui` 组件与语义 token（`src/index.css` 只做
  Tailwind 入口与 token 桥接）；不写私有组件、私有样式，不引入第二套色板、
  圆角或动画曲线。
- 不重新引入 CONTRIBUTING 禁止的能力（本地引擎启停、前端直连模型服务、
  引擎概览 / 日志页等）。

## 汇报

任务完成后向用户汇报三部分：改了什么（文件级）、验证了什么（命令与结果）、
没验证什么及原因。不虚构没跑过的输出。
