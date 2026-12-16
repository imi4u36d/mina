---
id: mina-engine-packs
type: module-design
status: draft
title: 引擎运行时 pack 构建与发布
parent: mina-architecture
depends-on: [mina-manifest-contract]
---

# 引擎运行时 pack 构建与发布

## 职责

把形态各异的上游产物打成同一种自包含运行时 pack，并把它们汇总成应用消费的发布
索引。应用本身只发脚本与声明，不发引擎二进制。

pack 的统一形状是 `vendor/engines/<engine-id>/<version>/`。入口可以是自带的
CPython，也可以是原生二进制；应用只读入口路径、`manifest.json` 与 adapter 声明，
不解释其余文件——契约见 [manifest 契约](manifest-template.md)。

> 本地引擎 pack 与「设置 → 模型提供商」是两条独立路径。模型提供商由用户在设置里
> 配置 OpenAI 兼容或 Anthropic 端点并保存密钥，不使用本文件描述的引擎 pack。

## 多上游，多打法

差异是本质的，脚本没有强行统一：

| 引擎 | 默认来源 | 需要 | 关键点 |
| --- | --- | --- | --- |
| splash | 源码 tag（`make package`） | Xcode + Metal 4 + Python 3.13 | 默认从源码编译并打包；`--from-tarball` 回退官方发行包 |
| mtplx | 源码 tag `v<version>` | CPython **3.13 / cp313** + Xcode | `setup.py` 编译 `_engine`；随后把 `_paged_ops` 编译进 `cache/`，由清单的 `warmup` 声明 |
| omlx | 源码 tag `v<version>` | CPython **3.11 / cp311** + Xcode + Metal Toolchain | 默认编译 `omlx.custom_kernels.*`；`--from-wheel` 回退上游 cp311 wheel |
| mlx-serve | 官方 `mlx-serve-bin-macos-arm64.tar.gz` | 无 Python | 上游 CI 已用 Zig + MLX 26.2/NAX 从源码构建；只有要改上游构建参数时才本地重编译 |

- **源码优先，按目标 macOS 编译。** `build-*-pack.sh` 默认从上游 tag 解析 commit、
  下载源码并编译；`--min-macos` 显式决定 deployment target（缺省取构建机主版本）。
  `--from-wheel` / `--from-tarball` 是机器没有 Xcode 时的回退。MLX 每个 macOS 世代
  发不同的 wheel，脚本按目标平台重新下载，而不是让 uv 按构建机挑最新。
- **`minMacOS` 必须描述二进制，而不是构建机。** 构建末尾用 `vtool` 检查 `mlx`
  wheel tag、自定义 kernel 和原生扩展的 `minos`；wheel tag 高于 `--min-macos`
  说明下载到了错误平台代次的轮子，直接失败；二进制 `minos` 更高则把声明的
  `minMacOS` 抬到实际值。
- **构建从上游拉源码，应用从发布索引拉 pack。** 上游不发布 MINA 的 `manifest.json`
  布局——omlx 只发 GUI DMG 和 wheel，mtplx 只发 PyPI 包，splash 的发行包需要补
  MINA 的 serve 包装，mlx-serve 只发签名 CLI。把 CPython、依赖和引擎拼成可校验的
  tar.gz 是发布链的工作；应用侧只认这个 pack 和它的 SHA-256。
- **mlx 版本钉死决定缓存指纹。** mtplx 的 `mlx` / `mlx-metal` / `mlx-lm` /
  `nanobind` 必须钉住版本——mlx 版本会改变原生扩展的缓存指纹，浮动的依赖会让
  「构建期编译好、运行期免编译」失效。
- **omlx 的 wheel 回退仍校验上游 sha256。** `--from-wheel` 直接下载 release 资产，
  并对照 GitHub release API 给出的 assets digest 校验；也允许 `--sha256` 手工指定。
- **splash 需要一个自己的启动脚本。** `runtime/flashcat_serve.py` 随 splash pack
  一起装：splash 的 `serve` 只接受 Hub 仓库 ID，而 MINA 的模型在自己的目录里，所以
  脚本用安装器文档化的 `install.local.prepare_local_model` 接口准备文件（全程不联网、
  不解析 ID、不下载），再 exec 运行时自己的 server。它同时拉一个 watchdog：exec
  保住了主进程的 pid，应用退出或崩溃后靠它结束子进程，避免端口一直被占用。

## MIMI 上游 pack 兼容

MINA 继续兼容 MIMI 的 `pack-index.json` schema、归档命名和 `manifest.json`
`schemaVersion: 1` 契约。这样 MINA 可以直接安装已经发布的 MIMI 上游引擎 pack，
无需重新打包或要求用户迁移。

- **默认在线索引沿用 MIMI packs release。** 当前代码默认读取
  `https://github.com/imi4u36d/mimi/releases/download/packs/pack-index.json`；
  本地测试或迁移到独立发布仓库时，用 `MINA_PACK_INDEX_URL` 指向新索引。
- **索引与内置副本合并。** 在线索引不可达或部分主机失败时，应用回退到仓库内置的
  `pack-index.json`；在线结果缓存 6 小时，面板「重新检查」与打开安装面板会强制刷新。
- **发布脚本的仓库可覆盖。** `make release-packs` 的 `PACK_REPO` 默认仍是
  `imi4u36d/mimi`；建立 MINA 自己的 packs release 后，用
  `PACK_REPO=<owner>/<repo>` 覆盖，同时调整默认在线索引来源。不要只改归档地址而
  保留旧索引，否则 SHA-256 与相对 URL 会失配。
- **兼容不等于改名。** `manifest.json` 的 `id`、`arch`、`entrypoint`、模板变量与
  路径语义保持兼容；新增字段必须向后兼容，破坏性修改才提升 `schemaVersion`。

## 发布链

`build-*-pack.sh` → `make-pack-release.sh`（产出 `tar.gz` + `.release.json`）→
`make-pack-index.sh` → `gh release upload packs`。`.github/workflows/pack-refresh.yml`
定时执行同一流程：查上游最新稳定版 → 只构建索引里缺失的版本 → 上传归档与
`.release.json` → 重新发布 `pack-index.json`。它只改 **`packs` release**，不改
`VERSION`、不打应用 tag，所以引擎更新不会触发应用发版。

- **CI 只构建缺失版本。** `plan-pack-builds.py` 先读已发布的索引，再询问每个上游
  `/releases/latest`；只有索引里没有的稳定版才进入 macOS 构建矩阵。Splash 优先用
  官方 tarball 重打包，oMLX/MTPLX 从源码编译，MLX-Serve 用上游签名 CLI。
- **`packs` release 与应用 release 分离。** 它使用固定 tag `packs`、
  `--latest=false`，应用更新器不会把它当成新版本；pack 上传只修改资产，不产生新
  release。`make release-packs` 仍是手动补传/离线发布的入口。
- **`generatedAt` 决定同版本谁生效。** 索引生成器写入 Unix 秒；重新生成会覆盖旧
  索引（例如修 SHA-256 或更换归档地址），没有该字段的旧索引视为最旧。
- **索引里的 `url` 相对索引自身解析。** `make-pack-index.sh` 不带 `--base-url` 时
  写相对文件名；只有显式传入 `--base-url` 才换成发布域前缀。**本机绝对路径一律不
  写入索引。** `http(s)://` 绝对地址是例外，原样保留。
- **归档默认放 `vendor/packs`，不要放 `dist/packs`。** `dist/` 是 Vite 产物目录，
  `npm run build` 会清空它；`make-pack-release.sh` 与 `make-pack-index.sh` 默认使用
  `vendor/packs`（已 gitignore）。
- **索引必须与归档位于同一可达目录，或写绝对地址。** 相对地址要求归档在索引旁边；
  `--base-url` 是归档上 CDN、索引留在别处的例外。GitHub Release `packs` 中索引与
  归档并列，所以相对地址可直接使用。本机自测使用
  `MINA_PACK_INDEX_URL=file://$PWD/vendor/packs/pack-index.json`。
- **pack 不可移动。** 原生扩展会把绝对 rpath 烧进去，安装路径必须含版本号且装完
  不许移动。`fix-pack-rpaths.sh` 负责把指向 pack 内部的 rpath 改写成
  `@loader_path/...` 等价形式并重新签名。
- **清单版本、目录名与引擎自身的 `--version` 三者必须一致**，构建脚本会挡住不一致。
- 校验方式是用产物里的 Python 起服务、请求一次 `/health`，然后用 `lsof` 按端口
  清理进程。

## 边界

- **只通过 [manifest 契约](manifest-template.md) 与应用对话。** 契约改字段才提升
  `schemaVersion`；增加字段必须向后兼容。
- **不下载模型权重。** pack 只含运行时；模型归应用侧的模型页，远端服务归设置里的
  模型提供商。
- **`vendor/engines/` 不入库。** 它是 GB 级构建产物。
- **应用里的构建入口必须调用同一批脚本。** `EnginePackBuilder` 生成的就是这些脚本
  的命令行；两侧各自维护一套命令不可接受。

## 已知限制

- 构建脚本本身不做完整自动化测试；清单解码与版本比对在 Rust 单元测试中有覆盖。
  真实发布前仍需运行对应脚本，并用安装集成测试指向产物做安装、启动和入口验证。
