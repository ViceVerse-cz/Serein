# Evidence: Remove Friend in the friends-list context menu

Synthetic `--demo` captures only; no live account or Discord traffic.

- Baseline build: `41b857bd197cb3079d63a5b47f620d285cde8907` (base commit).
- After build: `d02632603fb47612a02f9ceebc2b4d1f9b2e88cb` (the fix commit).
- Build command (both): `cargo build --locked -p serein --features demo`
  with `CARGO_INCREMENTAL=0` and NASM on `PATH`, in a dedicated
  `CARGO_TARGET_DIR` outside the checkout.
- Launch (both): `--demo --demo-friends --demo-accent=c084fc`; the window was
  resized to 1120x980 at 100% display scale before the capture so the open
  menu is not clipped by the window edge.
- Scenario (both): right-click the first friend row in the Friends list and
  capture the window with `PrintWindow`.
- Platform: Windows 11 (10.0.26200), 100% scale.

`before.png` (baseline) has no `Remove Friend` entry.
`after.png` shows it between `Mute Conversation` and `Ignore`, matching the
profile overflow menu.
