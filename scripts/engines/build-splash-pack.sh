#!/usr/bin/env bash
#
# Build a self-contained Splash runtime pack:
#   <out>/splash/<version>/{manifest.json,flashcat_serve.py,python/,install/,server/,engine/}
#
# 默认从 Splash 源码（GitHub tag）构建：`make package` 会用源码里的 Makefile
# 编译 C++/Metal 引擎，下载它钉死的 python-build-standalone，安装
# install/requirements.txt，并产出与官方发行包同构的 tarball。这样引擎按本机
# SDK 和显式 macOS 目标编译，而不是等上游的预编译产物。`--from-tarball`
# 保留原来的路径：直接校验、解包官方发行包。
#
# 两种路径最后都补上 MINA 的 serve 包装脚本与 manifest.json。
#
# Usage:
#   scripts/engines/build-splash-pack.sh [--version 1.7.5] [--out DIR] [--force]
#                                        [--min-macos 27.0] [--from-tarball]
#                                        [--tarball FILE] [--dry-run]

set -euo pipefail

source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib-pack.sh"

ENGINE_ID="splash"
ENGINE_NAME="Splash"
DEFAULT_VERSION="1.7.5"
DEFAULT_OUT="$ROOT/vendor/engines"
DEFAULT_PORT=8000
UPSTREAM_REPO="incoai/splash"
DEFAULT_MIN_MACOS="26.0"
TARBALL_PLATFORM="arm64-macos26"
HOST_MIN_MACOS="$(sw_vers -productVersion | cut -d. -f1).0"
FROM_SOURCE=1
# MINA 侧的 serve 包装脚本（准备本地模型文件后再 exec 运行时自己的服务器）。
SERVE_WRAPPER="$ROOT/runtime/flashcat_serve.py"

VERSION="$DEFAULT_VERSION"
OUT="$DEFAULT_OUT"
TARBALL=""
MIN_MACOS=""
FORCE=0

usage() {
  cat <<'EOF'
Build a self-contained Splash runtime pack.

Usage: build-splash-pack.sh [options]

  --version VER    splash version to build (default: 1.7.5)
  --out DIR        output root; pack lands in DIR/splash/VER (default: vendor/engines)
  --min-macos VER  minimum macOS the pack declares (default: host major version
                   for source builds, 26.0 for --from-tarball)
  --from-tarball   unpack the official release tarball instead of building
                   from the GitHub source tree
  --tarball FILE   release tarball (only with --from-tarball; default:
                   vendor/splash-VER-arm64-macos26.tar.gz)
  --force          replace an existing pack directory
  --dry-run        print the resolved target and exit without writing anything
  -h, --help       show this help
EOF
}

pack_parse_engine_arg() {
  case "$1" in
    --tarball)
      [[ $# -ge 2 && -n "$2" ]] || die "--tarball needs a value"
      TARBALL="$2"; PACK_ARG_SHIFT=2
      ;;
    --min-macos)
      [[ $# -ge 2 && -n "$2" ]] || die "--min-macos needs a value"
      MIN_MACOS="$2"; PACK_ARG_SHIFT=2
      ;;
    --from-tarball)
      FROM_SOURCE=0; PACK_ARG_SHIFT=1
      ;;
    --from-source)
      FROM_SOURCE=1; PACK_ARG_SHIFT=1
      ;;
    *) return 1 ;;
  esac
  return 0
}

pack_parse_common_args "$@"

[[ -n "$VERSION" ]] || die "--version must not be empty"
if [[ -z "$MIN_MACOS" ]]; then
  if [[ "$FROM_SOURCE" -eq 1 ]]; then
    MIN_MACOS="$HOST_MIN_MACOS"
  else
    MIN_MACOS="$DEFAULT_MIN_MACOS"
  fi
fi
[[ "$MIN_MACOS" =~ ^[0-9]+\.[0-9]+$ ]] || die "--min-macos must look like 27.0, got '$MIN_MACOS'"
HOST_MAJOR="$(sw_vers -productVersion | cut -d. -f1)"
# A source build can only target the SDK the host has. Repacking an official
# tarball does not compile anything, so a macOS 26 CI runner may repack a
# tarball whose binaries declare macOS 27.
if [[ "$FROM_SOURCE" -eq 1 ]]; then
  [[ "${MIN_MACOS%%.*}" -le "$HOST_MAJOR" ]] || die \
    "cannot target macOS $MIN_MACOS on a macOS $(sw_vers -productVersion) host"
fi
if [[ "$FROM_SOURCE" -eq 0 && -z "$TARBALL" ]]; then
  TARBALL="$ROOT/vendor/splash-$VERSION-$TARBALL_PLATFORM.tar.gz"
fi

if [[ "$FROM_SOURCE" -eq 1 ]]; then
  pack_require_tools curl tar shasum find git make xcrun xcodebuild /usr/bin/python3 /usr/bin/vtool
else
  pack_require_tools tar shasum find
fi
# --dry-run 在 pack_begin 里就结束了，所以 tarball 的检查不能放在它前面：
# 只想看构建计划的人不该被要求先备好那个 ~1GB 的归档。
pack_begin "pass --force to replace it"
pack_stage

if [[ "$FROM_SOURCE" -eq 1 ]]; then
  TMP_BASE="${TMPDIR:-/tmp}"
  TMP_BASE="${TMP_BASE%/}"
  WORK="$(mktemp -d "${TMP_BASE}/splash-pack.XXXXXX")"
  pack_cleanup_add "$WORK"

  step "Resolving ${UPSTREAM_REPO} ${VERSION} to a commit"
  T=$(date +%s)
  SOURCE_COMMIT="$(git ls-remote "https://github.com/${UPSTREAM_REPO}.git" \
    "refs/tags/${VERSION}^{}" | awk 'NR == 1 { print $1 }')"
  if [[ -z "$SOURCE_COMMIT" ]]; then
    SOURCE_COMMIT="$(git ls-remote "https://github.com/${UPSTREAM_REPO}.git" \
      "refs/tags/${VERSION}" | awk 'NR == 1 { print $1 }')"
  fi
  [[ -n "$SOURCE_COMMIT" ]] || die "could not resolve ${UPSTREAM_REPO} ${VERSION}"
  printf '    commit: %s\n' "$SOURCE_COMMIT"
  elapsed "$T"

  step "Downloading the source tarball for ${SOURCE_COMMIT:0:12}"
  T=$(date +%s)
  SOURCE_ARCHIVE="$WORK/splash-src.tar.gz"
  curl -fL --retry 2 -o "$SOURCE_ARCHIVE" \
    "https://codeload.github.com/${UPSTREAM_REPO}/tar.gz/${SOURCE_COMMIT}"
  printf '    sha256: %s\n' "$(shasum -a 256 "$SOURCE_ARCHIVE" | awk '{print $1}')"
  mkdir -p "$WORK/src"
  tar -xzf "$SOURCE_ARCHIVE" -C "$WORK/src" --strip-components=1
  SRC="$WORK/src"
  [[ -f "$SRC/Makefile" && -f "$SRC/dev/tools/package.py" ]] || die \
    "source tree is missing Makefile/dev/tools/package.py"
  elapsed "$T"

  step "Preparing the source build environment"
  T=$(date +%s)
  UV="$(pack_ensure_uv)"
  if ! PY313="$("$UV" python find --managed-python --resolve-links 3.13 2>/dev/null)"; then
    "$UV" python install 3.13
    PY313="$("$UV" python find --managed-python --resolve-links 3.13)"
  fi
  [[ -n "$PY313" && -x "$PY313" ]] || die "could not resolve a Python 3.13"
  mkdir -p "$WORK/bin"
  ln -sf "$PY313" "$WORK/bin/python3"
  ln -sf "$PY313" "$WORK/bin/python3.13"
  if ! xcrun -sdk macosx metal --version >/dev/null 2>&1; then
    METAL_ID="$(xcodebuild -showComponent MetalToolchain -json 2>/dev/null \
      | /usr/bin/python3 -c 'import json, sys; print(json.load(sys.stdin).get("toolchainIdentifier", ""))' \
      2>/dev/null || true)"
    [[ -n "$METAL_ID" ]] || die \
      "Metal Toolchain is installed but unusable; run: xcodebuild -downloadComponent MetalToolchain"
    export TOOLCHAINS="$METAL_ID"
    xcrun -sdk macosx metal --version >/dev/null 2>&1 || die \
      "xcrun still cannot run the Metal compiler with TOOLCHAINS=$METAL_ID"
    printf '    TOOLCHAINS=%s\n' "$METAL_ID"
  fi
  printf '    python3.13: %s\n' "$PY313"
  elapsed "$T"

  step "Compiling Splash $VERSION for macOS $MIN_MACOS"
  T=$(date +%s)
  ( cd "$SRC" && \
    PATH="$WORK/bin:$PATH" \
    make package RELEASE_VERSION="$VERSION" MACOS_MIN_VERSION="$MIN_MACOS" ) \
    || die "source build failed"
  TARBALL_PLATFORM="arm64-macos${MIN_MACOS%%.*}"
  TARBALL="$(ls "$SRC"/dist/splash-"$VERSION"-"$TARBALL_PLATFORM".tar.gz 2>/dev/null | head -n 1)"
  [[ -n "$TARBALL" && -f "$TARBALL" ]] || die "source build produced no splash archive"
  printf '    %s\n' "$TARBALL"
  elapsed "$T"
fi

# ------------------------------------------------------------------ 前置检查
step "Checking inputs"
[[ -f "$TARBALL" ]] || die "release tarball not found: $TARBALL
       download it into vendor/ or pass --tarball FILE"
[[ -f "$SERVE_WRAPPER" ]] || die "serve wrapper missing: $SERVE_WRAPPER"
printf '    tarball : %s (%s)\n' "$TARBALL" "$(du -sh "$TARBALL" | awk '{print $1}')"
printf '    wrapper : %s\n' "$SERVE_WRAPPER"

# --------------------------------------------------------- 1. sha256 校验
# 必须在动任何已装内容之前：校验失败说明 tarball 本身坏了，此时绝不能先把
# 一份好的旧包摸掉（旧包要等到解包与自检全部通过后才会被替换）。
step "Verifying tarball checksum"
T=$(date +%s)
# 侧挂文件可能就放在 tarball 旁边，也可能在 vendor/ 下按发行名命名。
SIDECAR=""
for candidate in "$TARBALL.sha256" "$ROOT/vendor/splash-$VERSION-$TARBALL_PLATFORM.tar.gz.sha256"; do
  if [[ -f "$candidate" ]]; then SIDECAR="$candidate"; break; fi
done

if [[ -n "$SIDECAR" ]]; then
  # 有的侧挂文件只写了裸哈希（没有文件名），shasum -c 读不了这种格式，
  # 所以先归一化成 "<hash>  <basename>" 再交给 shasum 校验。
  EXPECTED="$(awk 'NF { print $1; exit }' "$SIDECAR")"
  [[ "$EXPECTED" =~ ^[0-9a-fA-F]{64}$ ]] || die "malformed checksum file: $SIDECAR (expected a sha256 hex digest)"
  CHECK_FILE="$(mktemp "${TMPDIR:-/tmp}/splash-sha.XXXXXX")"
  pack_cleanup_add "$CHECK_FILE"
  printf '%s  %s\n' "$EXPECTED" "$(basename "$TARBALL")" > "$CHECK_FILE"
  if ! ( cd -- "$(dirname -- "$TARBALL")" && shasum -a 256 -c "$CHECK_FILE" ); then
    rm -f "$CHECK_FILE"
    die "sha256 mismatch for $TARBALL (see $SIDECAR) — refusing to unpack a corrupted tarball"
  fi
  rm -f "$CHECK_FILE"
  printf '    ok: %s\n' "$EXPECTED"
else
  printf '    warning: no .sha256 sidecar next to %s, skipping checksum verification\n' "$(basename "$TARBALL")"
fi
elapsed "$T"

BUILD_START=$(date +%s)
printf 'Pack target: %s\n' "$PACK_DIR"

# ------------------------------------------------------------- 2. 解包
step "Extracting release tarball"
T=$(date +%s)
pack_extract "$TARBALL" "$PACK_STAGING" strip
printf '    %s extracted\n' "$(du -sh "$PACK_STAGING" | awk '{print $1}')"
elapsed "$T"

step "Copying MINA serve wrapper into the pack root"
cp -a "$SERVE_WRAPPER" "$PACK_STAGING/flashcat_serve.py"
# 打印用户最终会看到的路径，而不是 staging 名（staging 在 pack_swap 后就不存在了）。
printf '    %s\n' "$PACK_DIR/flashcat_serve.py"

# ---------------------------------------------------------- 4. manifest.json
step "Writing manifest.json"
# 1.6.0 起 Splash 服务端在请求带 tools 时会把调用解析成 OpenAI tool_calls
# （1.6 Qwen/GLM，1.7.2 起还有 Inkling）；更早的版本没有这条路径，不能声明。
version_at_least() {
  awk -v have="$1" -v need="$2" 'BEGIN {
    n = split(have, a, "."); m = split(need, b, ".")
    for (i = 1; i <= 3; i++) {
      x = (i <= n ? a[i] : 0) + 0
      y = (i <= m ? b[i] : 0) + 0
      if (x > y) exit 0
      if (x < y) exit 1
    }
    exit 0
  }'
}
CAPABILITIES='"chat", "streaming", "vision", "reasoning", "singleModel", "draft"'
if version_at_least "$VERSION" "1.6.0"; then
  CAPABILITIES="$CAPABILITIES, \"tool-use\""
fi
cat > "$PACK_STAGING/manifest.json" <<EOF
{
  "schemaVersion": 1,
  "id": "$ENGINE_ID",
  "name": "$ENGINE_NAME",
  "version": "$VERSION",
  "kind": "download",
  "arch": "arm64",
  "minMacOS": "$MIN_MACOS",
  "entrypoint": "python/bin/python3",
  "workingDirectory": "{root}",
  "modelsSubdirectory": "models",
  "launchProfiles": {
    "hub": {
      "args": ["-u", "install/launcher.py", "serve", "--model", "{model}", "--port", "{port}"],
      "environment": {
        "PYTHONNOUSERSITE": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUNBUFFERED": "1"
      }
    },
    "local": {
      "args": ["-u", "flashcat_serve.py", "--runtime", "{root}", "--models-dir", "{models}", "--model", "{model}", "--port", "{port}"],
      "environment": {
        "PYTHONNOUSERSITE": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUNBUFFERED": "1"
      }
    }
  },
  "health": { "path": "/ready", "readyStatus": 200 },
  "status": ["/status"],
  "models": { "path": "/v1/models" },
  "defaultPort": $DEFAULT_PORT,
  "modelSwitch": "restart",
  "modelArgument": "id",
  "capabilities": [$CAPABILITIES],
  "license": "Proprietary"
}
EOF
"$PACK_STAGING/python/bin/python3" -B - "$PACK_STAGING/manifest.json" <<'PYEOF'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    data = json.load(fh)
assert data["schemaVersion"] == 1 and data["id"] == "splash"
for profile in ("hub", "local"):
    assert profile in data["launchProfiles"], f"missing launch profile: {profile}"
    assert data["launchProfiles"][profile]["environment"], f"missing environment: {profile}"
print("    manifest.json parsed OK")
PYEOF

# --------------------------------------------------------------- 5. 自检
step "Layout self-check"
for required in manifest.json flashcat_serve.py python/bin/python3 install/launcher.py \
                release.json server engine LICENSE; do
  [[ -e "$PACK_STAGING/$required" ]] || die "pack is incomplete: missing $required"
done
# 自检用的 python 调用会往包里写 __pycache__，所以一律带 -B 并关掉字节码写入。
export PYTHONDONTWRITEBYTECODE=1
PACK_PY="$PACK_STAGING/python/bin/python3"

[[ -x "$PACK_PY" ]] || die "pack interpreter is not executable: python/bin/python3"
printf '    %s\n' "$("$PACK_PY" -B -VV 2>&1 | head -n 1)"

# 只做语法检查，不启动服务器：确认 wrapper 能被这个解释器解析。
"$PACK_PY" -B - "$PACK_STAGING/flashcat_serve.py" <<'PYEOF'
import ast, sys
path = sys.argv[1]
with open(path, "rb") as fh:
    source = fh.read()
ast.parse(source, filename=path)
print("    flashcat_serve.py compiles (ast.parse OK)")
PYEOF

# ------------------------------------------------------------- 6. 收尾清理
# 放在最后：解包后的原始内容和上面所有自检都可能留下字节码，交付前扫干净。
step "Removing __pycache__ and .DS_Store from the pack"
CACHE_COUNT="$(find "$PACK_STAGING" -type d -name '__pycache__' | wc -l | tr -d ' ')"
DS_COUNT="$(find "$PACK_STAGING" -name '.DS_Store' | wc -l | tr -d ' ')"
find "$PACK_STAGING" -type d -name '__pycache__' -prune -exec rm -rf {} +
find "$PACK_STAGING" -name '.DS_Store' -delete
printf '    removed %s __pycache__ dirs, %s .DS_Store files\n' "$CACHE_COUNT" "$DS_COUNT"

pack_swap

# ------------------------------------------------------------------ 7. 汇总
pack_print_summary
printf '    splash    : %s\n' "$VERSION"
printf '    minMacOS  : %s\n' "$MIN_MACOS"
printf '    elapsed   : %ss total\n' "$(( $(date +%s) - BUILD_START ))"

printf '\nDone: %s\n' "$PACK_DIR"
cat <<EOF

Next steps:
  1) 打包分发（生成 tarball + .sha256 + release.json 条目）:
       scripts/engines/make-pack-release.sh --engine splash --version $VERSION
     release.json 里的 url 是归档自己的文件名，相对索引解析；把归档放进哪一层，索引就在那一层读它。
     仅当归档不跟索引同目录（比如上 CDN）时，在汇总索引时给前缀:
       scripts/engines/make-pack-index.sh --base-url https://<your-host>/packs
  2) 本地安装测试: 把 $OUT/$ENGINE_ID/$VERSION 拷到应用的引擎目录，
     或直接用 make-pack-release.sh 产出的归档走 in-app installer。
EOF
