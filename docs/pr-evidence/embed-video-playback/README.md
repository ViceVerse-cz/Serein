# Inline playback of link-embed videos

Baseline `c69fd445`: `main` (`76df5f69`) plus only this PR's synthetic fixture commit, which adds a
video link embed to `--demo-video`. The measured revision is a local build of the feature commit
(`12a27f9b`, not pushed) that also played these videos in search results; the pushed commit drops
only that, which this scene does not show. Both are release builds with demo support (thin LTO, 16
codegen units, Rust 1.100.1) on Windows 11, 100% scale, 1120×760 window, captured with
`PrintWindow`:

```sh
CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo build --release --locked -p serein --features demo
serein.exe --demo --demo-video --demo-accent=c084fc
```

- `before.png`: the embed shows its preview image, "Video preview · playback opens in your browser"
  and "Open video…".
- `after.png`: the same embed shows the inline player with a decoded first-frame poster and the
  "Open original…" button; embeds have no Download action.
- `after-playing.png`: 1.2 s after a native left click on the embed's play button; the seek bar,
  pause, volume and fullscreen controls are drawn and the fixture's timecode has advanced.

All content is synthetic. In `--demo` the embed plays the bundled MOV fixture; no network request
is made, so this does not show Discord's media proxy serving a real embed video.
