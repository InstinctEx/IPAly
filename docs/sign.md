# Local iOS development signing

Use your own unencrypted builds and original development profiles from Apple. An existing Apple Development identity with its private key in the login Keychain is required. The signer enumerates valid development identities using `security find-identity -v -p codesigning`. Select the 40-character certificate fingerprint. macOS may ask you to authorize Keychain access. No key export, Apple password, account changes, certificate revocation or registration is involved.

In adapted mode, requested push environment, associated domains and increased memory can survive when explicitly authorized by the profile. Debugger access requires an explicit request and a development profile granting `get-task-allow`. It applies to the host only. A grant alone cannot ensure the publisher’s services work.

## Selecting profiles

Supply the main app's development profile first. The actual bundle identifier must match the profile's App ID pattern. For iPhone installation, the selected phone must appear in every profile. For **This Mac**, the local Mac's provisioning identifier must appear in every profile. For export without a destination, the tool checks that the development profile lists devices.

- Main only accepts one profile. Its App ID pattern and capability grants must also cover every retained extension. An exact parent ID does not cover a child extension. A compatible wildcard can cover both.
- Separate profiles requires one additional, unambiguous profile per extension, all on the same team. The extension IDs must begin with the main ID followed by a period. The expiry shown is the earliest of all supplied profile expiration dates.
- A profile authorizes capabilities. Granting a capability in a profile does not automatically add it to the signature. The strict signer keeps requested entitlements that match the profile and updates identity fields and the default Keychain group. With local profiles, shared Keychain groups and App Groups require literal grants. Strict account preparation rejects shared Keychain requests before creating resources. Use permission adaptation for that workflow. Unsupported nested apps and incompatible claims stop strict signing. Rebuild with compatible capabilities or select appropriate profiles.

See [Apple TN3125](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles) for App ID patterns and entitlement authorization.

## Extension and library compatibility

IPAly recognizes direct app extensions in both `PlugIns/` and `Extensions/`. Changing the selection under **Extensions** changes the staged copy and can remove features such as Lock Screen camera capture. Removing extensions does not change the main app’s entitlements. Strict signing stops on unsupported shared groups.

## Bundle IDs and permissions

**Adapt unsupported permissions** keeps the original bundle IDs while limiting foreign-team apps to profile-approved entitlements. Apple can refuse to register a publisher’s ID for your team. IPAly never silently chooses another ID. To update an existing team-suffixed copy, explicitly enable **Match installed team suffix** in Settings for that IPA. This option requires an existing matching phone app.

Shared-profile signing keeps child bundle IDs distinct and uses the host’s signed application identifier for the extensions. iOS may reject the install or disable extensions. **Use separate profiles** requests matching registrations and profiles for the selected extensions.

## Login storage

[Sideloadly describes automatic re-signing](https://sideloadly.io/) without documenting its internal Keychain policy. IPAly uses [Apple’s access-group rules](https://developer.apple.com/documentation/security/sharing-access-to-keychain-items-among-a-collection-of-apps). The first group is the default. Without an explicit group the app uses its signed application identifier. A change to the [App ID prefix](https://developer.apple.com/library/archive/technotes/tn2311/_index.html) can cut off access even if the bundle ID is unchanged.

IPAly reads signing metadata for the exact installed host. It checks team, prefix and bundle ID and preserves existing concrete Keychain groups in order and compatible app containers when the new profile authorizes them. It never reads or copies the phone’s stored credentials. A [profile wildcard](https://developer.apple.com/documentation/technotes/tn3125-inside-code-signing-provisioning-profiles) is an authorization pattern. IPAly never puts a wildcard in the app’s login group list.

With permission adaptation, IPAly reads requests from the host and the extensions you kept. A matching Keychain request can use an existing host group or an explicit grant. Otherwise IPAly derives a stable name from the signing prefix, host bundle ID and requested name, subject to profile authorization. An IPA cannot choose an arbitrary existing Keychain group through a wildcard. Newly supported groups follow the installed default. This cannot migrate secrets or change group names hardcoded in application code.

[App Groups](https://developer.apple.com/documentation/xcode/configuring-app-groups) share files and preferences. Each target needs an explicit profile grant. For an existing team-suffixed installation, IPAly can match a request for `group.<original bundle>` to `group.<original bundle>.<team>` when the host requests it and the participating profiles explicitly grant that exact container. This changes signing entitlements only. Apps that use the original name directly may still be unable to find the container. A newly authorized container may be empty. With **Set up the app’s shared group** enabled, account approval can include creation and assignment of the matching group. Review each affected ID before approving. See [provisioning](provision.md). If a necessary group is absent on first install, an extension may lack its data. A separate extension profile must also permit the app’s shared group.

A refresh stops if prior host access cannot be retained. A manual update may accept the loss of unsupported shared storage once. A changed signing identity always stops the update. A different bundle ID has separate private storage. An app can still invalidate sessions or depend on unsupported publisher permissions. These checks cover host signing metadata and do not guarantee runtime behavior of extensions.

Main and retained extension executables need an unencrypted arm64 iOS slice. For supported universal builds IPAly extracts this slice in staging. Libraries may also contain a pair of arm64 and arm64e slices. Both slices must be unencrypted iOS libraries with matching link requirements.

Select a trusted library with an internal name such as `@rpath/Example.dylib`. IPAly also normalizes supported `@loader_path`, `@executable_path/Frameworks` and MobileSubstrate names and dependency references in the staged files. IPAly places it in the main app’s Frameworks directory under that name. A matching embedded library is replaced only in the working copy. IPAly reuses a resolving link or adds a direct link to `@executable_path/Frameworks/Example.dylib` in the main executable before signing. It leaves extension executables alone. Conflicting destinations, unresolved library dependencies or insufficient header padding stop preparation. A signed archive can still fail at launch if the library expects a different app version.

## iPhone sharing test

Instagram stayed signed in after an in-place update, but Photos → Share initially asked for a login. The host had no App Groups. The app and Share requested two common containers. The profile granted a team-suffixed version of one. After IPAly matched that grant, Photos sharing worked. During the transition the tester allowed possible login loss and Instagram reported a sign-in through iCloud Keychain. A later manual refresh left the tester signed in.

To check another app, confirm the team and bundle ID, keep the extension and update in place. Open the host once, then try the extension from its normal entry point. For Share, choose a photo and check the account shown before sending anything. Test each feature separately. A widget, notification service or camera extension can need different permissions.

## Verification boundary

The Rust entry points expect a private, prevalidated staging directory. Never pass an original app to `sign`. Preview reads the Keychain inventory, decodes profile snapshots using `security cms -D` and inspects existing signatures. Execution repeats those checks before writing. It signs libraries and frameworks inside out, then extensions and finally the main app. Each operation uses `codesign` with verification, and signed app entitlements are compared with the planned claims. Discard the staging tree on failure.

The profile metadata check does not independently establish Apple CMS provenance or check server-side revocation. Local signature verification covers the exported archive. Installation also depends on the destination and Apple's provisioning policy. Finder rejected the signed Preview IPA's free development profile with installer error 1147. Use trusted profile files. Test on a development device before relying on launch, extension behavior, preserved data or refresh. Supplying the same profile again cannot extend its expiry. Renew the profile through Apple before re-signing.

Run `cargo test --lib sign::` for fixture coverage with a fake signing service. Those tests use no credentials, account changes or device.
