# User Watchlist

A bounded, consent-first Serein port of EquicordPlus's **NotifyUserChanges** plugin
(originally Vencord's vc-notifyUserChanges by D3SOX). Upstream source is pinned to
Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/vc-notifyUserChanges/index.tsx`. The upstream Vencord GPL notice is
retained in `src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream adds a *Notify on changes* item to the user context menu and raises in-app or
native notifications when a watched user changes voice channel or online status. Serein
plugins cannot raise notifications from event handlers, so the port records changes into
a panel-readable log instead:

- right-click a member and choose **Notify on changes (watchlist)** (run it again to
  remove them; at most 50 watched users);
- an `app_event` observer receives voice and presence invalidations, reads the granted
  voice roster and cached presence, and appends each watched user's channel moves and
  status changes to a bounded 50-entry log;
- the **User Watchlist** panel lists the watchlist and the recorded changes, newest
  first, with **Clear the change log**.

Because upstream's `lastStatuses` map only compared the *latest* status, this port's
deduplication likewise records a line once until it changes to something else and back.

## What could not be ported

- Push notifications (in-app toasts or OS notifications): SDK event handlers can only
  write storage/appearance, so the log is the notification surface.
- Per-user platform indicators (desktop/mobile/web icons): the SDK exposes a status
  string per user only, with no per-device breakdown.
- `persistNotifications` is unnecessary: the bounded log persists with plugin storage
  until cleared.

## Storage shape

```json
{
	"watched": ["123"],
	"log": ["Friend is in voice channel 30.", "123's status is now idle."]
}
```

Only `context_menus`, `app_events`, `data_events`, `voice_state`, `presence` and
`storage` are requested. Corrupt saved data is reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/user-watchlist/manifest.json target/wasm32-unknown-unknown/release/user_watchlist.wasm plugins/packages/user-watchlist.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover watchlist toggling, change recording, deduplication,
log clearing and corrupt-storage reporting. Native handler tests are not Wasm sandbox or
live-service compatibility evidence.
