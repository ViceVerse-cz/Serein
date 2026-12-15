# Soundboard evidence

Synthetic native captures only (no account, no live Discord).

- Baseline commit: `708dead2` (main before this branch), built in a separate
  pristine checkout (`ovnfs` rev checkout) with
  `cargo build --locked -j 4 -p serein --features demo`,
  `CARGO_TARGET_DIR=C:/serein-target-sb-base`.
- After: this branch's commit, built the same way with
  `CARGO_TARGET_DIR=C:/serein-target-soundboard`.
- Launch flags for both: `--demo --demo-voice --demo-accent=c084fc`
  (1120x760 window, 100% display scale, Windows 11, PrintWindow capture).
- `before.png`: voice call card with three quick actions (camera, share,
  noise suppression).
- `after.png`: same scene after clicking the new soundboard button; the
  picker popup lists the synthetic demo server's sounds ("Yay", "Air horn")
  served by the offline demo handler. The noise-suppression quick toggle is
  restored as the fourth button (speaker glyph).

Measured revision for any size figures quoted in the PR: see the PR's
Performance section.
