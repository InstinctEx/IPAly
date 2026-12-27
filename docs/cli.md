# IPAly command line

## CLI signing

```sh
cargo run -- devices
cargo run -- identities
cargo run -- preflight sample.ipa --identity "$IDENTITY" --profile "$PROFILE" --device "$UDID"
```

Review the device, profile team, bundle ID, selected build, retained extensions, permission report, options and expiration. Use `phone-review "$UDID" "$TEAM" "$BUNDLE"` to read the installed build and verify ownership before a local-profile update. Pass the preflight digest as `--confirm "$DIGEST"` to `install` or `export` with the same arguments. Export requires `--output new.ipa` and refuses to replace existing files. Omit the device at both steps for offline export. For **This Mac**, use `--mac` for account preview, account prepare, preflight and either install or export. For iPhone installation, use a paired device and optionally add `--remember` for local refresh storage. Use `--wifi-refresh` at both steps to permit a paired Wi-Fi fallback for refresh. With an established direct developer session, use `--auto-renew` at both steps to permit profile renewal for the saved identity, team, device and exact App IDs. Hourly checks require a separate `schedule enable` command.

For phone updates include `--for-install` with `account preview`, `resolve` and `prepare`. Check the returned `installed_build` against the intended target. A matching installation requires approval even if account resources are reusable. To update, pass `--update-from` with the reviewed installed build to `install`. Omitting it means fresh installation only. A changed or missing update target stops the operation.

Original IDs are the default. For an existing team-suffixed phone app only, pass `--match-installed` with `--adapt --for-install` at account review and approval, then `--match-installed` with `--personal-team` on preflight and update. The result must match an installed app. A manual update can opt into `--allow-login-reset` if shared storage cannot be preserved. This permission never carries over to refresh.

For separate profiles use `--mode separate-profiles` and repeat `--profile`, main first. Use `--remove-extension Payload/Example.app/PlugIns/Widget.appex` for individual removals or `--remove-extensions` for all. Individual removals also work with separate profiles for retained extensions. Add `--adapt` to account preview, resolve and prepare for personal copies. With retained extensions and `--mode main-only`, this requests one registration and shares the host profile. Without adaptation, strict account preparation requires separate profiles or removing the extensions. If the returned plan sets `personal`, include `--personal-team TEAM` with that same team on preflight and install or export. Repeat `--library` for trusted libraries. IPAly links them in the temporary copy before signing. To inspect the planned actions offline, run `cargo run -- check-libraries Example.ipa --library Example.dylib`. Preparation accepts up to 4 GiB of payload and 2 GiB per file. See `cargo run -- --help` for all commands.

## Check refresh status

```sh
cargo run -- schedule status
cargo run -- refresh-list --report
```

These commands show the scheduler and saved inputs. Keep the output private because it can identify a device or account. The report includes an unreadable count. Review the saved target, build and choices. Both `cargo run -- refresh "$KEY" --revision "$REVISION"` and `cargo run -- forget "$KEY" --revision "$REVISION"` require the revision from that row. Forget removes local refresh data. Refresh can reinstall the app. The `check-due` command can update every eligible saved app. See [refresh behavior](refresh.md#check-a-refresh).

## Local packaging

`desktop/release.sh` creates a locally signed ZIP and SHA-256 checksum in target/release. It verifies the extracted signature, checks the notice files and runs desktop and helper smoke tests on the extracted copy. The build collects available license texts and a host-specific dependency inventory under `Contents/Resources/Notices`. The Python helper sources and pinned requirements are under `Notices/source/backend`. Restore the build script’s `.sh` extension in a separate working copy. These files are informational. Review the exact runtime and dependency sources, redistribution terms and any missing notices before wider distribution. Verify launch and signing on a clean supported Mac. Developer ID signing and submission to Apple are a separate explicit release operation using `--submit-for-notarization`, DEVELOPER_ID and NOTARY_PROFILE. After notarization, `desktop/cask.sh HTTPS_RELEASE_DIRECTORY` emits a cask for review. These publication steps are unverified and nothing is published automatically.

## Selection review

`plan sample.ipa --json --snapshot` inspects a private copy and returns its `ipa_digest`. Repeat `--remove-extension` for excluded paths. A plan returns the retained paths and blocking reasons. Candidate IDs, the new-registration range and remaining capacity are separate. `library-digests` accepts the ordered library paths. To bind account preview, resolution and preparation to the same selection, repeat `--inspected` with the IPA digest first, followed by those library digests. Compare preflight’s `inspected` array before executing.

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

Separate profiles lists all three IDs and estimates 0–3 new registrations. Existing registrations could be reusable. Frameworks and dylibs add no IDs. The preview flags nested apps and unrecognized plug-ins as blockers. It cannot verify capabilities, signatures, active slots, registration availability or expiry. Missing fields appear as null in JSON. A missing, malformed or repeated required ID makes the upper bound unknown. The plan is deterministic for the same inventory and mode. Timing varies.

## Scope and limits

The inspector expects one Payload/*.app and recognizes direct `PlugIns/*.appex` and `Extensions/*.appex` bundles. It reads XML and binary Info.plist files and inventories embedded code by path. It checks ZIP header consistency, overlap, duplicates, unsafe paths and normalized path conflicts. Encrypted entries and symlinks are rejected. Only selected metadata is decompressed. A successful preview does not validate every payload byte.

Limits include 50,000 ZIP entries, 75,000 paths including directories, 256 extension and nested app bundles, 1 MiB per decoded plist and 8 MiB total decoded metadata. Large or unusual legitimate packages may be rejected. ZIP and plist versions are pinned because the streaming checks use unstable APIs. Review these checks on upgrades.

## Review and maintenance

- Use `account certificates --team TEAM` and `account app-ids --team TEAM` to inspect resources locally. Keep the JSON private. Revocation requires `account revoke-certificate --team TEAM --serial SERIAL --confirm DIGEST` using the certificate review. Revocation can disable every app relying on that certificate.
- With adapted account signing, `--provision-groups` requests review of the matching group. Keep `--bundle-suffix`, `--display-name` and `--allow-debugging` consistent between review and execution when used.
- `installed-apps DEVICE` lists development apps. `mac-apps` lists recognized wrappers and `mac-review NAME` returns the replacement digest for `install --mac --replace-mac DIGEST`. Confirm the intended destination before replacing anything.
- `schedule status` reports the last check and whether repair is needed. Use `schedule repair` from the intended permanent location. `schedule retry` requests another check of an enabled job and may refresh eligible apps.
