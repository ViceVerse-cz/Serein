# Reply Ping Rules

A manually invoked adaptation of EquicordPlus `NoReplyMention`.

Requires a host with the Preview `SendReply` action.

Choose **Reply using ping rules** from a message menu, edit the exact user-ID
list and reply text, then choose **Propose reply**. The extension proposes one
native reply with its author-mention flag set according to the saved user list.
Reply text is limited to 2,000 characters and 4,096 UTF-8 bytes in the panel.
Serein displays the action for review; nothing is sent until **Apply**.

The extension does not alter ordinary replies, intercept sends, or run in the
background. It matches up to 64 exact user IDs; role membership is not available
to extensions. Shift-key inversion is also unavailable. Serein's native
per-reply mention switch remains the direct way to control an ordinary reply.

## Data and permissions

- `selected_message` provides the selected text and the host-supplied message
  reference; the handler uses only the author, channel, and message IDs.
- `storage` holds the bounded user-ID rules and, while a reply is being
  prepared, one message reference. **Cancel prepared reply** removes that
  reference; proposing a reply also clears it. **Clear rules and reply**
  removes all stored data.
- `message_send` is used only for the host's reviewed `SendReply` proposal.
- A blank, malformed, oversized, or missing reply or target produces no action.
  The host independently revalidates the target and current send eligibility
  when the user chooses **Apply**.

## Upstream

The behavior reference is
[EquicordPlus `NoReplyMention`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/plugins/noReplyMention).
The port preserves the explicit per-user ping/exemption rule as a user-invoked
reply proposal; it does not copy upstream implementation code. The source is
licensed under GPL-3.0-or-later.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p reply-ping-rules
python pack.py plugins/reply-ping-rules/manifest.json target/wasm32-unknown-unknown/release/reply_ping_rules.wasm plugins/packages/reply-ping-rules.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
