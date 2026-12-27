# zbus-secret-service-keyring-store 2.0.0

Source: upstream tag `v2.0.0`, commit `a399227b5b681f81f9099bd2d6a088fbade276d8`
(<https://github.com/open-source-cooperative/zbus-secret-service-keyring-store>),
MIT OR Apache-2.0. Vendored unchanged; no Serein source patches.

The crates.io release line stops at 1.0.1, which uses zbus 5 and secret-service 5
and their blocking APIs. zbus 6 removed the blocking API, so the platform's
Secret Service credential store needs 2.0.0 (zbus 6, secret-service 6, still with
a synchronous `keyring_core` store implementation). Upstream 2.0.0 is not on
crates.io yet, hence the path patch. The vendored manifest is unmodified
(`Cargo.toml.orig` is retained for provenance), except that the package version
is 1.0.1: keyring 4.2.0 requires `zbus-secret-service-keyring-store ^1`, so the
2.0.0 code is vendored under 1.0.1 to satisfy both keyring and the platform pin.
Remove the version override and use 2.0.0 directly once it is published and
keyring allows it. Keep the `crypto-rust` feature: the platform builds without
OpenSSL.