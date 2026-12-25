# 发布流程

MINA 应用版本的唯一来源是仓库根的 `VERSION`。本文说明从准备版本号到生成发布说明的
流程。仓库不预设公开下载地址；是否创建 GitHub Release 由维护者按实际托管仓库决定。

日常发版主入口：

```bash
./scripts/release.sh <version> --summary "一句总结"
```

## 前置检查

- 发版准备提交只包含 `VERSION`、`CHANGELOG.md` 与版本清单。
- `make test` 全绿（前端类型检查、构建与 Rust 单元测试）。
- `CHANGELOG.md` 的 `[Unreleased]` 段已按约定写好，发布正文直接从它切分。
- 当前产品范围仍是纯 Provider-backed Agent：发布说明不要重新宣传本地引擎管理、模型
  下载、概览、画廊、日志页、本机网关或 CLI；如仓库仍保留遗留脚本/清单，只把它视为
  迁移期间内部代码。
- 文档已同步：`README.md`、`README.en.md`、`docs/mascot.md`、`docs/architecture.md`、
  `docs/model-settings.md`。

## 一条命令发版

`scripts/release.sh <version> --summary "<总结>"` 依次执行：

1. **bump**：`scripts/bump-version.sh` 将 `VERSION`、`package.json`、
   `package-lock.json`、`src-tauri/Cargo.toml`、`src-tauri/Cargo.lock`、
   `src-tauri/tauri.conf.json` 更新为同一版本号。脚本目前还会同步仓库中的遗留
   `cli/Cargo.toml` 与 `cli/Cargo.lock` 以通过版本校验；这不代表 CLI 是 MINA 的交付
   能力。
2. **CHANGELOG 收口**：`[Unreleased]` → `[<version>] - <日期>`，上方保留空的
   `[Unreleased]`。
3. **校验**：`scripts/check-version.sh`。
4. **提交**：`chore(release): <version>`（只含版本清单、锁文件与 CHANGELOG 变更）。
5. **构建与测试**：`npm run build`、`cd src-tauri && cargo fmt --check && cargo clippy
   --all-targets -- -D warnings && cargo test`，随后执行 `npm run tauri build --
   --bundles app,dmg`。未设置 `APPLE_SIGNING_IDENTITY` 时脚本默认使用 `-` 做 ad-hoc
   签名，并在发布前校验 App 签名、版本与 DMG 完整性。
6. **发布**：产物按 `MINA-<version>.dmg` 收进 `.build/release/` 并计算 SHA-256；
   `scripts/release-notes.sh` 生成正文，打 tag `v<version>` 并推送。CI 只在发布 tag
   （严格 `vX.Y.Z` 数字 tag；`v0.0.91-local` 这类本地 tag 不触发）与手动 dispatch 上
   运行；脚本等该 tag 的 CI 全部通过后才 `gh release create` 上传产物，CI 失败则不
   发布，最后推送分支。

选项：

- `--dry-run`：只打印步骤与正文预览，不写文件。
- `--no-push`：创建本地 tag 与说明文件，但不推送、不发布。
- `--skip-build`：跳过构建与测试，只整理已经构建好的产物。

## CHANGELOG 约定

发布正文由 `CHANGELOG.md` 的版本段切分：

- 版本标题下先写一段 **intro**（进入发布正文开头）。
- 正文使用 `###` 主题小节，条目用加粗短语领起：**要点。** 说明。
- 有修复时末尾使用 `### 修复`；脚本会把该小节切到发布正文的 `## 修复` 段，没有则省略。

## 发布说明格式

标题：`MINA <version>：<一句总结>`。`scripts/release-notes.sh` 生成的正文顺序固定：

```
<intro 段落>
## 重点        ← CHANGELOG 版本段除「修复」外的全部 ### 小节
## 修复        ← 「### 修复*」小节内容；没有就省略
## 安装        ← 系统要求、dmg 用法、Gatekeeper 说明
## 校验        ← 产物 SHA-256 表（自动生成）
## 完整变更    ← 与上一个 tag 的 compare 链接（自动生成）
```

## 安装说明

当前发布包面向 Apple Silicon Mac 与 macOS 12.0+。应用使用 ad-hoc 签名、未经过
Apple 公证；首次打开若被 Gatekeeper 拦截，可在 Finder 中右键 `MINA.app` →「打开」，
或前往「系统设置 → 隐私与安全性」选择「仍要打开」。

MINA 不附带推理引擎，也不下载模型。发布说明应提醒用户：在开始对话前配置一个模型提供商；
使用「本机 MIMI」模板时，需要自行运行 mimi 并让它监听配置的地址。

## 文档与截图

- 功能、品牌、提供商模板、默认身份/声音或数据目录变化时，中英文 README、架构与提供商
  指南在同一次发版里同步。
- 发版说明若附带界面截图，只使用当前产品页面（对话、设置及其六个分区）；不要使用
  已移除的概览、画廊、日志、引擎/模型管理等旧截图。
- 示例数据只能使用虚构模型名与脱敏密钥，不得包含真实 API Key 或用户对话。

## 回滚

- **应用**：按实际仓库的发布流程重新构建并发布旧 tag，或在本地安装旧构建。
- **数据**：会话与设置位于 `~/Library/Application Support/MINA`；回滚前备份该目录，
  不要通过回滚删除用户 API Key 或对话历史。
- **默认预设**：米娜娘身份、默认音色、官方主题与主视觉不随旧版回滚脚本删除。
