#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"

if [[ $# != 2 || ! $1 =~ ^[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)+$ || ! $2 =~ ^[1-9][0-9]{0,3}$ ]]; then
    echo "Usage: $0 your.unique.bundle.id BUILD_NUMBER (1–9999)" >&2
    exit 2
fi
id=$1
number=$2
sdk=$(xcrun --sdk iphoneos --show-sdk-path) || {
    echo 'Select full Xcode with the iOS SDK or set DEVELOPER_DIR.' >&2
    exit 1
}
mkdir -p build
out="build/$id-$number"
if [[ -e "$out" ]]; then
    echo "Already built $out. Choose a new build number." >&2
    exit 1
fi
work=$(mktemp -d build/.work.XXXXXXXX)
trap 'rm -rf "$work"' EXIT
app="$work/Payload/Counter.app"
mkdir -p "$app"
cp Info.plist "$app/"
plutil -replace CFBundleIdentifier -string "$id" "$app/Info.plist"
plutil -replace CFBundleVersion -string "$number" "$app/Info.plist"
plutil -lint "$app/Info.plist"

compiler=(xcrun --sdk iphoneos clang -arch arm64 -isysroot "$sdk" -miphoneos-version-min=16.0 -O2 -Wl,-no_adhoc_codesign)
"${compiler[@]}" -dynamiclib Example.c -install_name '@rpath/Example.dylib' -o "$work/Example.dylib"
"${compiler[@]}" -fobjc-arc main.m -framework UIKit -framework Foundation \
    -Xlinker -weak_library -Xlinker "$work/Example.dylib" \
    -Wl,-rpath,@executable_path/Frameworks -o "$app/Counter"
# Require a weak load so the standalone IPA can launch before adding the library.
xcrun otool -l "$app/Counter" | awk '
    $1=="cmd" { weak = ($2=="LC_LOAD_WEAK_DYLIB") }
    weak && $1=="name" && $2=="@rpath/Example.dylib" { found=1 }
    END { exit !found }
' || { echo "Missing weak reference to Example.dylib" >&2; exit 1; }
(cd "$work"; /usr/bin/zip -Xqr Counter.ipa Payload)
mkdir "$out"
mv "$work/Counter.ipa" "$work/Example.dylib" "$out/"
echo "Unsigned files in $out"
