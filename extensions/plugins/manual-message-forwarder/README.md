# Manual Message Forwarder

A bounded, user-reviewed adaptation of EquicordPlus `SendToAllDMs`.

Requires a host build with the Preview `ForwardMessage` action.

Configure up to five one-to-one direct messages from the currently loaded channel
directory, then choose **Forward to saved DMs** on a loaded message. Serein presents
one native forward proposal to those destinations; nothing is sent until the user
chooses **Apply**.

This is not a mass-DM tool: it forwards one selected message only, does not discover
or enumerate all friends, does not send arbitrary composed text to multiple people,
and is limited to five explicitly configured destinations. Only the first 31
currently listed one-to-one DMs are available in the settings picker; a truncated
directory may omit other conversations. The host revalidates the source message,
account and destinations at Apply.

## Upstream

The behavior reference is
[EquicordPlus `SendToAllDMs`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/userplugins/sendtoalldms).
The Serein adaptation preserves only explicit, bounded forwarding through the
host's existing `forward_message` action. It does not copy upstream implementation
code. The source is licensed under GPL-3.0-or-later.

## Data and permissions

- `channel_directory` supplies only the host's bounded list of currently visible
  channels. The picker offers one-to-one DMs, not group DMs or server channels.
- `storage` contains at most five decimal channel IDs; it contains no message text,
  recipient names, credentials or message history.
- `selected_message` is used only to receive the host-provided selected-message
  reference needed by `forward_message`. The host also supplies the selected text
  under this capability; the handler does not read, copy or retain it.
- `message_send` is used only to propose the native `ForwardMessage` action.
    The Preview host action displays the proposal and waits for **Apply**.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p manual-message-forwarder
python pack.py plugins/manual-message-forwarder/manifest.json target/wasm32-unknown-unknown/release/manual_message_forwarder.wasm plugins/packages/manual-message-forwarder.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
