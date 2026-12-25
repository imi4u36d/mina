#!/bin/bash
# 规范化应用发版：bump → CHANGELOG 收口 → 校验 → 构建 → tag → 等 CI → GitHub Release。
#
#   scripts/release.sh 2.2.0 --summary "一句总结" [--dry-run] [--no-push] [--skip-build]
#
#   --dry-run     只打印将执行的步骤与生成的 release 正文，不写任何东西
#   --no-push     建 tag 与 release，但不推远端
#   --skip-build  跳过前端构建 / cargo test / Tauri 打包，只发已构建的产物
#
# release 正文的固定格式由 scripts/release-notes.sh 生成（docs/release.md）：
# 标题「MINA <版本>：<总结>」，正文 = intro / 重点 / 修复 / 安装 / 校验 / 完整变更。
# 发版后的站点同步与 README 同步见 docs/release.md。
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# 未配置 Developer ID 时显式使用 ad-hoc 签名，避免生成无法通过 codesign 校验的 App。
export APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:--}"

VERSION="${1:?usage: scripts/release.sh <version> --summary \"...\"}"
shift
SUMMARY=""
DRY=0
PUSH=1
BUILD=1
while [ $# -gt 0 ]; do
    case "$1" in
        --summary) SUMMARY="${2:?--summary needs text}"; shift 2 ;;
        --dry-run) DRY=1; shift ;;
        --no-push) PUSH=0; shift ;;
        --skip-build) BUILD=0; shift ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done
[ -n "$SUMMARY" ] || { echo "error: --summary is required" >&2; exit 2; }

CUR="$(scripts/version.sh)"
TAG="v$VERSION"
DATE="$(date +%Y-%m-%d)"
STAGE=".build/release"

step() { printf '\n== %s\n' "$1"; }

collect_assets() {
    # 产物按发布命名约定收进 .build/release/。
    # 先清掉旧版本产物：残留的 dmg 会混进 --sha 列表，多行值会被 macOS awk 拒绝。
    mkdir -p "$STAGE"
    rm -f "$STAGE"/MINA-*.dmg "$STAGE"/MINA-*.pkg
    local app="src-tauri/target/release/bundle/macos/MINA.app"
    local built_version
    [ -d "$app" ] || { echo "error: no app bundle under bundle/macos" >&2; exit 1; }
    built_version="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist")"
    [ "$built_version" = "$VERSION" ] || {
        echo "error: app version $built_version does not match $VERSION" >&2
        exit 1
    }
    codesign --verify --deep --strict "$app" >/dev/null
    local dmg
    dmg="$(ls src-tauri/target/release/bundle/dmg/MINA_*"$VERSION"*.dmg 2>/dev/null | head -1 || true)"
    [ -n "$dmg" ] || { echo "error: no dmg for $VERSION under bundle/dmg" >&2; exit 1; }
    hdiutil verify "$dmg" >/dev/null
    cp "$dmg" "$STAGE/MINA-$VERSION.dmg"
}

notes_args() {
    # --sha NAME=HASH 列表 + --prev
    local f
    NOTES_ARGS=(--prev "$PREV")
    for f in "$STAGE"/MINA-*; do
        [ -e "$f" ] || continue
        NOTES_ARGS+=(--sha "$(basename "$f")=$(shasum -a 256 "$f" | awk '{print $1}')")
    done
}

wait_for_ci() {
    # tag 推送会触发 CI（gate 只放行严格发布 tag）。发布前必须等 CI 通过，
    # 失败则不创建 release，避免把未过检的产物发出去。
    local tag="$1" run_id="" i
    for i in $(seq 1 24); do
        run_id="$(gh run list --limit 30 --json databaseId,workflowName,headBranch \
            --jq "[.[] | select(.workflowName == \"CI\" and .headBranch == \"$tag\")][0].databaseId // empty" || true)"
        [ -n "$run_id" ] && break
        sleep 5
    done
    if [ -z "$run_id" ]; then
        echo "error: 未找到 $tag 触发的 CI 运行，取消发布" >&2
        exit 1
    fi
    step "等待 CI 通过（run ${run_id}）"
    if ! gh run watch "$run_id" --exit-status --interval 15 >/dev/null 2>&1; then
        echo "error: $tag 的 CI 未通过，release 未发布。清理远端 tag：git push origin :refs/tags/$tag" >&2
        exit 1
    fi
}

if [ "$DRY" = 1 ]; then
    step "dry-run：以下步骤都不会执行"
    if [ "$VERSION" != "$CUR" ]; then echo "bump: VERSION 与清单 -> $VERSION"; else echo "版本已是 ${VERSION}，无需 bump"; fi
    echo "CHANGELOG: [Unreleased] -> [$VERSION] - $DATE"
    echo "commit: chore(release): ${VERSION}（只含 VERSION / CHANGELOG / 版本清单与锁文件）"
    echo "check: scripts/check-version.sh"
    if [ "$BUILD" = 1 ]; then echo "build: npm run build + cargo test + tauri build (app,dmg)"; fi
    echo "tag: $TAG"
    echo "ci: 推送 tag 后等待 CI（仅严格发布 tag 触发）通过"
    echo "release: gh release create $TAG --title \"MINA $VERSION: $SUMMARY\""
    if [ "$PUSH" = 1 ]; then echo "push: origin HEAD + $TAG"; fi
    step "release 正文预览（取自 [Unreleased] 段）"
    scripts/release-notes.sh unreleased
    exit 0
fi

command -v gh >/dev/null 2>&1 || { echo "error: gh is required" >&2; exit 1; }
gh auth status >/dev/null 2>&1 || { echo "error: gh 未登录" >&2; exit 1; }
if gh release view "$TAG" >/dev/null 2>&1; then
    echo "error: release $TAG already exists" >&2
    exit 1
fi

step "1/6 版本与清单"
if [ "$VERSION" != "$CUR" ]; then
    scripts/bump-version.sh "$VERSION"
else
    ./scripts/check-version.sh
fi

step "2/6 CHANGELOG 收口"
if ! grep -q "^## \[$VERSION\]" CHANGELOG.md; then
    awk -v v="$VERSION" -v d="$DATE" '
        !done && /^## \[Unreleased\]$/ {
            print "## [Unreleased]"; print "";
            print "## [" v "] - " d;
            done = 1; next
        }
        { print }
    ' CHANGELOG.md > CHANGELOG.md.tmp && mv CHANGELOG.md.tmp CHANGELOG.md
    echo "[$VERSION] - $DATE"
else
    echo "CHANGELOG 已有 [$VERSION] 段"
fi

step "3/6 校验"
./scripts/check-version.sh

step "4/6 提交发版准备"
git add VERSION CHANGELOG.md package.json package-lock.json \
    src-tauri/Cargo.toml src-tauri/Cargo.lock src-tauri/tauri.conf.json \
    cli/Cargo.toml cli/Cargo.lock
if ! git diff --cached --quiet; then
    git commit -m "chore(release): $VERSION"
else
    echo "没有需要提交的发版准备改动"
fi

step "5/6 构建与测试"
if [ "$BUILD" = 1 ]; then
    npm run build
    (cd src-tauri && cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test)
    npm run tauri build -- --bundles app,dmg
fi

step "6/6 tag 与 release"
collect_assets
PREV="$(git tag --list 'v*' --sort=-v:refname | grep -v "^$TAG$" | head -1 || true)"
notes_args
scripts/release-notes.sh "$VERSION" "${NOTES_ARGS[@]}" > "$STAGE/notes.md"

git rev-parse --verify "$TAG" >/dev/null 2>&1 || git tag "$TAG"
ASSETS=("$STAGE/MINA-$VERSION.dmg")
if [ "$PUSH" = 1 ]; then
    git push origin "$TAG"
    wait_for_ci "$TAG"
    gh release create "$TAG" --title "MINA $VERSION: $SUMMARY" --notes-file "$STAGE/notes.md" "${ASSETS[@]}"
    git push origin HEAD
else
    echo "tag $TAG 已在本地创建，release 未发布。准备好后："
    echo "  git push origin HEAD && git push origin $TAG"
    echo "  等该 tag 的 CI 通过后：gh release create $TAG --title \"MINA $VERSION: $SUMMARY\" --notes-file $STAGE/notes.md ${ASSETS[*]}"
fi

printf '\n发版完成：%s\n' "$TAG"
