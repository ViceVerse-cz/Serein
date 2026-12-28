# accesskit_atspi_common 0.21.1 (zbus 6 port)

Source: crates.io `accesskit_atspi_common` 0.21.1, MIT OR Apache-2.0. `Cargo.toml.orig`
retains the upstream manifest. This is a Serein patch, not an upstream release.

Why: zbus 6 introduced `zbus::wire::Type`/`Variant` (the zvariant crate's `Type`/`Value`
derives do not implement them), and `zbus::wire::ObjectServer::at` returns
`Result<Option<_>>`. The crate is a dependency of accesskit-unix 0.24.1, which Serein
vendors and ports to zbus 6; no zbus 6 release of accesskit_atspi_common exists.

Changes:
- `zvariant` dependency -> `zbus 6.9.0` (tokio).
- `action.rs`: import the zbus `Type` derive instead of `zvariant::Type`.
- `rect.rs`: use the zbus `OwnedVariant`/`Type`/`Variant` derives instead of the zvariant
  `OwnedValue`/`Type`/`Value` derives, so the structs implement `zbus::wire::Type` and
  convert into `zbus::Structure`/`Variant`.

Remove this patch when an accesskit_atspi_common release supporting zbus 6 lands.
