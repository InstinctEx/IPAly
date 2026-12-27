#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
file="$tmp/Example with spaces & punctuation.ipa"
python3 - "$file" <<'PY'
import plistlib, sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for component in ("", "Share", "Widget"):
        folder = "Extensions" if component == "Widget" else "PlugIns"
        suffix = f"{folder}/{component}.appex/" if component else ""
        identifier = "org.example.app" + ("." + component.lower() if component else "")
        z.writestr("Payload/Example.app/" + suffix + "Info.plist", plistlib.dumps({
            "CFBundleIdentifier": identifier, "CFBundleName": component or "Example"
        }))
    z.writestr("Payload/Example.app/Frameworks/F.framework/F", b"")
PY
for mode in direct remote trusted sms error diagnostic recovery timeout model; do
    cp desktop/scripts/FakeAccount.py "$tmp/$mode"
    chmod +x "$tmp/$mode"
done
swiftc desktop/Bridge.swift desktop/Account.swift desktop/Model.swift desktop/scripts/Smoke.swift -o "$tmp/smoke"
"$tmp/smoke" "${CARGO_TARGET_DIR:-target}/release/IPAly.app/Contents/MacOS/ipaly-cli" "$file" "$@"
python3 backend/smoke.py "${CARGO_TARGET_DIR:-target}/release/IPAly.app/Contents/MacOS/anisette-local"
bash desktop/scripts/transfer-smoke.sh
