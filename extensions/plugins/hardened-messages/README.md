# Hardened Messages

A bounded, consent-first Serein port of EquicordPlus's **HardenedDiscord** plugin.
Upstream source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5):
`src/userplugins/HardenedDiscord/index.tsx`. The upstream Vencord GPL notice is retained
in `src/lib.rs`; this port is licensed `GPL-3.0-or-later`.

## What was ported

- **Invisible-character sanitizer.** Upstream's ZeroWidthSanitizer strips zero-width and
  directional/invisible tracking characters (`U+200B`–`U+200F`, `U+202A`–`U+202E`,
  `U+2060`–`U+2064`, `U+206A`–`U+206F`, `U+FEFF`, `U+00AD`) from outgoing messages and
  edits. This port exposes the same set as a composer tool (**Strip invisible tracking
  characters**, an Apply-to-draft proposal) and as a message tool (**Strip … from this
  message**), which proposes an `edit_message` for your own selected message. Sanitizing
  text that would become empty proposes nothing.
- **Silent typing.** Upstream's `blockTypingIndicator` blocks your outgoing typing
  indicator. Serein implements the same behavior as the host `silent_typing` interface
  tweak; the port's settings panel switches it on or off while the plugin is enabled, and
  activation restores the saved choice after reload.

## What Serein already does natively

Most of HardenedDiscord's toggles target an Electron/Chromium renderer, which Serein does
not have. The settings panel documents this: no embedded browser JavaScript surface, no
gamepad/battery/client-hint fingerprinting, no Electron webviews or `window.open`, and no
plugin network access, file access or credentials. Serein's request firewall therefore has
nothing for a plugin to patch; nothing else from upstream is portable through the
extension SDK.

## Storage shape

```json
{"silent_typing": true}
```

Only `composer`, `selected_message`, `message_manage`, `interface_tweaks`, `storage` and
`app_context` are requested. Corrupt saved settings are reported and left untouched.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/hardened-messages/manifest.json target/wasm32-unknown-unknown/release/hardened_messages.wasm plugins/packages/hardened-messages.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Unit tests in `src/lib.rs` cover the exact upstream character set, draft and message
sanitizing, own-message checks, tweak round-trips and corrupt-storage reporting. Native
handler tests are not Wasm sandbox or live-service compatibility evidence.
