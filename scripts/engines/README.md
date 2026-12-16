# Engine runtime packs

自包含的本地推理引擎运行时。每个 pack 是 `vendor/engines/<engine-id>/<version>/`，
含 `manifest.json` 和可执行入口。入口可以是自带 CPython（`python/bin/python3`），
也可以是原生二进制；App 读 `manifest.json` 和 adapter 描述决定怎么启动。字段含义见
[manifest-template.md](manifest-template.md)，实测记录见 `vendor/engines/BUILD-REPORT.md`。

## 构建（不下载模型权重）

```bash
scripts/engines/build-mtplx-pack.sh     # -> vendor/engines/mtplx/2.13.3
scripts/engines/build-omlx-pack.sh      # -> vendor/engines/omlx/0.8.5    (~1.2 GB)
scripts/engines/build-splash-pack.sh    # -> vendor/engines/splash/1.7.5
scripts/engines/build-mlx-serve-pack.sh # -> vendor/engines/mlx-serve/26.11.4
# 选项：--version VER | --out DIR | --force | --min-macos VER
#       --from-wheel（omlx）/ --from-tarball（splash）回退预编译产物
```

omlx、mtplx、splash 默认从上游 tag 下载源码，在本机按 `--min-macos` 编译；
`--min-macos` 缺省取构建机主版本（例如 macOS 27.2 → 27.0）。mlx-serve 使用上游
已签名 CLI：它的 release 正是同一套 Zig + MLX 26.2/NAX 源码构建的产物，本地重编译
不会带来更新的代码路径。

四个脚本共用 [lib-pack.sh](lib-pack.sh)：参数解析（`pack_parse_common_args`）、步骤日志与
计时（`pack_step` / `pack_elapsed`）、依赖检查（`pack_require_tools`）、解包（`pack_extract`）、
清单校验（`pack_validate_manifest`）、rpath 修正（`pack_fix_rpaths`）、收尾摘要
（`pack_print_summary` / `pack_next_release_cmd`）都在那里，引擎专属的部分只留常量、
usage 文案、下载校验策略、manifest heredoc 和各自的启动自检。改公共逻辑请改 lib，
不要复制回单个脚本。

**解包永远先 staging 再原子替换**（`pack_stage_then_swap`）：目标目录写在
`$PACK_DIR.new.$$`，全部校验通过才 `mv` 换上去；解包或校验失败只删 staging，**已装好的
旧 pack 逐字节保留**。所以 `--force` 的含义是「允许覆盖已存在的 pack」，不是「先删再装」。
构建中途 Ctrl-C 不会留下半个 pack。

```bash
scripts/engines/lib-pack-selftest.sh    # lib 自身的行为回归（29 个用例，全 stub，不下载任何东西）
```

`lib-pack-selftest.sh` 覆盖：无 `--force` 时拒绝覆盖、解包失败保留旧 pack 且不留
`.new.*` / `.old.*` 残留、`--dry-run` 零写入、参数缺值报错。改 `lib-pack.sh` 后先跑它。

`fix-pack-rpaths.sh <pack 目录>` 是后处理：把 pack 里 Mach-O 的 install name / rpath 指回
包内绝对路径（按 Mach-O magic 判定，不靠文件名后缀），重复运行幂等。自带 Python 的引擎
在取出 CPython 后需要它，否则换机就 `dyld: Library not loaded`。

`fetch-runtime.sh` 只负责把 python-build-standalone 取到 `vendor/` 并打印版本比较结果，
被 Python 引擎的构建脚本调用；它不建 pack。

- Python 引擎脚本用 `uv` 取 python-build-standalone：mtplx 要 **3.13 / cp313**，
  omlx 要 **3.11 / cp311**（由包内二进制轮子的 ABI 决定）。`uv` 不要求本机预装：
  首次运行自动下载独立二进制缓存到 `.tools/uv`（已 gitignore），整条链路只依赖
  macOS 自带工具（curl/tar/shasum）和网络，**不依赖 Homebrew**。
- MTPLX 从上游 tag 的源码安装（`setup.py` 编译 `_engine`），再从同一棵树把
  `_paged_ops` 编译进 `cache/` 并在 manifest 的 `warmup` 里声明，目标机无需编译器。
  mlx/mlx-metal/mlx-lm/nanobind 仍钉死版本——mlx 版本决定原生扩展缓存指纹。
- oMLX 默认从上游 tag 的源码编译 `omlx.custom_kernels.*`，用 `--min-macos` 决定
  Metal/C++ 的 deployment target；MLX 轮子按目标平台重新下载，避免 uv 按构建机
  挑到更高的 `macosx_27_0`。`--from-wheel` 回退上游 cp311 wheel，并校验 release
  API 的 assets digest。
- oMLX pack 会额外安装上游的 `grammar` extra（`xgrammar` + `apache-tvm-ffi`，
  用 oMLX 自带的 torch stub，不装真 torch）。带 `tokenization_*.py` 自定义代码的
  模型即使不走向导语法，也会被 transformers 的自定义代码检查要求这两个包。
- **manifest 的 `minMacOS` 必须与二进制一致。** 构建末尾用 `vtool` 检查 MLX wheel
  tag、自定义 kernel 和原生扩展的 `minos`：wheel tag 高于目标说明 uv 取错了平台
  代次，直接失败；二进制的 `minos` 更高（上游把 `macosx_26_0` 的 wheel 编成
  26.2）则把声明的 `minMacOS` 抬到它们的实际值并打印出来。
- pack **不可移动**：`_paged_ops` 的 rpath 是绝对路径，安装位置必须含版本号。
- MLX-Serve 只使用上游签名 CLI tarball，不接 DMG；上游 release 已用
  Zig + MLX 26.2/NAX 从源码构建，运行时是原生二进制，无 Python。

## 校验（用产物里的 python 起服务，验完杀进程释放端口）

```bash
P=vendor/engines/mtplx/2.13.3; (cd $P && $P/python/bin/python3 -m mtplx.cli serve \
  --model ~/.mtplx/models/Youssofal--Qwen3.5-4B-MTPLX-Optimized-Speed \
  --host 127.0.0.1 --port 8399 --no-auth --model-search-dir ~/.mtplx/models &)
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8399/health   # 200
lsof -nP -iTCP:8399 -sTCP:LISTEN -t | xargs kill   # mtplx 的 argv 是 python3.13，pkill -f 杀不到

P=vendor/engines/omlx/0.8.5; (cd $P && $P/python/bin/python3 -m omlx.cli serve \
  --host 127.0.0.1 --port 8398 --model-dir ~/.omlx/models &)
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8398/health   # 200
lsof -nP -iTCP:8398 -sTCP:LISTEN -t | xargs kill
```

## 更新

改 `DEFAULT_VERSION`（或传 `--version`）→ 重建（新版本默认写到新的 `<version>/` 目录，
旧目录不动，可回滚）→ 跑上面校验 → 释放端口。要覆盖同版本产物时加 `--force`，
失败不会毁掉已装的那份（见上文 staging + 原子替换）。
`vendor/engines/` 是 GB 级构建产物，不要提交进 git（需要入库先确认）。

## 发布引擎运行时

默认只走 GitHub：`.github/workflows/pack-refresh.yml` 每 20 分钟查一次上游最新稳定版，只构建索引里缺失的版本，上传到固定 tag `packs` 的 release，再重新生成 `pack-index.json`。它不改 `VERSION`、不打 tag，所以引擎更新不会触发应用发版。手动补一个版本等价于：

```bash
scripts/engines/build-splash-pack.sh --version 1.7.6
scripts/engines/make-pack-release.sh --engine splash --version 1.7.6
make pack-index        # 汇总仓库内的索引
make release-packs     # 归档 + 索引上传 GitHub `packs`
```

单独跑一次 CI 计划（不构建，只打印缺哪些版本）：`scripts/engines/plan-pack-builds.py`。要强制重建最新版：在 Actions 里手动 dispatch 并勾选 `force`。
