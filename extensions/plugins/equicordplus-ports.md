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

Ten of the eighteen plugins are ported; eight are deliberately not, with the exact SDK
rule that blocks them. All ports keep upstream's GPL-3.0-or-later terms, pin the source
commit in their READMEs, and request only the capabilities they use.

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

## Native equivalents and extension adaptations from core plugin trees

| Serein behavior | Upstream plugin | Coverage and limits |
| --- | --- | --- |
| Composer `@time` suggestions | **BetterTimeMention** (`equicordplugins/betterTimeMention`) | The native timestamp dialog remains available. Signed duration expressions (seconds through weeks, capped at ten years) produce relative timestamps; UTC/GMT fixed-offset wall times produce the next occurrence. The shortcut is replaced only in the unchanged draft. IANA zones and daylight-saving transitions are not inferred. |
| `/sentences` in Offline Composer Tools | **WriteUpperCase** (`equicordplugins/writeUpperCase`) | A user-invoked composer transform capitalizes sentence starts while preserving whitespace and the upstream `http`, `https` and `ok` exclusions. The upstream automatic pre-send hook is intentionally not reproduced. |
| Offline Composer Tools text transforms | **MoreCommands** (`equicordplugins/moreCommands`) | User-invoked `/upper`, `/lower` and `/repeat <count> <text>` adapt the offline text transformations; `/reverse` is also covered. Repetition is capped at 4096 copies and one eighth of the SDK I/O byte limit. |

## Not ported, and why

| Upstream plugin | Blocking SDK rule |
| --- | --- |
| **FakeMuteDeafenCamera** | Sends spoofed `self_mute`/`self_deaf`/`self_video` voice states to the server while locally unmuted. The SDK's `set_voice`, `set_camera` and `join_voice` only control the real local state; there is no way to forge the outgoing voice state. |
| **TokenLoginManager** (tokenLogin) | Imports, validates, copies and exports Discord account tokens. "No SDK capability gives a plugin credentials"; plugin storage "is ordinary local data, not encrypted secret storage". Serein has its own native multi-account authentication. |
| **PasswordManager** (passwordManager) | An encrypted password vault with TOTP codes. Storage must never hold credentials, and plugins cannot run persistent encryption keys. Use a real password manager. |
| **BigFileUpload** (bigFileUpload) | Uploads files beyond Discord's limit to third-party hosts (Catbox, custom endpoints) through a native Node module. Plugins have no file-path or byte access, and the `network` capability is GET reads on user-declared origins only — there is no upload method, and the attachment picker stays host-mediated. |
| **SendToAllDMs** (sendtoalldms) | Mass-DMs every friend. `message_send` targets only the selected accessible conversation, one reviewed proposal at a time — mass DMing is structurally impossible (and its spam risk is why). |
| **AllConnectionsEnabled** (allConnectionsEnabled) | Flips the `enabled` flag on Discord profile connections in the settings UI. Serein does not render Discord profile connections and exposes no connection data or settings surface. |
| **IgnoreTerms** (vc-ignoreTerms) | Auto-closes Discord's new-ToS modal by patching its component. There is no modal patching; Serein handles its own terms flow natively. |
| **ServerMutualFriends** (serverMutualFriends) | Scans cached members and reads per-user mutual-friend counts over REST. The SDK's `request_profile` returns a bounded profile with no mutual-friend counts, and bulk scanning has no equivalent. |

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
