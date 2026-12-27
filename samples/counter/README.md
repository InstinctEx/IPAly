# Counter for iPhone

Build this small iOS 16+ app with full Xcode and the iPhoneOS SDK. The script creates an unsigned device IPA and a separate unsigned arm64 library. It makes no account or device changes. From the repository root, replace the example ID with a unique ID you control and keep it for both builds.

```sh
export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
id=com.yourname.counter
samples/counter/build.sh "$id" 1
samples/counter/build.sh "$id" 2
cargo run -- inspect "samples/counter/build/$id-1/Counter.ipa"
open samples/counter/build
```

Each output folder contains Counter.ipa and Example.dylib. The app weak-links the library at build time using `@rpath/Example.dylib` and searches `@executable_path/Frameworks`. The library is deliberately absent from the source IPA. The build script checks the weak reference with otool and refuses to overwrite an existing output folder.

## Acceptance on your test phone

1. Record the Mac and iOS versions and initial App ID count if available. Connect and unlock your test iPhone. Select it in the desktop app and pair if needed.
2. Drop build 1 into the app. Keep main-only signing. Use Apple Account signing or supply a matching development profile and Keychain identity. Review any new registrations before approval. Leave custom libraries empty. Review the bundle ID and team, install and launch.
3. Expect **Build 1** and **No library loaded**. Tap Add one three times. Background and reopen the app to verify three saved taps.
4. Drop build 2 into the app. Keep the same team, profile and ID. Select its Example.dylib under Custom libraries. Export to a new IPA and inspect the export. Expect one embedded library at Payload/Counter.app/Frameworks/Example.dylib. Reinspect the original and expect zero.
5. Install build 2 with the same library selection over build 1 without deleting it. Launch and verify **Build 2**, **Example.dylib loaded** and the saved value of three. Check the registration count again. A successful export alone does not demonstrate a working upgrade.
6. Copy Example.dylib to Renamed.dylib and select only that copy for export. IPAly should use its internal name, Example.dylib. For a negative test, select both files together. IPAly should reject the duplicate destination before signing.

Keep signed exports, profiles and device identifiers outside version control.
