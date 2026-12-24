<div align="center">
  <img src="docs/images/icon.png" width="112" alt="">
  <h1>IPAly</h1>
  <p><strong>Sideload your iOS builds from a Mac.</strong></p>
  <p>Inspect an IPA, see which App IDs it needs, then sign and install it on an iPhone or Apple silicon Mac.</p>
  <p><a href="#build-and-run">Build and run</a> · <a href="docs/desktop.md">Desktop guide</a> · <a href="docs/cli.md">CLI</a> · <a href="docs/privacy.md">Privacy</a></p>
</div>

![IPAly in dark mode showing an iPhone app with Share and Widget extensions and three candidate App IDs](docs/images/iphone.png)

*The SwiftUI window with a synthetic app, account and test device. Screenshots use demo data throughout.*

## Drop an IPA and click Sideload

1. **Drop a file** or press **⌘O**. IPAly reads the bundle ID, version, extensions and libraries locally. You can inspect an app without signing in.
2. **Choose the destination.** Connect an unlocked iPhone over USB or select **This Mac** on Apple silicon. Sign in with an Apple Account, or use a local development identity and profiles.
3. **Click Sideload** or press **⌘Return**. IPAly reuses matching registrations and profiles. If Apple needs a new App ID, device registration or certificate, a single sheet lists the changes for approval.

IPAly signs a working copy and preserves your original IPA. Choose **Export IPA…** to save a signed archive. No companion app takes up a slot on your iPhone.

## Know the App ID cost

For an app with Share and Widget extensions, the choice looks like this.

| Signing choice | Potential new IDs | What happens to the extensions |
| --- | ---: | --- |
| Main only · default | 0–1 | Both need coverage from the main profile. An exact parent ID cannot cover child IDs. |
| Remove selected · both checked | 0–1 | The working copy loses Share and Widget. |
| Separate profiles | 0–3 | IPAly checks all three registrations and signs each bundle with its own profile. |

Frameworks and linked libraries use no additional App IDs. The offline estimate cannot tell how many registrations or active app slots remain.

## Run an iOS app on your Mac

<img align="right" width="46%" src="docs/images/mac.png" alt="IPAly in light mode with This Mac and Open after install selected">

**This Mac** checks the development profile against the Mac’s provisioning identifier. IPAly installs a signed wrapper in `/Applications/iOS` and opens it by default. Turn off **Open after install** to launch it later.

Existing Mac apps are protected. To uninstall one, quit it, open that folder in Finder with **⇧⌘G**, then move the outer app to the Trash.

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
| iPhone installation, upgrades and automatic renewal | Implemented, awaiting live device verification |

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
