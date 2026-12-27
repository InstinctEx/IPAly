<div align="center">
  <img src="docs/images/icon.png" width="112" alt="">
  <h1>IPAly</h1>
  <p><strong>Sideload your iOS builds from a Mac.</strong></p>
  <p>Install on iPhone or Apple silicon, update in place and refresh saved iPhone apps from your Mac.</p>
  <p><a href="#download-and-run">Download and run</a> · <a href="#build-from-source">Build from source</a> · <a href="docs/desktop.md">Desktop guide</a> · <a href="#refresh-an-iphone-app">Refresh</a> · <a href="docs/cli.md">CLI</a> · <a href="docs/privacy.md">Privacy</a> · <a href="SECURITY.md">Security</a></p>
</div>

IPAly is an experimental macOS 14+ app for unencrypted arm64 iOS builds you own or have permission to modify. You can inspect a build offline. To sign it, use an existing Apple Development identity and compatible profiles or sign in through an unofficial Apple Account integration. Running an iOS app on the Mac requires Apple silicon.

> **Before signing in**, review the [authentication providers](docs/providers.md). The desktop defaults to StikStore, a third party that receives your IP address and virtual device authentication data. Select **Local (private)** to generate that data on your Mac. Local still contacts Apple and downloads about 280 MB on first use.

<p align="center"><img src="docs/images/iphone.png" width="480" alt="IPAly ready to install Daybreak on a test iPhone with two extensions kept under one App ID"></p>

<p align="center"><em>All screenshots use demo apps, accounts and devices.</em></p>

## Drop an IPA and click Start

1. **Drop an IPA** or press **⌘O**. Leave **Extensions** as shown to keep everything under one App ID, or click the count to change the selection.
2. **Connect your unlocked iPhone** over USB. IPAly selects a single connected phone automatically. Check the destination if you have multiple devices or want **This Mac**.
3. **Click Start** or press Return. If prompted, sign in through the app and trust the connected Mac on your phone. Review the team, final bundle ID, build and permissions. IPAly asks for approval before creating a certificate, registering a device or adding App IDs.

IPAly signs a temporary copy. Reopen the IPA if it changes after inspection. If the selected profiles change or remove permissions, review the affected components before signing. Previously approved account changes remain if you cancel.

**Export IPA…** shows the final bundle ID before account work. Turn off **Match installed team suffix** to export. The matched identity is reserved for in-place phone updates. No companion app takes up a slot on your iPhone.

## Update a sideloaded app

Drop the newer IPA, select the same Apple team and click **Start**. IPAly looks for the exact development app identifier on the phone. **IPAly keeps the IPA’s original bundle ID by default.** Apple must allow your team to sign that ID. A different ID would create a separate installation.

If your current copy uses a team suffix, open **Settings → Match installed team suffix** after selecting the IPA and iPhone. This only targets an existing matching app. Opening another IPA resets the choice. Saved refreshes keep the reviewed ID.

Both local profiles and Apple Account signing check the installed build and its owner. Check the installed and selected builds before clicking **Update** or **Approve & Update**. If the screen offers a new installation when you expected an update, cancel and check your account and IPA. Custom bundle names may differ. IPAly never uninstalls an app to retry. Data retention and sign-in depend on iOS, the app and its entitlements.

IPAly checks the installed app’s signing identity and login storage before updates and refreshes. If the new profile cannot retain access, refresh stops. Only a manual update can accept a possible sign-out. This does not recover previous sessions or prevent an app from expiring them. [How Keychain access works](docs/sign.md#login-storage)

## Refresh an iPhone app

<img align="right" width="42%" src="docs/images/refresh.png" alt="Saved apps showing Daybreak, Apple Account renewal, its expiry date and the Refresh button">

1. Before installing or updating, open **Settings → Installation**. Turn on **Save inputs for refresh**. After selecting the device, team and extensions, enable **Renew profiles with Apple** for account renewal. Paired Wi-Fi is optional. If you request Apple renewal before signing in, confirm it for the selected account and team when you start.
2. Open **Saved apps** with the clock button. Check the bundle ID, build and expiry. Choose **Refresh…** to review that app’s settings and any replacement profiles before continuing.
3. For automatic checks, click **Enable** next to **Hourly background refresh**. If it says **Disable**, checks are already on.

**Saved apps** shows the last background check and offers **Repair** if the helper moved. Keep the Mac awake and the phone reachable. Checks run on activation of the job, at login and hourly. The scheduler attempts renewal during the final 48 hours. A direct renewal stops before reinstalling if Apple returns the same expiry. Compare expiry dates before relying on an unattended refresh.

[Refresh setup, troubleshooting and local data](docs/refresh.md)

<br clear="right">

## Know the App ID cost

For an app with Share and Widget extensions, the default account workflow keeps both and requests one App ID. If the registration already exists, it can reuse it. IPAly never switches to extra registrations automatically.

| Choice | Potential new IDs | Bundles included |
| --- | ---: | --- |
| Default | 0–1 | Main app and all extensions |
| Remove all | 0–1 | Main app only |
| Use separate profiles | 0–3 | Main app, Share and Widget |

iOS may reject a shared profile or prevent an extension from running. Keeping an extension preserves its files. Each feature still needs testing on the device.

For apps signed by another team, IPAly adapts unsupported permissions without automatically renaming the app. Shared login, push notifications and other features may fail. A valid signature alone cannot guarantee launch.

Frameworks and linked libraries use no additional App IDs. The offline estimate cannot tell how many registrations or active app slots remain.

## Keep logins and extension data

Update the installed copy in place with the same team, App ID prefix and bundle ID. IPAly preserves the installed app’s default Keychain group and checks access again on refresh. Keep **Adapt unsupported permissions** enabled to match shared Keychain requests between the app and its extensions.

If an extension needs shared storage, **Settings → Set up the app’s shared group** lets you review the group and affected App IDs before changing your account. Shared files and preferences require the same registered App Group in the participating profiles. For team-suffixed updates IPAly also checks for the corresponding team-suffixed App Group. IPAly cannot grant the original publisher’s permissions or restore expired sessions. See [login storage](docs/sign.md#login-storage) for details.

**If Photos says you’re signed out**, open the main app and confirm the account, then retry **Photos → Share**. Keep the Share extension selected. Leave **Allow this update even if it may sign me out** off to stop an update that would drop protected storage access. [What worked on iPhone](docs/sign.md#iphone-sharing-test)

## Add a custom library

Choose **Settings → Custom libraries → Add…**, select your `.dylib`, then click **Start**. IPAly uses the library’s internal name, so you can leave the downloaded filename alone. It reuses an existing link or adds one before signing the working copy. Your original IPA stays unchanged.

With permission adaptation enabled, **Settings → App identity and debugging** lets you rename the staged app or opt into debugger access if the profile allows it. Leave the suffix empty for normal updates. A suffix creates a separate copy with its own data.

**Account resources…** lists App IDs and development certificates. Revoking a certificate can stop other apps from launching. For a read-only view of development apps on the phone, use **Settings → Installed development apps…**.

Only add code you trust. It runs inside the app and can access its data. See [signing details](docs/sign.md) for supported formats.

## Run an iOS app on your Mac

<img align="right" width="46%" src="docs/images/mac.png" alt="IPAly in light mode with This Mac selected">

**This Mac** checks the development profile against the Mac’s provisioning identifier. IPAly installs a signed wrapper in `/Applications/iOS` and opens it by default. In Settings, turn off **Open after install** to launch it later.

Quit the Mac app before updating it. IPAly asks before replacing a matching signed wrapper. To remove it, select **This Mac → Settings → Manage installed Mac apps…** and confirm **Move to Trash**. You can also move the outer app to the Trash in Finder.

The [Preview sample](samples/preview/README.md) was built with Command Line Tools, signed with a development profile and launched on Apple silicon. Other builds depend on their capabilities and profiles.

<br clear="right">

## Download and run

Requires **macOS 14 or newer** on Apple silicon (`arm64`). **No Homebrew, Docker, Python, or Xcode installation is required** — USB device tools (`libimobiledevice` + `ideviceinstaller`) and the local Anisette helper are bundled inside `IPAly.app`.

1. Download `IPAly-0.1.0-arm64-local.zip` from [GitHub Releases](https://github.com/InstinctEx/IPAly/releases).
2. Unzip it and drag **`IPAly.app`** into **`/Applications`**.
3. **First launch (no paid Apple Developer ID):** Because IPAly is ad-hoc signed rather than Apple-notarized, macOS Gatekeeper blocks downloaded copies on first launch ("app is damaged" or "cannot be verified"). Clear the download quarantine flag once in Terminal:

```sh
xattr -dr com.apple.quarantine /Applications/IPAly.app
open /Applications/IPAly.app
```

Alternatively, double-click `IPAly.app`, click **Done** on the Gatekeeper dialog, then open **System Settings → Privacy & Security** and click **Open Anyway**.

> **Optional checksum check:** Download the matching `.sha256` file and run `shasum -a 256 -c IPAly-0.1.0-arm64-local.zip.sha256` before unzipping.

## Build from source

To build locally on macOS 14+ with Apple Command Line Tools, stable Rust, and Homebrew (build-time dependencies only):

```sh
brew install uv libimobiledevice ideviceinstaller
uv python install 3.12
desktop/install.sh
```

`desktop/install.sh` builds `IPAly.app` (bundling the USB tools and local Anisette helper), runs smoke tests, installs cleanly into `/Applications/IPAly.app`, and removes the staging build so Spotlight only shows one copy. Use `desktop/build.sh` to build into `target/release/IPAly.app` without installing, or `desktop/release.sh` to package a local ZIP and SHA-256 checksum. Full Xcode is only required for the [Counter sample](samples/counter/README.md) and legacy Xcode provisioning.

<details>
<summary><strong>Try an offline inspection from the terminal</strong></summary>

```sh
samples/preview/build.sh target/qa/Demo.ipa
cargo run -- inspect target/qa/Demo.ipa
cargo run -- plan target/qa/Demo.ipa --json
```

[CLI reference and archive limits](docs/cli.md)

</details>

## Account and privacy

- IPAly sends account authentication requests to Apple and stores the developer session and provider state in Keychain. Passwords and verification codes are transient. macOS may ask for Keychain access. Check which app is requesting it.
- [Saving an iPhone app](docs/refresh.md) retains local copies of the IPA, profiles and chosen libraries along with device and signing metadata. These files have user-only access and no separate encryption. Hourly checks require separate activation.
- Signing out leaves cached profiles and saved apps on disk. **Forget** deletes that app’s saved inputs and leaves the installed app on the phone. Keep account screens, command output and signing files out of issue reports. See [security reporting](SECURITY.md).

## Verification status

| Workflow | Evidence |
| --- | --- |
| IPA inspection, registration planning and signing checks | Synthetic Rust fixtures and desktop smoke tests |
| Mac export, installation and replacement | The exported Preview signature verified. Builds 1 and 2 launched on Apple silicon. A stale replacement approval was rejected. The desktop moved the test wrapper to Trash. |
| iPhone update, Photos sharing and manual refresh | An earlier in-place update retained sign-in. Sharing worked after matching an App Group. The app opened after a manual refresh. The expiry change was not measured. |
| Paired Wi-Fi | Pairing and read-only checks of the installed build, team and shared storage passed with USB disconnected. |
| Background checks | Hourly background refresh ran and verified from `/Applications/IPAly.app`. |
| Account and deployment | Real **Local (private)** sign-in and **Account resources…** lookup succeeded. USB tools (`libimobiledevice` + `ideviceinstaller`) are bundled inside `IPAly.app` with zero Homebrew runtime dependencies. |

These observations cover one iPhone setup. No third-party IPA, login or provisioning profile is included.

## Verify

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
swiftc -typecheck desktop/*.swift
desktop/release.sh
desktop/smoke.sh --scan
python3 scripts/privacy-check.py --source-only
```

The smoke test uses synthetic accounts. `--scan` also reads local device, signing and saved-app status. For a publication review, run the [full privacy checks](docs/privacy.md#private-repository-checks) from a clean checkout, including commit metadata and history.

## Under the hood

SwiftUI hosts the desktop. Rust handles inspection, signing, provisioning and device operations. Read the [architecture notes](docs/architecture.md), [signing rules](docs/sign.md), [USB setup](docs/usb.md) and [privacy checks](docs/privacy.md).

IPAly adapts the Mac wrapper layout from [Impactor](desktop/Impactor-LICENSE.txt), uses an [isideload authentication subset](vendor/isideload-auth/README.md) and bundles a local helper built from [os-findmy-e](backend/mac_adi/README.md). The source tree contains their licenses. The local app and ZIP include the Impactor license in Resources and the other two licenses, helper sources, build dependency inventory and collected license texts in Resources/Notices. See [packaging checks](docs/cli.md#local-packaging) before redistribution.
