# Discord compatibility — checked 2026-09-10

## Removing embeds from own messages (December 10, 2026)

Documented: the message flag `SUPPRESS_EMBEDS` (`1 << 2`) means "do not include any embeds
when serializing this message" ([message flags](https://docs.discord.com/developers/resources/message#message-object-message-flags)),
and Edit Message is a `PATCH` on that flag set; docs.discord.food's Edit Message entry
requires including all previously set flag bits when specifying flags. Normal-user delivery remains unofficial and
live-unverified; no account was used for this change.

Serein offers **Remove All Embeds** in the message menu for the signed-in user's own,
unsuppressed, embed-bearing messages (excluding Components V2, whose flag cannot be removed).
Plain activation opens a confirmation naming the for-everyone effect; holding Shift skips it,
matching the official client. The write is a single `PATCH` with the existing flags OR `SUPPRESS_EMBEDS` — no content,
no retry — and the row hides its embeds optimistically, restoring them on failure. The server
response and Gateway update remain authoritative.

## Stage channels (December 5, 2026)

**Documented Discord APIs only; live Discord Stage sessions remain unverified (verified with offline synthetic fixtures, bounded protocol/core tests, and mock HTTP/Gateway servers only).**

- **Channels and navigation.** Guild Stage channels (`type == 13`, `GUILD_STAGE_VOICE`) are admitted alongside regular voice channels (`type == 2`) in Gateway call allowlists (`calls.allowed`), channel navigation, quick switcher, moderation move targets, and text-in-voice chat (`supports_text()`). Stage channels are excluded from guild AFK channel selectors.
- **Stage instances and Gateway state.** Serein handles `stage_instances` snapshots during `READY` and `GUILD_CREATE` as well as incremental `STAGE_INSTANCE_CREATE`, `STAGE_INSTANCE_UPDATE`, and `STAGE_INSTANCE_DELETE` dispatches. Retained instances are scoped to admitted visible guild Stage channels and bounded to `MAX_STAGE_INSTANCES` (256 entries), `MAX_STAGE_INSTANCES_BYTES` (64 KiB), and non-empty single-line topics up to `MAX_STAGE_TOPIC_CHARS` (120 characters). `VoiceStateDto` separates `mute` (`server_muted`) from Stage audience `suppress` (`suppressed`) and decodes `request_to_speak_timestamp` (`request_to_speak`), retaining up to `MAX_GUILD_PARTICIPANTS` (512) participants per active Stage call while prioritizing speakers, the local user, and active hand-raises.
- **REST controls and suppression safety.** Documented Stage REST writes run single-shot without automatic write retries:
  - `PATCH /guilds/{guild}/voice-states/@me`: raises or lowers the local user's hand (`request_to_speak_timestamp` formatted as RFC 3339 or `null`), accepts a pending speaker invitation by clearing `request_to_speak_timestamp: null` while unsuppressed (unverified on live user accounts), declines a pending invitation or steps down to Audience (`suppress: true`), and allows users with `MUTE_MEMBERS` to move themselves onto Stage (`suppress: false`).
  - `PATCH /guilds/{guild}/voice-states/{user}`: lets users with `MUTE_MEMBERS` invite listeners to speak (`suppress: false`), move speakers to Audience (`suppress: true`), or dismiss hand-raises / invitations.
  - `POST /stage-instances`, `PATCH /stage-instances/{channel}`, and `DELETE /stage-instances/{channel}`: Stage Moderator (`VIEW_CHANNEL`, `MANAGE_CHANNELS`, `MUTE_MEMBERS`, `MOVE_MEMBERS`) controls to start (`privacy_level: 2`), update topic, and end live Stages.
- **Audio/video enforcement.** Joining a Stage starts suppressed in the audience while keeping the user's mute preference separate from suppression. While listen-only (`suppressed == true` or a pending invitation `suppressed == false && request_to_speak == true`), `can_speak`, `can_camera`, `has_stream_access`, and desktop `microphone_muted` strictly block microphone transmission, camera activation, and screen sharing; returning to Audience immediately turns local camera off.
- **Transport-only encryption fallback.** When Discord negotiates `dave_protocol_version: 0` on an eligible guild Stage session (unverified across live Stage deployments; established only by synthetic fixtures), media runs over mandatory `aead_xchacha20_poly1305_rtpsize` transport encryption without DAVE end-to-end encryption. For Stage voice/camera and Stage Go Live streams, Serein still advertises `max_dave_protocol_version: 1` and uses DAVE v1 automatically if Discord enables it, while accepting `dave_protocol_version: 0` on Stage channels only (skipping MLS key packages and DAVE waiting, hiding the E2EE privacy code, and preserving bounded speaker/video caps). Non-Stage calls and streams remain fail-closed on DAVE v1.

## Saved startup copy (December 4, 2026)

**Unofficial; recorded official-client traffic and offline checks only. Serein has not been
run against Discord with this change.** Discord's native client (Phoenix) shows a local SQLite
copy of the account before its Gateway connects (binary strings only, unverified). The owner's
official macOS client was recorded across two reloads and two full relaunches: every connect
sent opcode 2 Identify with `client_state: {"guild_versions": {}}` and no other keys, never a
RESUME, and received a full READY of about 2.6 MB each time (all guilds `data_mode: "full"`,
version as a top-level integer). The partial-guild path (`guild_versions`, `partial_updates`,
`initial_guild_id`) exists only in web-bundle code that desktop does not use, so Serein keeps
sending an empty `guild_versions` and a fresh Identify on every launch.

- Serein now shows the account's last known navigation from local storage while connecting
  (see the storage policy). Nothing about it is sent; the live READY replaces it.
- A restored login reads its account ID from the token's first segment (unofficial layout)
  to pick that copy and the remembered status. With a remembered status, Identify is sent
  without first waiting for the settings read, as account switching already did; the desktop
  client also identifies from its early fast-connect script before its main bundle loads.
  READY still decides the account; the hint never checks it.


Discord's desktop client inherits Chromium's spell checker. It underlines misspelled words,
and the text menu offers corrections, "Add to Dictionary", a switch and the checked
languages. Serein reproduces this locally in the composer with Hunspell dictionaries
(`spellbook`). The system language and English are checked by default. The language being
written is detected from the draft (`whatlang`), and its dictionary is loaded as well, so
bilingual drafts are checked in both languages. Nothing is sent to Discord; the personal
dictionary is not synchronized with the official client's.

## Game mentions (October 14, 2026)

The native composer offers `@game`, a searchable game catalog and application references
using `<@$APPLICATION_ID>`. This syntax is **unofficial**; service acceptance and rendering
by another Discord account remain **unverified**. Serein treats these as game references,
never user or role IDs, and does not add them to the user/role notification allowlists.
Names and icons come from the existing credential-free `/applications/detectable` route,
including entries without detectable executables. The request runs lazily on first game
search or a loaded timeline reference, independently of local activity sharing. Catalog
failures require an explicit retry and respect the request's rate-limit cooldown. The
loader scans already-loaded message text in memory to decide when to request the catalog;
no message text is sent by that lookup. It does not access game processes, account settings,
credentials or the microphone. Synthetic tests verify insertion, parsing and layout
semantics only.

## Profile badges, badge directory and badge settings — October 12, 2026

Newer badges include Account Age, Streaming, Game Time and Game Variety. They are tiered
badges with rarity and progress. The badge directory and badge hiding/reordering come from
a newer normal-client badge system. All of it is **unofficial** and absent from Discord's
public documentation and from Userdoccers as of this date. The routes, fields and rules
below were taken from the decompiled
[official mobile client](https://github.com/Wumpus-Central/discord-mobile-datamining)
(`modules/badges`, `BadgeId`, `LegacyBadgeIdMap`, `PendingBadgeSettings`). Live delivery
to normal accounts is unverified. The client lists the four tiered badges as beta
(`BETA_BADGE_IDS`). Badge management and directory updates sit behind the
`2026-08-badge-management` and `2026-10-badge-directory-updates` experiments. On
October 13, the owner's account showed no tiered badges in the official client either,
so they appear to be rolled out to some accounts only.

- **Catalog.** `GET /users/{id}/badges` returns `badges[]` with numeric `badge_id`s and
  these fields:
  - `owned`, `hidden` and `is_earnable`
  - `name`, `description` and `info_label`
  - `simple_icon_url`, `simple_icon_raster_url` and `complex_icon_static_url`
  - `rarity` (1 common, 2 rare, 3 epic, 5 mythic)
  - `tiers[]` with keys, names, art, `milestone_text` and `requirements[].threshold`
  - `current_tier` and `next_tier`
  - `progress[]` with current, threshold and helper text
  - `obtained_at` and `tier_obtained_at`

  Serein reads it beside every opened profile, as the official client does for badge
  art. The account's own catalog uses `/users/@me/badges`, as the clients do.
  On October 12, a live owner test returned `404 Not Found` (`code` 0) for both
  routes while Serein identified as web build 328,246. Unauthenticated requests to the
  same routes return 401, so the routes exist. After the shared client fingerprint was
  updated to the current web build, 634,304 (from the public `discord.com/app`
  `GLOBAL_ENV`), the catalog loaded with 22 entries. This suggests a minimum-build gate;
  Discord does not document one. Catalog PNG art can be large and is decoded within a
  4 MiB / 4096 px budget, then scaled to 256 px. The read is optional, bounded to 256 KiB and shares the profile's two-second
  enrichment deadline. Failures leave the profile's own badge list. The retained catalog
  is capped at 40 badges and 48 KiB, and at 12 tiers per badge, keeping a window around
  the current and next tiers. Over budget, Serein drops locked badges' other tiers, then
  tier art, then owned badges' other tiers, then locked badges. Owned badges go last.
  SVG icons are skipped in favor of raster art. Oversized optional catalog responses leave
  the loaded profile available; authentication failures still end the session. Limited
  catalogs remain read-only so a truncated owned list cannot replace account settings.
- **Profile row.** Profile badges keep their string ids, mapped to catalog numbers with the
  client's table (for example `premium_tenure_12_month_v2` → 1, `account_age` → 18).
  Owned, visible catalog badges missing from the profile response are added with catalog
  art. Badges the catalog marks hidden are removed. The row follows the catalog order and
  shows at most six badges, like the official client's `MAX_DISPLAYED_PROFILE_BADGES`.
  This also covers profile responses that omit the new badges, as observed for the
  owner's own profile.
  Non-hash `/badge-icons/` names (slugs up to 64 characters) are now accepted.
  Hovering a badge shows its art, name, tier and `info_label`.
- **Directory.** It shows owned badges, the account's earnable badges, art, date unlocked,
  rarity, progress toward the next tier and every tier. Other users' directories show only
  their owned badges.
- **Settings.** `PATCH /users/@me/badges/settings` takes `{"display_order": [ids],
  "hidden_badges": [ids]}`. Staff (22) is pinned first and is never sent; Nitro tenure
  (1) can be reordered but not hidden. Clicking one's own badges opens the customize menu.
  There, clicking a badge hides or shows it and dragging reorders it. Nothing is written
  until Save, a single request without retries. On success the cached catalog and badge
  row update in place. Demo sessions confirm locally. Viewing another user's progress
  (`with_progress`) and per-badge summary reads are not used.

## Profile cosmetics — October 11, 2026

Serein shows equipped avatar decorations, nameplates, profile effects and profile frames.
All four are unofficial normal-client behavior: none appears in Discord's public bot
documentation. Shapes come from the Userdoccers [user](https://docs.discord.food/resources/user#avatar-decoration-data-object),
[collectibles](https://docs.discord.food/resources/collectibles) and
[CDN](https://docs.discord.food/reference#cdn-endpoints) references. Layout,
palette and timing rules were checked against the decompiled
[official mobile client](https://github.com/Wumpus-Central/discord-mobile-datamining)
(`modules/collectibles`) and a public [catalog snapshot](https://github.com/aamiaa/discord-api-diff)
on October 11. Live delivery to normal accounts is unverified; offline fixtures do not
establish it.

- **Avatar decorations:** `avatar_decoration_data` on user objects, with guild member
  values overriding it in that server (member rows, message members and server profiles).
  Artwork is `/avatar-decoration-presets/{asset}.png` with `passthrough=true` for `a_`
  presets. It is drawn at 1.2 times avatars of 30 points or larger, and animates while
  hovered or on an open profile, like animated avatars.
- **Nameplates:** `collectibles.nameplate`, also overridable per member. The still is
  `/assets/collectibles/{asset}static.png`. The animated image comes from the
  mobile-client route `/media/v1/collectibles-shop/{sku}/animated`, which is fetched only
  while hovered. The official WebM is not decoded. Rows draw the right-aligned 16:3
  artwork over a left-to-right gradient of the palette color from 0% to 30% opacity.
  Dark and light colors are those observed in the client. Offline member rows and muted
  DMs show only a 10% image until hovered. Nameplates appear in server member lists and
  the one-to-one DM list.
- **Name styles (Nitro display-name styles):** `display_name_styles` on user and guild
  member objects (`font_id`, `effect_id`, `colors`), with a member's value overriding the
  user's in that server. The shape and the font and effect ids come from the official web
  client's public JavaScript (October 15, 2026); this is unofficial and live delivery is
  unverified. One to four 0xRRGGBB colours are accepted; anything else drops the style.
  Gradient effects spread every colour evenly across the name.
  Effects 1–8 (solid, gradient, neon, toon, pop, glow, prism, gummy) are drawn as still
  approximations: gradients across the name, and halo, outline or shadow layers behind it.
  Discord's animations are not reproduced. Fonts 1–16 except 7 use bundled OFL faces with
  the same family names (see `assets/README.md`); Néo-Castel (7), Hexagon (17), Default (11)
  and unknown ids keep the interface font. The bundled files may differ from the builds
  Discord serves. Chat, member and search rows show the colours and effect while the row is
  hovered; profile cards and the account panel always show them.
- **Profile effects and frames:** profile responses list them in `user_profile` and
  `guild_member_profile` `collectibles` (type 1 = effect, 3 = frame). The older
  `profile_effect.id` is accepted as the effect SKU, and a server profile's own values
  take precedence. Details come from `GET /collectibles-products/{sku}`. This is the
  same optional read the clients make. It is bounded to 256 KiB, has a two-second
  deadline shared with board enrichment, and is cached for at most 64 SKUs per session.
  Only an expired or challenged session fails the profile. Timeouts, oversized or refused
  products and other errors leave it without that cosmetic. Oversized and refused SKUs are
  remembered for the session so they are not read again. Effects and frames hidden in
  Settings skip this read.
- **Effects** play layers from `/assets/content/{hash}` or
  `/media/v1/collectibles-shop/{hash}`. They use the official 450 x 880 canvas scaled to
  the card, z-order, `start`, `duration`, `loop` and `loopDelay`, and a 500 ms intro
  delay. The timeline starts once every layer has loaded or failed, so a short opening
  layer is not skipped while it downloads. It restarts when the card reopens, and one
  shared random index picks among `randomizedSources`. With animation disabled or the
  window unfocused, the card shows `staticFrameSrc`, falling back to the first frame of `reducedMotionSrc`.
- **Frames** fetch static layers from `/media/v1/collectibles-shop/{sku}/{layer}/static`
  and scale them from `inner_width` (default 1200). Staples pin to the top or bottom and
  overflow by `overflow_top`/`overflow_bottom`/`overflow_horizontal`. Rails align inside
  the card height and are hidden when responsive and the card is at least 0.625 as wide
  as it is tall. Borders tile down the card. Back layers sit behind the card and front
  layers over it. The popout keeps the overflow on screen.

Unknown palettes, layer kinds, anchors, malformed values and expired items are dropped
without rejecting the user, member row or profile. Cosmetic editing is not supported. All
five are opt-in: they stay hidden, unrequested and without catalog reads until enabled in
Settings › Appearance › Profile cosmetics. This is a local display choice; nothing is sent
to Discord.

## Member moderation from the user menu — November 13, 2026

A server member's context menu offers Timeout, Kick and Ban, each behind a confirmation.
A timeout picks one of Discord's durations (60 seconds to one week) or removes the
timeout; a ban chooses how much recent message history to delete (none, one hour, 24
hours or seven days). An entry appears only when the account holds Moderate Members,
Kick Members or Ban Members and the target's roles are loaded (the open channel's member
list, its looked-up message authors, or the Members page) and rank below
the account's highest role. Owners keep their hierarchy exemption. The owner, the account
itself and members whose rank is not loaded are never offered, and administrators are not
offered a timeout. Discord remains the authority and may still refuse.

Kick keeps the existing `DELETE /guilds/{guild}/members/{user}` request. Ban sends
[Create Guild Ban](https://docs.discord.com/developers/resources/guild#create-guild-ban)
with `delete_message_seconds` (at most seven days) and expects an empty reply. Timeout
sends [Modify Guild Member](https://docs.discord.com/developers/resources/guild#modify-guild-member)
with only `communication_disabled_until` (at most 28 days ahead, null to remove). The
expiry is taken after the shared REST cooldown and route admission, so time spent
waiting is not subtracted from the duration. The bounded 64 KiB member reply must
identify the requested user and echo whether a timeout is set. These routes are
documented for bots; normal-account acceptance is unofficial and live-unverified.
Existing REST deadlines, write ambiguity handling and the single administration
request apply, and a failure stays in the confirmation. A definite
refusal can be retried there; a result that may already have applied cannot, and needs
a new confirmation opened from the menu. The server is always the clicked row's own:
a DM, friends or other row without a server never offers moderation in the selected one.

No audit-log reason is sent, bans cannot be listed or removed, and a user who is not a
loaded member cannot be banned by ID. Synthetic tests cover the permission and hierarchy
rules, request bounds, the timeout body and failure reporting. No live kick, ban or
timeout was performed.

## Guild voice moderation — October 8, 2026

Server mute/unmute and voice movement/disconnection use the documented
[Modify Guild Member](https://docs.discord.com/developers/resources/guild#modify-guild-member)
PATCH route with only `mute` or `channel_id` (null disconnects). A bounded 64 KiB
member response must identify the requested user; mute replies must echo the requested
value. Move completion is reflected by subsequent Gateway voice state, because the
member response does not identify a voice channel. Source roster membership and
loaded source/destination permissions are rechecked before dispatch. Existing REST
deadlines, write ambiguity handling and the single administration request apply.
Normal-account acceptance and live moderation have not been verified.

## Gateway recovery after failed resumes — October 8, 2026

An established connection first attempts to resume using the service-supplied
resume address. After three consecutive failed resume attempts, it discards the
old session, sequence and address, then identifies through the original validated
gateway URL. Successful READY/RESUMED resets that counter; explicit recovery
cancellation does not consume it. Existing connection deadlines, capped backoff
and the six-attempt initial-login limit remain unchanged.

Close codes received before HELLO follow the same policy as established sockets:
expired credentials stop, invalid or expired sessions require a fresh Identify,
and resumable closes retain their session within the failure budget. This follows
Discord's documented [disconnect fallback](https://docs.discord.com/developers/events/gateway#handling-a-disconnect)
and [Gateway close codes](https://docs.discord.com/developers/topics/opcodes-and-status-codes#gateway-gateway-close-event-codes).
Normal-account use remains unofficial. Local WebSocket regressions exercise the
recovery policy; they do not establish the cause of issue #577's macOS Wi-Fi
failure or prove live Discord recovery.

After READY, Gateway traffic Serein cannot read no longer ends the connection:
a corrupt compressed frame, an unreadable packet or dispatch (a failed READY
included), or an unsupported opcode starts a fresh session. It identifies again
and never resumes, because the resume cursor has already moved past the unread
event. The waits are 30, 60 and 120 seconds, and the fourth failure within 30
minutes stops the connection as before. That limit is local policy, not a
verified Discord quota; how the service weighs repeated identifies from a normal
account is unverified. Stop-listed close codes, capacity limits, a refusing event
queue and Serein's own input faults still stop without a retry, and the initial
login is unchanged. Each close, recovery and stop is recorded with fixed labels
(cause, close code or opcode, handled dispatch name) for the diagnostics log and
report. Local WebSocket regressions cover this policy; the cause of issue #1043
is not established.

## Profile boards — October 7, 2026

The full profile reads game widgets from the existing on-demand profile response,
then optionally resolves their names and artwork with at most two bounded
`GET /games` requests using repeated `game_ids` query parameters. Current `media.cover`
and `media.icon` hash/Discord-proxied URL assets are supported alongside legacy
image hashes. Arbitrary external artwork URLs are not fetched. Favorite Game, Games in Rotation, Games I've Played and
Want to Play display service-supplied entries, comments and tags. Missing or
restricted boards remain unavailable; failed metadata lookups retain the game ID
without substituting another game's title or artwork. Application-provided stats
widgets and board editing are not supported. The Activity tab uses current
presence, including while profile metadata is loading; an empty presence snapshot shows “No activity shared.” When the person is in a server voice channel that this account can view, the Activity tab and the compact card add an “In voice” card. It is built only from the voice states the Gateway already delivered (unofficial `READY` guild `voice_states` and `VOICE_STATE_UPDATE`), with no extra request. Its Join button uses the existing guild voice join, which never rings and asks before leaving another live call; the channel opens only once the join starts, and a refused join keeps the card open with its reason. Join is disabled, with the same reason the call buttons give, whenever that join would be refused: this device already holds a call in that channel (a failed one is dismissed from the call card first), the room already holds 64 people, `CONNECT` is missing, voice is unavailable, the account is offline or in the preview, or an earlier switch is still leaving its call. A full room is refused before any switch leaves the current call. Private calls are not listed there because their conversation already offers them. Selected-user historical activity is not yet loaded. Optional board and collectible enrichment run together, each with a 600 ms deadline, so a slow read cannot hold the card; without it the card still opens complete, just without those names or artwork.

The primary reverse-engineering references are the Userdoccers
[profile response](https://docs.discord.food/resources/user#get-user-profile),
[game widget schema](https://docs.discord.food/resources/widgets#game-widget-object),
[game metadata lookup](https://docs.discord.food/resources/game#list-games), and
[application cover/icon CDN paths](https://docs.discord.food/reference#cdn-endpoints).
The current request serialization and `media` shape were also checked against the
[public web client](https://discord.com/assets/web.90d3ab34abfe98da.js), build 630444,
on October 7; older community game documentation still describes the legacy fields.
These are unofficial normal-account interfaces, not Discord's public bot API.
Normal-account acceptance and cover availability remain unverified; synthetic
fixtures and offline checks are not service-compatibility evidence.

## GIF favorite synchronization — October 2, 2026

Opening the GIF picker lazily reads account favorites through the unofficial
`GET /users/@me/settings-proto/2` route. After a successful read, explicit star
changes save one URL using a fresh read and `required_data_version`. Failed,
conflicting or unconfirmed writes are never automatically retried; Refresh from
Discord restores synchronization. Existing local favorites remain a bounded
fallback and are never uploaded in bulk. Previously loaded remote favorites that
disappear on refresh are removed locally. The client accepts a complete favorites map of up to 4,000 entries and 1 MiB.
These are local limits. Writes preserve unseen entries and unknown fields.

The [primary FrecencyUserSettings schema](https://github.com/dolfies/discord-protos/blob/f5c06d6f5764a66302f7eede675fd703c31be08a/discord_protos/discord_users/v1/FrecencyUserSettings.proto)
establishes the URL-keyed favorite map, source, format, dimensions and order.
The [maintainer's endpoint reference](https://docs.discord.food/resources/user-settings-proto#modify-user-settings-proto)
specifies replacement of a supplied top-level subtree, so the complete raw
favorites subtree, tooltip setting and unknown entry fields survive each edit.
Returned saves must confirm the changed entry and unchanged other entries.
Service normalization may conservatively report an unconfirmed save; inspect via
Refresh before a deliberate new change.

Supported Tenor/KLIPY image sources reuse native previews. Video-only sources are
retained verbatim and show a placeholder, without converting or downloading an
invented image URL. Unsupported hosts/formats remain untouched on the server and
are omitted from the native projection. The native projection shows highest wire order first with URL tie-breaking;
a new entry receives the highest order plus one. Distinct local fallback entries
reserve space before remote entries when the combined list exceeds 100. A late
initial cache is skipped after an explicit star or removal-history overflow so it
cannot undo newer actions. Same-account reconnect clears interrupted requests and
requires a fresh read before another explicit server write. Cross-client ordering and normal-account service acceptance remain
unverified. No live account or service write was used for verification.

## Custom Rich Presence - September 28, 2026

The **Custom Rich Presence** catalog plugin adds an independent native implementation of
[Vencord CustomRPC](https://vencord.dev/plugins/CustomRPC). Enable it in Extensions, open its
editor, enter a nonzero Discord application ID and name, then Preview or Apply. Playing,
Streaming, Listening, Watching and Competing support details/state links, two artwork slots,
two link buttons, party size and elapsed/local-midnight/custom UTC timers. A draft preview
uses placeholder artwork; Apply resolves registered keys and public HTTPS images using the
existing Discord asset service. The editor reports sharing and resolution errors.

Saved settings resume on plugin activation. Stop preserves settings but disables resume;
disabling removes the contribution and extension data. Custom presence overrides detected
activity while sharing is enabled, and Stop restores detected activity. Invisible suppresses
publication. LocalDay refreshes once a minute and fails explicitly if native timezone lookup
is unavailable. The plugin requires an application ID even for text-only presence.

Both author configuration and resolved activity are bounded to 3 KiB of serialized JSON.
The aggregate Gateway packet stays within the documented 4-KiB sending limit; linked Spotify
is omitted when it cannot fit alongside the chosen activity and custom status. All limits are
byte limits, including JSON escaping. No plugin networking, credentials or reactive publishing
is exposed. The native card shows text, artwork and timers; the editor additionally previews
button labels and party size. Peer visibility and service acceptance of these unofficial
normal-account rich-presence fields remain unverified; synthetic tests do not establish them.


## Message pictures and gifv - September 23, 2026

A single chat image fits inside 550 by 350 points, the 11 to 7 mosaic cap used by the official client.
The image keeps its aspect ratio. Opening it draws the file at its own pixel size when that fits the window.
Scroll zoom enlarges it. A larger file fits the window first.

A still message picture requests an unofficial media-proxy WebP with `quality=lossless`, sized to the texture.
An animated GIF or WebP requests a sized proxy GIF first.
`quality=lossless` and `animated=true` are unofficial.
An AVIF attachment that Discord flags `IS_ANIMATED` requests animated WebP through the same unofficial proxy
path. It has no GIF fallback, because this client has no AVIF decoder. An unflagged AVIF stays a still.
On 2026-12-16 one live animated AVIF attachment (an AVIF image sequence) was checked: with `animated=true`
the proxy returned an animated WebP with all 20 frames, and without it a still WebP. Other AVIF files are untested.
A rejected request stays a placeholder.
Tenor and Klipy previews stay on their original URL.

A gifv embed with an allowed MP4, MOV, or M4V URL fetches that file and plays the frames through the platform video decoder.
A WebM URL stays on the poster or GIF path, because this decoder does not read WebM.
If the clip does not decode to at least two frames, the embed falls back to its GIF or poster.
Live acceptance of the proxy query is unverified.

With Animate GIFs off, a picture shows the same still as before and plays like the official client's
"Automatically play GIFs" off state: while the pointer rests on it in a focused window, and while it
is open in the viewer, the animated rendition (or the gifv clip) is requested beside the still and
replaces it once frames arrive. Moving away shows the still again; unplayed frames are released after
five seconds, and a request the pointer left behind is cancelled after three frames.

## Slash commands - September 22, 2026

Typing `/` opens a native, searchable command picker with built-in/application filters,
keyboard selection and a bounded argument form. Local commands are `/gif`, `/sticker`,
`/me`, `/msg`, `/shrug`, `/spoiler`, `/tableflip` and `/unflip`; they reuse existing
message, DM and media flows. Scheduled sends (`/schedule`) are not implemented.
Select with Up/Down and Tab/Enter, or click a row. Selection fills the composer;
the next explicit send executes a built-in. App command arguments appear as compact
labeled fields inside the composer, with contextual help above it. Use the composer
Send button or the configured Send Message shortcut (Enter by default) in a text
argument to submit; Tab moves between fields. Click
the command name to return to the picker. `/msg @user [text]` opens an existing DM (or a new friend DM) and
stages text for review without replacing an occupied destination draft. `/gif [query]`
and `/sticker [query]` open the existing picker. Failed app submissions expose the
error and retain fields behind Edit again; retries require another explicit submission.

Application discovery uses the unofficial normal-account
`GET /guilds/{guild}/application-command-index` route for guild conversations and
`GET /channels/{channel}/application-command-index` only for one-to-one bot/app DMs.
Regular and group DMs have no channel index: Discord refuses that route there, so they
ask only for the account index below (only `PRIVATE_CHANNEL`-context commands are offered
outside bot DMs, and guild-only commands stay excluded). A refused channel index in a
bot DM likewise falls back to the account index instead of discarding it; that partial
catalog carries the failure separately, stays usable, and does not auto-refetch, so
the picker offers Refresh without losing the commands that did load. A partial catalog
in a guild leaves either index missing, so guild-scoped definitions or permission
overrides are unknown: its commands stay listed with the warning and Refresh, but slash
submission, autocomplete and attachment staging wait for a clean refresh first. A partial
catalog outside a guild (the DM fallback) stays submittable. A one-to-one DM
with unreadable recipient metadata is treated as unknown, not human, and still attempts
the channel index; BOT_DM-context commands Discord returned from that channel index
stay usable there, while account-index copies gain no such eligibility. Hovering a
message never auto-retries a partial catalog; context menus offer Refresh instead.
As before,
omitted `contexts` metadata is treated as allowed everywhere and
`integration_types`/`USER_INSTALL` is not separately verified; Discord remains
authoritative for private-channel eligibility.
The [maintained client implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/abc.py#L2403-L2457)
establishes these routes and their rate-limit sensitivity. The active conversation's
catalog loads on demand and is reused until navigation, invalidation or explicit refresh;
typing filters locally. Account-installed commands from `/users/@me/application-command-index` are merged into
the conversation catalog (deduplicated by command ID, filtered by context), and
`GUILD_APPLICATION_COMMAND_INDEX_UPDATE` / `USER_APPLICATION_UPDATE` /
`USER_APPLICATION_REMOVE` gateway events invalidate it. A `202` response means Discord
is still building the index and is retried up to three times at five-second intervals.
Activities remain excluded.

Slash submissions use type `2` on the existing unofficial `POST /interactions` route,
including the active Gateway session, nonce, received command ID/version and validated
typed arguments. Root commands, subcommands and one subcommand-group level support strings,
integers, numbers, booleans, static choices and user/channel/role/mentionable IDs.
Entity pickers use already loaded account data; they do not fetch a complete directory.
String arguments without choices offer the same member suggestions after a trailing `@name`,
inserting a `<@id>` mention as Discord's string fields do; bots receive it as plain text.
Required fields, declared limits, choices, command context and channel access are checked
before sending. Serein requires Send Messages (Send Messages in Threads for threads) for
all slash commands, plus Use Application Commands for guild application commands. The picker and
submission path also check default member permission bits and received application/command
overrides for the current user, roles and channel. User overrides precede role overrides;
role allows win among matching roles, and threads inherit the parent channel's rules.
Owners/administrators bypass command restrictions. Apps with no available commands are
hidden from the rail, and read-only channels disable the composer and all slash commands.
Permission changes that invalidate the catalog cause it to reload; changes made solely to
server command overrides may require the picker's Refresh action. These index fields are
[unofficial account metadata](https://github.com/dolfies/discord.py-self/blob/master/discord/types/command.py#L141-L171).
Discord remains authoritative, and bot-internal access checks cannot be predicted locally.
Age-restricted commands are omitted until account/channel eligibility is supported.
The inner command guild ID is
included only for guild-scoped definitions, independently of the invocation channel's guild.
See the [official command schema](https://docs.discord.com/developers/interactions/application-commands)
and [maintained submission implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/commands.py#L931-L973).

Autocomplete-enabled scalars send type `4` interactions with `focused: true` on the
focused option (patched inside the chosen subcommand/group), debounced with stale
responses dropped by nonce; replies arrive on `APPLICATION_COMMAND_AUTOCOMPLETE_RESPONSE`
and are bounded to 25 choices. Attachment arguments upload first, then submit with
`data.attachments` and the option value as the attachment index; uploads are never
auto-retried after an ambiguous failure. User and message context commands (types `2`/`3`)
appear in the user and message menus and submit with `target_id` and empty options.
Submissions echo the raw index command in `data.application_command`, include
`attachments: []`, and send `analytics_location: "slash_ui"`. Gateway
`INTERACTION_CREATE` / `INTERACTION_SUCCESS` / `INTERACTION_FAILURE` /
`INTERACTION_MODAL_CREATE` are correlated by nonce, falling back to the interaction ID. Commands run only
after an explicit submit and are never automatically replayed. Existing Gateway success,
failure, modal and private-reply handling is reused; HTTP acceptance is not application
completion. Offline fixtures and loopback HTTP checks cover the local contract; live
normal-account discovery, execution and application responses remain unverified.

## Stickers - September 20, 2026

The composer media picker has a Stickers tab with local name/tag/source search,
collapsible server and standard-pack groups, a section rail, session-only recent
choices, and a hovered preview. Clicking a sticker sends it as a separate message
and preserves the typed draft. Reply references, pending/failed delivery and the
existing nonce reconciliation are reused; uncertain writes are never retried.
Channel send and external-sticker permissions gate selection. Server stickers
outside their source server (including DMs) also require a session-confirmed
Nitro or Nitro Basic entitlement (`premium_type` 2 or 3), populated by READY and
updated by the current user's USER_UPDATE. Missing, unknown, Classic, or expired
entitlements do not unlock external stickers. Local selection and send checks
share this gate; Discord remains authoritative. There is no purchase flow. See
[Discord subscription benefits](https://support.discord.com/hc/en-us/articles/115000435108-What-are-Nitro-Nitro-Basic).

Sticker image fallback is built into the client. Stickers that pass this native
gate still send as stickers. Unavailable native selections enter the composer as named
artwork links. Explicit Send keeps Markdown links alongside text. A single explicitly static PNG or
GIF sticker uses a named link requesting a lossless 160px preview when embeds
are allowed. Other artwork-only drafts use attachments with the usual permission
checks. Older drafts used the same bare PNG route for static and animated stickers.
The upload worker inspects these bytes and transcodes APNG to GIF to retain animation.

Standalone public Discord PNG and GIF sticker links (bare or named) use the
native sticker renderer in the timeline, even before a preview arrives. The
renderer requests the original artwork by ID and hides only the matching
image or GIF preview. Captions, spoilers and suppressed previews keep their
ordinary handling. This link convention is unofficial. Preview generation
and rendering by other clients are unverified.

Received `sticker_items` and legacy `stickers` render transparent artwork in chat.
Clicking opens details (artwork, name, source) and related previews; View More Stickers
opens the source in the picker. When the loaded sticker names a server this session does
not know, the card says it is from an invite-only or unavailable server; failed loads
offer an icon retry. Standard packs and missing metadata load only on demand. Guild
catalogs hydrate from READY/GUILD_CREATE and GUILD_STICKERS_UPDATE. The official
[sticker resource](https://docs.discord.com/developers/resources/sticker) and
[Create Message](https://docs.discord.com/developers/resources/message#create-message)
document the object/REST shapes; normal-account interoperability is unofficial
and live-unverified.

PNG, APNG and GIF use the existing bounded image worker and animation preference.
GIF uses the media host specified by Discord's
[CDN reference](https://github.com/discord/discord-api-docs/blob/main/developers/reference.mdx).
Lottie JSON is fetched from Discord's documented CDN endpoint, capped at 512 KiB,
and rasterized off the UI thread to one 320px static PNG preview. The rendered PNG
shares the account-isolated image disk cache, so reopening a received sticker or
picker entry does not parse or render it again. Unsupported Lottie features retain
the sticker name and an unavailable placeholder. Long APNG/GIF animations share the
existing frame/pixel limits and may remain static. Sticker upload/edit/delete administration
and synchronized cross-device favorites are not included.

`--features demo -- --demo --demo-stickers` seeds an original offline catalog,
received message and picker. Tests use only synthetic data/local HTTP. Native
computer-use capture is blocked in this environment by a missing native pipe;
framebuffer previews do not verify OS input, accessibility or live compatibility.


## Server-wide member lookup (September 17, 2026)

`@name` autocomplete requests matching members beyond the first 100 subscribed
sidebar positions.
Queries use Gateway opcode 8 and nonce-matched `GUILD_MEMBERS_CHUNK` replies;
no administrator permission or bot-only REST member search is used. The
[documented Gateway request](https://docs.discord.com/developers/events/gateway-events#request-guild-members)
specifies the wire shape; normal-account interoperability remains unofficial and
live-unverified. Name matching is controlled by the service; numeric queries request
an exact user ID. Results are capped at 100 matches. The unfiltered live sidebar
still retains its first 100 positions and has no search field. Lookups are on
demand, debounced by 350 ms, spaced by at least one second, and time out after
15 seconds. No complete directory is downloaded. Offline debug validation covers
remote nickname mention insertion, stale replies and response limits.

## Chat links — October 8, 2026

Clicked message and embed links matching HTTPS `/channels/{guild|@me}/{channel}`
with an optional message ID navigate inside Serein. Exact discord.com and legacy
discordapp.com hosts, including www, ptb and canary, are recognized, case-insensitively
and with the default HTTPS port. Valid query/fragment suffixes do not change the
target. Raw routing paths are validated before URL normalization; encoded paths,
dot segments, credentials, non-default ports, spoof hosts and malformed IDs are
not internal routes. Parsing is capped at 2,048 bytes.

Bare message URLs and angle autolinks render as destination pills: channel-kind icon and
name, then a message glyph or, for forum posts, the forum and post names. A link to
another joined server shows that server's icon and name. Channel and conversation names
come only from local metadata the session may view and read; rendering never fetches
metadata. Unknown or hidden destinations use a generic label. Masked Markdown links
retain their author-chosen text, code stays literal, and concealed spoilers do not expose
or activate a pill. Copying a selected pill copies its original URL. Adjacent copies of
the same URL stay separate pills, so a selection covering both copies both URLs. Pointer
and keyboard activation use the same internal route; explicit Open in Discord controls
still open the browser, and unrelated links retain existing confirmation behavior.

Known channels can be in another joined server, an existing DM/group DM, a thread
or a forum post (whose destination is the thread channel, not its parent).
Guild/channel identity and current view/history permissions are checked first.
An absent thread can be admitted from the existing bounded archive page through its
normal permission and metadata-budget guards, or by one bounded documented channel read
of that ID — the same read an unresolved channel mention already makes. That read is
allowed only inside a joined server, at most one at a time, and admits only a thread whose
loaded parent this session may view; a second click shares it, the link opens when it
lands, and it expires after sixty seconds or on any navigation of the user's own. A DM,
another server's channel or a channel that is not a thread of a viewable parent stays
unavailable. Unloaded archives, unknown channels and unsupported channel kinds remain
unavailable; navigation does not discover arbitrary channels, join servers, open unknown
DMs, unarchive threads or join calls.

A message the service flags as a thread starter shows the card Discord hangs under it: the
thread's name and message count, then its latest author, reply and relative time, with the whole
card as the open affordance. A thread this session has not loaded is named and previewed through
the bounded card reads described under “Thread card previews” at the end of this document.
Clicking the card makes the same single channel read the chat-link path uses, and the thread
opens when it is admitted. Like an archive-opened thread it stays one transient conversation,
retired when the user navigates elsewhere, so a later visit previews it again with one bounded
read.

Fresh loaded messages, including an eligible dormant resident window that holds the
live target, scroll and highlight locally without recent-history or saved-cursor
revalidation; a restored window without it is not presented as loaded. Other message
targets reuse the bounded 50-message request for the window before the target. One request-scoped target
survives consumption of the UI scroll cue; completion verifies the exact message ID,
not just a neighboring result. Repeated pending clicks share the request. Superseded,
wrong-channel and old-session responses cannot settle the current target. Known
deletions report deletion; a successful page without the target reports that it was
not returned and may have been removed or become unavailable, not proof of deletion.
Offline misses leave the current conversation, draft and navigation unchanged. An
active window marked Stale by disconnection is not treated as Fresh; previously
Fresh dormant windows still use their permission/identity/mutation eligibility guards.
Ordinary reselection of an untouched dormant window that is under five minutes old and
ends at the channel's latest known message skips the recent-history request (see
`docs/storage-policy.md`). This is **unverified**: it assumes the gateway dispatched
every message, edit and reaction for that channel meanwhile, which may not hold for
very large servers; the age cap bounds the window. A direct conversation still sends
its existing call-state synchronization on open.

Hover/press preloading is **unofficial** behavior: it sends the same recent-history request
a click would send, earlier, for a conversation the pointer rests on for 120 ms or presses.
It is not a crawl: one request in flight, at most twelve per minute, no repeat within five minutes
for an unchanged conversation, no pagination. It uses only spare REST capacity and gives up
during the shared cooldown instead of waiting, so it never delays a click. Hovers that never become
clicks still cost requests, which the official client does not make, so it is off by default
since November 11, 2026; the owner can turn it on in Settings › Chat › Channel list, and a
previously saved choice is kept. Resting on a person for 300 ms requests the same
**unofficial** extended-profile route a card opens, with the same query and server context,
under its own one-in-flight and twelve-per-minute limits; that route is rate-limit sensitive,
so this is the preload most likely to meet a cooldown. Resting on the GIF button requests the
picker's existing home and favorites reads. Home hover retries are capped at twelve per minute;
fresh cache hits send no request and explicit picker retries keep their normal behavior.

The wire history route and permission requirements are documented in Discord's
[Message resource](https://docs.discord.com/developers/resources/message); forum/thread
relationships are documented in [Threads](https://docs.discord.com/developers/topics/threads).
Compact presentation and normal-account navigation are **unofficial compatibility**,
not a documented native UI contract. Source comparisons included Discohook's
[approximation renderer](https://github.com/discohook/discohook/blob/3e339e2f3fbe2c13570d25c1a5a52877c94f4fb2/packages/site/app/components/preview/Markdown.tsx#L432-L505),
Vencord's [exact returned-ID check](https://github.com/Vendicated/Vencord/blob/718c867256a9d181edc7a534afb296b9bb41ab58/src/plugins/messageLinkEmbeds/index.tsx#L133-L164),
Dissent's [loaded-row navigation](https://github.com/diamondburned/dissent/blob/6ff6182b1eac30d57e9c9c995942317eb42e3bf6/internal/messages/view.go#L398-L419)
and Abaddon's [selection-aware generic links](https://github.com/uowuo/abaddon/blob/7b3a4ff97ae6490a15adaa0a792ea9225c4c9e51/src/components/chatmessage.cpp#L881-L912).
These are pinned source inspections, not live client tests. Verification uses
synthetic data only; live Discord interoperability remains **unverified**.

## Forum post context menu — September 15, 2026

Forum/media post cards and sidebar entries support right-click and Shift+F10.
The menu reuses read acknowledgements and device-local favorites, and adds
follow/unfollow, close/reopen, lock/unlock, title editing, pin/unpin and confirmed
deletion through Discord's channel and thread-member routes. Owner/Manage Threads
permissions gate edits; locking, pinning and deletion require Manage Threads.
Thread mute durations and notification levels use the unofficial
`PATCH /channels/{id}/thread-members/@me/settings` route for followed posts.
One bounded, session-only details snapshot is loaded on demand. Archived cards
reuse the existing single transient channel admission without selecting the post.

Rename completion accepts an already observed matching name without restoring mutable
thread details from the REST response. A concurrent update may also change lock/archive
state, so the next menu opening reloads those details. The single retained owner ID still
requires current View Channel access before enabling edits. Synthetic regressions cover
rename echoes, a later conflicting name and revoked access; live behavior remains unverified.

The **Edit Tags** submenu toggles one tag at a time. The client reads the post and its forum,
applies the toggle to the post's current `applied_tags` and sends the result with
`PATCH /channels/{id}` (documented, at most 5), so a tag added elsewhere since the menu loaded
is kept and tags the forum no longer offers are dropped. The Forum Tag Object documents that a
moderated tag is added or removed only with Manage Threads. Which users may change
`applied_tags` at all is undocumented; the menu offers it to the post owner and Manage Threads,
like title editing (unverified). REQUIRE_TAG is documented for creation only; the menu and the
write, which reads the forum's flags fresh, still keep the last tag in such a forum. Completion requires the refreshed post to reflect the
toggle. A read between the GET and the PATCH can still race another editor. Live behavior
remains unverified.

## Group DM calling — September 15, 2026

Group conversations now share one-to-one call discovery, ringing, Answer/Decline/Join,
media controls, camera, screen sharing and viewing. The existing unofficial private-call
Gateway and REST paths are reused with `guild_id: null`; multi-party encryption uses the
bounded authenticated voice roster already used by server calls. Participant metadata is
restricted to the account and current recipients. See [group workflow and limits](voice.md#group-dm-calls).
The offline group-call debug check passed for this `!fast` pass; live Discord interoperability,
physical devices and production readiness remain unverified.

## Gateway login payload bound — September 14, 2026

The [Gateway](https://docs.discord.com/developers/events/gateway) documents zlib-stream
transport compression but no READY size; a normal account's READY (unofficial, inlines every
server's channels, roles, emojis and user settings) is routinely larger than 4 MiB decompressed.
The Gateway transport, outer packet, READY and READY_SUPPLEMENTAL decoders accept up to
64 MiB. Ordinary dispatch decoders and REST bodies retain their existing limits. Account
navigation and permission projections support 131,072 entries, subject to a combined
128 MiB estimated allocation budget and a 64 MiB permission sub-budget. These are finite
client safety ceilings, not Discord quotas or a whole-process memory guarantee.

READY read state, notification settings, session/friend presence and individual guild emoji
catalogs decode independently. Rejected optional sections remain unavailable and produce a
bounded feature warning; they do not abort otherwise valid login. Unknown read state is not
treated as read. Unknown guild notification settings or DND suppress desktop alerts; DMs use
default delivery when global DM settings are absent unless a known mute, block, spam/request,
or DND state suppresses them. The account's own identity, session ID and resume address remain
strict. Other entries degrade individually (September 28): an explicit `null` in a defaulted field
reads as its default; a malformed or conflicting guild, channel, thread, DM, DM recipient, contact,
voice state or other member row is dropped (the first of repeated IDs wins) and a startup warning
names the affected categories; more than 10,000 relationships are truncated with the same warning.
A malformed, truncated or conflicting role list, overwrite list, own member row or `merged_members`
alignment makes that permission metadata unknown, never granted; capacity ceilings still stop the
session. SakuraCord's lossy READY decoding was reviewed as prior art; no code was copied.
Supplemental optional metadata follows the same policy. No raw payload or parser error is logged;
when login still fails, the sign-in banner offers a copyable report with the schema path and
error kind of the first failure, with remote strings, numbers and ID-like map keys redacted.

The Gateway prepares the permission mirror before transferring one atomic startup event to
the UI. Its single reserved slot permits up to 128 MiB while ordinary events retain their
4 MiB limit and separate 32 MiB queue budget. Subsequent channel/thread updates use the same
account capacity as login. Verified with synthetic offline data only; issue #154's affected
build and exact live payload remain unknown. See docs/authentication.md.

## Received forwards — September 13, 2026

Received forward references display their single attached
[message snapshot](https://docs.discord.com/developers/resources/message#message-snapshot-object)
with a Forwarded label, inset rail, and the existing text, embed, image, video and
audio renderers. The outer message retains its sender, identity and notification
metadata; no original-channel lookup is required. Snapshot content is immutable
and cached with its forwarded marker. Missing or unsupported snapshots retain an
unavailable fallback. This adds received-forward display, not a forwarding action.
Synthetic checks cover decoding, cache persistence and rendering; live acceptance
has not been tested by the agent.

Since November 21, 2026 a forward also shows its source under the snapshot: the server icon
and name (or the direct message) and the original send time, read from the documented
`message_reference` `guild_id`, `channel_id` and `message_id` and the snowflake. Only a joined
server or loaded conversation is named, and clicking opens that message through the existing
chat-link navigation; otherwise just the time shows. Search results decode the same snapshot,
so forwarded hits show their text, media, label and source instead of an empty card.
Unofficial: search hits carrying `message_snapshots` is inferred from the message object,
not separately documented for search. Synthetic checks only; not tested live.

## Channel context menu — September 12, 2026

Guild channel rows support right-click and Shift+F10 actions. Mark As Read uses
the existing acknowledgement adapter without changing the selected conversation;
Invite to Channel opens the existing invite dialog for that channel. Favorites
and pinned DMs are account-isolated local shortcuts, not Discord-synchronized
favorites. Pinned DMs sit above the home list. Guild channels use the existing
Favorites shelf. Neither uses an unverified settings-proto field.

The empty channel-list area also has a server-scoped right-click menu. Hide Muted
Channels is Discord's per-server `hide_muted_channels` flag on user guild settings,
the same account record as channel mute. READY and User Guild Settings Update
restore it, and the toggle sends `PATCH /users/@me/guilds/{guild}/settings`.
The selected channel stays visible. A preloaded user-settings proto update does
not clear these mutes. Create Channel, Create Category and Invite to Server reuse the same
permission checks, confirmation UI and request lanes as the existing channel and
server menus.

Browse Channels, Show All Channels and Remove from / Add to Channel List use Discord's
opt-in channel list, unofficial and documented by discord-userdoccers: the user guild
settings `flags` bit `OPT_IN_CHANNELS_ON` (1 << 14) hides channels without the channel
override flag `OPT_IN_ENABLED` (1 << 12), and `OPT_IN_CHANNELS_OFF` (1 << 13) shows all
channels. READY and User Guild Settings Update restore the flags; unknown flags (including
any override with null flags) list every channel and disable the controls. A followed
category lists its channels. On a server that never used the list (neither mode bit set and
nothing followed), the first removal follows every category and uncategorized channel; a
saved selection, even an empty one, is kept across Show All Channels. Removing a channel
from a followed category follows its siblings instead, so only the removed item leaves the
list. Each change is one bounded `PATCH /users/@me/guilds/{guild}/settings` that preserves
the other flag bits, is built from the newest known settings right before it is sent, and
must be echoed before the sidebar changes. A live capture showed Discord omits `flags` when it
is 0 and drops an override left with only defaults, so both read as 0; explicit null is
ambiguous. The open channel and the active call stay listed, and
removed channels do not light the server's unread marker. Discord's client offers these
controls in Community servers; Serein shows them wherever the settings row is known, and
the official client may ignore the flags outside Community servers. Onboarding default
channels are not read separately (unverified).

Server Guide, Channels & Roles and the joining questions follow Discord's own client as observed
on 2026-12-22 (unofficial normal-user routes, no official documentation). READY and guild events
supply the feature names (`COMMUNITY`, `GUILD_ONBOARDING`, `GUILD_SERVER_GUIDE`,
`GUILD_ONBOARDING_HAS_PROMPTS`), `home_header`, `discovery_splash`, `splash` and
`rules_channel_id`. Reads are `GET /guilds/{id}/new-member-welcome`, `/new-member-actions`,
`/onboarding`, `/roles/member-counts` and, for the guide page only, the author's and the server's
profile. A guide loads by itself only for someone who joined within a week; everything else loads
when its page opens. Writes are the joining `POST` and the later `PUT` of
`/guilds/{id}/onboarding-responses` with every chosen answer, and one
`POST /guilds/{id}/new-member-action/{channel}` when a new member opens a task's channel or
writes in it, as Discord's client does. One request runs at a time, no write is retried, and a
refused answer returns to the saved one. Unlike Discord's client, only looking at a question does
not mark it as seen.
Channel type 20 (a server's space, for example `server-hub`) is not a channel in Discord's list and
is dropped on arrival. Channels flagged `1 << 7` are Server Guide resources: with the opt-in list on
they leave the channel list and Browse Channels, and the guide opens them. The Server Shop, the
resource side panel, channel topics in Browse Channels and app channels (type 21) are not
implemented. Fixtures and unit tests cover this; no live write was made.

Text/announcement editing (name, topic, slowmode and age restriction), channel
duplication, text/voice/announcement/forum channel and category creation, and confirmed deletion use the documented
[channel routes](https://docs.discord.com/developers/resources/channel#modify-channel)
and [guild channel creation route](https://docs.discord.com/developers/resources/guild#create-guild-channel).
Duplication reads current settings and permission overwrites first; creating under
a category copies that category's overwrites. Admin actions require known View
Channel and Manage Channels permissions and surface server rejection.
The Create Channel dialog groups Text, Voice, Announcement, and Forum (posts) choices
with a name field and category permission inheritance context. Announcement sends type 5;
the dialog explains that it requires a Community server. Guild feature eligibility remains
service-authoritative, with rejection shown in the existing channel action notice. The selected type
is checked against the creation response before admitting the new channel. Voice
settings and forum layout use service defaults; private access remains available
through the existing channel Permissions editor. Coverage is synthetic; live
normal-account creation remains unverified.

Channel hierarchy reordering (September 16): accounts with known View Channel and
Manage Channels permissions can drag guild channels and categories. Dropping on a
channel changes its position within that parent; dropping on a category moves the
channel into it and asks Discord to synchronize the category permission overwrites.
The write uses the documented
[Modify Guild Channel Positions](https://docs.discord.com/developers/resources/guild#modify-guild-channel-positions)
route, then reconciles the final hierarchy from Channel Update gateway events.
Coverage is synthetic; live normal-account reordering remains unverified.

Category/channel permissions (September 14): Edit Category and Edit Channel expose
Overview and Permissions for text, announcement, voice, stage, category, forum and
media channels. Category/nontext overview edits rename only. Permission saves use
the documented bulk channel PATCH and additionally require Manage Roles
(Manage Permissions in the UI). Grantable bits are checked before dispatch; the
service remains authoritative. Private controls edit the @everyone View Channel
overwrite, and advanced controls edit individual role/member allow/deny bits.
Unknown bits and untouched overwrites are retained. A fresh GET rejects conflicting
overwrite snapshots before saving. Discord's documented
[category syncing](https://docs.discord.com/developers/topics/permissions#permission-syncing)
applies to already-synced children; this client does not rewrite unsynced children.
For private channels and categories, the editor groups direct View Channel grants,
administrator roles, the server owner and known members with access through a role.
Member-specific denies take precedence over ordinary roles. The member window is
partial, so roles represent their other eligible holders too. Removing a direct
grant returns View Channel to inherited while retaining unrelated bits. The
advanced editor remains available for explicit denies and other settings.

Managers can search by name or enter an ID. The editor uses a separate request
slot on the existing unofficial Gateway opcode 8 transport for searches and for
resolving missing overwrite and owner identities. Lookup requires effective View
Channel, Manage Channels and Manage Permissions. Queued editor searches expire on
close or permission loss and cannot be sent twice on reconnect. Removing a direct
member grant triggers a bounded refresh for members outside the loaded roster.
Failed lookups leave unresolved overwrite IDs visible. Live lookup, permission changes
and category propagation remain unverified.

Mute durations and notification overrides use the existing unofficial
`PATCH /users/@me/guilds/{guild}/settings` route. Channel mute expiry is decoded from
service settings; newer permanent mutes replace earlier timers. Edits send only
fields changed in the form and reject conflicting changes found before saving.
Read state and invites retain their previously documented limitations.
No live account/channel mutations were performed; normal-account compatibility
and native screenshots remain unverified.

Webhook author profiles (September 12, 2026): the documented message
[`webhook_id`](https://docs.discord.com/developers/resources/message#message-object)
marks the author as a webhook. Its popout shows the message's name/avatar and a
Webhook label, with no user-profile request or retry. Ordinary bot/user profiles
retain their existing behavior. Synthetic parser, cache, and UI checks cover this
path; live webhook interoperability and native visual verification are unverified.

## Server settings — September 23, 2026

Server Profile and Engagement are visible only when current guild permissions
establish Manage Server (including the owner/administrator cases). The editor
uses Discord's documented [guild settings route](https://docs.discord.com/developers/resources/guild#modify-guild)
and the separately observed [guild profile route](https://docs.discord.food/resources/discovery#modify-guild-profile)
for name/icon, description, profile color and traits. Activity Feed changes the
mutually exclusive features described by the [unofficial guild reference](https://docs.discord.food/resources/guild#mutable-guild-features).
These routes are wired for normal-account use but live interoperability remains
unverified. The offline server-settings preview changes synthetic RAM only.
Selected icons are prepared off the render thread; only Save uploads them.

Safety Setup (also Manage Server) edits the documented `verification_level`
(0–4) and `explicit_content_filter` (0–2) fields through the same guild route.
Servers with the `COMMUNITY` feature cannot choose verification None or partial
media scanning; the editor disables those choices and the reducer and encoder
reject such edits before any request. The banner color also accepts any
`#RRGGBB` value besides the presets. Live interoperability remains unverified.

The permission-gated Stickers page loads the guild sticker catalog and supports
creating, editing and deleting stickers through Discord's documented
[guild sticker routes](https://docs.discord.com/developers/resources/sticker#guild-sticker-resource).
Static PNG, JPEG and WebP source artwork is decoded off the render thread, center-cropped
and resized to a 320 × 320 PNG, then rejected if the prepared file exceeds 512 KiB.
The picker reads at most 8 MiB and does not retain the selected path. Create and Manage
Expressions permissions gate writes, including creator-only edits where applicable.
Offline decoder, reducer and UI checks do not establish live normal-account interoperability.

### Remaining server settings pages — December 22, 2026

Request shapes were recorded from the official desktop client on an owner-controlled
throwaway server with its server writes blocked before they were sent, so the bodies are
observed but no answer to a write has been. Every write below is therefore unverified live.

- Documented routes: bans, [AutoMod rules](https://docs.discord.com/developers/resources/auto-moderation),
  [soundboard sounds](https://docs.discord.com/developers/resources/soundboard),
  [templates](https://docs.discord.com/developers/resources/guild-template), widget, vanity URL
  (read), and the guild fields for banner, invite splash, boost progress bar and the
  rules, community updates and safety alert channels.
- Unofficial: ban search, `POST /guilds/{id}/mfa`, `PATCH /guilds/{id}/vanity-url`,
  `PATCH /guilds/{id}/member-verification`, `owner_configured_content_level`, profile
  `visibility` and the server tag fields, and the feature flags for join applications,
  administrator-only pruning, the member list and activity alerts.

Feature flags are applied to a freshly read list, so unrelated flags are kept. AutoMod
rules with an unknown trigger or action can be switched or deleted but not edited. Join
application questions are kept when the rules change. Access uses two routes that are not
transactional; a partial failure asks for a reload. Enabling Community raises the required
safety levels but does not change @everyone permissions, which the official client also
does. Server tag badges are shown as emoji stand-ins. Onboarding, the welcome screen,
Discovery, server insights, the profile's games list and buying boosts are not implemented.

## Group conversation actions — September 11, 2026

Group DM rows and the conversation header expose Edit Group, Mute/Unmute
Conversation, and Leave Group. Edit changes the name and optionally the group
icon; selecting an image prepares a local preview, and only Save sends it.
Leave requires confirmation and is blocked by pending messages or an active
call. Failed writes keep the editor draft; confirmed leave preserves text drafts.

Group edit uses documented `PATCH /channels/{id}` group-DM name/icon fields;
leave uses `DELETE /channels/{id}`. See Discord's [channel resource](https://docs.discord.com/developers/resources/channel#modify-channel)
and [group chat help](https://support.discord.com/hc/en-us/articles/223657667-Group-Chat-and-Calls).
Mute reuses the existing unofficial account notification-settings route and
lasts until explicitly unmuted. Icon hashes hydrate from channel snapshots and
absent/null/value channel updates; static artwork uses the existing bounded CDN
worker with `channel-icons/{channel}/{hash}.png`.

Offline HTTP, reducer, image-boundary and egui interaction tests cover these
paths. The demo includes a synthetic group. No live group was edited, left, or
muted, and normal-account service interoperability remains unverified.

### Add friends to an existing group DM

The conversation header opens a friend picker for the selected group. It adds one
friend per confirmed request. The picker excludes the signed-in account and
current recipients, and disables additions when the group reaches ten people.
Discord documents the [Add Friends to DM control and group size](https://support.discord.com/hc/en-us/articles/223657667-Group-Chat-and-Calls).

The normal-account client route is unofficial. Serein sends an empty
PUT to /channels/{channel}/recipients/{user} with the Add Friends to DM request
context, as observed in [discord.py-self](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py).
The documented OAuth route requires a recipient token with the gdm.join scope.
Serein uses the active account session and sends no OAuth recipient token.
An empty success response confirms the write. A newer recipient event or group
snapshot takes precedence over the local result. Verification is offline.

## Embed image galleries — September 11, 2026

Consecutive same-URL image embeds now share one native card: two columns, with a
tall left image and stacked right images for three items. Image-only continuations
and repeated card metadata are grouped; distinct metadata, missing/different URLs,
videos and thumbnail-only entries remain separate. All retained images use the
existing bounded, credential-free preview path and explicit external-open confirmation.

The single-image wire fields are documented in the
[message resource](https://github.com/discord/discord-api-docs/blob/main/developers/resources/message.mdx).
Same-URL gallery behavior is implementation evidence from a
[Discord API repository discussion](https://github.com/discord/discord-api-docs/discussions/3253),
not a documented normal-user compatibility guarantee. Offline egui tests cover
grouping, suppression, tile geometry and individual image actions. Live Discord
interoperability and native screenshot inspection remain unverified.

## Existing DM calls — September 11, 2026

Viewing a supported one-to-one or group DM requests its call state using the existing unofficial
Gateway opcode 13. CALL_CREATE/UPDATE keep an ongoing-call banner independently of ringing
or local media; CALL_DELETE/unavailability removes it. Join never rings an already known
call. [Primary implementation evidence and owner-controlled live checks](voice.md) distinguish
the passing local WebSocket/reducer/UI tests from still-unverified Discord discovery and audio.

## Partial user profiles — September 22, 2026

The extended-profile decoder accepts explicit null summary lists as unavailable,
retains the returned user identity, and keeps the existing byte/item limits and
malformed-data rejection. Empty mutual-server lists alone do not indicate failure.
Missing profile metadata already marks the result as limited, consistent with the
[public profile implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/profile.py).
Limited results and failed requests show “Unable to load parts of profile” above
the identity; failed requests retain Retry with the fixed error category on hover.
This does not infer whether someone blocked the account or bypass service access
restrictions. Synthetic parser/UI checks are not live normal-account verification.

## Own profile editing — September 11, 2026

The native editor updates global display name, bio, pronouns and accent color through
the unofficial normal-user `PATCH /users/@me` route, then verifies a fresh global
profile read. Only deliberate changed fields are sent; failures remain visible and
uncertain saves require reload. Mock HTTP and reducer/UI tests pass; no live profile
was read or changed. Avatar/banner uploads, username, guild profiles and security
settings remain outside this editor. Sources, limits and reproduction are in
in-app profile settings.

## Per-server profile editing — December 3, 2026

The profile settings page now offers **Main Profile** and **Per-server Profiles**
scopes with a server selector, and clicking **Edit server profile** on your own
server profile card jumps straight to that server's editor. Member overrides
(`nick` when `CHANGE_NICKNAME` is granted, and per-server `avatar` PNG data URI)
use `PATCH /guilds/{guild}/members/@me`, while server profile metadata
(`bio`, `pronouns`) uses the unofficial normal-user `PATCH /guilds/{guild}/profile/@me`
route, followed by readback verification on `GET /users/{user}/profile?...&guild_id={guild}`.
Per-server avatars, pronouns, and bios may require Nitro on Discord; mock HTTP and
reducer/UI tests pass, while live Discord server-profile writes remain unverified.

## Guild tag info popout — December 4, 2026

Clicking a user's guild/server tag (`primary_guild`) in their profile card (compact
popout, full modal, or docked DM panel), chat timeline, member list, or DM list opens
an anchored server info popout. Server details (name, icon hash, brand color,
description, tag/badge, online and member counts, and up to 5 traits) are read on demand
via the unofficial normal-session `GET /guilds/{guild}/profile` route (bounded by
`MAX_PROFILE_WIRE` and cached in RAM up to 16 entries / 64 KiB / 5 min TTL, cleared on
session reset). Protocol, reducer, and synthetic demo checks pass; live Discord reads
remain unverified.

## Outgoing camera capture — September 12, 2026

The existing camera sender now accepts native capture on Windows (Media Foundation and DirectShow)
and Linux (V4L2), alongside macOS (AVFoundation). Both new adapters feed the existing
H264 negotiation, opcode 12 video announcement, DAVE encryption and bounded RTP
sender. These normal-user video extensions remain unofficial and live-unverified.
The button requires a connected call, channel video permission and negotiated H264;
capture requires an explicit click. No camera opens in the synthetic demo.
September 13: Windows settings and call controls now enumerate/select cameras,
including DirectShow-only virtual sources. A read-only native enumeration test
found three registered virtual cameras on the Windows test machine; it did not
activate any source. Actual capture and Discord delivery remain unverified.
October 2: camera capture now selects formats near the existing 640×480,
15 fps stream, with a 1280×720 native input ceiling and the existing bounded
1920×1080 DirectShow fallback. Device-format/rate
selection does not change Discord signaling or establish live interoperability.
Native limits, platform requirements and the owner-operated validation gate are in
[Camera in calls](voice.md#camera-in-calls-macos-windows-and-linux). Receiving video
and recording remain unsupported. This section supersedes older camera-exclusion
statements in the historical voice/screen-sharing notes below.

## Remote video orientation — December 7–9, 2026

Received camera and stream video previously ignored the sender's orientation, so phone video
arrived sideways or upside down. The receiver now reads an RFC 8285 one-byte element as
`urn:3gpp:video-orientation` (CVO) and turns each decoded picture clockwise by its R1R0
quarter turns. The camera (C) and flip (F) bits are ignored, as in libwebrtc, which
never emits F. Ignoring it therefore only matters if a Discord sender sets it, in which
case front-camera video renders mirrored instead of flipped. Element
ID 4 is a community-documented native mapping and still unofficial. The
[community native extension table](https://docs.discord.food/topics/voice-connections)
lists 4 as CVO beside ID 5 (transport-wide sequence) and ID 9 (speaking), which Serein
already relies on. The Yapfast and discord-native-voice clients reportedly use the same ID.
An owner-run call showed one phone sender's video upright, but Serein has no packet
capture of it. WebRTC sessions number extensions from their SDP
instead: that table's example maps CVO to 13. This native ID does not apply there.

Only authenticated extension bytes are read. Zero bytes are padding. Following RFC 8285,
ID 0 with a non-zero length, or ID 15, ends parsing, and earlier elements still count. An
element that overruns the block discards every element: the RFC does not cover overruns,
and the existing transport-feedback rule already rejects truncated blocks. A repeated ID
discards every occurrence of that ID, the first included. A wrongly sized element discards
only itself. Other IDs stay usable in both cases.

libwebrtc senders tag keyframes, orientation changes and every frame with a non-zero turn.
A libwebrtc receiver treats an untagged frame as upright. Serein instead keeps the source's
last turn, so a sender that tags only keyframes and changes still displays correctly. The
cost is that, if a tag is lost, the old turn lasts until the next tagged picture. Tags apply
only as the reorder window releases packets in sequence order. Late, duplicate or resent
packets cannot restore an older turn. A window reset drops queued pictures but keeps
each turn change they carried, at most the newest eight, by sequence. Each applies once
output reaches its sequence: an older packet the reset releases keeps the turn before it,
and a resent packet past an expired hole takes the newest change at or before it. Equal
tags merge only when no packet between them is missing, no turn kept from an earlier reset
lies between them, and no untagged frame end lies between them, since each can still
change the turn: a resent frame end may omit CVO that its original carries. libwebrtc
([`rtp_sender_video.cc`](https://webrtc.googlesource.com/src/+/refs/heads/main/modules/rtp_rtcp/source/rtp_sender_video.cc))
tags only a frame's last packet, so untagged mid-frame packets do not split a run; that
keeps a rotated sender's run of equal tags within the eight-entry bound. Discord's own
senders' tag placement is unverified. A codec switch
applies the newest queued or kept turn at once (a queued packet's own tag beats a kept turn at the same
sequence), since the switching packet follows them
all. Hardware decoders match each picture's
turn by input tag; the software decoder uses its picture FIFO. Synthetic wire, reassembly
and software-decoder tests cover this. The asynchronous hardware path has no test with a
non-zero turn.

December 9, 2026: in an owner-run Windows call, a phone participant's camera video
displayed upright in portrait and landscape, including after the phone turned. Other
platforms, senders and Go Live streams, including phone screen share, remain live-unverified.

## Incoming stream quality and recovery — October 22, 2026

Watched streams send authenticated RFC 3550 reception reports once per second, using
actual sequence/loss/jitter counters and authenticated sender-report clocks. No artificial
bandwidth estimate, new codec or higher resolution preset is advertised. The Discord
transport framing and normal-account interoperability remain unofficial.

Incoming video orders authenticated RTP across picture boundaries and requests missing
original sequences through bounded RFC 4585 Generic NACKs when an RTX pair is announced.
Ordered packets drain immediately; holes initially have a 120 ms repair deadline. Requested
hole fills increase that source's allowance to their observed hole age plus 40 ms, capped
at 400 ms. A bounded one-second history of at most 512 expired-hole metadata records lets
late responses teach subsequent holes, without replaying discarded media. The allowance
resets when its source is retired. Response timing includes reordering/retries and is not
a proven network RTT. Late originals and restored RTX arriving within the allowance can
complete an earlier picture without discarding intact successors.
Expiry or resource pressure still requires a keyframe. Empty RTP padding/keepalives consume
sequence numbers without changing picture timestamps/fragments or breaking references.
PLIs target the most recently active media source, with an independent 500 ms cooldown
beginning on each actual request. Existing transport authentication and DAVE gates remain.

Watched video and audio share one RTP timing controller. Initial buffering is 100 ms;
arrival estimates adapt its target within 60–240 ms. The audio item budget also supports
sustained 2.5/5/10 ms Opus packetization. Audio sample-rate correction is bounded; video
slews toward authenticated same-owner sender-clock mappings at a filtered, time-based
rate independent of the sender's frame rate. Without usable sender reports, exact
cross-source synchronization remains unverified. Generic RTCP CNAME/AVPF conformance
is not claimed by these Discord-specific ownership and feedback rules.

Presentation timestamps survive native decode and the existing audio queues. Device
callback timestamps provide a smoothed output-clock estimate, and the watched UI queues
bounded decoded pictures for presentation on that clock. Decode scheduling accounts for
measured decoder delay. Missing device timing has a bounded startup fallback and expires
after inactivity. Physical speaker/monitor latency, display scanout and official-client
parity have not been measured. Notification audio and encryption are unchanged. The later UHD reception extension
raises the shared live decoder bound to 3840×2160; sending presets and inline attachments
retain their limits.

Synthetic protocol, encrypted local-UDP, sample-clock and Linux native decode checks cover
these paths. An owner-operated `fb093bc` test covered about 111 minutes at 720p/~60 fps,
with no decoder errors or persistent audio starvation and a few isolated recovery pauses.
That evidence precedes adaptive buffering and presentation-level scheduling; the final
combined candidate needs another owner comparison. Windows/macOS native timing behavior
and broad network interoperability remain unverified.

### Final owner playback evidence — October 24, 2026

On final runtime candidate `e935dc7b`, an owner-operated Linux AV1 2560×1440 test
sustains 60.004 decoded fps over a reviewed 696.615-second interval (41,800 pictures).
Complete decrypted payload averages 7.892 Mbps; authenticated video datagrams average
8.249 Mbps. There are no decoder errors, stale/queue/playout drops/resets, incomplete
pictures, DAVE-decrypt failures or audio concealment/rebufferings in that interval.
Six packets are repaired without expiry; timing feedback is active. An earlier 80.133-second
steady sample is also clean, with one audio rebuffer during startup. Smooth playback
is confirmed for this Linux 1440p60 test.

Reception supports up to 4K60, but live 4K60 validation remains pending. Same-stream
official-client quality/bitrate parity and physical presentation latency remain unmeasured. The earlier provisional failures and pending
statements below describe preceding candidates; this evidence supersedes their 1440p60
AV1 playback gate, without claiming universal codec/platform compatibility.

### AV1 native temporal-unit recovery — October 24, 2026

Owner-operated attempts on `bc9b2682` receive AV1 2560×1440, with complete decrypted
video reaching roughly 7.5 Mbps and authenticated timing feedback active. Audio keeps
playing without concealment, but each attempt delivers one decoded picture, then none.
No incomplete video or DAVE-decrypt failures are recorded. Recovery requests gate most
following predictions; the continued packet flow is not a working playback result.

The earlier synthetic AV1 IVF fixture retained temporal delimiter OBUs. Removing all
480 delimiters reproduces exactly one native output picture from 480 inputs, with zero
reported decoder errors. AV1 RTP normally removes these delimiters, while the native
GStreamer TU-aligned OBU stream requires them. Post-DAVE normalization now restores one
empty leading delimiter without duplicating an existing one. This leaves RTP/DAVE bytes,
keyframe checks, codecs and queue bounds intact. The corrected fixture delivers all 480
pictures with matching reference luma and tags, no decoder errors, stale/admission/playout drops
or final audio concealment. The original test did not cover this RTP-to-native boundary;
the subsequent successful owner retest is recorded above.

### Watched-stream transport feedback — October 23, 2026

A subsequent owner-operated test on `fcf6fe62` used a different stream from the earlier
1440p AV1 comparison: both clients received HEVC 1280×534 at about 59.8 decoded fps.
Serein's 100.133-second post-startup payload sample averaged 1.299 Mbps (0.662–1.449),
while eight official-client post-startup reports spanning 70.234 seconds averaged
3.841 Mbps (2.601–4.151). Neither reported dropped video. Serein recorded timing jitter
and four audio rebuffer events; Discord audio interruptions were not assessed. Sequential
scenes and accounting differ, so the reported ~2.96× gap does not prove its cause.
Neither sample exercises AV1.

Quality-100 subscription requests were already sent. The receiver previously discarded
transport sequence extensions and produced no transport-wide arrival feedback. It now
reports authenticated native extension-5 arrivals using WebRTC RTPFB/FMT=15, including
network probes without delivering probe payloads to media decoders. This follows an
unofficial native extension mapping; extension presence is required. The feedback is
bounded by timestamp count/age, datagram size and cadence, and adds no bandwidth estimate,
REMB or dependency. Numeric counters separate authenticated video/probe datagrams from
complete decrypted payload and count feedback activity. Wire regressions cover sequence
wrap, loss, duplicate/reordered arrivals, signed deltas, idle restart, age/count limits,
malformed extension metadata and transport authentication. The existing synthetic
stream exchange also verifies an authenticated UDP probe produces encrypted timing
feedback without entering media decoding/reception reports. Live rate improvement is
not isolated causally; the final owner test observes active feedback and sustained
AV1 playback, as recorded above. See [voice details](voice.md).

### Linux watched-stream AV1 reception — October 23, 2026

An owner-controlled sequential 1440p comparison of `8f79435b` found HEVC at 1.23 Mbps
and 59.5 decoded fps in Serein, versus Discord's reported `AV1X` at 4.59 Mbps and 60 fps.
Both received 2560×1440 and neither reported playback drops. Samples differ in content
and bitrate accounting; they establish different received encodes, not the reason for
the allocation. Serein previously offered no AV1 support.

Capable Linux viewers now offer receive-only `AV1` before HEVC/H.264. `AV1X` is accepted
as a session-name alias. Each source still routes authenticated advertised RTP independently
of outgoing session selection; AV1 uses this client's 105/106 primary/RTX assignments.
The [AOM RTP v1.0.0 format](https://aomediacodec.github.io/av1-rtp-spec/v1.0.0.html)
handles bounded aggregation/fragmentation, exact DAVE framing and post-authentication
sequence/surface validation. Native normalization supports the installed GStreamer parser
and decoder. Main-profile, single spatial-layer 8/10-bit 4:2:0 reception is supported;
unsupported capabilities retain HEVC/H.264 fallback. Windows/macOS and sending remain H.264.
The source/codec-change, repair, DAVE and queue gates described above still apply.
Tests cover encrypted AV1 RTX through actual routing, DAVE and timed playout, malformed
length/header/fragment states and allocation bounds. A synthetic Linux 1440p60 native
workload delivers all 480 reference-identical pictures and presentation tags with no
errors/drops. The final owner test above verifies live AV1 1440p60 reception/playback;
quality parity and a causal bitrate uplift remain unverified. No fixed bandwidth claim
or estimator is added.

### Linux watched-stream HEVC reception — October 22, 2026

Linux viewers can negotiate receive-only H.265 when the installed GStreamer parser,
HEVC decoder and bounded native pipeline initialize; H.264 remains offered as fallback.
Windows/macOS viewers, camera sessions and stream encoders still use H.264. HEVC uses
[RFC 7798](https://www.rfc-editor.org/rfc/rfc7798.html) single-layer/no-DONL packetization,
existing authenticated RTX repair and DAVE decryption. Negotiation/session updates are
unofficial, following the public native receiver and discord.py-self implementations
linked in [voice.md](voice.md#incoming-stream-recovery-and-pacing).
Received codecs are selected per source from advertised RTP payload types, independently
of the outgoing session `video_codec`. A forward primary codec change retires that source's
buffered video/decoder state and requires a recovery picture with VPS/SPS/PPS; delayed old
packets/RTX and session-only updates do not reset unrelated received media. SPS validation enforces the 3840×2160 live receive bound before native submission.
Offline encrypted reassembly, malformed packet/bounds and native reference-picture checks
cover the implementation. An owner-operated October 23 comparison of the same stream
confirmed H.265, 1280×718 and approximately 30 fps in both Serein and official Discord;
reported average bitrates were 1.13/1.11 Mbps respectively. Serein recorded no decoder
errors/playback drops, and Discord reported no dropped frames. This sequential test does
not prove identical content, physical timing or behavior on every network. The owner
reported satisfaction with playback; live 4K60 validation remains pending.
No bandwidth estimator, new dependency, media cache or video recording is introduced.

## Outgoing screen sharing — September 11, 2026

October 3 reliability audit: UDP media sends drop on local socket pressure without
waiting inside the media loop. Established stream rekeys now retain a 30-second
response/execution deadline, including when WebSocket heartbeats continue.
The shared Opus reorder buffer preserves received successors after larger loss
bursts. Linux incoming native decoding enforces four queued access units and
8,650,752 payload bytes; GStreamer before 1.20 falls back to software decoding.
Synthetic pressure and encrypted local-socket tests verify those corrections.
They do not establish resolution of the reported intermittent Linux outgoing
lag or official-client error 2012. Capture/GPU/network/viewer conditions and
low-bitrate large-keyframe latency still need owner-controlled evidence; see
[the audit notes](voice.md#stream-lag-and-viewer-timeouts-october-3-2026).


September 21 interoperability correction: camera and screen-share H.264 SPS metadata
is normalized before DAVE encryption to specify no frame reordering and bounded
decoder buffering. The [WebRTC receiver rewrites unsuitable SPS metadata](https://github.com/webrtc-mirror/webrtc/blob/main/modules/rtp_rtcp/source/video_rtp_depacketizer_h264.cc)
before frame decryption; that changes DAVE-authenticated bytes, while Serein's
receiver preserves them. The offline debug command
`cargo run --locked -p discord-voice --example video_interop` exercises this
authentication failure and normalized encryption/decryption/decoding with synthetic
video. Official Discord Android/desktop playback and resolution of issue #345
remain subject to an owner-operated live retest.

September 22 streaming follow-up: outgoing H.264 packets are paced in two-millisecond
batches within a byte budget, allowing audio, feedback and DAVE signaling between batches.
Only one packetized access unit is pending (the existing 2,048-fragment / 1,200-byte packet
limits); encryption transitions discard its remainder. Linux hardware
capture now retains encoded reference pictures while the transport queue is full and wakes
when capacity returns. Failed application-audio monitors are retired for rediscovery;
retiring a finished audio worker no longer stops video. Viewer stream snapshots retire old
SSRC/RTX mappings without resetting unchanged pictures, and failed video authentication
requests a fresh keyframe. No encryption fallback or additional codec is introduced.

Authenticated RTCP receiver/sender reports and matching REMB estimates now adjust the
encoder target once per second, between 250 kbps and the selected preset. At least 5%
reported loss reduces the target by 20%; fresh low-loss feedback permits gradual 5%
recovery after two seconds without congestion. Missing feedback does not increase the
rate. REMB reserves wire overhead and expires after five seconds. Native encoder rates
update in place where supported; software encoders and older Linux plugins restart with
an IDR. Linux restarts retain the approved portal session and application audio.

Matching authenticated NACKs use RFC 4588 RTX (PT 102) on the server-assigned RTX SSRC,
retaining the original DAVE ciphertext with a fresh transport nonce. History is bounded
to 2,048 entries / 2 MiB of accounted packet storage / one second, with 128 pending
sequence numbers, two retries per packet and a 50 ms retry cooldown. Repair traffic is
capped at 20% of the encoder target within the combined 125% wire budget, with a small
bounded token burst. Missing or exhausted history requests an IDR instead. A 500 ms lack
of sending progress discards the pending frame and requests recovery; slowly draining
large keyframes are not repeatedly truncated. Rekeys clear history and pending repairs.

The offline `video_interop` example exercises authenticated feedback, rate changes,
loss/RTX recovery, paced packetization, transport/DAVE round trips, source replacement
and the existing playback debug checks. Native Linux/Windows rate changes, real network
behavior and official-client error 2012 still require an owner-operated retest. This is
a bounded loss/REMB controller, not WebRTC's full congestion-control algorithm;
RTCP sender-clock synchronization remains absent. The
[Discord-RE sender](https://github.com/Discord-RE/Discord-video-stream/blob/master/src/client/voice/WebRtcWrapper.ts)
provides the comparison for pacing, feedback and retransmission behavior.

September 15 transport follow-up: screen audio keeps stereo 48 kHz Opus, 20 ms
frames, the stream connection's audio SSRC, and opcode 5 Soundshare. It now also
marks each audio packet with the native speaking RTP extension (ID 9, value 4).
The RFC 8285 preamble is authenticated and extension elements are transport-encrypted
before the existing DAVE payload. This matches the public
[voice_media implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/voice_media.py)
and [native sender](https://github.com/dolfies/discord-native-voice/blob/master/discord/ext/native_voice/client.py),
not a documented Discord guarantee. Viewers announce a receive-only video state and
request media with opcode 15 (`any: 100`), following that native receiver implementation.
The missing packet marker and receive request are interoperability differences; their
role in the owner's silent browser-audio report is not yet live-confirmed.

The sender now receives authenticated RTCP picture-loss indications for its own video
SSRC, coalescing requests to at most twice per second. Windows/macOS can freshly encode
one retained current snapshot on an idle keyframe request, without waiting for screen
movement. The additional snapshot is bounded to 33,177,600 bytes, normally reduced to
the chosen output resolution. Ordinary idle time does not encode extra frames. Linux
already requests periodic PipeWire keepalive frames. Subsequent sender RTX/rate control
and incoming packet repair are described above; those changes do not establish universal
native/live video quality.

Up to four shares from the connected call can be watched together. Each watch negotiates a
separate receive-only connection. Ending one releases only its own connection and tile.
The session-only 0–200% stream volume applies to all watches independently of
participant voice levels. Each watch also has its own 0–100% gain. A detached
window reuses that watch. Adaptive frame limits affect decoded pictures before
upload. They do not request a different bitrate from Discord. The displayed
bitrate estimates encoded video submitted to the decoder, excluding audio,
transport overhead and retransmissions. Drops count local skips after decoding. Each stream/call audio bridge retains at most eight 20 ms frames
and starts with 40 ms of scheduling headroom. Each stream gets its own playback-clock
feedback from the shared device output. Four live connections and interoperability with other clients remain unverified.
Decoder input is bounded to 16 pictures and 16 MiB, with a 150 ms age limit and keyframe
recovery. The October 22 receiver also uses authenticated sender reports and an OS device-time
estimate for A/V scheduling, with bounds described in `voice.md`. This does not establish
physical lip-sync accuracy or universal official-client quality parity.

September 27 preview update: hovering a currently streaming guild participant requests
Discord's still preview and shows it in a compact 16:9 popover with a Watch Stream action.
The response is accepted only when it names the requested stream under Discord's CDN/media
host and passes the existing bounded image decoder. One newer request cancels the previous
one; hidden previews show an unavailable state. The popover keeps its anchor while the preview
loads, treats the preview frame itself as a watch target with a hover label, and labels your own
share as streaming with its action disabled. Watching while idle first joins the voice
channel and then reuses the existing receive-only stream negotiation; watching from the preview
also opens that channel's stage with the share enlarged. The request route and
normal-account response remain unofficial and live-unverified.

A device-free localhost test runs the actual sender and viewer through an MLS exchange,
stereo Opus and H.264, encrypted UDP forwarding, decoded audio and video. It verifies the
local media handoff, not PulseAudio/WASAPI capture, speaker output, or Discord forwarding.
Discord's [August 2025 patch notes](https://discord.com/blog/discord-patch-notes-august-4-2025)
confirm Linux application-audio sharing; older articles saying Linux audio is unavailable
are outdated. Unlike Discord's selected-application mode, Serein currently captures other
eligible applications too, even when sharing one window, excluding its own playback.

September 12 local-preview update: DM and guild call stages display the owner's
camera and a bounded screen-share preview while waiting alone. Local capture is
independent of DAVE readiness; outgoing media still waits for encryption readiness.
Synthetic tests cover these paths, not native capture or live Discord acceptance.

The standard build adds macOS 14+ ScreenCaptureKit and Windows Graphics Capture senders for an existing connected DM/server voice call. Share opens a native egui source/settings dialog first. It exposes 720p/1080p and 15/30/60 fps to all accounts, plus cursor visibility; only the explicit Share screen action creates a stream. No subscription fields are changed. This paragraph describes the original video sender; subsequent audio and receive extensions supersede its original limits.

Linux extension (September 15, 2026): the existing H.264/DAVE sender now accepts
portal-approved PipeWire screen/window capture. It uses the system picker, an ephemeral
portal session and VA-API/NVENC with OpenH264 fallback. The pipeline has one source
queue (at most 7680×4320 / 132,710,400 bytes per buffer; PipeWire negotiates 2–4 buffers), one raw frame per encode/preview
branch (at most 33,177,600 bytes each), one appsink frame per branch (encoded ≤2 MiB;
software raw ≤33,177,600 bytes; preview ≤925,696 bytes including padding), and the existing
three-frame / 6-MiB encoded transport queue. Each processing stage can additionally hold
its current buffer. Driver, compositor and codec surface pools are separate native
allocations. Raw queues discard old frames before encoding; encoded pressure blocks
upstream and a lost reference frame requests a new IDR. Bus events are reduced to one
failure flag. Portal responses are admitted at ≤64 KiB; signal queues hold one message
and the connection queue holds two, with zbus's separate 128-MiB wire-message ceiling.
Cancellation is checked during portal waits every 50 ms and media waits within 100 ms;
native driver startup/shutdown can still block, retaining the existing retirement barrier.
Each of at most four encoder attempts gets a fresh PipeWire remote under the same
approved session. No source, restore token, pixel buffer or stream is persisted.
Native X11 now offers an explicitly selected whole-desktop source through GStreamer
`ximagesrc`, reusing the bounded encoder/preview pipeline without a portal. It requires
GStreamer Good and never activates after portal cancellation or failure. Individual
X11 window selection and native/live validation remain outstanding. AV1/H.265 sending
remains unsupported.
The offline debug example does not establish native Linux capture, hardware acceleration,
measured performance, packaging or live Discord interoperability.

System audio extension (September 15, 2026): Linux PulseAudio/PipeWire application monitors
and Windows process loopback feed the existing stereo Opus/DAVE stream audio sender.
Both are opt-in and exclude Serein's playback, including received call and stream audio.
Other applications are included even for a single-window share, except on Windows, where a
window share carries only that window's application. macOS ScreenCaptureKit
continues excluding the current process. Windows uses native process-tree exclusion on build
20348+ and per-application inclusion on older Windows 10 builds; a capture that fails reports
its error visibly, without whole-output fallback.
Linux uses `pa_stream_set_monitor_stream` before connecting each recording stream,
rejects Serein/unknown application identities and disables recording-stream movement.
Audio access is separate from portal-approved video, using the existing PulseAudio socket.
See [audio behavior and owner test steps](voice.md#screen-sharing).

Audio chunks are at most 9,600 floats / 38,400 bytes (100 ms). The capture channel holds
four chunks / 153,600 bytes. Linux admits at most 32 identified application streams,
each with at most 100 ms / 38,400 bytes of pending PCM (1,228,800 bytes total), and
limits each discovery response to 256 entries. Excess streams fail visibly.
The transport reserves 9,600 floats / 38,400 bytes, trims before appending, drains a
bounded queue snapshot and sends at most one 20 ms frame per tick. Current processing
buffers and native audio-server/driver storage are additional. Rekeys and stalls clear
the transport's queued/pending audio; generation tags reject in-flight old buffers.
Linux audio runs on a separate bounded worker; the portal closes before waiting
for audio retirement if a native server/driver call stalls. Synthetic checks cover gates, bounds, sanitization,
pacing and teardown; native output selection, sound quality, echo and live interoperability
remain unverified. Linux adds the native `libpulse-sys 1.23.0` bindings; no new Flatpak
permission, virtual device, output rerouting or recording file is added.

Gateway opcodes 18/19 and STREAM_CREATE/STREAM_SERVER_UPDATE/STREAM_DELETE are unofficial normal-user behavior, checked against [discord.py-self](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py). STREAM_UPDATE `viewer_ids` for the own stream is likewise unofficial (seen in Discord's web client bundle) and unverified against live service; only its length is kept, to play the viewer-join cue when the count rises from 25 or fewer, as Discord's client does. A separate RTC connection uses the stream RTC server/channel IDs and the parent call session, sharing one ephemeral DAVE signing identity. The `rtc_server_id - 1` MLS group mapping comes from [discord-native-voice](https://github.com/dolfies/discord-native-voice/blob/master/discord/ext/native_voice/stream_client.py); it is not an official protocol guarantee. H264 negotiation and UDP transport are required; mismatches fail visibly. Video is DAVE-encrypted before RFC 6184 packetization and per-packet transport AEAD. There is no plaintext fallback. [DAVE protocol](https://github.com/discord/dave-protocol/blob/main/protocol.md) supplies the encryption requirement.

Screen source discovery and capture occur off the UI/audio threads. Application-owned source lists are capped at 64 labels of 256 bytes. Raw BGRA frames are capped at 3840×2160/33,177,600 bytes; macOS requests the selected output dimensions. Windows accepts a source picture up to 7680×4320 and scales an oversized one into the selected quality while it copies the frame out, so only its staging copy spans the source; it stops on callback frames beyond that source bound, and its upstream driver adapter can resize its native GPU pool before that callback. One raw frame and three encoded frames can be queued; H264 frames are capped at 2 MiB, encrypted packetization at 2,048 fragments of at most 1,200 transport bytes. Quality presets target 4–16 Mbps, with frame dropping under load. They are limits/targets, not measured delivery guarantees.

Call and stream transports send an eight-byte native UDP ping after discovery and every
five seconds, including receive-only streams and muted calls. The packet uses the
`0x1337CAFE` prefix and a little-endian sequence, following the unofficial
[native transport implementation](https://github.com/dolfies/discord-native-voice/blob/master/src/transport/udp.rs).
Signaling heartbeats are separate; neither audio capture nor DAVE readiness gates these
media-free pings. Pong packets cannot enter the authenticated media decoder. A localhost
test covers repeated idle-viewer pings followed by encrypted audio/video delivery.
Whether this resolves the owner's approximately 16-second receive stall remains unverified live.

Video reassembly now propagates packet gaps, unfinished pictures and malformed frames
to the existing keyframe recovery path. Dependent pictures are gated until an intact
keyframe arrives; the existing rate-limited PLI asks the sender for that refresh.
Previously these losses were discarded silently and recovery relied on a later decoder
error or periodic keyframe. A regression reproduces the missing request before the fix
and verifies recovery afterward. The owner's later Linux-to-macOS video-only lag is
not yet attributed to this defect by matching logs.

Stop, call teardown, changed generation, lost video permission or stream-server replacement stop capture and transport. New sharing waits for native worker retirement and matching STREAM_DELETE. No automatic retry or recording is performed. Rekeying pauses capture readiness, drains queued encoded frames, and requires an IDR before resuming transmission. The encoder requests periodic IDRs every two seconds of encoded frames. The current sender handles RTCP PLI and optional system audio, but has no NACK/RTX repair or congestion adaptation; lossy-network quality and service acceptance of high-quality presets remain unverified.

Owner-operated validation is still required: allow screen-recording permission, join a private call, choose a window, verify viewing in the official client, then test Stop, source closure, permission loss, viewer changes/rekey and both quality presets. No live account/capture was used for agent tests. Native Windows execution and live Discord video interoperability are not established by macOS builds or synthetic tests.


Channel settings (checked December 22, 2026) read and write the documented
[Modify Channel](https://docs.discord.com/developers/resources/channel#modify-channel) fields:
`bitrate`, `user_limit` and `video_quality_mode` for voice and stage channels,
`default_auto_archive_duration` for text and announcement channels. Only fields that changed are
sent, after a fresh read confirms nobody else changed them. The bitrate ceiling follows the server's
known boost level; Discord remains the authority and may reject a value. `rtc_region` is not editable.
Sync Now writes the category's overwrites as the channel's own list, which is how Discord treats a
channel as synced. The Invites page filters the server's invite list, so it needs Manage Server.
These paths are covered by loopback fixtures only and are unverified against a live account.

User context actions (checked September 11, 2026): Close DM uses the documented
[Delete/Close Channel route](https://docs.discord.com/developers/resources/channel#deleteclose-channel)
only for a known one-to-one DM. It closes navigation after successful HTTP completion;
messages and drafts are not deleted. Pending messages and an active call prevent closing.
Block/unblock use `PUT` (type 2)/`DELETE /users/@me/relationships/{user}`; mute/unmute use
`PATCH /users/@me/guilds/@me/settings` with a single channel override. These account routes are
unofficial and unstable, supported by the public [HTTP implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py)
and [channel settings implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/settings.py).
Mute means DM notifications until explicitly unmuted, not voice audio. The response must confirm
the requested channel and mute value. Block state hydrates from READY relationships and follows
relationship add/update/remove events, based on the public [gateway implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py).
Unknown relationship/settings state is distinguished from false. One write is pending at a time;
rejections, disconnects and ambiguous outcomes remain visible without automatic retries.
Gateway updates take precedence over late HTTP confirmations. Notification suppression reuses
the existing account settings and rejects alerts from known blocked authors. Existing timeline
content is retained. By default the timeline folds each run of consecutive messages from known
blocked authors into one "N Blocked Messages" row with a Show/Hide action, and known ignored
authors into an equivalent "N Ignored Messages" row; replies quoting a known blocked author's
message read "Blocked message". An explicit device-local Chat preference instead omits known
blocked authors from visible main/thread-starter rows, with a second option for known ignored
authors. Unknown relationship state never folds or hides a row, and neither folding nor filtering
marks messages read or mutates relationships.

Folded rows (2026-12-01): **unofficial, observed behaviour of the official client, not a
documented contract and not live-verified here.** Discord groups consecutive blocked authors'
messages into one collapsed row that expands in place, and shows "Blocked message" in reply
previews regardless of any setting. Serein ends a run at a day or unread divider so both stay
visible, keeps opened runs only for the current channel visit (at most 64), and opens a run when
a jump targets one of its messages. Whether Discord's ignore feature also replaces reply previews
is unverified, so replies to ignored authors still preview normally. No endpoint is involved.
Offline reducer, decoder and local HTTP tests cover these actions; normal-user acceptance,
cross-device behavior and native interaction remain live-unverified. No accounts were accessed.

Inline spoilers (September 10): Discord's [Spoiler Tags help](https://support.discord.com/hc/en-us/articles/360022320632-Spoiler-Tags)
documents paired pipe delimiters and exempts code blocks. The native timeline recognizes
bounded paired literal delimiters outside code, with up to 32 independently revealed text
regions. Hidden spans create a keyboard-focusable reveal control rather than hidden text,
links, references or emoji widgets. Spoiler attachments/cards keep a separate media reveal;
reply previews remain conservatively concealed. Parser limits use conservative concealment
instead of exposing uncertain source. This is a local Markdown subset, not full Discord parsing
parity; native accessibility and live rendering equivalence remain unverified.

Incoming typing (September 10): Discord's [Typing Start event](https://docs.discord.com/developers/events/gateway-events#typing-start)
documents channel/user IDs and a Unix-seconds timestamp. The decoder accepts only these fields
within 16 KiB and discards optional guild/member metadata; invalid signals are ignored. The
desktop retains at most eight current-conversation users for at most ten seconds, rejects old
timestamps and more than five seconds of future skew, and clears state on navigation, messages
from that author, disconnect and access/session changes. Names come only from existing DM,
People or timeline state; missing identities use a generic label. Signals never cause profile
requests, outgoing typing, subscriptions, storage writes or timeline re-layout. A separate
eight-slot lossy inbox preserves reliable-event capacity; duplicate/burst wakeups are bounded
to eight per two seconds. The UI schedules only the next visible expiry, with no dot animation.
Existing People typing subscriptions are unchanged; guild delivery may depend on that pane's
subscription. Service availability and normal-account acceptance remain live-unverified.

Typing indicators (October 17, 2026): Serein now sends this account's typing with the
documented [Trigger Typing Indicator](https://docs.discord.com/developers/resources/channel#trigger-typing-indicator)
endpoint (`POST /channels/{id}/typing`, empty body). It is sent only when a keystroke changes
a new-message draft in the open conversation (never while editing) and the account could send
there, at most once per channel every eight seconds against Discord's ten-second display, and
again after this account's own message ends it. Sixteen recent outgoing channels are retained;
when full, new channels are suppressed until a timestamp expires. Typing shares the message
writer and an ordering guard with attachment sends. A newer indicator or send discards pending
typing; started requests finish before a send can begin. Queued indicators older than two
seconds are dropped. Failures other than session-ending ones are ignored, and the offline
preview never sends it.
Received typing now also tracks DMs and group DMs that are not selected, in a fixed sixteen
entry store (channel, typist, deadline) with the same expiry and validation. The transport
admits known private conversations alongside the selected channel, with eight coalesced
signals per two seconds across all channels. Stored typing is cleared on
session, access and failure changes but kept across navigation. The DM list and DM avatar
replace the status dot with Discord's typing pill (status colour, three pulsing dots); group
DMs use grey. The People pane does the same for members typing in the open channel. The pill
animates at 20 frames per second only while drawn; indicators expire within ten seconds.

Message components (September 19, issue #313): native action rows, buttons, string/user/
role/mentionable/channel selects, Components V2 sections, containers, text, thumbnails,
media galleries, files and separators retain bounded typed service data. Modal controls
include labels, text inputs, selects, radio groups, checkbox groups, checkboxes and
explicit native file selection. User/mentionable selectors reuse on-demand member
search; role/channel selectors use the loaded account catalog.
Buttons and form submits use the unofficial normal-account `POST /interactions` path,
with the active Gateway session, a unique nonce, and no automatic write replay. Gateway
success/failure/modal events are correlated; an HTTP acceptance alone is not completion.
Private replies are session-only and never saved with channel history. Premium purchase
buttons and unknown controls contribute to one fallback per timeline message. Media links use
the existing safe preview and destination-confirmation policy.

Select menus show selected labels, option descriptions and emoji. Single selections
submit directly; optional selections can be cleared. Form inputs have larger padding
and multiline fields have room for longer answers. Link buttons keep their text on one
line and display an external-link icon. Rendered components do not add an Open in
Discord button. Channel category labels also stay on one line with truncation.

The [official component reference](https://docs.discord.com/developers/components/reference)
describes schemas; normal-account submission and modal Gateway events are unofficial
([first-hand interaction reference](https://docs.discord.food/interactions/receiving-and-responding)).
This is not full Discord component parity: premium purchases are unavailable, and
synthetic checks do not verify live application responses, modal uploads or purchases.
Normal-account interoperability and Windows/Linux visual equivalence remain unverified.
Stickers and unsupported future poll layouts retain presence markers and an Open in Discord fallback. Supported polls now have native cards, as described below.
Unknown sticker formats retain their names when available.
Old cached component markers acquire controls only after normal history refresh.

Run the offline native component preview with:

```bash
cargo run --locked -p serein --features demo -- --demo --demo-components
```

Choose a dropdown option or click **Open sample form** to inspect the synthetic controls.
The separate `--demo --demo-check-components` mode checks the synthetic interaction flow.

External fallback (September 10): unsupported channel rows and message placeholders offer
Open in Discord through an explicit browser confirmation. URLs use the fixed Discord HTTPS
origin and typed guild/channel/message IDs; DMs use @me with the conversation ID. No content,
names, credentials or signed media URLs enter the route. Zero IDs, missing DM/guild identity
and unavailable view permission disable the action. Discord's [message-link help](https://support.discord.com/hc/en-us/articles/206346498-Where-can-I-find-my-User-Server-Message-ID)
documents linking to an accessible message/conversation; its [Trust and Safety example](https://support.discord.com/hc/en-us/community/posts/1500000159602-How-to-Properly-Report-People-On-Discord)
shows the guild and @me path structure on the older discordapp.com domain. The current
discord.com route is an integration assumption, not a new API guarantee. Headless tests cover
construction and explicit confirmation; native launch, browser account selection and destination
resolution remain owner-unverified. The browser uses its own session and Discord authorization.

Loaded threads (September 10): READY guild thread arrays follow the original [discord.py-self guild parser](https://github.com/dolfies/discord.py-self/blob/master/discord/guild.py); active create/update/delete, scoped sync, archive eviction and owner-removal handling are informed by its [dispatch implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py). Discord's [Gateway thread events](https://docs.discord.com/developers/events/gateway-events#thread-list-sync) document the guild/parent scope and membership fields. These primary sources establish wire evidence, not normal-account acceptance; no implementation blocks were copied. Active discovery is limited to service-supplied snapshots/events; explicit archive reads are described below, with existing subscriptions unchanged. A visible unresolved channel mention, and a Discord chat link to a thread this session never loaded, each perform one bounded documented channel read and admit only a same-guild thread whose loaded parent remains viewable; resolved names are retained in a bounded session-only cache. Unknown updates do not otherwise hydrate a missing thread. See native navigation scope.

Serein is unofficial and not endorsed by Discord. No normal-user live session has been tested. Technical compatibility does not imply approval. Discord forbids normal-account automation outside its OAuth2/bot API and warns of account termination ([policy](https://support.discord.com/hc/en-us/articles/115002192352-Automated-User-Accounts-Self-Bots)); its [terms](https://discord.com/terms) also apply.

Server identity tags (September 19): Discord's documented [User object](https://docs.discord.com/developers/resources/user#user-object) may include `primary_guild` with an enabled identity, guild ID, tag and badge hash. Serein retains a valid identity from ordinary user payloads for profile cards, server-channel and thread member rows, one-to-one DM rows and, since November 2026, message author headers (cozy and compact; Settings › Chat can leave them out of messages). Cached history is stored without the identity, so restored rows show tags only after the message author is seen in a fresh payload. Profile cards can therefore show it before the unofficial extended-profile request completes or when that request fails; a completed extended profile remains authoritative, including removal of a stale tag. The older duplicated `clan` shape is accepted only as a bounded fallback. Normal-account delivery remains live-unverified.

| Capability | Credential / evidence | Classification | Serein status / fallback |
|---|---|---|---|
| Supported sign-in | OAuth2 access token; [scopes](https://docs.discord.com/developers/topics/oauth2) | Documented for limited scopes; RPC/other scopes restricted | No full replacement-client grant established. No invented OAuth login |
| Token sign-in | Normal-user session credential intentionally entered by its owner; [Abaddon source](https://github.com/uowuo/abaddon/tree/master/src/discord) reviewed today | Unofficial, unstable, account risk | Available on the main sign-in screen in every build, saved like a normal login, no extraction from other software; actual service validation pending |
| Official login webview | The owner completes Discord’s hosted login; [Wry](https://docs.rs/wry/0.57.0/wry/) supplies an ephemeral platform webview | Official hosted UI, **unofficial/unstable handoff** | Implemented bounded same-origin Authorization-header observation in the temporary webview; synthetic bridge tests only; email, QR, MFA, CAPTCHA and passkeys are individually live-unverified |
| Saved login | Normal session credential in [OS keyring](https://docs.rs/keyring/4.2.0/keyring/v1/) | Native credential-store integration | Save after verified native readiness, restore at launch, delete on logout; real credential-store round trip not exercised |
| Account and guild summaries | Normal session `/users/@me`, `/users/@me/guilds`; [user API](https://docs.discord.com/developers/resources/user) and Abaddon | Public resource shapes; normal-session behavior unofficial | Experimental adapter, not live verified |
| Channels / existing DMs | Normal session; READY navigation and guild channel resource; Abaddon | Unofficial session snapshot | Fail visibly on oversized/incompatible metadata; no member scraping |
| Server categories | [Channel resource](https://docs.discord.com/developers/resources/channel), existing session snapshot and channel events | Documented metadata; normal-user delivery unofficial | Ordered collapsible headings, orphan fallback, partial create/update/delete; offline and keyboard tests; details |
| Server icons | [Image reference](https://docs.discord.com/developers/reference#image-formatting), guild metadata and GUILD_UPDATE | Documented CDN path; nested READY properties unofficial | Cached static icons and hash updates, initials fallback, offline tests; details |
| Message embeds | [Message resource](https://docs.discord.com/developers/resources/message#embed-object) | Documented attributes; normal-user delivery/proxy conversion unverified | Native cards, partial embed-only updates, suppression/spoilers, cached static service-proxy previews; own-message embed removal via SUPPRESS_EMBEDS; video opens externally, limits |
| People / member pane | Normal session; [discord.py-self Gateway](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py), [member-list identity](https://github.com/dolfies/discord.py-self/blob/master/discord/abc.py), [wire types](https://github.com/dolfies/discord.py-self/blob/master/discord/types/gateway.py) | Unofficial and unstable | On-demand opcode 37 with the required guild typing subscription, first 100 list positions, typed incremental operations, identity/request filtering and 15-second timeout; list identity resolves from current bounded permission metadata rather than the initial channel snapshot; DM recipients from READY. Missing metadata or unsupported replies show unavailable; live-unverified |
| Profile pictures | [Discord image formatting](https://docs.discord.com/developers/reference#image-formatting), [User resource](https://docs.discord.com/developers/resources/user#user-object) | Documented CDN paths and user metadata; normal-session acquisition unofficial | Static PNGs, credential-free requests, account-isolated disk cache, bounded decode/textures, fallback initials; offline transport/cache tests only |
| User mentions | [Message formatting](https://docs.discord.com/developers/reference#message-formatting) | Documented syntax; normal-user notification behavior unverified | Local @ autocomplete, clickable names/profile cards, exact user allowlists, bounded SQLite metadata; tests and limits |
| User profile cards | Normal session `/users/{id}/profile`; documented [User object](https://docs.discord.com/developers/resources/user#user-object); [public implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py) | Base server identity shape documented; extended route and normal-session delivery unofficial/live-unverified | Anchored popout with banner/avatar/bio/pronouns/badge artwork/server tag/theme colors/connections/mutual servers and retained presence/custom status, cancellable requests and visible failures. Bounded base-user identity supplies compact badge/tag chips in profile, member, direct-message and message-header rows while the extended profile is unavailable; badge CDN paths are observed, not documented; evidence |
| History, send, edit, delete, replies | Normal session; [message resource](https://docs.discord.com/developers/resources/message) and Abaddon | Documented bot-facing resource; user compatibility unofficial | Experimental text adapter; owner permissions remain server-authoritative |
| Realtime, resume | Normal session; [Gateway](https://docs.discord.com/developers/events/gateway), Abaddon Identify/READY | Documented lifecycle; normal-user Identify and dispatch differences unofficial | Bounded JSON transport; incompatible snapshots fail. The Gateway address is the fixed `wss://gateway.discord.gg` (unofficial: the web client's page config), not a `GET /gateway` answer, and READY supplies the account identity instead of `GET /users/@me` |
| Rate limits | Credential-specific response headers/body; [rate limits](https://docs.discord.com/developers/topics/rate-limits) | Documented; do not assume bot quotas | Conservative shared cooldown; a message send rejected with a JSON 429 and a finite positive retry_after stays pending and is resent with its nonce after the service's wait, at most 30 times, with the official client's "sending too quickly" notice. No other write is retried. Idempotent reads wait out up to two short JSON 429 responses. An HTML or plain-text 429 (a Cloudflare block page, unofficial) never changes host and is never automatically retried, including by the outer message queue: it starts the shared cooldown from `Retry-After`, the reset header or a 60-second default and stops the connection with a non-retryable block reason. Missing or invalid JSON retry_after also prevents automatic resend. Account codes 40002 and 40004 stop authenticated traffic; 40003 and 50007 hold back the relevant writes; see "Flagging-risk corrections" below |
| Nonce correlation | Message nonce; message resource | Documented finite deduplication; user applicability unverified | Correlate confirmations only; no automatic ambiguous resend or indefinite idempotency claim |
| Native message formatting | Existing message content; [pulldown-cmark source](https://github.com/pulldown-cmark/pulldown-cmark) and [egui LayoutJob](https://docs.rs/egui/0.38.1/egui/text/struct.LayoutJob.html) | Local rendering; no additional service capability | Bounded emphasis/code/quotes/lists/strike, inert HTML, explicit HTTP(S) link confirmation, up to 32 inline text spoilers with separate media reveal; CommonMark differs from Discord Markdown; no automatic previews |
| Read markers | Normal session; [discord.py-self HTTP](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py) and [dispatch implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py) | Unofficial and unstable | Explicit per-message acknowledgement, optional manual mark-unread (`ack_message(manual=True)` plus the previous snowflake), guild `POST /guilds/{id}/ack`, bounded READY read state, MESSAGE_ACK and PASSIVE_UPDATE_V2; synthetic checks only, actual cross-device behavior unverified |
| Relationships | Normal session or restricted Social SDK scopes; OAuth scope table and Abaddon | Unofficial / restricted | Unsupported |
| Reactions | Normal session; [message reaction resource](https://docs.discord.com/developers/resources/message#reaction-object) and [Gateway reaction events](https://docs.discord.com/developers/events/gateway-events#message-reaction-add), rechecked September 10 | Documented routes/shapes; normal-user acceptance live-unverified | Native counts, eight-emoji picker, existing Unicode/custom emoji toggles, normal own-reaction PUT/DELETE and bounded message readback. Synthetic HTTP/Gateway/keyboard tests pass; no live validation |
| Upload / preview / save | Normal session + separate credential-free media transfer; [attachment reference](https://docs.discord.com/developers/resources/message#attachment-object) and [normal-user staged upload](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/abc.py#L1551) | Documented attachment metadata; staged upload unofficial; service delivery/conversion live-unverified | Up to ten explicitly selected files totaling 1,073,741,824 bytes, streamed upload/cancel and message confirmation; Discord enforces the account's lower entitlement limit. Static previews, native viewer, image/video attachment context menus with native clipboard copy, and explicit image/file Save As (1 byte through 1 GiB). Upload limits below; preview/save limits |
| Conversation search | Normal session; [discord.py-self search flow](https://github.com/dolfies/discord.py-self/blob/master/discord/abc.py), [HTTP routes](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py), [response types](https://github.com/dolfies/discord.py-self/blob/master/discord/types/message.py) checked September 10 | Unofficial and unstable | Search current conversation, numbered result pages, snapshot snippets, history revalidation on Open message; indexing/permission failures are visible. Live-unverified |
| Pinned messages | Normal session; [Get Channel Pins](https://docs.discord.com/developers/resources/message#get-channel-pins) and [normal-user implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py) | Documented route; normal-user acceptance live-unverified | Manual 25-pin pages, Older/Retry, Reload newest and history-validated Open message; pin/unpin mutations unsupported |
| Threads / forums | Normal session; navigation and archive scope, archive sources below | Wire evidence checked September 10; normal-user behavior live-unverified | READY/thread-event reconciliation, parent/post hierarchy and manual public/private/joined-private archive pages implemented; a chat link or a flagged starter admits one unloaded thread per bounded read; complete active directory and create/join controls remain incomplete |
| One-to-one DM voice | Normal session + per-call credentials; [Discord voice](https://docs.discord.com/developers/topics/voice-connections), [DAVE](https://daveprotocol.com/), [discord.py-self signaling](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py) | Voice transport/DAVE documented; normal-user DM entry/ringing unofficial; implementation live-unverified | Native Opus/CPAL/DAVE v1 path, call controls and bounded resume implemented; synthetic tests only. Physical audio and official-client two-way call gate blocked; voice included in every build |
| Logout | Local credential/task disposal; OAuth revocation applies only to OAuth tokens | Local behavior implemented; remote session revocation unverified | Local logout only, does not delete sent messages or claim server token revocation |

`messages.read` refers to local RPC; it is not a general REST chat grant. `rpc` needs approved-partner access and depends on the official application. Social SDK relationship access does not establish general desktop-client chat access. No client secret, token broker, native password endpoint, CAPTCHA/MFA workaround, or harvested QR flow is implemented. REST, uploads, the Gateway and the verification webview share one browser-shaped client identity (`client_core::fingerprint`). The owner explicitly requested the official login page in an authentication-only webview and secure saved login; OAuth is not the product login.

Discord states DAVE is required for the listed call types from March 1, 2026. libdave supplies encryption components, not capture, playback, codecs, jitter handling, or a complete call engine. No legacy unencrypted fallback is acceptable.

All implemented network features remain **experimental and live-unverified** until the manual gate in authentication.md passes. Public bot documentation is protocol evidence, not proof of normal-user acceptance. Abaddon was inspected for wire evidence only; no GPL source is copied into this dual-licensed implementation.

September 10 continuation: Gateway documentation was rechecked for heartbeat, Resume and invalid-session handling. Offline coverage now includes a real loopback WebSocket lifecycle, including non-resumable invalidation and credential-expiry close; no Discord connection was made. The localhost dial override is compiled only into unit tests and never changes production/resume origin validation. Native formatting, font glyph coverage and persisted appearance have offline tests; these do not expand the live-verified capability set.

## Authentication evidence and changed requirements

The owner superseded the initial storage/login constraints during implementation: official-login webview, saved OS credential-store token, and subsequently bounded local SQLite caches/drafts are now required/allowed. The documentation records the final policy.

[Discord Userdoccers’ original protocol research](https://docs.discord.food/authentication), checked 2026-09-09, describes normal-user password login, MFA tickets, and authentication tokens. It is unofficial evidence, not Discord approval. The final implementation delegates that login to Discord’s hosted UI instead of implementing these endpoints itself. Email/phone login, QR, TOTP, CAPTCHA, passkeys and device verification are offered only as the official page permits in the platform engine; none was tested with a real account here.

The handoff is original code in `crates/platform/src/login-handoff.js` and the Linux WebKit resource observer. It observes an Authorization header only for this temporary webview’s own `https://discord.com/api/v*/` requests, after user-controlled authentication. It reads neither localStorage nor other applications, profiles or tabs, and does not inspect passwords or QR secrets. A random per-webview capability scopes the IPC handoff; Rust validates that capability, the IPC origin, and token length, then verifies the account via `/users/@me` and rejects bot accounts. This handoff is a technical hypothesis with offline tests; Discord’s current page may use an unsupported transport, reject the embedded engine, or change its behavior. Failure must not be called successful login.

Navigation is limited to Discord’s HTTPS origin; new windows and downloads are blocked. Third-party challenge subframes are left to the platform engine; popup-dependent methods may fail. The login page keeps the platform engine; no official desktop-client user agent or properties are supplied. Serein's own connections present the browser identity described in [authentication](authentication.md) (unofficial, live-unverified). Resume URLs are restricted to recognized Discord gateway hosts.

September 10 People/avatar continuation: the member subscription uses the opcode 14 shape found in the current original discord.py-self implementation. [Original lazy-guild research](https://arandomnewaccount.gitlab.io/discord-unofficial-docs/lazy_guilds.html) describes list positions including groups and ambiguous empty SYNC responses; it is unofficial evidence, not a service guarantee. A newer opcode 37 has also been [reported by Userdoccers](https://github.com/discord-userdoccers/discord-userdoccers/issues/191); Serein does not claim opcode 14 works for every account. Channel-specific list identities require the available everyone-role permissions and channel overwrites. The small noncryptographic Murmur3 identity calculation is implemented locally and checked against known vectors; no third-party client code blocks were copied. This identity selects a list; it grants no permissions. No complete member directory is fetched or persisted. Profile cards expose only available name, ID and avatar, not invented bios, roles or relationships. Server-specific custom avatars and full profile endpoints remain unsupported.

## DM voice evidence — September 10

Normal-user DM entry uses guild_id:null with main Gateway opcodes 13/4, based on the original [discord.py-self Gateway implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py). CALL_CREATE/UPDATE/DELETE and voice state/server shapes follow its [dispatch source](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py) and [voice types](https://github.com/dolfies/discord.py-self/blob/master/discord/types/voice.py). Ring/stop-ringing use the [HTTP implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py); its [DM connect flow](https://github.com/dolfies/discord.py-self/blob/master/discord/channel.py) establishes voice before ringing. These are unofficial interoperability evidence, not approved normal-account APIs or a bot-token workaround. No source-code blocks were copied.

Discord's documented voice transport and [DAVE protocol](https://daveprotocol.com/) supply encryption/protocol requirements. Serein uses vendored Davey (0.2.1 line, upstream HEAD)/OpenMLS, an unofficial implementation, rather than claiming to ship Discord's libdave or an independently audited engine. Real MLS, DAVE, RTP, Opus and loopback WebSocket/UDP tests exercise the adapter with synthetic participants. They do not verify current Discord acceptance, microphone permission, device quality or a remote official client. Existing group DMs, Stage channels and camera video remain unsupported; outgoing screen sharing is covered by the September 11 addendum. Guild voice is implemented separately below, with its live gate still unverified. See [voice scope and owner-operated gate](voice.md) and [adapter details](../crates/discord-voice/README.md).

Image attachments: documented wire metadata and spoiler bit 3 are implemented; additional sensitive flags and proxy PNG conversion rely on unofficial implementation evidence. Native viewing and bounded cache/patch behavior have offline coverage; actual account image delivery remains unverified. Scope and sources.

Read-state continuation (September 10): channel read cursors and latest-message IDs drive boolean unread badges; absent service read state remains unknown. The guild rail tick ignores muted guilds, muted categories, muted channels, and voice channels. Voice chat stays behind Show chat, so leftover text-in-voice cursors do not light the server icon. Mentions on those channels still add the red count. A live-edge page whose rows sit at or behind the cursor is not unread. The message menu sends one acknowledgement only after an explicit action on a loaded message in a fresh authenticated view. Incoming manual mark-unread updates are honored. A later Gateway update wins over an in-flight HTTP completion. Snapshot/update lists are capped at 4000 entries, retained cursors are limited to known navigation channels, and only one write is pending.
Outgoing mark-unread and guild acknowledgement (September 16): Mark Unread ACKs the previous snowflake with `manual: true`, matching unofficial [discord.py-self `ack_message`](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py). Server Mark As Read uses `POST /guilds/{guild_id}/ack` from the same source. A manual unread in a DM or group sends `mention_count` for the loaded messages now past the cursor, because Discord does not calculate that badge. Mark Unread in a guild channel sends `mention_count` for loaded pings in that range. Server Mark As Read still omits it. Live Discord acceptance is unverified. A legacy acknowledgement token, if supplied, is capped at 2048 bytes in zeroized session memory; the response body is capped at 4096 bytes. Neither cursors nor acknowledgement tokens are written to SQLite. The linked primary client implementation supplies unofficial wire evidence; local HTTP/WebSocket fixtures do not establish Discord acceptance.

Search continuation (September 10): guild conversations use the guild search route with an exact channel filter; DMs use the channel route. Search content is percent-encoded and sorted by timestamp, descending by default or ascending when Oldest is chosen (the service sorts the whole result set, so ascending page one starts at the earliest match), with bounded offset pagination. A message cursor continues with `max_id` when descending and `min_id` when ascending (unverified for ascending). `has:` accepts image, video, link, file, embed, sound, poll and sticker, plus forward sent as the service's unofficial `snapshot` value. Query date boundaries remain fixed across numbered pages. One replaceable task uses existing REST permits, deadlines and cooldowns. Indexing responses require another deliberate Search action after the service delay; no automatic polling, broad account search, advanced filters, NSFW override or search-result persistence is implemented. Service totals and partial-index status are displayed as supplied, not asserted complete. Opening a result fetches up to 50 history messages ending at that ID and positions the timeline there; unavailable results are reported. Existing reload returns to latest history. Search snapshots are cleared on relevant edits/deletes, navigation, disconnect, permission invalidation and logout. Original-client sources supply wire evidence only; no source-code blocks were copied and no authenticated service request was used as validation.

Flatpak locale containment (October 2, 2026): after GTK initialization, Linux login
and invite-verification webviews reject a non-UTF-8 effective encoding inside
Flatpak before constructing WebKit. The existing error surface provides runtime
language/restart guidance; sign-in and reconnect preserve the fixed local error
label instead of replacing it with a generic webview error. No environment/global locale, sandbox permission,
authentication handoff or storage setting is modified. This contains the known
C-locale subprocess-start failure; it does not repair missing runtime locales or
establish successful sign-in. The guard intentionally also blocks ASCII-only
Flatpak setups that might otherwise happen to work. Native non-Flatpak webview admission
is unchanged. See [Flatpak troubleshooting](../packaging/flatpak/README.md#loginverification-locale-troubleshooting).

Login compatibility correction (September 10): READY read_state accepts both the legacy array and the versioned entries/version/partial object, under the same 4000-entry bound. Serein's Identify does not request the versioned_read_states capability; rejecting the legacy shape previously rejected the entire login payload. The capability's effect is described in the original [discord.py-self capability definitions](https://github.com/dolfies/discord.py-self/blob/master/discord/flags.py), rechecked September 10. Partial snapshots leave omitted channels unknown. Identify capabilities remain unchanged. Static error labels distinguish account verification, Gateway discovery, READY decoding and connection setup without exposing payloads, credentials or remote error text. Synthetic regression and loopback evidence do not establish actual account login success.

## Reaction refresh and pinned messages - September 10

Incoming reaction updates (September 14): validated Gateway add/remove events now
update the affected Unicode/custom emoji count immediately, including burst counts.
Remove-emoji and remove-all events update the same visible list. Own normal/burst
membership flags prevent optimistic toggles from double-counting their Gateway echoes.
The existing bounded, coalesced message readback remains in the background to reconcile
HTTP/Gateway ordering; known counts stay visible while it runs. Unknown snapshots are
not treated as zero, and unsupported event details retain the conservative readback
path. Repeated/stale sequenced reaction dispatches are ignored. Late history responses
preserve newer reaction values without discarding newer message content. These are
synthetic parser/Gateway/reducer/egui checks, not live normal-account validation.
Wire types follow the official [Gateway reaction events](https://docs.discord.com/developers/events/gateway-events#message-reaction-add).

Reaction readback now uses a history request with limit=1 and around=the exact message ID, matching the current normal-user [discord.py-self get_message implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py). The prior single-message GET can reject normal-user sessions; its Forbidden result caused the existing channel-invalidation policy to clear the conversation. Exactly one matching channel/message record is accepted. Missing targets, neighboring messages and malformed/oversized-count replies leave reaction state unavailable without substituting content. Genuine Forbidden history responses still revoke the channel and its cached history. No write is automatically retried.

The thread starter read uses the same history request, `GET /channels/{parent}/messages?limit=1&around={thread}`, instead of the single-message GET, which is the documented bot route; normal-account behavior follows the same unofficial [discord.py-self get_message implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py). Only the record with the thread's own ID in the parent channel is accepted; a neighbor, an empty reply or a deleted starter leaves the starter row out and the "Thread started from an earlier message" system row stays. A failed starter read does not invalidate the channel. This is not validated against a live account.

Pinned-message browsing uses GET /channels/{channel}/messages/pins?limit=25, following [Discord's Get Channel Pins reference](https://docs.discord.com/developers/resources/message#get-channel-pins) and the primary normal-user implementation's [pins_from request](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py) and [pin iterator](https://github.com/dolfies/discord.py-self/blob/master/discord/abc.py), rechecked September 10. Older pages send the last pin's timestamp as the ISO8601 before cursor, independently of message IDs. Nanosecond precision is retained; each page must advance in pin order. Pages replace the previous 25-item snapshot, with explicit Older pins, Retry older pins after failure, and Reload to newest. Returned has_more controls continuation; no complete/stable listing is promised while remote pins change. Summaries remain text-only with concealed spoilers. No pin/unpin mutation, background polling or automatic acknowledgement is implemented. Open message revalidates normal history. Search, pins and archives share one cancellable task/result slot; none of these snapshots is persisted. No owner-controlled live service test has validated these changes.

## Single-file uploads - September 10

The selected file is uploaded only after Send. Serein requests a staging target with authenticated `POST /channels/{channel}/attachments`, using `files:[{id:"0",filename,file_size}]`; streams a credential-free PUT to its `upload_url`; then creates a message with `attachments:[{id:"0",filename,uploaded_filename}]`. Existing content, reply, explicit mention allowlists and nonce correlation are preserved, including attachment-only messages. This sequence follows the primary [HTTP implementation](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/http.py#L1073), [route](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/http.py#L1527) and [file serialization](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/file.py#L197), inspected at commit `2ba64a9a997e151a9c259984e0a179b1fdf4aff4`. No implementation source was copied. Public bot multipart examples do not verify this normal-user path.

Only `https://discord-attachments-uploads-prd.storage.googleapis.com` on effective port 443 is accepted. This exact origin was independently observed in the public `Content-Security-Policy` returned by unauthenticated `curl.exe --silent --head https://discord.com/app` on September 10. Userinfo, fragments and redirects are rejected; signed path/query values remain opaque, bounded and unlogged. A separate HTTP client sends neither Discord authorization nor cookies to storage. Test-only loopback origins are absent from shipped builds.

The local ceiling is **up to ten nonempty regular files totaling at most 1,073,741,824 bytes (1 GiB)**, Discord's published Nitro maximum. Discord's [File Attachments FAQ](https://support.discord.com/hc/en-us/articles/25444343291031-File-Attachments-FAQ), updated September 30, 2026, states a 20 MB free limit, 50 MB Nitro Basic limit and 1 GB Nitro limit; server permissions, experiments and rejections remain authoritative. Composer guidance follows the effective limit: the account's `premium_type` from READY (20 MiB free, 50 MiB Classic/Basic, 1 GiB Nitro) raised by the channel's server Boost tier when higher (documented tier 2 = 50 MB and tier 3 = 100 MB for all members, from the sent `premium_tier`, never recomputed from `premium_subscription_count`, which also counts boosts allocated to additional perks). The tier/count/progress-bar fields are decoded from READY/GUILD_CREATE/GUILD_UPDATE and validated (tier 0..=3, count ≤ 1,000,000); when the owner enabled the progress bar (`premium_progress_bar_enabled`), a Boost Goal pill leads the scrolling channel list under the server banner (before Server Guide/Channels & Roles, #1594) with the count and pink fill toward the goal; it has no chevron or click until the Server Boosts screen lands. No wire field carries a goal target (verified 2026-12-21 in the documented guild object, discord-api-types, and the userdoccers guild reference, and in docs.discord.food's guild/store/entitlement objects, which carry only `premium_progress_bar_enabled`/`_user_updated_at`, `premium_features`, and per-SKU powerup `boost_price`/`purchase_limit`), so the denominator mirrors Discord's client-computed 33 (Level 3's 14 plus the standalone perks) and is **unverified**; the 36-goal servers discord.food cannot map to any decoded guild field (plausibly the tierless/powerup catalog total), so a server already at/past 33 shows only its bare count under the completion label instead of a stale denominator — a goal-setting payload, if one exists, would replace all of this. Serein does not compress/rewrite files, so Discord may reject a selection below the local ceiling. Server Boosts screen, boost purchasing/allocation, and other level-gated perks are tracked in the umbrella/perks-parity issues (#1556, #1557); Channels & Roles in #1558.

Application chunks are at most 64 KiB; negotiation and storage responses at most 64 KiB, signed URLs 4096 bytes, server upload names 1024 bytes, local paths 4096 encoded bytes and filenames 256 UTF-8 bytes. One upload job uses latest-value progress, not an expanding event queue. The PUT has a 300-second overall deadline, 10-second connection timeout and 30-second read timeout. Filesystem work stays outside rendering.

### Flagging-risk corrections - November 11

**Unofficial unless marked documented; observed in Discord's public web bundle fetched
2026-11-11 (main file plus about 360 chunks). Nothing here was exercised against a live
account, and no claim is made about how Discord classifies clients.**

- **No host change on a block (unverified cause).** Serein used to move every request to
  `ptb.discord.com` after an HTML or plain-text 429 and retry there. It now stays on
  `discord.com`, stops the connection with a non-expiry block reason and prevents
  new dispatches until the owner explicitly reconnects. Requests already in flight may finish.
- **No REST requests to learn the account or the Gateway address.** The web client reads the
  Gateway address from its page config (`GATEWAY_ENDPOINT`) and the account from READY. Serein
  no longer sends `GET /users/@me` and `GET /gateway` before connecting. A saved login is
  compared with READY's user id, a bot account is refused from READY, and a rejected token ends
  the session through Gateway close 4004 (documented). A sign-in without a remembered status
  still reads the account's status settings before Identify, as before; that read is not
  something the web client was observed doing.
- **Real locale and timezone.** `X-Discord-Timezone` is the operating system's IANA zone and
  super-properties `system_locale` its BCP 47 locale, in place of fixed `UTC` and `en-US`.
  `Accept-Language` on REST and the Gateway WebSocket lists the OS language preferences the way
  the web client writes `navigator.languages` (first tag bare, then `;q=0.9` downwards).
  `X-Discord-Locale` is the [documented Discord locale](https://docs.discord.com/developers/reference#locales)
  nearest to the OS locale; the web client sends its interface language there, and Serein's own
  interface-language setting is not sent. A value the OS does not report, or one that is not a
  plain tag or zone name, falls back to `en-US` / `UTC`. The login and verification webviews
  take their language from the same OS settings through the platform web engine.
- **Account-restriction error codes (documented codes, local reactions).** 40003 (opening DMs
  too fast) refuses further DM and group-DM creation locally for the response's `retry_after`,
  capped at one hour, or ten minutes when none is given. 40002 (account verification required) and 40004 (message sending disabled)
  now stop authenticated traffic until explicit reconnection and direct the owner to the official
  client. This replaces the initial five-minute route-only hold. 50007 (cannot message this user) refuses further messages to that conversation until
  the next connection. These periods are Serein's choices, not Discord's. The account-wide codes end the
  session; none is retried automatically, and one held DM-opening route and at most 64 conversations are
  remembered in RAM.
- **Forwards are ordinary message creates.** A forward's body now has the same fixed fields
  as a typed message (`mobile_network_type`, empty `content`, `tts:false`, `flags:0`, `nonce`)
  beside its type-1 `message_reference`; `allowed_mentions` stays the explicit empty allowlist.
  A captcha on a forward still fails locally with a bounded reason; it is never replayed as text.
- **`X-Context-Properties`.** The web client's request helper sends its `context` option as
  base64 JSON in this header, and its message location enum includes `chat_input` and
  `forwarding`. Serein sends `{"location":"chat_input"}` on message creates (text, sticker and
  attachment sends) and `{"location":"forwarding"}` on forwards. The call sites that pass these
  two locations are in on-demand chunks that were not fetched, so which sends carry them is
  unverified; a third-party client's protocol notes describe the same two values.
- **`X-Failed-Requests` is not sent.** In the bundle this header counts the request helper's
  own retries after a network error or one of the statuses 502, 504, 507, 522, 523, 524, 598
  and 599. A 429 on message create is handled by the send queue, which builds a fresh request
  without it. Serein never retries a write after a network error or 5xx (the outcome is
  ambiguous), so it has no request that would carry the header, and its 429 resends match the
  web client by omitting it.

### Web-client request shapes and upload challenges - November 11

**Unofficial, observed in Discord's public web bundle fetched 2026-11-11; live interoperability remains unverified.** The upload requests now follow the shapes the official web client builds. Identity headers, `X-Super-Properties` and the client fingerprint are unchanged by this section.

- Staging stays one `POST /channels/{channel}/attachments` per file with `files:[{id,filename,file_size,is_clip:false,original_content_type}]`. `original_content_type` is the web client's browser `File.type`. Serein has no browser MIME registry, so it derives the value from a short table of well-known filename extensions and omits the field for every other extension, as the web client does for an unknown type. A browser's value for the same file can differ by platform.
- The storage PUT sets `Content-Type: application/octet-stream` for every file. It previously sent a type guessed from the extension. Serein never recompresses a file, so it sends no MD5 header, matching the web client's path for unmodified files.
- Message create (text and attachment sends) carries `mobile_network_type:"unknown"`, `tts:false` and an always-present integer `flags` (0, or the suppress-notifications bit for `@silent`), next to the existing `content`, `nonce`, optional `message_reference`, `sticker_ids` and `attachments:[{id,filename,uploaded_filename}]` with ids `"0"`, `"1"`, …
- **Deliberate difference:** Serein still always sends an explicit `allowed_mentions` allowlist computed from the message text and reply choice. The web client omits the field when it has nothing to restrict. Dropping it was not shown to be behavior-identical, so mention behavior is unchanged.
- **Remaining difference:** the web client stages and uploads files concurrently. Serein stages and uploads them one at a time, which keeps the single latest-value progress counter, the per-file completeness check and one visible challenge at a time.

The web client answers any 400 whose body has `captcha_key` by showing hCaptcha with the response's parameters and replaying the same request with `X-Captcha-Key`, plus `X-Captcha-Rqtoken` and `X-Captcha-Session-Id` when present. Serein now does the same for an attachment message's staging request and its message create, through the existing user-operated verification panel and the same five-minute, single-use, redacted challenge types as text messages. Nothing is solved or bypassed automatically. The upload stays in place while the user decides, so a challenge on message create replays only that POST with the already staged `uploaded_filename` values and never transfers a file again, and a challenge on staging replays only that file's staging request. Each challenged request is replayed once; a second challenge on the replay fails the send with a bounded reason. Dismissing the panel, expiry, leaving the conversation or cancelling the upload reports the message as not sent; bytes already staged may remain remotely as described below. A challenged modal-file submission or forum-post upload has no pending message to verify and still fails with the existing "complete it in the official client" reason. One synthetic loopback test covers the message-create challenge, its three replay headers and the absence of a second staging request or PUT; no live challenge has been exercised.

Path and open-file size/modification metadata are checked before transfer and again before message creation. Missing or observably changed files fail explicitly. These checks are not an immutable snapshot or a defense against a writer restoring identical metadata; no hidden recovery copy is created. Cancellation before message creation prevents the message POST, but staged bytes already sent may remain remotely; Serein does not claim remote deletion or a retention deadline. Cancellation after message POST begins reports an unknown outcome. No transfer or message write is automatically retried. Signed upload targets and local source paths are session-only.

Synthetic tests cover actual loopback HTTP, credential isolation, redirects, file bounds/changes, cancellation during PUT and cancellation during message creation. They do not establish normal-user interoperability: an owner-controlled developer-session test with an official-client recipient remains required. Multiple attachments, tier-dependent larger files and remote staging cleanup remain unimplemented.

File selection also accepts one native file dropped into the active conversation window. The pinned egui 0.38.1 DroppedFileHandle exposes a path; Serein moves the event handles, accepts only one absolute path within the existing path limit, and never invokes their whole-file bytes API. Drops reuse the picker validation and cancellation slot. They cannot replace an existing selection or active operation and never start an upload themselves. Unsupported/multiple drops and unavailable conversation states report an error. A composer hover hint explains the limit and explicit Send behavior. Native OS drag/drop delivery remains unverified; synthetic handle admission and late-result isolation are tested.

Archived-thread browsing (September 10): [Discord public/private/joined-private archive endpoints](https://docs.discord.com/developers/resources/channel#list-public-archived-threads) describe public and private pages ordered by archive timestamp with an ISO8601 before cursor; joined-private pages use descending thread IDs and a snowflake cursor. The primary normal-user implementation exposes the [same three HTTP routes](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py) and [channel archive selection](https://github.com/dolfies/discord.py-self/blob/master/discord/channel.py). These sources supply wire evidence, not live account acceptance. Serein makes only explicit GET requests, limits each page to 25 entries, checks archived metadata, guild/parent/type, duplicates and cursor progress, and ignores member summaries. Public/private timestamps preserve nanoseconds. Private archive enumeration requires the service permissions described by Discord, including MANAGE_THREADS; joined-private is a separate choice. Open loads history without a join/reopen mutation. No live account was used to validate these routes.

### Unicode emoji artwork (September 10, 2026)

Formatted messages (including existing formatted embed/search surfaces), Unicode reaction
counts and the reaction menu use bundled [Twemoji 17.0.3](https://github.com/jdecked/twemoji/releases/tag/v17.0.3)
artwork from Twitter and contributors, under CC BY 4.0. This is a local rendering feature,
not a new protocol endpoint or proof of matching Discord's current artwork revision.
Grapheme matching supports flags, modifiers, keycaps and ZWJ sequences, including optional
emoji presentation selectors. Code, explicit text-presentation and unknown sequences remain
literal. Original message/reaction strings and outgoing requests are unchanged. Whole-message
Copy preserves the original text; drag-selection of rendered text excludes inline image widgets.
The editable composer continues to use native font text. Custom server emoji and animation
are not supplied by Twemoji and retain their existing text fallback. Validation is synthetic;
no live Discord session was used.

### Custom server emoji, chat picker and copying (September 10, 2026)

Joined servers' catalogs are received from READY and known-guild GUILD_CREATE, updated
by GUILD_EMOJIS_UPDATE, and cleared on GUILD_DELETE. The documented emoji fields and update
shape are supported by [Emoji Resource](https://docs.discord.com/developers/resources/emoji)
and [Gateway Events](https://docs.discord.com/developers/events/gateway-events#guild-emojis-update).
Normal-user READY remains unofficial/unstable; this change was tested with synthetic events
and local sockets, not a live account. Joining new guilds' full navigation remains pre-existing
unsupported behavior. Missing catalogs are displayed as unavailable rather than empty.

Formatted message/profile/embed text renders `<:name:id>` as a static CDN image, using the
documented [custom emoji CDN endpoint](https://docs.discord.com/developers/reference#image-formatting-cdn-endpoints).
With GIF animation enabled, `<a:name:id>` (and animated named artwork links) loads the same
endpoint's documented GIF format at 64px and plays through the existing bounded off-UI decoder
and animation pool, falling back to the still PNG when animation is off or the GIF fails.
Reactions do not carry an animated flag in Serein's model and stay static. Custom reactions
use the same bounded media worker. Deleted/failing previews have a fixed
placeholder and retain copyable original markup. Standard Unicode and custom image widgets
participate in text selection: copying a selection retains Unicode sequences/custom markup,
and right-click Copy emoji copies the entire token. Selection endpoints treat each image as
one item, avoiding broken ZWJ sequences or partial custom markup. Whole-message Copy is unchanged.

The chat Emoji button opens a searchable Unicode/name palette and a joined-server rail, also
available in DMs. Search matches custom emoji names and source server names across loaded
catalogs; `:name` autocomplete includes native and image-fallback customs with their source server. Choosing
inserts at the saved text cursor or replaces its selection, preserves Unicode presentation
selectors, and records the draft without sending. Escape/close restores keyboard focus.
Catalog entries must be explicitly available and unmanaged, with known role restrictions
matched against the account's known source-server roles. A destination guild must allow
USE_EXTERNAL_EMOJIS for another server's emoji; DMs have no guild permission gate. New custom
reactions use the same eligibility rules, while existing reaction/removal semantics remain.
Unknown native eligibility remains disabled. The built-in picker and autocomplete use the current
session's confirmed Nitro entitlement for animated or external custom emoji, choosing
the native path when available and the image fallback otherwise. Static custom emoji
in their own server keep the native path without Nitro. Fallback selection requires
send permission and does not change reaction eligibility. A single fallback emoji
uses a named link requesting a lossless 48px preview when embeds are allowed.
New emoji links alongside text also request 48px. This size is unofficial and
the receiving client controls the final layout. Emoji uploads are resized to
fit within 48px on each axis.
Multiple items and fallback uploads require attachment permission. Picking
never sends fallback artwork immediately.
Discord remains authoritative for actual sends and reactions, including entitlement rejection.
Natively eligible animated emoji are inserted with their original animated markup
and shown as still previews.
Hovering a rendered emoji or received sticker shows its artwork, `:shortcode:` or catalog/sticker
name and a click hint; reaction summaries also name default emoji by shortcode.
Clicking a rendered message, embed or profile emoji opens a native information card. Standard
emoji show their shortcode and default-emoji explanation; customs use their catalog name and
source server when the ID is known, otherwise explicitly report unknown provenance. Code and
concealed spoilers stay inert, links keep their link action, and selection/copy retains the
original Unicode or custom markup. These paths are verified offline, not on a live account.
The composer now displays known user mentions as `@name`, Unicode as bundled Twemoji, and custom emoji as static server artwork, while retaining original wire text for editing/copy/send. Unresolved user IDs remain literal; unavailable server artwork shows its name.


## Server voice — September 10, 2026

Guild voice entry uses the documented [Gateway voice state update and voice allocation flow](https://docs.discord.com/developers/topics/voice-connections): guild-scoped join/mute/leave, matching owner session plus guild server update, and guild ID as voice Identify/Resume server ID. The DAVE group remains identified by channel ID. This protocol documentation is not approval or live evidence for normal-user accounts. Server channel rosters use READY, GUILD_CREATE, VOICE_STATE_UPDATE and unofficial READY_SUPPLEMENTAL/PASSIVE_UPDATE_V2 shapes from the original [discord.py-self dispatcher](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py).

The media engine extends the existing DAVE/Opus path to bounded group membership and simultaneous remote audio mixing. Server mute/deafen gates local media. Empty rooms wait without opening audio devices; microphone capture requires an established encrypted group. Stage channels and group DMs remain visibly unsupported. Main Gateway disconnect, channel/session moves, permission invalidation or voice server migration stop the current media session and require deliberate rejoin. A local audio device that disappears never ends a live call: the device is reopened in the background at a calm pace while the call keeps its place in the channel, as in the official client, and only a call that never opened audio at all reports a failure. A dropped media session of a joined call (unacknowledged heartbeats, failed resume, negotiation timeout) is rejoined automatically up to three times. Each attempt leaves the channel first and joins again only after Discord confirms the departure: a re-sent opcode 4 for a channel Discord still has the account in changed nothing and returned no voice credentials in a seven-hour owner session, so the previous in-place rejoin is no longer used. That Discord answers the leave-then-join pair with fresh credentials is unverified here. Each scheduled rejoin first asks the main Gateway to confirm its socket with a heartbeat. A rejoin waits while the Gateway is disconnected, and one whose answer was lost to a Gateway outage asks again after reconnecting without spending an attempt. No automatic call or DM ringing is triggered by viewing a roster or joining a guild channel.

The implementation is tested with synthetic protocol/crypto/UI data. The owner-controlled official-client two-way audio, multi-party join/leave, permission, device and network tests in [voice.md](voice.md) remain required before claiming working live interoperability.

### Server people subscription repair (September 10, 2026)

The member pane previously sent deprecated opcode 14 with `typing:false`. Current
[Gateway implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py)
and [channel subscription prerequisites](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py)
show opcode 37 and a guild typing subscription before requesting channel member ranges.
Serein now enables that subscription only for the active member pane and clears it with
channel ranges when the pane closes or navigation changes. This receives typing events;
it does not send typing notifications. Incoming typing for the selected conversation is
handled as described below; other conversations' typing is discarded.
The request still covers only positions 0–99, with the existing 128-KiB retained member
budget, request/list identity filtering and timeout. No full-directory fetch was added.

A read-only observation of the owner's already-open app confirmed an unavailable pane
with a nonzero server total. That is reproduction evidence, not successful validation of
this repaired build. Tests use a synthetic local WebSocket; normal-user acceptance of the
new request remains unverified. Role display is **not implemented**: only role permissions
for list identity are read; member role IDs, group headings and role colors are discarded.
Role administration is outside the product scope.


## Channel visibility and history revocation - September 10, 2026

The documented [CHANNEL_OBFUSCATED flag](https://docs.discord.com/developers/resources/channel#obfuscated-channels)
(bit 17 / 131072), described in the [obfuscation change log](https://docs.discord.com/developers/change-log#channel-obfuscation-for-users-and-bots),
is authoritative for this path. Placeholder names are not permission evidence. READY omits flagged
channels and threads under flagged parents; an independently visible child of an obfuscated category
remains visible. CHANNEL_CREATE/UPDATE and guild channel snapshots revoke flagged IDs through the
existing removal path. Thread create/update/archive admission follows the same flag boundary.
Raw navigation item and duplicate-ID limits apply before filtering. Thread sync carries explicit
hidden-ID removals in the same bounded event, including a currently browsed archived thread;
ordinary absence from an active-thread snapshot still preserves that archived view.

An unflagged guild CHANNEL_UPDATE with a valid ID, type and name can restore missing navigation
only for an already loaded guild. Optional flags, position and parent fields need not be present.
Existing channels still receive absent/null-aware patches; restoration does not replace their
omitted fields, rejoin voice or accept an old history result. Incomplete updates wait for a full
update or READY. No guild identity is guessed from an obfuscated payload.

Accepted READY replaces the readable navigation set and cancels prior history requests. Reload
requires a currently loaded text channel, as do HTTP results and disk-cache hydration. Revocation
clears the active view and ends affected voice state; restoration requires deliberate selection or
join. Voice allowances and guild roster snapshots exclude obfuscated channels.

A server-side move of this device's confirmed voice session is the exception (November 30, 2026).
Discord documents, for bots, that joining a voice channel makes it viewable and dispatches an
unobfuscated CHANNEL_UPDATE; whether user sessions get the same event, and in which order
relative to VOICE_STATE_UPDATE, is unverified. An own voice state with the same session ID in the
same guild therefore admits a destination missing from the voice allowances, and the moved call
is exempt from the local VIEW_CHANNEL and CONNECT checks until it ends; speaking still needs
SPEAK. Before this, such a move was reported as another client taking the call over, or ended at
the next permission update, while the account stayed connected on Discord. Other users' states,
other sessions and explicit joins keep the allowance and permission checks. The destination stays
out of the channel list unless it is viewable by permission. Synthetic tests only.
This closes explicit visibility and stale-response paths, not the full role/overwrite permission
mirror. Service permission failures remain authoritative; normal-user live behavior is unverified.

## Permission-aware actions (September 10, 2026)

The session now mirrors the current account's guild owner, roles, self-member role IDs and
timeout, and channel role/self overwrites. Unknown metadata is distinct from a known zero-bit
result and cannot enable guild actions, except that an unknown guild owner alone does not
block role-derived permissions (owner identity is often absent for large guilds; Discord
remains authoritative for the actual owner bypass, and ownership-dependent actions such as
leaving or deleting a server still require known ownership). Owner/administrator bypass, everyone then combined
role then self overwrites, and timeout restrictions follow the documented
[permission calculation](https://docs.discord.com/developers/topics/permissions).
Threads use their loaded text/announcement/forum/media parent's overwrites and
SEND_MESSAGES_IN_THREADS; category overwrites are not recursively applied to children.
Existing DM/group-DM text access remains service-authoritative without guild metadata.

READY and known-guild GUILD_CREATE install bounded snapshots. Role create/update/delete,
self GUILD_MEMBER_UPDATE, owner and channel overwrite updates replace the relevant metadata;
READY_SUPPLEMENTAL and PASSIVE_UPDATE_V2 can update already supplied self-member data.
No full member request or new subscription is added. Normal-user evidence is pinned to
[READY merged members](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/state.py#L1731),
[guild owner properties](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/guild.py#L691),
and [member updates](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/member.py#L375),
plus the [documented member event](https://docs.discord.com/developers/events/gateway-events#guild-member-update).
These are wire references, not live account acceptance or a guarantee of event delivery.
Absent incremental fields preserve known state; explicit null makes roles/overwrites/owner
unknown or clears a timeout. A full self-member snapshot without a timeout means no timeout.

Shared command/UI checks cover sending, attachment selection/drop/upload, own-message editing
and deletion, reactions, history/search/pins/archive reads, and voice admission/capture.
VIEW without READ_MESSAGE_HISTORY permits fresh live messages and separately authorized sends,
but cannot fetch, seed or persist history. Permission loss clears the affected loaded view,
pending reads, result pages and reply target; late content cannot restore it. Recovery drafts
remain. Read restoration requires deliberate reload/reselection. New reactions require
ADD_REACTIONS; an existing emoji can be added without that bit, with history and timeout checks.
Removing one's existing reaction remains separate. Private archive enumeration additionally
requires MANAGE_THREADS. Voice CONNECT permits listen-only joining; SPEAK gates capture;
without USE_VAD, focused push-to-talk must be enabled and held. Restoration never rejoins.

Discord remains authoritative for action rejection, private-thread membership, account emoji
entitlements and delivery of permission updates. Role names/colors, role administration,
moderating other users' messages, new guild joining, and full member-directory synchronization
are outside this slice. Synthetic parser, localhost transport and reducer/UI guard tests do
not establish live compatibility. Native automation remains paused after owner Escape stops;
no live account action, microphone capture or new native screenshot was performed.

## Composer IME shortcuts

Empty IME preedit/commit updates while idle do not block Enter-to-send or the
composer's ArrowUp edit shortcut. The pinned egui-winit integration documents
repeated empty preedits on Linux/Wayland with Fcitx. Active composition, text
commits and composition dismissal still guard shortcuts for that frame;
Shift+Enter continues to insert a newline. The shared composer applies this to
new messages and inline edits. Synthetic event tests cover these transitions;
native Ubuntu input-method interoperability remains unverified.

## Composer and notifications — September 10, 2026

See notifications for service badge/read-state reconciliation, focused
view ACKs, session-only native opt-in and fail-closed mute/DND handling. READY read-state
counts, settings and session presence use isolated unofficial normal-user wire shapes.
Synthetic protocol/UI tests are not live Discord validation. Role/everyone mention events and silent flags are handled through bounded supplied metadata
and current self roles/settings; see notifications.md for conservative classification and
live limits. Blocked relationships and complete protobuf notification preferences remain
unsupported.


### Loaded People presence (updated September 20, 2026)

The open guild People pane consumes standalone PRESENCE_UPDATE for users in its current
100-row subscription mirror. [Discord's presence event](https://docs.discord.com/developers/events/gateway-events#presence-update)
documents partial user objects and online/idle/dnd/offline status. The pinned normal-user
[dispatcher](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/state.py#L2040)
allows an optional guild scope. Serein ignores guildless updates and does not request a
friends/global directory or additional subscription flags. These are primary wire references,
not proof that a normal-user account receives these updates through this client's subscription.

Absent status preserves the known value; explicit null or unknown strings clear it to
Presence unavailable. Online, Away, Do not disturb and Offline are service-reported labels;
Offline does not distinguish an invisible user. Custom activity type 4 is normalized using the
same parser as member snapshots: at most 128 characters / 512 UTF-8 bytes, with optional Unicode
emoji and no controls. Omitted activities preserve known custom text; null, empty or no custom
activity clears it. These absent/null choices are defensive client policy, not a documented
normal-user delivery guarantee. The documented `client_status` desktop, mobile, web and VR
keys are retained as four fixed booleans; absent updates preserve them and offline/invalid
statuses clear them. Mobile presence replaces the avatar dot with a green phone glyph matching
Discord's member UI; desktop, web and VR sessions keep the ordinary presence dot and are not
listed separately. Unknown keys and values are discarded.
Other activities and partial profiles remain discarded; the guild subscription sends
activities=true to receive member presence and rich text. Bursts coalesce within a fixed 100-ms window; stale request/session/access
updates cannot modify the pane. Self-session DND notification suppression keeps its separate
existing path. Synthetic localhost Gateway, reducer and headless UI tests supply local evidence;
normal-account delivery and native screenshots remain owner-controlled validation gates.


### Keyboard conversation navigation (September 10, 2026)

Find conversation / Ctrl+K (Command+K) searches loaded navigation and retained friends by display
name, nickname and username, respecting current VIEW decisions for channels. Friends with an open
one-to-one DM appear once; group membership does not hide a friend. Direct and friend results use
their retained Discord avatar through the existing bounded avatar worker, with initials only while
the image is loading or unavailable. Selecting a friend without
an open DM reuses the bounded [Create DM](https://docs.discord.com/developers/resources/user#create-dm)
request already used by server invites, then opens its confirmed channel through ordinary history
loading. It sends no message and adds no subscription or relationship lookup. Requests are never
automatically retried; stale sessions, mismatched recipients and later navigation cannot redirect
the user. Other selections reuse the sidebar history/roster path, including cancellation and
service-authoritative permission failures. A voice result only opens the roster and does not join.
Normal-user Create DM interoperability remains unofficial and live-unverified. The query is session
UI state and never enters message content, REST requests or SQLite. Headless keyboard/IME checks
are synthetic; real platform input, screen readers and live navigation remain unverified.

## Rich timeline previews (December 27, 2026)

[Discord documents Server Hub announcements](https://support.discord.com/hc/en-us/articles/44666406599831-How-to-Set-Up-and-Use-Server-Hub).
The wire mapping is **unofficial**, based on the [Discord Web snapshot](https://github.com/Discord-Datamining/Discord-Datamining/blob/72ae48df4bcf562c787cc445a6c67674ef464944/current.js)
(message enum and modules 518782, 523154, 825476 and 72216). Type 69 carries
`guild_space_data`. Leaderboard events 1/2/3 indicate a winner, a start or a lead
change. Stats 1/2/3 measure time, days or distinct games. For time, convert positive
`secondary_value` or otherwise `value` from milliseconds to whole minutes. Resolve
`user_id` and `secondary_user_id` by identity. Music events identify the top song,
artist or listener. The timeline offers the original message in Discord because
Server Hub navigation is unavailable in Serein. No live account verification.

Missing parts of nested components, embeds, polls, stickers and references share
that action. The action requires a viewable channel and browser confirmation.
Known message categories can label empty previews without enabling new actions.

## September 10: native system-message descriptions

Discord's [documented message type IDs](https://docs.discord.com/developers/resources/message#message-types) were checked on 2026-09-10. The decoder now retains the type through REST/Gateway messages and the local history cache. The timeline describes joins/welcomes, recipient changes, calls, channel name/icon changes, pins, boosts/tiers, channel follows, discovery notices, threads, invite reminders, AutoMod, subscriptions/offers, Stage events, incident alerts, purchases and poll results. Original content/embeds/attachments still render separately. Copy and loaded reply previews include the description. Unknown types keep readable content and one confirmed link to the original message where permitted. Empty rows show a localized category or explanation.

These are native textual descriptions, not full interactive cards or proof of normal-user protocol compatibility. Call outcome/duration, subscription details, missing thread content and poll votes are not inferred. Search/pins snapshot excerpts remain their existing content-only previews; opening a hit loads the described timeline message. No live account, call or microphone validation was performed. Open PR #27 adds the external fallback and #28 adds unsupported payload markers; neither implemented these descriptions. Integration must retain their controls/markers without restoring a generic system placeholder for recognized types.


### Reply targets (2026-09-10)

[Discord's message reference documentation](https://docs.discord.com/developers/resources/message#message-reference-structure)
distinguishes an absent referenced_message (unknown) from explicit null (deleted), and supplies
channel IDs on received references. This client accepts navigation for type 19 replies and type
23 context-menu message references only, with default reference type 0, the same channel and a
positive earlier message ID. Crossposts, forwards, thread-parent references and unknown reference
shapes stay non-navigable, retaining their system description or unsupported fallback. Nested original bodies are discarded with a
bounded object visitor rather than recursively hydrated. One existing history page before
target+1 retrieves an unloaded original; there is no bulk search or background traversal.
This is public protocol evidence, not proof of normal-user endpoint acceptance. Live validation
is unperformed; offline regressions cover reference shape, missing/null data and deletion races.


### Server member identity after hydration (September 10, 2026)

A guild refresh triggered by subscribing can recreate channel navigation objects without
the READY-only member-list ID. Member requests now compute that ID from the existing
bounded role/overwrite mirror, so GUILD_CREATE and newly delivered/restored channels
subscribe with current metadata. A change in list identity retires the active request
and lets the visible pane request again; unchanged metadata preserves pending replies.
Missing metadata still means unavailable for ordinary guild channels. Thread participants now
use the separate Gateway snapshot described below.
The shared hash accepts the same u128 permission values as the permission parser.

The original [subscription lifecycle](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/state.py)
and [list identity algorithm](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/abc.py)
were rechecked. This changes local identity selection, not the opcode, requested ranges,
permissions or account access. Synthetic regression tests establish the hydration bug
and its repair, not acceptance by Discord; owner-operated live verification remains unrun.


### Member list row headers and refresh bursts (September 10, 2026)

The original [Gateway wire types](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/types/gateway.py)
distinguish top-level group summaries (ID plus count) from group items inside SYNC ranges
(ID only). Serein incorrectly required a count in every group item, rejecting the complete
member update. It now reads only the group ID needed to recognize an index placeholder;
counts are not fabricated. An exact synthetic ID-only-header regression loads the following
member at the correct position. The owner-run redacted trace confirms that member replies
were rejected by the decoder; the owner subsequently confirmed the repaired list loads.

GUILD_CREATE can emit a synchronous channel-navigation burst. The previous eight-item
reliable queue could terminate the session before the UI drained it. Admission now shares
the same 32 MiB estimated byte budget across up to 4,008 events, preserving FIFO order,
per-item limits and failure on real exhaustion. Full-burst/byte-exhaustion/cleanup tests
are synthetic; this does not promise every large account fits existing account budgets.

The owner confirmed the affected server member list loads after restarting the repaired
diagnostic build on September 10, 2026. This does not establish general live compatibility
or long-running capacity behavior.

### Member role display

The active server member pane follows the gateway member-list index. It starts with at most
100 positions and requests the next chunk only at the bottom, extending the scrollbar by up to
100 positions once that chunk starts arriving, up to the reported total (capped at 250,000).
Reopening the pane or changing conversation/session resets the prefix and scroll position.
Only visible rows are rendered. The live subscription is the visible chunk, or two
chunks when the pane spans a boundary or requests its next page. It does not clear
the guild channel subscription. The chunk loaded when the channel opened stays in a 1 MiB cache
and paints immediately on the way back. A loading snapshot does not erase it. A fresh snapshot
for a range the user already left is still stored there. Group headers and person rows come from
those slots.
The pane does not regroup loaded members or show a partial-list hint. Highest nonzero role color
sets online names independently of the hoisted role used for grouping on the gateway. Offline
names remain muted. Unknown role group ids fall back to the label Role. Role changes/removals
reuse the live permission mirror, and member list SYNC/UPDATE supplies role membership. No
directory fetch was added.

Role name, position, hoist and primary color are documented fields in
[Discord's role object](https://docs.discord.com/developers/topics/permissions#role-object).
Modern `colors.primary_color` takes precedence over legacy `color`. Secondary and tertiary
colors survive READY, role updates and role catalog reconciliation. Chat authors, online
member names, profile names and role labels render static two-stop gradients or three-stop
holographic colors. Equal positions favor the lower role ID, consistent with
[discord.py role comparison](https://github.com/Rapptz/discord.py/blob/master/discord/role.py).
Names keep their role hue. A color short of WCAG AA on the surface behind the name is lightened or darkened along that hue, and desaturated only if the extreme value still fails. Role mention text is checked against the role tint composited over the panel. The hovered message-row fill is not part of the chat-name check.
Profile name colors and role chips prefer current self/member assignments, including empty
assignments, and fall back to fetched profile roles when current membership is unavailable.
Profile chips list those assignments from the top of the hierarchy: higher `position` first,
and the lower role ID first when positions match.
Gradients color shaped glyph vertices without splitting Unicode text or recoloring color
emoji. Inline mention pills and composer mention previews retain their primary color.
`--features demo -- --demo --demo-chat --demo-role-gradients` enables synthetic gradients;
add `--demo-light` for light mode. No live Discord account was used to verify this change.
Member list subscriptions and lazy-range focus remain unofficial. Synthetic role evidence does
not establish live role behavior for every account.


### Authorized message deletion - September 10, 2026

A loaded guild message can be deleted after explicit confirmation when its author is the current
user or the current effective channel permissions include MANAGE_MESSAGES. Others' DM/group-DM
messages are excluded; edit remains author-only. Permission overwrites and thread-parent
inheritance use the existing permission resolver. The confirmation rechecks access; the server
remains authoritative and HTTP rejection/uncertainty does not synthesize successful deletion.

The [official message resource](https://docs.discord.com/developers/resources/message#delete-message)
documents deleting others' guild messages with MANAGE_MESSAGES and lists deletable message types.
Known non-deletable and unknown types are denied locally; automoderation notices require
MANAGE_MESSAGES even when their supplied author matches the user. This is dated protocol evidence,
not proof of normal-user service acceptance. Offline permission/menu/local HTTP tests are synthetic;
no message was deleted on Discord, and native confirmation/screen-reader evidence remains unverified.


## Received rich presence (September 10, 2026)

Activity types and text fields follow the [documented Gateway activity object](https://docs.discord.com/developers/events/gateway-events#activity-object).
The existing member-list snapshot and PRESENCE_UPDATE path now retains bounded rich text alongside
custom status. DM presence is admitted only for already-known accessible DM recipients; initial
friend presence from READY/READY_SUPPLEMENTAL and guild-less updates use unofficial normal-user
shapes observed in [discord.py-self's state implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py).
These sources were checked September 10; developer documentation is not proof of normal-user
support. The initial text implementation added no subscription or endpoint; artwork lookup is
described below. No agent-operated account action or live session validation was performed.
The guild subscription sets `activities: true` so the Gateway delivers member game activity
and rich text alongside presence. Only received activity metadata is displayed; missing events remain
unavailable. Offline status clears activity. Disconnect hides cached DM presence; a successful resume restores it and applies replayed changes. Fresh READY, resync and session reset discard the cache.
Join/spectate actions and progress timers remain unsupported.

DM recipients who are not friends (October 17, 2026): Discord subscribes a normal account
to the presence of users it has an open DM with, but reports non-friends through guilds:
READY `guilds[].presences`, READY_SUPPLEMENTAL `merged_presences.guilds` and guild-scoped
PRESENCE_UPDATE. Serein previously read none of these for DMs, so such a recipient stayed
Offline whatever their status. These guild sources now stand in for DM recipients who are
not friends only, batched separately within the same 100-ms window and limits; friends keep
using only the direct feed. The gateway drops guild updates for anyone else before batching,
tracking DM recipients and friends (up to 4,096 each) as channels and relationships change, and
sends the READY guild bootstrap after Startup. A shared status is discarded once that recipient
becomes a friend. As before, a DM recipient without any report is Offline, matching
the unofficial description that only non-offline users are sent. These shapes come from the
[unofficial gateway documentation](https://docs.discord.food/topics/gateway-events) and were
not validated against a live session.

Startup correction: Identify does not enable `DEDUPE_USER_OBJECTS`, so initial friend presence
arrives in `READY.presences` with `user.id`. The bootstrap now accepts that format as well as
`merged_presences.friends` with `user_id`; both use the same recipient filter and byte/item limits.
The [unofficial READY capability description](https://docs.discord.food/gateway/gateway-events#ready)
documents this format distinction. A synthetic already-running Genshin Impact activity exercises
the missing startup path. This does not verify the owner's reported live payload, change activity
subscriptions, or promote guild-scoped presence into globally authoritative DM presence.

Activity artwork: profile cards show a static image to the left of the text. The decoder prefers
`assets.large_image`, falling back to the application icon; `small_image` stays a corner badge. Numeric
assets and `mp:` references follow the [documented activity asset formats](https://docs.discord.com/developers/events/gateway-events#activity-object-activity-asset-image)
and [CDN paths](https://docs.discord.com/developers/reference#image-formatting). Media-proxy
references must also pass the existing safe image-loader path restrictions; direct external
URLs and unsupported asset schemes are never fetched. A missing/failed image keeps the text.
Encoded filename characters and source-query segments inside an admitted `external/<hash>/...`
proxy reference are retained verbatim, including encoded dots and slashes. The activity model
previously rejected those characters before the image loader could process them, silently falling
back to an application icon. The exception is limited to a validated external-proxy envelope;
encoded authorities, decoded dot-segment traversal, backslashes and references over 1,024 bytes
remain rejected. Downloads still use the fixed Discord media host and existing bounded decode
worker, without visiting the embedded source URL or following redirects. This fixes the synthetic
encoded-artwork reproduction for issue #856; the owner's specific live presence remains unverified.
Application-only activities use the unauthenticated
[`GET /applications/{id}/rpc` endpoint](https://docs.discord.food/resources/application#get-rpc-application-unauthenticated)
to obtain an icon hash, then the fixed Discord CDN app-icons path. This metadata route is
unofficial; a public sample application returned HTTP 200 without credentials on September 10.
Synthetic decoder, local HTTP, cache and egui tests cover the implementation, not normal-user
artwork interoperability. The owner confirmed presence text after launching the prior build;
new artwork has not been tested against the owner's live session.

Profile card presentation (September 16, 2026): member profiles and the bottom-left account
preview share a compact card with an activity-type header, app name, single-line details/state,
large artwork and an overlapping small image. When large artwork has no small image, the existing
application-icon lookup supplies the badge. Both references use the existing bounded image cache
and path validation. Received Gateway and local IPC start timestamps are retained as Unix
milliseconds; visible cards repaint once per second to show elapsed time. Missing timestamps
omit the timer; future starts show no negative time. The overflow menu copies the activity text
locally. No join action, new transport or persistence is added. Synthetic tests cover metadata,
layout and account-preview updates/clearing; native screenshots and live compatibility remain
unverified.


### Inline audio attachments (September 11, 2026)

MP3 and PCM WAV attachments have local Play/Pause, seek, time and volume controls.
Preview eligibility accepts a supported filename extension or MIME type, even when
the other metadata disagrees. Audio hints take precedence over image grouping;
the decoder still validates the bytes before playback.
The existing restricted Discord CDN attachment URL validator is reused; signed URLs
are neither logged nor sent with account authorization. Download/Open original remain
available for unsupported formats and clips exceeding preview limits. There is no
new Discord endpoint or voice protocol. The synthetic demo generates a WAV tone even
for its MP3-labeled card; a separate original MP3 fixture checks real MP3 decoding.
Live CDN/account interoperability and native output on other OSes remain unverified.

The streaming player no longer rejects encoded attachments above 20 MiB. It reads
validated HTTP ranges into a one-second PCM queue instead of retaining the
file. Since October 17, 2026, startup still fetches one 16 KiB range, but sequential
ranges double up to 256 KiB and the next one is fetched in the background once reading
passes half of the current one, so at most two ranges (512 KiB) are held. Output starts
after a quarter second of decoded audio (or the end of a shorter clip), and after an
underrun it resumes only once a fifth of a second is queued again. A synthetic local
range server decodes a 4 MiB WAV in at most 24 requests, where 16 KiB reads needed 256.
Seeking still replays decoding from the start, but each clip keeps up to 16 MiB of its
downloaded ranges (from the start of the file) until it stops or another clip starts, so
replaying a cached clip makes no further requests. The shared original-attachment validator still admits at most 1 GiB.
The separate 64 MiB cumulative decoded-audio and ten-minute limits remain;
servers without range support require external playback. The offline
`--demo --demo-check-audio` debug command checks public admission and decodes an entire
24 MiB WAV over synthetic local HTTP ranges, without retaining the decoded clip,
opening an audio device or contacting Discord.

M4A, AAC and FLAC (October 17, 2026): `.m4a`, `.aac` and `.flac` attachments, and the
`audio/mp4`, `audio/x-m4a`, `audio/aac` and `audio/flac` MIME families, now use the inline audio
player. An audio extension takes precedence over a `video/*` MIME type, which can be reported for
MP4-family audio; Serein previously sent such files to the video player, which showed an empty
stage. Symphonia's ISO MP4, AAC-LC, ALAC and FLAC readers decode them. The bounded source
keeps its rule that demuxers never parse attachment metadata: FLAC forwards only STREAMINFO and
skips tag, picture and padding blocks unread; MP4 validates the top-level layout, reads a movie
index of at most 8 MiB and renames its `udta`/`meta` boxes and unknown top-level boxes to `free`
in place. MP4 is the one seekable layout, because its index can follow the audio and sample
offsets are absolute. HE-AAC and fragmented MP4 remain unsupported (Download/Open original).
Synthetic 0.2-second fixtures cover AAC with a trailing index, ALAC and FLAC; live CDN delivery
of these types is unverified.

### Unknown Gateway variants (September 10, 2026)

Unknown dispatches remain ignored without granting capabilities; unsupported opcodes retain the
existing protocol-error behavior. Opt-in `SEREIN_GATEWAY_DIAGNOSTICS=1` now records bounded fixed
categories for these cases and missing dispatch names. Received names and payloads never enter
diagnostics. This changes observability, not the supported service contract. Offline local-socket
checks cover continued message delivery and heartbeat cursor advancement; normal-user service
behavior remains unverified. See storage-policy.md for exact per-run limits and stderr handling.

### Outgoing game IPC Rich Presence (September 11, 2026)

The saved, off-by-default Game Activity setting now hosts a local activity-only IPC endpoint
instead of polling an executable allowlist. It tries `discord-ipc-0` through `discord-ipc-9`
without replacing an occupied endpoint. Windows named pipes and Unix runtime/temp sockets
follow [Discord's RPC transport](https://docs.discord.com/developers/topics/rpc).
Games must connect to Serein; IPC is point-to-point, not an eavesdropping/subscription feed
from an already-running Discord instance. Enable sharing before launching the game; another
Discord client may win the game's connection. Games without IPC integration remain unsupported.

Supported: v1 handshake/READY, SET_ACTIVITY, null or omitted clear, PING/PONG, disconnect cleanup,
name/application ID, activity type, status display type (which of name/state/details the member
list shows; values other than 0-2 are dropped), details/state, timestamps and registered
large/small artwork. Text fields are limited to 128 characters, as Discord's are.
Up to five games and apps are shared at once: connected non-listening RPC clients, newest
first, then the detected game. Rows with the same application ID or name are merged, keeping the
newest RPC client over its other windows and over detection. The newest listening RPC activity
(type 2) follows them, or appears alone when there is no game. Clearing one source leaves the
others active. Local listening takes precedence over linked Spotify.
Custom Rich Presence still replaces detection. Settings and session confirmation track the
first row. The account panel falls back to received activity in the selected guild. Compact
rows use listening details as the track title when available, and show the game first when
both are present. Desktop takes precedence over mobile for the online avatar badge. If the update exceeds 4 KiB, listening is omitted first, then
the last apps; the first row and custom status always remain. Simultaneous public
display on Discord remains unverified.
Other RPC commands return correlated errors without disconnecting games that subscribe to join
events. Join/spectate actions, secrets, buttons, party actions and game-provided URLs are omitted.
Legacy omitted clears and callback subscriptions are verified against Discord's original
[SDK serializer](https://github.com/discord/discord-rpc/blob/master/src/serialization.cpp) and
[SDK runtime](https://github.com/discord/discord-rpc/blob/master/src/discord_rpc.cpp).
Timestamps accept legacy seconds and modern milliseconds (as emitted by
[discordjs/RPC](https://github.com/discordjs/RPC/blob/master/src/client.js)); values below 10^10
are interpreted as seconds. This threshold is our contemporary-date heuristic, not a documented
universal conversion rule.

Public `/applications/{id}/rpc` resolves the application name; the unofficial
`/oauth2/applications/{id}/assets` route resolves registered asset keys to IDs, following the
[public HTTP implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py). Both are
credential-free and bounded, with no redirects or automatic retries; Retry-After cooldowns
are shared across the session's metadata lookups. Unresolved artwork is
omitted and application-name lookup failures are visible. These routes and normal-user Gateway
publication remain unofficial/unstable. The existing [Update Presence](https://docs.discord.com/developers/events/gateway-events#update-presence)
path waits for READY/RESUMED, coalesces updates and limits attempts (including clears) to one
per five seconds. After system inactivity, Serein sends `afk: true` with `since` set to when
it marked the session idle and shows Online as `idle` (DND, Invisible and manual Idle stay as
chosen; the saved status is unchanged) so Discord can route push notifications to the phone. The
inactivity timeout is the account's `voice_and_video.afk_timeout` in settings-proto/1 (60 to 3600
seconds, default 600). It is read with the status, and a change in Settings rewrites only that
field, keeping the other voice settings like the status patches do. A locked screen counts as
idle at once and voice calls suppress it. This mirrors the official client and is
unofficial/unverified.

Offline tests cover native Windows IPC, malformed/oversized frames, handshake/update/clear,
unsupported subscriptions, shutdown, rich Gateway fields, rate spacing and reconnect.
Native screenshots use only `--demo`; they demonstrate settings, not IPC or Discord publication.
No live account/game compatibility was tested. Linux/macOS native execution remains unverified
on this Windows host; builds/tests or fixtures do not establish normal-user service compatibility.

Reply-framing correction (September 11, 2026): assemble the header and payload before writing.
The [C# SDK used by osu!](https://github.com/Lachee/discord-rpc-csharp/blob/master/DiscordRPC/IO/ManagedNamedPipeClient.cs)
parses each completed pipe read as a frame. Against the installed osu! SDK 1.5.0.51,
isolated synthetic Windows pipes decoded 10/10 combined replies and 0/10 split replies;
split replies disconnected even without an artificial delay. A native Rust regression
received only four bytes of a 240-byte READY before the fix and the complete reply after it.
This verifies local framing, not live game-to-Gateway publication. Byte streams do not
guarantee whole-frame delivery universally; this SDK also has a 16,384-byte read buffer
including the header. Normal READY/activity acknowledgements fit comfortably within it;
a maximum-sized 16 KiB PONG payload remains outside that SDK's single-read capacity.

Own activity display (September 11, 2026): the accepted local game report now carries
name, details, state and a registered artwork reference into one bounded session value.
The existing profile/member selectors use it for the current account without depending
on a Gateway self-presence echo. This is local presentation, not confirmation of remote
publication. Stopping sharing, clearing/disconnecting the game or ending the session
removes the local value; existing remote presence remains available as a fallback.
Other users and remote presence caches are unchanged. Synthetic rendered tests cover
both surfaces, same-game detail changes, clearing, dark/light and narrow/wide layouts.

### Server folders (September 11, 2026)

Server ordering, grouping, folder names and RGB colors use the normal-user
`GET/PATCH /users/@me/settings-proto/1` endpoint. This is unofficial and live-unverified.
The bounded adapter patches only the guild-folder subtree, retains unknown fields
and guild positions, checks the freshly read data version, and requires a confirming
response before changing the displayed layout. Conflicts and uncertain saves expose
a refresh/retry action. Other-client changes require the rail context menu's explicit
refresh; Gateway settings updates are not consumed in this slice.
Layouts left by other clients are normalized instead of rejected: a server listed
twice keeps its first placement, ID-less multi-server entries become standalone
servers, empty ID-less entries are dropped, zero or repeated folder IDs get a fresh
ID, invalid colors fall back to the default and control characters in names become
spaces. Stored servers that the account has left stay in the layout.

Primary implementation evidence checked: [settings schema](https://github.com/discord-userdoccers/discord-protos)
and [discord.py-self HTTP adapter](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py).
Limits: 1,000 stored servers, including left ones, 1,000 folder entries,
100 characters/400 bytes per name, 128 KiB retained layout, and a 6 MiB response cap for Discord's 5 MiB encoded settings value
plus its JSON envelope. Oversized settings disable organization
without hiding normal server navigation. Demo edits stay in memory; live edits persist
through Discord. No live account actions were performed in fast local validation.

### Invite acceptance (September 11, 2026)

Native invite cards offer a deliberate server join after a valid, bounded preview. The
normal-user `POST /invites/{code}` with an empty JSON body is unofficial, based on
[discord.py-self's accept_invite implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py).
It is single-attempt and uses the existing rate-limit and session-challenge handling.
A successful response confirms invite acceptance only; gateway guild/channel/permission
updates supply actual access. New gateway guilds enter the server rail. Expired or rejected
invites and uncertain writes show errors. Challenges, membership screening, and application
requirements remain unsupported in the native join flow. No challenge bypass or automatic retry.
Live acceptance and restricted-server flows remain unverified; offline demo cannot join.

Joined-server invite cards (September 16): a fresh invite preview for a known joined guild
offers **Go To Server**. It uses the same navigation as the server rail, restoring an accessible
last-viewed channel or choosing the first accessible channel. It never sends another join request.
Accepted invites without gateway-confirmed guild membership keep the pending-access behavior.
Synthetic click tests cover navigation, preserved drafts and the absence of a second join request;
native visuals and live account interoperability remain unverified.

Standalone joining (September 12): the server-rail **+** opens **Join a Server**,
including when no conversation is selected. Paste a bare code or a supported Discord
invite URL, choose **Check Invite**, review the server, then choose **Join Server**.
The explicit lookup reuses the 32-entry/4-KiB-per-preview/five-minute cache and
single in-flight lookup guard; automatic message cards still require readable history.
Input is limited to 512 characters/2048 bytes, with invite codes limited to 100 ASCII
characters. Dialog state clears across account generations. Discovery opens Discord's
public server directory in the browser; native Discovery is not implemented.


### Account activity sharing and server observations (September 11, 2026)

The local Share game activity switch does not itself enable Discord's account-wide
`show_current_game` preference. Serein now reads that preference after local opt-in
and offers Enable on Discord only when it is disabled. This explicit action uses
normal-user `GET/PATCH /users/@me/settings-proto/1`, preserving other status/custom
status bytes and guarding the fresh data version. Unconfirmed writes are not retried
automatically. Turning local sharing off clears this client's game; it does not change
other clients' account preference. External preference changes are rechecked on a
new local opt-in cycle or an explicit retry after a hidden/error response.

Post-send `SESSIONS_REPLACE` observations distinguish an aggregate public game,
hidden game, current-session receipt, aggregate omission, and no confirmation.
They match application ID/type, not every beatmap detail. Local profile/member
previews remain local; neither a successful socket write nor a local preview proves
peer visibility. Per-server, per-game and friend privacy may still limit visibility.
No speculative activity fields or client identity changes were introduced.

Sources checked: [Discord's Activity Sharing FAQ](https://support.discord.com/hc/en-us/articles/7931156448919-Activity-Sharing-on-Discord-FAQ),
[settings protobuf schema](https://github.com/discord-userdoccers/discord-protos/blob/master/discord_protos/discord_users/v1/PreloadedUserSettings.proto),
and [discord.py-self session handling](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py).
The normal-user protobuf/session behavior remains unofficial and live-unverified.
Local mock HTTP/WebSocket tests verify bounds, preservation, write confirmation,
listed/hidden/missing observations and reconnect resets. No live account was used.


### Server dropdown actions (September 11, 2026)

Create Invite uses documented [Create Channel Invite](https://docs.discord.com/developers/resources/channel#create-channel-invite)
(`POST /channels/{channel.id}/invites`) with editable expiry, use limits and temporary
membership. The default is 30 days, unlimited uses, non-temporary membership and a
new invite. The 30-day option follows the normal-user reference UI and exceeds the
public developer documentation's 7-day maximum; acceptance remains unverified.
The response must confirm the selected settings; rejection does not silently change them.
It requires known effective
Create Instant Invite and View Channel permissions for the selected guild channel.
The bounded response must confirm guild/channel IDs and a safe code before the UI
constructs a `https://discord.gg/` link. It never posts or shares the link automatically.
Selecting Create invite generates the link once. Each friend's Invite button separately
opens/reuses that friend's DM and sends the link through the existing message transport.
Only current friend relationships appear; each send needs a confirmed message response
before showing Sent. Ambiguous sends remain uncertain and cannot be retried for that link.
The friend list comes from unofficial READY/relationship events; individual sends use the
documented Create DM and Create Message routes. No live friend invites have been tested.
Leave Server uses documented [Leave Guild](https://docs.discord.com/developers/resources/user#leave-guild)
(`DELETE /users/@me/guilds/{guild.id}`). Known owners cannot leave here; pending
messages or an active guild call prevent the request. Confirmed success removes
navigation and access through existing channel cleanup while preserving drafts.
One pending action and one bounded result are retained only in the session. Requests
never automatically retry; ambiguous results remain visibly uncertain, and stale
responses cannot change a new session or a subsequently rejoined guild. Malformed
successful invite responses are treated as uncertain writes.
These routes are documented developer API protocol evidence, not approval or proof
of normal-user compatibility. Synthetic state/HTTP checks cover this adapter; live
normal-user creation/leaving, service challenges and restricted guilds remain unverified.

### Account menu and session presence (September 12, 2026)

The account card now opens a compact status submenu with Online, Idle, Do Not Disturb
and Invisible, including the latter two explanations. Custom text opens its own bounded
editor with Apply/Clear. This reuses session presence publication; no emoji picker,
account switching or public-profile editing is claimed. Timed Do Not Disturb is
described under Session presence publication.

The popout itself was restyled to match Discord's account panel: a 64-point banner with
a ring-punched 72-point avatar, a sunken card holding display name, handle, pronouns and
any custom status, then icon rows for the presence submenu (leading status glyph,
trailing chevron) and the custom-status editor (smiley, or pencil once set). Only
layout changed; presence publication, profile loading and the bounded editor are the
same. `--demo --demo-account` (or `--demo-account=status`) opens the popout with the
synthetic profile at startup for screenshots; dark and light rendering were captured
natively on macOS.

### Account-type badges (updated September 29, 2026)

Chat author headers and member-list names share a compact theme-aware badge, reserving
space when a nickname is long. BOT is driven by the user object's explicit `bot` flag;
WEBHOOK requires message `webhook_id`; APP takes precedence for bot/webhook messages
with an explicit `application_id`. Ordinary users and rich-presence embeds are not
relabeled from their names, profile errors or generic `application` objects.
Member payloads normally expose only `bot`, so these display BOT, not a guessed APP
classification. Webhooks are message authors, not invented guild members.

Verified bots use the documented `flags` or `public_flags` `VERIFIED_BOT` bit (`1 << 16`) only
when the same user object also explicitly sets `bot`. They display the compact APP
badge with a checkmark in chat and member lists; ordinary bots and application-generated
messages keep their existing unchecked badges. Missing flags remain unverified rather
than being inferred from popularity, names, profile data or application IDs.

Sources checked September 29:
[Discord User Resource](https://docs.discord.com/developers/resources/user),
[Discord Message Resource](https://docs.discord.com/developers/resources/message).
These are documented metadata fields, not a live normal-session verification.
One fixed-size model enum survives cache schema 25; legacy verified-bot state defaults
to false until refreshed. Tests cover metadata precedence, migration/roundtrip, grouping changes,
both named UI surfaces and narrow/light/dark badge layout. Native visual evidence and
live-account validation are not available in this agent environment.

### Private notes and friend nicknames (September 12, 2026)

Shared user menus expose Add Note and Add/Edit Friend Nickname; the latter requires a
confirmed friend and never changes a server nickname. Notes load before editing,
failed writes retain the draft, and clearing is explicit. Private names appear in
Friends/search, DM navigation/header/composer, message author labels, profile cards
and the typing indicator. A loaded server nickname still wins over a private name in
a server, as it does for message authors. Public names, usernames and IDs remain
unchanged.

These normal-user routes are **unofficial and live-unverified**:
GET/PUT `/users/@me/notes/{id}` and PATCH `/users/@me/relationships/{id}`.
Note 404 means no saved note; removal sends an empty note or a null nickname.
Sources checked September 12:
[HTTP implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py),
[nickname edits](https://github.com/dolfies/discord.py-self/blob/master/discord/relationship.py),
[note Gateway updates](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py).
READY/relationship patches restore private names and USER_NOTE_UPDATE refreshes the
single active note. Newer service events beat outstanding local acknowledgements.

Client limits: 256 Unicode characters/1024 UTF-8 bytes per note, 32/128 per nickname;
one retained note and at most 4000 tightly allocated nickname strings plus bounded
map overhead. Reads are capped at 2 KiB. State resets at account boundaries; no private
notes or nicknames are added to local storage/logging. Offline fixtures and local HTTP
tests are not proof of live persistence or synchronization. Native screenshots remain
unavailable in the current agent environment.

### Session presence publication

Click the footer avatar or account name to preview the global profile, select Online,
Idle, Do Not Disturb or Invisible, and apply/clear a custom status. Serein reads
the account's Discord status from unofficial `settings-proto/1` before identify
and writes that field when the owner changes it. A local `account_presence` row
is only the fallback when that read fails. Profile loading reuses the existing
bounded global-profile adapter.

The existing Gateway opcode 3 publisher coalesces both game and custom activity into
one update, with at least five seconds between attempts and publication after
READY/RESUMED. Invisible omits activities from outbound updates while retaining the
local choices. Reidentification preserves the selected status. Do Not Disturb also
suppresses this client's native notification alerts.

[Discord's Update Presence and Activity Object documentation](https://docs.discord.com/developers/events/gateway-events#update-presence)
documents the status values and type-4 custom activity shape. The 128-character /
512-byte text ceiling is this client's limit. Normal-user custom-status acceptance,
cross-client interactions and public visibility remain unverified. The menu says
public visibility is unconfirmed; an outbound socket write is not confirmation.
Synthetic tests exercise UI actions, bounds, coalescing, clearing and reconnect.

Timed Do Not Disturb: hovering Do Not Disturb offers 15 minutes, 1 hour, 8 hours,
24 hours, 3 days or Forever. Serein writes and reads the deadline as
`status_expires_at_ms` (field 4, fixed64) of the same unofficial `settings-proto/1`
status settings (schema: discord-userdoccers/discord-protos). Label: unofficial,
live-unverified. The settings store only the deadline, not a previous status, so when
the time is up Serein sets the status back to Online itself, but only while it is
running; if it is closed, the deadline stays in the settings and the status is
reverted the next time Serein runs. Choosing any other status clears the deadline. Another
device that changes the status is adopted through the same settings read. Whether
Discord enforces or rewrites the deadline on its side has not been checked against a
live account. Synthetic tests cover the wire field (write, replace, drop, duplicate and
zero), the menu choice and the expiry.

### Inline attachment video (September 12, 2026)

macOS retries native format/decode failures once through the optional installed FFmpeg
helper, including failures after opening and sources requiring downscaling to the
1080p preview bound. Playback resumes from its last displayed position. Native AAC
also accepts media timescales distinct from the PCM sample rate. This does not imply
support for every MOV/MP4 codec or live-service verification.

MOV/MP4 attachments, plus WebM/Matroska where the platform provides codecs, play
inside the message with Discord-style overlay controls: a
centered play button on the picture, and a translucent bar over its lower edge with seek,
elapsed/total time, volume and fullscreen that hides while playing until the pointer or keyboard
focus returns. Fullscreen reuses the active player and texture; Escape or its exit button restores
the previous window mode. File actions (save, copy and open original) use the video's right-click
menu. The seek range remains the full duration while a requested position buffers.
Every platform decodes through the same credential-free, validated Discord CDN
range reader; no attachment is opened as an OS URL and no webview is involved.
The reader retains up to eight 256 KiB ranges to avoid refetching data when the decoder
switches between audio and video. Linux polls both bounded output queues without waiting
on one track while the other needs draining. Clock-only UI updates run at 10 Hz; decoded
frames and playback-state changes request immediate repaint.

* Windows: Media Foundation. MPEG-4/MOV and EBML-based WebM/Matroska containers are admitted;
  installed Windows codec availability still controls their video/audio coverage (including HEVC).
  GPU frames use their actual row layout, and track rotation is applied once; an unavailable
  native rotation control falls back to the software reader.
* macOS: a bounded Rust MPEG-4 demuxer feeds VideoToolbox (H.264 and HEVC, including
  B-frame reordering) and Symphonia's pure-Rust AAC-LC decoder. HE-AAC, MP3-in-MP4,
  fragmented files, external data references and encrypted tracks are rejected.
* Linux: GStreamer `decodebin` pulls bounded byte ranges from that reader through
  `appsrc`; the installed plugins (base, good and libav are recommended by the package)
  decide which codecs play. Output is 48 kHz stereo PCM and NV12/I420 pictures (caps
  colorimetry) with orientation tags applied.

VideoToolbox (attachments and live) and GStreamer hand over their native 4:2:0 planes;
the renderer converts them to RGB on the GPU with the tagged BT.601/BT.709/BT.2020/SMPTE 240M
matrix and range (BT.2020 gets its matrix only, no HDR tone mapping)
(untagged HD is treated as BT.709, SD as BT.601, matching VideoToolbox's own conversion).
Windows attachments still use the RGB32 reader; Windows live pictures stay NV12.

Unsupported containers/codecs show an error inside the player with the existing
download/open actions in the context menu. Limits are 1 GiB encoded, two hours, 1920 pixels per side and
1920x1080 total pixels, and mono/stereo audio up to 96 kHz. Rotated portrait video uses
the same pixel budget.
Only an explicit attachment Play starts decoding; leaving its visible message (unless
fullscreen) or channel, hiding the app, logout, replacement or cancellation stops that player. Embeds with web
video pages continue using their external link action. No live Discord media was tested.

The native MPEG-4 source does not support external tracks; it receives an unnamed byte
stream without a base URL and Media Foundation starts with socket support disabled.
See [Microsoft MPEG-4 source documentation](https://learn.microsoft.com/en-us/windows/win32/medfound/mpeg-4-file-source).

### Home rail request badge (September 15, 2026)

The Direct Messages tile on the server rail shows a bottom-right count. The count is
incoming friend requests that are not `is_spam_request`, plus pending non-spam
message-request DMs from people who are not friends and not blocked.
Official Message Requests are DMs from people who are not friends
([Discord Support](https://support.discord.com/hc/en-us/articles/7924992471191-Message-Requests)).
A loaded request channel still counts when that person also has a pending friend
request. A message-request id with no loaded channel or with no other recipient
is not counted. Outgoing friend requests do not increment the friend addend.
Spam-flagged incoming friend requests stay on the Pending list and do not
increment the badge. Spam-folder DMs do not increment it and do not appear on
the unread rail or the Direct Messages sidebar. The unofficial relationship field
`is_spam_request` comes from the
[docs.discord.food relationship object](https://docs.discord.food/resources/relationships#relationship-object).
The unofficial channel fields `is_message_request` and `is_spam`, plus channel
flag `IS_SPAM` (`1 << 5`), come from the
[docs.discord.food channel object](https://docs.discord.food/resources/channel#channel-object).
READY, CHANNEL_CREATE, and CHANNEL_UPDATE fill the channel inbox sets.
RELATIONSHIP_ADD, RELATIONSHIP_UPDATE, and RELATIONSHIP_REMOVE update the
incoming friend-request spam set.

### Message Requests page (December 22, 2026)

Home lists Friends and Message Requests above the conversations. The page has a Requests and a
Spam tab filled from the sets above, so opening it lists nothing new from the service. It then
reads the opening messages with
`GET /users/@me/message-requests/supplemental-data`, at most 25 channels per read, 100 previews
and 512 KiB in RAM per session. A failed read waits a minute. Mutual servers come from the normal
profile read, one visible person at a time under the shared profile preload limits. Nothing is
marked read. Accept sends `PUT /channels/{id}/recipients/@me` with `consent_status: 2` and Ignore
sends `DELETE /channels/{id}/recipients/@me`, for both tabs, and only after a click.

All three routes are unofficial and come from
[docs.discord.food message requests](https://docs.discord.food/resources/channel#get-supplemental-message-request-data).
Repeating `channel_ids` for each channel is an assumption. Only synthetic tests cover these
requests; no live account was used.

Unread private conversations on the rail sort by latest known activity, newest first.
An active DM call stays visible and pinned at the top. The rail keeps at most 15 rows
after that sort.

### Friend requests (September 12, 2026)

Friends now includes Add Friend and Pending, with searchable incoming/outgoing lists,
accept/decline/cancel controls, and explicit empty, disconnected and failure states.
Sending accepts modern unique usernames; personalized greeting notes are not supported.
The relationship adapter uses unofficial normal-user routes: POST
`/users/@me/relationships` with username and null discriminator, PUT
`/users/@me/relationships/{id}` with an empty object to accept, and DELETE to decline
or cancel. These shapes and incoming/outgoing types 3/4 are corroborated by the
[discord.py-self HTTP implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py)
and [relationship enum](https://github.com/dolfies/discord.py-self/blob/master/discord/enums.py),
not official support or proof of live interoperability.

READY and relationship dispatches retain at most 4,000 pending profiles / 2 MiB,
separate from confirmed friends. Missing profile metadata remains explicitly unknown.
Writes reuse the existing single pending user-action slot and session generation;
newer Gateway state wins over late HTTP results. The only automatic write retry is for accepting
an incoming friend request: after `Failure::Protocol` or `Failure::Forbidden`, its relationship
`PUT` retries once with `confirm_stranger_request: true`. Other account writes keep a single attempt.
Username-based sends wait for Gateway identity data rather than inventing an outgoing row.
Synthetic reducer, protocol and local HTTP tests cover this path; live requests,
service challenges and recipient privacy restrictions remain unverified.

Profile cards also expose confirmed friendship, incoming requests and outgoing requests.
Adding from a card uses its user ID with PUT `/users/@me/relationships/{id}` and an empty object;
removing a confirmed friend uses DELETE only after a named confirmation dialog.
Acknowledged ID requests retain a bounded outgoing row with unknown profile metadata until
Gateway data arrives. Failed writes preserve friendship; newer Gateway updates win over
late acknowledgements. Cancellation and account changes discard pending UI confirmations.
These paths have offline UI/reducer/HTTP coverage, not live-account verification.

### Accepting a stranger's request — October 26, 2026

The owner reported that accepting an incoming request failed with the generic
"Unsupported service response" while the official clients accepted it. Discord can require one
extra confirmation for a request it attributes to a stranger: the public
[discord.py-self relationship implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/relationship.py)
documents that "friend requests from users Discord ascertains to be strangers require additional
confirmation to accept" and resends the same `PUT` with `confirm_stranger_request: true` after
its warning; without it the acceptance is rejected.

Serein sends the plain `PUT .../{id}` with an empty object first, as before, and only after that
request is rejected (a protocol-level or forbidden answer) resends it once with
`confirm_stranger_request: true` and reports that second outcome. A relationship `PUT` assigns
state rather than sending content, and the account owner already chose Accept, so the retry
carries that same deliberate choice; removes, blocks, notes, nicknames and every other account
write keep their single attempt. Serein has no warning dialog of its own yet, so the official
client's stranger prompt has no local equivalent. Synthetic local-HTTP tests cover the first
rejection, the confirmation body and the second outcome; normal-user acceptance remains
live-unverified beyond the owner's report.

### Blocked and ignored users (September 21, 2026)

Friends includes a searchable Blocked & Ignored tab populated from READY relationship
profiles and subsequent relationship add/update/remove events. Relationship type 2 is
shown as Blocked; the separate unofficial `user_ignored` relationship flag is shown as
Ignored, following the public
[relationship object documentation](https://docs.discord.food/resources/relationships#relationship-object).
Profiles are session-only and bounded separately from friends. Existing block/unblock
actions remain available; changing Discord's distinct ignored state is not included.
Synthetic protocol, reducer and UI tests cover loading and updates. Normal-user payload
availability, cross-device changes and service behavior remain live-unverified.

### Additional system message display (September 12, 2026)

The timeline now describes friend-request acceptance (67), Stage speaking requests (30),
HD-stream upgrades (55), reported-message deletion (58), timeout/kick/ban results
(59–61), resolved reports (62), and voice hangouts (65). These use the existing compact
system rows: small event-specific icons, muted sentences, strong clickable names and
inline timestamps. Copy/reply summaries share the same model descriptions. Unknown
types and unsupported rich content retain their explicit external-open fallback.

Type names and field meanings were checked against the
[Discord Userdoccers protocol research](https://docs.discord.food/resources/message#message-types).
The newer normal-user types are unofficial, not official compatibility guarantees.
Only existing author/mention/content fields are used; missing moderation targets say
"a member". No duration, moderator reason, subscription entitlement or call outcome
is invented. This adds display support, not moderation, stream upgrades or automatic
call joining. Synthetic model/parser/UI tests cover the descriptions and fallback;
live rendering and native visual comparison remain unverified.


### Server role administration (September 12, 2026)

Server Settings now includes Roles for accounts with Manage Roles. The role list,
@everyone permissions, create/edit/delete, hierarchy reordering, display options,
and member assignment use the existing single server-administration request lane.
Roles at or above the actor's highest role remain read-only; managed roles can be edited
and moved but not deleted or handed out. Owners retain their hierarchy exemption. Unknown permission bits are preserved,
and only changed permission bits are merged into a fresh role before a write.

The role and image shapes follow Discord's [role documentation](https://docs.discord.com/developers/topics/permissions#role-object)
and [image formatting reference](https://docs.discord.com/developers/reference#image-formatting).
Role icons require ROLE_ICONS; enhanced colors require ENHANCED_ROLE_COLORS.
There is no boost purchase flow or invented role-link support. Static icon uploads
reuse the bounded native image worker. Member counts remain unknown when the count
route is unavailable. Member search retains the existing unofficial normal-user
members-search path and additionally requires Manage Server. No directory scraping
fallback is used. These normal-account transport paths remain live-unverified.

Writes reconcile from a fresh catalog. An ambiguous response requires an explicit
reload before another write; creates and deletes are never automatically retried.
Synthetic fixtures and tests do not demonstrate live Discord interoperability.

Dragging a role sends one [Modify Guild Role Positions](https://docs.discord.com/developers/resources/guild#modify-guild-role-positions)
request (documented) with only the roles whose position changes, computed from a freshly read
catalog; roles above the actor's highest role are never included. The Members page sits above the
channels for people with Manage Server in Community servers and in servers that list it
(`ENABLED_MODERATION_EXPERIENCE_FOR_NON_COMMUNITY`, unofficial). It uses the unofficial members-search route
with filters for join and account age, join method, roles and signals; the filter names come from
community documentation and are unverified. Loaded members stay limited to one page of 100. Banning
several members uses the documented
[bulk ban](https://docs.discord.com/developers/resources/guild#bulk-guild-ban) route; changing roles
of, or kicking, several members sends one request at a time and stops at the first failure.

### Server invite administration (September 12, 2026)

The Invites settings page requires Manage Server and loads the guild invite list
on demand. Uses, limits, inviter, timestamps, channel and assigned role IDs come
from returned metadata; missing values stay unknown. Creating an invite reuses the
existing channel invite flow. Revocation requires a code in the loaded guild list
and current Manage Server access. Pause/resume changes only INVITES_DISABLED in a
freshly fetched guild feature list, preserving unknown features. Both writes verify
their scoped response and reload; uncertain outcomes require explicit reload and
are never automatically retried.

The routes and permission requirements follow the official
[guild invite listing](https://docs.discord.com/developers/resources/guild#get-guild-invites),
[mutable guild features](https://docs.discord.com/developers/resources/guild#mutable-guild-features),
and [invite deletion/object documentation](https://docs.discord.com/developers/resources/invite#delete-invite).
The list route also accepts View Audit Log, but full invite metadata requires
Manage Server, which is the gate used here. There is no invite-event subscription,
scraping, invented pagination or automatic background refresh. Synthetic protocol,
reducer and local HTTP tests cover bounds, scope, permissions and write reconciliation;
normal-account compatibility and service-side concurrent edits remain live-unverified.


### Channel integrations (September 22, 2026)

Channel Settings > Integrations reuses the native webhook and followed-channel
pages with a channel-scoped snapshot. Manage Webhooks plus View Channel on that
channel permits entry without Manage Channels or server-wide Manage Webhooks.
The [documented channel webhook endpoint](https://docs.discord.com/developers/resources/webhook#get-channel-webhooks)
loads only that channel's metadata; create defaults to that channel, and rename,
move to another permitted channel, and confirmed delete reuse the existing worker.
Moving a webhook refreshes the original channel and removes it from that list.
Guild-wide app integrations remain under Server Settings. Scope and permissions
are rechecked for responses and writes; existing item/byte limits still apply.
The shared editor supports explicit Copy Webhook URL for incoming webhooks; avatar uploads remain unsupported.
Synthetic checks do not establish live normal-account interoperability.

### Server integrations (September 12, 2026)

Server Settings > Integrations loads the guild integration list on demand with
Manage Server, and independently loads webhooks/followed channels with Manage
Webhooks. Cards open native integration details and webhook management. Incoming
webhooks can be created or renamed/moved to an accessible text, announcement,
forum or media channel; known webhooks and followed-channel subscriptions can be
deleted after confirmation. Removing an integration also removes its associated
webhooks and bot membership according to the service contract; the UI states that
consequence before confirmation. Current guild/channel permissions and request
and session generations are checked again before accepting results.

The adapter uses the documented [guild integration list and delete routes](https://docs.discord.com/developers/resources/guild#get-guild-integrations)
and [authenticated webhook management routes](https://docs.discord.com/developers/resources/webhook).
These developer API contracts are protocol evidence, not approval or proof of
normal-user session interoperability. Normal-user live validation has not been
performed. Forbidden, unsupported, oversized and uncertain-write responses are
reported without automatic mutation retries. An uncertain outcome requires an
explicit reload before another write.

Integration reads retain at most 50 integrations and 1,000 webhooks within a
combined 1 MiB metadata budget; HTTP responses are capped at 2 MiB. The service's
50-integration endpoint limit is not presented as a complete count for larger
guilds. Missing metadata stays absent; last synchronization is not represented as
an installation date. List decoding discards webhook execution tokens and URLs.
Copy Webhook URL performs an authenticated read, capped at 64 KiB, validates the
webhook identity and current channel permission, and hands a zeroizing URL to the
clipboard once. Tokens are bounded to 256 URL-safe bytes; neither tokens nor URLs
are logged or persisted. OAuth command
permission editing, avatar uploads, and creator
subscription settings are not part of this slice.

### Server audit log (September 12, 2026)

Server Settings > Audit Log is available with View Audit Log permission; Manage
Server alone does not grant access. The read-only view fetches the documented
[guild audit log endpoint](https://docs.discord.com/developers/resources/audit-log#get-guild-audit-log)
on demand, with user/action filters and explicit backward pagination. Entry cards
show the available actor, action, timestamp, reason and before/after changes.
Unknown action codes and missing actors remain visible without invented metadata.
Change values preserve absent versus null; no audit mutation or background polling
is added. Permissions, guild/session scope and request sequence are rechecked
before accepting a response. Closing settings or losing access releases history.

Requests use 50-entry pages; retained history stops at 500 entries or 2 MiB and
offers reload/filtering instead of unbounded collection. The user selector lists
actors in loaded results, not a separately scraped member directory. The service
documents a 45-day retention window; this client does not archive audit history.
Developer documentation describes the protocol, not approval or evidence of
normal-user session interoperability. Parser, reducer and local HTTP tests are
synthetic; live normal-account behavior remains unverified.


## Messaging permissions

Messaging Permissions exposes spam filtering, all-server/per-server DM and message
request preferences, friend request sources and personalized messages, and connected
game messaging preferences. Content Filters is not included. Reads and version-guarded
writes use the unofficial `/users/@me/settings-proto/1` route and preserve untouched
fields in the changed subtree. The UI updates after the service confirms the values;
these are account preferences, not a new local spam classifier or game integration.
Field mappings follow the community-maintained
[PreloadedUserSettings schema](https://github.com/discord-userdoccers/discord-protos/blob/master/discord_protos/discord_users/v1/PreloadedUserSettings.proto).
Live normal-user interoperability remains unverified. Offline demo changes stay in RAM.

## User notification preferences

Notification settings are device-local only: desktop alerts, message and ring
sounds, and the unread badge. Per-channel and per-server mute preferences
still come from the account through the existing Gateway user settings events.
The taskbar, Dock and Linux tray badge exclude muted DMs and group DMs, guilds,
categories, channels, and threads using the existing mute expiry rules. Muting preserves
the in-app unread counts; unmuting includes them again. Windows and macOS cap the
icon count at 99+; Linux shows the count in the tray menu, capped at 100, and
displays a dot on supported tray panels. These indicators are
separate from the in-app mention badges.
The user guild settings decoder accepts string and integer `guild_id` values,
including in legacy and versioned READY snapshots. Missing, null, and zero IDs
identify private-channel settings; [legacy zero IDs have been observed in READY](https://github.com/bwmarrin/discordgo/issues/624#issuecomment-456934135).
These entries must not discard the account's saved mutes. Numeric IDs stay exact
64-bit integers; invalid IDs remain rejected. This compatibility case is covered by the offline
`cargo run --locked -p discord-protocol --example notification_settings` check;
live normal-account restart behavior remains unverified.
The client no longer reads or writes Discord's account notification overview
(`/users/@me/settings-proto/1` notification subtree) or email categories
(`/users/@me/email-settings`), and it ignores `NOTIFICATION_CENTER_ITEM_CREATE`;
stream, scheduled-event, reaction, friend-online and profile-update alerts are not
raised. Only received messages and incoming calls produce notifications.

## Thread participants — September 15, 2026

Opening a thread's People pane subscribes to that thread through the existing
unofficial user Gateway subscription (`thread_member_lists`) and receives
`THREAD_MEMBER_LIST_UPDATE`. The previous REST List Thread Members route is
[restricted to bot accounts](https://docs.discord.food/resources/channel#list-thread-members),
which caused normal-account participant requests to fail. The user-client packet
and event shapes follow the upstream
[subscription implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py)
and [thread snapshot handler](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py).

The pane retains the first 100 participants and their supplied presence within
128 KiB; payloads are capped at 512 KiB. It uses one existing member subscription,
clears it on pane close or navigation, and ignores other guild/thread snapshots.
Reload resubscribes; a missing response uses the existing 15-second timeout.
No bulk guild subscription, background pagination or thread join is performed.
The offline debug check exercises the packet, decoder and state admission.
Live acceptance remains unofficial and unverified.

## Rich Presence transports, artwork and game detection — September 16, 2026

Game Activity now covers what an out-of-client Rich Presence bridge is expected to do,
following the feature set of [arRPC](https://github.com/OpenAsar/arrpc) and
[rsRPC](https://github.com/SpikeHD/rsRPC) without reusing their code.

**WebSocket transport.** Alongside the existing IPC endpoint, sharing binds the first free
port in Discord's RPC range 6463–6472 on loopback only. The upgrade request must carry
`v=1` and a numeric `client_id`, and either no `Origin` or one of Discord's own web origins;
anything else is refused without a reported error, because browsers and port scanners reach
these ports routinely. Accepted sockets receive the same READY dispatch and speak the same
JSON commands as IPC, without opcode framing. Messages and frames are capped at 16 KiB.

**Artwork.** `large_image`/`small_image` now accept three forms: a registered asset key or ID,
an already-proxied `mp:` key passed through after the presence path checks, and an absolute
HTTPS URL. A URL is never fetched or forwarded raw; it is exchanged for a media-proxy path
through `/applications/{id}/external-assets`, the same unofficial route Discord's client uses,
and cached per connection so repeated identical updates cost nothing. Registered assets are
refetched at most once a minute when a key misses, so artwork uploaded seconds after a game
connects still resolves. This addresses [#237](https://github.com/ViceVerse-cz/Serein/issues/237),
where a plugin published its cover art as a URL.

A small image is a corner badge. Both the outgoing path and received presences now fall back
to the application icon when no large image resolves, instead of promoting the badge into the
artwork — the second symptom reported in that issue.

**Detection.** Games that never speak RPC are matched by executable name against Discord's
public `/applications/detectable` list (about 24,000 applications, 10,451 of them detectable,
12.7 MB). The list is reduced on download to id, name and non-launcher executable names
(1.1 MB when it held only the detectable entries; the size with title-only entries is
unmeasured), cached for a day under the local data directory, and re-checked against the same
bounds when read back. Entries without executables are kept as titles only: a manually added
game whose name exactly matches one application, or whose process matches a detectable entry,
publishes that application so both clients show its artwork. A title shared by several
applications resolves to none. Discord itself detects some of these games by unknown means
(unverified); Serein still cannot detect them from a process alone. Matching compares path suffixes longest-first, plus `.app` bundle
components for macOS entries; an executable-name index keeps a full sweep at roughly 6 ms for
900 processes instead of ~920 ms for a linear scan. Processes are enumerated read-only through
`/proc` on Linux, `ps` on macOS and native WTS enumeration plus a limited-query
`QueryFullProcessImageNameW` image-path read on Windows, excluding the services session
(session 0) (a bare image name such as `gh.exe` otherwise matches an unrelated game): image names
and, where this user may query them, full paths; never arguments, environment, memory or open
files. Detection is polled every ten
seconds while sharing is on, keeps a running match stable rather than flapping between two
matches, and yields to a connected non-listening RPC client.

**Invites.** `INVITE_BROWSER` prefills the existing Join a Server dialog and is acknowledged.
It never joins: the user still confirms the lookup and the join. `GUILD_TEMPLATE_BROWSER`,
`DEEP_LINK`, `AUTHORIZE` and join/spectate remain unsupported and answer with correlated errors.

Offline tests cover the IPC and WebSocket transports end to end, origin and handshake refusal,
URL proxying, late artwork uploads, proxy-path traversal attempts, badge fallback, detection
precedence and cache round-tripping. The detectable list, its endpoint and the external-assets
route were checked against live responses; game-to-Gateway publication remains unverified.

### Visible chat author roles

Guild history already carries `member.roles` on each message when Discord sends
it. Those IDs are the first-paint color source and are stored with the account
history window. A separate bounded Gateway opcode 8 `user_ids` lookup, sharing
the mention search transport and its one-second send interval, refreshes
membership when history omits it or a live row changes. Up to 100 visible
authors are requested at once. Empty live rows do not wipe a message snapshot.
Failed lookups keep the snapshot or the normal fallback color. Profile cards
already request guild membership through the profile endpoint. Normal-account
Gateway behavior remains unofficial and live compatibility is unverified by the
synthetic check.

Forum cards now load a bounded recent-message page for visible active posts through
[Get Channel Messages](https://discord.com/developers/docs/resources/message#get-channel-messages).
Up to four visible cards load concurrently under the existing REST permit bound.
They show the latest plain preview with the author's known guild role color and count IDs newer than the service read cursor;
`50+ New` indicates that the cursor precedes the retained 50-message window. Failed
or unavailable summaries remain explicitly unavailable until refresh or new activity;
successful summaries are reused when returning to a forum during the same session.
The displayed guild also fetches unopened forums serially through the existing
bounded active-post loader (up to 200 posts per forum). An open forum takes priority.
A guild revisit or changed parent last-post ID refreshes the sidebar; failed pages
do not retry every frame. Counts cover loaded active posts, not a complete directory.
Forum-level READY and acknowledgement cursors are preserved: only posts newer than
the parent cursor with unread starters contribute to `New`; replies remain independently unread.
Startup preserves cursors for threads loaded after READY. These changes have synthetic
offline coverage; normal-account behavior remains unofficial and live-unverified.

### Spotify profile activity — September 22, 2026

Spotify cards use supplied album artwork, song title and artist, with a large Spotify
logo when artwork is absent. Valid start/end timestamps drive a clamped, read-only
elapsed/total progress bar. Opt-in playback control and Listen Along are described below.
The unofficial `spotify:` image mapping follows
[discord.py](https://github.com/Rapptz/discord.py/blob/master/discord/activity.py):
only a 40-character hexadecimal image ID can resolve to `https://i.scdn.co/image/{id}`.
Artwork uses the existing credential-free, redirect-free bounded image worker and
account-isolated image cache, with the existing 1024px decode limit for media previews.
Normal-account behavior and live artwork delivery remain unverified.

Serein also polls the linked Spotify account at most every 15 seconds while visible (sooner
at track end, with a one-second minimum interval), independently
of local game detection. It reads the connection's `show_activity` preference, obtains a
session-only bearer through Discord's unofficial connection access-token endpoint, and reads
Spotify's [`GET /v1/me/player`](https://developer.spotify.com/documentation/web-api/reference/get-information-about-the-users-current-playback).
The token route and outgoing activity fields follow
[discord.py-self](https://github.com/dolfies/discord.py-self/blob/master/discord/connections.py).
The linked token must grant `user-read-playback-state`; that scope and end-to-end publication
remain live-unverified. No local Spotify IPC or extra Spotify login is used.
Paused, private, local-file, ad, episode, unavailable or failed playback clears the activity;
Invisible stops polling and clears publication. Spotify shares the existing rate-limited Gateway
sender alongside games/custom status. The local profile previews Spotify when no game is active.
Unlinking or disabling Spotify activity is detected on the next poll; service cooldowns apply.
Track-end polls retain the previous activity while awaiting the next response, with a
10–30 second request timeout instead of cancelling immediately at the old track deadline.
With the device-local opt-in in Settings → Activity, Spotify cards also act. A friend's
Spotify card offers Listen Along: Serein retains only the 22-character track ID and
timestamps from their presence activity, starts the same track at the same offset on the
signed-in account's Spotify device, and follows announced track changes while listening
along (pausing when the friend stops). The signed-in account's own card gains play,
pause, next and previous controls driven by the same session bearer. Unofficial:
Discord's connection access-token endpoint has no documented playback scope, so control
needs Spotify's documented `user-modify-playback-state` on an unofficial token; scope
support, Premium enforcement and device routing remain live-unverified. Control uses
Spotify's documented player endpoints — `PUT /v1/me/player/play` (track URI plus
`position_ms`, or an empty body to resume), `PUT /v1/me/player/pause`,
`POST /v1/me/player/next` and `POST /v1/me/player/previous` — on the fixed
`https://api.spotify.com` origin. A request is issued only from an explicit click or an
announced track change, at most one playback command is in flight in the worker, and
401/403/404/429 answers map to fixed notices (expired access, Premium or permission
required, no active device, rate limited) honoring Retry-After. The opt-in is off by
default and gates only following and control: presence polling and publication run
whenever the user is visible, with or without it. Disabling it (or going Invisible)
ends any follow, pausing the device only while it still plays the followed track.
A failed follow play retries with backoff at most twice before giving up, a bare
429 without Retry-After falls back to a default cooldown, and the card disables
its buttons while a request is in flight.
The offline debug command is `cargo run --locked -p serein --features demo -- --demo --demo-check-spotify`.

### Outgoing message forwarding

The message toolbar and context menu open a native searchable destination picker for up to
five already-loaded, writable conversations. Five is a local bound: the web client's forward
dialog is loaded on demand and was not in the bundle chunks fetched on 2026-11-11, so its own
destination limit is unverified. Forward creation uses the documented
[`message_reference` type 1](https://github.com/discord/discord-api-docs/blob/main/developers/resources/message.mdx),
including the source channel/message and guild when known. The service captures the snapshot;
Serein does not download and re-upload source attachments. Basic supported message types are
eligible; ephemeral, poll and unsupported payloads are excluded. Forwarded context-menu command
snapshots (type 23) use the existing bounded renderer too.

An optional note is an independent ordinary message queued after each forward, so either write
can fail independently. The picker reports per-destination sending, sent, failed and ambiguous
outcomes. Writes are never automatically retried; existing composer drafts are preserved.
Destinations are limited to loaded text conversations, not a server-wide discovery search.
The local synthetic debug check does not establish live normal-account compatibility.

### Member list recovery — September 22, 2026

The bounded Gateway mirror accepts omitted member counts/group summaries on incremental
updates and presence both inside and beside a member, matching the shapes used by
[SakuraCord's member decoder](https://github.com/SakuraCordApp/SakuraCord/blob/f9953d6086d4090dd1d63c0ecef2b0107ba199ad/Packages/DiscordProtocol/Sources/DiscordProtocol/GuildMemberListUpdateDTO.swift).
Member-only UPDATE preserves omitted presence for the same user; explicit null/offline
still clears it. List length includes supplied group headers and visible group counts.
Up to 512 role groups plus online/offline fit the existing role-catalog limit.

Malformed operations leave the last valid snapshot intact. Invalidation keeps cached rows
while awaiting a SYNC; other incremental updates cannot cancel that recovery. A stalled
subscription resets its channel ranges at the existing 15-second interval before requesting
them again. An empty reply only completes loading when the service explicitly reports zero
members. Guild presence remains visible during range loading and transient reconnects;
unavailable/access-revoked state still hides it. All caches remain session/request scoped.

Offline examples `discord-gateway --example member_lists` and `ui --example member_flicker`
exercise decoding, partial presence, failed-update rollback, recovery state and retained
activity rendering. No live server verification or performance measurement was performed
in this fast pass; external client source is wire evidence, not proof of compatibility.

### Member list resilience — September 23, 2026

A stuck "Loading people…" pane traced to all-or-nothing handling: one member row, presence or
activity this client could not represent (for example a non-integer activity timestamp) failed
the whole `GUILD_MEMBER_LIST_UPDATE`. Every 15-second resubscribe then received and rejected the
same SYNC, so the list for that server stayed empty until the member changed or the app restarted.

Rows now fail individually. An unrepresentable activity is dropped while status stays; an
unreadable presence is treated as omitted; an unreadable row becomes a placeholder at its index
so later INSERT/DELETE/UPDATE positions stay aligned. An unreadable UPDATE keeps the previous
row, and unknown operation names are skipped. Only structurally impossible packets (inverted
ranges, missing indices) are still rejected, with the last valid snapshot retained. Up to 1,024
operations per packet are accepted, and a heavy page sheds activity details instead of failing
the 256 KiB budget. Thread participants use the same presence handling.

The member-list ID is computed from cached permissions using the unofficial algorithm
documented by discord.py-self (`_is_everyone_member_list` and `member_list_id`). If the service
replies for the open channel's viewport with a different ID before the first SYNC, and the ID
is not a list this connection recently left, the mirror follows the service's ID for that
subscription. Stalled-subscription resets back off from 15 to 30, 60, then 120 seconds.

Opcode 37 subscriptions explicitly disable `member_updates`, matching the complete bulk
subscription shape used by discord.py-self. This avoids relying on an omitted field when opening
large guilds that were not implicitly subscribed at login. Live large-guild acceptance remains
unverified.

SakuraCord's member decoder uses the same wire shapes (optional counts and groups, presence
beside or inside a member). Offline unit tests cover each case. This was not verified against
a live server; the original failing payload was not captured.

## Per-server notification preferences — September 29, 2026

The server dropdown and server-icon context menu expose Notification Settings to
ordinary members. All messages, Only mentions, Nothing, Use server default, mute,
and everyone/role suppression use the existing account-scoped
[`PATCH /users/@me/guilds/{guild_id}/settings`](https://docs.discord.food/resources/guild#modify-user-guild-settings)
route. Save sends only selected fields, requires confirmation of those fields,
and leaves channel overrides intact. A Gateway row matching the saved fields can
confirm a pending write; unrelated settings events cannot mask a successful REST
completion. Later Gateway events still update the displayed settings. Failed writes
are not automatically retried.

Guild defaults (documented [levels 0 and 1](https://docs.discord.com/developers/resources/guild#default-message-notification-level))
are retained from flat/nested READY metadata and guild updates. User level 3
inherits that default; category and channel overrides still take precedence.
A complete valid settings snapshot permits defaults for omitted guild entries,
matching the [primary unofficial client implementation](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/settings.py#L1986).
Missing or invalid snapshots, unknown DND, and explicit unknown values remain
conservative. Expired guild mute timers no longer suppress alerts indefinitely.
The new mute switch sets an untimed mute; it does not add a duration picker.

The guild stream-preview part of issue #458 was already delivered in
[PR #457](https://github.com/ViceVerse-cz/Serein/pull/457): hover a LIVE participant
for a still preview and an explicit Watch Stream action. This change adds no
stream transport or automatic call joining. Notification writes and previews
remain unofficial normal-account behavior, verified with synthetic fixtures
only; neither is proof of live Discord interoperability.

## Search navigation — September 29, 2026

Ctrl+F (Command+F on macOS) opens and focuses search for the current conversation.
In a server channel, the shortcut prefills a readable `in:` filter for the current
channel and leaves the caret ready for search text. DMs retain their implicit
conversation scope. Repeated use preserves the query and current result page. The shortcut can be remapped
in Keybinds. It does not
interrupt settings, modal dialogs, or active IME composition.

Previous/next controls and a page-number field replace the older/newest-only pager.
Pages contain at most 25 hits; offsets stop at 9,975 (400 pages / 10,000 results),
following the [primary unofficial search reference](https://docs.discord.food/resources/message#search-guild-messages).
Larger searches need narrower filters. Service totals may change while browsing,
and partial indexing still reports missing results. Failed/indexing pages require
an explicit retry; there is no background pagination or automatic polling.

Jumping to a text-search result keeps the query, result page and scroll position
open while the existing bounded history request revalidates the target message.
Channel navigation, session/access invalidation and relevant message mutations
still discard stale results. Pins keep their separate timestamp pagination and
popout dismissal behavior. Verification is synthetic; normal-account offset
acceptance and live result ordering remain unverified.


## Own profile mutual sections - September 29, 2026

Own-profile popouts now request `with_mutual_guilds=false` and
`with_mutual_friends=false`, matching the existing profile editor and hidden self
mutual sections. The decoder accepts null unrequested mutual lists without marking
the profile incomplete. Requested mutual lists, missing profile metadata, unavailable
badges/connections, truncated lists and byte limits retain their existing warnings.
Malformed lists still fail decoding. This addresses a possible false warning;
the reported account response and live Discord behavior remain unverified.


## Attachment original URL admission - September 30, 2026

The shared video/audio/download URL validator now normalizes attachment links on
`media.discordapp.net` to `cdn.discordapp.com`, retaining the original path and
signed `ex`, `is`, and `hm` query, plus the observed storage selectors described
below. It still rejects transformed media queries,
foreign hosts, credentials, non-HTTPS URLs, fragments, mismatched attachment IDs,
encoded path separators and oversized metadata/files. Playback fetches the original
through the same bounded range reader; no decoder, cache or queue is changed.

The issue #485 error occurs before networking or native decoding when attachment
URL/metadata admission fails. A media-host URL was one reproducible rejected form;
the reporter's exact URL and native Linux/Windows playback remain unverified.

### Message-scoped attachment paths (October 2, 2026)

Audio, video and explicit downloads also accept
`/attachments/{channel_id}/{message_id}/{attachment_id}/{filename}`, alongside the
legacy path without a message ID. The additional form is described by the
[maintained unofficial CDN reference](https://github.com/discord-userdoccers/discord-userdoccers/blob/2e13ae4fb04253a9e9e8d345ec0be2e2950af2b3/pages/reference.mdx#L875).
Previously, it failed admission before audio decoding with “Audio attachment unavailable”.
Both source IDs must be valid nonzero Discord IDs; the attachment ID must still match
the received attachment. Source channel/message IDs can differ from a forwarded
message's outer identity. Signed paths and queries remain intact, and the existing
origin, metadata, file-size and transformation guards remain enforced. Synthetic
checks cover both forms and both hosts; the reported live message remains unverified.

### Storage backend selectors (October 7, 2026)

The shared original-attachment validator also retains `backend=b2` and
`backend=b3`, the storage selectors reported in issue #556. These are observed,
unofficial CDN behavior. Previously these URLs failed before networking, blocking
video/audio playback and explicit saves. Both admitted hosts and attachment path
forms keep the complete signed query; unknown/empty backend values, rendition
parameters, invalid origins/IDs and oversized metadata/files remain rejected.
Offline regression tests cover admission only. Actual decoding and the issue's
separate high-CPU playback report remain unverified and are not fixed here.

## Network routing

The former API Proxy extension capability has been removed; installed copies can no
longer route traffic. Proxy and DPI-bypass routing are a native device-local setting
under Settings > Network; proxy credentials stay in the OS credential store under the
existing `<account>.api-proxy` entry. Live proxy interoperability remains unverified.

## Native polls (September 30, 2026)

Poll messages now retain bounded questions, up to ten answers, optional emoji, expiry,
single/multiple choice and supplied results. Native cards use Serein surfaces and accent
colors with Discord-style answer rows, selection checkmarks, result fills and a vote footer.
The composer `+` menu's Create a poll option opens a creation dialog (300-character question, 55-character
answers, Unicode emoji and the usual 1h/4h/8h/1d/3d/1w durations). Readers can vote,
remove their vote, explicitly refresh results, and confirm ending their own poll.

Schemas and creation/end routes follow the [official poll reference](https://docs.discord.com/developers/resources/poll).
Normal-account voting uses the [unofficial first-hand message reference](https://docs.discord.food/resources/message#vote-on-poll):
PUT /channels/{channel}/polls/{message}/answers/@me with answer_ids; an empty array removes votes.
Writes are never automatically replayed. Voting reads back the exact message through history;
Gateway vote events update loaded results and invalidate inactive resident windows. Missing
results remain unknown or preserve matching earlier results; finalized tallies are authoritative.
While a poll is running, service counts may be approximate. Multiselect totals count selections.
Poll content is limited to 8 KiB retained and 128 KiB wire, and one action may be pending.

Typed poll data is currently session-only; the local history database keeps its existing presence
marker until ordinary history refresh. Forwarded/deleted/private-response polls are read-only.

When an unfamiliar layout has a valid question and answers, Serein displays those fields
read-only. Voting, ending, refreshing results and viewing voters require layout 1.
An invalid payload keeps the presence marker and opens via the existing fallback.
A custom-server-emoji creation picker is not included in this fast slice.
Extension snapshots retain their existing unsupported poll contract. No live Discord account was
used to verify normal-account interoperability. Use --demo --demo-polls for an offline preview
and --demo --demo-check-polls for the focused synthetic debug check.

Listing an answer's voters uses GET /channels/{channel}/polls/{message}/answers/{answer_id} with
limit=100 and after. The route is documented for applications in the
[official poll reference](https://docs.discord.com/developers/resources/poll#get-answer-voters);
normal-account use is unofficial, following the
[user API reference](https://docs.discord.food/resources/message#list-poll-answer-voters), and is
not verified live. The reply is an object with a `users` array. A list needs history access, pages
on request up to 1,000 accounts and 256 KiB, stays in session memory and does not update while open.

Compact message display is a device-local layout: ordinary message rows show
the time, then a clickable author, then the formatted body in its own column,
without the avatar gutter or header row. Existing reply and system widgets remain.
Pending rows use the same time, author and body columns;
message selection, mentions, spoilers, media and delivery actions remain in
the existing native widgets. The saved compact choice also reduces divider and
reply/system spacing. This changes local presentation only.

## Message sending during Gateway recovery — October 2, 2026

A temporary Gateway outage no longer disables an explicit REST message send from
an authenticated session with last known send permission. Discord still authorizes
the request; an offline network, changed permissions or expired session can reject
it. The existing bounded write queue, service cooldown, single-attempt policy and
failed/ambiguous delivery states remain in use. Attachment uploads still require
the Gateway to be connected. Nothing automatically replays uncertain writes.

Refresh during reconnection, the Reconnect now button and an explicit message send
wake the Gateway's current retry without waiting for its capped backoff. Recovery
preserves the session/sequence for RESUME, does not reopen login or restart a REST
write, and cannot extend the bounded initial-login attempt limit. On an already
READY/RESUMED socket a recovery request sends one immediate opcode 1 heartbeat
instead; the socket is kept when it is acknowledged and replaced by a RESUME when
no acknowledgement arrives within five seconds, so a network change does not wait
for two missed timer heartbeats. That Discord acknowledges an extra heartbeat sent
outside the timer, and how quickly a dead socket is noticed live, are unverified.
Reconnect now is available in the account card on every platform. Refresh also
reloads readable message history through REST during an outage; repeated Gateway
retry notifications preserve that request. A successful RESUME still revalidates
the active history; a REST-only reload during an outage completes as stale rather
than leaving Refresh disabled in Loading.

The offline debug command is
`cargo run --locked -p serein --features demo -- --demo --demo-check-resume-send`.
It exercises synthetic composer/Refresh/Reconnect input, disconnected sending,
terminal auth and access gates, uncertain-write preservation and coalesced recovery
waits without opening a network connection or audio device. Workspace tests also
use a local synthetic WebSocket to check late recovery requests and preserved
RESUME session/cursor state. macOS sleep/wake and live Discord RESUME/delivery
remain unverified in this Linux fast pass.

## Quiet messages (`@silent`)

Start a new message with `@silent` followed by whitespace to request a quiet send.
The marker and exactly one separating whitespace character are removed; remaining
indentation, line breaks and trailing whitespace are preserved. The documented
[`SUPPRESS_NOTIFICATIONS` message flag](https://docs.discord.com/developers/resources/message#message-object-message-flags)
(4096) is set. Discord describes this as suppressing push/desktop notifications while
retaining notification badges. Existing mention selection and reply-mention preferences
still apply. Ordinary text, replies, attachment captions, sticker captions and forum
starter messages share this behavior. An attachment or sticker can use `@silent` alone;
a text-only empty message is rejected. Embedded occurrences, `@silently`, escaped/code
text and edits remain literal. The prefix is case-sensitive.

Pending/recovery text retains the typed prefix until service confirmation so a failed
send can be reviewed and deliberately retried with the same intent. Writes are never
automatically replayed. The flag is documented in Discord's developer API; normal-account
interoperability remains unofficial and live-unverified. Loopback tests inspect the
actual outgoing JSON and do not contact Discord.

Quiet-message admission is shared by the composer, forum editor, core state and
transport. A marker-only text draft is rejected before it or its reply is consumed;
attachment/sticker-only messages may carry the marker. New-message editors have an
eight-scalar marker allowance while the effective outgoing text retains its full
2,000-scalar limit. The allowance is separately bounded; edits treat the marker
literally. Existing per-draft byte ceilings and the session input budget remain
in force. A quiet forwarding note affects only that separately sent note.

### Composer shortcuts and timestamp references (November 6, 2026)

New-message autocomplete offers `@silent` only at the beginning of the draft. The
composer shows a quiet-send indicator while that prefix is active, and received
messages show it when retained wire flags include `SUPPRESS_NOTIFICATIONS`, including
cached history. Notification targeting remains session-only. These indicators
describe intent/metadata; they do not establish notification delivery at a recipient.

`@time` is a local Serein composer shortcut, including in message edits. Selecting it
opens a bounded native dialog and does not send or modify the draft. Its date, time
and explicit UTC offset initially represent the current local clock. The offset is
editable, including for a different time zone or daylight saving period. Insert replaces
the selected shortcut with the documented
[`<t:UNIX_SECONDS[:STYLE]>` syntax](https://docs.discord.com/developers/reference#message-formatting),
using no style suffix by default or one of `t`, `T`, `d`, `D`, `f`, `F`, `s`, `S`, `R`.
The existing Markdown renderer resolves these references in message bodies and inline
previews; escaped/code references and malformed syntax remain literal. Numeric date
styles follow the selected locale’s date order. Relative formats
refresh through the existing coarse repaint tick in messages and picker previews.
Character and draft-byte budgets
apply to replacement, and a changed draft or target cannot receive a stale insertion.
Cancel/Escape leaves the original draft intact. No new service endpoint is used.

The wire syntax and suppression flag are documented; normal-account acceptance remains
unofficial and live-unverified. The `@time` shortcut is implemented locally without a
claim of exact official-client picker parity. Synthetic tests cover composer keyboard
routing, offset/calendar validation, stale insertion and budget rejection, plus body
and preview rendering. Native screenshots and an owner-authorized live test could not
be captured in this development session: computer use exposed no native applications.

## Spoilers on staged attachments

The composer and forum attachment trays offer a per-file spoiler toggle, following
[Discord's attachment guidance](https://support.discord.com/hc/en-us/articles/360022320632-Spoiler-Tags).
Discord's [documented attachment object](https://docs.discord.com/developers/resources/message#attachment-object)
sets `IS_SPOILER` from `is_spoiler: true` in message attachment metadata. Serein
uses that field after staging the bytes. Legacy `SPOILER_` names start marked.
Clearing that mark removes the prefix from the outgoing filename while preserving
the source file. Offline fixtures verify the request. Live delivery is unverified.

## Public Catbox attachment links (October 2, 2026)

Each staged message-composer file has a **Host file…** action. Selecting it shows
per-file consent before an anonymous upload to Catbox; nothing happens automatically
when Discord rejects a file. The original bytes are streamed without compression.
Successful links remain in the dialog for **Copy link** or **Add to draft**, followed
by the user's ordinary Send action. Adding preserves existing text and observes the
composer's character, item and aggregate byte limits. A link can only be added to
its original conversation. Navigation cancels an active upload; a completed link
remains copyable until the dialog closes. Session/account reset clears the dialog.

The independent credential-free client uses fixed
`POST https://catbox.moe/user/api.php` with multipart `reqtype=fileupload` and
`fileToUpload`, following [Catbox's API documentation](https://catbox.moe/tools.php).
It disables redirects, retries, cookies and proxy discovery, caps each streamed
chunk at 64 KiB, and accepts at most 4 KiB of response containing only a plain HTTPS
`files.catbox.moe` file URL. No Discord token or channel/account metadata is sent.
Sources reuse the existing regular-file, size/modified-time and open-descriptor
checks, including revalidation before completing the multipart body and after the
response. This cannot provide an immutable snapshot against a concurrent writer
restoring identical metadata.

The service [advertises 200 MB uploads](https://catbox.moe/); the
[FAQ](https://catbox.moe/faq.php) rejects EXE/SCR/CPL/JAR and DOC-family extensions,
and GIFs above 20 MB. Its current anonymous retention is two years of inactivity,
not permanent account-associated storage. Files and their original embedded metadata
are public to anyone with the link. No host account, userhash, automatic fallback,
remote deletion or Litterbox integration is included. Cancellation, failed responses,
logout and deleting a Discord message cannot remove already received hosted bytes.
A successful upload removes only that staged file; errors retain its local selection.
UI consent and transport use the same UI-neutral admission rules. Public-upload
failures are typed outcomes, translated in English and Czech without displaying
raw service responses.

[SakuraCord's external-host flow](https://github.com/SakuraCordApp/SakuraCord/blob/main/App/Sources/SakuraCord/Services/ExternalAttachmentUploader.swift)
was inspected for behavior; this implementation is original and follows the service's
own documentation. This addresses the owner's external-host alternative to issue #128,
whose original compression request is not implemented. Synthetic localhost tests and
`--features demo -- --demo --demo-chat --demo-attachment=file --demo-external-upload`
verify local behavior without any real hosted upload or Discord session. Live service
acceptance, link embedding and other-platform native interaction remain unverified.

### Arabic, Hebrew and mixed-direction message rendering

Message paragraphs choose line breaks in logical order, apply Unicode bidi rules
to each resulting line, and use the pinned native shaper's exact cluster ranges
for painting and partial selection. Arabic joining/marks, Hebrew, Latin words,
digits and inline objects share one bounded layout. Links, mentions, spoiler
reveal, emoji details and search highlights retain their explicit native actions;
unavailable custom artwork shows its bounded `:name:` label with original wire
selection/copy, and offscreen runs do not request the image;
copy, drafts, edits and stored service content keep logical text. No protocol
capability or service endpoint changes. Serein's epaint patch (`vendor/egui`) exposes only
opt-in direction and cluster metadata; ordinary native labels keep their default
layout/selection behavior. macOS Control-click keeps logical RTL selection, and
mapped context-menu Copy resolves current visible source before emitting text.
Selection-popup drawing runs outside plugin locks; its button release keeps the
menu open and its Copy action cannot reenter the rendering plugin.

The message composer lays out drafts with Arabic or Hebrew letters the same way:
logical line breaks, bidi order per row, right alignment for right-to-left
paragraphs, and its own caret, selection and pointer mapping, with arrow keys
following the paragraph direction. The draft and sent text stay in logical order.
Composition text from an input method uses the same layout; complete application
RTL mirroring and screen-reader parity are not covered. An oversized or
excessively narrow/multiline message run shows the localized preview-limit
notice within the limits documented in the storage policy. Native platform/font
coverage still depends on the installed font fallback; synthetic evidence is not
normal-account or every-platform validation.

## GIF favorites admission — October 6, 2026

The frecency decoder accepts the schema's absent optional version block (version
zero), default map values, and long URL metadata within the existing 4 KiB wire
entry budget. A long, undisplayable favorite no longer rejects the whole catalog;
it survives edits verbatim. Truncated, duplicate and over-budget catalogs still
fail closed, and writes still require version and read-back confirmation.
Unsupported-format and unconfirmed-save errors now retain their specific messages.
Issue #559 supplied no response payload, so its live failure remains unverified.

Message stars also cover uploaded GIF attachments, image galleries, video-only
GIF embeds and external GIFs with an admitted Discord media proxy. Shared HTTPS
links may come from any host; this does not authorize fetching arbitrary origins.
Previews still use the existing provider/Discord media admission and bounded
pipeline. The original share URL, including attachment signatures, is retained.
The offline debug check is `cargo run --locked -p serein --features demo --example gif_favorites`.

## Private profiles - October 15, 2026

Profile Privacy ([help article](https://support.discord.com/hc/en-us/articles/38859942749463-Profile-Privacy-Setting-on-Discord))
lets an account hide its bio, custom status, pronouns, badges, connections, widgets and
wishlists from viewers outside its chosen audience. The profile response carries a
top-level boolean `private`, which the official web client stores with the profile and
reads as "private to this viewer"; this field is unofficial, taken from the public client
bundle, and not documented. When it is true, the card shows a "Private Profile" strip and
the official notice in place of the withheld details, and omits Member Since and the note,
matching the official client. Roles, mutuals and the message field stay. The service
withholds the hidden data itself; Serein never infers privacy from missing fields. No live
private-profile response has been used as validation.

## Member list on a return visit — October 25, 2026

On large servers Discord remembers which member-list rows a client asked for, even after the
pane moves to another server. On a return visit Serein asked for the same rows again; Discord
saw no change and never re-sent the list, so it stayed on "Loading people…". Serein now first
asks for a different row window, then the real one, which Discord treats as new and answers.
Clearing the rows with an empty list is not an option: Discord disconnects with code 4002.

This behaviour is unofficial and inferred from owner traces; a loopback test models it, and
the owner confirmed the fix in a debug build.

## New message picker - October 27, 2026

The DM list header carries the official client's "New Message" action: a picker that lists
friends, searches them by display name or handle, and opens either one direct message or a
group. One chosen person reuses the existing DM path (`GET` selection when the conversation
is already loaded, otherwise `POST /users/@me/channels` with `recipient_id`). Two to nine
people send one `POST /users/@me/channels` with `recipients`; the service adds this
account as the owner, so ten people is the whole group.

The group request and its answer are bounded like the rest of the account writes: no retry,
one request at a time, and the response is admitted only when it is a group channel whose
recipients cover everyone that was asked for. The created channel is opened the same way a
newly opened DM is, and navigation made while the request was in flight wins over it.
Failures report the service label instead of leaving the picker open.

`POST /users/@me/channels` is a documented route, but sending `recipients` from a normal
account is an unofficial request shape, inferred from the official client and live-unverified:
loopback tests cover the request shape and response validation, and the owner's release-build
pass exercised the picker but not live group creation.

## Clip previews on video link cards — October 28, 2026

A link whose page answers with a clip arrives as a video embed that carries the clip and no poster
image; the reported kkinstagram.com reels are one example, and Discord draws the clip itself there.
Such a card now paints the clip in its own media area, using the clip's first frame when animation is
off, instead of showing the video hint on an otherwise empty card. Without a proxied clip, playback
still opens in the browser; with one, the card plays it inline (next section).

The clip's own host is normally not a source this client fetches. When the payload carries Discord's
media proxy beside the clip, that proxied URL is the one requested, and the still is decoded from the
clip instead of asking the image proxy for a webp of a video. Issue #820 supplied screenshots and the
offline embeds preview, not a live payload, so that link's exact wire shape stays unverified.

## Inline playback of link-embed videos — November 27, 2026

A link embed whose [`video`](https://docs.discord.com/developers/resources/message#embed-object-embed-video-structure)
carries a `proxy_url` naming an MP4, MOV, M4V, WebM or MKV file (for example a Reddit
`packaged-media.redd.it` MP4) now plays in the card's inline player instead of offering only
"Open video…".
The player requests only that Discord media-proxy URL (`images-ext-*.discordapp.net/external/…`, or
`media.discordapp.net/attachments/…`), never the third-party origin, with the same credential-free,
redirect-free range reader as attachments. Embeds carry no byte size, so the first range response's
`Content-Range` total supplies it, bounded by the existing 1 GiB preview limit; later ranges must
report the same total. A server that ignores ranges plays only a file within one 256 KiB chunk.
GIF videos (`gifv`) keep their looping preview, and hosted players (YouTube and similar) or proxied
paths without a video extension keep the browser link. A file-looking URL rejected by the existing Discord media
proxy admission also keeps the browser link instead of an unusable inline player. A poster-less
card only requests frames of an admitted proxy or an existing allowed GIF-provider clip. Idle stages decode a first-frame poster as
attachments do. Embed videos have no Download action; their "Open original…" replaces the card's
"Open video…" link and opens the same target, the embed's link or else the video's own URL, through
the link confirmation. Range support on Discord's external media proxy is unverified: checks
used synthetic embeds and a loopback server, not a live payload. Reddit's MP4s may be fragmented;
the macOS demuxer rejects fragmented MP4, so such clips may fail there while Windows and Linux hand
them to the system decoders (unverified on a real Reddit file).

Search results keep the preview and the "Open video…" link: a result page is a snapshot that edits
and deletions in other channels do not refresh, so it does not play these videos.

## SoundCloud link embeds — November 27, 2026

Checked against one live message: the owner posted a SoundCloud track link in a channel they
control, and a throwaway local build recorded the embed's field shapes (not committed). One track
link and one profile link were observed; other SoundCloud pages may differ.

The track arrives as `type: "video"` with `provider` SoundCloud, an `author` (the uploader), a title,
a description the service cuts near 200 characters, a 500×500 `thumbnail` (the artwork, with its
Discord media-proxy URL and ThumbHash), and a `video` whose `url` is SoundCloud's hosted player page
(`https://w.soundcloud.com/player/?…`, `content_type: text/html`, 435×400) with no `proxy_url`. The
profile link arrived as a plain `link` card. No field carries an audio file: Discord's client plays
the track by embedding that player page, which this client does not do for third-party sites.

The track card shows the provider, uploader, title and description with the artwork as the card's
image, as it already did for landscape link previews; before, the square artwork was an 84 px side
thumbnail. A click on the artwork plays the track inline under the card, whose controls seek and
set the volume as an attachment's do; a second control on the artwork opens the track page through
the link confirmation, as the card's own links do. The "Video preview" line is not shown for a
track. `--demo-soundcloud` shows a synthetic card of this shape; the demo plays a bundled clip.

Inline playback is unofficial and restricted: it uses SoundCloud's public web API as the service's
own web player does, which SoundCloud neither documents nor promises, so it can stop at any time.
The embed is admitted only when its video is exactly SoundCloud's hosted player over HTTPS naming
one track, `https://api.soundcloud.com/tracks/<digits>` (with or without a `soundcloud:tracks:`
prefix); every other address gets no player. Streaming one track then makes these requests, each
identified by an honest `Serein/<version>` user agent with no cookie, account, proxy or redirect,
with every response bounded and dropped after decoding: the home page and up to eight of its script
bundles, for the public client ID the web player sends (kept in memory for the session and read
again once if a track request is refused); `api-v2.soundcloud.com/tracks/<id>` for the track's best
HLS AAC stream and its `track_authorization`; that stream's playlist; then the playlist's init
segment and segments. Only `soundcloud.com`, `sndcdn.com` and `soundcloud.cloud` hosts are
contacted, whatever a response says. The player accepts a finished, unencrypted playlist of whole
segments up to two hours, 20,000 segments and 8 MiB per segment; encrypted streams, master
playlists, byte ranges and live windows are refused with "This SoundCloud track cannot be played
here". A seek restarts in the segment holding the target. Nothing is kept between sessions or
written to disk. The embed's shape was checked live; the stream pipeline was checked against one
real track's requests and segments, and playback of a track from a live conversation in Serein was
not exercised.

## Audio file link embeds — November 27, 2026

Documented: Discord generates embeds for direct links to audio files, of type `audio`, whose
`audio` field is an Embed Audio Structure (`url`, `proxy_url`, `content_type`, `description`); its
media proxy passes audio files through unmodified. Unverified: no live message with an audio
link was recorded, so the actual payload is untested here. Serein reads an `audio` embed whose
`audio.proxy_url` names a file with an audio extension on the same admitted Discord media-proxy
paths and plays that proxied file itself; the card then draws the thumbnail as its image with the same player a SoundCloud track gets, and the
"Video preview" line is not shown. The file is read over HTTPS from Discord's media proxy like an
attachment, except that an embed carries no size: the first range request reports the length,
and a file past the link limit is refused. No third-party host is contacted. `--demo-soundcloud` also
shows a synthetic card of this shape; the demo plays a bundled clip.

## Opening an unloaded thread — October 26, 2026

The owner reported a private thread that opens in the official desktop and mobile clients but
not in Serein: its link did nothing, the thread was missing from the sidebar, and its starter
message had no thread card. A private thread only reaches a session's navigation when the
service lists it, which the READY/thread-sync scope the loader implements does not do for a
thread the account may view through MANAGE_THREADS without being a member of it — inferred
from that owner report, not an established rule for every normal-user payload. Official
clients read such a thread on demand; Serein only knew threads the service had already listed
or an already open archive page carried.

A Discord chat link now resolves an unloaded destination with one bounded `GET
/channels/{id}` read — the route the unresolved-mention path already used — and the thread
opens when that read lands. The read is available only for a joined server and an authenticated,
connected session, one at a time through the existing channel-action slot, and the session
admits only a thread of that guild whose parent channel it has loaded and may view. A link click
is the user's newest destination: it follows the latest message target while the read for that
same chat is in flight, and any link to another chat, channel selection, Back/Forward step or
Home visit cancels the wait, so a slow answer cannot take over the window. The pending link also
expires after sixty seconds. DMs, another server's channels, non-thread answers and threads under
an unloaded or hidden parent stay unavailable. Nothing joins, unarchives, subscribes or sends;
opening remains a read.

The thread card under a starter message follows the service's documented `HAS_THREAD` flag
when the thread itself is not loaded, since the thread channel shares the starter's ID. Its
preview, name and count come from the bounded card reads described under “Thread card previews”
below; its click still performs the same single channel read, and nothing is invented before the
service answers.

Synthetic tests cover the read request, its admission, the rejected answer, the newer message
target and the cancellation on navigation. On October 26, 2026 the owner confirmed on a local
release build that both the link and the starter card open this private thread. That is
observation of one account, not a general normal-user guarantee: the read itself stays
unofficial, and a later visit reads the card's preview again because the admitted thread is one
transient conversation.

## Private-call stream cues — November 4, 2026

Issue #882 reported no sound when another participant started screen sharing in a group call,
although the same cue played in a server voice channel. Server voice states carry `self_stream`;
private calls announce a share through its stream key, and this client only read keys for its own
stream or the one it watched. The voice state machine now reads the `STREAM_CREATE` and
`STREAM_DELETE` key of the connected private call (`call:<channel>:<user>`) and marks that
participant as streaming, which plays the cue, updates the live badge and ends a watch when the
share stops. Guild calls keep using `self_stream`, so their events are unchanged. Keys for
another conversation, a malformed key and a viewer refresh are ignored. Nothing joins,
subscribes or sends; the stream path remains unofficial normal-user behavior.

Stopping this device's own share now plays Discord's `stream_ended` cue. The existing screen-share
sound switch governs both edges of the share. The bundled asset is `stream_ended` from Discord's
public asset host, recorded with its source URL and SHA-256 in the sound assets README.
## Thread card previews — November 3, 2026

The card under a message that started a thread now follows the official client's layout: the
thread's name and message count, then its latest author, the first line of that reply and its
relative time, with the whole card as the one open affordance. It is a side-by-side comparison
of the official client and Serein that the owner supplied, not a wire observation.

The gateway's channel list carries a thread's name and count but no message body, so the last
line needs a read. A visible card whose latest message this session does not know asks for one
through two documented routes: `GET /channels/{id}` when the session has not loaded the thread,
which also proves access and carries the name and count, and
`GET /channels/{id}/messages?limit=1` for the newest message. Admission keeps to one answer in
flight, at most twelve reads a minute, a 24-card cache whose entries are trusted for five
minutes and refreshed when the service's latest message moves, and a thread whose read failed is
not retried until that trust would have expired. Only a message the service flagged as a
starter of a loaded, viewable parent channel is admitted, and an answer describing another
thread or a message of another channel is rejected. Nothing joins, unarchives, subscribes, marks
read or sends.

The card keeps a fixed height while the read is in flight, so rows below it do not jump. Until
a name arrives it shows only the thread glyph: the generic “Thread” label and the “View thread”
button are gone, and a refused read leaves the card with whatever the channel list already
carries. Synthetic tests cover admission, the bounded cache, the rejected answer, the refresh on
a newer known message, and the card's rendered name, count, author and reply.

## Frequently used emoji from frecency settings — November 6, 2026

The emoji pickers' frequently used rows follow the account's synced rankings, as the official
client's do: the composer uses `emoji_frecency` (field 6) and the reaction picker and hover bar
use `emoji_reaction_frecency` (field 13) of the
[primary FrecencyUserSettings schema](https://github.com/dolfies/discord-protos/blob/f5c06d6f5764a66302f7eede675fd703c31be08a/discord_protos/discord_users/v1/FrecencyUserSettings.proto).
Both ride the unofficial `GET /users/@me/settings-proto/2` read that loads GIF favorites, now
also made when the emoji picker opens. Entries are ranked by the stored `score`, then
`total_uses`; at most 32 keys per ranking are kept, each at most 64 bytes, malformed entries
are skipped, and an unreadable emoji record never blocks GIF favorites. This session's own picks
stay first.

Picks are saved back. Uses wait 15 seconds, then one batch makes a fresh read and a `PATCH` of
only the touched subtrees with `required_data_version`, the same mechanism GIF favorites use;
this is an account setting, not a telemetry route. Each used entry gets its `total_uses` raised,
the newest ten `recent_uses` and a recomputed `score`; every other entry, the `frecency` field
and unknown fields are kept byte for byte, and a subtree that could not be read is never
replaced. An entry whose value this client cannot fully read, including a repeated value that
the service would merge, is kept rather than rewritten, and a save is refused when an entry's
key cannot be read. As on the service, a repeated key ranks by its last value. A save and a GIF star write never run together. A failed, conflicting or unconfirmed
save is dropped rather than retried, and pending uses are lost on exit or sign-out. At most 64
distinct emoji and ten use times each wait in memory.

Unverified: the Unicode key format (Serein writes the primary Discord name, such as `joy`, and
reads names, aliases or the emoji itself; a numeric key is a custom emoji only when one is
loaded, so `100` still resolves to 💯), the score weights (an approximation of the official
client by recency of the newest uses), and that other clients rank Serein's saves as their own.
Picks count when chosen in a picker or the quick reaction bar, not when a message is sent.
Synthetic tests cover parsing, untouched-entry preservation, batching and the rows' merge; no
live account was used.

## Invite cards — November 6, 2026

Invite cards follow the official client's layout, compared from owner-supplied screenshots
rather than wire observation. The existing invite read now also keeps the server's
`description` (at most 1,024 bytes; longer or control-laden text is dropped rather than
failing the card) and the invited channel's `type`. A voice (2) or stage (13) channel invite
renders as a voice card naming the channel. Members see who the session's voice roster lists
in that channel and join the call through the usual explicit call path; others see that only
members can view the roster, and the action joins the server. "Est." dates come from the
server id's snowflake time. Without a `banner`, the header shows the invite `splash` from
`cdn.discordapp.com/splashes/`, and the server icon is painted from its validated hash with the
usual rounded server-icon shape. No request, route or join behaviour changed, and these channel
types in invite responses remain unverified against live Discord.

### Conservative mention-count reconciliation — November 6, 2026

The [unofficial read-state automation reference](https://docs.discord.food/topics/read-state#channel-read-state-automations)
excludes blocked/ignored authors and applies private mute and ping rules at message creation.
Serein snapshots proven contribution evidence from committed relationship/mute state and admitted
guild preferences/member roles when observing a message. Unknown relationship lists, incomplete
overrides, and non-ping guild contributions are not safe to subtract from an opaque service count.
In particular, the current settings model does not represent `MENTION_ON_ALL_MESSAGES`; it is
not assumed disabled. Contributions depending on that switch remain unknown until authoritative
count reconciliation. This is conservative local behavior, not a verified service-equivalence claim.
No new service setting, protocol request or Identify capability is introduced.

### Desktop Gateway identity — November 20

**Unofficial; offline and recorded-payload checks only. Serein has not been run against
Discord with these changes.** A second recording of the owner's official macOS client
(0.0.423, web build 677695; same method and redaction as November 19) also decoded the
Gateway frames it received. This supersedes the November 19 statement that Serein adopts
neither capabilities nor `launch_signature`, and the earlier notes that Identify requests no
capability.

- **Identify:** now sends `capabilities: 1734653`, the value of the recorded identify after
  the first screen, before `properties`, and ends with `client_state: {"guild_versions": {}}`
  and `qos_token: "CgIIAQ=="` as recorded. The properties add `launch_signature`,
  `client_heartbeat_session_id: null`, `client_app_state`, then `is_fast_connect` and
  `gateway_connect_reasons`. Bits 17, 19 and 20 are undocumented and what `qos_token`
  means is unknown; both are sent only because the official client sends them.
- **What capabilities change:** the recorded READY (taken under 1767421, which adds only
  channel obfuscation) had versioned `read_state` and `user_guild_settings`, `users` with
  `relationships[].user_id`, `private_channels[].recipient_ids`, `merged_members`,
  `user_settings_proto` and a separate READY_SUPPLEMENTAL. Serein's decoder read that
  payload and its supplement (converted from ETF to JSON) without a warning, including
  every DM's recipients, which it now resolves from `users`. Seven read-state entries were
  keyed by `read_state_type` instead of `type`; Serein now reads that name, so they are no
  longer taken for channels. The payload stayed on the owner's machine and is not a fixture.
  `MESSAGE_REACTION_ADD_MANY` (debounced reactions) is applied as one add per user and
  emoji; its shape is from the [unofficial documentation](https://docs.discord.food/topics/gateway#gateway-capabilities)
  and Acheron, and none was recorded. READY carried no `auth_token`. If one arrives, the
  session restarts once with it and the saved login is replaced; that path has only
  decoder coverage.
- **Heartbeats:** the official client sent no opcode 1. It sent opcode 41
  (`initialization_timestamp`, `session_id`, `client_launch_id`) and opcode 40
  (`seq`, `qos: {active, ver: 31, reasons}`) 70 ms after READY, then opcode 40 on the
  ordinary jittered heartbeat schedule; the service acknowledged each with opcode 11.
  Serein does the same, and answers a requested heartbeat with opcode 40. `reasons` is
  `foregrounded` while the window has focus and `rtc_connected` during a connected call.
  A heartbeat reports every reason since the previous one, and use that begins is reported
  at once: that rule and the 30-minute idle end of the heartbeat session follow Acheron's
  model of the client, not a recording. The opcode 4 the client sends between READY and
  opcode 41 is not sent.
- **REST:** `X-Super-Properties` is now set per request, so it carries the same
  `launch_signature`, the current `client_app_state` and, while one exists,
  `client_heartbeat_session_id`.
- **Web build:** `client_build_number` is read once per launch from the `BUILD_NUMBER` in
  `https://discord.com/app`, the document the desktop client loads; the client's identify
  and that page agreed on November 20. The request carries a page load's headers and no
  credential. Those headers are from a recorded reload, so a cold start's are unverified.
  An older, missing or implausible number keeps the built-in one.

**What this reports to Discord.** Whether the window is focused, whether a call is
connected, and a random per-use session ID with its start time: the "time spent" signals the
official client sends. No `/science` analytics event is sent and nothing is stored. This is
usage reporting to the service all the same, and the project's no-telemetry statement needs
the owner's decision before this ships.

### Desktop client recording — November 19

**Observed on the owner's official client; one machine, one account.** The owner's
Homebrew-installed Discord for macOS (0.0.423, Electron 44.10.2, Chromium 152.0.7977.169,
web build 676376, native build 98981) was signed in to a burner account and relaunched
with the Chromium debugging port bound to 127.0.0.1. Startup, a password login and a QR
login were recorded over the DevTools protocol. Authorization, cookies, the identify token,
the email, password, tickets and URL query secrets were removed before anything was saved.
No message, call or setting change was made. Static sources were the installed app, the
desktop core module from the stable update manifest (hash matched) and the public `/app`
bundle.

- **REST:** `/api/v9`, all over HTTP/3. Headers as Serein already sends, with
  `sec-ch-ua: "Not?A_Brand";v="24", "Chromium";v="152"`. No `X-Installation-ID` was sent and
  no `/apex` request was made, before or after login.
- **Super-properties (desktop):** `os`, `browser: "Discord Client"`, `release_channel`,
  `client_version`, `os_version` (Electron's system version), `os_version_is_release`,
  `os_sdk_version` (Darwin major on macOS, build number on Windows), `os_arch`, `app_arch`,
  `system_locale`, `has_client_mods`, `client_launch_id`, `browser_user_agent`,
  `browser_version` (the Electron version), Linux's `window_manager`, `distro`,
  `runtime_environment` and `display_server` or Windows' `os_build_revision`, then
  `client_build_number`, `native_build_number` and `client_event_source`. REST adds
  `launch_signature`, `client_heartbeat_session_id` and `client_app_state`. The web client's
  `device` and referrer fields are absent.
- **Gateway:** `encoding=etf&v=9&compress=zstd-stream`. The fast-connect identify has
  `capabilities: 1767421` (1734653 without channel obfuscation), the properties with
  `is_fast_connect: true` and `client_state: {guild_versions: {}}`, and no presence. After a
  login the identify adds `presence`, `compress: false`, `qos_token`,
  `is_fast_connect: false` and `gateway_connect_reasons: "AppSkeleton"`. The client then sends
  op 4, op 41 (analytics heartbeat session) and op 40 (QoS).
- **Login:** `GET /experiments` (no fingerprint yet, `X-Context-Properties` with the page
  path), then `GET /auth/location-metadata` with `X-Fingerprint`, then `POST /auth/login`
  with `{"login","password","undelete":false,"login_source":null,"gift_code_sku_id":null}`,
  referer `https://discord.com/login`, `Origin` and `X-Fingerprint`. The burner had no MFA, so
  the MFA step was not recorded.
- **QR:** the remote-auth socket sent hello (with `timeout_ms`), init, nonce proof,
  `pending_remote_init`, `pending_ticket` and `pending_login`; the ticket went to
  `/users/@me/remote-auth/login` with `X-Fingerprint`. Both recorded fingerprints equal
  base64url(SHA-256(the SPKI key sent in init)).

Serein adopted the API version, the super-properties field set and order, the identify
extras of a non-fast-connect start, the opening login requests and the host versions
(macOS 0.0.423, Windows 1.0.9269, Linux 1.0.170). It did not then adopt `launch_signature`,
analytics, ETF, zstd, `capabilities` or HTTP/3; see November 20 above for what changed. Its
transport now uses wreq-util's Chromium 152
profile from pinned upstream revisions, less `trust_anchors`. The recorded client's TCP
ClientHellos (taken through a local CONNECT proxy that read only the ClientHello) and Serein's
matched in ciphers, extension set, groups, ML-DSA-including signature algorithms, ALPN, ALPS,
key shares and certificate compression; the ECH GREASE length varied per connection in both.
HTTP/2 settings inside TLS were not compared. One recording does not show how Discord weighs
any of these values.

### Desktop metadata reference — November 12

**Unofficial; static source comparison only, live interoperability unverified.**
SakuraCord commit
[`aa8a3da8d6805441a92dbf331eb0733f104d36e9`](https://github.com/SakuraCordApp/SakuraCord/tree/aa8a3da8d6805441a92dbf331eb0733f104d36e9)
uses a native SwiftUI interface but advertises `browser: "Discord Client"`,
an Electron user agent and desktop version fields in
`DiscordClientMetadata.swift`. Its `DiscordProductionBaseline.swift` pins
desktop 0.0.408, Electron 42.7.1 and Chromium 148.0.7778.280. These are its
reference constants, not independently verified current Discord versions or
proof that this identity prevents account restrictions.

Serein retains that paired Electron/Chromium 148 transport baseline and client
hints, but refreshes `client_version` and the user agent host version per platform
from the official stable update manifests: Linux 1.0.169, Windows 1.0.9268 and
macOS 0.0.422. The public web build is now 670026. Provenance and limitations
are recorded below.
The host OS and locale remain platform-derived. Embedded login and verification
webviews keep their separate WebKit/WebView2 identity; changing a user agent
does not turn them into Chromium or change Serein into an Electron application.
Serein still uses its existing JSON Gateway encoding.

SakuraCord additionally generates launch identifiers and a patterned launch
signature, persists a server-issued installation ID, and sends analytics
heartbeat metadata including Gateway opcode 41. Serein does not adopt those
analytics or persistence mechanisms, native build claims or `has_client_mods:false`.
Its CAPTCHA handler carries the challenge fields and permits one user-solved
replay, consistent with the bounded replay already implemented here. No account
importer or other application's credential storage was used in this comparison.
The earlier claim that a WebKit/Chrome mismatch necessarily causes restrictions
is unverified; this source comparison does not establish Discord's classification.

### Networking audit follow-up — November 12

**Documented error meanings; local conservative recovery policy.** Compared the
current transports with Discord's public web request helper fetched November 11,
the SakuraCord desktop reference above and
[Discord's status-code reference](https://docs.discord.com/developers/topics/opcodes-and-status-codes).
The public helper has request backoff and retry-after handling; this comparison
does not establish the current Electron application's complete behavior.

- Block responses and malformed/unstructured 429s cannot enter automatic message
  resend. Only JSON 429s with a usable positive retry_after are retryable. Valid
  API limits retain the bounded nonce-preserving send queue and shared cooldown.
- 40002 and 40004 latch an account-wide stop on reads or writes, reported as
  account attention required. Pending requests recheck the latch after admission,
  cooldown and proxy configuration waits. Already dispatched requests may finish.
  40001 stops the session as expired; 40012 remains a linked-resource refusal; a guild ban (40007) remains local.
- HTTP 401 stops the session as expired and records the response's JSON error code
  with the redacted route. The exception is 401 with code 60003, which the
  unofficial user-API notes describe as an MFA check on a valid token: it stops
  the session as a security challenge and keeps the saved login. Unverified
  against a live account.
- Gateway 4001–4005 and 4008 stop recovery. Discord permits reconnection for
  several of these; Serein deliberately requires explicit reconnection so a bad
  producer cannot repeatedly send invalid or rate-limited payloads. Normal
  network recovery and 4007/4009 fresh identification remain supported. 4015
  (unofficial: too many open user-account sessions) stops as well, because each
  new identify would add another session.
- Voice 4021 (rate limit) and 4022 (call terminated) join 4014 in terminal call
  handling, preventing the desktop automatic rejoin loop.
- Attachment staging and storage PUT remain single-attempt, with one explicit
  user-solved CAPTCHA replay of only the challenged API operation. Network/5xx
  writes with uncertain outcomes are not replayed. Hover preloads remain opt-in;
  typing coalescing and its eight-second resend interval remain unchanged.

Known differences retained: REST-only proxy configuration does not cover Gateway,
voice or the platform verification webview; JSON Gateway encoding differs from
SakuraCord's desktop ETF baseline; analytics/launch-signature/installation
mechanisms remain absent. No claim is made that these differences cause account
restrictions, or that this audit proves Electron parity or prevents suspensions.
Validation for this follow-up uses formatting and workspace Clippy under !fast;
regression fixtures were updated but not executed, and no live account was used.

### Fable review corrections — November 12

Terminal failures are now latched with their original reason and exposed through
a watch channel. The desktop connection selects on this channel independently of
request event forwarding: Spotify and other background tasks cannot silently stop
only REST while leaving Gateway/presence traffic running. Startup and upload stop
checks retain the original reason, so an account-attention or block stop does not
become Expired and invoke saved-credential removal. Generic teardown preserves the
first terminal cause. Requests already in flight cannot be recalled.

Error 40012 is a local resource-connection refusal, not proof that the Discord
credential expired; in particular a revoked Spotify connection must not delete
the saved Discord login. Account codes 40002/40004 retain the conservative global
stop policy, without claiming that every such response means an account suspension.

Block handling now includes HTML/plain-text 403 and documented code 40333 as well
as HTML/unstructured 429. These stop the connection rather than releasing queued
requests after a cooldown. The in-memory block cooldown has a minimum of 60 seconds;
explicit reconnection or restarting creates a new connection and does not retain
this cooldown. Presence-setting writes do not auto-retry on any failure; another
explicit edit is needed. Origin is attached to REST writes, not GET requests.

The desktop identity remains a partial compatibility profile. It retains web
device/referrer fields and an empty os_version, omits the reference's architecture,
native-build, OS-SDK, launch-ID and client-mod fields, combines observed web build
670026 with platform-specific host versions, and retains the older paired
Electron/Chromium transport baseline. It is not a verified complete
platform-specific Electron identity. Verification still runs in
WebKit/WebView2 while native submission advertises the desktop profile; the effect
of that difference on login, CAPTCHA acceptance or restrictions is unknown.
No consistency test here establishes that a synthesized profile matches a real
current Electron build.

The review identified these gaps by static analysis. Follow-up regression fixtures
cover terminal wakeup/reason preservation, linked-service revocation, 403 blocks,
and both kicked and rate-limited voice teardown; they remain unexecuted under !fast.

The final review follow-up preserves the shared cooldown even when a 429 carries
a scoped DM/conversation error. Desktop terminal publication now prefers the
API's first latched reason and is itself first-wins, preventing an in-flight
failure from replacing an earlier account-attention stop.

### Reviewer follow-up — November 12

Presence, idle-timeout and activity-sharing settings tasks now wait for the
accepted READY identity before their settings operations can run. Status edits
made while connecting remain queued; a saved-token account mismatch cannot
write settings for the unexpected account. Failed status writes retain a separate
unsaved-local flag, so later status notifications do not replace the local edit
or clear its error; a successful subsequent explicit edit clears the flag.

Header-identifiable HTML/plain-text 403/429 blocks stop before response-size
checks or body reads. Oversized JSON 429 responses stop conservatively both when
Content-Length announces the excess and when streaming crosses the byte limit.
Malformed scoped 429s are classified before their local route failure can return.
Other oversized replies retain the existing bounded-capacity failure.

The existing staging replay fixture checks identical replay bodies and CAPTCHA
headers with one storage PUT. A new cancellation-during-staging-verification
fixture checks no replay, PUT or message create and release of the verification
slot. These and the oversized/scoped block fixtures were compiled, not executed,
under !fast. The earlier CAPTCHA write-lock and verification-slot findings were
already fixed in the PR; no reviewer thread was resolved on their behalf.

### Identity provenance and REST admission — November 12

The owner's supplied Linux RPM (SHA-256
`ade5550aa86cb4562116d5f5731d5af6110c7865d0712da5b25cdaf9d4137b61`)
contains an updater bootstrap, not the complete client. Its stable repository's
[Linux manifest](https://updates.discord.com/distributions/app/manifests/latest?channel=stable&platform=linux&arch=x64)
provided host 1.0.169; the [Windows manifest](https://updates.discord.com/distributions/app/manifests/latest?channel=stable&platform=win&arch=x64)
provided 1.0.9268 and the [macOS manifest](https://updates.discord.com/distributions/app/manifests/latest?channel=stable&platform=osx&arch=x64)
provided 0.0.422. The fetched host and desktop-core packages matched the manifest's
SHA-256 values. Core package metadata declares Electron 44.9.3; the
[Electron release index](https://releases.electronjs.org/releases.json) pairs it
with Chromium 152.0.7977.167. Those engine values are not adopted: pinned
wreq-util has no Chromium 152 profile, and changing only the user agent would
break the existing engine/profile pairing. A future paired upgrade needs separate
wire validation; package metadata is not a runtime measurement.

The fetched public `/app` HTML and its web/fast-connect scripts embed build 670026.
The renderer is loaded remotely by the desktop core, so host and web versions are
separate observations. Source inspection and manifest hashes establish provenance,
not acceptance of synthesized metadata or prevention of spam-rule warnings. No
signed-in client, challenge or private conversation was exercised.

REST admission now serializes each normalized method/route until its response is
processed. Routes that advertise the same `X-RateLimit-Bucket` share admission
within their top-level channel/guild/webhook snowflake resource. Static route
words such as `templates` do not invent a major resource. Queries do not split
routes; non-major numeric IDs are normalized. Unknown cross-route aliases may still have
one request each in flight before their shared bucket is learned. Missing or
malformed headers, or a full bucket table, keep route serialization. Successful
exhaustion holds only its route/bucket, including the existing one-second fallback
when reset headers are missing; invalid delays still fail validation. The existing
shared cooldown remains conservative across routes for 429 responses. No bot/user
quota is hardcoded. This trades some same-bucket concurrency for predictable admission without out-of-order quota
updates. Four total permits still bound requests. Typed request paths, not content
or arbitrary URLs, select routes; only hashes are retained.

Both mapping and bucket tables have at most 128 entries. Idle expired mappings can
be evicted; in-flight buckets and active cooldowns cannot. If no safe space exists,
new work fails locally with capacity instead of discarding an active hold.
Speculative reads do not wait for occupied admission. Cancellation releases a
reservation, and security stops wake admission/cooldown waiters before dispatch.
A solved verification is rechecked for expiry after both waits, before submission.
There are no new writes, retries, persistence, telemetry or proxy-routing changes.

## Composer/display tweaks — December 14, 2026

Native, off-by-default device settings (Settings > Chat), not extension tweaks; no new
requests are made. Sending a bare local time such as `14:30` or `2:30pm` can rewrite it
to Discord's documented `<t:unix:t>` timestamp reference for the next occurrence in the
sender's local zone (today, or tomorrow once passed; at most 16 per message), resolving
the UTC offset at the candidate instant so daylight-saving boundaries keep the typed
wall time. Send-time rewrites run in this order: emoticon conversion, literal
find/replace rules (at most 32, bounded lengths, optional whole-word, never patterns),
bare-time conversion, fenced-block unindent (the indent common to all non-empty lines),
then link cleaning when that tweak is on. Replacements skip only code spans/blocks, so a
rule can match inside a link or mention's text; they run on edits only when opted in.
Time conversion additionally skips links, mentions and existing `<t:…>` references.
Author rows can show the account username (`User.username`, session-only) beside or
instead of the display name, and device icons (desktop/mobile/web/VR) beside names in
member lists, the DM list and message headers (normal and thread-starter rows; the
compact layout keeps replacement naming but has no room for beside labels or icons).
Device kinds reuse the already-decoded presence `client_status` platforms; the model has
no console flag, so a VR session is shown instead. Server member/online counts in the
member-list header and server-rail tooltip sum the loaded member list's group counts
(the list's own total counts group-header rows and is not used, and no separate
online count is decoded); they are omitted while no group counts are known.
Live-account acceptance of the rewritten timestamps and the
`client_status` group counts remains unverified; covered by offline synthetic
transform/derivation tests and the native `--demo` fixture only.

Channels & Roles member customization uses the existing unofficial onboarding read
and response endpoints. Answer changes stay local until Save, and a successful
write is followed by a readback before displaying confirmed choices. Missing or
null responses are not confirmation. For each question, Customize previews the
roles that the selected answers could grant. Visible default channels are labeled
without changing channel-list preferences or permissions. Administrative
onboarding configuration remains out of scope pending bounded payload review and
maintainer-supervised verification. Synthetic fixtures do not prove live parity.

The native Inbox opens as a popover from the top-right title or conversation header.
It reads the authenticated account's existing channel read-state and mention badge ledger. It shows bounded pages of up to 50 unread conversations
or server mention badges, including muted conversations. An observed unread
mention can open its message; when only a service count is known, it opens the
conversation instead. Direct-message unread activity belongs in Unread, not
the server Mentions tab. No new service endpoint, background history fetch, or
persistent message archive is introduced. Historic mention messages that were
never observed are not reconstructed. Access and account scope are checked
again when opening a row. Explicit per-channel or page-wide read acknowledgements
use the existing service write path; a page action is capped at 50 displayed,
still-eligible channels and cannot continue globally after a disconnect.
