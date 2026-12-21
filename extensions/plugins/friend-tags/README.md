# Friend Tags

A bounded, manual adaptation of EquicordPlus `FriendTags`.

Choose **Manage Friend Tags** from a user's context menu to prefill their ID,
then create a tag or add/remove that user from a saved tag. **Open Friend Tags**
shows each tag and at most eight user IDs from the selected tag so saved
groupings can be browsed manually.

The upstream `&tag` quick-switcher search patches Discord's renderer and is not
available to Serein extensions. This port does not filter or modify Serein's
native quick switcher, resolve user IDs to names, or verify friend status.

## Data and limits

- `context_menus` lets the user open the tag form for one selected user.
- `storage` is capped at 16 KiB and saves up to 16 tags, each with at most 64
  unique decimal user IDs. Tag names use 1–32 lowercase ASCII letters, digits
  or hyphens and start with a letter; each ID is validated as a nonzero
  canonical decimal Discord ID without leading zeroes.
- Stored IDs and tag names are ordinary local extension data, not encrypted
  secrets. The extension makes no network requests and proposes no app action.
- Corrupt or oversized saved data is reported and left unchanged. **Clear All
  Tags** is the explicit recovery action.

## Upstream

The behavior reference is
[EquicordPlus `FriendTags`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/friendTags).
The port preserves local tag creation and user assignment with a manual panel
instead of the upstream renderer patches. It does not copy upstream
implementation code. The source is licensed under GPL-3.0-or-later.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p friend-tags
python pack.py plugins/friend-tags/manifest.json target/wasm32-unknown-unknown/release/friend_tags.wasm plugins/packages/friend-tags.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
