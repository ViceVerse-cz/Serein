# Media Favorites

Marks the media in a message and keeps a selectable list. A star sits in the corner of each
image, video, audio or file attachment, and on each embed image, thumbnail and video; clicking
it saves that media and turns the star gold. **Favorite message media** in a message's extension
menu or toolbar star adds or removes
the whole message. **Open saved media** in the message menu or plugin settings opens the list
panel. The composer bar star opens a non-modal native picker with
**All / Images / Videos / Audio / Files** tabs, live search and image thumbnails. A primary
click adds the link to your message draft without sending it; right-click for Send link,
Copy link, Open message or Remove. Send and Copy still require Apply.

## What is saved

Each message stores its public channel/message IDs, attachment names, sizes, content types
and validated Discord CDN links. It also stores media links found in the message text, such
as Tenor or Giphy links sent from the GIF picker. Serein never gives an extension media bytes.
With the `attachment_urls` grant it passes validated attachment and embed media URLs, but the
plugin only stores them as text: the host draws thumbnails from them, and the plugin cannot
play media or cache files. It is a link and navigation tool, not a media cache.

Attachment links are signed and can expire. They are stored as opaque text in plugin storage,
which is not encrypted. Sending or copying a link requires Apply; Serein shows the exact URL.

## Persistence

Favorites live in Serein's plugin storage, which is per account and survives restarts. The
plugin cannot open, read or write arbitrary files. Disabling the plugin, logging out or
losing the account removes the store, as with every other extension.

The store is capped at 128 KiB and 100 messages, with at most 10 attachments and 10 text
links per message. The panel lists the newest 32 matching items; the composer picker lists up
to 200 URL-bearing items. Corrupt, oversized or non-HTTPS stores are preserved unchanged
instead of being overwritten.

## Permissions

- `selected_message`: receives the clicked message's text and public IDs.
- `message_details`: reads attachment names, sizes, content types and links from the loaded message.
- `attachment_urls`: adds validated Discord CDN links to that metadata. Older hosts without this
  grant cannot install this version.
- `storage`: saves the bounded favorite list.
- `app_context`: reads the current conversation ID so **Send link** can target it.
- `composer`: adds the composer bar star and opens the picker. It does not read or change the draft.
- `media_picker`: shows the native thumbnail picker with tabs and live search.
- `attachment_actions`: adds the per-attachment and per-embed star and returns bounded saved-media marks.
- `message_send`: proposes sending a saved link after Apply.
- `clipboard_write`: proposes replacing clipboard text after Apply, never reading it.
- `navigation`: proposes jumping back to the saved message after Apply.

It has no network, file, event or media-upload capability. It cannot add a tab to the native
GIF picker; the composer star opens Serein's native extension media picker. Thumbnails are
drawn by the host only from validated Discord CDN image URLs, through its existing bounded
media cache. Video, audio and file items use type icons. The plugin never receives media
bytes.

## Differences from FavoriteMedia

The behavior is inspired by
[FavoriteMedia](https://github.com/Dastan21/BDAddons/blob/main/plugins/FavoriteMedia/FavoriteMedia.plugin.js)
by Dastan. No upstream JavaScript or Rust code is used. FavoriteMedia runs inside Discord's
renderer and reads the GIF picker DOM and media bytes. Serein's sandbox exposes attachment
and embed media links only through the explicit `attachment_urls` grant, never bytes. This
port saves links and jumps back to the original message. The host draws picker thumbnails
from validated URLs, but the plugin itself cannot insert an attachment into a draft or add a
tab inside the native GIF picker.

## Build

From `extensions/`:

```sh
cargo build --locked --release --target wasm32-unknown-unknown -p media-favorites
python3 pack.py plugins/media-favorites/manifest.json target/wasm32-unknown-unknown/release/media_favorites.wasm plugins/packages/media-favorites.serein-extension
```
