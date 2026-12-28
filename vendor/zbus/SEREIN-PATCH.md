# D-Bus header compatibility

Source is the crates.io zbus 5.19.0 distribution, licensed under the MIT license
in this directory. Linux accessibility and other integrations still depend on
the 5.x API. The workspace patch applies to every consumer.

The field decoder applies the [upstream fix](https://github.com/z-galaxy/zbus/pull/2251)
to the 5.x representation. It consumes unknown fields without retaining the
variant, rejects reserved code zero, and retains type checks for known fields.
The primary header decoder also ignores unknown flag bits as required by D-Bus.
Both changes address [RUSTSEC-2026-0724](https://rustsec.org/advisories/RUSTSEC-2026-0724).

Remove the patch and its scoped audit exception when all consumers resolve to a
fixed upstream version. The upstream release carrying the fix is 6.9.0.
