#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v cargo >/dev/null; then source "$HOME/.cargo/env"; fi
# Do not embed the build user's absolute home/workspace paths in release code.
if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then
    export CARGO_ENCODED_RUSTFLAGS="${CARGO_ENCODED_RUSTFLAGS}"$'\x1f'"--remap-path-prefix=$PWD=/build/source"$'\x1f'"--remap-path-prefix=$HOME=/build/home"
else
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$PWD=/build/source --remap-path-prefix=$HOME=/build/home"
fi
export CFLAGS="${CFLAGS:+$CFLAGS }-ffile-prefix-map=$HOME=/build/home"
cargo build --release --locked --bin ipaly
backend/build.sh
target="${CARGO_TARGET_DIR:-target}/release"
app="$target/IPAly.app"
stage=$(mktemp -d "$target/package.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
contents="$stage/IPAly.app/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources" "$stage/AppIcon.iconset"
cp desktop/Info.plist "$contents/"
cp desktop/Impactor-LICENSE.txt "$contents/Resources/"
target/anisette-build/venv-3.12/bin/python desktop/scripts/notices.py "$contents/Resources"
cp "$target/ipaly" "$contents/MacOS/ipaly-cli"
cp target/anisette-build/dist/anisette-local "$contents/MacOS/"
python3 desktop/scripts/bundle-usb.py "$contents"
swiftc -O -target "$(uname -m)-apple-macosx14.0" desktop/*.swift -o "$contents/MacOS/IPAly"
swift desktop/scripts/icon.swift "$stage/AppIcon.iconset"
iconutil -c icns "$stage/AppIcon.iconset" -o "$contents/Resources/AppIcon.icns"
for dylib in "$contents"/Frameworks/*.dylib; do
    codesign --force --sign "${IPALY_SIGN_IDENTITY:--}" "$dylib"
done
for helper in idevice_id ideviceinfo idevicepair ideviceinstaller ipaly-cli anisette-local; do
    codesign --force --sign "${IPALY_SIGN_IDENTITY:--}" "$contents/MacOS/$helper"
done
codesign --force --sign "${IPALY_SIGN_IDENTITY:--}" "$stage/IPAly.app"
codesign --verify --deep --strict "$stage/IPAly.app"
if [[ -d "$app" ]]; then mv "$app" "$stage/previous.app"; fi
mv "$stage/IPAly.app" "$app"
echo "$app"
