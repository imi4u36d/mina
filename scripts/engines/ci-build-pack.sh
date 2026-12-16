#!/usr/bin/env bash
# CI entry point: build one engine pack and publish its archive + release entry
# to the `packs` release. Called from .github/workflows/pack-refresh.yml on a
# macOS arm64 runner; the runner is the only place that can compile the macOS
# binaries.
#
#   scripts/engines/ci-build-pack.sh <engine> <version>
#
# Environment:
#   GH_TOKEN / GITHUB_TOKEN   release upload token (contents: write)
#   GITHUB_REPOSITORY         owner/repo; defaults to imi4u36d/mimi
#   PACKS_RELEASE             release tag, default: packs
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
ENGINE="${1:-}"
VERSION="${2:-}"
REPO="${GITHUB_REPOSITORY:-imi4u36d/mimi}"
RELEASE="${PACKS_RELEASE:-packs}"

if [ -z "$ENGINE" ] || [ -z "$VERSION" ]; then
  echo "usage: $0 <splash|omlx|mtplx|mlx-serve> <version>" >&2
  exit 2
fi

case "$ENGINE" in
  splash|omlx|mtplx|mlx-serve) ;;
  *) echo "error: unknown engine: $ENGINE" >&2; exit 2 ;;
esac

echo "==> ensuring release $RELEASE exists"
# Two matrix jobs can race on the first run; the loser of `create` just verifies
# that the winner's release is now there.
gh release view "$RELEASE" --repo "$REPO" >/dev/null 2>&1 || \
  gh release create "$RELEASE" --repo "$REPO" --latest=false \
    --title "引擎运行时 pack 归档" \
    --notes "MIMI 引擎运行时的 pack 归档与索引；应用安装前会校验 SHA-256。此 release 不参与应用版本更新。" || \
  gh release view "$RELEASE" --repo "$REPO" >/dev/null

case "$ENGINE" in
  splash)
    # The official tarball is already the full macOS runtime; repacking it is
    # seconds and avoids compiling Metal on every CI run. Fall back to the
    # source build only when upstream stops publishing the tarball.
    TAG=""
    for candidate in "$VERSION" "v$VERSION"; do
      if gh release view "$candidate" --repo incoai/splash >/dev/null 2>&1; then
        TAG="$candidate"
        break
      fi
    done
    ASSET=""
    if [ -n "$TAG" ]; then
      ASSET="$(gh release view "$TAG" --repo incoai/splash --json assets \
        --jq '.assets[].name' 2>/dev/null \
        | grep -E "^splash-${VERSION}-arm64-macos[0-9.]+\.tar\.gz$" | head -n 1 || true)"
    fi
    if [ -n "$ASSET" ]; then
      echo "==> downloading upstream $ASSET"
      gh release download "$TAG" --repo incoai/splash \
        --pattern "${ASSET}*" --dir "$ROOT/vendor" --clobber
      PLATFORM="$(printf '%s' "$ASSET" | sed -E 's/.*-macos([0-9]+(\.[0-9]+)?)\.tar\.gz$/\1/')"
      case "$PLATFORM" in
        *.*) MIN_MACOS="$PLATFORM" ;;
        *)   MIN_MACOS="$PLATFORM.0" ;;
      esac
      "$ROOT/scripts/engines/build-splash-pack.sh" \
        --version "$VERSION" --from-tarball \
        --tarball "$ROOT/vendor/$ASSET" --min-macos "$MIN_MACOS" --force
    else
      echo "==> no official tarball for $VERSION; building from source"
      "$ROOT/scripts/engines/build-splash-pack.sh" --version "$VERSION" --force
    fi
    ;;
  mlx-serve)
    # Pass the digest resolved with the runner's token; the build script's
    # fallback uses unauthenticated api.github.com and can hit the shared-IP
    # rate limit on hosted runners.
    SHA="$(gh api "repos/ddalcu/mlx-serve/releases/tags/v$VERSION" \
      --jq '.assets[] | select(.name == "mlx-serve-bin-macos-arm64.tar.gz") | .digest' \
      2>/dev/null | sed -n 's/^sha256://p' | head -n 1 || true)"
    if [ -n "$SHA" ]; then
      "$ROOT/scripts/engines/build-mlx-serve-pack.sh" \
        --version "$VERSION" --sha256 "$SHA" --force
    else
      "$ROOT/scripts/engines/build-mlx-serve-pack.sh" --version "$VERSION" --force
    fi
    ;;
  omlx)
    # mlx 0.32.5 tags its macosx_26_0 wheel but ships binaries with minos
    # 26.2; the build script's deployment-target check catches that. Target
    # 26.2 so the pack's minMacOS matches what the binaries actually need.
    "$ROOT/scripts/engines/build-omlx-pack.sh" \
      --version "$VERSION" --min-macos 26.2 --force
    ;;
  *)
    "$ROOT/scripts/engines/build-$ENGINE-pack.sh" --version "$VERSION" --force
    ;;
esac

echo "==> packaging $ENGINE $VERSION"
"$ROOT/scripts/engines/make-pack-release.sh" --engine "$ENGINE" --version "$VERSION"

ARCHIVE="$(ls "$ROOT/vendor/packs/${ENGINE}-${VERSION}"-*.tar.gz 2>/dev/null | head -n 1 || true)"
if [ -z "$ARCHIVE" ] || [ ! -f "$ARCHIVE" ]; then
  echo "error: make-pack-release.sh produced no archive for $ENGINE $VERSION" >&2
  exit 1
fi

echo "==> uploading $(basename "$ARCHIVE")"
gh release upload "$RELEASE" --repo "$REPO" --clobber \
  "$ARCHIVE" \
  "$ROOT/vendor/packs/${ENGINE}-${VERSION}.release.json" \
  "$ROOT/vendor/packs/${ENGINE}-${VERSION}.sha256"
