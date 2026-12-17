# Raw Mic

A bounded, consent-first Serein port of EquicordPlus's **BetterMic** plugin. Upstream source
is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/betterMic/index.ts`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## What the port does

Upstream BetterMic patches `getUserMedia`/`applyConstraints` in the Electron renderer so
Discord's voice engine captures "raw" microphone audio: Chromium echo cancellation, noise
suppression and automatic gain control are turned off. Serein is a native client whose
audio pipeline already exposes those controls through the host, so the port proposes the
same three changes through the `audio_settings` grant:

- open the tool to see the currently granted audio preferences,
- tick the processing options you want disabled (all three on by default, like upstream),
- **Propose raw microphone settings** proposes one `set_audio_settings` patch:
  `echo_cancellation: false`, `suppression: "off"`, `automatic_gain: false` for each
  selected option. Apply changes the input profile to `custom`, starting from the visible
  values of the selected preset (host behavior),
- **Propose default audio processing** proposes the fixed opposite patch
  (`echo_cancellation: true`, `suppression: "auto"`, `automatic_gain: true`).

Every change is a single proposal behind the host's **Apply** confirmation; the plugin
never changes audio settings by itself. Nothing runs in the background.

## What could not be ported

- Upstream's `prefer48kHz`/`preferStereo` capture constraints: the SDK does not expose
  sample-rate or channel-count capture configuration, so the port cannot request them.
- The patch of `MediaStreamTrack.applyConstraints` itself is meaningless in Serein; the
  host applies the equivalent native audio settings.
- `verboseLogging` of active track settings/capabilities: device capabilities are private
  host data and are not disclosed to plugins.

## Storage shape

```json
{
	"disable_echo_cancellation": true,
	"disable_noise_suppression": true,
	"disable_auto_gain": true
}
```

Only `audio_settings` and `storage` are requested. Corrupt saved settings are reported and
left untouched; they are never silently reset.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/raw-mic/manifest.json target/wasm32-unknown-unknown/release/raw_mic.wasm plugins/packages/raw-mic.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover patch construction, form parsing, storage round-trips and
corrupt-storage reporting. Native handler tests are not Wasm sandbox or live-service
compatibility evidence.
