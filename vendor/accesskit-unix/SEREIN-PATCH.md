# accesskit-unix 0.24.1 (zbus 6 port)

Source: crates.io `accesskit-unix` 0.24.1, MIT OR Apache-2.0. `Cargo.toml.orig`
retains the upstream manifest. This is a Serein patch, not an upstream release.

Why: zbus 6 removed the blocking API and the 5.x executor/`internal_executor`
model, and zbus 5.19.0 carries RUSTSEC-2026-0724 (fixed in 6.9.0). egui's
`accesskit_winit` resolves accesskit-unix 0.24.x; no 0.25/zbus 6 release exists.

Changes:
- `zbus` 5.19/`async-io` -> 6/`tokio` (default features). The crate's
  `async-io` feature now enables the tokio runtime, so `accesskit_winit`'s
  existing feature selection keeps working without changing egui.
- Removed the local `Executor`/`Task` shim and the `internal_executor(false)` /
  `executor().tick()` loops that drove zbus 5's executor. The session and AT-SPI
  connections are built with zbus 6 `Builder::build()` and run on the
  current-thread tokio runtime created by `util::block_on` in the adapter's
  worker thread.
- `Builder::session`/`Builder::address` no longer return `Result` (errors defer
  to `build()`), so the old `Ok`/inference patterns were updated.
- Deleted `src/executor.rs` and its module declaration. The non-tokio cfg blocks
  remain in the sources but are not compiled with the default tokio runtime.

Remove this patch when an accesskit-unix release supporting zbus 6 lands.