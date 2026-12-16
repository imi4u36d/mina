#!/bin/bash
# Install the built Tauri .app into /Applications and make it the only copy.
#
#   scripts/install-app.sh [APP_PATH]
#
# Environment:
#   PREFIX=/Applications     install destination
#   LAUNCH=1                 open the installed app after installing
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PREFIX="${PREFIX:-/Applications}"
TARGET="$PREFIX/MINA.app"

# LaunchServices keeps an entry per bundle path, not per identifier. Two copies
# of com.wangzhuo.mina on disk (the installed app plus a staging build) let
# Spotlight, the Dock or `open -b` resolve to the older one — the exact way an
# outdated build reappears after an update. Every install therefore unregisters
# everything else and registers the copy in $PREFIX last.
LSREGISTER="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"

APP="${1:-$ROOT/src-tauri/target/release/bundle/macos/MINA.app}"

if [ ! -d "$APP/Contents/MacOS" ]; then
    echo "error: $APP is not an app bundle; run make app first" >&2
    exit 1
fi
# Absolute path: process command lines carry one, so the pgrep checks below
# only match when $APP is absolute too.
APP="$(cd "$APP" && pwd)"

if [ ! -w "$PREFIX" ]; then
    echo "error: $PREFIX is not writable; install with sudo or change PREFIX" >&2
    exit 1
fi

# 1. Stop the running copies so the new install launches cleanly.
echo "==> Stop running MINA instances"
pids="$(pgrep -f "$APP/Contents/MacOS/" || true)"
pids="$pids $(pgrep -f "$TARGET/Contents/MacOS/" || true)"
if [ -n "${pids// /}" ]; then
    kill $pids 2>/dev/null || true
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        alive=""
        for pid in $pids; do
            kill -0 "$pid" 2>/dev/null && alive="$alive $pid"
        done
        [ -n "${alive// /}" ] || break
        sleep 1
    done
    kill -9 $pids 2>/dev/null || true
    echo "     stopped: ${pids// /}"
else
    echo "     none running"
fi

# 2. Park the previous install aside for the length of the copy, so a failed
#    install can put it back. It is deleted once the new bundle verifies; no
#    rollback copy is kept after the fact.
BACKUP=""
if [ -e "$TARGET" ]; then
    BACKUP="$PREFIX/.mina-previous-$(date +%Y%m%d-%H%M%S).app"
    mv "$TARGET" "$BACKUP"
    echo "==> Previous install moved to $BACKUP"
fi

INSTALL_OK=0
restore_on_exit() {
    status=$?
    if [ "$INSTALL_OK" = "1" ] || [ -z "$BACKUP" ] || [ ! -e "$BACKUP" ]; then
        return $status
    fi
    rm -rf "$TARGET" 2>/dev/null || true
    if mv "$BACKUP" "$TARGET"; then
        echo "error: install failed; the previous bundle was put back" >&2
    else
        echo "error: install failed and the previous bundle is at $BACKUP" >&2
    fi
    return $status
}
trap restore_on_exit EXIT

# 3. Install.
echo "==> Install $APP -> $TARGET"
cp -R "$APP" "$TARGET"

# 4. Ad-hoc signatures and a fresh copy out of a build directory carry no
#    quarantine, but clear it anyway so Gatekeeper does not block the launch.
xattr -dr com.apple.quarantine "$TARGET" 2>/dev/null || true

if codesign --verify --deep --strict "$TARGET" >/dev/null 2>&1; then
    echo "     signature verified"
else
    codesign --force --deep --sign - "$TARGET" >/dev/null 2>&1 \
        && echo "     re-signed (ad-hoc)" \
        || echo "warning: could not verify or re-sign the bundle" >&2
fi

# 5. LaunchServices: the installed bundle is the only one allowed to answer
#    for com.wangzhuo.mina. Staging and backup copies are unregistered here.
"$LSREGISTER" -u "$APP" >/dev/null 2>&1 || true
[ -n "$BACKUP" ] && "$LSREGISTER" -u "$BACKUP" >/dev/null 2>&1 || true
"$LSREGISTER" -f "$TARGET" >/dev/null 2>&1 || true

# 6. Report what landed.
INSTALLED_VERSION="$(plutil -extract CFBundleShortVersionString raw "$TARGET/Contents/Info.plist" 2>/dev/null || echo unknown)"
SIZE="$(du -sh "$TARGET" | cut -f1)"
echo "==> Installed MINA $INSTALLED_VERSION to $TARGET ($SIZE)"
INSTALL_OK=1

# 7. Bookkeeping only, now that the new bundle is in place: no rollback copy is
#    kept. The previous version is reproducible from the checkout, so the space
#    is not worth it.
if [ -n "$BACKUP" ] && [ -d "$BACKUP" ]; then
    rm -rf "$BACKUP" 2>/dev/null || echo "note: could not remove old backup $BACKUP"
fi
for old in "$PREFIX"/.mina-previous-*.app; do
    [ -e "$old" ] || continue
    "$LSREGISTER" -u "$old" >/dev/null 2>&1 || true
    rm -rf "$old" 2>/dev/null || echo "note: could not remove old backup $old"
done
if [ "${LAUNCH:-0}" = "1" ]; then
    open "$TARGET"
    sleep 4
    INSTALLED_EXE="$(plutil -extract CFBundleExecutable raw "$TARGET/Contents/Info.plist" 2>/dev/null || echo mina)"
    if pgrep -f "$TARGET/Contents/MacOS/$INSTALLED_EXE" >/dev/null; then
        echo "     launched"
    else
        echo "warning: the installed app did not stay running" >&2
        exit 1
    fi
fi

# 8. Warn about inference servers left behind by an earlier run, which is the
#    usual reason the app later reports the port as occupied.
PORT="${PORT:-9000}"
holder="$(lsof -nP -iTCP:"$PORT" -sTCP:LISTEN -t 2>/dev/null || true)"
if [ -n "${holder// /}" ]; then
    echo "note: port $PORT is still held by an older inference server (PID ${holder// /})"
    echo "      kill $holder, or choose another port in MINA Settings."
fi
