# 贡献指南

**简体中文** | [English](CONTRIBUTING.en.md)

MINA 是一个 **Provider-backed 桌面对话 Agent**：模型推理来自由用户配置的模型提供商，
MINA 自身负责提供商连接、对话、身份、声音、生成工具与本地数据。项目基于 Tauri 2 与
Rust，最重要的约束是让协议差异和密钥留在 Rust 核心，不把本地引擎管理或前端直连模型
服务的逻辑带回产品。

## 环境

| 需要 | 版本 |
| --- | --- |
| macOS | 12.0+ |
| Xcode Command Line Tools | 编译视频封装 sidecar 时需要 `swiftc` |
| Node.js | 24（`npm` 随附） |
| Rust | stable（`rustup` 安装；`cargo` 需要在 PATH 里） |

首次拉取后：

```bash
npm install
```

## 本地验证（提交前请全过）

```bash
npm run build                                   # tsc --noEmit + vite build
cd src-tauri && cargo test                      # Rust 单元测试
./scripts/check-version.sh                      # 版本清单一致
make app                                        # 构建 release .app
```

也可以在根目录运行 `make test` 执行前端构建与 Rust 单元测试；`make dev` 打开 Tauri
开发窗口，前端热更新、Rust 增量编译。

## 架构规矩（评审会直接打回的那种）

1. **Rust 核心不依赖界面。** 提供商协议、对话循环、身份、音色、媒体生成、工作区与持久化
   都要能在 `cargo test` 里无窗口运行；窗口、菜单与命令注册留在 `lib.rs` / `commands.rs`。
2. **前端只走 Tauri 桥。** 页面通过 `src/lib/api.ts` 的 `invoke` 与事件读写状态，不直接
   请求外部模型 API，不读取或保存 API Key，也不绕过 store 改共享状态。
3. **提供商差异只留在 `providers.rs`。** OpenAI 兼容与 Anthropic Messages 的鉴权头、
   URL 拼接、请求体、流式事件、工具调用和错误转换由 Rust 统一处理；页面只消费
   `ProviderView`、模型能力与标准化错误，不要在组件里复制协议分支。
4. **模板和预设保持声明式。** 「本机 MIMI」、OpenAI、Anthropic、DeepSeek、OpenRouter、
   Gemini、Ollama、LM Studio、硅基流动与自定义模板在提供商层维护默认协议与 Base URL，
   不要把服务名散落成页面里的 `if`。
5. **密钥不进入界面快照、日志或错误提示。** 前端只能得到 `hasApiKey` 与脱敏
   `apiKeyHint`；保存后不得把明文密钥回传给 webview。草稿留空保持旧密钥，显式清除才删除。
   调试输出与诊断日志必须先脱敏。
6. **生成工具必须走提供商能力。** `generate_images`、`generate_speech`、视频生成和
   形象照都由已配置提供商及其模型能力/全局默认角色解析模型；没有匹配能力时给出清晰的
   配置引导，不要偷偷启动本地引擎或下载模型。
7. **「本机 MIMI」只是外部 HTTP 提供商。** MINA 只按用户配置的 Base URL
   （默认 `http://127.0.0.1:9000/v1`）发请求，不启动、停止或托管 mimi，也不在本机监听
   新端口。
8. **保持纯 Agent 边界。** 不要重新引入本地引擎启停、模型下载/管理、概览、画廊、日志页、
   本机网关、控制接口或 CLI/MCP。仓库中仍存在的旧内部模块不得注册为新的界面、Tauri 命令
   或外部契约；如清理旧代码，保持改动聚焦并补测试。
9. **未知能力降级，不失败。** 提供商返回未知 capability 或模型字段时仍应读取成功；界面
   只关闭对应入口，不让整个设置页或聊天页崩溃。
10. **路径只有一份。** 支持目录、媒体目录、提供商配置、会话和临时附件路径从 `paths.rs`
    及其所属存储模块取得，不在组件里拼绝对路径。
11. **删除必须确认。** 删除提供商、身份、音色、工作区或会话要给出明确确认与影响说明；
    涉及密钥时说明会一并移除。

## 品牌与默认预设

- 产品名统一为 `MINA`，中文名「米娜」；官方角色为「米娜娘」，内置 id 为 `mina-official`。
- 默认主题色是紫罗兰 `#7c3aed`；官方形象资产位于 `docs/assets/mascot/mina-*.jpg`。
- 米娜娘是身份预设中唯一的内置身份，也是初始默认和回退默认，必须内置且不可删除；不要
  附带其他内置示例身份。默认音色同样是初始与回退默认。两者仍支持编辑、复制和恢复默认，
  修改预设时同步更新前后端常量、默认值测试与 [docs/mascot.md](docs/mascot.md)。
- 不要引入旧版 MIMI 的暖橘默认色、闪电发卡或 `mimi-official` 作为 MINA 默认值。
- 米娜娘的系统提示应说明 MINA 是连接已配置模型提供商的对话 Agent，可连接云端或独立运行
  的本机 mimi，但不管理本地引擎；不要把引擎、画廊、概览或日志页描述为产品能力。

## 代码风格

- **Rust**：`cargo fmt` 与 `cargo clippy --all-targets` 必须干净。错误用 `Result` 往上传，
  不在请求路径上 `unwrap()` 运行期输入；用户可见失败写日志前先脱敏。
- **TypeScript / React**：严格 `tsc`；组件从 store 读取快照，只订阅需要的字段。视觉原件
  一律用 `midou-ui` 组件与语义 token（`src/index.css` 只做 Tailwind 入口与 token 桥接），
  不写私有组件、私有样式，不引入第二套色板、圆角或动画曲线。
- **注释：设计说明写中文，面向外部贡献者的接口文档写英文。** 同文件不要混。注释解释
  「为什么」，不解释「做了什么」。
- 新增设置入口放入现有七个分区；新增页面应克制，只为当前 Agent 能力服务。

## 测试

- 纯逻辑进 Rust 并配单元测试。能在没有窗口、没有真实网络和没有 API Key 的情况下断言的
  行为，不应只写在 React 组件里。
- Provider 协议（OpenAI 兼容 / Anthropic）、SSE 解析、工具调用、错误归一化、密钥脱敏、
  默认角色解析、内置身份/音色不可删除、会话标题与工作区归属都应有直接测试。
- 真实提供商或付费 API 的测试使用本地 mock server；不要在 CI 中保存或请求真实密钥。
- 前端至少保证 `npm run build` 通过；交互回归在 `make dev` 里实际点一遍。

## 提交与分支

Conventional Commits，scope 用模块名：

```
feat(providers): 支持 Anthropic Messages 流式响应
fix(chat): 修复停止生成时上游连接未回收
docs(mascot): 更新米娜娘 Agent 定位
```

类型：`feat` / `fix` / `refactor` / `perf` / `test` / `docs` / `chore` / `build`。

一个提交只做一件事。纯格式或机械重命名单独提交，方便 `git blame --ignore-rev` 跳过。
新功能、修复或优化从最新 `origin/main` 新建分支（`feat/<slug>`、`fix/<slug>`、
`chore/<slug>`、`docs/<slug>`），推送后发起 PR；不要直接修改或推送 `main`。

## 版本

`VERSION` 是唯一来源。`scripts/version.sh` 读取它，`scripts/check-version.sh` 校验
`package.json`、`package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/tauri.conf.json`
与仓库中仍参与脚本的遗留清单一致；发版时还需与 tag 一致。遗留 `cli/` 清单的版本同步不
代表 CLI 是支持的产品能力。

## 许可

提交即表示你同意以 [MIT](LICENSE) 许可贡献代码。
