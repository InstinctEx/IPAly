# Privacy and publication preparation

## Authentication boundary

The desktop sign-in sheet defaults to a public HTTPS Anisette provider. The chosen provider receives the connection IP address, the generated virtual identifier, and the device provisioning messages or stored ADI state needed to generate authentication data. IPAly sends the Apple Account email, password proof, verification codes and developer tokens through its Apple client. It keeps provider state separate by endpoint and keeps the selected provider with the developer session for provisioning and renewal. The app does not switch providers automatically. The provider comparison describes the scope of the external checks. [Provider comparison](providers.md)

The bundled local Anisette helper is a separate process with its own Python runtime and pinned dependencies. It listens only on a temporary loopback port with an unguessable capability string. The Rust helper starts it through private pipes and closes it at the end of each account operation, with no background service. It receives only ADI provisioning input and generated device authentication state. The first run downloads Apple's signed iTunes 12.8.3 installer archive, verifies its pinned SHA-256 digest, mounts it read-only for extraction and detaches it. The x86_64 CoreADI slice is also hash-pinned and cached in a protected local directory. It runs only in an isolated virtual CPU and filesystem. It never uses the host's Apple Account identity or system ADI state. No Apple binaries are distributed in Git or the release ZIP.

Apple Account email, password and verification codes travel in a private pipe to the Rust helper and the unofficial Apple authentication flow. Developer tokens and ADI state are saved separately in Keychain. Passwords and verification codes are transient. Source IPA, profiles and saved recipe metadata remain local. The app drops raw authentication/helper stderr, and the local backend disables emulator/debug and access logging. Provider state and developer sessions from earlier formats require reauthentication. The virtual machine state is stored in a versioned Keychain namespace.

Actual sign-in and provisioning are subject to Apple's service compatibility. Anonymous provisioning and restored-state OTP generation passed in the rebuilt package. Sign-in succeeded with StikStore in user testing. The local helper supports Anisette resynchronization. A rejected session can still require signing in again. See [provider checks](providers.md).

## Private repository checks

Run these commands from a clean checkout before pushing. Use a GitHub noreply address for commits.

```sh
python3 scripts/privacy-check.py
gitleaks dir --redact .
gitleaks git --redact .
```

The Python check examines source files, staged content, reachable Git trees, commit messages and author email addresses. It flags unexpected Git objects and symlinks. It flags home paths, email addresses, common token patterns, private keys, device identifiers, signing fingerprints and unreviewed binaries. Only the exact reviewed screenshot and icon hashes are accepted. Generate screenshots with synthetic data, remove metadata and inspect every image before changing those hashes. Gitleaks also scans ignored files in directory mode, so use a clean checkout without build outputs.

Keep IPAs, profiles, certificates, keys, account sessions, device records, logs, source archives and build outputs outside Git. Review both the diff and the commit history. Secret scanners can miss arbitrary values. If a credential is ever committed, revoke it and review the affected history before sharing.

## Preparing a public repository

- Inspect the actual branch, tags and commit authors that will become visible. Keep private development notes, local device tests and build artifacts outside the published tree.
- Review screenshots at full size. Use synthetic identities, remove metadata and compare the final bytes with the reviewed hashes. Avoid posting real screenshots from account reviews, saved apps or logs.
- Audit the locked Rust dependencies with `cargo audit` and the Python lockfile with `pip-audit --disable-pip --no-deps -r backend/requirements.lock`. Check the vendored code and license notices separately.
- A saved recipe contains a copy of the IPA and signing material. Do not include Application Support directories, signed app bundles or profile caches in a bug report. Redact device and team details from command output.

## Compatibility and Keychain prompts

IPAly keeps the original Keychain service, bundle identifier, LaunchAgent label and Application Support paths. The desktop asks for saved session status with Keychain interaction disabled on startup. If permission is needed, choose **Unlock account…**. macOS can still request access during signing or when a local build changes. IPAly does not modify Keychain access controls. Libraries are signed in groups of up to 64. Each app and extension keeps its own entitlements.

## Third-party code and distribution

An attributed authentication-only subset of isideload 0.6.3 lives under `vendor/isideload-auth`. It omits unused device transport and signing dependencies, requires an explicit provider selection, and keeps Apple-service TLS validation enabled. The separate bundled helper uses an attributed GPL-2.0-only [os-findmy-e](https://github.com/sacca97/os-findmy-e) emulator subset in `backend/mac_adi`, [Unicorn](https://github.com/unicorn-engine/unicorn) (GPLv2 engine and LGPL interfaces), and [PyInstaller](https://pyinstaller.org/en/stable/license.html) (GPL bootloader exception). The dependency versions and wheel hashes are locked in `backend/requirements.lock`. The local helper source and build recipe are in this repository. The current build is for personal use. A source publication and a signed binary release require separate reviews. Preserve upstream notices in source. If distribution later becomes public, review dependency obligations and Developer ID signing/notarization. The current local development bundle is ad hoc signed.
