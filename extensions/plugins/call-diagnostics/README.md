# Call Diagnostics

A bounded, consent-first Serein port of EquicordPlus's **BetterScreenshare** plugin.
Upstream source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/betterScreenshare/index.ts`. The upstream Vencord GPL notice is retained
in `src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream patches WebRTC to observe the screen-share sender and renders a live overlay of
capture size, bitrate, FPS, codec, round-trip time, loss and quality-limit reasons. The
Serein SDK deliberately keeps raw media and transport statistics inside the host, so the
port exposes the bounded call state the `voice_state` grant does provide, plus the native
media controls:

- call phase, channel, participant counts, your mute/deafen/camera/screen-share state;
- the tracked participant roster with speaking, mute, deafen and server-mute flags
  (first 10 rows);
- **Propose toggling the camera** — one `set_camera` proposal, Apply confirms;
- **Open the screen share picker** / **Stop screen share** — the host's native
  screen-share flow, with no source list or frames ever reaching the plugin;
- **Refresh media devices** — asks the host to re-enumerate its private device lists.

## What could not be ported

- The WebRTC statistics overlay (bitrate, encoded FPS, encode time, codec negotiation,
  NACK/PLI/FIR counts, BWE, RTT, loss): the SDK does not expose any transport or capture
  statistics to Wasm.
- Upstream's diagnostics overlay and console logging of the RTC control protocol:
  observing Discord's internal voice WebSocket is not possible from a sandboxed plugin.

## Storage

This plugin stores nothing and requests no storage grant.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/call-diagnostics/manifest.json target/wasm32-unknown-unknown/release/call_diagnostics.wasm plugins/packages/call-diagnostics.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover roster rendering, camera toggling, picker/stop/refresh
proposals and the no-call case. Native handler tests are not Wasm sandbox or
live-service compatibility evidence.
