# Message Cleaner

A bounded, consent-first Serein port of EquicordPlus's **MessageCleaner** plugin. Upstream
source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/messageCleaner/index.tsx`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream bulk-deletes messages in a channel through the Discord REST API with rate-limit
handling. Serein plugins have no REST API and cannot delete in the background: every
deletion is one reviewed proposal behind the host's **Apply** button. The port therefore
works on the **selected conversation's loaded timeline** (at most 50 loaded messages):

- open the tool in the conversation you want to clean;
- filter by *only my own messages* (on by default, like upstream) and a maximum age in
  days (0 = no limit), then **Refresh with these filters**;
- **Propose deleting the oldest matching message** proposes one `delete_message` for the
  oldest match; Apply deletes it, and running the tool again proposes the next one;
- **Skip the oldest matching message** hides a message without deleting it; skipped IDs
  are remembered (up to 200) until **Clear skipped messages**.

Message ages come from Discord snowflake IDs measured against the newest loaded message,
because Wasm has no wall clock; scroll the conversation to load older history and refresh
to extend the list. The host independently rechecks at Apply that the message is still
loaded and that you own it or hold native moderation permission.

## What could not be ported

- Bulk deletion with a delay loop, batch sizes and rate-limit retries: the consent model
  allows one reviewed deletion at a time.
- Deletion of messages that are not currently loaded (upstream fetches pages of history
  over REST); the port only sees the loaded timeline.

## Storage shape

```json
{"only_own": true, "max_age_days": 0, "skipped": ["999"]}
```

Only `timeline`, `message_manage`, `app_context` and `storage` are requested. Corrupt
saved data is reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/message-cleaner/manifest.json target/wasm32-unknown-unknown/release/message_cleaner.wasm plugins/packages/message-cleaner.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover snowflake decoding, own/age/skip filters, oldest-first
ordering, the delete proposal and corrupt-storage reporting. Native handler tests are not
Wasm sandbox or live-service compatibility evidence.
