# USB transport

`IPAly.app` bundles `idevice_id`, `ideviceinfo`, `idevicepair`, and `ideviceinstaller` along with their relocated `.dylib` dependencies inside `Contents/MacOS/` and `Contents/Frameworks/`, so packaged desktop users need no Homebrew installation. When running standalone `cargo run` CLI builds outside the app bundle, IPAly falls back to `/opt/homebrew/bin` and `/usr/local/bin` (`brew install libimobiledevice ideviceinstaller`). Building the app bundle from source requires those Homebrew packages at build time.

Connect the iPhone with a data cable and unlock it. Initial discovery uses USB only and skips automatic pairing. If the device name is unavailable, the target can still be selected by identifier. Click **Start** to validate pairing. IPAly requests pairing when needed and waits up to a minute for you to tap **Trust**. The app leaves pairing records with the system. It never writes a pairing file to the phone.

A signed private IPA goes through a bundle lookup before transfer. IPAly checks for an exact match among user apps, requires a development signature and shows the installed build for approval. The phone must still report the reviewed ID and build before an in-place upgrade. A changed target stops the operation. A failed operation never triggers removal or an automatic retry. On timeout, check the device before taking further action. Transfer and installation share one command. Completion means the installer reported success, not that launch or data preservation was verified.

Saved refreshes can opt in to an existing Wi-Fi pairing. USB takes priority. Refresh requires the original bundle ID and build number and never falls back to fresh installation. Pairing validation and a read-only check of the installed build and signing metadata passed over Wi-Fi with USB disconnected. A wireless transfer and expiry change still need testing.

## Devices and transfer progress

The desktop listens for IOKit USB attach and detach notifications. It rechecks the list on activation and when settings close. A slower polling loop is used only if notification registration fails. While the app is running, a wake or Apple USB attachment can also request a check from an already enabled, healthy refresh job. The scheduler still applies the existing device, authorization, pause and 48-hour rules.

Choose **Settings → Installation → Installed development apps…** to see recognized development signatures on the selected paired phone. The CLI equivalent is `ipaly installed-apps "$UDID"`. This list shows bundle IDs, builds and the signer class across all teams. The count cannot determine free-account slots. No signing certificate names or app data are collected for display. Keep the output private.

During a manual phone install or refresh, **Cancel** remains available through signing. The desktop and helper synchronize immediately before pausing a saved recipe and attempting transfer. A cancellation at this point leaves the installed app and saved recipe alone. Resources already approved on the Apple Account may remain. Once the desktop authorizes the transfer, cancellation is unavailable until the installer finishes.

The status area shows the transfer stage and percentages when the device tool reports them. The percentages belong to that stage. IPAly never estimates progress from elapsed time. The helper limits app listing output to 32 MiB and other commands to 512 KiB. Only a fixed stage name and bounded percentage are forwarded for display.

## Design evidence

- [iloader device discovery](https://github.com/nab138/iloader/blob/v2.4.5/src-tauri/src/device.rs) uses usbmuxd and separates pairing from initial enumeration. [Its installation flow](https://github.com/nab138/iloader/blob/v2.4.5/src-tauri/src/sideload.rs) hands installation to its sideloader.
- [Impactor's device adapter](https://github.com/khcrysalis/Impactor/blob/HEAD/crates/plume_utils/src/device.rs) checks installed bundles with Installation Proxy and delegates package upload and installation to idevice.
- This adapter uses the same device services through [ideviceinstaller 1.2.0](https://github.com/libimobiledevice/ideviceinstaller/blob/1.2.0/src/ideviceinstaller.c). This keeps account management and transport independent, at the cost of a Homebrew dependency and progress reporting limited to the events the tool emits. [Simple device queries](https://github.com/libimobiledevice/libimobiledevice/blob/1.4.0/tools/ideviceinfo.c) avoid auto-pairing at discovery.

## Native transport evaluation

The [Rust idevice library](https://docs.rs/idevice/latest/idevice/) offers separate usbmuxd, AFC and Installation Proxy features. An in-process adapter could remove the Homebrew executables and count bytes during upload. It would also take on pairing, transport errors, app staging, cleanup and completion reporting. The current build keeps the existing system pairing workflow and device-tested upgrade path. No new transport dependency ships in this build.

Before switching adapters, compare read-only inventories and exact signer and entitlement lookups on a paired test phone. Then test explicit pairing, disconnection during upload, temporary file cleanup, upgrade with a saved marker, profile renewal and paired Wi-Fi. Reject a changed build before committing an upgrade. Never fall back to another installer after a transfer with an uncertain result.

## Acceptance checks

Run `cargo test --lib usb::` for fake-device tests and `desktop/scripts/transfer-smoke.sh` to test the GUI control pipe with a synthetic installer. On an authorized test phone, record macOS and iOS versions and the initial registration count. Install a self-built app, launch it, store a marker, sign a new build with the same team and bundle ID and upgrade. Reopen, verify the marker and compare registrations. Repeat with the Share and Widget fixture and check both extensions separately. Disconnect before transfer to confirm a safe stop. Never commit device identifiers, pairing data or profiles.

Read-only tool smoke check on macOS 27.2.1 with libimobiledevice 1.4.0 and ideviceinstaller 1.2.0 detected one USB iPhone running iOS 27.2 and subsequently no USB devices. Later phone testing confirmed installation, launch, in-place update, Photos sharing and login continuity after a manual refresh. First-time pairing and unattended renewal still need separate tests.
