#!/bin/bash
# Experimental iOS-on-Mac QA fixture, using only public Objective-C interfaces.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${1:-target/qa/Preview-runnable.ipa}
[[ ! -e "$out" ]] || { echo "Choose a new output file" >&2; exit 1; }
mkdir -p "$(dirname "$out")"
work=$(mktemp -d "$(dirname "$out")/.preview.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/Payload/Preview.app"
cp samples/preview/Info.plist "$work/Payload/Preview.app/Info.plist"
# Tiny text-based linker descriptions name the public iOS runtime libraries.
# Full Xcode is still recommended for building normal apps with the iOS SDK.
cat > "$work/UIKit.tbd" <<'EOF'
--- !tapi-tbd
tbd-version: 4
targets: [ arm64-ios ]
install-name: /System/Library/Frameworks/UIKit.framework/UIKit
exports:
  - targets: [ arm64-ios ]
    objc-classes: [ UIColor, UILabel, UIResponder, UIViewController, UIWindow ]
    symbols: [ _UIApplicationMain ]
...
EOF
cat > "$work/CoreFoundation.tbd" <<'EOF'
--- !tapi-tbd
tbd-version: 4
targets: [ arm64-ios ]
install-name: /System/Library/Frameworks/CoreFoundation.framework/CoreFoundation
exports:
  - targets: [ arm64-ios ]
    symbols: [ ___CFConstantStringClassReference ]
...
EOF
cat > "$work/libobjc.tbd" <<'EOF'
--- !tapi-tbd
tbd-version: 4
targets: [ arm64-ios ]
install-name: /usr/lib/libobjc.A.dylib
exports:
  - targets: [ arm64-ios ]
    objc-classes: [ NSObject ]
    symbols: [ __objc_empty_cache, _objc_alloc, _objc_autoreleasePoolPop, _objc_autoreleasePoolPush, _objc_getProperty, _objc_msgSend, _objc_msgSendSuper2, _objc_opt_new, _objc_release, _objc_retainAutoreleasedReturnValue, _objc_setProperty_atomic, _objc_storeStrong ]
...
EOF
cat > "$work/libSystem.tbd" <<'EOF'
--- !tapi-tbd
tbd-version: 4
targets: [ arm64-ios ]
install-name: /usr/lib/libSystem.B.dylib
exports:
  - targets: [ arm64-ios ]
    symbols: [ dyld_stub_binder, _exit ]
...
EOF
xcrun clang -target arm64-apple-ios16.0 -fobjc-arc -fno-objc-msgsend-selector-stubs \
    -c samples/preview/main.m -o "$work/Preview.o"
xcrun ld -arch arm64 -platform_version ios 16.0 16.0 -no_adhoc_codesign \
    "$work/Preview.o" "$work/UIKit.tbd" "$work/CoreFoundation.tbd" "$work/libobjc.tbd" "$work/libSystem.tbd" \
    -o "$work/Payload/Preview.app/Preview"
(cd "$work"; /usr/bin/zip -Xqr Preview.ipa Payload)
mv "$work/Preview.ipa" "$out"
printf 'Unsigned QA IPA at %s\n' "$out"
