#!/bin/bash
# VERSION at the repository root is the single source of truth. The Tauri app
# needs the same number in three manifests, so fail here instead of shipping a
# bundle whose version disagrees with the tag.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="$("$ROOT/scripts/version.sh")"

pkg="$(node -p "require('$ROOT/package.json').version")"
lock="$(node -p "require('$ROOT/package-lock.json').packages[''].version")"
tauri="$(node -p "require('$ROOT/src-tauri/tauri.conf.json').version")"
cargo="$(sed -n 's/^version = "\([^"]*\)"/\1/p' "$ROOT/src-tauri/Cargo.toml" | head -1)"

failed=0
check() {
    if [ "$2" != "$VERSION" ]; then
        echo "error: $1 is $2, VERSION is $VERSION" >&2
        failed=1
    fi
}
check "package.json" "$pkg"
check "package-lock.json" "$lock"
check "src-tauri/tauri.conf.json" "$tauri"
check "src-tauri/Cargo.toml" "$cargo"

if [ "$failed" -ne 0 ]; then
    exit 1
fi
echo "version $VERSION — manifests agree"
