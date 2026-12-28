# zbus-lockstep-macros 0.5.2 (zbus 6 port)

Source: crates.io `zbus-lockstep-macros` 0.5.2, MIT. `Cargo.toml.orig` retains the
upstream manifest. This is a Serein patch, not an upstream release.

Why: the `#[validate]` generated tests do `use zvariant::Type;` and check
`<Item as Type>::SIGNATURE`, but atspi-common implements the zbus 6 re-exported
`zbus::zvariant::Type` (and its consumer builds with default-features off). The
standalone zvariant path is unavailable/unused, so the generated tests failed.

Changes:
- Generated test import and signature check now use `zbus::zvariant::Type` (the zbus
  6 re-export) instead of the standalone `zvariant::Type`.

Remove this patch when an upstream zbus 6 release of zbus-lockstep-macros lands.
