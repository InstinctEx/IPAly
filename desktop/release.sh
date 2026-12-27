#!/bin/bash
# Local packaging by default. Notarization transmits a signed build to Apple only by explicit request.
set -euo pipefail
cd "$(dirname "$0")/.."
mode=${1:-local}
if [[ "$mode" != local && "$mode" != --submit-for-notarization ]]; then
    echo "Expected local or --submit-for-notarization" >&2
    exit 2
fi
if [[ "$mode" == --submit-for-notarization ]]; then
    : "${DEVELOPER_ID:?Select a Developer ID Application identity}"
    : "${NOTARY_PROFILE:?Select a notarytool Keychain profile}"
    [[ "$DEVELOPER_ID" == "Developer ID Application: "* ]] || exit 2
fi
desktop/build.sh
target="${CARGO_TARGET_DIR:-target}/release"
stage=$(mktemp -d "$target/distribution.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/IPAly.app"
ditto "$target/IPAly.app" "$app"
version=$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
suffix="-local"
if [[ "$mode" == --submit-for-notarization ]]; then
    for component in "$app/Contents/MacOS/ipaly-cli" "$app/Contents/MacOS/anisette-local" "$app"; do
        codesign --force --timestamp --options runtime --sign "$DEVELOPER_ID" "$component"
    done
    codesign --verify --deep --strict "$app"
    IPALY_SMOKE_APP="$app" desktop/smoke.sh
    ditto -c -k --keepParent "$app" "$stage/submission.zip"
    xcrun notarytool submit "$stage/submission.zip" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
    spctl --assess --type execute "$app"
    suffix=""
fi
name="IPAly-$version-$(uname -m)$suffix.zip"
if [[ "$mode" == local ]]; then
    ditto -c -k --norsrc --keepParent "$app" "$stage/$name"
else
    ditto -c -k --keepParent "$app" "$stage/$name"
fi
ditto -x -k "$stage/$name" "$stage/verify"
codesign --verify --strict --deep "$stage/verify/IPAly.app"
verified="$stage/verify/IPAly.app"
if [[ "$mode" == --submit-for-notarization ]]; then
    xcrun stapler validate "$verified"
fi
for resource in Impactor-LICENSE.txt Notices/isideload-LICENSE.txt Notices/mac-adi-LICENSE.txt Notices/dependencies.txt \
    Notices/python-unicorn-2.1.4-notice.txt Notices/rust-plist-macro-0.1.6-notice.txt Notices/source/backend/mac_adi/adi_run.py; do
    test -s "$verified/Contents/Resources/$resource"
done
IPALY_SMOKE_APP="$verified" desktop/smoke.sh
mv "$stage/$name" "$target/$name"
(cd "$target"; shasum -a 256 "$name" >"$name.sha256"; shasum -a 256 -c "$name.sha256")
