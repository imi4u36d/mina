#!/usr/bin/env bash
# Rebuild the `packs` index from the published index + every .release.json
# asset, then upload it. Runs in .github/workflows/pack-refresh.yml after the
# macOS build matrix.
#
# The existing assets predate the per-version .release.json uploads, so entries
# missing from the release are reconstructed from the current index first. That
# keeps old versions (and their archives) in the new index instead of silently
# dropping everything that this run did not build.
#
#   scripts/engines/ci-publish-index.sh
#
# Environment:
#   GH_TOKEN / GITHUB_TOKEN   contents: write
#   GITHUB_REPOSITORY         owner/repo; defaults to imi4u36d/mimi
#   PACKS_RELEASE             release tag, default: packs
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
REPO="${GITHUB_REPOSITORY:-imi4u36d/mimi}"
RELEASE="${PACKS_RELEASE:-packs}"
WORK="$(mktemp -d "${TMPDIR:-/tmp}/flashcat-index.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/releases"

gh_retry() {
  local attempt
  for attempt in 1 2 3; do
    if gh "$@"; then
      return 0
    fi
    sleep $((attempt * 2))
  done
  return 1
}

echo "==> fetching the current index"
if ! gh_retry release view "$RELEASE" --repo "$REPO" \
    --json assets --jq '.assets[].name' >"$WORK/assets.txt"; then
  echo "error: release $RELEASE is missing; cannot publish an index" >&2
  exit 1
fi
if grep -qx "pack-index.json" "$WORK/assets.txt"; then
  # The asset exists, so a failed download must abort: reconstructing from an
  # empty directory would drop every version that has no .release.json asset.
  if ! gh_retry release download "$RELEASE" --repo "$REPO" \
      --pattern "pack-index.json" --dir "$WORK" --clobber; then
    echo "error: could not download the existing pack-index.json" >&2
    exit 1
  fi
fi

echo "==> fetching per-version release entries"
gh release download "$RELEASE" --repo "$REPO" \
  --pattern "*.release.json" --dir "$WORK/releases" --clobber 2>/dev/null || true

/usr/bin/python3 - "$WORK/pack-index.json" "$WORK/releases" <<'PY'
import json
import os
import sys

current_path, out_dir = sys.argv[1], sys.argv[2]
if not os.path.isfile(current_path):
    print("    no current index; relying on release entries only")
    sys.exit(0)
with open(current_path, encoding="utf-8") as handle:
    current = json.load(handle)
written = 0
for engine, rows in current.get("engines", {}).items():
    for row in rows:
        version = str(row.get("version") or "").strip()
        if not version:
            continue
        target = os.path.join(out_dir, f"{engine}-{version}.release.json")
        if os.path.exists(target):
            # The build job uploaded a fresh entry for this version.
            continue
        url = str(row.get("url") or "").strip()
        if url and not url.startswith(("http://", "https://")):
            url = os.path.basename(url)
        entry = {
            "version": version,
            "url": url,
            "sha256": row.get("sha256", ""),
            "bytes": row.get("bytes", 0),
            "minMacOS": row.get("minMacOS", row.get("minMacos", "")),
            "notes": row.get("notes", ""),
        }
        with open(target, "w", encoding="utf-8") as handle:
            json.dump(entry, handle, ensure_ascii=False, indent=2)
            handle.write("\n")
        written += 1
print(f"    reconstructed {written} release entr(ies) from the current index")
PY

echo "==> regenerating pack-index.json"
"$ROOT/scripts/engines/make-pack-index.sh" --packs "$WORK/releases" --out "$WORK/pack-index.json"

echo "==> uploading pack-index.json"
gh release upload "$RELEASE" --repo "$REPO" "$WORK/pack-index.json" --clobber
echo "==> index published"
