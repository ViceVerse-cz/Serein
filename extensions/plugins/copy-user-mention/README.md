# Copy User Mention

A Serein extension adaptation of EquicordPlus `CopyUserMention`.

The user context menu proposes copying the selected user's mention token, such as
`<@123456789012345678>`. Serein requires the user to Apply the clipboard proposal.
The plugin never reads the clipboard, fetches user data or sends a message.

## Upstream

The behavior reference is
[EquicordPlus `CopyUserMention`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/copyUserMention).
The port reuses only the behavior, not upstream implementation code. The source
is licensed under GPL-3.0-or-later.

## Data and permissions

- `context_menus` provides only the ID of the user whose context menu was opened.
- `clipboard_write` proposes replacing clipboard text after host Apply. Clipboard
  contents are never readable to the plugin.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p copy-user-mention
python pack.py plugins/copy-user-mention/manifest.json target/wasm32-unknown-unknown/release/copy_user_mention.wasm plugins/packages/copy-user-mention.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
