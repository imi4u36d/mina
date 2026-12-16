#!/usr/bin/env bash
#
# Build a self-contained MTPLX runtime pack:
#   <out>/mtplx/<version>/{manifest.json,bin/,python/,cache/}
#
# The pack bundles a python-build-standalone CPython 3.13 (ABI cp313 is required
# by the precompiled `_paged_ops` extension) plus the mtplx wheel and its pinned
# dependencies. The native `_paged_ops` extension is compiled at build time and
# shipped inside the pack's `cache/` directory, so the target machine needs no
# compiler at all.
#
# Usage:
#   scripts/engines/build-mtplx-pack.sh [--version 2.12.2] [--out DIR] [--force] [--dry-run]
#
# Notes:
#   * No model weights are downloaded by this script.
#   * The pack is NOT relocatable: the compiled `_paged_ops` .so carries an
#     absolute rpath into `<pack>/python/lib/python3.13/site-packages/mlx/lib`,
#     so the pack must be installed at the path it is built at (version included).
#   * mlx must stay pinned to 0.32.2: the precompiled cache filename is
#     `_paged_ops-<sha256(libmlx.dylib)[:16]>.cpython-313-darwin.so`.

set -euo pipefail

source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib-pack.sh"

ENGINE_ID="mtplx"
ENGINE_NAME="MTPLX"
DEFAULT_VERSION="2.13.3"
DEFAULT_OUT="$ROOT/vendor/engines"
DEFAULT_PORT=8200
UPSTREAM_REPO="youssofal/MTPLX"
# ABI-critical: `_paged_ops` is built as .cpython-313-darwin.so
PYTHON_SERIES="3.13"
# Pinned on purpose — mlx version determines the native cache fingerprint.
RUNTIME_PACKAGES=(
  "mlx==0.32.2"
  "mlx-metal==0.32.2"
  "mlx-lm==0.31.3"
)
# The native `_engine` is ABI-coupled to the nanobind MLX 0.32.2 was built with.
SOURCE_BUILD_PACKAGES=(
  "${RUNTIME_PACKAGES[@]}"
  "nanobind==2.15.0"
  "cmake>=3.27"
  "setuptools"
  "wheel"
)
# `_paged_ops` is compiled after the source install and needs the newer nanobind.
PAGED_OPS_NANOBIND="nanobind==3.1.0"
HOST_MIN_MACOS="$(sw_vers -productVersion | cut -d. -f1).0"
MIN_MACOS=""
FROM_SOURCE=1

VERSION="$DEFAULT_VERSION"
OUT="$DEFAULT_OUT"
FORCE=0

usage() {
  cat <<'EOF'
Build a self-contained MTPLX runtime pack.

Usage: build-mtplx-pack.sh [options]

  --version VER    mtplx version to bundle (default: 2.13.3)
  --out DIR        output root; pack lands in DIR/mtplx/VER (default: vendor/engines)
  --force          replace an existing pack directory
  --min-macos VER  deployment target for the pack (default: host major version
                   for source builds, 14.0 for --from-wheel)
  --from-wheel     install the upstream PyPI wheel instead of compiling from
                   the GitHub source tree
  --dry-run        print the resolved target and exit without writing anything
  -h, --help       show this help
EOF
}

pack_parse_engine_arg() {
  case "$1" in
    --min-macos)
      [[ $# -ge 2 && -n "$2" ]] || die "--min-macos needs a value"
      MIN_MACOS="$2"; PACK_ARG_SHIFT=2
      ;;
    --from-wheel)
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

if [[ -z "$MIN_MACOS" ]]; then
  if [[ "$FROM_SOURCE" -eq 1 ]]; then
    MIN_MACOS="$HOST_MIN_MACOS"
  else
    MIN_MACOS="14.0"
  fi
fi
[[ "$MIN_MACOS" =~ ^[0-9]+\.[0-9]+$ ]] || die "--min-macos must look like 27.0, got '$MIN_MACOS'"
HOST_MAJOR="$(sw_vers -productVersion | cut -d. -f1)"
[[ "${MIN_MACOS%%.*}" -le "$HOST_MAJOR" ]] || die \
  "cannot target macOS $MIN_MACOS on a macOS $(sw_vers -productVersion) host"

if [[ "$FROM_SOURCE" -eq 1 ]]; then
  pack_require_tools curl tar shasum git make zsh xcrun /usr/bin/python3 /usr/bin/vtool
else
  pack_require_tools curl tar shasum /usr/bin/python3
fi
pack_begin "use --force to replace"

TMP_BASE="${TMPDIR:-/tmp}"
TMP_BASE="${TMP_BASE%/}"   # a trailing slash would double up once Python normalises paths
WORK="$(mktemp -d "${TMP_BASE}/mtplx-pack.XXXXXX")"
pack_cleanup_add "$WORK"

# uv is bootstrapped after the target-path gate: a --dry-run or a refused
# --force must not write .tools/ or touch the network.
UV="$(pack_ensure_uv)"

BUILD_START=$(date +%s)
printf 'Pack target: %s\n' "$PACK_DIR"

pack_stage

# ---------------------------------------------------------------- 1. CPython 3.13
step "Locating uv-managed CPython $PYTHON_SERIES"
T=$(date +%s)
if ! PY_REAL="$("$UV" python find --managed-python --resolve-links "$PYTHON_SERIES" 2>/dev/null)"; then
  printf '    not installed, fetching python-build-standalone %s\n' "$PYTHON_SERIES"
  "$UV" python install "$PYTHON_SERIES"
  PY_REAL="$("$UV" python find --managed-python --resolve-links "$PYTHON_SERIES")"
fi
[[ -n "$PY_REAL" && -x "$PY_REAL" ]] || die "could not resolve a managed CPython $PYTHON_SERIES"
PY_ROOT="$(cd -- "$(dirname -- "$PY_REAL")/.." && pwd -P)"
printf '    base: %s\n' "$PY_ROOT"
elapsed "$T"

step "Copying CPython into the pack"
T=$(date +%s)
cp -a "$PY_ROOT" "$PACK_STAGING/python"
chmod -R u+w "$PACK_STAGING/python"
# The uv marker would block `uv pip install` into the pack interpreter.
rm -f "$PACK_STAGING/python/lib/python${PYTHON_SERIES}/EXTERNALLY-MANAGED"
PY="$PACK_STAGING/python/bin/python3"
[[ -x "$PY" ]] || die "pack interpreter missing: $PY"
printf '    %s\n' "$("$PY" -VV)"
elapsed "$T"

# --------------------------------------------------------------- 2. dependencies
if [[ "$FROM_SOURCE" -eq 1 ]]; then
  step "Resolving ${UPSTREAM_REPO} v${VERSION} to a commit"
  T=$(date +%s)
  SOURCE_TAG="v${VERSION}"
  SOURCE_COMMIT="$(git ls-remote "https://github.com/${UPSTREAM_REPO}.git" \
    "refs/tags/${SOURCE_TAG}^{}" | awk 'NR == 1 { print $1 }')"
  if [[ -z "$SOURCE_COMMIT" ]]; then
    SOURCE_COMMIT="$(git ls-remote "https://github.com/${UPSTREAM_REPO}.git" \
      "refs/tags/${SOURCE_TAG}" | awk 'NR == 1 { print $1 }')"
  fi
  [[ -n "$SOURCE_COMMIT" ]] || die "could not resolve ${UPSTREAM_REPO} ${SOURCE_TAG}"
  printf '    commit: %s\n' "$SOURCE_COMMIT"
  elapsed "$T"

  step "Downloading the source tarball for ${SOURCE_COMMIT:0:12}"
  T=$(date +%s)
  SOURCE_ARCHIVE="$WORK/mtplx-src.tar.gz"
  curl -fL --retry 2 -o "$SOURCE_ARCHIVE" \
    "https://codeload.github.com/${UPSTREAM_REPO}/tar.gz/${SOURCE_COMMIT}"
  printf '    sha256: %s\n' "$(shasum -a 256 "$SOURCE_ARCHIVE" | awk '{print $1}')"
  mkdir -p "$WORK/src"
  tar -xzf "$SOURCE_ARCHIVE" -C "$WORK/src" --strip-components=1
  SRC="$WORK/src"
  [[ -f "$SRC/pyproject.toml" && -f "$SRC/setup.py" ]] || die \
    "source tree is missing pyproject.toml/setup.py"
  elapsed "$T"

  step "Installing pinned runtime packages and native build tools"
  T=$(date +%s)
  "$UV" pip install --python "$PY" --no-progress "${SOURCE_BUILD_PACKAGES[@]}"
  elapsed "$T"

  step "Compiling mtplx $VERSION and its native executor for macOS $MIN_MACOS"
  T=$(date +%s)
  ( cd "$SRC" && \
    MTPLX_REQUIRE_NATIVE=1 \
    MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS" \
    "$UV" pip install --python "$PY" --no-progress --no-build-isolation "$SRC" ) \
    || die "source build failed"
  elapsed "$T"

  # `_engine` is built against nanobind 2.15.0; the _paged_ops cache build below
  # uses MLX's nanobind 3.1.0, exactly like the upstream wheel pipeline.
  step "Installing $PAGED_OPS_NANOBIND for the _paged_ops build"
  T=$(date +%s)
  "$UV" pip install --python "$PY" --no-progress --reinstall "$PAGED_OPS_NANOBIND"
  elapsed "$T"
else
  step "Installing mtplx==$VERSION from PyPI (pinned: ${RUNTIME_PACKAGES[*]})"
  T=$(date +%s)
  "$UV" pip install --python "$PY" --no-progress \
    "mtplx==$VERSION" "${RUNTIME_PACKAGES[@]}" "$PAGED_OPS_NANOBIND"
  elapsed "$T"
fi

step "Import / version self-check"
T=$(date +%s)
VERSION_LINE="$("$PY" -m mtplx.cli --version 2>&1 | tail -n 1)"
printf '    python -m mtplx.cli --version -> %s\n' "$VERSION_LINE"
[[ "$VERSION_LINE" == *"$VERSION"* ]] || die "version mismatch: expected $VERSION in '$VERSION_LINE'"
elapsed "$T"

# ------------------------------------------------- 3. precompile _paged_ops (cache)
step "Precompiling the _paged_ops native extension (build-time only)"
T=$(date +%s)
BUILD_HOME="$WORK/buildhome"
mkdir -p "$BUILD_HOME"
# HOME is redirected so we never touch the user's real ~/.cache/vllm-metal,
# and so the artefact we harvest is definitely produced by this build.
SO_BUILT="$(HOME="$BUILD_HOME" MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS" "$PY" - <<'PYEOF'
from vllm_metal.metal.build import build
print(build())
PYEOF
)"
SO_BUILT="$(printf '%s' "$SO_BUILT" | tail -n 1)"
[[ -f "$SO_BUILT" ]] || die "native extension build failed (no file at '$SO_BUILT')"
SO_NAME="$(basename "$SO_BUILT")"
mkdir -p "$PACK_STAGING/cache"
cp -p "$SO_BUILT" "$PACK_STAGING/cache/$SO_NAME"
printf '    %s (%s bytes)\n' "$SO_NAME" "$(wc -c < "$PACK_STAGING/cache/$SO_NAME" | tr -d ' ')"
FINGERPRINT="$(printf '%s' "$SO_NAME" | sed -n 's/^_paged_ops-\([0-9a-f]\{16\}\)\..*$/\1/p')"
[[ -n "$FINGERPRINT" ]] || die "unexpected native extension name: $SO_NAME"
printf '    mlx libmlx.dylib fingerprint: %s\n' "$FINGERPRINT"
elapsed "$T"

step "Verifying get_ops() loads the packed cache in a clean HOME"
T=$(date +%s)
VERIFY_HOME="$WORK/verifyhome"
mkdir -p "$VERIFY_HOME/.cache/vllm-metal"
cp -p "$PACK_STAGING/cache/$SO_NAME" "$VERIFY_HOME/.cache/vllm-metal/$SO_NAME"
OPS_FILE="$(HOME="$VERIFY_HOME" "$PY" - <<'PYEOF' | tail -n 1
from vllm_metal.metal import get_ops
print(get_ops().__file__)
PYEOF
)"
printf '    get_ops() -> %s\n' "$OPS_FILE"
[[ "$OPS_FILE" == "$VERIFY_HOME"/* ]] || die "get_ops() did not use the packed cache (got '$OPS_FILE')"
[[ "$(basename "$OPS_FILE")" == "$SO_NAME" ]] || die "get_ops() loaded an unexpected artefact: $OPS_FILE"
elapsed "$T"

# MLX has one wheel per macOS generation; the manifest must describe the
# binaries, not the host we happened to build on.
step "Verifying the deployment target"
T=$(date +%s)
"$PY" - "$MIN_MACOS" "$PACK_STAGING" "$WORK/min-macos" <<'PYEOF'
import glob, os, re, subprocess, sys

target = tuple(int(part) for part in sys.argv[1].split("."))
pack = sys.argv[2]
site = subprocess.check_output(
    [sys.executable, "-c", "import site; print(site.getsitepackages()[0])"],
    text=True,
).strip()

def minos(path):
    try:
        out = subprocess.check_output(
            ["/usr/bin/vtool", "-show-build", path],
            text=True, stderr=subprocess.DEVNULL,
        )
    except (OSError, subprocess.CalledProcessError):
        return None
    match = re.search(r"^\s*minos\s+(\d+\.\d+)", out, re.MULTILINE)
    return tuple(int(part) for part in match.group(1).split(".")) if match else None

for path in sorted(glob.glob(os.path.join(site, "mlx-*", "WHEEL"))):
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            if not line.startswith("Tag:"):
                continue
            match = re.search(r"macosx_(\d+)_(\d+)_", line)
            if match and (int(match.group(1)), int(match.group(2))) > target:
                raise SystemExit(
                    f"mlx wheel needs macOS {match.group(1)}.{match.group(2)}, "
                    f"but the pack targets {sys.argv[1]}"
                )

engine = glob.glob(os.path.join(site, "mtplx", "_engine*.so"))
assert engine, "mtplx._engine was not installed"
paths = engine + glob.glob(os.path.join(pack, "cache", "_paged_ops-*.so")) \
    + glob.glob(os.path.join(site, "mlx", "lib", "*.dylib"))
rows, missing, required = [], [], target
for path in paths:
    found = minos(path)
    if found is None:
        missing.append(path)
        continue
    rows.append((os.path.basename(path), found))
    required = max(required, found)
if missing:
    raise SystemExit("no LC_BUILD_VERSION in:\n  " + "\n  ".join(missing))
for name, found in rows:
    print(f"    {name}: macOS {found[0]}.{found[1]}")
# The pinned mlx links a newer SDK than its own wheel tag claims (tag
# macosx_26_0, minos 26.2). The manifest must describe the binaries, so the
# declared target follows them instead of failing the build.
if required > target:
    print(f"    binaries need macOS {required[0]}.{required[1]}; "
          f"declared minMacOS raised from {sys.argv[1]}")
with open(sys.argv[3], "w", encoding="utf-8") as handle:
    handle.write(f"{required[0]}.{required[1]}")
PYEOF
MIN_MACOS="$(cat "$WORK/min-macos")"
elapsed "$T"

# --------------------------------------------------------------- 4. manifest.json
step "Writing manifest.json"
mkdir -p "$PACK_STAGING/bin" "$PACK_STAGING/models"   # bin/ = PATH prefix dir the app may prepend
cat > "$PACK_STAGING/manifest.json" <<EOF
{
  "schemaVersion": 1,
  "id": "$ENGINE_ID",
  "name": "$ENGINE_NAME",
  "version": "$VERSION",
  "kind": "bundled",
  "arch": "arm64",
  "minMacOS": "$MIN_MACOS",
  "entrypoint": "python/bin/python3",
  "workingDirectory": ".",
  "modelsSubdirectory": "models",
  "launchProfiles": {
    "default": {
      "args": [
        "-m", "mtplx.cli", "serve",
        "--model", "{model}",
        "--host", "127.0.0.1",
        "--port", "{port}",
        "--no-auth",
        "--model-search-dir", "{models}"
      ],
      "environment": {
        "PYTHONNOUSERSITE": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUNBUFFERED": "1"
      }
    }
  },
  "health": { "path": "/health", "readyStatus": 200, "loadingStatus": 503 },
  "status": ["/v1/mtplx/snapshot"],
  "models": { "path": "/v1/models" },
  "defaultPort": $DEFAULT_PORT,
  "modelSwitch": "restart",
  "modelArgument": "path",
  "capabilities": ["chat", "streaming", "vision", "reasoning", "singleModel", "mtp"],
  "warmup": {
    "precompiled": ["cache/$SO_NAME"],
    "cacheDir": "{home}/.cache/vllm-metal"
  },
  "license": "Apache-2.0"
}
EOF
"$PY" - "$PACK_STAGING/manifest.json" <<'PYEOF'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    data = json.load(fh)
assert data["id"] == "mtplx" and data["schemaVersion"] == 1
assert data["warmup"]["precompiled"], "warmup.precompiled must not be empty"
print("    manifest.json parsed OK")
PYEOF

# The precompiled _paged_ops inherits the build machine's absolute LC_RPATH,
# which would make an installed copy (Application Support) fail to load mlx.
pack_fix_rpaths

pack_swap
# The staging path is gone after the swap, so re-point the interpreter at the
# published pack before reporting on it.
PY="$PACK_DIR/python/bin/python3"

# --------------------------------------------------------------------- 5. summary
pack_print_summary
printf '    python    : %s\n' "$("$PY" -VV)"
printf '    mtplx     : %s\n' "$VERSION_LINE"
printf '    elapsed   : %ss total\n' "$(( $(date +%s) - BUILD_START ))"
printf '    sha256    :\n'
( cd "$PACK_DIR" && shasum -a 256 manifest.json "cache/$SO_NAME" | sed 's/^/      /' )
printf '\nDone: %s\n' "$PACK_DIR"
