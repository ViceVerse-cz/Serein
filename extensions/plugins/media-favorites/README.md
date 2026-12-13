# Media Favorites

Star an attachment or an embedded image, thumbnail or video to save it. A gold star
means it is saved. Click again to remove it. **Favorite message media** saves loaded
attachments and media links in the message text. If anything from that message is
already saved, the message action removes all of its favorites, including starred embeds.

The composer star opens a searchable picker with tabs for images, videos, audio and files.
Click a tile to append its link to the current draft. Right-click for **Send link**,
**Copy link**, **Open message** or **Remove**. Sending, copying and jumping to a message
require confirmation. To find items without a usable link, open **Open saved media**
from the message menu or use the plugin settings.

## Back up favorites

Choose **Settings → Extensions → Media Favorites → Export JSON** and save the file
somewhere private. You can also export from the saved media panel. The backup contains
the complete saved list for this account, even when a filter is active. It includes
IDs and potentially sensitive signed URLs. It contains no media files. A backup
cannot keep expired links working. Serein has no restore command for this file.

## What is saved

Each message stores its channel and message IDs, attachment names, sizes and validated
Discord CDN links. Attachments also keep the MIME type when it changes how the picker
classifies the file. It also stores media links found in the message text, such
as Tenor or Giphy links sent from the GIF picker. Serein never gives an extension media bytes.
With the `attachment_urls` grant it passes validated attachment and embed media URLs, but the
plugin only stores them as text: the host draws thumbnails from eligible images. The plugin cannot
play media or cache files.

Attachment links are signed and can expire. They are stored as opaque text in plugin storage,
which is not encrypted. Sending or copying a link requires Apply; Serein shows the exact URL.

## Persistence

Favorites live in Serein's plugin storage, which is per account and survives restarts. The
plugin cannot open, read or write arbitrary files. Disabling the plugin, logging out or
losing the account removes the store, as with every other extension.

New saves stop at 192 KiB of JSON or 224 KiB after escaping it for the host request,
whichever comes first. That leaves at least 32 KiB of the 256 KiB request for other data.
Each action reads the whole list, so starring near the limit can take a few seconds.
Each message can hold up to 10
attachments, 10 embed slots and 10 text links. The list shows up to 32
matches; filter by filename, type or message ID to find older items. The
picker groups items with usable links by message, most recently starred messages first.
It loads up to 200 at a time as you scroll or search. Gold stars are likewise
marked newest first up to the host's 1,000 attachment and
1,000 embed marks per response, and fewer when a write response's store echo
leaves less room. Older items stay saved and reachable from the picker and list.
If a saved item shows an empty star, click it to refresh the mark. Only a click
on a gold star removes it. Spoiler attachments, attachments saved without spoiler
metadata and links collected from message text show icons instead of thumbnails.
Stores from earlier previews are still read, exported and pruned under these bounds.

## Permissions

- `selected_message`: receives the clicked message's text and public IDs.
- `message_details`: reads attachment names, sizes and content types from loaded messages.
- `attachment_urls`: adds validated Discord CDN links to that metadata. Older hosts without this
  grant cannot install this version.
- `storage`: saves the bounded favorite list.
- `app_context`: provides the current user, connection and conversation. **Send link** uses the conversation ID.
- `composer`: places the star in the composer. Serein appends the chosen link without sharing the draft with this action.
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
