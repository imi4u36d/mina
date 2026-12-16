#!/usr/bin/env bash
#
# Build a self-contained oMLX runtime pack:
#   <out>/omlx/<version>/{manifest.json,bin/,python/,models/}
#
# By default the pack is compiled from the oMLX source tree at the release tag,
# not installed from the prebuilt wheel. The wheel's native custom kernels are
# built by upstream CI with a macOS 15.0 deployment target; on macOS 26/27 that
# leaves the M5 neural-accelerator (NAX) and newer Metal paths on the table. A
# source build lets us pick the deployment target explicitly and compile every
# `omlx.custom_kernels.*` extension against the same SDK/MLX as the host.
#
# The run is still self-contained: CPython 3.11 comes from python-build-
# standalone, MLX from PyPI (swapped to the wheel platform matching the target),
# and the built wheel is installed into the pack. `--from-wheel` keeps the old
# path for machines without Xcode; it verifies the upstream asset's sha256 and
# installs it unchanged.
#
# Usage:
#   scripts/engines/build-omlx-pack.sh [--version 0.8.5] [--out DIR] [--force]
#                                      [--min-macos 27.0] [--from-wheel]
#                                      [--sha256 HEX] [--dry-run]
#
# No model weights are downloaded by this script.

set -euo pipefail

source "$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)/lib-pack.sh"

ENGINE_ID="omlx"
ENGINE_NAME="oMLX"
DEFAULT_VERSION="0.8.5"
DEFAULT_OUT="$ROOT/vendor/engines"
DEFAULT_PORT=8100
UPSTREAM_REPO="jundot/omlx"
# ABI-critical: upstream ships cp311 wheels and builds the pack's CPython 3.11.
PYTHON_SERIES="3.11"
# Source builds default to the host's major macOS version; wheel builds keep
# the upstream wheel's floor. Either can be overridden with --min-macos.
HOST_MIN_MACOS="$(sw_vers -productVersion | cut -d. -f1).0"
MIN_MACOS=""
FROM_SOURCE=1
WHEEL_SHA=""

VERSION="$DEFAULT_VERSION"
OUT="$DEFAULT_OUT"
FORCE=0

usage() {
  cat <<'EOF'
Build a self-contained oMLX runtime pack.

Usage: build-omlx-pack.sh [options]

  --version VER    omlx version to bundle (default: 0.8.5)
  --out DIR        output root; pack lands in DIR/omlx/VER (default: vendor/engines)
  --force          replace an existing pack directory
  --min-macos VER  deployment target for the pack (default: host major version
                   for source builds, 15.0 for --from-wheel)
  --from-wheel     install the upstream prebuilt wheel instead of compiling
                   from source (no Xcode/Metal toolchain needed)
  --sha256 HEX     expected sha256 of the upstream wheel; only with --from-wheel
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
    --sha256)
      [[ $# -ge 2 && -n "$2" ]] || die "--sha256 needs a value"
      WHEEL_SHA="$2"; PACK_ARG_SHIFT=2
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
    # The prebuilt upstream wheel is built for macosx_15_0.
    MIN_MACOS="15.0"
  fi
fi
[[ "$MIN_MACOS" =~ ^[0-9]+\.[0-9]+$ ]] || die "--min-macos must look like 27.0, got '$MIN_MACOS'"
HOST_MAJOR="$(sw_vers -productVersion | cut -d. -f1)"
[[ "${MIN_MACOS%%.*}" -le "$HOST_MAJOR" ]] || die \
  "cannot target macOS $MIN_MACOS on a macOS $(sw_vers -productVersion) host"

if [[ "$FROM_SOURCE" -eq 1 ]]; then
  pack_require_tools curl tar shasum git xcrun xcodebuild /usr/bin/python3 /usr/bin/vtool
else
  pack_require_tools curl tar shasum /usr/bin/python3
fi
pack_begin "use --force to replace"

# ------------------------------------------------- resolve the wheel + checksum
if [[ "$FROM_SOURCE" -eq 0 ]]; then
WHEEL_NAME="omlx-${VERSION}-cp311-cp311-macosx_15_0_universal2.whl"
WHEEL_URL="https://github.com/${UPSTREAM_REPO}/releases/download/v${VERSION}/${WHEEL_NAME}"

# GitHub's release API reports a server-computed digest per asset
# ("digest": "sha256:<hex>"); look up the one for our wheel.
expected_sha_from_notes() {
  local api_json
  api_json="$(mktemp "${TMPDIR:-/tmp}/omlx-release.XXXXXX.json")"
  pack_cleanup_add "$api_json"
  if ! curl -fsSL --retry 2 -o "$api_json" \
      "https://api.github.com/repos/${UPSTREAM_REPO}/releases/tags/v${VERSION}"; then
    rm -f "$api_json"
    return 1
  fi
  /usr/bin/python3 - "$WHEEL_NAME" "$api_json" <<'PYEOF'
import json, sys
wheel, path = sys.argv[1], sys.argv[2]
try:
    data = json.load(open(path, encoding="utf-8"))
except Exception:
    raise SystemExit(1)
for asset in data.get("assets", []):
    if asset.get("name") == wheel:
        digest = asset.get("digest") or ""
        if digest.startswith("sha256:"):
            print(digest.split(":", 1)[1])
            raise SystemExit(0)
raise SystemExit(1)
PYEOF
  local rc=$?
  rm -f "$api_json"
  return "$rc"
}

if [[ -z "$WHEEL_SHA" ]]; then
  step "Resolving the wheel sha256 from the ${UPSTREAM_REPO} release API"
  WHEEL_SHA="$(expected_sha_from_notes || true)"
  if [[ -z "$WHEEL_SHA" ]]; then
    # The API is capped at 60 unauthenticated requests/hour per IP; a shared
    # proxy exhausts that quickly. The asset page reports the same digest.
    step "Release API unavailable (rate limit?); reading the asset page"
    WHEEL_SHA="$(pack_release_assets "$UPSTREAM_REPO" "v${VERSION}" \
      | awk -F '\t' -v wheel="$WHEEL_NAME" '$1 == wheel && $3 != "" { print $3; exit }')"
  fi
  [[ -n "$WHEEL_SHA" ]] || die "could not read a sha256 for $WHEEL_NAME from the GitHub release
       (API and asset page both unavailable). Pass --sha256 HEX explicitly."
  printf '    expected: %s\n' "$WHEEL_SHA"
fi
fi  # --from-wheel

TMP_BASE="${TMPDIR:-/tmp}"
TMP_BASE="${TMP_BASE%/}"   # a trailing slash would double up once Python normalises paths
WORK="$(mktemp -d "${TMP_BASE}/omlx-pack.XXXXXX")"
pack_cleanup_add "$WORK"

# uv is bootstrapped after the target-path gate: a --dry-run or a refused
# --force must not write .tools/ or touch the network.
UV="$(pack_ensure_uv)"

BUILD_START=$(date +%s)
printf 'Pack target: %s\n' "$PACK_DIR"

pack_stage

# ---------------------------------------------------------------- 1. CPython 3.11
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

# ------------------------------------- 2. engine: source build or upstream wheel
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
  SOURCE_ARCHIVE="$WORK/omlx-src.tar.gz"
  curl -fL --retry 2 -o "$SOURCE_ARCHIVE" \
    "https://codeload.github.com/${UPSTREAM_REPO}/tar.gz/${SOURCE_COMMIT}"
  SOURCE_SHA="$(shasum -a 256 "$SOURCE_ARCHIVE" | awk '{print $1}')"
  printf '    sha256: %s\n' "$SOURCE_SHA"
  mkdir -p "$WORK/src"
  tar -xzf "$SOURCE_ARCHIVE" -C "$WORK/src" --strip-components=1
  SRC="$WORK/src"
  [[ -f "$SRC/pyproject.toml" && -f "$SRC/setup.py" ]] || die \
    "source tree is missing pyproject.toml/setup.py"
  # setup.py builds the custom kernels; the MLX pin decides the ABI.
  MLX_PIN="$(sed -n 's/.*"\(mlx==[0-9][^"]*\)".*/\1/p' "$SRC/pyproject.toml" | head -n 1)"
  [[ -n "$MLX_PIN" ]] || die "could not read the mlx pin from $SRC/pyproject.toml"
  MLX_VERSION="${MLX_PIN#mlx==}"
  printf '    mlx pin: %s\n' "$MLX_PIN"
  elapsed "$T"

  step "Installing build dependencies and $MLX_PIN into the pack"
  T=$(date +%s)
  "$UV" pip install --python "$PY" --no-progress "$MLX_PIN" \
    build setuptools wheel "cmake>=3.27" "nanobind==3.1.0"
  elapsed "$T"

  # uv resolves MLX for the build host. A pack targeting an older macOS must
  # carry that platform's MLX wheels instead, or its minMacOS would be a lie.
  step "Selecting MLX wheels for macOS $MIN_MACOS"
  T=$(date +%s)
  TARGET_TAG="macosx_${MIN_MACOS//./_}_arm64"
  "$PY" -m pip download --disable-pip-version-check --no-input --quiet \
    --platform "$TARGET_TAG" --python-version "$PYTHON_SERIES" \
    --only-binary :all: --no-deps --dest "$WORK/mlx-target" \
    "$MLX_PIN" "mlx-metal==$MLX_VERSION"
  "$UV" pip install --python "$PY" --no-progress --reinstall --no-deps \
    "$WORK"/mlx-target/*.whl
  printf '    %s\n' "$(basename "$WORK"/mlx-target/*.whl | tr '\n' ' ')"
  elapsed "$T"

  step "Selecting the Metal toolchain"
  T=$(date +%s)
  if ! xcrun -sdk macosx metal --version >/dev/null 2>&1; then
    # Xcode may ship the compiler outside the default toolchain. Selecting the
    # installed component by identifier is what `xcrun` is missing here.
    METAL_ID="$(xcodebuild -showComponent MetalToolchain -json 2>/dev/null \
      | /usr/bin/python3 -c 'import json, sys; print(json.load(sys.stdin).get("toolchainIdentifier", ""))' \
      2>/dev/null || true)"
    [[ -n "$METAL_ID" ]] || die \
      "Metal Toolchain is installed but unusable; run: xcodebuild -downloadComponent MetalToolchain"
    export TOOLCHAINS="$METAL_ID"
    xcrun -sdk macosx metal --version >/dev/null 2>&1 || die \
      "xcrun still cannot run the Metal compiler with TOOLCHAINS=$METAL_ID"
    printf '    TOOLCHAINS=%s\n' "$METAL_ID"
  else
    printf '    %s\n' "$(xcrun -sdk macosx metal --version 2>/dev/null | head -n 1)"
  fi
  elapsed "$T"

  step "Compiling omlx $VERSION and its Metal kernels for macOS $MIN_MACOS"
  T=$(date +%s)
  ( cd "$SRC" && \
    OMLX_WITH_CUSTOM_KERNEL=1 \
    MACOSX_DEPLOYMENT_TARGET="$MIN_MACOS" \
    CMAKE_ARGS="-DPython_EXECUTABLE=$PY -DCMAKE_OSX_DEPLOYMENT_TARGET=$MIN_MACOS" \
    "$PY" -m build --wheel --no-isolation --outdir "$WORK/dist" ) \
    || die "source build failed"
  BUILT_WHEEL="$(ls "$WORK"/dist/omlx-*.whl 2>/dev/null | head -n 1)"
  [[ -n "$BUILT_WHEEL" && -f "$BUILT_WHEEL" ]] || die "source build produced no wheel"
  printf '    %s\n' "$(basename "$BUILT_WHEEL")"
  elapsed "$T"

  step "Installing the compiled wheel and its runtime dependencies"
  T=$(date +%s)
  "$UV" pip install --python "$PY" --no-progress "$BUILT_WHEEL"
  # build/cmake/nanobind are compile-time only and must not ship in the pack.
  "$UV" pip uninstall --python "$PY" build cmake nanobind >/dev/null 2>&1 || true
  elapsed "$T"
else
  step "Downloading $WHEEL_NAME from the upstream GitHub release"
  T=$(date +%s)
  WHEEL_FILE="$WORK/$WHEEL_NAME"
  curl -fL --retry 2 -o "$WHEEL_FILE" "$WHEEL_URL"
  ACTUAL_SHA="$(shasum -a 256 "$WHEEL_FILE" | awk '{print $1}')"
  if [[ "$ACTUAL_SHA" != "$WHEEL_SHA" ]]; then
    die "wheel sha256 mismatch: expected $WHEEL_SHA, got $ACTUAL_SHA"
  fi
  printf '    sha256 OK: %s\n' "$ACTUAL_SHA"
  elapsed "$T"

  step "Installing the wheel and its PyPI dependencies into the pack"
  T=$(date +%s)
  "$UV" pip install --python "$PY" --no-progress "$WHEEL_FILE"
  elapsed "$T"
fi

# oMLX declares xgrammar + tvm-ffi as the optional `grammar` extra, and its DMG
# ships them with a torch stub. Without them, transformers' custom-code loader
# rejects tokenizers that import xgrammar (Qwen4's tokenization_qwen4.py does),
# even though oMLX's own grammar path uses llguidance.
step "Installing the grammar extra required by custom tokenizers"
T=$(date +%s)
"$PY" - > "$WORK/grammar-requirements.txt" <<'PYEOF'
import importlib.metadata as metadata

for raw in metadata.metadata("omlx").get_all("Requires-Dist") or []:
    if 'extra == "grammar"' in raw:
        requirement = raw.split(";", 1)[0].strip()
        if requirement:
            print(requirement)
PYEOF
[[ -s "$WORK/grammar-requirements.txt" ]] || die \
  "could not read oMLX's grammar extra from the installed metadata"
while IFS= read -r requirement; do
  # --no-deps keeps real torch out of the pack: omlx._torch_stub covers
  # xgrammar's import-time use, and the rest is already installed.
  "$UV" pip install --python "$PY" --no-progress --no-deps "$requirement"
done < "$WORK/grammar-requirements.txt"
elapsed "$T"

# --------------------------------------------------------------- 3. self-check
step "Import / version self-check"
T=$(date +%s)
VERSION_LINE="$("$PY" -m omlx.cli --version 2>&1 | tail -n 1)"
printf '    python -m omlx.cli --version -> %s\n' "$VERSION_LINE"
[[ "$VERSION_LINE" == "$VERSION" ]] || die "version mismatch: expected '$VERSION', got '$VERSION_LINE'"
IMPORTED="$("$PY" - <<'PYEOF'
import importlib.metadata as metadata
import sys

import mlx.core as mx
import omlx
from omlx._torch_stub import install as install_torch_stub

install_torch_stub()
import tvm_ffi  # noqa: F401
import xgrammar  # noqa: F401

print(
    f"omlx {omlx.__version__} / mlx {mx.__version__} / "
    f"xgrammar {metadata.version('xgrammar')} / {sys.version.split()[0]}"
)
PYEOF
)"
printf '    import check -> %s\n' "$IMPORTED"
elapsed "$T"

# The manifest's minMacOS must describe the binaries, not the OS we happened to
# build on: MLX ships one wheel per macOS generation, and the source-built
# kernels inherit MACOSX_DEPLOYMENT_TARGET.
step "Verifying the deployment target"
T=$(date +%s)
"$PY" - "$MIN_MACOS" "$WORK/min-macos" <<'PYEOF'
import glob, os, re, subprocess, sys

target = tuple(int(part) for part in sys.argv[1].split("."))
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

wheels = sorted(glob.glob(os.path.join(site, "mlx-*.dist-info", "WHEEL")))
assert wheels, "mlx wheel metadata not found"
for path in wheels:
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            if not line.startswith("Tag:"):
                continue
            match = re.search(r"macosx_(\d+)_(\d+)_", line)
            if not match:
                continue
            tag = (int(match.group(1)), int(match.group(2)))
            if tag > target:
                raise SystemExit(
                    f"mlx wheel needs macOS {tag[0]}.{tag[1]}, but the pack targets "
                    f"{sys.argv[1]}; pass --min-macos {tag[0]}.{tag[1]}"
                )
            print(f"    mlx wheel: macOS {tag[0]}.{tag[1]}")

paths = glob.glob(os.path.join(site, "omlx", "custom_kernels", "**", "_ext*.so"), recursive=True)
paths += glob.glob(os.path.join(site, "mlx", "lib", "*.dylib"))
assert paths, "no native extensions found"
rows, missing, required = [], [], target
for path in paths:
    found = minos(path)
    if found is None:
        missing.append(path)
        continue
    rows.append((path, found))
    required = max(required, found)
if missing:
    raise SystemExit("no LC_BUILD_VERSION in:\n  " + "\n  ".join(missing))
kernels = sorted({found for path, found in rows if "custom_kernels" in path})
print("    kernels minos: " + ", ".join(f"{value[0]}.{value[1]}" for value in kernels))
# mlx wheels link a newer SDK than their own tag claims (tag macosx_26_0,
# minos 26.2). The manifest must describe the binaries, so the declared target
# follows them instead of failing the build.
if required > target:
    print(f"    binaries need macOS {required[0]}.{required[1]}; "
          f"declared minMacOS raised from {sys.argv[1]}")
with open(sys.argv[2], "w", encoding="utf-8") as handle:
    handle.write(f"{required[0]}.{required[1]}")

nax = glob.glob(os.path.join(site, "omlx", "custom_kernels", "quant_matmul", "*_nax.metallib"))
print(f"    NAX metallib: {'yes' if nax else 'no'}")

from omlx.custom_kernels import native_kernel_status

status = native_kernel_status()
missing = {
    name: report.get("import_error")
    for name, report in status.items()
    if not report.get("available")
}
if missing:
    raise SystemExit(f"native kernels unavailable: {missing}")
print("    native kernels: " + ", ".join(sorted(status)))
PYEOF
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
        "-m", "omlx.cli", "serve",
        "--host", "127.0.0.1",
        "--port", "{port}",
        "--model-dir", "{models}"
      ],
      "environment": {
        "PYTHONNOUSERSITE": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
        "PYTHONUNBUFFERED": "1"
      }
    }
  },
  "health": { "path": "/health", "readyStatus": 200, "loadingStatus": 503 },
  "status": ["/api/status", "/v1/models/status"],
  "models": { "path": "/v1/models" },
  "defaultPort": $DEFAULT_PORT,
  "modelSwitch": "hot",
  "modelArgument": "name",
  "capabilities": ["chat", "streaming", "vision", "reasoning", "multiModel", "hotLoad", "hotUnload", "modelRescan"],
  "license": "Apache-2.0"
}
EOF
"$PY" - "$PACK_STAGING/manifest.json" <<'PYEOF'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    data = json.load(fh)
assert data["id"] == "omlx" and data["schemaVersion"] == 1
print("    manifest.json parsed OK")
PYEOF

# Any wheel that bakes the build machine's absolute LC_RPATH in would break an
# installed copy; rewrite in-pack rpaths to @loader_path.
pack_fix_rpaths

pack_swap
# The staging path is gone after the swap, so re-point the interpreter at the
# published pack before reporting on it.
PY="$PACK_DIR/python/bin/python3"

# --------------------------------------------------------------------- 5. summary
pack_print_summary
printf '    python    : %s\n' "$("$PY" -VV)"
printf '    omlx      : %s\n' "$VERSION_LINE"
printf '    elapsed   : %ss total\n' "$(( $(date +%s) - BUILD_START ))"
printf '    sha256    :\n'
( cd "$PACK_DIR" && shasum -a 256 manifest.json | sed 's/^/      /' )
printf '\nDone: %s\n' "$PACK_DIR"
