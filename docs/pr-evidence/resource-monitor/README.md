# Resource use — demo evidence

Synthetic native `--demo` captures only (no account, no network). Window 1120×760,
`--demo --demo-login=settings-updates` (opens Settings → Updates), PrintWindow capture,
isolated `SEREIN_DATA_DIR` per run, scrolled to the bottom of the Updates page.

- `before.png` — baseline `708dead2`: the Updates page ends at "Copy recent lines";
  no resource readings anywhere.
- `after.png` — feature branch: the Resource use section below the diagnostics
  groups, sampled live (working set, private memory, CPU share of one core,
  threads, uptime, resident timeline, textures) with the copy-snapshot row.

Debug builds: `cargo build -j 4 -p serein --features demo` in separate ovnfs
checkouts (`708dead2` baseline and the feature branch), each with its own local
`CARGO_TARGET_DIR` on `C:` (MSBuild cannot read the vendored TLS headers from the
ovnfs target directory on this host).
