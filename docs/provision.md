# Apple Account and Xcode provisioning

## Direct Apple Account

The native desktop app can prepare iOS development profiles without full Xcode. It uses `isideload` 0.6.3 for unofficial Apple authentication and developer service requests. Choose a public or custom HTTPS Anisette V3 provider in the sign-in sheet, or choose Local (private) to generate Anisette data through a bundled helper on this Mac. The current default and alternatives are listed in the [provider comparison](providers.md). Credentials are entered only in the native secure sign-in sheet and sent to the bundled helper over a private pipe. The developer session and Anisette state are stored in the user's Keychain. Passwords and verification codes are transient. Service availability, compatibility and actual account limits require real account testing.

1. Select the IPA and either **iPhone** or **This Mac**. Choose the extension policy and any custom libraries before preparing profiles. By default a personal copy shares one profile across all retained extensions. Open the extension count and enable **Use separate profiles** to request individual registrations. Strict local signing requires matching profiles or a compatible wildcard.
2. Select a team if needed and click **Start**. The account helper checks the destination, exact App IDs and signing identity. When they already exist it fetches the profiles in the same process. Existing phone updates still require confirmation of the target build.
3. If resources are missing, check the exact changes before **Approve & Install**. The helper rechecks the input fingerprint and portal state before applying them. A failed operation may have created resources. Review the account before retrying. Provisioning and refresh never revoke certificates. Revocation is a separate, explicitly confirmed action in Account resources.
4. Signing checks entitlement coverage, identity, team, expiry and device. A changed IPA or library stops the operation. **Export IPA…** follows the same checks and asks where to save the archive.

Re-authenticate if your session expires. Profile download may return cached expiry; direct and automatic renewal require a newer expiry before installation. See [refresh](refresh.md) for cache retention and sign-out. The direct path has synthetic protocol and policy coverage. StikStore sign-in, Mac profile preparation and signed Preview export succeeded in user testing. A tester also installed and updated an iPhone app and remained signed in after manual refresh. Expiry advancement and scheduled renewal still need verification.

## App Group setup

Use **Settings → Apple Account → Set up the app’s shared group** only if you need to provision a group. Leave it off to use existing profile grants. Permission adaptation must be enabled. For the CLI, add `--adapt --provision-groups` to account preview, resolve and prepare.

IPAly inspects the host and retained extensions. The host must request its own primary group, `group.<source bundle ID>`. IPAly proposes only `group.<final bundle ID>`. An unrelated container, wildcard or extension-only request cannot create a group. With separate profiles, participating extension IDs also appear in the assignment list. Main-only signing uses the host ID.

Review the identifier, group creation or reuse, capability changes and assignment targets. Approval asks Apple to assign the group even if it is already present. Existing assignments and other builds can be affected. A changed plan requires another review. The helper checks the downloaded profiles for the exact grant before continuing. Apple can deny a capability or return a stale profile. An error after approval can leave some changes applied. Check the account before retrying. Scheduled renewal never requests these changes.

## Account resources

Select a team in **Settings → Apple Account** and open **Account resources…**. Certificates shows iOS development certificate names, serials, machines, expiration where available and whether a valid local signing identity matches. App IDs lists registrations and reports remaining capacity when Apple supplies it. Do not share screenshots or command output containing these details.

The two read-only CLI commands use your saved session.

```sh
ipaly account certificates --team "$TEAM"
ipaly account app-ids --team "$TEAM"
```

**Revocation is permanent.** Other people, apps and saved refreshes using the certificate may lose signing access. Review the exact team, serial and machine before confirming **Revoke…**. The CLI equivalent is `ipaly account revoke-certificate --team "$TEAM" --serial "$SERIAL" --confirm "$DIGEST"` with the selected certificate’s review digest. IPAly rechecks the account, team and certificate against that digest and rejects ambiguous or changed records. It never removes the private key from the local Keychain. No test revocation is needed to inspect account resources.

## Profile retention

After successful account preparation, IPAly keeps the new profile directory and attempts to prune generated preparation folders over seven days old under `~/Library/Application Support/IPA Inspect/Profiles`. It skips links, unexpected file types and unknown folder layouts. Signing out leaves the cache intact. Saved apps have separate copies under `Recipes`. See [refresh storage](refresh.md).

Group planning, revocation validation and cache retention have synthetic test coverage. Actual Apple Account changes require a separate approved live test.

## Credential-free authentication diagnostic

```sh
"target/release/IPAly.app/Contents/MacOS/ipaly-cli" account diagnose
```

This tests the bundled provider, anonymous device-authentication provisioning and the first Apple SRP challenge with a reserved synthetic address and ephemeral state. It never submits a password proof, requests verification or opens a developer session. It emits a redacted JSON result and exits nonzero on failure. Apple status -20970 is the expected rejection of the synthetic account. If Apple rejects device-authentication finish with HTTP 401, provisioning failed before password verification. The earlier Android-based runtime produced that rejection. The new Mac CoreADI provider passed the packaged diagnostic, including provisioning and restored-state OTP generation. The user reported successful real sign-in through StikStore. The local diagnostic also passed with synthetic credentials, while the user's local sign-in and saved-state check returned Apple error -29004. Compatible existing development profiles remain usable through local signing.

Use **Authentication options → Check selected provider** to test the provider with the app’s saved virtual state. **Reset provider authentication** replaces only that provider’s state after confirmation. Both are available while signed out and may prompt for access to IPAly’s Keychain item. The CLI defaults to the local provider. Pass `--provider https://ani.stikstore.app` to select StikStore and `--remember` to use its saved virtual state. Add `--reset` only when you intend to replace that state.

## Optional legacy Xcode CLI

Use this route to generate an Apple development profile through Xcode. An existing compatible profile can go straight to [local signing](sign.md). Apple's [account overview](https://developer.apple.com/help/account/basics/about-your-developer-account) describes Personal Team sign-in, device limits and short-lived profiles.

1. Install full Xcode with iOS support and launch it to complete setup. In Xcode Settings select its command line tools under Locations and add your Apple Account. Resolve license, sign-in or account prompts in Xcode.
2. Connect and trust the iPhone. Confirm the selected device, team and exact bundle ID. Select a new file ending in `.mobileprovision`. Only approve if you allow Xcode to create or update the App ID, development certificate, profile and device registration. Account capacity is unknown. A team with paid membership can also be selected. Check the team ID carefully.
3. The tool builds a disposable, single-target project containing only a fixed C entry point. The build receives the selected team, device and exact bundle ID. There is no installation of the probe, no IPA code or entitlements in the project and no automatic attempt to register extensions. A successful build may reuse a compatible cached profile. Check the resulting expiry before assuming it was renewed.
4. Use the resulting profile with its matching Keychain identity. Apps requiring additional capabilities may need a profile prepared in their original Xcode project. An explicit main ID normally cannot cover extensions with distinct IDs. Review each extra registration separately.

The app delegates [automatic signing and device registration](https://keith.github.io/xcode-man-pages/xcodebuild.1.html) to Xcode. Xcode manages its own signing credentials, local caches and developer account interactions. A failed operation may already have changed account state. Review the team and its resources before retrying. No failed request is retried automatically. Reject unexpected certificate revocation prompts. Deleting the exported profile does not reverse account changes.

The project, source and derived build output live in a temporary directory. Generated output must match the requested ID, team and device, pass local signing preflight and have a matching development identity before export. Existing files are never replaced. Provisioning profiles contain device and team identifiers. Store them privately and delete unnecessary copies.

The automated tests validate input restrictions, project and scheme syntax and the generated build command. They never run Xcode or contact Apple. Full Xcode, a signed-in test team and a device are required to verify provisioning and reuse.
