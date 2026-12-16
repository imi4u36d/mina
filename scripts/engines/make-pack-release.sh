#!/usr/bin/env bash
# Package a locally built runtime pack into a distributable archive plus the
# index entry the in-app installer consumes.
#
#   scripts/engines/make-pack-release.sh --engine omlx --version 0.7.2
#   scripts/engines/make-pack-release.sh --engine mtplx --version 2.12.2 --out vendor/packs
#   scripts/engines/make-pack-release.sh --engine splash --version 1.4.0 --base-url https://host/packs
#
# `url` in the release JSON is the archive's own file name — relative to
# wherever the index ends up, so the same index works on any machine. Pass
# `--base-url` only when the archives live somewhere other than beside the
# index (a release CDN, say).
#
# Output (both optional to keep, the JSON is what you paste into pack-index.json):
#   vendor/packs/<engine>-<version>-arm64-macos<min>.tar.gz
#   vendor/packs/<engine>-<version>.sha256
#   vendor/packs/<engine>-<version>.release.json   ← one EnginePackRelease object
#
# The archive has a single top-level directory (`<engine>-<version>/`), which is
# exactly the layout EngineInstaller detects and strips. Nothing here downloads
# anything: it only re-packs `vendor/engines/<engine>/<version>`.
#
# Output defaults to `vendor/packs` (gitignored): `dist/` belongs to Vite and is
# emptied by `npm run build`, which must never delete gigabyte pack archives.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ENGINE=""
VERSION=""
OUT="$ROOT/vendor/packs"
BASE_URL=""
# Empty means "read it from the pack's manifest"; a pack built for macOS 27
# must not be published under a macos26.0 file name.
MIN_MACOS=""

while [ $# -gt 0 ]; do
  case "$1" in
    --engine)     ENGINE="$2"; shift 2 ;;
    --version)    VERSION="$2"; shift 2 ;;
    --out)        OUT="$2"; shift 2 ;;
    --base-url)   BASE_URL="$2"; shift 2 ;;
    --min-macos)  MIN_MACOS="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if [ -z "$ENGINE" ] || [ -z "$VERSION" ]; then
  echo "usage: $0 --engine <splash|omlx|mtplx|mlx-serve> --version <x.y.z> [--out DIR] [--base-url URL] [--min-macos VER]" >&2
  echo "       --min-macos defaults to the pack manifest's minMacOS" >&2
  exit 2
fi

SRC="$ROOT/vendor/engines/$ENGINE/$VERSION"
if [ ! -f "$SRC/manifest.json" ]; then
  echo "no pack at $SRC — build it first with scripts/engines/build-$ENGINE-pack.sh" >&2
  exit 1
fi

if [ -z "$MIN_MACOS" ]; then
  MIN_MACOS="$(/usr/bin/python3 - "$SRC/manifest.json" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as handle:
    print(json.load(handle).get("minMacOS") or "15.0")
PY
)"
fi
case "$MIN_MACOS" in
  *[!0-9.]*|.*|*.) echo "invalid --min-macos: $MIN_MACOS" >&2; exit 2 ;;
esac

mkdir -p "$OUT"
NAME="$ENGINE-$VERSION"
ARCHIVE="$OUT/$NAME-arm64-macos$MIN_MACOS.tar.gz"

# Stage under the archive's own name so the tarball has one top-level folder.
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -a "$SRC" "$STAGE/$NAME"

echo "==> packing $NAME"
/usr/bin/tar -czf "$ARCHIVE" -C "$STAGE" "$NAME"

SHA="$(shasum -a 256 "$ARCHIVE" | cut -d' ' -f1)"
BYTES="$(stat -f%z "$ARCHIVE")"
printf '%s  %s\n' "$SHA" "$(basename "$ARCHIVE")" > "$OUT/$NAME.sha256"

URL="$(basename "$ARCHIVE")"
if [ -n "$BASE_URL" ]; then
  URL="${BASE_URL%/}/$URL"
fi
cat > "$OUT/$NAME.release.json" <<JSON
{
  "version": "$VERSION",
  "url": "$URL",
  "sha256": "$SHA",
  "bytes": $BYTES,
  "minMacOS": "$MIN_MACOS",
  "notes": ""
}
JSON

echo "==> $(basename "$ARCHIVE")"
echo "    sha256  $SHA"
echo "    bytes   $BYTES"
echo "    url     $URL"
echo
echo "Index entry (merge into pack-index.json → engines.\"$ENGINE\"):"
cat "$OUT/$NAME.release.json"
