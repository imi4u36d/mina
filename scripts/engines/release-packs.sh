#!/usr/bin/env bash
# Publish pack-index.json and every archive it references to the GitHub
# `packs` release. Archives already on the release with the same size are
# skipped, so a new runtime only uploads the new/missing files instead of
# re-uploading gigabytes. This release is not an app release: it has a fixed
# tag and `--latest=false`, and nothing here bumps VERSION.
#
#   scripts/engines/release-packs.sh
#   PACK_REPO=owner/repo scripts/engines/release-packs.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
REPO="${PACK_REPO:-imi4u36d/mimi}"
RELEASE="${PACKS_RELEASE:-packs}"
INDEX="$ROOT/pack-index.json"
PACKS="$ROOT/vendor/packs"

if [ ! -f "$INDEX" ]; then
  echo "error: $INDEX is missing; run make pack-index first" >&2
  exit 1
fi

echo "==> ensuring release $RELEASE exists"
gh release view "$RELEASE" --repo "$REPO" >/dev/null 2>&1 || \
  gh release create "$RELEASE" --repo "$REPO" --latest=false \
    --title "引擎运行时 pack 归档" \
    --notes "MIMI 引擎运行时的 pack 归档与索引；应用安装前会校验 SHA-256。此 release 不参与应用版本更新。" || \
  gh release view "$RELEASE" --repo "$REPO" >/dev/null

EXISTING="$(gh release view "$RELEASE" --repo "$REPO" \
  --json assets --jq '.assets[] | [.name, .size] | @tsv')"

echo "==> planning uploads"
UPLOAD="$(
  INDEX="$INDEX" PACKS="$PACKS" EXISTING="$EXISTING" /usr/bin/python3 - <<'PY'
import json
import os
import sys

index_path = os.environ["INDEX"]
packs_dir = os.environ["PACKS"]
existing = {}
for line in os.environ.get("EXISTING", "").splitlines():
    if "\t" in line:
        name, size = line.split("\t", 1)
        try:
            existing[name] = int(size)
        except ValueError:
            pass

with open(index_path, encoding="utf-8") as handle:
    index = json.load(handle)

upload = []
missing = []
skipped = 0
for engine, rows in index.get("engines", {}).items():
    for row in rows:
        url = str(row.get("url") or "").strip()
        if not url or url.startswith(("http://", "https://", "file:")):
            continue
        name = os.path.basename(url)
        expected = int(row.get("bytes") or 0)
        path = os.path.join(packs_dir, name)
        if existing.get(name) == expected and expected > 0:
            skipped += 1
            continue
        if not os.path.isfile(path):
            missing.append(f"{engine} {row.get('version')}: {name}")
            continue
        actual = os.path.getsize(path)
        if expected and actual != expected:
            missing.append(
                f"{engine} {row.get('version')}: {name} is {actual} bytes, index says {expected}"
            )
            continue
        upload.append(path)

for item in upload:
    print(item)
print(f"skipped {skipped} archive(s) already on the release", file=sys.stderr)
if missing:
    print("error: the index references archives that are not available:", file=sys.stderr)
    for item in missing:
        print(f"  - {item}", file=sys.stderr)
    sys.exit(1)
PY
)" || exit 1

FILES=()
while IFS= read -r line; do
  [ -n "$line" ] && FILES+=("$line")
done <<< "$UPLOAD"

echo "==> uploading index + ${#FILES[@]} archive(s)"
if [ ${#FILES[@]} -eq 0 ]; then
  gh release upload "$RELEASE" --repo "$REPO" --clobber "$INDEX"
else
  gh release upload "$RELEASE" --repo "$REPO" --clobber "$INDEX" "${FILES[@]}"
fi
echo "==> done"
