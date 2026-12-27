#!/bin/bash
# Build, verify and install IPAly into /Applications/IPAly.app cleanly.
# Removes the staging target/release/IPAly.app copy by default so Spotlight
# and LaunchServices show only one IPAly at its permanent location.
set -euo pipefail
cd "$(dirname "$0")/.."

keep_build=0
for arg in "$@"; do
    case "$arg" in
        --keep-build) keep_build=1 ;;
        *)
            echo "Usage: desktop/install.sh [--keep-build]" >&2
            exit 2
            ;;
    esac
done

if pgrep -x IPAly >/dev/null 2>&1; then
    echo "Quit IPAly before installing an updated copy." >&2
    exit 1
fi

desktop/build.sh
built="${CARGO_TARGET_DIR:-target}/release/IPAly.app"
IPALY_SMOKE_APP="$built" desktop/smoke.sh

dest="/Applications/IPAly.app"
stage=$(mktemp -d "/Applications/.IPAly-install.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT

# Stage without a .app suffix so LaunchServices never registers a temporary bundle.
ditto "$built" "$stage/IPAly.staging"
codesign --verify --deep --strict "$stage/IPAly.staging"

if [[ -d "$dest" ]]; then
    mv "$dest" "$stage/previous.staging"
fi
if ! mv "$stage/IPAly.staging" "$dest"; then
    if [[ -d "$stage/previous.staging" ]]; then
        mv "$stage/previous.staging" "$dest" || true
    fi
    exit 1
fi

LSREG="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
if [[ "$keep_build" -eq 0 ]]; then
    "$LSREG" -u "$PWD/$built" >/dev/null 2>&1 || true
    rm -rf "$built"
fi
"$LSREG" -gc >/dev/null 2>&1 || true
"$LSREG" -f "$dest" >/dev/null 2>&1 || true

echo "Installed $dest"
if "$dest/Contents/MacOS/ipaly-cli" schedule status 2>/dev/null | grep -q '"needs_repair":true'; then
    echo "Background refresh points to an older location. Open Saved apps and click Repair, or run:"
    echo "  \"$dest/Contents/MacOS/ipaly-cli\" schedule repair"
fi
