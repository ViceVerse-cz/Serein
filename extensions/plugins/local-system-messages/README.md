# System Message Previews

A bounded, consent-first Serein port of EquicordPlus's **SpoofSystemV2** plugin. Upstream
source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/spoofmsgv2/index.ts`. The upstream Vencord GPL notice is retained in
`src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## How the port works

Upstream dispatches client-only fake messages (boost, Clyde, join, pin, call, system,
purchase, AutoMod) into Discord's message store so they look real to you and are visible
to anyone watching your screen. Serein has no message-store injection; the honest
equivalent is the SDK's **local message preview**: a dismissible copy of the conversation
explicitly labeled *Only you can see this*, never sent to Discord.

The tool composes the same system-style wording as upstream — the boost card with tier
and unlocked benefits, Clyde and Discord system text, join/pin/call notices, the purchase
receipt and the AutoMod alert — and adds the rendered preview to the selected
conversation. Required fields are validated before anything is added, and every text
field is bounded to 256 characters.

## What could not be ported

- Fooling other people is impossible by design: the host labels every preview as a local
  copy visible only to you.
- Discord does not persist these previews anywhere; dismissing removes them.

## Storage shape

```json
{
	"kind": "boost",
	"user": "Ada",
	"tier": "2",
	"direction": "start",
	"message": "",
	"item": "",
	"price": "",
	"rule": "",
	"auto_action": "block"
}
```

The draft of the last added preview is remembered. Only `local_messages` and `storage`
are requested. Corrupt saved drafts are reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/local-system-messages/manifest.json target/wasm32-unknown-unknown/release/local_system_messages.wasm plugins/packages/local-system-messages.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover every template's wording, tier benefits, call
direction, AutoMod actions, field validation, length bounds and corrupt-storage
reporting. Native handler tests are not Wasm sandbox or live-service compatibility
evidence.
