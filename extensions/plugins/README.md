# Catalog plugins

The published plugins, built against the one [SDK](../sdk) that
the [authoring guide](../../examples/extensions/README.md) documents. Any language
producing compatible WebAssembly can use this ABI; Rust authors can call
`serein_extension_sdk::export!(handler)`.

Build and package from `extensions/`, the workspace root (Python 3 is used only by the author):

```powershell
rustup target add wasm32-unknown-unknown
cargo build --locked --release --target wasm32-unknown-unknown
python pack.py plugins/message-delete-protector/manifest.json target/wasm32-unknown-unknown/release/message_delete_protector.wasm plugins/packages/message-delete-protector.serein-extension
```

A rebuilt module is not a release by itself: committed packages are the reviewed bytes
clients install. Replace one only with a reviewed rebuild and a bumped `manifest.version`.

Import the package in Settings > Extensions, review the capabilities, and enable it.
Message delete protector is an example activation plugin. Its `activation` action returns
`preserve_deleted_messages: true` after the user grants `deleted_messages`. The host
keeps already-loaded messages in bounded session memory and displays deleted text in red
by default. Hover and a local context menu can toggle that highlight or remove the
retained row. They never call Discord. The host never sends message bodies to the plugin,
saves deleted bodies to disk, restores messages deleted before loading, or gives deleted
messages live service actions.
Disabling, logout, permission revocation and timeline eviction release retained content.
Emoji and sticker image fallback is now built into the client; the former Emoji &
Sticker Images plugin is retired. Native eligibility uses the account's Nitro
entitlement. Unavailable native selections enter the composer as named artwork
links; explicit Send uses Markdown with text, or attachments for artwork alone.
Declarative themes are under `../themes/`.
The author packages compiled bytes; Serein never runs a repository's build scripts.

## Equicord-derived safe tools

These independent Rust adaptations use the same real Wasm sandbox and versioned SDK as the
original plugins; they do not evaluate Equicord JavaScript or add automatic send hooks.

| Package / upstream workflows | Grants | Behavior |
| --- | --- | --- |
| **Offline Composer Tools** — ClearURLs, Unindent, UnitConverter, MoreCommands, CharacterCounter, WriteUpperCase | `composer` | Five invoked draft/count actions. Text transforms include Unicode case changes, bounded repetition and deterministic `/uwuify`; URL cleanup uses a fixed offline tracker list; nothing is fetched or sent. |
| **Text Commands** — TextReplace, CustomCommands | `composer`, `storage` | Up to eight literal replacement rules and eight local message tags. Configuration stays bounded and corrupt storage is preserved. Composer edits require Apply. |
| **ViewRaw — safe message view** — ViewRaw | `selected_message` | Displays the selected raw text and public message IDs only; never exposes raw private host objects. |
| **External Search Tools** — Translate, ReplaceGoogleSearch | `selected_message`, `external_navigation`, `storage` | Configures a browser translation/search provider and target language; proposes a complete public HTTPS URL for Apply. No inline network translation, arbitrary request API, or silent navigation. |

Original Vencord notices and GPL-3.0-or-later terms are retained in the sources and
`../licenses/Equicord-GPL-3.0.txt`. See each plugin README for exact behavior and source commit.
Packaging is the same as above, plus `--license` so each package carries the GPL text that
`test_catalog.py` requires:

```sh
python pack.py plugins/offline-composer-tools/manifest.json target/wasm32-unknown-unknown/release/offline_composer_tools.wasm plugins/packages/offline-composer-tools.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/text-commands/manifest.json target/wasm32-unknown-unknown/release/text_commands.wasm plugins/packages/text-commands.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/view-raw-message/manifest.json target/wasm32-unknown-unknown/release/view_raw_message.wasm plugins/packages/view-raw-message.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/external-search-tools/manifest.json target/wasm32-unknown-unknown/release/external_search_tools.wasm plugins/packages/external-search-tools.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

## EquicordPlus-derived ports

Independent Rust adaptations of the user plugins from
[Chaython/EquicordPlus](https://github.com/Chaython/EquicordPlus) at commit
`81419e965380b30c5345c79097a1d9d7d2cbdad5`, following the same least-privilege,
Apply-reviewed rules as the ports above. Upstream Vencord/EquicordPlus GPL notices are
retained in each source. See each plugin README for exact behavior, limits and the
upstream file it ports.

| Package / upstream plugin | Grants | Behavior |
| --- | --- | --- |
| **Raw Mic** — BetterMic | `audio_settings`, `storage` | Proposes disabling echo cancellation, noise suppression and automatic gain for microphone capture; one reviewed audio settings proposal per click. |
| **Hardened Messages** — HardenedDiscord | `composer`, `selected_message`, `message_manage`, `interface_tweaks`, `storage`, `app_context` | Strips invisible zero-width tracking characters from drafts and your own messages; toggles the `silent_typing` host tweak. |
| **DM Retention** — AutoDeleteDMs | `message_events`, `message_manage`, `app_context`, `timeline`, `storage` | Tracks messages you send in the open conversation and proposes deleting them one reviewed deletion at a time once past the retention age. |
| **Message Cleaner** — MessageCleaner | `timeline`, `message_manage`, `app_context`, `storage` | Lists loaded messages of the selected conversation with own/age/skip filters and proposes deleting the oldest match. |
| **Voice Follow** — FollowUser (vc-followUser) | `context_menus`, `voice_state`, `voice_connect`, `app_events`, `app_context`, `storage` | Follows a member from their user context menu, shows their current voice channel and proposes joining it. |
| **User Watchlist** — NotifyUserChanges (vc-notifyUserChanges) | `context_menus`, `app_events`, `data_events`, `voice_state`, `presence`, `storage` | Watches members from their user context menu and records their voice-channel and status changes into a bounded local log. |
| **System Message Previews** — SpoofSystemV2 | `local_messages`, `storage` | Composes system-style wording (boost, Clyde, join, pin, call, system, purchase, AutoMod) and adds it as a dismissible local-only preview. |
| **Call Diagnostics** — BetterScreenshare | `voice_state`, `camera_control`, `media_control`, `audio_settings` | Shows the call phase, your camera/share state and the participant roster, and proposes camera, screen-share and device-refresh operations. |
| **Server Mute Watch** — AutoUnmute | `app_events`, `voice_state`, `app_context`, `storage` | Watches your own server mute/deafen flags from the voice roster and records changes; removal stays with the server's own controls. |
| **Stream Preview Plus** — WebcamZoom | `interface_tweaks`, `storage` | Switches the host's doubled stream-preview size on or off while enabled. |
| **Repo Cards** — GitHubRepos | `selected_message`, `network` | Preview `network` capability: fetches a public repository card for a github.com link in the selected message, and lists a username's newest repositories, through host-mediated GETs on the declared `https://api.github.com` origin. |
| **Activity Rotator** — status-rotation family | `scheduled`, `storage`, `rich_presence` | Preview `scheduled` capability: a self-throttling tick rotates the plugin's contributed custom activity through a saved list while enabled. |
| **Manual Message Forwarder** — SendToAllDMs | `selected_message`, `message_send`, `storage`, `channel_directory` | Preview `ForwardMessage` action: saves up to five explicitly selected visible one-to-one DMs and proposes forwarding one loaded message. The host requires Apply; it does not enumerate friends or broadcast. |

Seven further EquicordPlus user plugins (FakeMuteDeafenCamera, TokenLoginManager,
PasswordManager, BigFileUpload, AllConnectionsEnabled, IgnoreTerms and ServerMutualFriends)
remain without direct extension ports: they need client-side voice-state spoofing,
credential storage, third-party uploads, mass DMing, modal patching or mutual-friend
counts that the Serein consent model deliberately withholds — the preview `network`
capability is GET reads on user-declared origins only, so uploads and bulk
credential-protected REST stay out. The complete analysis is in
`equicordplus-ports.md`. The SendToAllDMs adaptation above is source-only until its Wasm
module is built and packaged; it is not currently available from the catalog.

Packaging is the same as above, with the GPL text embedded:

```sh
python pack.py plugins/raw-mic/manifest.json target/wasm32-unknown-unknown/release/raw_mic.wasm plugins/packages/raw-mic.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/hardened-messages/manifest.json target/wasm32-unknown-unknown/release/hardened_messages.wasm plugins/packages/hardened-messages.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/dm-retention/manifest.json target/wasm32-unknown-unknown/release/dm_retention.wasm plugins/packages/dm-retention.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/message-cleaner/manifest.json target/wasm32-unknown-unknown/release/message_cleaner.wasm plugins/packages/message-cleaner.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/voice-follow/manifest.json target/wasm32-unknown-unknown/release/voice_follow.wasm plugins/packages/voice-follow.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/user-watchlist/manifest.json target/wasm32-unknown-unknown/release/user_watchlist.wasm plugins/packages/user-watchlist.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/local-system-messages/manifest.json target/wasm32-unknown-unknown/release/local_system_messages.wasm plugins/packages/local-system-messages.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/call-diagnostics/manifest.json target/wasm32-unknown-unknown/release/call_diagnostics.wasm plugins/packages/call-diagnostics.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/server-mute-watch/manifest.json target/wasm32-unknown-unknown/release/server_mute_watch.wasm plugins/packages/server-mute-watch.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/stream-preview-plus/manifest.json target/wasm32-unknown-unknown/release/stream_preview_plus.wasm plugins/packages/stream-preview-plus.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/repo-cards/manifest.json target/wasm32-unknown-unknown/release/repo_cards.wasm plugins/packages/repo-cards.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/activity-rotator/manifest.json target/wasm32-unknown-unknown/release/activity_rotator.wasm plugins/packages/activity-rotator.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/manual-message-forwarder/manifest.json target/wasm32-unknown-unknown/release/manual_message_forwarder.wasm plugins/packages/manual-message-forwarder.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

## EquicordPlus core-plugin adaptations

Small, explicitly invoked adaptations from the `equicordplugins` tree:

| Package / upstream plugin | Grants | Behavior |
| --- | --- | --- |
| **Copy User Mention** — CopyUserMention | `context_menus`, `clipboard_write` | Adds a user context-menu action to propose copying `<@user_id>`; host Apply is required and clipboard contents remain unreadable. |
| **Copy User Profile URL** — CopyUserURLs | `context_menus`, `clipboard_write` | Adds a user context-menu action to propose copying a fixed Discord profile URL; host Apply is required, with no profile fetch or clipboard read. |
| **Loaded Pronouns** — UserMessagesPronouns | `selected_message`, `member_details` | Displays the selected author's pronouns from an already-loaded guild member profile when the channel and guild match. It does not decorate messages, request profiles or use a third-party service. |
| **Show Roles in Chat** — ShowRolesInChat | `context_menus`, `member_details` | Adds a user-menu action to show the highest role determined from complete loaded role IDs and labels matching that user, guild and channel. Partial or ambiguous data is reported as unknown; nothing is stored or changed. |
| **Friend Tags** — FriendTags | `context_menus`, `storage` | Saves up to 16 local tags with 64 user IDs each; assign/remove from a user menu, browse selected IDs in the panel. Quick-switcher filtering is not available to extensions. |
| **Manual Message Splitter** — SplitLargeMessages | `composer`, `clipboard_write` | Divides an explicitly selected draft into at most 15 parts (each at most 2,000 UTF-16 code units and 4,096 UTF-8 bytes) and proposes copying one part at a time. The user pastes and sends each part manually; no message is sent or draft text persisted. |
| **Reply Ping Rules** — NoReplyMention | `selected_message`, `message_send`, `storage` | Requires the Preview `SendReply` action. Saves up to 64 exact user IDs and proposes a single reply with the matching author-mention setting. The host requires Apply; rules do not intercept ordinary replies and cannot match roles. |

Build and package from `extensions/`:

```sh
python pack.py plugins/copy-user-mention/manifest.json target/wasm32-unknown-unknown/release/copy_user_mention.wasm plugins/packages/copy-user-mention.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/copy-user-profile-url/manifest.json target/wasm32-unknown-unknown/release/copy_user_profile_url.wasm plugins/packages/copy-user-profile-url.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/loaded-pronouns/manifest.json target/wasm32-unknown-unknown/release/loaded_pronouns.wasm plugins/packages/loaded-pronouns.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/show-roles-in-chat/manifest.json target/wasm32-unknown-unknown/release/show_roles_in_chat.wasm plugins/packages/show-roles-in-chat.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/friend-tags/manifest.json target/wasm32-unknown-unknown/release/friend_tags.wasm plugins/packages/friend-tags.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/manual-message-splitter/manifest.json target/wasm32-unknown-unknown/release/manual_message_splitter.wasm plugins/packages/manual-message-splitter.serein-extension --license licenses/Equicord-GPL-3.0.txt
python pack.py plugins/reply-ping-rules/manifest.json target/wasm32-unknown-unknown/release/reply_ping_rules.wasm plugins/packages/reply-ping-rules.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The sources are present but no installable catalog packages are available until their
Wasm modules are built and packaged.

## Interface tweak plugins

Each of these switches on one host-implemented `interface_tweaks` behavior while enabled
and asks only for that permission; the plugin reads no messages, makes no requests and
stores nothing. Serein performs the behavior itself, including ClearURLs' rewrite of
outgoing links, which is the one automatic send-time change in this catalog.

| Package | Tweak | Behavior |
| --- | --- | --- |
| **ClearURLs** | `clean_outgoing_links` | Removes built-in tracking parameters from links as a message is sent; code is untouched. |
| **Copy Emoji Markdown** | `copy_emoji_markup` | Emoji picker cells and reaction chips copy `<:name:id>` from their context menu. |
| **Anonymise File Names** | `anonymous_upload_names` | Attached files get a random name that keeps the extension and spoiler marking. |
| **Reverse Image Search** | `reverse_image_search` | Image context menus open Google Lens, Bing, Yandex, TinEye or SauceNAO in the browser. |

They are original MIT OR Apache-2.0 code, packaged without `--license`:

```sh
python pack.py plugins/clear-urls/manifest.json target/wasm32-unknown-unknown/release/clear_urls.wasm plugins/packages/clear-urls.serein-extension
```

Each plugin's `description.txt` becomes its catalog card text.

## ABI and limits

See [ABI version 1](../../examples/extensions/README.md#abi-version-1) in the SDK guide
for exports, input/output fields, panels and sandbox limits.

## Publishing

Add or update a package through a pull request; see the [extensions README](../README.md).
Maintainers must review the source and built artifact together before listing a version.
All versions and updates require explicit user consent.

## Custom Rich Presence (preview)

See [Custom RPC](custom-rpc/README.md) for setup and builds. Requires the preview
rich-presence SDK from Serein PR #465. Install through the shared catalog or import
the package locally. Older clients without this capability cannot install it.
