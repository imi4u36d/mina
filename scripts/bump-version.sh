#!/bin/bash
# VERSION 是唯一来源；这个脚本把它和版本清单、锁文件一起改到同一个版本号。
# 发版请走 scripts/release.sh，它会在需要时调用这里。
#
#   scripts/bump-version.sh 2.2.0
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VERSION="${1:?usage: scripts/bump-version.sh <version>}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || {
    echo "error: version must look like 1.2.3, got '$VERSION'" >&2
    exit 2
}

node - "$ROOT" "$VERSION" <<'EOF'
const fs = require("fs");
const [root, version] = process.argv.slice(2);
const write = (rel, text) => fs.writeFileSync(`${root}/${rel}`, text);

const pkg = JSON.parse(fs.readFileSync(`${root}/package.json`, "utf8"));
pkg.version = version;
write("package.json", `${JSON.stringify(pkg, null, 2)}\n`);

const lock = JSON.parse(fs.readFileSync(`${root}/package-lock.json`, "utf8"));
lock.version = version;
lock.packages[""].version = version;
write("package-lock.json", `${JSON.stringify(lock, null, 2)}\n`);

const tauri = JSON.parse(fs.readFileSync(`${root}/src-tauri/tauri.conf.json`, "utf8"));
tauri.version = version;
write("src-tauri/tauri.conf.json", `${JSON.stringify(tauri, null, 2)}\n`);

// 每个 Cargo.toml 里第一个顶格 version 就是包版本（check-version.sh 同口径）。
for (const manifest of ["src-tauri/Cargo.toml", "cli/Cargo.toml"]) {
  const cargo = fs.readFileSync(`${root}/${manifest}`, "utf8");
  write(manifest, cargo.replace(/^version = "[^"]*"/m, `version = "${version}"`));
}

// 根包版本也记录在 Cargo.lock 中，发版提交必须让锁定版本与清单一致。
for (const [lockfile, name] of [
  ["src-tauri/Cargo.lock", "mina"],
  ["cli/Cargo.lock", "mina-cli"],
]) {
  const lock = fs.readFileSync(`${root}/${lockfile}`, "utf8");
  const pattern = new RegExp(
    `(\\[\\[package\\]\\]\\nname = "${name}"\\nversion = ")[^"]+(")`
  );
  if (!pattern.test(lock)) {
    throw new Error(`could not find ${name} in ${lockfile}`);
  }
  write(lockfile, lock.replace(pattern, `$1${version}$2`));
}
EOF

printf '%s\n' "$VERSION" > "$ROOT/VERSION"
"$ROOT/scripts/check-version.sh"
echo "bumped to $VERSION"
