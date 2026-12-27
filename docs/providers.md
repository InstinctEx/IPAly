# Anisette provider comparison

**StikStore** at `https://ani.stikstore.app` is the desktop default. The historical comparisons below used a reserved synthetic address. “Passed” means the provider generated data and Apple answered with `-20970`. A real sign-in also produced that response before password verification. These results establish connectivity only. Review [privacy and scope](#privacy-and-scope) before choosing an external provider.

## Public presets

| Provider | HTTPS V3 metadata | Initial Apple challenge |
| --- | --- | --- |
| StikStore | HTTP 200 | Passed twice, 4.4 and 5.0 s |
| Jkcoxson Mac | HTTP 200 | Passed once in 5.7 s, then returned `-29004` |
| SideStore Classic | HTTP 200 | Passed once in 21.9 s |
| SideStore `.zip` | HTTP 200 | Passed once with advertised metadata in 17.1 s. The preset's current Mac profile returned `-29004` |
| SideStore New | HTTP 200 | Provider data step failed |
| StikStore Mac | HTTP 200 | Apple returned `-29004` |
| iLoader | HTTP 200 | Apple returned `-29004` |

Provider candidates came from the SideStore public list and the iLoader and Impactor projects. Several public endpoints advertise older Mac metadata. The known Mac presets use a consistent current Mac OS and Xcode profile. The custom HTTPS option uses the endpoint’s advertised profile. [SideStore list](https://github.com/SideStore/anisette-servers), [iLoader client profile discussion](https://github.com/nab138/iloader/pull/1205), [Impactor endpoint history](https://github.com/claration/impactor/issues/184).

The secondary iLoader endpoint returned HTTP 530, Lill q HTTP 404, and SideStore Windows HTTP 502 at metadata lookup. SideStore `.app` and the legacy f1sh endpoint were unreachable from this Mac. Jkcoxson Windows served metadata but its advertised profile produced HTTP 503 at Apple’s initial challenge. These endpoints are omitted from the presets.

## Privacy and scope

The checks used standard TLS validation, V3 metadata, and a fresh virtual identity with a reserved synthetic address for the first Apple challenge. The remote provider receives the connection IP address, virtual identity, provisioning messages and ADI state. The app directs account credentials and verification to Apple and saves developer sessions in Keychain. The selected provider stays with the session for future renewal. No provider is tried automatically after a failure.

This is a point-in-time comparison from one connection. It covers the app’s request flow and the public endpoint’s observed behavior. Private server code, retention policies and operational security remain unverified. Choose Local (private) to generate ADI data on this Mac.

## Local resynchronization

Local and the Mac presets derive client and user-agent versions from macOS, Darwin and CFNetwork. The virtual model remains fixed. The device identifier belongs to the provider’s virtual identity. Local synchronization handles Apple’s challenge through CoreADI and retains updated routing and virtual state after a successful exchange. See the [Anisette protocol reference](https://github.com/Dadoum/apple-crates/blob/main/grandslam/src/grandslam/anisette.rs).

The packaged helper reached the expected initial challenge (`-20970`) with fresh synthetic identities on both Local and StikStore after aligning the GrandSlam client headers with upstream `isideload` (`629759e`, `476ca11`, `d5c6e65`). The earlier `-29004` rejection did not recur. Real Local sign-in, Account resources lookup, and background refresh subsequently succeeded in user testing. Live Anisette resynchronization (`hsc == 434`) still has protocol-level test coverage only.
