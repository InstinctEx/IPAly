#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
file="$tmp/Example with spaces & punctuation.ipa"
python3 - "$file" <<'PY'
import pathlib, plistlib, sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for component in ("", "Share", "Widget"):
        folder = "Extensions" if component == "Widget" else "PlugIns"
        suffix = f"{folder}/{component}.appex/" if component else ""
        identifier = "org.example.app" + ("." + component.lower() if component else "")
        z.writestr("Payload/Example.app/" + suffix + "Info.plist", plistlib.dumps({
            "CFBundleVersion": "43", "CFBundleIdentifier": identifier, "CFBundleName": component or "Example"
        }))
    z.writestr("Payload/Example.app/Frameworks/F.framework/F", b"")
for case, identifier in (("missing",None), ("duplicate","org.example.app.share"), ("outside","org.other.widget"), ("nested","org.example.app.widget")):
    with zipfile.ZipFile(sys.argv[1]) as source, zipfile.ZipFile(pathlib.Path(sys.argv[1]).with_name(case+".ipa"), "w") as out:
        for path in source.namelist():
            data = source.read(path)
            if "Widget.appex" in path:
                value = plistlib.loads(data)
                if identifier:
                    value["CFBundleIdentifier"] = identifier
                else:
                    del value["CFBundleIdentifier"]
                data = plistlib.dumps(value)
            out.writestr(path, data)
        if case == "nested":
            out.writestr("Payload/Example.app/Watch/Test.app/Info.plist", plistlib.dumps({"CFBundleIdentifier":"org.example.app.watch"}))
PY
for mode in direct remote trusted sms error diagnostic recovery timeout model; do
    cp desktop/scripts/FakeAccount.py "$tmp/$mode"
    chmod +x "$tmp/$mode"
done
app=${IPALY_SMOKE_APP:-"${CARGO_TARGET_DIR:-target}/release/IPAly.app"}
cli="$app/Contents/MacOS/ipaly-cli"
ln -s "$(cd "$(dirname "$cli")" && pwd)/ipaly-cli" "$tmp/planner"
printf 'fixture' > "$tmp/Example.dylib"
swiftc desktop/Bridge.swift desktop/Account.swift desktop/Model.swift desktop/scripts/Smoke.swift -o "$tmp/smoke"
"$tmp/smoke" "$cli" "$file" "$@"
python3 backend/smoke.py "$app/Contents/MacOS/anisette-local"
bash desktop/scripts/transfer-smoke.sh
