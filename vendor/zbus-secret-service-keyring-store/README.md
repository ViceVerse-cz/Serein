# zbus Secret Service keyring store

[![build](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store/actions/workflows/ci.yaml/badge.svg)](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store/actions) [![crates.io](https://img.shields.io/crates/v/zbus-secret-service-keyring-store.svg?style=flat-square)](https://crates.io/crates/zbus-secret-service-keyring-store) [![docs.rs](https://docs.rs/zbus-secret-service-keyring-store/badge.svg)](https://docs.rs/zbus-secret-service-keyring-store) [![codecov](https://codecov.io/gh/open-source-cooperative/zbus-secret-service-keyring-store/graph/badge.svg)](https://codecov.io/gh/open-source-cooperative/zbus-secret-service-keyring-store)

This library provides a credential store for use with the [keyring ecosystem](https://github.com/open-source-cooperative/keyring-rs/wiki/Keyring) that uses the [Secret Service](https://specifications.freedesktop.org/secret-service/latest/description.html) for credential storage.

## Usage

To use this credential store provider, you must take a dependency on the [keyring-core crate](https://crates.io/crates/keyring-core) and on [this crate](https://crates.io/crates/zbus-secret-service-keyring-store). Then you instantiate and use a credential store as shown in the [example program](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store/blob/main/examples/example.rs) in this crate. See the [docs for this crate](https://docs.rs/docs/zbus-secret-service-keyring-store) for more detail.

## Features

The features of this crate mirror those of the [secret-service crate](https://crates.io/crates/secret-service). Enable one of the two features which specify the cryptographic backend the Secret Service will use (`crypto-rust` or `crypto-openssl`). The runtime features `rt-default` (a default feature) and `rt-tokio` map to the `default-rt` and `tokio` features of `zbus`. You only need `rt-tokio` if you want this crate's blocking calls to run on your existing `tokio` executor.

### Migration from version 1

Version 2 is built on `secret-service` 6 and `zbus` 6, and requires Rust 1.89. The four combined runtime-and-crypto features are gone: replace `rt-async-io-crypto-rust` and `rt-tokio-crypto-rust` with `crypto-rust`, and the `-openssl` ones with `crypto-openssl`. Add `rt-tokio` only if you want blocking calls on your `tokio` executor. `errors::decode_error` and `errors::platform_failure` now take a `secret-service` 6 error.

# Changelog

See the [release history on GitHub](https://github.com/open-source-cooperative/zbus-secret-service-keyring-store/releases) for full details.

## License

Licensed under either of

* Apache License, Version 2.0, ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
* MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)

at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in the work by you shall be dual licensed as above, without any additional terms or conditions.
