# Server Mute Watch

A bounded, consent-first Serein port of EquicordPlus's **AutoUnmute** plugin. Upstream
source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/autoUnmute/index.ts`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream listens for voice-state updates and, when the current user is muted or deafened
*by the server* (not self-muted) and holds MUTE_MEMBERS/DEAFEN_MEMBERS, patches the
member through the Discord API to lift the mute immediately. Serein's SDK has no member
moderation action for unmuting, and background writes are impossible anyway, so this port
is a **watcher** rather than an actor:

- an `app_event` observer (voice changes) finds your own row in the tracked voice roster
  and records every change of your `server_muted`/`server_deafened` flags into a bounded
  30-entry log;
- the panel shows your current server-mute status and the change history, newest first,
  with **Clear the mute log**;
- lifting a server mute still needs a moderator or the server's own controls, which the
  panel explains.

## What could not be ported

- The automatic `PATCH /guild-members/{id}` self-unmute and the `toggleSelfMute` fallback:
  the SDK's moderation surface covers roles, nicknames and kicks, but not voice-state
  member moderation, and event handlers cannot propose actions at all.
- The permission checks (MUTE_MEMBERS/DEAFEN_MEMBERS) upstream used before acting.

## Storage shape

```json
{"self_id": "123", "log": ["Server mute at 30."]}
```

Only `app_events`, `voice_state`, `app_context` and `storage` are requested. Corrupt
saved data is reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/server-mute-watch/manifest.json target/wasm32-unknown-unknown/release/server_mute_watch.wasm plugins/packages/server-mute-watch.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover mute/deafen/lift detection, deduplication, the status
panel and corrupt-storage reporting. Native handler tests are not Wasm sandbox or
live-service compatibility evidence.
