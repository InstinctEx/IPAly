# isideload authentication-only subset

Derived from MIT-licensed isideload 0.6.3 (https://crates.io/crates/isideload/0.6.3), by nab138 and contributors. See LICENSE. Preserves authentication, Anisette and developer-service modules from the upstream package. Removes unused device transport, app-signing and certificate-identity modules and their crypto dependencies. The public Apple root trust anchor is unchanged. The account builder requires an explicit provider, the local HTTP connection bypasses proxies, and TLS validation is always enabled. Debug logs containing phone numbers, provisioning data or capability URLs were reduced.

Do not treat this subset as a full isideload replacement. Review upstream changes and audit this dependency when upgrading.

IPAly also derives Mac client versions at runtime and supports a local resynchronization challenge, including routing updates. Keep provider state private when testing changes.
