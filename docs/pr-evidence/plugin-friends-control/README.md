# Plugin Friends control evidence

Baseline: `76df5f69` (`main`) plus this change's demo-only `--demo-plugin-interface` flag, which
`main` lacks. The baseline flag lists the same controls without `friends`, which `main` does not
have; nothing else differs. Both demo binaries were built with the pinned Rust 1.100.1 and
`cargo build --locked -p serein --features demo` on Windows 11 (10.0.26200), as native wgpu
windows at 100% scale (96 dpi) and 1120 × 760. Both captures use
`--demo --demo-friends --demo-plugin-interface --demo-accent=c084fc`. The plugin layout is
synthetic: no plugin runs, and no account, network or live session was used.

- `before.png` / `after.png`: 3× nearest-neighbour crops of the tree pane's bottom control row.
- `before-window.png` / `after-window.png`: the full native captures of the plugin layout.
- `after-friends-window.png`: the changed build after one click on the Friends control.

Measured on the captures: the only pixels that differ between `before-window.png` and
`after-window.png` lie in that control row (x 90–228, y 730–749). The Friends icon (x 205–228)
sits between the headphones and the settings gear, and the microphone and headphones move 38 px
left. One click replaces the tree and the `getting-started` window with the Friends page at full
width, keeps the control row at the bottom, and turns the Friends icon from the muted
(148, 148, 156) of the other controls to (237, 237, 239) while the page is open.

The changed captures are from `856f41be`. A recapture at `d7d58cfa`, which adds the call bar
above the Friends page, matches them pixel for pixel on the Friends page and differs in the
plugin layout only by the composer caret's blink phase; the fixture has no active or incoming
call, so the call bar draws nothing.
