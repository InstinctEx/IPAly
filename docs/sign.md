# Local iOS development signing

Use your own unencrypted builds and original development profiles from Apple. An existing Apple Development identity with its private key in the login Keychain is required. The signer enumerates valid development identities using `security find-identity -v -p codesigning`. Select the 40-character certificate fingerprint. macOS may ask you to authorize Keychain access. No key export, Apple password, account changes, certificate revocation or registration is involved.

## Selecting profiles

Supply the main app's development profile first. The actual bundle identifier must match the profile's App ID pattern. For iPhone installation, the selected phone must appear in every profile. For **This Mac**, the local Mac's provisioning identifier must appear in every profile. For export without a destination, the tool checks that the development profile lists devices.

- Main only accepts one profile. Its App ID pattern and capability grants must also cover every retained extension. An exact parent ID does not cover a child extension. A compatible wildcard can cover both.
- Separate profiles requires one additional, unambiguous profile per extension, all on the same team. The extension IDs must begin with the main ID followed by a period. The expiry shown is the earliest of all supplied profile expiration dates.
- A profile authorizes capabilities. Granting a capability in a profile does not automatically add it to the signature. The signer keeps requested entitlements that match the profile and updates identity fields and the default Keychain group. It rejects shared Keychain groups, unsupported nested apps and incompatible claims. Rebuild with compatible capabilities or select appropriate profiles.

See [Apple TN3125](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles) for App ID patterns and entitlement authorization.

## Verification boundary

The Rust entry points expect a private, prevalidated staging directory. Never pass an original app to `sign`. Preview reads the Keychain inventory, decodes profile snapshots using `security cms -D` and inspects existing signatures. Execution repeats those checks before writing. It signs libraries and frameworks inside out, then extensions and finally the main app. Each operation uses `codesign` with verification, and signed app entitlements are compared with the planned claims. Discard the staging tree on failure.

The profile metadata check does not independently establish Apple CMS provenance or check server-side revocation. Local signature verification covers the exported archive. Installation also depends on the destination and Apple's provisioning policy. Finder rejected the signed Preview IPA's free development profile with installer error 1147. Use trusted profile files. Test on a development device before relying on launch, extension behavior, preserved data or refresh. Supplying the same profile again cannot extend its expiry. Renew the profile through Apple before re-signing.

Run `cargo test --lib sign::` for fixture coverage with a fake signing service. Those tests use no credentials, account changes or device.
