# Refresh and data retention

**Save inputs for refresh** is off by default. After a successful install it saves an IPA snapshot, selected libraries, profiles, device identifier, team, certificate fingerprint, extension policy, expiry and digests under `~/Library/Application Support/IPA Inspect/Recipes`. This directory is restricted to the current user. Files are not separately encrypted. Protect local backups. No password, session token, pairing record or private key is copied.

Saved refreshes retain the same bundle ID policy, including earlier team-suffixed recipes. Before upgrading, IPAly reads the matching installed app’s signing metadata and compares its private and shared storage access with the proposed signature. Missing metadata, a changed identity or unsupported groups stop the refresh. IPAly recomputes shared Keychain names from the saved input and rechecks the profiles for extensions requesting the host’s shared storage. An extension-only group that the host never used cannot be verified against installed host metadata. A manual decision to accept possible login loss is never stored in a recipe.

Changing libraries, extensions, team or device invalidates prepared profiles while preserving your renewal choice. Opening another IPA, switching to Mac or leaving account signing resets renewal. Confirm a pending renewal for the resolved account and team at Start. Cancelling leaves the request pending. Choosing local renewal saves the local-profile policy instead.

Each saved row has its own review. Check the build, team, extension policy, removals, debugger choice, libraries, renewal source and paired Wi-Fi permission. Older entries can have an unknown build. Choose replacements in that app’s review. Cancel discards the selection. To change the saved settings, reopen the IPA and update with saving enabled.

The helper skips unreadable entries and reports their count. A storage error hides stale actions. Refresh and Forget require the revision you reviewed. If another operation changed it, reopen Saved apps and review the current row. An install without saving or a failed transfer can pause an old recipe.

Saved apps can be updated manually with replacement profiles. Reusing the previous profile cannot extend the signing period. The app checks content digests, team, device, build number and profile coverage. It does not reinstall a removed app. A failed transfer can leave a recipe paused until manual review. An install without saving pauses an existing recipe for the same device and ID. **Forget** deletes the retained files and leaves the phone alone.

The optional LaunchAgent runs the bundled helper at login and hourly. The app must remain in the same location. When expiry is within 48 hours the checker looks for a reachable saved device. Recipes with **Renew profiles with Apple** authorized at installation request profiles through the saved developer session. Renewal checks the saved source and library digests, membership in the same team, the existing exact App IDs and registered device, and the same valid signing identity. It makes no new registration or certificate request. Apple may return the same profile or reject an expired session. Automatic and direct renewal stop before signing or installing unless the earliest profile expiry advances. Sign in again or provide newer profiles when prompted.

For recipes without Apple renewal consent, hourly checks look for a newer matching main profile in Xcode's standard user profile directories. Separate profiles require manual replacement on this route. Refresh can use USB or an already paired, network-visible device if authorized in the recipe. A disconnected phone is checked again on subsequent runs. Check **Saved apps** for the last background result. The summary contains a timestamp and counts for outcomes including unlock required, sign in again, provider setup changes, unchanged expiry, unreadable entries and signing timeouts. Review the selected provider in Settings if the Mac software profile changes. The scheduler suppresses in-process Keychain interaction and checks the default Keychain before running tools. External signing tools have time limits. Test unattended access on the intended Mac. Use **Repair** if the LaunchAgent points to an old copy. While IPAly is running, wake and USB attachment can also trigger a check for an enabled, healthy job. An interrupted or uncertain installation needs review before further background attempts.

Account preparation caches successfully downloaded profiles under `~/Library/Application Support/IPA Inspect/Profiles` in private, per-preparation folders. Profiles contain account and device metadata. The cache is separate from recipes. Sign-out removes the developer token and the selected provider’s Anisette state from Keychain. It clears old local provider entries when Local is selected. Cached profiles, recipes and development certificates remain. Sign in again to resume direct renewal. After successful preparation, IPAly prunes recognized temporary profile folders older than seven days. It keeps the active folder and leaves unrecognized contents alone. A successful saved installation includes its own copies of profiles in the recipe directory.

The local helper also caches the non-account-specific Apple CoreADI library under `~/Library/Application Support/IPA Inspect/Mac Authentication Runtime`. It can be removed after quitting to reclaim storage; the next local sign-in downloads it again. **This Mac** installs locally or exports a signed IPA. Refresh recipes are available for the iPhone installation workflow.

## Check a refresh

Open **Saved apps** and compare the expiry before and after **Refresh…**. Check **Apple Account renewal** is shown if you expect IPAly to request new profiles. For a local profile, supply a newer matching file to extend its validity. If the recipe says **Paused**, check the saved version first.

| Observation | What to check |
| --- | --- |
| The list is empty | Enable **Save inputs for refresh** before the next in-place update. |
| The date did not advance | Apple may have returned the same profile. Direct renewal stops before transfer in that case. |
| The scheduler appears idle | Confirm the button reads **Disable**, the Mac is awake and the phone is reachable within 48 hours of expiry. |
| The app opens but Share asks for a login | Check the selected extension and [App Group coverage](sign.md#iphone-sharing-test). |

To verify automatic renewal, record the expiry and check the last background result after a scheduled run inside the 48-hour window. Avoid manual refresh during the test. Confirm a later expiry, then reopen the app and check its extensions. A launchd test verified startup, a skip outside the renewal window and clean shutdown. Scheduled expiry advancement over USB or Wi-Fi still needs confirmation.

## Removal

Disable checks in Saved apps or run `ipaly schedule disable` before moving or deleting the app. The job file is `~/Library/LaunchAgents/local.sideloader.ipa-inspect.refresh.plist`. Forget saved apps individually before uninstalling if local storage should be reclaimed. Remove the app bundle separately. Shared Homebrew utilities, Keychain identities, Xcode account resources and device apps remain intact. Remove exported copies and provisioning files separately if no longer needed.
