# USB transport

On the Mac run `brew install libimobiledevice ideviceinstaller`. The app looks in /opt/homebrew/bin and /usr/local/bin. Use ideviceinstaller 1.2.0 or a compatible version with subcommands. The tools are external dependencies. No upstream implementation is vendored.

Connect the iPhone with a data cable and unlock it. Initial discovery uses USB only and skips automatic pairing. If the device name is unavailable, the target can still be selected by identifier. Click **Start** to validate pairing. IPAly requests pairing when needed and waits up to a minute for you to tap **Trust**. The app leaves pairing records with the system. It never writes a pairing file to the phone.

A signed private IPA goes through a bundle lookup before transfer. IPAly checks for an exact match among user apps, requires a development signature and shows the installed build for approval. The phone must still report the reviewed ID and build before an in-place upgrade. A changed target stops the operation. A failed operation never triggers removal or an automatic retry. On timeout, check the device before taking further action. Transfer and installation share one command. Completion means the installer reported success, not that launch or data preservation was verified.

Saved refreshes can opt in to an existing Wi-Fi pairing. USB takes priority. Refresh requires the original bundle ID and build number and never falls back to fresh installation. Wireless behavior still needs hardware testing.

## Design evidence

- [iloader device discovery](https://github.com/nab138/iloader/blob/v2.4.5/src-tauri/src/device.rs) uses usbmuxd and separates pairing from initial enumeration. [Its installation flow](https://github.com/nab138/iloader/blob/v2.4.5/src-tauri/src/sideload.rs) hands installation to its sideloader.
- [Impactor's device adapter](https://github.com/khcrysalis/Impactor/blob/HEAD/crates/plume_utils/src/device.rs) checks installed bundles with Installation Proxy and delegates package upload and installation to idevice.
- This adapter uses the same device services through [ideviceinstaller 1.2.0](https://github.com/libimobiledevice/ideviceinstaller/blob/1.2.0/src/ideviceinstaller.c). This keeps account management and transport independent, at the cost of a Homebrew dependency and combined transfer and installation progress. [Simple device queries](https://github.com/libimobiledevice/libimobiledevice/blob/1.4.0/tools/ideviceinfo.c) avoid auto-pairing at discovery.

## Acceptance checks

Run `cargo test --lib usb::` for fake-device tests. On an authorized test phone, record macOS and iOS versions and the initial registration count. Install a self-built app, launch it, store a marker, sign a new build with the same team and bundle ID and upgrade. Reopen, verify the marker and compare registrations. Repeat with the Share and Widget fixture and check both extensions separately. Disconnect before transfer to confirm a safe stop. Never commit device identifiers, pairing data or profiles.

Read-only tool smoke check on macOS 27.2.1 with libimobiledevice 1.4.0 and ideviceinstaller 1.2.0 detected one USB iPhone running iOS 27.2 and subsequently no USB devices. Later phone testing confirmed installation, launch, in-place update, Photos sharing and login continuity after a manual refresh. First-time pairing and unattended renewal still need separate tests.
