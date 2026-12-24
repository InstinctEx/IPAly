# IPAly command line

## CLI signing

```sh
cargo run -- devices
cargo run -- identities
cargo run -- preflight sample.ipa --identity "$IDENTITY" --profile "$PROFILE" --device "$UDID"
```

Review the device, profile team, bundle ID, options and expiration. Pass the returned digest as `--confirm "$DIGEST"` to `install` or `export` with the same arguments. Export requires `--output new.ipa` and refuses to replace existing files. Omit the device at both steps for offline export. For **This Mac**, use `--mac` for account preview, account prepare, preflight and either install or export. For iPhone installation, use a paired device and optionally add `--remember` for local refresh storage. Use `--wifi-refresh` at both steps to permit a paired Wi-Fi fallback for refresh. With an established direct developer session, use `--auto-renew` at both steps to permit profile renewal for the saved identity, team, device and exact App IDs. Hourly checks require a separate `schedule enable` command.

For separate profiles use `--mode separate-profiles` and repeat `--profile`, main first. In main-only mode use `--remove-extension Payload/Example.app/PlugIns/Widget.appex` for individual removals or `--remove-extensions` for all. Repeat `--library` for trusted libraries already linked at build time. Preparation accepts up to 4 GiB of payload and 2 GiB per file. See `cargo run -- --help` for all commands.

## Local packaging

`desktop/release.sh` creates a locally signed ZIP and SHA-256 checksum in target/release. It verifies the extracted copy. Developer ID signing and submission to Apple are a separate explicit release operation using `--submit-for-notarization`, DEVELOPER_ID and NOTARY_PROFILE. After notarization, `desktop/cask.sh HTTPS_RELEASE_DIRECTORY` emits a cask for review. These publication steps are unverified and nothing is published automatically.

## Offline inspection

Use stable Rust with Cargo. If rustup is installed but unavailable in this shell, run `source "$HOME/.cargo/env"`. The first build may download dependencies. Replace sample.ipa with your own file. Tests generate their own inputs.

```sh
cargo run -- inspect sample.ipa
cargo run -- plan sample.ipa
cargo run -- plan sample.ipa --mode main-only --json
cargo run -- plan sample.ipa --mode separate-profiles --json
```

Both commands read the archive in place without extracting files, logging in, signing or contacting Apple. Add `--json` to either command for an inventory, optional plan and inspection time in milliseconds. Errors go to stderr with nonzero exit status.

For Example with Share, Widget and one framework, selected lines of the default plan look like this.

```text
App                  Example (org.example.app)
Extensions           2
  Extension          Share (org.example.app.share)
  Extension          Widget (org.example.app.widget)
Frameworks           1
Signing mode         Main bundle only
IDs requested        org.example.app
New registrations    0–1, pending account lookup
Remaining capacity   unknown
Warning              Share may have reduced functionality with the main profile
Warning              Widget may have reduced functionality with the main profile
```

Separate profiles lists all three IDs and estimates 0–3 new registrations. Existing registrations could be reusable. Frameworks and dylibs add no IDs. The preview excludes nested apps and unrecognized plug-ins. It cannot verify capabilities, signatures, active slots, registration availability or expiry. Missing fields appear as null in JSON. A missing, malformed or repeated required ID makes the upper bound unknown. The plan is deterministic for the same inventory and mode. Timing varies.

## Scope and limits

The inspector expects one Payload/*.app and recognizes direct PlugIns/*.appex extensions. It reads XML and binary Info.plist files and inventories embedded code by path. It checks ZIP header consistency, overlap, duplicates, unsafe paths and normalized path conflicts. Encrypted entries and symlinks are rejected. Only selected metadata is decompressed. A successful preview does not validate every payload byte.

Limits include 50,000 ZIP entries, 75,000 paths including directories, 256 extension and nested app bundles, 1 MiB per decoded plist and 8 MiB total decoded metadata. Large or unusual legitimate packages may be rejected. ZIP and plist versions are pinned because the streaming checks use unstable APIs. Review these checks on upgrades.
