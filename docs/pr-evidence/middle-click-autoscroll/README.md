# Middle-click autoscroll evidence

Before: `main` at `11dc638f`. After: this branch at `bb0b2630`. Both demo binaries were built
with the pinned Rust 1.100.1 and `--locked -p serein --features demo` on CachyOS Linux, run with
`--demo`, a fresh profile and an English locale in a nested Xwayland server (X11 backend) at
744 × 760 points. Input came from XTest. No account, network or live session was used.

Each image has two panels. The left one is Settings › Chat at the top of the page, with the
pointer resting at the press point. The right one is 1.5 seconds after the same input: the middle
button pressed at the ring and held while the pointer moved 170 points down to the arrow tip. The
orange marks were drawn on afterwards; X screenshots do not include the cursor.

- `before.png`: on `main` the press does nothing over Settings. No indicator appears and the page
  stays at the top.
- `after.png`: on this branch, with Middle-click scrolling turned on, the indicator sits at the
  press point and the page has scrolled down to its end.
- `setting.png`: the new Scrolling › Middle-click scrolling switch, turned on for `after.png`. It
  is off by default on Linux.
