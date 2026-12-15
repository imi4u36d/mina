# AGENTS.md — mina

本文件面向在本仓库工作的所有 AI 助手与自动化代理（含 worktree 里的代理）。
它只约束本仓库，不改变任何全局配置。

## 铁律：改动只走 PR

**任何代码、配置、文档修改都不得直接提交到 `main`。** 包括本地 `main`：
不允许在 `main` 上 `git commit`，也不允许 `git push origin main`。

流程固定为：分支 → 提交 → 推送 → PR → 等 CI 全绿 → 由维护者合并。

唯一例外：用户在本轮对话中明确要求直接落到 `main`（需要原话，不接受推断）。
调查、阅读、运行检查不产生提交，不受此限。

## 标准流程

```bash
git fetch origin
git switch -c fix/<slug> origin/main      # 分支名见下
# 改代码，按 CONTRIBUTING.md 本地验证
git add -A && git commit -m "fix(scope): 一句话说明"
git push -u origin fix/<slug>
gh pr create --base main --head fix/<slug> --title "fix(scope): 一句话说明" --body-file /tmp/pr.md
gh pr checks --watch                       # 必须全绿
```

- 分支命名沿用现有约定：`fix/<slug>`、`feat/<slug>`、`chore/<slug>`、`docs/<slug>`。
- 提交信息用 Conventional Commits，`scope` 用模块名（`pi` / `policy` /
  `checkpoint` / `checks` / `search` / `git` / `mcp` / `rules` / `sessions` /
  `worktree` / `ui` / `models` / `security` …），一个提交只做一件事。
- PR 正文写三块：**改了什么 / 为什么 / 怎么验证**（贴出实际跑过的命令与结果）。
- 已推送的分支不要 rebase 或 force-push；同步 `main` 用
  `git fetch origin && git merge origin/main`。
- PR 与提交信息用中文（与 `README.md`、`CONTRIBUTING.md` 一致），标识符与
  外部接口文档保持英文。
- 工作区里已有他人未提交的改动时，只暂存并提交自己改的文件，不要把无关改动
  带进提交。

## 合并

- 默认**止步于 PR**。合并由维护者执行；只有用户明确说“合了”才可
  `gh pr merge <n> --merge --delete-branch`。
- 分支保护未开启时也不得使用 `--admin`，不得绕过任何检查。
- CI 红就修代码，不改检查、不加 `continue-on-error`、不缩小测试范围来变绿。

## 与 CI 对齐的检查

`.github/workflows/ci.yml` 的三个 job 是 PR 的准入门槛，本地等价命令：

| job | 本地命令 |
| --- | --- |
| version-consistency | `./scripts/check-version.sh` |
| frontend | `npm ci && npm test && npm run build:js:prod` |
| rust | `cargo fmt --manifest-path src-tauri/Cargo.toml -- --check && cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings && cargo test --manifest-path src-tauri/Cargo.toml` |

只跑与改动相关的项即可，但 PR 里必须给出结果；没跑的要写“未跑”及原因。
前端纯逻辑测试在 `tests/*.test.js`，由 `npm test` 用 `node --test` 执行。

## 禁止

- 在 `main` 上提交或推送；`git push --force` 到任何共享分支。
- `gh pr merge --admin`、跳过 review、自己把自己的 PR 合进 `main`（除非被授权）。
- 为通过 CI 而修改工作流、放宽 lint/测试、删除失败的用例。
- 把密钥、`src-tauri/target/`、`node_modules/`、`src/main.bundle.js` 等产物
  提交进分支。
- 让 pi 子进程绕过 `policy.rs` / `mina-guard.ts`，或把权限决定交给模型。

## 失败与受限环境

无法推送（无凭据、网络、权限）时，把改动留在本地分支并明确报告分支名、提交
列表和未完成的一步；不要把改动“退而求其次”直接提交到 `main`。
