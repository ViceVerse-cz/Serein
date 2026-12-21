# DM Retention

A bounded, consent-first Serein port of EquicordPlus's **AutoDeleteDMs** plugin. Upstream
source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/autoDeleteDms/index.tsx`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream deletes your own DM messages automatically after a configured period
(1–168 in seconds, minutes or hours, with per-user overrides). Serein plugins cannot
delete anything in the background: every deletion is one reviewed proposal behind the
host's **Apply** button. The port therefore splits the workflow:

- **Track.** A `message_event` observer records the messages you send in the conversation
  you have open (up to 200, oldest dropped first). Tracking needs the current account's
  ID, so open the tool once while connected; messages sent before that, or while another
  conversation is selected, are not tracked — Serein only delivers events for the active
  conversation.
- **Review.** The panel lists due messages. Ages come from Discord snowflake IDs measured
  against the newest loaded or tracked message, because Wasm has no wall clock; open a
  conversation to refresh the estimate.
- **Delete.** *Propose deleting the oldest due message* proposes one `delete_message` for
  the oldest due message in the selected conversation. Apply deletes it; run the button
  again for the next one. The host requires the message to still be loaded in that
  conversation, so open the conversation first. *Forget the oldest tracked message* skips
  an item instead of deleting it.

Deleted messages are dropped from the queue automatically when the host reports their
deletion event.

## What could not be ported

- Automatic background deletion, retry-with-backoff queues and rate-limit handling: the
  consent model requires one Apply per deletion, so upstream's 2.5-second cleanup loop
  has no equivalent.
- Per-user retention overrides and target/exclude user lists: the port keeps a single
  retention setting, because tracking is already scoped to the conversation you have
  open rather than a per-user map.
- `userSpecificTimes`/`targetUsers` settings are consequently omitted.

## Storage shape

```json
{
	"self_id": "1234567890",
	"settings": {"enabled": true, "value": 24, "unit": "hours"},
	"items": [{"channel_id": "20", "message_id": "999"}]
}
```

Only `message_events`, `message_manage`, `app_context`, `timeline` and `storage` are
requested. Corrupt saved state is reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/dm-retention/manifest.json target/wasm32-unknown-unknown/release/dm_retention.wasm plugins/packages/dm-retention.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover snowflake decoding, queue capping and deduplication,
foreign-author filtering, disabled tracking, due computation and the delete/forget
proposals. Native handler tests are not Wasm sandbox or live-service compatibility
evidence.
