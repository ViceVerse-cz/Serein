# Listen Along evidence

Native `--demo` captures of synthetic offline data only, 1120×760 at 100% display
scale, `--demo-accent=c084fc`, built with
`cargo build --locked -p serein --features demo` (debug) and launched only with
`--demo` against an isolated temporary data directory. Demo settings controls are
read-only. Capture tooling verified the launched process command line contains
`--demo` before capturing with `PrintWindow`.

- `before.png`: baseline commit `708dead2`, Settings → Activity scrolled to the page
  end (no Spotify group on the page).
- `after.png`: this branch at the pushed commit, same page and scroll position. The
  opt-in “Spotify playback” group follows Added Games behind a divider, with the
  Listen Along switch (on in the demo fixture) and its explanation.
- `after-profile.png`: this branch, a synthetic friend's profile popout. The demo
  fixture gives that friend a Spotify activity (synthetic track, artist and album)
  and switches the opt-in on for the demo session, so the Listen Along button under
  the Spotify card renders offline. Fixture data only; not a live account.
- `after-own-profile.png`: this branch, the signed-in demo user's own account
  popover with the transport row (previous, pause, next, synthetic title + artist)
  fed by the same demo fixture's synthetic own-playback snapshot.

No live Discord or Spotify data appears in any capture; playback buttons were not
clicked (the demo has no Spotify session, so clicks would only queue a command for
a host task that does not run in demo mode).
