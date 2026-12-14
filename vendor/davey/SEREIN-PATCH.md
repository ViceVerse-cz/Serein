# Native OpenMLS dependency selection

Source: upstream git `fbe6acf48e2a5becdb4156c743f5502d2225509b` (2026-12-11), crate directory `davey` in <https://github.com/Snazzah/davey>, vendored with `tools/vendor-davey.sh`. Version 0.2.1, which includes the post-0.2.0 HEAD fixes (delete pending group before storing a welcomed group, bound the H.264 PPS scan to the current NAL unit) that crates.io 0.2.0 lacks.

The only upstream manifest change removes `features=["js"]` from the `openmls` dependency (`Cargo.toml.orig` retains the upstream manifest). Versions, other features, and Rust source remain unchanged. Serein targets native desktops; this patch does not provide WebAssembly support. OpenMLS 0.8.1 already selects `std::time` on native targets. Its `js` feature adds WebAssembly dependencies, including `fluvio-wasm-timer`, which brings the unmaintained `instant` dependency into the lockfile. No DAVE protocol, encryption, key lifecycle, or selected RustCrypto provider code is changed. No advisory is suppressed.

This vendoring (2026-12) refreshes the previous crates.io 0.1.4 vendor to the 0.2.0-line staged-transition model: `prepare_transition` stages decryptors, `execute_transition` switches the encryptor, and `process_commit` returns whether the commit was applied. New upstream dependencies (`memchr`, `openmls_traits`) resolve through the workspace lockfile; the optional `aws-lc` feature stays disabled, so AES-GCM media encryption remains RustCrypto. Remove the manifest patch when a compatible upstream release permits native dependency selection without the `js` feature. Merely moving the dependency to a WebAssembly target section would retain it in the all-target lockfile used by the security audit.

Upstream provenance is retained in `Cargo.toml.orig`. All `src/` files, `README.md`, `CHANGELOG.md`, and the MIT `LICENSE` are copied unchanged from the exact upstream revision; `tools/vendor-davey.sh` reproduces the copy. The upstream `tests/` directory, workspace lockfile, and registry marker are omitted; the workspace lockfile controls resolution.

- Original manifest: <https://github.com/Snazzah/davey/blob/fbe6acf48e2a5becdb4156c743f5502d2225509b/davey/Cargo.toml>
- License: <https://github.com/Snazzah/davey/blob/fbe6acf48e2a5becdb4156c743f5502d2225509b/LICENSE>

Refresh with `tools/vendor-davey.sh [ref]`; the script fails if the `openmls` manifest line changes shape, so the patch is never applied blindly.

Validation belongs to the consuming workspace: run the existing two-party DAVE/MLS encryption, tampering, and transition tests, the voice suite, and the strict dependency audit after lockfile resolution. This manifest change is not evidence of live Discord compatibility or an independent cryptographic audit.