# Media Favorites

Marks the file attachments on a message and keeps a small, selectable list of those
messages. **Favorite message attachments** in a message's extension menu adds the message
to the list, or removes it when it is already saved. **Open media favorites** in the plugin
settings lists saved entries; **Open selected message** proposes a native jump and
**Remove selected** deletes the entry.

## What is saved

Each favorite stores only the public channel ID, message ID, attachment names, sizes and
content types. Serein never gives an extension attachment URLs or media bytes, so this
plugin cannot show thumbnails, play media, cache files or favorite embed-only media. It is
a metadata and navigation tool, not a media cache.

## Persistence

Favorites live in Serein's plugin storage, which is per account and survives restarts. The
plugin cannot open, read or write arbitrary files. Disabling the plugin, logging out or
losing the account removes the store, as with every other extension.

The store is capped at 128 KiB and 100 messages, with at most 10 attachments per message.
The panel lists the newest 32 entries. Corrupt or oversized stores are preserved unchanged
instead of being overwritten.

## Permissions

- `selected_message`: receives the clicked message's public IDs.
- `message_details`: reads attachment names, sizes and content types from the loaded message.
- `storage`: saves the bounded favorite list.
- `navigation`: proposes jumping back to a saved message after Apply.

It has no network, clipboard, file, event or message-write capability.

## Differences from FavoriteMedia

The behavior is inspired by
[FavoriteMedia](https://github.com/Dastan21/BDAddons/blob/main/plugins/FavoriteMedia/FavoriteMedia.plugin.js)
by Dastan. No upstream JavaScript or Rust code is used. FavoriteMedia runs inside Discord's
renderer and can read media URLs and cache bytes; Serein's sandbox cannot. This port keeps
the useful part that the host can support safely: a persistent, user-invoked list of
attachment-bearing messages and a native jump back to each one.

## Build

From `extensions/`:

```sh
cargo build --locked --release --target wasm32-unknown-unknown -p media-favorites
python3 pack.py plugins/media-favorites/manifest.json target/wasm32-unknown-unknown/release/media_favorites.wasm plugins/packages/media-favorites.serein-extension
```
