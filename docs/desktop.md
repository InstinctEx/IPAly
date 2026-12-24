# IPAly for macOS

The native SwiftUI window uses the bundled Rust executable as its only signing, device and storage backend. No shell is used to pass filenames. The build targets the current Mac architecture and macOS 14 or newer. IPAly keeps the original bundle identifier `local.sideloader.ipa-inspect` for compatibility with existing installs.

## Build and launch

Install the Apple Command Line Tools, stable Rust and a standalone Python 3.12 for building the bundled local Anisette helper. Users of the packaged app need no Python installation. Follow [USB transport](usb.md) for additional tools.

```sh
desktop/build.sh
desktop/smoke.sh
open "target/release/IPAly.app"
```

The script verifies an ad hoc local signature. Distribution still requires Developer ID signing and notarization. The smoke test checks the packaged executable using synthetic Share and Widget plists, a filename with punctuation, both registration policies, a missing input, and fake sign-in, verification, timeout, cancellation and credential-invalidation checks. Add `--scan` to exercise read-only USB and Keychain discovery, refresh listing and schedule status. This can initialize the protected recipe directory.

## Use

1. Drag one local IPA onto the drop area or use **⌘O**. Inspect the ID estimate, extension warnings and dependencies. Choosing **Remove selected** shows a toggle for each extension. Checked extensions are stripped from the staged copy. Separate profiles changes only the preview until you supply matching profiles.
2. Select **iPhone** or, on Apple silicon, **This Mac**. For the phone, connect and unlock it. Use **⌘R** to rescan. Select the destination and choose **Pair** if required. Trust the Mac on the device.
3. Sign in, select your team if necessary, then choose **Sideload** or press **⌘Return**. With [local profiles](sign.md), select your identity and add the main profile first. A new certificate, device registration or App ID requires **Approve & Sideload**. Profile checks, signing and installation then run automatically. iPhone installs may update an existing app.
4. **Open after install** launches a new Mac app by default. Existing apps in `/Applications/iOS` are protected. To uninstall, quit the installed app and move its outer .app bundle to the Trash. To save a signed archive, choose **Export IPA…**. **Show export** reveals the result.
5. Enable **Save inputs for refresh** before installing to retain a private local copy. Enable **Renew profiles with Apple** separately for prepared account profiles. You can also allow paired Wi-Fi for later refreshes. Open **Saved apps** to refresh manually with optional replacement profiles, main first. A paused recipe may contain an older version. **Forget** removes its local data without uninstalling the app.
6. For automatic checks, put the app in its long-term location first and explicitly enable hourly checks in **Saved apps**. The user LaunchAgent can start immediately. Opted-in recipes request renewed profiles for existing registrations; installing automatically requires later expiry. Local profiles use a newer matching profile in Xcode's profile storage, or manual replacement for separate profiles. Disable checks before moving or deleting the app.
7. Use **Sign in again** if the saved developer session is rejected or expired. Signing out clears the local session and Anisette state from Keychain. Cached profiles, certificates, saved recipes and installed apps remain; see [refresh and retention](refresh.md).

## Manual acceptance

Test with a self-built app and a test iPhone. Inspect a long identifier at the narrowest window size, navigate using the keyboard and VoiceOver, verify cancellation before signing, unplug before committing, and confirm an upgrade preserves app data. Verify expiry display, refreshed app launch and retained extensions on hardware. Check that removing an extension warns about its feature loss and that exporting leaves the source untouched. These checks are independent of CLI fixture coverage.
