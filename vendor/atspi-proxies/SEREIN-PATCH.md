# atspi-proxies 0.13.0 (zbus 6 port)

Source: crates.io `atspi-proxies` 0.13.0, Apache-2.0 OR MIT. `Cargo.toml.orig`
retains the upstream manifest. This is a Serein patch, not an upstream release.

Why: zbus 6 removed the blocking API, and zbus 5.19.0 carries
RUSTSEC-2026-0724 (fixed in 6.9.0). These generated proxies are pulled by
atspi-common/accesskit-unix, which still resolve to zbus 5 at 0.13.0.

Changes:
- `zbus` 5.5/`async-io` -> 6/`tokio` (default features).

Remove this patch when atspi-proxies ships a zbus 6 release.