# Community extensions

Serein extensions are local, opt-in tools for the native client. The Extensions
and Themes pages in Settings contain packages, links to their source, their
requested capabilities and their review status. A plugin cannot directly call Discord, read credentials, open files or make
network requests. Separately granted foreground actions can propose messages
and other app operations; the user reviews and applies each operation in Serein.

## Install and remove

Themes and plugins are published together from [`extensions/`](../extensions/README.md)
in this repository. Opening Settings > Themes or Extensions checks its shared catalog
on the existing worker. Normal builds embed no package payloads; bundled examples
remain available only as demo/test fixtures. Demo catalog refresh, previews and
selected catalog installs use the same public repository downloads as normal builds.
An identical bundled fixture with the approved ID and hash is reused without a download.
Catalog packages, plugin source and previews have one canonical copy in `extensions/`;
tests and demos read it directly. Runtime catalog refresh reads the catalog published
from `main`.
The last valid catalog and installed packages remain available offline. Refresh
retries immediately. Catalog changes add/remove available choices and mark
installed updates; they never install, update or delete packages automatically.
A refresh shows a spinner without disabling local controls; choosing a local action
cancels a pending catalog/thumbnail request.
Updating an inactive theme preserves the current selection. Locally created or
imported packages are never replaced by catalog updates.

Enable downloads the selected, hash-pinned package after its capabilities have
been accepted. Updates are manual and require renewed capability consent.
Import selects a local `.serein-extension` JSON package. An import is unreviewed;
importing alone does not grant it capabilities or execute it.

Disable stops accepting results immediately, then removes Serein's downloaded
package, temporary files and extension data. A failure to remove files is shown
and cleanup is retried on the next load. Re-enabling requires downloading or
importing the package again and starts with fresh extension settings. Serein
never deletes the creator's Git repository, the user's imported original, or an
exported theme/image source.

Plugin grants and data belong to the signed-in account. Logout invalidates
plugin results, drains bounded in-flight work and clears that account's extension data. Theme selection is a device
preference. There is no periodic background polling or automatic package update.

## Creator workflow

1. Keep source and license in a public Git repository. Use the standalone Rust
   [Message Delete Protector source](../extensions/plugins/message-delete-protector/src/lib.rs) and the
   [SDK](../extensions/sdk).
   The [SDK authoring guide](../examples/extensions/README.md#test-and-develop-locally)
   covers native handler tests, typed panel values and JSON storage helpers; the v1
   exports and existing plugin source remain compatible. For reactive plugins,
   use [Message Counter](../examples/extensions/message-counter/src/lib.rs) and the
   [message-event guide](../examples/extensions/README.md#reactive-message-plugins).
   [App Toolbox](../examples/extensions/app-toolbox/src/lib.rs) demonstrates app
   snapshots and user-confirmed host actions.
2. Build a Wasm module implementing the version 1 ABI documented by the starter.
   No native binary, installer, Git hook or build script runs on an end user's
   computer. Other languages can implement the same Wasm buffer/JSON contract.
3. Package the manifest and Wasm bytes (or declarative theme) as a single JSON
   file. Test through Import with synthetic `--demo` conversations first; catalog browsing
   may download public GitHub content.
4. Add the package and reproducible source/build instructions under `extensions/`
   in a pull request; CI validates it. After merge, a workflow pins `catalog.json`
   to the merged commit, recording immutable package URLs, byte lengths and SHA-256
   hashes. See the [extensions README](../extensions/README.md) for exact commands.
5. Maintainers review each listed version, its capabilities and the source to
   artifact relationship. A catalog checksum identifies reviewed bytes; it is
   not a signature or a guarantee that code is harmless. Updates need review too.

The in-app catalog reads `extensions/catalog.json` from this repository's `main`
branch. A new entry is listed only after it is merged and the catalog is pinned. Empty catalogs
are valid; imports allow development before a release is listed.

## Shop previews

Catalog entries may include a short `description` (at most 256 characters and
1,024 UTF-8 bytes, without control characters) and a `preview` object:

```json
{
  "preview": {
    "url": "https://example.org/releases/v1/preview.png",
    "sha256": "<64 hexadecimal SHA-256 digits>",
    "download_bytes": 12345
  }
}
```

Use an original or licensed PNG/JPEG screenshot showing the theme or plugin in
use. Pin its URL to an immutable release or source commit, then record the exact
file size and digest. Prefer a 16:9 image; the shop preserves its aspect ratio.
Offline demo theme fixtures show palette thumbnails using their actual colors. Clicking a demo
or installed theme thumbnail previews its full appearance in the normal app, with
Back to themes and Customize actions. Demo themes can be customized without installing
them first; saving creates an editable local copy and preserves the original package.
Remote themes download only when installed; installed themes can be previewed or
customized through the existing flow. Normal builds embed no extension or theme packages.
Editor-created themes may embed a separate local card cover; it replaces the palette
illustration and is center-cropped to 16:9. It is not a catalog preview URL and does
not change the conversation background.
The protector shows a deleted-row illustration. Other entries without an image
remain valid and show a built-in illustration.
Previews describe the listed version, including when an installed version has
an update available; they are creator-provided, not proof of compatibility.

Only visible shop cards request previews. Images use the credential-free,
public-IP-pinned HTTPS downloader with a five-second deadline and must match their
own hash and byte count. Preview loading does not block shop actions; an action
cancels preview-only work before starting.
Decoding runs on the existing cancellable worker: at most 256 KiB compressed,
4,096 pixels per edge, 4,194,304 source pixels, and 32 MiB decoder allocation
budget. Only a static image is decoded; thumbnails shrink to at most 640 x 360.
Missing, invalid or unavailable images fall back without blocking installation.
The UI retains at most eight thumbnails (at most 7,372,800 RGBA bytes), clears
changed-image metadata and releases them with its extension runtime state.
There is no preview disk cache, telemetry, new dependency, or plugin permission.

## Host contract

The `extensions` crate defines the versioned manifest, capability, action,
invocation, result and theme types. These serialized types are the compatibility
boundary; internal `client-core` structures and egui objects are not an SDK.
Unknown API versions and invalid packages are rejected before installation.

### Capability reference

Each capability is independent and requires user consent. An update requests
renewed consent; adding a read grant does not grant commands. The SDK currently
supports 64 capabilities, with at most 64 distinct declarations per manifest.
`external_navigation` and `style.icon_size` are Preview APIs from PR #937, not yet released.

> **Preview SDK — PR #411, not yet released.** `channel_control`,
> `server_control`, `role_control`, `moderation_control` and `media_control`, plus
> the reply, sticker and forward operations under `message_send`, require a host
> built from this branch.

| Capability | Granted behavior | Scope / confirmation |
| --- | --- | --- |
| `selected_message` | Read selected message text | A user-invoked `message` action only |
| `composer` | Read the current draft and propose replacement | A `composer` action; replacement requires Apply |
| `composer_status` | Preview: read the draft after typing pauses and show short status text beside the composer | Needs `composer` and one `draft` action; at most 64 bytes of single-line text; cannot change the draft, send, store or propose actions; results for an old draft, channel or account are discarded |
| `storage` | Read/replace one opaque local UTF-8 value | Per-account/plugin; 1 MiB disk limit and 256 KiB invocation budget |
| `rich_presence` | Contribute one bounded custom activity and restore it during activation | Preview; explicit panel/activation actions only; separate activity-sharing preference; revoked on disable/account change |
| `deleted_messages` | Enable host retention of already-loaded deleted messages | Activation only; bounded session memory, no deleted text sent to Wasm |
| `image_sharing` | Legacy compatibility capability | Activation output still validates, but emoji/sticker image fallback is now built in and cannot be controlled by a plugin |
| `appearance` | Return a bounded declarative theme overlay | Native colors/control metrics; no arbitrary drawing |
| `message_events` | Observe live create/update/delete events | Active accessible conversation; bounded best-effort delivery |
| `app_context` | Read connection, current user and selected channel | Current session, optional fields |
| `account_profile` | Read the current account's loaded avatar hash and own profile | Connected; optional display name, bio and pronouns; no credentials/connections |
| `guild_directory` | Read loaded joined servers | At most 100 names/IDs/icon hashes; no fetch |
| `channel_details` | Read selected-channel metadata, recipients and permission summary | Fresh accessible channel; at most 32 recipients; last-message ID/count require history access |
| `data_events` | Opt into fifteen granted app-data invalidation reasons | Requires `app_events` plus each reason's read grant |
| `channel_directory` | Read accessible cached channels with their parent and position | At most 100, plus up to 250 from the focus server; partial directory, no ordering promised, no fetch |
| `message_content` | Read loaded embed text, sticker labels, reply/forward markers and poll availability | Fresh readable selected timeline; 10 messages/8 KiB; no media URLs/bytes or poll details |
| `forum_data` | Read resident accessible child threads/posts and known flags | Selected readable parent/thread; 10 posts/6 KiB; no archive fetch or tags |
| `conversation_activity` | Read current typing IDs and a loaded pin page | Selected readable conversation; 8 typing IDs/20 pin IDs/2 KiB; no fetch |
| `channel_metadata` | Read loaded guild channel topic/category/thread metadata and permission decisions | Fresh readable selected guild channel; unknown remains optional; 6 KiB; no settings fetch |
| `member_details` | Read loaded guild member nicknames, role labels and matching server profile | Fresh selected member pane; 20 members/32 role IDs each/32 catalog roles; 6 KiB; no fetch |
| `message_details` | Read loaded message metadata: replies, mentions, attachment labels and reaction counts | Fresh readable selected timeline; at most 20 messages (12 with `timeline`); no text; attachment links need `attachment_urls` |
| `attachment_urls` | Preview: read validated HTTPS attachment and embed-media links, including signed Discord CDN URLs | Only the clicked attachment or embed, or attachments on the clicked message with `selected_message` and `message_details`. No bytes or fetch. Signed links may expire |
| `attachment_actions` | Preview: add one star overlay to attachments and embed media, and receive the clicked item's public metadata | The plugin returns at most 1,000 attachment IDs and 1,000 embed marks to paint saved stars gold; no bytes, fetch or extra read grant; the URL still needs `attachment_urls` |
| `media_picker` | Preview: show a bounded native thumbnail picker from a composer action | Composer results and pickers' own load-more follow-ups only; at most 200 items per page; thumbnails only for validated Discord CDN image URLs; the host downloads and decodes through the existing bounded media path; no arbitrary plugin networking |
| `relationships` | Read loaded friends, requests and restricted-account labels | Connected; at most 100; known flags distinguish unloaded lists; no fetch |
| `timeline` | Read ordinary loaded messages in the active conversation | Fresh readable timeline, at most 50 (12 with `message_details`); no deleted/ephemeral text |
| `members` | Read loaded members or DM recipients | Active channel, at most 100; no fetch |
| `presence` | Read cached status strings for that context | At most 100; no activity/private device payloads |
| `voice_state` | Read call state, the 64-ID participant list of the current call, and up to 128 roster entries with names, avatar hashes, mute, deafen and speaking flags across voice channels the account can view | Roster rows carry bounded, sanitized names; the roster keeps its own 16-KiB byte budget within the snapshot; no raw media |
| `read_state` | Read current channel unread/mention summary | Unknown unread remains distinct from false |
| `local_settings` | Read and propose changing seven local reading preferences | Zoom/sidebar/member list/GIFs/media links/smooth scrolling/scroll speed; changes require Apply |
| `notification_settings` | Read and propose changing device-local notification preferences | Sound volume, sound toggles and unread badge; changes require Apply; no Discord notification settings |
| `navigation` | Propose channel, Home, view, profile, message or search navigation | Existing native paths; each command requires Apply |
| `external_navigation` | Propose opening one reviewed absolute HTTPS URL in the browser | Preview; full 2,048-byte maximum URL shown and revalidated at Apply; native link-confirmation setting applies; no plugin networking |
| `local_notices` | Propose an in-app toast | At most 1,024 text bytes; requires Apply |
| `clipboard_write` | Propose replacing clipboard text | At most 4,096 bytes; requires Apply; no clipboard read |
| `voice_control` | Propose mute/deafen, leaving or watching/stopping a participant stream | Each command requires Apply and the same current call |
| `app_events` | Observe ready/navigation/context/connection/voice/settings changes | Other grants control accompanying data; this grant alone does not authorize background changes |
| `context_menus` | Add actions to user, channel, server and role context menus | The invocation names the clicked item by ID (a role adds its name and color); results follow the action's other grants |
| `interface_tweaks` | Switch on host-defined interface tweaks such as still typing dots, plain profiles, always-expanded roles, hidden request counts, one alert per direct conversation until read, hidden messages from blocked users, hidden profile notes, a larger stream preview or double-click to reply or edit | Activation and panel results only; a tweak stays on while any enabled plugin requests it and switches off when that plugin is disabled, fails or the account logs out |
| `interface_ui` | Replace the client's main panes with a bounded declarative row tree (indent, generic icon, tint, badge, emphasis, selected) whose rows may also carry a native voice join; row clicks invoke the plugin's declared `interface_click` panel action (the one reserved action id allowed to contain `_`) with the row id and a double-click flag, which Enter on a focused row or dock item also sets as the primary open action (Space is a single click), and `window` shows one native window beside the tree: the active call's stage or an accessible channel's conversation view; `dock` adds small server tiles at the left of the tree pane's bottom control row (the loaded server's icon via `guild_id`, or the label's initials when unknown, with hover labels, a selected ring and row-like click routing), and `add_server` appends the client's own native add-a-server button after them; `controls` picks the native buttons at the right of that row, left to right, from `disconnect` (only during a call), `mute`, `deafen`, `friends` (Preview; toggles the client's Friends page in place of the tree and window), `messages` (Preview; toggles the client's direct-message list in place of the tree and window) and `settings`, and the host always appends `settings` when missing so the plugin can still be turned off; a `native` join row shows the loaded voice channel's real name and, with `voice_connect`, its double click or Enter joins through the client's own join path (current mute and deafen, call-switch confirmation) with no Apply step, since the double-clicked host-labelled row is the confirmation (an unknown, non-voice or hidden channel leaves the row inert with the plugin's text); `size` asks for a window size while the layout shows | Activation, panel and event results restate the tree; `None` restores the normal layout; at most 512 rows, 256-byte labels, 32-byte badges, unique 64-byte row ids (unique across rows and dock items), indent at most 8, at most 64 dock items with 1-256-byte labels and snowflake `guild_id`s, no repeated controls, snowflake native channel ids, `size` 200-1600 by 200-1200 logical pixels (centered and clamped to the monitor, the previous placement restored afterwards, never saved); the host renders the window, dock icons, the add-server button, the controls and native join labels itself, so no message content reaches Wasm; other row-click effects still wait for Apply |
| `start_screen` | Replace the start screen's logo and copy with the plugin's own pre-rendered images and plain text | Preview; activation and panel results only; one bounded device-level file, shown on the connecting screen before any account loads and without running Wasm; the host draws nothing of its own design: up to four 2-bit palette cell images, each still or looping at up to 30 frames per second, stack top to bottom, then an optional title and subtitle in the normal font, scaled down only to fit (see the [image format](extension-sdk-actions.md#start-screen-preview)); an optional `window` size of 240-1,600 × 240-1,200 logical pixels is clamped to the monitor and centered while the screen shows, never saved as the window size, and the previous size, position and maximized state return afterwards; when several plugins set one, the lowest plugin id wins; disabling, removing or failing the plugin, revoking its grant, ending its account session or returning `start_screen: null` restores the default; the progress bar and **Use a different account** always stay |
| `background_effects` | Preview: change your own server, channel and conversation notification or mute settings from message and app events without asking each time | One change per event result; only those notification and mute actions, each still needing `channel_control`; rechecked when applied, dropped if the account or conversation changed, and skipped when the setting already matches |
| `message_send` | Propose sending text, replies, loaded stickers, a loaded-message forward, or opening the native attachment picker | Apply; selected accessible targets; picker discloses no file path/bytes to Wasm; preserves existing composition |
| `message_manage` | Propose editing, deleting or pinning a loaded message | Apply; native ownership/moderation checks |
| `reactions_control` | Propose adding/removing your reaction | Apply; known message and current reaction state |
| `read_state_control` | Propose channel/server read markers | Apply; existing read-state checks |
| `threads_control` | Propose creating, renaming or changing threads/forum posts | Apply; native channel/thread permissions |
| `relationship_control` | Propose friend requests, relationship changes, nicknames and user notes; open a friend DM | Apply; existing relationship and loaded-note checks |
| `account_control` | Read own status/activity preferences and propose profile, status and activity-sharing changes | Apply; profile readiness and native validation |
| `audio_settings` | Read audio preferences and propose processing, gain, local playback, device selection or a device refresh | Apply; selected IDs must remain in the host's private device lists |
| `voice_connect` | Propose joining/ringing or declining a call | Apply; connection/access checks; native call-switch confirmation |
| `camera_control` | Propose enabling/disabling your camera or selecting a host-known camera | Apply; same current call, capture availability and native permissions |
| `channel_control` | Propose channel creation/editing/deletion/reordering, channel notification settings, and DM/group controls | Apply; loaded targets and native permissions; destructive operations are identified before approval |
| `server_control` | Propose server-settings/emoji changes, creating an invite or leaving a server | Apply; loaded server/settings and native permission checks |
| `role_control` | Propose creating, editing, moving or deleting roles | Apply; native role hierarchy and permission checks |
| `moderation_control` | Propose role assignment, nicknames, kicks, prune preview/execution and member-list visibility | Apply; native hierarchy/permission checks; destructive actions are identified |
| `media_control` | Propose opening the native screen-share picker or stopping screen share | Apply; current-call checks; no source list or captured media reaches Wasm |

### Exporting plugin data

Preview. **Export JSON** in an installed storage plugin’s details saves the current
account’s committed JSON to a file chosen in a native dialog. It also appears below
standard plugin panels. Export stays available if the runtime pauses a plugin after
an error. The host checks for valid JSON before writing. The plugin
cannot initiate the export or read its destination. Keep the copy private, especially
when it contains signed links. Disabling the plugin or signing out leaves the copy intact.

### Attachment and embed stars

Preview. A plugin may declare one `attachment` action. The host draws its star on each
loaded image, video, audio and file attachment, and on each embed image, thumbnail and video,
including attachments in Components V2 messages. Clicking an attachment sends
`selected_attachment_ref` (channel, message and attachment metadata). Clicking embed media
sends `selected_embed_ref` (channel, message, zero-based embed index and media slot). The URL
is present only with `attachment_urls`. The string `values["marked"]` reports whether the
clicked star was gold (`"true"`) or empty (`"false"`). A missing mark can reflect a size
limit, so check storage before removing an item. The plugin returns at most 1,000
`attachment_marks` and 1,000 `embed_marks`. The host paints marked stars gold without
invoking the plugin for every rendered item. If several enabled plugins declare an attachment action, only one star is shown:
the plugin whose manifest ID sorts first. Audio embeds get no star.

### Composer media picker

Preview. A composer action may return a bounded `media_picker` instead of a panel. When a
plugin requests this grant, its composer actions receive draft text only if they declare
`needs_draft: true`. Serein shows a non-modal popover anchored to the composer button,
with All, Images, Videos, Audio and Files tabs and live search. Image items draw a thumbnail only from a `preview` URL that
validates as a Discord CDN image; video, audio and file items use icons. The host downloads
and decodes thumbnails through the existing bounded media cache, not plugin code. A primary
click appends the item's validated HTTPS `value` to the current composer draft; it does not
send. Right-click offers Send link, Copy link, Open message and Remove, which invoke the
declared panel actions with `values["media"]` set to the item id; Send and Copy still require
Apply. At most 200 items per page and 128-byte labels, subtitles and ids are accepted. A picker
may declare a `load_more_action` panel action with an opaque `next_cursor`; scrolling to the
end of the loaded items or filtering out all loaded items requests the next page with
`values["media-cursor"]`. The host appends unique items for the same open picker.
It stops after 40 pages or when a page adds no new items or repeats its cursor.
No media bytes enter Wasm.

### Custom Rich Presence

The preview [Custom Rich Presence plugin](../extensions/plugins/custom-rpc)
provides a native editor with validated fields and a local preview. It covers
activity type, application ID/name, details/state and links, large/small artwork,
two buttons, party size and timers. **Preview changes** is local; **Apply presence**
saves the configuration and contributes it through the host's presence pipeline.
Sharing must be enabled separately in Serein; the plugin does not turn it on.

**Stop presence** removes the contribution and disables saved automatic resume
while retaining the last applied fields. **Disable** removes the package and its
saved settings under the ordinary extension lifecycle. Account changes and logout
also revoke pending/current contributions. When several plugins contribute an
activity, the first in ascending plugin-ID order wins. Custom activity takes
precedence over detected game activity, which can resume when it is cleared.
Custom configurations and resolved activities each have a 3-KiB serialized limit.
The complete Gateway presence payload has a 4-KiB cap; when adding Spotify would
exceed it, the host omits Spotify for that update and preserves custom activity
and account status.

Creators use `RichPresenceOutput` and the `rich_presence` capability; `storage`
remains a separate grant. The [typed contract](extension-sdk-actions.md#custom-rich-presence)
documents Set/Clear, bounds, timers and `Element::ActivityPreview`. Existing ABI v1
plugins and original SDK output literals stay compatible. Unsupported older hosts
reject the new capability. This is an unofficial service path: synthetic preview
and sandbox checks are not proof of cross-client Discord behavior.

### App snapshots and confirmed commands

The [app data reference](extension-sdk-reference.md#app-data) and
[output/action reference](extension-sdk-actions.md#outputs-and-host-actions)
explain every field, command and bound, with examples. SDK authors use
`fn(AppInvocation) -> AppOutput` with the unchanged `export!` macro and
`dispatch_typed` for offline checks. These wrappers retain the original
`Invocation`, `EventInvocation` and `Output` APIs and flatten into ABI v1 JSON.
Unsupported capabilities/actions are rejected by older hosts; declaring v1 alone
does not make new capabilities available in an old build. Current hosts also
inject public `host` discovery into every invocation: API version 1, SDK revision
1 and supported capability/event names. `AppInvocation.host` is optional for
older hosts, and its SDK lists use strings to tolerate future names. Support is
not consent; discovery never bypasses required manifest validation or grants.

`app` contains separately granted optional `context`, `account_profile`, `guilds`,
`channel_details`, `channels`, `timeline`, `members`, `presence`, `voice`,
`read_state`, `settings`, `notification_settings`, `message_details`, `relationships`, `channel_metadata`,
`member_details`, `message_content`, `forum_data`, `conversation_activity`,
`audio_settings` and `own_presence` groups. A missing group
is unavailable or ungranted, not an empty dataset. Snapshot construction reads
already-loaded state without network or disk IO. The complete serialized snapshot
is capped at 64 KiB. Per-group budgets are 10 KiB for channels, 20 KiB for timeline,
6 KiB each for members, presence and channel-detail recipients, and 8 KiB for guilds,
including item overhead. The voice roster keeps its own 16-KiB budget (at most 128
entries with names, avatar hashes and flags, beside the 64-ID call participant list). The channel
directory first lists every channel of a focus server on its own budget of up to
250 channels and 48 KiB, then fills the shared
100-channel, 10-KiB budget with the rest; directory items are dropped from the end if
the snapshot would otherwise pass 64 KiB. The focus server is the `guild_id` of the
dock item an `interface_click` names, otherwise that of the selected dock item in the
plugin's last restated interface, otherwise the natively selected server. Directory
items carry `parent_id` and `position` so plugins can order them; the host promises
no order beyond the focus server first. Message details and relationships use at most 8 KiB and
4 KiB respectively, and share the remaining 64-KiB snapshot budget; they may
truncate earlier when other groups are present. Channel metadata and member
details each have a 6-KiB ceiling within that same global budget; member rows
are trimmed first, and groups can be omitted when no space remains. Rich-message
content (8 KiB), forum data (6 KiB) and conversation activity (2 KiB) also share
that ceiling; no new total snapshot allocation is authorized. The timeline
skips messages larger than 4 KiB and reports partial data. Granting
`message_details` also caps both timeline text and metadata rows at 12 when requested together, while preserving
the 20-KiB timeline byte budget. Execution fuel scales with invocation size
(10,000,000 base plus 1,000 per input byte), so budget follows the bytes the
host serialized, but work beyond linear in the input can still exhaust it. Bounded list responses
expose `truncated`; voice participant IDs are capped without a completeness flag.
No snapshot includes tokens, deleted/ephemeral text, attachment bytes, raw
voice/video/screen media or the unbounded client state. Attachment links appear
only when `attachment_urls` is granted, and no snapshot fetches media.
An active DM or private channel is eligible when accessible: granting timeline,
members or presence can expose that conversation's corresponding loaded data.

Foreground `message`, `composer` and `panel` actions may return one `effects`
proposal, at most 8 KiB serialized. The native result shows its exact action and
values and waits for **Apply**. Closing it does nothing. Apply rechecks the plugin,
grants, account/conversation, permissions and the specific voice call before using
the existing UI path. Navigation/search may then load ordinary service data, but
the plugin never receives a generic Discord command API. Clipboard writes never
read the clipboard; local notices are in-app toasts, not OS notifications. External-navigation
proposals show and revalidate one absolute HTTPS URL before handing it to the native browser flow;
they do not expose an HTTP client or DNS/public-IP pinning because the OS browser owns that request.

Supported local preference patches are zoom 50–150%, sidebar width 190–360 logical
pixels, member-list visibility, GIF animation, hiding media links, smooth scrolling
and scroll speed 25 through 300%. The separate `notification_settings` grant exposes
device-local notification toggles and sound volume 0 through 100%; it does not change
Discord account/guild settings or play a cue. Both patches require at least one
value, preserve omitted/null preferences at Apply time and reject invalid changes
without applying any fields. Changes use the ordinary local persistence path. The separate `voice_connect` and `camera_control` grants permit approved call
joins/rings and camera changes. Screen-source selection and recording are not
exposed. Read the [app-action reference](extension-sdk-actions.md#app-actions)
for messaging, threads, relationships, account and audio operations.

Four opt-in additions extend the same ABI without changing existing SDK structs:

- `data_queries` adds `ExtendedAppInvocation.queries` and approved request actions for
  message search, pins, archived threads, member search, profiles and GIF search.
  Results reuse Serein's bounded native views: at most 25 rows and 48 KiB total,
  with loading, error, truncation and next-cursor fields where applicable.
- `messaging_settings` adds the loaded account privacy snapshot and approved updates
  for DM, message-request, friend-source and game-DM preferences.
- `guild_folders` adds the loaded server-folder layout and an approved whole-layout
  update through the existing versioned, 1,000-folder/1,000-server native path. Updates
  carry the snapshot's `base_version` and reject stale full-layout replacements.
- `action_feedback` adds `tracked_app_action`. Supply a unique `request_id`; after
  **Apply**, the app-event handler receives `action_result` with `accepted` or
  `rejected` and a stable code (`accepted`, `context_changed`, `unavailable`,
  `invalid`, `denied` or `failed`). Acceptance means Serein admitted the action to
  its native path; it does not claim that a later network request succeeded.

Use `ExtendedAppInvocation` only when reading these fields. Existing
`AppInvocation` source remains compatible and ignores the additional JSON fields.
`data_queries` and `action_feedback` require one `app_event` action because query
completion and tracked results use that bounded, best-effort queue. Query
invalidations may be coalesced; always read the latest snapshot.

Approved convenience actions also open the native join-server flow, send a server
invite to a loaded friend, open emoji/member/role/invite/audit-log administration,
and open a group-DM editor. The native UI still performs its ordinary access and
permission checks. Integrations, webhooks and slash commands remain outside this
SDK surface.

One `app_event` action may observe `ready`, `navigation`, `context`, `connection`,
`voice` and `settings`. Settings events cover reading, notification, audio and own-presence/activity
preferences; each snapshot still requires its own grant. Context
events report loaded-data/freshness changes after navigation; use `message_events` for individual message changes. The additional
`data_events` grant opts into `account`, `channels`, `members`, `presence`,
`read_state`, `message_details`, `relationships`, `threads`, `roles`, `permissions`,
`recovered`, `reactions`, `pins`, `typing` and `polls` invalidation hints (21 event kinds total), each requiring the corresponding data grant
(`channels` accepts `channel_directory`, `guild_directory`, `channel_details` or `channel_metadata`; `members`
accepts `members` or `member_details`). `threads` requires `channel_metadata` or `forum_data`,
`roles` requires `member_details`, and `permissions`/`recovered` accept any of
`channel_metadata`, `member_details`, `forum_data`, `conversation_activity` or
`message_content`. `reactions`/`pins`/`typing` require `conversation_activity`,
`polls` requires `message_content`, and `message_details` accepts either its
namesake grant or `message_content`.
Recovery is an invalidation hint, not event replay or a promise all data is fresh. Without this
opt-in, existing observers receive only the original six variants. Repeated
pending detailed reasons coalesce by kind for each plugin. Pending app
changes are coalesced per plugin and share the message-event queue/rate bounds.
The host captures a fresh, separately granted snapshot at dispatch. There are no
timers or persistent plugin instances, and delivery is best effort. App/message
events and activation cannot return host command proposals; background events
cannot open panels. Granted `storage` and `appearance` outputs remain available.

The [App Toolbox example](../examples/extensions/app-toolbox/src/lib.rs) provides
an account/channel dashboard and explicit controls for the original 12 host-effect types.
[Conversation Actions](../examples/extensions/app-actions/src/lib.rs) demonstrates
the new typed `app_action` operations through a review form. Its `app_event`
observer returns an empty output, and it saves no conversation data.
[Guild Inspector](../examples/extensions/guild-inspector/src/lib.rs) separately
shows optional channel settings/thread permissions and the first five loaded
member details, with only its two read grants plus event grants. It does not
fetch settings, profiles or role catalogs. Unknown decisions remain distinct
from denial, and native actions still recheck permissions.
[Conversation Inspector](../examples/extensions/conversation-inspector/src/lib.rs)
shows rich summaries, loaded forum flags, typing/pin state and public discovery.
Polls have only an absent/unsupported marker; no questions/results are retained.
Forum tags remain unavailable. All three inspector/toolbox observers stay passive.

### Existing tools and message events

Actions are invoked by a message context-menu item, composer tool or panel
button. A plugin may also declare one `activation` action that runs in the worker
on enable/account load. An enabled plugin with granted `deleted_messages` capability
keeps already loaded deleted messages in the session window. Without that opt-in,
deleted payloads are released. Deleted text is red by default. Hover and a
local context menu can toggle that highlight or remove the retained row. They
never call Discord. Live service actions stay unavailable. Tombstone
reconciliation and disk-cache removal remain unchanged. Disabling the plugin, logout, lost channel
access and ordinary timeline eviction also clear retained deleted content. The
same 500-row / 4 MiB per-window budget includes both live and retained deleted
payloads. The optional `preserve_deleted_messages` activation output is accepted
for package compatibility; successful activation with the granted capability enables
retention, including existing protector packages with no-op activation. Input is
restricted to the granted context and bounded form values.
Results can propose a composer replacement or return native headings, text, rows,
separators, buttons, text inputs, checkboxes, dropdowns and integer sliders. Standalone
panel actions are available from Settings > Extensions. Composer actions appear in the composer Tools menu. Composer proposals require Apply, retain
the ordinary Send action and are discarded when their originating context is
stale. Account/session changes invalidate outstanding results.

The `message_events` capability allows one `message_event` action to receive
read-only create, update and delete snapshots for the active, accessible
conversation. The user must explicitly grant this access. Only accepted live
timeline events are eligible; history, search, cache loads, ephemeral messages
and other conversations are excluded. Create supplies channel/message/author IDs
and text; updates may contain partial fields; delete supplies channel and message
IDs only. Text is bounded to 16 KiB of UTF-8. The payload excludes attachments,
embeds and raw Gateway data. It can contain private conversation text when that
conversation is active, so grant access only to plugins you trust.

Event handlers run on the existing worker and may save `storage` or change
`appearance` with those separately granted capabilities. They cannot send messages,
replace the composer, open panels in the background or enable activation-only
features. Use a separate user-invoked panel to show results. The Message Counter
example stores only three saturating numeric counts, preserves malformed storage
until the user explicitly resets it, and never stores message text or identifiers.

Delivery is best effort, not exactly once or a complete audit stream. The host
requires a loaded message for updates/deletes; duplicate creates, including sends
already reconciled from a send result, may be skipped. The host
queues at most 32 pending invocations totaling 64 KiB and starts at most 10 event
invocations per second; overload drops events. Scope/account changes, lost
permissions and disabling discard pending work and reject stale results.
Reactive SDK handlers use `EventInvocation` and `dispatch_typed`; existing
`Invocation` handlers and their struct literals remain unchanged under ABI v1.
Older hosts reject the new capability/action in the manifest. They do not load
a message-event plugin merely because its manifest declares API version 1.

Emoji/sticker image fallback is built into the client and needs no extension.
Emoji and stickers usable in the current conversation keep their native Discord
send path. The account's session-reported Nitro entitlement controls animated and
external custom emoji eligibility and external server sticker eligibility.
Picking fallback artwork inserts an inline composer preview and never submits it.
Explicit Send uses `[name](public-artwork-url)` Markdown when the draft also contains
text. Serein renders these named links as inline artwork; other clients choose their
own link/preview presentation. A draft containing only artwork sends up to ten ordinary
image attachments after host validation, within an 8 MiB prepared batch limit.
Animated APNG stickers become GIF attachments. A newer text draft typed during
preparation is preserved. Existing file selections use the normal message path.
Artwork attachments display at 48px for emoji and 160px for stickers. Sending rows
have no Restore to composer action; failed/unknown sends keep their existing controls.
Normal attachment permissions and account upload limits still apply. Logout,
account changes and channel navigation cancel pending image preparation.
The retired Emoji & Sticker Images plugin is no longer offered. Its `image_sharing`
capability and output remain accepted under the existing activation/grant validation
for ABI compatibility, but have no effect on this built-in behavior.

Themes override named colors and native typography, spacing, padding and corner
radii, plus an optional embedded PNG/JPEG background with per-mode opacity and fit.
Settings > Themes > Create theme provides a native editor and portable export.
See the complete [theme API](theme-api.md) for fields, bounds and inheritance.

Plugins can request the `appearance` capability to return an `appearance` object
using that same theme schema. Creators can build native appearance settings panels
with dropdowns and sliders. Activation and separately granted event actions
can also return appearance values.
An action replaces that plugin's previous appearance object; omit it to leave the
current appearance unchanged, or return `{}` to remove its overrides. A plugin can
use granted `storage` to save choices and read them during activation on the next
account load. Activation does not receive conversation text. The host overlays
plugin appearances on the selected theme in ascending plugin-ID order; the last
explicit value wins. The user's own accent color setting still takes precedence.
Disabling a plugin removes its overrides; Ctrl+Shift+F12 resets community themes
and appearance plugins.

Preview `tick` actions can update that same appearance overlay on a host-controlled,
completion-paced schedule. They run only while signed in and enabled, only when the
shared worker is idle, and pause after failure until disable/re-enable. The host eases
hex colors between results; plugins receive elapsed `tick_ms`, not a render callback.

Appearance supports app-wide palette changes and shared native control styling, not
arbitrary code injection into egui, custom fonts, network access, or automatic Discord
actions. Layout replacement is limited to the separate `interface_ui` capability's
declarative row tree. Fixed-size custom-painted components keep their existing geometry.
Missing fields inherit the underlying theme.

## Safe execution diagnostics

Execution errors use fixed host messages and existing native error status. They
never include plugin output, message text, saved storage, raw Wasm error strings
or private invocation values. No diagnostic log or upload is added. Categories
identify a useful next check, not a complete crash trace:

| Host error category | Author action |
| --- | --- |
| `Fuel` | Reduce handler loops, JSON work or requested data; the budget is 10,000,000 fuel plus 1,000 per serialized input byte. |
| `Memory` | Reduce memory/table allocation; linear memory remains capped at 16 MiB. This category also covers engine allocation failure, not only hitting that exact cap. |
| `Stack` | Reduce recursion and stack allocations. |
| `Trap` | Check for panic, invalid memory access or arithmetic traps. No panic text is exposed. |
| `Input` / `InputLimit` | Check the action/input schema or reduce data, form values and storage. Public discovery counts toward the existing 256-KiB serialized invocation limit. |
| `Handler` | The ABI returned no response. Check SDK input decoding and output serialization; the host cannot infer which failed from an empty response. |
| `Output` / `OutputLimit` | Check output JSON/ABI buffer or reduce panel elements, text and storage. Existing output limits still apply. |
| `Capability` | Check the manifest, user grants and permitted action surface; an execution retry cannot grant access. |
| `Module` / `Execution` | Check required exports, import restrictions and runtime requirements. |
| `Invalid` / `Version` / `Limit` | Check document schema, supported API version or the relevant package/data bounds before execution. |

Native SDK `dispatch_typed` checks remain useful for decoding and serialization;
real sandbox checks exercise fuel, memory, exports and output enforcement. Neither
proves live Discord compatibility. No lifecycle tests are implied by these diagnostics.

## Resource and privacy limits

Wasm executes on an on-demand background worker with fuel, stack and memory
limits and no WASI or host imports. Each invocation gets a new runtime; it is
dropped when the call completes. Plugin execution never happens in a render or
audio callback. The application bounds package sizes, installed plugin count,
invocation input/output, panel complexity, queues and plugin storage.

| Resource | Limit | What it means for an author |
| --- | --- | --- |
| Compiled Wasm | 4 MiB | Keep the module small; the host validates imports and compilation limits too. |
| JSON package | 16 MiB | Includes the manifest and encoded payload. |
| Linear memory | 16 MiB | Includes decoding, handler allocations and output buffers. |
| Execution fuel | 10,000,000 + 1,000 per input byte | All guest instructions share this allowance. Larger inputs increase the budget for every handler, up to 272,144,000 fuel at 256 KiB. Even a single pass can exceed the budget. |
| Wasm call depth / interpreter stack | 128 calls / 256 KiB | Avoid deep recursion. |
| Serialized input and output | 256 KiB each | Count UTF-8 and JSON escaping, including nested storage JSON. |
| Manifest actions / capabilities | 16 / 64 distinct | Only the 64 supported capability names are currently accepted. |
| Panel | 64 elements / 8 row levels | Includes nested children; text and input values are at most 4 KiB each. |
| Plugin storage on disk | 1 MiB | Its practical size must also fit the smaller invocation/output budget. |
| App snapshot | 64 KiB | Individual lists have smaller budgets; see the [data reference](extension-sdk-reference.md#app-data). |
| Host proposals | 1 / 8 KiB serialized | A foreground action proposes one operation for Apply. |
| Reactive queue / rate | 32 pending calls / 64 KiB / 10 starts per second | Shared message/app events are best effort; excess work is dropped. |

Invalid output or exhausted Wasm budgets produce an execution error and can
disable the failing plugin. Snapshot collectors may instead return explicitly
partial lists, and reactive overload may drop events; handle both in your code.

Disabled plugins have no retained instance, worker, package or plugin data once
cleanup succeeds. Shared host code and bounded catalog metadata still cost some
application space. Freed allocations may remain in the process allocator; an
unchanged RSS reading alone does not mean an instance remains active.

Plugin storage is ordinary local data, not encrypted by Serein. Do not use it
for credentials. No extension diagnostics or private invocation data are
uploaded. Sandboxing and review reduce exposure but cannot prove absence of
bugs in the runtime or host; keep Serein updated.

The buffer ABI is documented in the
[authoring guide](../examples/extensions/README.md#abi-version-1). The demo uses
a separate bounded temporary `serein-extension-demo` profile; it can import local
fixtures and browse the embedded starter catalog/previews but cannot download a
catalog, preview or package. `Ctrl+Shift+F12` resets a
community theme if its colors make controls difficult to read.

## Network routing

Extensions cannot route Discord traffic. Proxy and DPI-bypass routing are a native
device-local setting under Settings > Network; proxy credentials stay in the OS
credential store under the existing `<account>.api-proxy` entry.
