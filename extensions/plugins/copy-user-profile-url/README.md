# Copy User Profile URL

A Serein extension adaptation of EquicordPlus `CopyUserURLs`.

The user context menu proposes copying
`<https://discord.com/users/123456789012345678>` for the selected user.
Serein requires the user to Apply the clipboard proposal. The extension does
not fetch the profile, navigate to the URL, or read clipboard contents.

## Upstream

The behavior reference is
[EquicordPlus `CopyUserURLs`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/plugins/copyUserURLs).
The port reuses only the behavior, not upstream implementation code. The source
is licensed under GPL-3.0-or-later.

## Data and permissions

- `context_menus` provides only the ID of the user whose context menu was opened.
- `clipboard_write` proposes replacing clipboard text after host Apply. Clipboard
  contents are never readable to the plugin.
- The URL uses the fixed `https://discord.com/users/` origin and the selected
  user's decimal ID. No request or other external action is made.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p copy-user-profile-url
python pack.py plugins/copy-user-profile-url/manifest.json target/wasm32-unknown-unknown/release/copy_user_profile_url.wasm plugins/packages/copy-user-profile-url.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
