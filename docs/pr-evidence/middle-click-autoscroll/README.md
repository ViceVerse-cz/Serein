# Middle-click autoscroll evidence

Baseline: `59925a0f` (`main`). Both demo binaries were built with the pinned Rust 1.100.1 and
`--locked -p serein --features demo` on CachyOS Linux, run with `--demo` and an English locale in
a nested Xwayland server (X11 backend) at 744 × 760 points. Input came from XTest. No account,
network or live session was used.

- `before.png`: Settings › Chat, scrolled to the end. The middle button was pressed at the
  indicator and the pointer moved 170 points up. The indicator appears, but the settings page
  stays where it was: the press drove the chat behind the window.
- `setting.png`: the new Scrolling › Middle-click scrolling switch, turned on. It is off by
  default on Linux.
- `after.png`: the same page with the switch on. The middle button was clicked at the
  indicator, with the Links group under it, and the pointer moved 48 points down. About two
  seconds later the page had scrolled down to the Emoji group.
