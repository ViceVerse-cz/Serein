# EquicordPlus → Serein port notes

This document records the port of the user plugins from
[Chaython/EquicordPlus](https://github.com/Chaython/EquicordPlus) at commit
`81419e965380b30c5345c79097a1d9d7d2cbdad5` (`src/userplugins/*`) into Serein extension
packages.

EquicordPlus is a Vencord fork: its plugins are TypeScript that patches Discord's
Electron renderer — webpack modules, `RTCPeerConnection`, `fetch`, Flux stores and the
DOM — and runs continuously inside the client. Serein extensions are the opposite: Rust
compiled to Wasm, invoked one call at a time by the host, with explicitly granted
capabilities, bounded snapshots, and **Apply-reviewed proposals** for every app change.
A port therefore re-expresses each plugin's *behavior* through the extension SDK; where
the SDK withholds a capability, the port either adapts the workflow or is skipped.

Eleven of the eighteen user plugins have dedicated extension ports. The other seven do not
have direct plugin ports; several already have safe native alternatives or constrained
host actions, while others are excluded for privacy, consent, spam or platform-integrity
reasons. The table below records both the alternatives and the remaining limits. All
ports keep upstream's GPL-3.0-or-later terms, pin the source commit in their READMEs,
and request only the capabilities they use.

A follow-up backend expansion adds two preview capabilities — `network`
(host-mediated, origin-scoped, GET-only fetches) and `scheduled`
(rotation ticks) — which unblocks two more upstream workflows:
[repo-cards](repo-cards) (GitHubRepos, previously blocked because plugins had
no network reads) and [activity-rotator](activity-rotator) (the
status-rotation family, previously blocked because ticks could only animate
appearance). See "Backend expansion ports" below; the remaining blockers are
unchanged, because the expansion deliberately grants reads, not uploads,
credentials or bulk Discord REST.

The separate `equicordplugins` and `plugins` trees are tracked by behavior rather than
one-package-per-plugin. Existing native behavior and consent-preserving extension adaptations
count as coverage. The core-tree examples below use EquicordPlus commit
`81419e965380b30c5345c79097a1d9d7d2cbdad5`.

## Ported packages

| Serein package | Upstream plugin | How the behavior was adapted |
| --- | --- | --- |
| [raw-mic](raw-mic) | **BetterMic** (betterMic) | Upstream patches `getUserMedia`/`applyConstraints` to strip Chromium echo cancellation, noise suppression and auto gain. Serein exposes those exact toggles natively, so the port proposes one `set_audio_settings` patch per click (Apply). The 48 kHz/stereo capture preferences have no SDK equivalent. |
| [hardened-messages](hardened-messages) | **HardenedDiscord** | The invisible-character sanitizer runs as a composer tool (Apply-to-draft) and a message tool (proposes `edit_message` for your own text). `blockTypingIndicator` becomes the host's `silent_typing` interface tweak. The Electron/Chromium hardening toggles (fetch firewall, telemetry, gamepad/battery, webviews) have no target in a native client and are documented in the panel instead. |
| [dm-retention](dm-retention) | **AutoDeleteDMs** (autoDeleteDms) | A `message_event` observer records the messages you send in the open conversation; the panel lists due items (snowflake-timestamped ages) and proposes one reviewed `delete_message` at a time. Automatic background deletion, retry queues and per-user override lists cannot exist under the consent model. |
| [message-cleaner](message-cleaner) | **MessageCleaner** | Works on the selected conversation's loaded timeline with upstream's own-message and maximum-age filters, plus a skip list, and proposes deleting the oldest match one Apply at a time. Bulk REST deletion of unloaded history is not possible. |
| [voice-follow](voice-follow) | **FollowUser** (vc-followUser) | *Follow user in voice* in the user context menu stores the target; the panel shows their current channel from the voice roster and proposes `join_voice`. Automatic moves, follow-leave, move-back and full-channel retry would need background call control. |
| [manual-message-forwarder](manual-message-forwarder) | **SendToAllDMs** (sendtoalldms) | Saves up to five explicitly selected, visible one-to-one DMs and proposes forwarding one loaded message through the Preview `ForwardMessage` action. The host requires Apply; this does not enumerate friends, broadcast to all DMs or send arbitrary text in bulk. |
| [user-watchlist](user-watchlist) | **NotifyUserChanges** (vc-notifyUserChanges) | *Notify on changes* in the user context menu builds a watchlist; an `app_event` observer records watched users' voice-channel and status changes into a bounded log shown in the panel. Push notifications (in-app or OS toasts) cannot be raised from event handlers, so the log is the notification surface. |
| [local-system-messages](local-system-messages) | **SpoofSystemV2** (spoofmsgv2) | Upstream dispatches fake boost/Clyde/join/pin/call/system/purchase/AutoMod messages into the message store. The port composes the same system-style wording and adds it through `local_messages`, which the host labels **Only you can see this** — fooling other people is impossible by design. |
| [call-diagnostics](call-diagnostics) | **BetterScreenshare** | The SDK keeps WebRTC statistics (bitrate, codec, RTT, loss) inside the host, so the port shows what `voice_state` does expose — call phase, your camera/share state, the participant roster — and proposes the native camera, screen-share and device-refresh operations. |
| [server-mute-watch](server-mute-watch) | **AutoUnmute** (autoUnmute) | Upstream lifts server mutes through `PATCH /guild-members`. The SDK has no member voice-state moderation action, so the port watches your own `server_muted`/`server_deafened` roster flags and records every change; lifting a mute stays with the server's own controls. |
| [stream-preview-plus](stream-preview-plus) | **WebcamZoom** (webcamZoom) | Zoom, pan, remembered per-user zoom states, the fullscreen viewer and camera pop-outs all manipulate DOM/CSS the plugin never sees. The host's `large_stream_preview` tweak — doubling the stream preview — is the one native behavior in the same spirit, and the port switches it. |

## Backend expansion ports

These two ports use the preview `network` and `scheduled` capabilities added by the
backend expansion, so they require a host built with the fetch continuation and
scheduled-tick support; older hosts reject the capabilities.

| Serein package | Upstream plugin | How the behavior was adapted |
| --- | --- | --- |
| [repo-cards](repo-cards) | **GitHubRepos** (githubRepos) | Upstream patches the profile modal to add a GitHub tab. The port keeps the observable core — a user's public repositories with stars, language and description from `api.github.com` — through the `network` capability: a repo card for a github.com link in the selected message (one fetch) and a username lookup panel (user info, then newest repositories; two chained fetches). Every fetch is a host-mediated GET on the declared `https://api.github.com` origin: no credentials, no redirects, 15-second timeout, 48 KiB text-like body cap; rate limits are reported, not retried. |
| [activity-rotator](activity-rotator) | status-rotation family (statusPresets and friends) | A native demonstration of the `scheduled` capability rather than a port of one plugin: the panel saves an application ID, up to eight activity texts and a 1-1440 minute interval; a completion-paced tick self-throttles through `tick_ms` and rotates the plugin's contributed `rich_presence` entry, persisting the position in `storage`. Publication still follows the account's activity-sharing preference. |

## Native equivalents and extension adaptations

| Serein behavior | Upstream plugin | Coverage and limits |
| --- | --- | --- |
| Composer `@time` suggestions | **BetterTimeMention** (`equicordplugins/betterTimeMention`) | The native timestamp dialog remains available. Signed duration expressions (seconds through weeks, capped at ten years) produce relative timestamps; UTC/GMT fixed-offset wall times produce the next occurrence. The shortcut is replaced only in the unchanged draft. IANA zones and daylight-saving transitions are not inferred. |
| `/sentences` in Offline Composer Tools | **WriteUpperCase** (`equicordplugins/writeUpperCase`) | A user-invoked composer transform capitalizes sentence starts while preserving whitespace and the upstream `http`, `https` and `ok` exclusions. The upstream automatic pre-send hook is intentionally not reproduced. |
| Offline Composer Tools text transforms | **MoreCommands** (`equicordplugins/moreCommands`) | User-invoked `/upper`, `/lower`, `/repeat <count> <text>` and `/uwuify` adapt the offline text transformations; `/reverse`, `/morse` and `/wordcount` are also covered. Repetition is capped at 4096 copies and one eighth of the SDK I/O byte limit. |
| [copy-user-mention](copy-user-mention) | **CopyUserMention** (`equicordplugins/copyUserMention`) | Adds a user context-menu action that proposes copying `<@user_id>` through `clipboard_write`; clipboard reads and message sends are not available. |
| [copy-user-profile-url](copy-user-profile-url) | **CopyUserURLs** (`plugins/copyUserURLs`) | Adds a user context-menu action that proposes copying the fixed profile URL `<https://discord.com/users/{user_id}>`; it does not fetch profiles, navigate, or read clipboard contents. |
| [loaded-pronouns](loaded-pronouns) | **UserMessagesPronouns** (`plugins/userMessagesPronouns`) | Adapts the inline display to an explicit selected-message action that reads pronouns only from the matching channel's already-loaded guild member profile. No message decorations, profile fetches, global profile lookup or third-party service are used. |
| [show-roles-in-chat](show-roles-in-chat) | **ShowRolesInChat** (`equicordplugins/showRolesInChat`) | Adapts the highest-role decoration to an explicit user-menu panel action. It reads role IDs and labels only from matching loaded member details, refuses partial catalogs, missing labels and tied positions, and does not add automatic chat decorations or hide/show settings. |
| [friend-tags](friend-tags) | **FriendTags** (`equicordplugins/friendTags`) | Adds bounded local user tags with user-menu assignment and manual panel browsing. The upstream `&tag` quick-switcher patch is unavailable to extensions; the port neither modifies native search nor resolves or validates friend identities. |
| [manual-message-splitter](manual-message-splitter) | **SplitLargeMessages** (`equicordplugins/splitLargeMessages`) | Splits an explicitly selected draft at useful newline/space boundaries into at most 15 parts; each part stays within 2,000 UTF-16 code units and 4,096 UTF-8 bytes. Each clipboard change is a separate Apply-reviewed proposal, and the user pastes and sends parts manually. The draft is not stored, sent automatically, or allowed to bypass native message limits. |
| [reply-ping-rules](reply-ping-rules) | **NoReplyMention** (`plugins/noReplyMention`) | Requires the Preview `SendReply` action. Stores up to 64 exact user IDs and proposes one reply with a matching author-mention flag after Apply. Unlike upstream, this does not change ordinary reply behavior, intercept sends, inspect roles, or invert Shift; the host's native per-reply mention switch remains available. The selected message IDs are retained only until the proposal is made or canceled. |

## Not ported as plugins: safe alternatives and limits

| Upstream plugin | Safe alternative and remaining limit |
| --- | --- |
| **FakeMuteDeafenCamera** | Serein's native voice controls can mute, deafen and turn the camera off for real. The plugin's false server-facing state is not reproduced; an offline demo could show simulated state only if clearly labeled as simulation. |
| **TokenLoginManager** (tokenLogin) | Native sign-in already accepts a token the owner provides and supports remembered-account switching through the OS credential store. Extensions never receive credentials, so token importing from other apps, copying and exporting are not plugin features. |
| **PasswordManager** (passwordManager) | Serein's OS credential-store integration is only for Serein's own login. A general password/TOTP vault is not exposed to extensions; use a dedicated password manager rather than adding a second secret store to the chat client. |
| **BigFileUpload** (bigFileUpload) | Use Serein's host-mediated attachment picker for files the current account and destination can upload. Extensions receive no file paths or bytes. Third-party uploads and bypassing Discord's file limits are not supported. |
| **SendToAllDMs** (sendtoalldms) | The [Manual Message Forwarder](manual-message-forwarder) offers the safe subset: one loaded message to at most five explicitly selected visible one-to-one DMs, after host Apply. Bulk messaging every friend, arbitrary text broadcasts and automatic sending remain excluded. |
| **AllConnectionsEnabled** (allConnectionsEnabled) | Serein's native profile already displays service-returned connections and validates their public links. The upstream plugin only flips a client-side `enabled` flag and labels those entries “Disabled”; it neither changes Discord settings nor makes the integrations work, so hidden/disabled connections are not forced into the UI. |
| **IgnoreTerms** (vc-ignoreTerms) | Serein keeps terms review in its native flow, where the user must decide. Automatically closing or accepting terms would bypass that consent; a reminder or direct link could help without replacing the user's decision. |
| **ServerMutualFriends** (serverMutualFriends) | Serein's native profile shows the bounded mutual-friend list for one profile. The extension profile contract does not expose that relationship data, and the plugin's bulk scan/export across cached server members is not reproduced. A future aggregate would need a separate native, explicit, bounded and cancellable design—not an extension loop. |

## Verification

From `extensions/`:

```sh
cargo test --workspace --locked          # 165 tests pass (12 new packages + existing)
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked --release --target wasm32-unknown-unknown
```

Packages were produced with `pack.py --license licenses/Equicord-GPL-3.0.txt`; see each
plugin README for its exact command. Native handler tests are not Wasm sandbox or
live-service compatibility evidence; import each package into an offline `--demo` host to
exercise the real sandbox.
