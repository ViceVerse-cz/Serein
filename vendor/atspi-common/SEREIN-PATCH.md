# atspi-common 0.13.0 (zbus 6 port)

Source: crates.io `atspi-common` 0.13.0, Apache-2.0 OR MIT. `Cargo.toml.orig`
retains the upstream manifest. This is a Serein patch, not an upstream release.

Why: zbus 6 removed the blocking API, and zbus 5.19.0 carries
RUSTSEC-2026-0724 (fixed in 6.9.0). `atspi 0.29`/`atspi-proxies 0.13`, pulled
by accesskit-unix, still depend on zbus 5; there is no atspi 0.31/zbus 6 release.

Changes:
- `zbus` 5.5/`async-io` -> 6/`tokio` (default features).
- Replaced direct `zvariant` 5 / `zbus_names` 4 usages with zbus 6 re-exports:
  `zvariant::` -> `zbus::zvariant::`, `zbus_names::` -> `zbus::names::`.
  Removed the now-unused direct `zvariant`/`zbus_names` dependencies (merged
  into zbus 6).
- Bumped the `zbus` dev-dependency to 6/`tokio`.
- Bumped `zbus-lockstep`/`zbus-lockstep-macros` 0.5 -> 0.8: the upstream zbus 6
  pairing, whose generated tests use the `zbus::zvariant::Type` re-export. This
  replaces the former vendored `zbus-lockstep-macros` 0.5.2 port.

Remove this patch when atspi-common ships a zbus 6 release.