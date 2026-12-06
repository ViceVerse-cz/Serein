# macOS live-resize redraw in winit

Source: crates.io winit 0.30.13. Original archive SHA-256:
`a6755fa58a9f8350bd1e472d4c3fcc25f824ec358933bba33306d0b63df5978d`. The archive is extracted
here without its `Cargo.lock` and `.cargo-ok`; `Cargo.toml.orig`, `.cargo_vcs_info.json`, the
license, sources, docs, examples and tests are kept. Serein's workspace lockfile is used.

Two macOS files change, marked with `Serein:` comments:
`src/platform_impl/macos/view.rs` and `src/platform_impl/macos/app_state.rs`. While a window
edge is dragged, winit 0.30 redraws from the run loop after AppKit has already committed the
new window size, so Core Animation shows the previous frame scaled or shifted to the new bounds
and the window content wobbles. The view now draws in AppKit's own display pass, which commits
in the same transaction as the size:

- `wantsUpdateLayer` returns `true`, and `updateLayer` emits the window's redraw (the same
  `handle_redraw` that `drawRect:` uses);
- `frameDidChange:` marks the view as needing display after it queues `Resized`;
- the view's `layerContentsRedrawPolicy` is `NSViewLayerContentsRedrawDuringViewResize`, so AppKit
  runs that display pass during live resize;
- `handle_redraw` drops the window from the run loop's pending redraws when it dispatches
  directly and a handler is ready, so `cleared` does not emit the same `RedrawRequested`
  again. With no handler installed the event is dropped anyway, so the entry stays queued for
  the next pump.

It works together with egui patch 0032 (`vendor/egui/SEREIN-PATCH.md`), which anchors the Metal
layer's contents to the top left. Other platforms are unchanged.

Remove this fork when Serein moves to a winit release with the upstream live-resize redraw. That
is <https://github.com/rust-windowing/winit/pull/4588>, merged on master after 0.30 and not in
any 0.30.x release. The `pending_redraw` dedup is Serein's addition: the upstream change calls
`handle_redraw` from `frameDidChange:` during a live resize instead of drawing in `updateLayer`.
