# Voice Follow

A bounded, consent-first Serein port of EquicordPlus's **FollowUser** plugin (originally
Vencord's vc-followUser by D3SOX). Upstream source is pinned to Chaython/EquicordPlus
commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/vc-followUser/index.tsx`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream adds a *Follow User* item to the user context menu and then automatically moves
you into the followed user's voice channel on every voice-state update. Serein's consent
model does not allow a plugin to join calls in the background, so the port keeps the
target selection and makes joining explicit:

- right-click a member and choose **Follow user in voice** (run it again to unfollow);
- the **Voice Follow** panel shows their current voice channel by name, from the tracked
  voice roster, plus a short history of their recent moves;
- **Join their channel** proposes one `join_voice` with your current mute/deafen choices.
  Apply joins; the client's own call-switch confirmation still applies;
- an `app_event` observer (voice changes) records their moves into the bounded history
  while the plugin is enabled.

## What could not be ported

- Automatic joining on voice-state updates: event handlers cannot propose actions, so
  every join is a reviewed proposal. This matches upstream's "only trigger on indicator
  click" option rather than the automatic mode.
- `followLeave` (disconnect when they leave), `autoMoveBack` and `channelFull`
  (retry when a full channel frees up): those need the same background call control.
- The header-bar indicator button: Serein plugins have no toolbar injection; the panel is
  the indicator.

## Storage shape

```json
{"following": "123", "log": ["Friend is in Lounge."]}
```

Only `context_menus`, `voice_state`, `voice_connect`, `app_events`, `app_context` and
`storage` are requested. Corrupt saved data is reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/voice-follow/manifest.json target/wasm32-unknown-unknown/release/voice_follow.wasm plugins/packages/voice-follow.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover the context-menu toggle, roster lookup with directory
names, the join proposal, the move log and corrupt-storage reporting. Native handler tests
are not Wasm sandbox or live-service compatibility evidence.
