# Stream Preview Plus

A bounded, consent-first Serein port of the stream-preview behavior from EquicordPlus's
**WebcamZoom** plugin. Upstream source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/webcamZoom/index.ts`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## What the port does

Upstream WebcamZoom lets you zoom (mouse wheel), pan (drag), remember per-user zoom
states, open a camera in a custom fullscreen viewer and pop a camera out into its own
window. Serein renders the call stage natively and gives plugins no DOM, video elements
or CSS to manipulate, so arbitrary zoom/pan/pop-out cannot be ported. The closest native
behavior the host does expose is the `large_stream_preview` interface tweak: the stream
preview shown while hovering a live participant becomes twice as large, up to the preview
image's own resolution.

This plugin switches that tweak on and off from a settings panel and restores the saved
choice from activation on every enable or account load. The tweak stays on only while
this plugin is enabled.

## What could not be ported

- Wheel zoom, drag panning, middle-click reset, aspect-ratio fitting and the stretch
  option: the host owns video rendering.
- Per-user remembered zoom/pan states: no per-user video state exists.
- The custom fullscreen viewer and free-floating camera pop-out windows: plugins can
  only show native panels, and the host's own call window is the single stage.

## Storage shape

```json
{"large_preview": true}
```

Only `interface_tweaks` and `storage` are requested. Corrupt saved settings are reported
and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/stream-preview-plus/manifest.json target/wasm32-unknown-unknown/release/stream_preview_plus.wasm plugins/packages/stream-preview-plus.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover activation restore, toggling and corrupt-storage
reporting. Native handler tests are not Wasm sandbox or live-service compatibility
evidence.
