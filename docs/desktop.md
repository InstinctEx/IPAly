# IPAly for macOS

The native SwiftUI window uses the bundled Rust executable as its only signing, device and storage backend. No shell is used to pass filenames. The build targets the current Mac architecture and macOS 14 or newer. IPAly keeps the original bundle identifier `local.sideloader.ipa-inspect` for compatibility with existing installs.

## Build and launch

Install the Apple Command Line Tools, stable Rust and a standalone Python 3.12 for building the bundled local Anisette helper. Users of the packaged app need no Python installation. Follow [USB transport](usb.md) for additional tools.

```sh
desktop/build.sh
desktop/smoke.sh
open "target/release/IPAly.app"
```

To install IPAly permanently into `/Applications/IPAly.app` without leaving a duplicate copy in Spotlight:

```sh
desktop/install.sh
```

The default build uses an ad hoc local signature. For personal use without a paid Apple Developer membership, you can keep Keychain permissions stable across rebuilds by creating a free local **Code Signing** certificate in Keychain Access (*Certificate Assistant → Create a Certificate…*) or using your existing free `Apple Development` identity via `IPALY_SIGN_IDENTITY`:

```sh
IPALY_SIGN_IDENTITY="IPAly Local Signing" desktop/install.sh
```

Public binary distribution to other Macs still requires Developer ID signing and notarization. The smoke test checks the packaged executable using synthetic Share and Widget plists, a filename with punctuation, both registration policies, a missing input, and fake sign-in, verification, timeout, cancellation and credential-invalidation checks. Add `--scan` to exercise read-only USB and Keychain discovery, refresh listing and schedule status. This can initialize the protected recipe directory.

## Use

1. Drop an IPA or use **⌘O**. Open the info button for dependencies and warnings. IPAly keeps all extensions by default. Click the extension count to remove individual features or select **Use separate profiles**. Done recalculates the registration range and checks the retained IDs. Resolve blocking components before Start. With account signing and permission adaptation enabled, one shared profile is the default. Original bundle IDs are preserved unless you explicitly match an existing team-suffixed install.
2. Connect an unlocked iPhone over USB or select **This Mac**. IPAly watches for USB changes while the window is active. Check the destination before starting.
3. Click **Start** or press Return. Sign in when prompted. Select a team if needed. IPAly checks pairing and waits for **Trust** on your phone if required. New registrations and certificates require **Approve & Install**. For a matching development app, compare both builds and choose **Update** or **Approve & Update**. Apple device registration and USB pairing are independent. If the team has no matching device on file, registration requires approval even when the phone is paired.
4. Use **Settings** for [local profiles](sign.md), matching a previously installed team suffix, [custom libraries](sign.md#extension-and-library-compatibility), refresh options and **Open after install**. Mac apps open by default. To uninstall, quit the app and use **Manage installed Mac apps…**. IPAly rechecks the selected wrapper before moving it to the Trash. **Export IPA…** asks for the output and shows the bundle ID before account preparation. Matching a team suffix is update-only.
5. Enable **Save inputs for refresh** before installing to retain a private local copy. Enable **Renew profiles with Apple** separately for prepared account profiles. You can also allow paired Wi-Fi for later refreshes. Open **Saved apps → Refresh…** to review saved choices and optionally supply replacement profiles for that app, main first. A paused recipe may contain an older version. **Forget** removes its local data without uninstalling the app.
6. For automatic checks, put the app in its long-term location first and explicitly enable hourly checks in **Saved apps**. The user LaunchAgent can start immediately. Opted-in recipes request renewed profiles for existing registrations; installing automatically requires later expiry. Local profiles use a newer matching profile in Xcode's profile storage, or manual replacement for separate profiles. Disable checks before moving or deleting the app. If you already moved IPAly, use **Repair** in **Saved apps**.
7. Use **Sign in again** if the saved developer session is rejected or expired. If provider setup changed, sign out, review the selected provider and sign in again. Retry an interrupted sign-out after unlocking Keychain. Sign-out clears the local session and the selected provider’s Anisette state. Cached profiles, certificates, saved recipes and installed apps remain; see [refresh and retention](refresh.md).

## Saved apps

<img src="images/refresh.png" width="420" alt="A synthetic saved iPhone app with automatic checks enabled">

The clock opens **Saved apps**. **Refresh…** runs a manual refresh. **Disable** switches off scheduled checks for the Mac. See [refresh troubleshooting](refresh.md#check-a-refresh) for the distinction between signing again and extending expiry.

## Manual acceptance

Test with a self-built app and a test iPhone. Inspect a long identifier at the narrowest window size, navigate using the keyboard and VoiceOver, verify cancellation before signing, unplug before committing, and confirm an upgrade preserves app data. Verify expiry display, refreshed app launch and retained extensions on hardware. Check that removing an extension warns about its feature loss and that exporting leaves the source untouched. These checks are independent of CLI fixture coverage.

## Local builds and captures

Set `IPALY_SIGN_IDENTITY` to a trusted signing identity before running `desktop/build.sh` to sign the helpers and app consistently. The default ad hoc identity can change after a rebuild. macOS controls Keychain prompts and locked-session access.

Run test binaries directly. Never open staged app bundles through LaunchServices. For screenshots, use synthetic fixtures and terminate only the spawned process on exit, including when a modal sheet is open. Strip metadata, review the pixels and update the privacy checker’s digest before committing.
