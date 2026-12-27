# Security and reporting

IPAly is experimental software for personal development builds. A successful signature cannot establish whether an IPA or a custom library is safe to run. Use sources you trust and back up data before an update.

## Report a security concern

Use **Security → Report a vulnerability** on GitHub if available, or an established private channel to the maintainer. If neither is available, ask for a private reporting channel without posting details of the issue. Keep sensitive reports out of public issues, discussions and pull requests.

Include the IPAly version or commit, macOS version, relevant workflow, expected behavior and observed result. Use the [Preview sample](samples/preview/README.md) or synthetic inputs where possible.

Never attach passwords, verification codes, tokens, Keychain exports, device or team identifiers, certificates, profiles, pairing records, real IPAs or Application Support folders. Inspect screenshots and logs before sharing. If you disclosed a credential, revoke or rotate it with its issuer.

## Before using a build

- Review the [provider data flow](docs/privacy.md#authentication-boundary) before signing in. The default desktop provider is external. Local generation still needs Apple services.
- Check the destination, signing team, bundle ID and permission changes before approving a transfer. Cancel an unexpected new installation or request to create account resources.
- Review [saved inputs and background checks](docs/refresh.md) before enabling renewal. Signing out leaves saved files on the Mac.
- The default build is locally signed. See [packaging checks](docs/cli.md#local-packaging) and [repository privacy checks](docs/privacy.md#private-repository-checks) before sharing builds or source.
