<div align="center">
  <img src="docs/images/icon.png" width="112" alt="">
  <h1>IPAly</h1>
  <p><strong>Sideload your iOS builds from a Mac.</strong></p>
  <p>Install on iPhone or Apple silicon, update in place and refresh saved iPhone apps from your Mac.</p>
  <p><a href="#build-and-run">Build and run</a> · <a href="docs/desktop.md">Desktop guide</a> · <a href="#refresh-an-iphone-app">Refresh</a> · <a href="docs/cli.md">CLI</a> · <a href="docs/privacy.md">Privacy</a></p>
</div>

<p align="center"><img src="docs/images/iphone.png" width="480" alt="IPAly ready to install Daybreak on a test iPhone with two extensions kept under one App ID"></p>

<p align="center"><em>All screenshots use demo apps, accounts and devices.</em></p>

## Drop an IPA and click Start

1. **Drop an IPA** or press **⌘O**. Leave **Extensions** as shown to keep everything under one App ID, or click the count to change the selection.
2. **Connect your unlocked iPhone** over USB. IPAly selects a single connected phone automatically. Check the destination if you have multiple devices or want **This Mac**.
3. **Click Start** or press Return. Sign in if prompted and tap **Trust** on your phone if asked. IPAly reuses existing resources and asks for approval before creating a certificate, registering a device or adding App IDs.

IPAly signs a temporary copy. **Export IPA…** saves a signed archive separately. No companion app takes up a slot on your iPhone.

## Update a sideloaded app

Drop the newer IPA, select the same Apple team and click **Start**. IPAly looks for the exact development app identifier on the phone. **IPAly keeps the IPA’s original bundle ID by default.** Apple must allow your team to sign that ID. A different ID would create a separate installation.

If your current copy uses a team suffix, open **Settings → Match installed team suffix** after selecting the IPA and iPhone. This only targets an existing matching app. Opening another IPA resets the choice. Saved refreshes keep the reviewed ID.

Check the installed and selected builds before clicking **Update** or **Approve & Update**. If the screen offers a new installation when you expected an update, cancel and check your account and IPA. Custom bundle names may differ. IPAly never uninstalls an app to retry. Data retention and sign-in depend on iOS, the app and its entitlements.

IPAly checks the installed app’s signing identity and login storage before updates and refreshes. If the new profile cannot retain access, refresh stops. Only a manual update can accept a possible sign-out. This does not recover previous sessions or prevent an app from expiring them. [How Keychain access works](docs/sign.md#login-storage)

## Refresh an iPhone app

<img align="right" width="42%" src="docs/images/refresh.png" alt="Saved apps showing Daybreak, Apple Account renewal, its expiry date and the Refresh button">

1. Before installing or updating, open **Settings → Installation**. Turn on **Save inputs for refresh**. After selecting the device, team and extensions, enable **Renew profiles with Apple** for account renewal. Paired Wi-Fi is optional.
2. Open **Saved apps** with the clock button. Check the bundle ID and expiry. Choose **Refresh…** to run it now.
3. For automatic checks, click **Enable** next to **Hourly background refresh**. If it says **Disable**, checks are already on.

**Saved apps** shows the last background check and offers **Repair** if the helper moved. Keep the Mac awake and the phone reachable. The scheduler checks at login and hourly, and attempts renewal during the final 48 hours. A direct renewal stops before reinstalling if Apple returns the same expiry.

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

The [Preview sample](samples/preview/README.md) was signed, installed and launched on Apple silicon using the Command Line Tools. Other builds depend on their capabilities and profiles.

<br clear="right">

## Build and run

Use macOS 14 or newer with Apple Command Line Tools, stable Rust and Homebrew. The build uses a standalone Python 3.12 to bundle the local authentication helper.

```sh
brew install uv libimobiledevice ideviceinstaller
uv python install 3.12
desktop/build.sh
open "target/release/IPAly.app"
```

The regular desktop workflow needs neither full Xcode nor Docker. Full Xcode is required for the [Counter sample](samples/counter/README.md) and legacy Xcode provisioning. Build a local ZIP with `desktop/release.sh`.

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

- Use an unencrypted arm64 iOS build you own or have permission to modify. The signer checks profile coverage, expiration and requested entitlements.
- Apple Account sign-in uses an unofficial integration. IPAly stores the developer session and authentication state in Keychain. Passwords and verification codes are transient. macOS may still ask for Keychain access.
- The default **StikStore** provider receives your IP address and virtual device authentication data. Select **Local (private)** to generate that data on your Mac. First use downloads about 280 MB from Apple. [Provider details](docs/providers.md)
- [iPhone refresh](docs/refresh.md) is opt-in. Saved recipes include local copies of the IPA and profiles. Hourly checks require separate activation.

## Verification status

| Workflow | Evidence |
| --- | --- |
| IPA inspection, registration planning and signing checks | Synthetic Rust fixtures and desktop smoke tests |
| Mac installation | The project’s Preview sample launched via the Rust installer. The streamlined desktop flow uses a simulated account in tests. |
| iPhone install and in-place update | Instagram launched with nine extensions retained. An in-place update preserved the signed-in accounts. |
| Photos → Share | Worked after matching the team-suffixed App Group. During that update, Instagram reported signing back in via iCloud Keychain. |
| Manual refresh | The tester remained signed in after **Refresh…**. The resulting expiry was not recorded. |
| Scheduled refresh, Wi-Fi renewal and the other extensions | Awaiting individual device tests. |

These observations cover one iPhone setup. No third-party IPA, login or provisioning profile is included.

## Verify

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
swiftc -typecheck desktop/*.swift
desktop/release.sh
desktop/smoke.sh --scan
python3 scripts/privacy-check.py --source-only
```

## Under the hood

SwiftUI hosts the desktop. Rust handles inspection, signing, provisioning and device operations. Read the [architecture notes](docs/architecture.md), [signing rules](docs/sign.md), [USB setup](docs/usb.md) and [privacy checks](docs/privacy.md).

IPAly adapts the Mac wrapper layout from [Impactor](desktop/Impactor-LICENSE.txt), uses an [isideload authentication subset](vendor/isideload-auth/README.md) and bundles a local helper built from [os-findmy-e](backend/mac_adi/README.md). Their notices and licenses are included.
