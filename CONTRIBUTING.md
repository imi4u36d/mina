# 贡献指南

mina 把内置 Pi Agent、桌面会话、权限审批、检查点回滚与验证闭环收进一个窗口。
它的价值不在功能数量，而在**把 agent 的文件与命令能力约束在可控制、可恢复、
可验证的边界内**——所以这里最重要的规矩都跟“别绕过这些边界”有关。

## 环境

| 需要 | 版本 |
| --- | --- |
| macOS | 12.0+（Tauri 2 桌面端；需 Xcode Command Line Tools） |
| Node.js | 22（`npm` 随附，与 CI 一致） |
| Rust | stable（`rustup` 安装；需要 `rustfmt` 与 `clippy`） |

首次拉取后：

```bash
npm install
npm run fetch:pi   # 下载当前平台内置 pi 二进制到 src-tauri/resources/pi/
```

## 本地验证（提交前请全过）

```bash
npm test                                                         # 前端纯逻辑单测（node --test）
npm run build:js:prod                                            # esbuild 生产打包
cargo fmt --manifest-path src-tauri/Cargo.toml -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
./scripts/check-version.sh                                       # 清单版本一致
```

`npm run tauri dev` 构建前端并通过零缓存静态服务器打开 Tauri 开发窗口；
`npm run dev:web` 只起前端静态服务；`npm run build:js` 生成未压缩 bundle。

## 架构规矩（评审会直接打回的那种）

1. **权限由确定性策略决定，不交给模型。** 权限模式、规则、敏感路径保护与审计
   在 `src-tauri/src/policy.rs` 与随包的 `mina-guard.ts` 共享；新增工具或命令
   风险规则时两边同步并配用例，不允许在别处写第二套判断。
2. **pi 子进程集中管理。** 内置二进制的解析、RPC 请求关联、事件转发与优雅停止
   只在 `src-tauri/src/pi.rs`；页面和其他模块不直接 spawn `pi`，只走
   `pi_start` / `pi_request` / `pi_write` 等命令。
3. **前端只走 Tauri 桥。** 页面通过 `window.__TAURI__` 的 `invoke` 与事件读写
   状态，不直接访问文件系统、不发任意 HTTP 请求；文件、Git、搜索、检查等操作
   走 Rust 命令。外部命令用参数数组调用，不拼 shell 字符串（见 `git_ops.rs`）。
   界面只加载打包资源，不引入远程脚本或内联脚本。
4. **Rust 核心不依赖界面。** 策略、检查点、检查执行、搜索、Git 等逻辑要能在
   `cargo test` 里无窗口运行；窗口生命周期与事件转发留在 `lib.rs` / `pi.rs`。
5. **写盘、删除与推送必须确认。** 文件工具的路径围栏在 `policy.rs`；删除、敏感
   路径、`git push` 等不可逆动作显式确认。选择性提交不得带入未勾选的文件。
6. **检查点只动影子仓库。** `checkpoint.rs` 在应用数据目录维护独立 Git 仓库；
   禁止用 `git stash` / `reset` / 修改用户 index 的方式做快照。`.env`、`.ssh`、
   密钥等默认排除规则不可弱化。
7. **`.mina/checks.json` 是稳定契约。** 保持 `version` / `checks` / `autoRun` /
   `doneGate` 字段语义；命令按 `timeoutMs` 执行并返回结果、耗时与失败输出。
   自动探测只作为未配置时的降级，不覆盖显式配置。
8. **安全边界不是可选功能。** 只读模式、审批选项（允许一次 / 本会话 / 始终 /
   拒绝）、敏感路径保护、审计日志与 Unix 上的 `0600` 权限不得绕过；审计只追加，
   不静默丢历史。
9. **路径与配置有单一来源。** 应用数据目录、项目目录、pi 资源目录从既有解析
   函数/命令取，不在新模块里硬编码 `~/...`。模型配置只合并用户手动添加的端点，
   不自动导入本机发现的服务。
10. **前端产物由 esbuild 打包。** 修改 `src/*.js`、CSS 与 HTML 源文件，不直接
    编辑被 gitignore 的 `src/main.bundle.js`；`marked` / `dompurify` 从依赖 import
    打包，不走 CDN。

## 代码风格

- **Rust**：`cargo fmt` 与 `cargo clippy --all-targets` 必须干净。错误用 `Result`
  往上传，不在请求路径上 `unwrap()` 运行期输入；用户能看到的失败进日志或界面。
- **JavaScript / CSS**：ESM 模块化；纯逻辑拆成独立模块并导出，便于
  `node --test` 覆盖；`main.js` 负责装配与 Tauri 事件，不在 DOM 回调里堆业务
  规则。沿用现有 CSS 变量与样式 token，不引入第二套色板、圆角或动画曲线。
  渲染 Markdown / 文件名等不可信输入沿用 `marked` + `dompurify` 链路。
- **注释：设计说明写中文，面向外部贡献者的接口文档写英文。** 同文件内不要混。
  注释解释“为什么”，不解释“做了什么”。
- 新增面板沿用现有结构：`src/<name>.js`（可带同名 CSS），在 `index.html` 引 CSS，
  在 `main.js` 装配；涉及后端能力的命令注册在 `lib.rs`，实现在对应 Rust 模块。

## 测试

- 纯逻辑进 Rust 并配单元测试，或进 `tests/*.test.js` 用 `node --test`。
  判据：能在没有窗口、没有 pi 进程、没有 Tauri 的情况下断言的行为，就不该只写在
  DOM 回调里。
- 修 bug 请带一条能复现它的用例，解析、策略、差异、会话扫描类问题尤其如此。
- Rust 测试不启动真实 pi，不读写真实用户目录；用临时目录与假数据。
- 涉及真实二进制、模型端点或网络的流程在 CI 里跳过或使用假响应，不在 CI 拉
  外部服务；`fetch:pi` 只在开发与打包需要时运行。
- 前端至少保证 `npm test` 与 `npm run build:js:prod` 通过；交互回归在
  `npm run tauri dev` 里实际点一遍。

## 提交

Conventional Commits，scope 用模块名：

```
feat(pi): 支持流式引导与跟进队列
fix(policy): 修复敏感路径保护的漏判
docs(contributing): 记录开发规范
```

类型：`feat` / `fix` / `refactor` / `perf` / `test` / `docs` / `chore` / `build`。
常用 scope：`pi` / `policy` / `checkpoint` / `checks` / `search` / `git` /
`mcp` / `rules` / `sessions` / `worktree` / `models` / `security` / `tabs` /
`ui` / `quick-open` / `diff` / `docs` / `ci` / `build`。

一个提交只做一件事。格式化、重命名这类大 diff 单独提交，方便 `git blame --ignore-rev`
跳过。

改动一律走分支 + PR，不直接提交到 `main`。AI 助手与自动化代理的额外约束见
[AGENTS.md](AGENTS.md)。

## 版本

仓库根的 `VERSION` 文件是唯一来源。不要在任何脚本或配置里硬编码版本号——
`scripts/version.sh` 读取它，`scripts/check-version.sh` 校验 `package.json`、
`package-lock.json`、`src-tauri/Cargo.toml` 与 `src-tauri/tauri.conf.json` 与它一致。
发版时 `VERSION` 与 tag 必须一致，CI 会校验。

## 许可

提交即表示同意以 [MIT](LICENSE) 授权。
