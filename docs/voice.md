# DM and server voice

The standard build implements native audio calls in existing one-to-one and group Discord DMs and guild voice and Stage channels. It uses the owner's existing account, Discord signaling/voice servers, Opus, XChaCha20-Poly1305 RTP-size transport encryption, and DAVE version 1 (with Stage channels also accepting transport-only encryption when Discord negotiates `dave_protocol_version: 0`). There is no bot, project relay, separate account, recording service or webview call UI. **Live Discord interoperability and physical microphone/speaker behavior have not been tested; milestone 4 has not passed.**

```sh
cargo run --locked
cargo run --locked -- --demo  # offline UI; calling/device access disabled
cargo xtask package                     # standard artifact under dist
```

Voice is included in every build without a feature flag. Source builds require CMake for bundled static libopus; Linux needs ALSA development headers. See [platform requirements](platform-support.md) and the [voice adapter README](../crates/discord-voice/README.md) for dependencies, exact resource limits and protocol tests.

## Implemented behavior and limits

Hover over the connection icon in the account card to see the latest voice ping.
Click the icon for the latest and average RTT and a chart of up to 24 recent samples.
RTT measures the existing voice WebSocket heartbeat and matching ACK. Audio packet
loss and end-to-end audio delay are separate measurements. Samples stay in memory
and reset on reconnect or when leaving the call. The synthetic preview is
`cargo run --locked --features demo -- --demo --demo-voice`.

Resizing the DM or group call stage keeps a conversation following the newest message
anchored above its composer on every frame. Reading older messages retains the existing
scroll position instead of forcing the conversation back to the newest message.

Guild voice channels have a chat icon with a **Show chat / Hide chat** tooltip in the channel header.
Chat uses the existing message timeline, composer, drafts and permission checks without
requiring a voice connection. Wide windows place chat beside the stage; narrow windows
show chat in the main area until Hide chat restores the stage. The existing bounded
history/cache and message transports are shared. Normal-account interoperability remains
unofficial and live-unverified. The offline debug check is
`cargo run --locked -p ui --example voice_chat`.

The Audio menu provides saved Microphone gain and Speaker volume controls from 0% to
200%, initially 100%. Reset levels restores both to 100%. Changes apply to the active call
without reopening devices and survive restart/logout through device preferences. Demo edits
remain session-only. Zero silences that signal; values above 100% boost. Microphone gain
above 100% may clip. Speaker volume is applied to call and stream audio before the playback
limiter described below; the microphone test applies it on the audio worker.
These are software levels, not system mixer settings or automatic gain control. Existing mute,
deafen, push-to-talk, permission and encrypted-readiness gates continue taking precedence.
Opening settings or changing a level never starts a call or opens a microphone.

Right-click another participant's voice-row name, avatar, or stage card for
**User volume**, from 0% to 200%, and **Reset volume** (100%). Keyboard users can focus
an avatar/name and press Shift+F10. This changes only that person's voice playback before
mixing; the global speaker level and deafen still apply. Speaking indicators remain based on
the received signal. Screen-share audio has its own mix and is unaffected. Overrides are saved
in device preferences and restored before the first UI frame,
so they carry across calls, device changes, restart and logout. Demo edits remain session-only.
At most 64 custom levels are retained; a full table replaces its first retained entry.
Nothing is sent to Discord. User and stream volume follow the curve of Discord's
`@discordapp/perceptual` package: 0–100% spans −50 to 0 dB and 100–200% adds up to +6 dB, so
200% is about twice the amplitude and 50% is −25 dB. Volume changes glide across one 20 ms
frame instead of stepping. Boosted or simultaneous voices may sum past full scale, so the mixed
call and stream frame passes a peak limiter instead of a per-sample clamp: it looks 1 ms ahead,
keeps every sample under −0.2 dBFS, interpolates gain within each 1 ms block, recovers over
about 80 ms and fades the delayed millisecond out when playback stops. Each frame records who
owns that delayed millisecond, so when a watched stream rekeys, playback drops only that stream's
samples and keeps call audio. Turning stream volume to 0% fades the playing frame out before
the stream stops. Signals that stay below the ceiling pass unchanged apart from the 1 ms delay. Physical listening and native slider
interaction remain unverified.

Guild voice participant menus also offer **Server mute / Server unmute**, **Move to**,
and **Disconnect** when the account has the corresponding channel permissions.
Sidebar participants can be dragged onto another available voice channel; the Move to
menu provides the same action for keyboard users. Source membership and permissions
are checked again before dispatch. Moving requires Move Members in the source and
Connect in the destination; server mute requires Mute Members. These actions use the
existing single outstanding administration request and bounded REST response. Failures
remain visible in the status bar. Live participant state continues to come from Gateway
events; offline fixtures simulate those events locally. Live moderation remains unverified.

Device-free tests cover gain, limiting, volume ramps, invalid PCM, independent live changes and gates. Actual
gain perception, microphone/speaker hardware, native slider interaction and callback latency
remain unverified. Owner-controlled live checks should include 0/100/200% on each control,
Reset levels, mute/deafen/PTT precedence and changing devices while custom levels are selected.

Start calls the selected existing DM; incoming calls require Answer or Decline. One active call is retained while navigating text conversations. Start rings once after Discord voice transport allocation is confirmed; Answer never rings. Required media security readiness (DAVE version 1 group readiness, or transport-only encryption on Stage channels when Discord negotiates `dave_protocol_version: 0`) and native device readiness precede the connected-audio state. An allocation with no endpoint waits within the deadline; incompatible states fail visibly. Hangup closes local audio immediately and sends departure; another call waits for the service's departure acknowledgment. No uncertain ring write or failed main Gateway session automatically starts another call.

The local participant-join cue plays after joining an empty or occupied guild voice channel, joining an existing DM or group call, answering an incoming call, and automatic reconnect/rejoin. Starting a new outgoing DM or group call and Stage channels suppress it. Remote participant join/leave cues remain enabled for DM/group and guild voice calls (where Discord reports a membership change, including after a reconnect/rejoin) and are suppressed in Stage channels. This is a Serein product choice: Discord publishes no official join-cue specification, and live behavior remains unverified. The offline cue check is `cargo run --locked --features demo -- --demo --demo-check-call-cues`.

Before the local voice transport authenticates, own-user voice state frames are
replaceable negotiation candidates: an existing client's state can arrive before the
acknowledgment of this device's Join. Session, token and endpoint changes revise one
bounded candidate. Only validated voice Transport Ready for that exact candidate,
followed by the main Gateway's scoped confirmation acknowledgment, establishes the
local transport session and enables media/ringing. Replacements retire local devices
before trying current credentials, preserve the original 30-second deadline, and do
not send another Join or a hangup. A failed unconfirmed candidate waits for changed
credentials within that same deadline rather than repeatedly retrying it. Timeout,
startup failure or scope loss abandons only this unconfirmed local negotiation;
Gateway acknowledges its release without sending a service hangup. If its bounded
control queue is full, one local release waits for queue space without ending text
signaling; a fresh Join is rejected locally until the release is queued ahead of it.
Stale release commands cannot displace cleanup for the current attempt. A later Join
that encounters the still-full queue fails only that unsent attempt, keeping text
signaling available.

If local transport confirmation cannot enter the bounded control queue, its
channel, attempt and candidate revision accompany a local failure. The desktop
receives it through one fixed-size latest-report watch, independent of the reliable
account event queue and its byte budget. Old-scope reports cannot replace the
current attempt's failure; an older candidate revision cannot replace a newer one.
The watch remains unread until queued reliable signaling is drained, including
replacement candidates or acknowledgments beyond the current frame's event batch.
The original negotiation deadline still bounds local failure under sustained load.
The desktop
consumes it only for the exact current unconfirmed candidate within its original
deadline, then abandons that negotiation through the existing local release path.
Old-candidate failures do not fail a replacement or established call. Text
authentication and signaling remain available.

After confirmation, a different owner session in the same voice channel, or movement
to another non-null channel/guild, clears the local call and closes media without
sending a hangup. A translated informational notice explains the move. Pending
initial ringing is cancelled and queued old ring commands are rejected without
disconnecting text signaling. Join explicitly after local device teardown to take the
call back; no old-client departure acknowledgment is required. This applies to DM and
guild calls. Secrets are bounded, redacted, zeroized and never persisted.

The voice protocol does not document an equality with the main Gateway READY session
ID or identify which physical client generated an own-user state frame. A server-accepted
voice transport establishes only the submitted candidate: if an existing client's
candidate authenticates before this device's newer Join acknowledgment arrives, its
later replacement cannot be proven to be a different physical client's action. The
informational notice describes an invalidated local transport, not verified actor
identity. Synthetic ordering and confirmation transitions are tested; cross-client
live takeover remains unverified.

Opening a one-to-one or group DM also requests its existing call state. An ongoing call shows a
**Call in progress** banner and **Join call**, even after ringing stops or this device leaves.
Join uses the existing connection flow without ringing again; browsing never joins or opens
audio devices. Incoming ringing retains Answer/Decline. Join is disabled while offline or in a voice-unavailable session. Joining or answering another
call asks **Switch calls?** before leaving the current call; turn off **Confirm before switching calls** in Voice settings to switch without asking. Ended/unavailable calls disappear.
This uses the existing unofficial Gateway opcode 13 and CALL_CREATE/UPDATE/DELETE contract,
checked against [discord.py-self's Gateway implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py)
and [call dispatch handling](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py)
on September 11, 2026. Local WebSocket and reducer/UI tests establish the implementation;
discovery of a real existing Discord call remains unverified.

`cargo run --locked -- --demo --demo-existing-call` shows a synthetic
ongoing DM call with no local media session. The preview Join button is deliberately disabled.
For the owner-controlled live gate, leave the peer connected in a private DM call, open that
DM in Serein, wait for the banner, then explicitly Join. Verify no new ring, actual two-way
audio, leaving/rejoining while the peer stays, and disappearance after the peer ends the call.

Mute/deafen, saved input/output selection and focused V push-to-talk are implemented. Remappable voice bindings with a modifier use global native registration when supported; single keys and mouse buttons are watched without being registered on Windows, macOS and X11 (see [platform support](platform-support.md)), and fall back to focused input on Wayland or when neither is available. Push to Talk keeps transmitting for a release delay after the key is let go: 20 ms by default, 0–2,000 ms, matching Discord; while DeepFilterNet runs it adds 20 ms for that suppressor's longer delay (see below). Settings → Keybinds offers **Enable global keybinds**, saved on this device and enabled by default. Turning it off unregisters global voice shortcuts; mute, deafen and push-to-talk still work while Serein is focused, with the existing text-entry guards. While Serein is focused, push-to-talk is disabled while text entry has focus. Push to Mute is unassigned by default; once bound, holding it mutes the microphone during a call and releasing it restores the previous state, and it registers globally like push-to-talk. Like Discord, the default Toggle Mute and Toggle Deafen shortcuts work only while Serein is focused, so they do not take Ctrl/Cmd+Shift+M or D from other apps. Rebinding one, or adding a custom Toggle Mute or Toggle Deafen binding (which may use the same keys as the default), makes it global. Voice and other remappable actions can also use mouse 3, 4 or 5, optionally with modifiers; left and right click cancel recording instead. With global keybinds enabled, voice actions can also use a lone Left or Right Ctrl, Shift or Alt (Option on macOS), recorded when the key is released alone; Ctrl+K still records as a combo. A bound mouse button no longer starts middle-click autoscroll or back/forward navigation. Mouse bindings work while Serein is focused on every platform and, with global keybinds enabled, are polled globally on Windows and macOS; X11 polls only the middle button, and the Wayland portal has no global mouse-button registration. The Keybinds page also lists up to 32 **Custom bindings** that add extra chords to any action, including the four global voice actions. A chord may belong to only one binding, so recording a key or mouse button that is already taken is refused. Devices are initialized only following an explicit call with authenticated empty-room waiting or encrypted readiness, or an explicit local microphone test; no microphone test runs at startup. Acoustic echo cancellation follows the selected input profile; see below for its limits. A microphone that fails to open or start, or reports a fatal callback error, is disabled with a visible warning. The call and speaker playback remain connected, and the client periodically retries microphone setup in the background while selecting another input immediately retries. Transient buffer discontinuities and non-fatal stream glitches do not disable the microphone. Ordinary silence never does either: a microphone that is open but delivers no callbacks stays open. Selected speaker failures can fall back to the default output; an unusable output can still fail the call.

One-to-one DM calls accept only their expected peer. Group DM calls hold up to 64 people. Server calls with DAVE version 1 hold up to 4,096, the bound of their encryption group, and the interface lists at most 512 of them (rooms this large are covered by synthetic tests only). Transport-only Stage calls ignore the participant roster and have no such cap. At most 63 voices are decoded at once, each with independent bounded decoder/jitter state and mixed mono playback: a decoder opens on a speaker's first packet and passes to someone else once its speaker has been quiet for 200 ms. Voices past that, and cameras past the 16-source video cap, stay undecoded without ending the call. Non-Stage calls and streams accept only DAVE version 1; encryption downgrades and group identities outside the authenticated participant roster fail closed. Stage channels and Stage Go Live streams require XChaCha20-Poly1305 RTP-size transport encryption and accept DAVE version 1 when offered, or fall back to transport-only encryption (`dave_protocol_version: 0`, hiding the E2EE privacy code) while keeping bounded speaker/video decoder caps; non-Stage channels never fall back. Recording is unsupported. Outgoing screen sharing and macOS camera support is described below. Voice WebSocket resumption has a finite retry budget; an established call can then attempt bounded rejoining after media failure. A resumable main Gateway disconnect preserves the call; a fresh Gateway session invalidates it. Exhausted recovery requires an explicit new call. Voice credentials, ephemeral DAVE identities and audio stay in bounded session memory. The displayed privacy code applies to the current group epoch; identities are not remembered across calls. Comparing codes does not establish long-term identity verification or text-message encryption.

Gateway-provided voice endpoints are bounded to 256 bytes after trimming. The transport accepts
bare authorities, `wss://` URLs and scheme-relative authorities, preserving any WebSocket path
before adding protocol version 8. The parsed host must remain a subdomain of `discord.media`;
insecure schemes, user information, supplied queries/fragments, backslashes and embedded ASCII
whitespace/control characters are rejected. This is parser compatibility, not evidence that a
particular allocation or live call succeeded.

## Group DM calls

Connected one-to-one and group DM stages also show recipients who have not joined,
with **Ringing…** or **Not in call** status rather than an invented microphone state.
Right-click an absent recipient's avatar to **Stop ringing** that recipient or
**Ring again** after ringing has stopped. These explicit actions target one current
recipient of the joined call; they never join a conversation or start media.
The initial call still rings only once after transport allocation. Recipient write
failures remain visible in the stage while the call continues; no uncertain write
automatically retries. Leaving, changing calls, disconnecting, and changes to DM
membership cancel the one pending recipient write. Guild calls have no ringing
controls. This uses the existing unofficial normal-user call HTTP routes; synthetic
tests do not establish live Discord acceptance.

Existing group conversations expose the same Start/Answer/Decline/Join controls, call stage,
mute/deafen, audio device and gain controls, focused push-to-talk, noise suppression,
privacy code, camera, screen sharing and stream viewing as one-to-one calls. Opening the
conversation only requests call presence. Starting a new call rings the group once; joining
or answering an existing call does not ring again. Group avatars identify incoming calls.
The shared grid fits the participant tiles in the stage while text chat remains available.

Group membership uses the authenticated voice-server roster and the existing DAVE transition
validation, rather than pinning the first recipient as a one-to-one peer. Call metadata admits
only this account and known group recipients, rejects duplicate participants, and is bounded
to 64 participants per call. Recipient removal drops stale participant/watch UI state; removal
of this account closes local media and revokes subsequent call actions.

The offline debug command is `cargo run --locked -p serein --example group_call`.
Group signaling remains unofficial and live-unverified. For owner-controlled verification,
repeat the one-to-one gate below in a private group whose participating clients the owner
controls, including simultaneous speech, additions/removals, ringing/decline/join, camera,
sharing/viewing, last-peer departure/rejoin, and removal of this account. This local `!fast`
implementation pass does not establish production readiness or physical media behavior.

## Protocol classification

| Area | Evidence / classification | Verification here |
|---|---|---|
| DM entry, incoming call events and ringing | [discord.py-self Gateway](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py), [dispatch](https://github.com/dolfies/discord.py-self/blob/master/discord/state.py), [HTTP](https://github.com/dolfies/discord.py-self/blob/master/discord/http.py): unofficial normal-user behavior | Real local WebSocket op13/op4 join/leave and local HTTP ring/decline tests; no Discord call |
| Voice WebSocket, UDP discovery, RTP and codec negotiation | [Discord voice documentation](https://docs.discord.com/developers/topics/voice-connections): documented transport, not an approval of normal-user clients | Synthetic loopback voice event loop, authenticated RTP and Opus tests |
| Required end-to-end encryption | [Discord DAVE protocol](https://daveprotocol.com/): documented; [Davey](https://github.com/Snazzah/davey): unofficial implementation, not an independent security-audit claim | Synthetic two-party MLS/DAVE exchange, tamper/replay rejection and encrypted audio across local sockets |
| Microphone, playback, resampling and devices | CPAL/native platform APIs | Device-free capture/resampling tests only; physical audio and permission dialogs unverified |

The [compatibility matrix](discord-compatibility.md) distinguishes this from restricted OAuth/RPC capabilities. No OAuth voice grant or bot connection substitutes for the user's session.

## Owner-controlled live gate

Run only when the owner explicitly elects to test and controls both sides of a private one-to-one DM. Ordinary tests/CI never access Discord or audio devices. Do not put credentials in chat, command-line arguments, screenshots, fixtures or reports.

1. Build `cargo run --locked`. Complete the [normal-user text gate](authentication.md) with the owner's Serein session and an official Discord client. Prefer Serein's own official-login webview; do not extract another application's credential.
2. With headphones on both sides, open the existing private DM and deliberately select Start. Verify that the official client rings, Answer there, and wait for encrypted audio readiness. Compare the displayed current-epoch privacy codes where available. If login, transport, DAVE or permissions fail, record the redacted failure and stop that attempt; do not bypass it.
3. Speak short test phrases in both directions. Confirm intelligibility, latency and absence of unexpected echo. A connected label, participant list or socket handshake alone is not success. Check mute, deafen, focused V press/release, focus loss and navigation to another text conversation.
4. Hang up and verify both clients leave, microphone access ends and another call can start after departure acknowledgment. Reverse direction: call from the official client, test Decline, then a separate Answer. Confirm there is no automatic answer or retry.
5. Deliberately test selected device changes/loss, network interruption and bounded resume, logout during a call, normal exit and repeated join/leave. Check audio-device/task cleanup and retained memory. An abrupt process exit still needs real service departure and platform-cleanup verification.
6. Record date, OS/hardware/build features, which cases passed, redacted failures and measured resource use. Do not retain voices or private conversation contents. Record only observed behavior in the task PR description; Windows, macOS and Linux require separate physical tests.

Until actual two-way official-client audio and the relevant encryption/teardown cases pass, the release voice gate remains blocked. Offline encrypted transport tests are useful implementation evidence, not that gate.


## Server channel workflow and live gate

Select an existing server voice channel to inspect its roster, then explicitly Join. Browsing alone never opens media devices. Participant rows show names/avatars and separate mute/deafen states; the connected channel shows elapsed local connection time. Mute/deafen, audio settings and Leave remain available while reading other channels. Server-enforced mute/deafen cannot be overridden locally. To switch rooms, select the next room and Join, then confirm **Switch call** (or turn the confirmation off in Voice settings to switch without the prompt). The current call closes immediately; the new call waits for the matching service departure acknowledgment and local audio teardown. Cancelling keeps the current call. The pending switch expires after 12 seconds and is cancelled on disconnect, account change or lost target access; it never retries automatically. A rejected/full/inaccessible room fails visibly after the bounded allocation deadline.

An authenticated empty room displays “Connected · waiting for others”; audio devices open for local microphone detection, respecting mute, deafen, push-to-talk and SPEAK permission. Captured audio is consumed locally while alone; transmission waits until another participant joins and DAVE is secured. The client does not transmit unencrypted microphone audio to make an empty room appear connected. A server move or changed voice endpoint/session requires an explicit rejoin. A resumable main Gateway disconnect preserves the call; a fresh Gateway session invalidates it. The roster is session-only, bounded to 16,384 entries and 6 MiB, and is cleared on fresh login/resync and relevant access invalidation; during a resumable disconnect it is labeled last-known until missed events replay. Missing user details use a fallback identity rather than fetching a whole guild directory.

Hovering a participant marked LIVE opens a compact still preview when Discord supplies one.
**Watch Stream** joins that voice channel when no call is active, then starts the existing
receive-only stream path after the call connects. Starting to watch also opens that channel's
stage with the share enlarged, so the stream is visible instead of playing behind another
conversation. The preview card keeps its anchor while the image loads, and the preview frame
itself is a watch target with a hover label. Your own live share is labelled “You’re streaming”
with its action disabled. Multiple live participants in the same channel keep independent cards,
and moving the pointer into a card keeps it open. It never silently switches an active call;
hidden or unavailable previews remain explicit. The preview request requires current roster
state plus VIEW_CHANNEL and CONNECT. This normal-user route remains unofficial and live-unverified.

`cargo run --locked -- --demo --demo-voice` shows a separately labeled synthetic roster/call scene, including long names and mute/deafen states. It cannot connect, ring, or access devices. The ordinary `--demo` fixture remains the before/after comparison scenario.

For live verification, the owner must explicitly enable `voice` and control a private guild voice channel and the participating official clients. In addition to the DM gate above: join empty then add two official-client participants; verify actual intelligible audio in every direction and simultaneous speech; exercise encrypted joins/leaves and the last peer leaving/rejoining; check self mute/deafen, server mute/deafen, denied Connect/Speak, full room, deliberate switching, a server move/disconnect and voice region migration; verify devices/keys/tasks are released on Leave/logout/exit. Never record participants or publish private account/channel data. None of these live outcomes is established by the synthetic roster screenshot.

Permission-aware continuation: known VIEW_CHANNEL and CONNECT are required for guild joining;
SPEAK is required before initial or sustained microphone capture, and missing/denied USE_VAD
requires enabled, focused, held push-to-talk. A listen-only join stays muted. Lost CONNECT
ends the active call; merely regaining access never rejoins. The failed-call state remains
visible after Gateway disconnect. These gates are covered by offline permission and
device-free capture tests; owner-operated live permission changes/audio remain unverified.


## Connection and playback recovery

Default-device polling and microphone retries reuse the audio host that opened the
active streams. In particular, the one-second poll no longer creates a new
PulseAudio connection and reactor thread. A failed default-device lookup leaves
healthy streams running; only a successfully identified different default triggers
a switch. Explicit selections and inputs that are not open skip default lookup.
Actual stream failure still uses bounded recovery and creates a replacement host.
This addresses a device-restart path consistent with issue #569's repeated audio
resets; the reporter's Linux/PipeWire call still requires a live retest.

A call that never opened audio retries its devices for about six seconds before it
reports a failure, so a device that is briefly invalidated — a headset reconnecting, a
monitor waking — no longer ends the call. The retry window is measured on the worker
itself: interface wake-ups for unrelated settings cannot shorten it.

On Linux the default voice input uses CPAL's PulseAudio backend, including
PipeWire's PulseAudio service. If it is unavailable, the default microphone
stays closed instead of falling back to ALSA. A user-selected ALSA input can
still open hardware directly. Muting, deafening or becoming listen-only
immediately gates microphone audio and queues the Linux capture stream for
cleanup off the playback worker. A replacement microphone and call shutdown
both wait for cleanup to finish. CPAL 0.18.2 joins its PulseAudio record timing
thread during cleanup. If the service stays connected without replying to
`GetRecordLatency`, the wait has no deadline and physical release can remain
pending until a reply or disconnect. Short push-to-talk and push-to-mute gates
keep the stream warm. No microphone permission is inferred from the camera portal.

Serein runs at most one shared microphone discovery and one default-source lookup
at a time across calls and previews. Hanging up aborts the call transport and
requests playback stop. Call shutdown signals completion only after its lookups
and capture cleanup finish. CPAL 0.18.2 has no cancellation or response deadline
for the source query, so another call can remain blocked until the server replies
or disconnects. CPAL also bounds the wait to create a PulseAudio host to two
seconds, but its internal authentication thread can outlive that timeout.

A capture stream is retired for recovery only by the device itself. A backend may stop delivering
capture callbacks without the device being gone, so a gap in the callbacks never closes
the stream. Real loss arrives through the backend's error callback
(`DeviceNotAvailable`, `StreamInvalidated`), which still reopens the device. Measured on
Windows 11 26H2 with cpal 0.18.2, `Host::default_input_device()` plus `Device::id()`
raises no capability-access entry, while opening and dropping a capture stream within a
few milliseconds does. The one-second default-device poll therefore does not blink the
microphone privacy indicator and stays, because the PulseAudio backend does not follow
the system default on its own.

A voice-server crash (WebSocket close 4015) uses the existing two-attempt resume budget,
retaining the UDP connection, acknowledged signaling cursor and encrypted group. Terminal
closes, including 4014, still require an explicit new call. Bounded proposals arriving before
DAVE has a local group are ignored as required by its initial-group procedure; established
groups retain strict proposal validation and no early proposal enables audio.

Device readiness belongs to the current device configuration. A rapid encryption pause while
devices are opening invalidates old readiness even when both events reach one UI frame;
late readiness cannot mark the call connected. Once opened, devices stay open across a brief
rekey while callbacks are silenced and old PCM is discarded.

A watched screen share keeps its separate transport during these call rekeys and voice
resumption. Another participant leaving no longer sends Stop Watching just because the
call briefly leaves the connected phase. Explicit Stop Watching, the streamer's departure,
call failure and a changed call/account still close the view. Synthetic lifecycle coverage
does not establish live Discord behavior.

In an active private call, a screen-share announcement may arrive ahead of its participant's
voice state. The reducer holds that announcement until the participant appears in the call
snapshot or an individual voice-state update. A stop or call teardown clears the pending
announcement.

Received short Opus packets are combined into the normal 20 ms playback frame. The encoded
reorder queue remains bounded to eight packets per speaker; a full queue starts playout early
instead of overflowing while waiting for its usual two-tick startup delay.

These behaviors have synthetic regression coverage. Physical devices and Discord calls still
require the owner-operated live gate above.

Denied SPEAK now opens playback without selecting or initializing a microphone. Regaining
SPEAK prepares input under the current encryption and mute/PTT gates; mute/PTT alone does not
reopen devices. Lost VIEW_CHANNEL drops the stored roster and hides participant rows, including
when no call is active; late updates cannot repopulate an inaccessible channel.


For both Go Live sending and viewing, UDP discovery retries on the same socket
at most once per second while waiting for a reply. The handshake retains its
eight-second discovery deadline. Calls and streams ignore unrelated datagrams,
malformed replies and replies for another SSRC while waiting. Ignoring a packet
neither selects a transport nor extends the deadline.

## Voice media through a SOCKS5 proxy (December 7, 2026)

When Settings > Network routes Serein through a SOCKS5 proxy (Custom Proxy or
Cloudflare WARP), voice and stream media now follow it. The TCP paths had taken
the loopback relay's HTTP CONNECT tunnels since #1287, but those cannot carry
UDP, so RTP and DTLS stayed direct and still exposed the local address.

The media path now opens its own RFC 1928 UDP ASSOCIATE association with the
same proxy and credentials. The request names the voice server's endpoint as its
destination, so a restrictive relay can limit the association to Discord while a
permissive relay ignores it, and every
datagram carries the standard SOCKS5 UDP header naming the Discord server as its
destination. Received datagrams are de-framed and accepted only from that
server's endpoint; anything else is skipped. The TCP control connection is held
open for the association's lifetime, dropping it releases the association, and a
proxy that closes it early fails the call with an explicit error. The setup
shares the TCP paths' connect deadline, and a relay that names itself with a
hostname has that name resolved within it.

A proxy whose relay rejects UDP ASSOCIATE (reply code 7) fails the call with an
explicit error instead of silently leaking a direct path, matching the routing
rule that a proxy mode must not fall back to direct dialing. HTTP(S) proxies and
the DPI bypass cannot carry UDP at all, so those routes keep binding media
directly, exactly as before. Switching settings mid-call keeps the association a
call already holds, like every other established connection.

## Stream lag and viewer timeouts (October 3, 2026)

Discord identifies error 2012 as a [video viewer timeout](https://support.discord.com/hc/en-us/articles/30952914470807-Discord-Audio-and-Video-Error-Codes-Troubleshooting-Guide),
which does not identify whether capture, encoding, forwarding or viewer decoding failed.
The Linux-focused code audit corrected these reproducible failures:

- Call, camera and stream UDP writes never wait for socket capacity. A congested
  socket drops the current datagram; continuous send errors retain the existing
  ten-second failure policy. Signaling, audio ticks and feedback can keep running.
- An established stream that loses DAVE transition execution or its new group
  response gets a 30-second recovery deadline. Heartbeat acknowledgments cannot
  keep a stalled rekey waiting forever. Authenticated sole-member waiting remains
  unlimited; a pending transition is not treated as idle waiting.
- Audio resumes at the nearest buffered packet after three concealment packets,
  preserving valid successors across larger loss bursts and sequence wraparound.
  A call tick delayed by at least 80 ms discards old decoded audio, as stream
  playback already did.
- The Linux native video decoder admits at most four compressed access units /
  8,650,752 bytes before the native pipeline. Overflow enters the existing keyframe
  recovery path. GStreamer older than 1.20 uses the bounded software fallback.

Offline checks reproduce the old lost recovery packets, uncapped native queue,
indefinite rekey wait and successful fixed behavior. They do not establish that
Linux-to-official-client error 2012 is resolved. Native portal/GPU behavior and
physical or live media still require owner-controlled verification. A large
keyframe at a very low feedback bitrate can still take seconds to drain; the
current controller does not adapt resolution or implement sender-clock A/V sync.
Use the existing opt-in diagnostics on a deliberate failed attempt to distinguish
capture stalls, decoder failures, loss and transport timing before changing those
policies. No automatic capture, account test or diagnostic logging was added.

## Diagnosing a call that never opens audio

Windows call playback uses the selected speaker's default shared-mode mix format,
with the existing resampler converting 48 kHz call audio when needed. This avoids
choosing a converted format solely by enumeration order. Speaker-open errors
distinguish busy, disconnected, unsupported-format and permission failures when
the audio backend identifies them. This fast local change still needs a retry on
an affected Windows device; it does not establish that every reported failure is fixed.

Call UDP discovery resends the request on the same socket once per second while
waiting for a reply. It stops on the first valid response or at the existing
eight-second discovery deadline. The optional diagnostic log records when the
voice transport is ready and the specific error if its unconfirmed negotiation fails.

Call progress distinguishes requesting allocation, connecting to the voice server, checking the
UDP network path, securing audio, and opening audio devices. Negotiation errors identify the
missing server Hello/Ready, transport key, DAVE group or transition execution. These are bounded,
static status messages; no identifiers, tokens, audio or raw signaling are logged.

Audio-device opening has a 20-second deadline after encrypted readiness, including device changes.
If a system device API stalls, local audio is disabled and departure is requested. The existing
worker must retire before another call can open devices; a driver that never returns can require
restarting Serein. The watchdog cannot forcibly cancel an operating-system driver call.

The outgoing DAVE key-package encoding was corrected to match reference implementations; see
[the adapter's source comparison](../crates/discord-voice/README.md#key-package-interoperability-correction).
Actual two-way audio still requires the owner-operated test above.

## Investigating high CPU during a call

Failed calls show their first safe failure reason, with a **Copy failure reason**
button, in both the sidebar and call stage. The reason remains until the call is
dismissed, including after departure acknowledgments or a later gateway disconnect.
Audio/transport worker failures use a separate fixed slot so a full progress queue
cannot discard the cause. Copying includes only the failure text, not participants,
channel identifiers, credentials or media. The timing summaries below do not explain
a terminal failure; copy the failed-call reason as well when troubleshooting.
`cargo run --locked -p serein -- --demo --demo-voice-failed` previews a synthetic
failure and checks that subsequent cleanup/progress events retain its original reason.

Set `SEREIN_VOICE_DIAGNOSTICS=1` before launching Serein to get aggregate voice
timings on stderr every five seconds and a best-effort final summary on teardown. A
recovery wait is sliced so a report that comes due during it is still published on time.
`StreamSend` reports the active screen encoder; `Transport` reports camera encoding
and call video decoding; `StreamReceive` reports its own video decoding. Values are
`hardware`, `software`, `mixed` for simultaneously active backends, or `unknown`
when no backend is active. A fallback replaces the hardware indication with software.
On macOS, live VideoToolbox sessions require hardware acceleration; failures use
the software fallback after keyframe recovery.
For example, launch an already-built macOS app from a terminal:

```sh
SEREIN_VOICE_DIAGNOSTICS=1 SEREIN_FRAME_DIAGNOSTICS=1 /Applications/Serein.app/Contents/MacOS/serein 2> serein-voice.log
```

On Windows PowerShell, set `$env:SEREIN_VOICE_DIAGNOSTICS="1"` and
`$env:SEREIN_FRAME_DIAGNOSTICS="1"`, then launch `serein.exe 2> serein-voice.log`.
On Linux, use the same environment assignments as macOS with the installed executable.
Quit an already-running instance first. Join/leave the call yourself; diagnostics never
enable capture, join a call or send media. Quit normally to obtain the existing UI frame
summary. Remove the environment variables to disable diagnostics on the next launch.

Each voice stage reports `[calls, total_us, max_us]` over `window_ms`:
`echo_render` processes speaker reference; `echo_capture` includes the selected microphone
processing; `noise` isolates RNNoise or DeepFilterNet inference within `echo_capture`
(WebRTC suppression remains inside the combined processor timing);
`encode` includes Opus and outgoing encryption; `mix` includes remote Opus decoding; `receive` measures accepted packet decryption/queueing.
`noise_frames` identifies capture frames processed with suppression enabled.
Audio `wakes` counts worker iterations; Transport `wakes` counts 20 ms timer ticks.
`resets` counts AEC resets from mute transitions or callback overruns; `drops` counts
full capture/playback worker queues; `stalls` counts transport gaps of at least 80 ms.
Stage timings exclude device callbacks, socket waits, device opening and UI rendering.
These are elapsed times, including scheduler preemption, **not process CPU percentages**.
`debug=true` identifies a build with debug assertions. Development builds optimize the
Sonora echo-processing crates, RNNoise (`nnnoiseless` and its FFT chain), DeepFilterNet
(`deepfilternet`) and libopus
while keeping application code unoptimized and debuggable; release builds remain the reference for overall performance. Rebuild and
restart to apply this change. Compare speaking, muted and noise-suppression-on/off windows to narrow
the cause; UI frame diagnostics help identify excessive rendering separately.

Audio reports also carry `capture:` counters for every capture-stream transition, so a
blinking Windows microphone indicator can be traced to its cause instead of a guess:
`opened` (a pair or a microphone-only reopen), `call_ended`, `revision` (device selection,
readiness or permission changed), `default_changed`, `device_error` (a device reported a
fatal error and the pair was rebuilt), `microphone_error` (the microphone alone was
retired), `open_failed` (a pair or microphone-only attempt failed) and
`microphone_discarded` (a failed attempt had already opened the microphone and dropped it
again). `capture_errors:` splits
the fatal backend kinds into `not_available`, `invalidated`, `busy` and `other`. A window
without transitions omits both sections. The counters are fixed-size; no device name,
path or media enters the report.

Logging is off by default. Fixed numeric reports go through an eight-slot queue to a
separate writer; media workers never wait for stderr. Output stops after 8,192 reports
or 8 MiB per process, shared by all calls, so restart for another capture. A full queue
drops summaries. No IDs, device names, endpoints, keys, audio or signaling payloads
are logged; upstream cryptographic tracing remains disabled. These reports create no file of their
own; the separate opt-in diagnostic log in Settings writes a bounded local file and is described in
[the storage policy](storage-policy.md#opt-in-diagnostic-log). Shell redirection is owner-managed and
may include unrelated framework logs.
The device-free check is `cargo run --locked -p discord-voice --example voice_diagnostics`.
On Linux, build with workspace feature unification (`cargo build --locked --workspace --examples`),
then run `target/debug/examples/voice_diagnostics`; the package alone lacks winit platform features.
Instrumentation alone does not establish the cause of a reported CPU spike or a speedup.

## Acoustic echo cancellation

When enabled by the input profile, Sonora 0.2.0 (a Rust port of WebRTC AEC3) runs on
the audio worker, before denoising, microphone gain and Opus encoding. It uses mixed
speaker output after software volume and resampling, including silence on
underrun/deafen, as the echo reference. Devices and encryption changes recreate
the processor; mute transitions and dropped callback frames reset its history.
Echo cancellation can be changed independently in Custom and is bypassed in Studio.
No SDK account, model downloads or additional device access are needed.
Optional digital automatic gain control follows denoising, with a maximum 20 dB gain;
it never changes system microphone gain. Krisp SDK embedding requires a
[commercial license](https://sdk-docs.krisp.ai/docs/licensing-information).

The device-free debug command is `cargo run --locked -p discord-voice --example echo`.
It checks synthetic delayed/reflected echo reduction and preservation of a local
signal. It does not establish real-room quality or Discord interoperability.
AEC needs time to adapt after resets. Bluetooth latency, separate device clocks,
very loud/clipped speakers, simultaneous speech and non-48 kHz hardware need
owner-operated listening checks. The existing linear resampling fallback remains.

## macOS microphone permission

Before opening a microphone for an explicitly joined, secured call, Serein checks
AVFoundation authorization and requests access if undecided. Denied/restricted
access produces a visible error directing the owner to System Settings > Privacy
& Security > Microphone. The worker waits at most 20 seconds, checks call/device
cancellation while waiting, and never opens input after an obsolete grant.
Listen-only calls do not request microphone access. Windows/Linux are unchanged.

Voice-enabled macOS executables embed the same Info.plist used by the packaged
app, including NSMicrophoneUsageDescription, so cargo-run builds also supply the
required explanation. Terminal-launched builds can have permission attributed to
the launching terminal; an existing denial must be changed by the owner in macOS
settings. Restart a rebuilt app before retrying. Actual prompt/capture behavior
still requires the owner-operated check; a successful build is not that check.

## Microphone packet pacing

Outgoing audio preserves callback batches in order instead of retaining only
the newest frame each network tick. One 20 ms lookahead frame smooths normal
callback/worker scheduling variation. Mute, deafen, encryption pauses and a
transport stall of at least 80 ms discard queued capture rather than replaying
stale speech. The existing eight-frame capture channel plus lookahead retains
at most nine frames (34,560 PCM bytes). This adds 20 ms of intentional buffering.
The offline echo example also checks alternating two-frame/no-frame arrivals
and mute/stall flushing; physical cutout resolution still needs a listening check.

Speaking indicators use post-processing outgoing microphone audio and each remote
participant's decoded playout audio. In Voice Activity mode, local activity follows the
configured sensitivity, or −70 dBFS for an open microphone; remote activity retains its
display-only −45 dBFS threshold. Both hold for 200 ms. These detect sound, not speech.
While Push to Talk is held and the microphone is eligible to transmit, the local indicator
also lights immediately, even in silence, like the official client. It follows the
effective transmission state, so the existing release delay keeps it lit until
transmission ends and mute, deafen, server mute/deafen, missing SPEAK, push-to-mute, an
unavailable microphone or an inactive call keep it off. This is local presentation only:
it generates no synthetic audio; remote participant indicators stay audio-based.
The outgoing speaking notification (voice WebSocket opcode 5) follows the same local
activity and its 200 ms hold instead of the presence of microphone frames (December 11,
2026); the silence packets after capture stops are unchanged. Before, the first microphone
frame set it and only a frame gap cleared it, so an open microphone or a noise
floor inside the sensitivity gate's 3 dB release margin kept other participants' rings
green in silence. Held Push to Talk keeps it set while the key is held and frames still
arrive, as the official client does in silence. With a sensitivity gate that closes in
silence no frame is sent and nothing is announced; the local ring's held-key override above
stays local. Whether an official client clears a stale notification on its own is
live-unverified. Activity snapshots contain at most 64 IDs (512 bytes), update at most
ten times per second, and replace the previous value rather than queueing UI events.
Mute, deafen, permission and call lifecycle gates hide ineligible activity, including
while alone.

## Input profiles and noise suppression

Voice & Video settings offers three saved profiles:

- **Voice Isolation:** automatic noise suppression, AEC3 echo cancellation, digital
  automatic gain control (maximum 20 dB), and −55 dBFS input sensitivity.
- **Studio:** bypasses processing and sensitivity gating. Manual gain, mute, deafen,
  push-to-talk and permission/security gates still apply.
- **Custom:** Automatic, Off, RNNoise, WebRTC or DeepFilterNet (WebRTC, DeepFilterNet and
  Automatic with four suppression strengths);
  independent echo cancellation and automatic gain controls; and optional manual
  sensitivity from −80 to 0 dBFS. The gate uses 3 dB hysteresis, a 200 ms release
  hold and a 5 ms ramp. This controls transmitted audio, not just the speaking glow.

Switching profiles retains Custom settings; editing a preset starts from its visible
values. Saved preferences without a profile migrate to Custom with their prior
RNNoise/Off choice, echo cancellation enabled, and gain control/sensitivity gating off.

The worker processes AEC/WebRTC suppression, then optional RNNoise or DeepFilterNet,
then digital automatic gain, manual gain, the local meter, and sensitivity gating.
Calls and microphone preview share this path; playback audio is not denoised.
No DSP runs in rendering or native audio callbacks. Settings replace one fixed-size
worker snapshot and do not add a queue. Native PCM queues remain eight frames each.

RNNoise uses bundled nnnoiseless 0.5.2. DeepFilterNet runs the DeepFilterNet3 model
(48 kHz, 10 ms hops) in `crates/deepfilternet`, a plain-Rust port of the reference
real-time path with the model weights embedded in the executable. Like the reference
command line's −15/35/35 dB stage thresholds, it runs both decoder stages on every frame.
Its strength caps the
attenuation at 12 dB (Low) or 24 dB (Moderate), runs the full model (High, the default)
or adds the model's post-filter, which attenuates very noisy sections further (Very
high). Its STFT overlap and two look-ahead frames delay the microphone by 30 ms, compared
with 10 ms for RNNoise. Selecting it decodes nothing: the worker builds about 150 KB of
state in place, and the first frames page the weights in from the executable. Mute,
device and security resets clear its look-ahead and recurrent history in place.

Automatic, the Voice Isolation choice and the default, runs DeepFilterNet and times every
10 ms hop on the worker. When the last fifty hops add up to more than 150 ms (3 ms each on
average, 30% of real time), with no single hop counted for more than 10 ms, RNNoise takes
over from the next hop. Of the 80 ms of input kept for this, it warms up on the older
60 ms and queues the newest 20 ms, so it continues two hops behind, where DeepFilterNet's
delayed output left off. No captured audio is skipped, and the 30 ms delay stays until
the next reset or until RNNoise stops. Hops from before a capture pause of more
than a second (mute, push-to-talk) no longer count; the short restart after an overrun
keeps them. The decision lasts until the suppression choice changes or the call or
microphone test ends, so a busy device does not switch back and forth; Voice & Video
settings then says that RNNoise is active and hides the strength, which RNNoise does not
have. The timing is elapsed time, so load from other programs counts too. Nothing about
it is stored, and the kept input is cleared on every reset.
While DeepFilterNet runs, by choice or under Automatic, push-to-talk transmits 20 ms past
its release delay: the audio leaving the suppressor then is still from before the release
delay ended. Once Automatic has moved to RNNoise the extra 20 ms no longer applies. Saved
Custom choices, including RNNoise from
older versions, are unchanged. These
processors keep bounded session state,
with no audio recordings or remote processing. Quality, CPU cost, physical latency and
cross-platform behavior require owner-operated checks; this local implementation does
not establish production readiness or superiority over Discord's processing.

## Screen sharing

In a connected call, select **Share your screen**, choose a display/window, then a resolution and frame rate, cursor visibility and optional **Share system audio**, then select **Share screen**. The screen button changes to **Stop sharing** while starting/sharing; it also remains available in the compact call controls. Call microphone controls remain independent. The choices stop at what Discord lists for the account and the server: 720p at 30 fps, 720p at 60 fps in a server with Boost level 1, 1080p at 60 fps from level 2 or with Nitro Classic, and 2160p or Source at 60 fps with Nitro. Nitro Basic raises private calls to 1080p at 60 fps. If the limit drops below the selected quality during the private preview, the dialog returns to the choices. A share that is already running keeps its quality. A sustained frame rate is not guaranteed.

Starting this device's share plays Discord's screen-share cue. Selecting **Stop sharing** plays the stop cue. Ending the share by leaving the call or logging out does not. The single screen-share sound switch governs both cues.

Within that limit, the quality row offers these choices, smallest first: 480p (854×480), 720p (1280×720), 1080p (1920×1080), 1440p (2560×1440), 2160p (3840×2160), and Source. A preset is an upper bound: a source that fits inside it keeps its native size, rounded down to even pixels, and is never upscaled; a larger source is scaled into the preset. Source is the native size, limited to 3840×2160. The Linux portal picks its display only after Share, so the choice is sent as a bound and the capture worker narrows it to the picked stream's pixel size. The portal's optional `size` is only a first guess, because it is in logical coordinates and xdg-desktop-portal-hyprland omits it; the `pipewiresrc` negotiated caps decide, and the worker reopens the same encoder at the fitted size. A shared window that is resized is re-fitted once its new size holds for 500 ms, so a smaller window is not upscaled. An encoder that fails on the provisional bound before the size is known is retried at the fitted size rather than skipped. Other sources of unknown size (the macOS picker, the X11 desktop without XRandR) keep 1080p, 720p, and 480p without Source. Frame rate is 15, 30, or 60. 90 and 120 are not offered, because no Discord plan includes them.

Target bitrate is 2 Mbps at 480p, 4 Mbps at 720p, and 8 Mbps at 1080p for 15 and 30 fps. 60 fps doubles that, with a ceiling of 16 Mbps. Above 1080p the 8 Mbps base scales with pixel count, up to 12 Mbps before the frame-rate multiplier; 2160p uses a 16 Mbps base. Encoder support for these sizes depends on the installed hardware and plugins, and the software fallback costs substantially more CPU.

On Windows, the screen encoder reuses up to three workers for BGRA color conversion.
The encoder thread converts the last band and waits for the others before handing over
the picture.

On Windows, set `SEREIN_SCREEN_MAX_BITRATE_KBPS` before starting Serein (for example,
`4000` for 4 Mbps) to lower the screen-share bitrate target at the selected resolution
and frame rate. Values from 250 through 16000 are accepted and can only lower the
selected preset. Transport feedback can reduce the target further. This setting
limits the encoder target, so bursts and protocol overhead can exceed the value.

Capture uses macOS 14+ ScreenCaptureKit, Windows Graphics Capture, or Windows DXGI Desktop Duplication. On macOS,
Share Screen offers the native `SCContentSharingPicker` to choose one display or
window. Source discovery only advertises that choice; it does not enumerate private
window titles, request screen-recording permission or open the picker. The owner
confirms quality/audio, then explicitly shares to open the system picker. Cancel,
call teardown and a two-minute choice deadline stop the pending request; no source
is silently selected or retried. Legacy direct display/window filters retain their
existing screen-recording permission requirements. When audio is enabled for a
window, ScreenCaptureKit captures its owning application's audio, which may include
other windows in that application; this is not isolation of one window's audio.
Serein's own playback remains excluded. No microphone is captured by screen sharing.
The native picker has not been opened during synthetic verification.

Windows 11 builds that expose the "Screenshots and screen recording" privacy page can
deny programmatic capture to an application until the owner allows it there. Starting a
share asks Windows for that consent where the platform exposes it; a refusal names the
setting in the share dialog and the diagnostic log records the reason. The Windows
permission applies to the exact executable path, so a build run from a new folder can be
refused even when an installed copy was already allowed.

Source discovery alone does not start streaming. Closing or minimizing a selected source may pause frames or end capture, according to the native API. Windows accepts source dimensions up to 7680×4320 and scales a picture over the 3840×2160 sharing budget into the selected quality as it captures it, so a display above 4K, a window spanning two displays, or a 4K window whose border and title bar push its rectangle past the budget still shares. Changes to screen-server metadata, lost video permission, leaving the call and logout stop sharing. The sender never starts itself after reconnection.

Windows capture requests border removal through Windows Graphics Capture (`IsBorderRequired`)
when supported (Windows 11 / build 20348+). On older Windows 10 builds where Windows reports
`IsBorderRequired` as unsupported, display shares use the DXGI Desktop Duplication API
(`IDXGIOutputDuplication`), capturing the selected monitor without the yellow capture border.
DXGI omits the hardware cursor when cursor capture is off (OS software-rendered cursors, such as
pointer trails, remain part of the desktop surface). If the capability check fails or DXGI
duplication cannot initialize for that display (for example on hybrid-GPU setups that disallow
cross-adapter duplication, indirect displays, or Remote Desktop), Serein falls back to Windows
Graphics Capture automatically. Window shares continue to use Windows Graphics Capture so
overlapping windows are never exposed, and therefore retain the system's default capture border
on Windows 10 builds without `IsBorderRequired`.

Linux uses the desktop ScreenCast portal and PipeWire. Share Screen opens the system
screen/window picker after the quality dialog; source discovery never opens that picker.
The default is 720p30. In a COSMIC session the worker reads the DRM vendor of the installed
GPUs and tries the copy-based mode for that vendor first — VA-API with `videoconvertscale`
on Intel and AMD, NVENC with CPU scaling on NVIDIA — then its zero-copy variant, the other
vendor's modes, the legacy `vaapih264enc` path, and finally the OpenH264 software encoder.
A hybrid system prefers VA-API because the compositor usually renders on the integrated GPU.
The copy has to lead there because xdg-desktop-portal-cosmic offers only DMA-BUF with a
tiled or compressed modifier: importing those straight into `vapostproc` or EGL fails to
negotiate, and that portal then stops delivering pictures to every later attempt on the same
session, which appeared as a permanently black share. Other desktops keep the zero-copy
order, so they pay neither the copy nor the risk. The call stage identifies the active
encoder and software fallback.
On Niri, portal frames receive pipeline running-time timestamps before frame-rate
filtering. This handles Niri 26.04's constant presentation timestamps, which otherwise
freeze the preview and prevent video from reaching a viewer who joins later. Detection
uses the colon-separated `XDG_CURRENT_DESKTOP` list; other desktops retain their source
timestamps and all existing hardware/software encoder choices remain available.
Synthetic coverage reproduces the timestamp failure; native/live delivery still needs
verification. Run the offline regression without capturing a desktop or joining a call:

```sh
cargo build --locked -p discord-voice -p platform --features winit/wayland --example linux_screen
target/debug/examples/linux_screen
target/debug/examples/linux_screen --niri-timestamps
```

Capture pipelines run on GStreamer's monotonic system clock rather than the clock
pipewiresrc offers. With xdg-desktop-portal-hyprland 1.4.1 that PipeWire clock was observed
never to advance (zero graph ticks), so GStreamer held every picture after the first: the
preview froze and the portal repeatedly renegotiated for buffers. That portal also sent no
pixel aspect, so the first caps filter prefers square pixels instead of letting pipewiresrc
fixate the scaler's range to 1/2147483647. Neither tee branch requests a fixed framerate
upstream any more: `videorate` bounds both branches with `max-rate` and a presentation-time
gate drops pictures closer than the selected interval (max-rate alone does not guarantee the
rate when negotiated output remains variable), because a fixed rate in the scaler caps
propagates upstream into pipewiresrc's PipeWire offers and fails to intersect producers
advertising a variable rate (`framerate 0/1` plus `maxFramerate`). PipeWire can leave
duration unset for such streams while GStreamer 1.24's variable-rate drop-only path requires
a nonzero duration, so the pipeline fills missing durations with the selected frame interval
before both `videorate` elements without changing caps negotiation. The GL mixer fixates a
variable input rate to 25 fps unless its caps carry a rate, so the NVIDIA path rewrites a
variable rate downstream of `videorate` to the selected rate while fixed-rate sources keep
their own. The detected
GPU's own encoder/import mode also goes first everywhere, since a failed first negotiation
can leave the portal stream unable to renegotiate. Producers that only offer DMA-BUF with a
mandatory modifier are served by the vendor zero-copy import where the driver enumerates
that modifier, and otherwise by an OpenGL-import software fallback (`glupload` into the
bundled OpenH264 encoder); the pure CPU-copy chains only offer system-memory formats and
cannot intersect such producers. These retries require the portal to keep the approved
stream usable after an earlier failed negotiation; if it closes the session, a fresh
approved capture is required. Live Niri 26.04 capture (NVIDIA and Intel reports) remains
unverified pending reporter retests. Synthetic
tests reproduce the clock and pixel-aspect failures. One live call on CachyOS with Hyprland
0.57.0 and an NVIDIA RTX 3070 stayed smooth for local and remote viewers; GNOME, KDE, other
wlroots compositors, VA-API and X11 remain untested with the system clock.

GPU buffers stay native where driver/plugin
negotiation permits; zero-copy is not guaranteed, especially across GPUs. Local preview
matches the shared picture size and the chosen frame rate. It pauses when the window is unfocused, minimized, or showing another channel, and the tile then shows a paused-preview message. Focusing that window again shows the retained frame without waiting for another capture event.
The system picker requires a ScreenCast-capable portal backend. Native X11 sessions
also offer each monitor reported by XRandR, plus all monitors together, using
GStreamer's `ximagesrc` (Good plugins) cropped to the monitor. Without XRandR the only
choice is “Entire X11 desktop · all monitors · no portal”. These share a monitor or the
whole desktop, not an individual window, and skip the NVENC mode that shares a GL
picture with the preview; cancelling or failing the portal never selects it automatically. The existing
7680×4320 source caps and bounded encoding/preview queues apply. Native X11 capture
remains unverified. AV1/H.265 sending is not included.

The legacy fallback requires an available `vaapih264enc` from GStreamer VAAPI;
`vapostproc` alone does not supply it. Upstream deleted `gstreamer-vaapi` in June 2025 and
replaced it with the `va` plugin's `vah264enc`, so the legacy mode only helps older
installs. It uploads CPU-scaled NV12 frames to the
hardware encoder, so some CPU use remains expected. No legacy plugin or driver is
installed automatically. Missing or failing encoders continue through the existing
fallback sequence. Haswell/i965 encoding and live Discord delivery remain unverified.
On a Linux machine with that encoder, run
`cargo run --locked -p discord-voice --example linux_screen -- --legacy-vaapi`
to check synthetic preview, readiness gating and a decodable H.264 keyframe with
inline parameter sets, without joining a call or capturing a screen or microphone.
The check fails if the legacy encoder cannot start; it does not silently use software.

Quitting while a screen share or camera is running drops workers that are still closing
their encoders. Serein waits up to five seconds for them before the process exits,
because NVIDIA's libnvcuvid exit handler crashes or deadlocks if `exit()` runs during an
NVENC teardown. A deadlocked client used to keep the single-instance socket, so later
launches exited silently. The socket is now released when shutdown begins. On an NVIDIA
GPU with `nvh264enc`, `target/debug/examples/linux_screen --nvenc-exit` quits during a
synthetic NVENC share after waiting for the teardown. Adding `--no-wait` exits during the
teardown and reproduces the crash (driver 615.78.08 on an RTX 3070); nothing is captured
and no call is joined.

System audio defaults off on Linux and Windows. It shares other applications' playback,
even when sharing one window, and excludes Serein's own audio, including call playback
and watched streams. Exclusion happens at capture on the sender: a viewer cannot remove
their voice once another sender has mixed it into stream audio. Other apps' notifications
and audio remain included. macOS retains ScreenCaptureKit's current-process exclusion.

Linux captures individual playback streams through PulseAudio's per-stream monitor API,
also implemented by PipeWire's PulseAudio server. It excludes Serein and streams whose
application identity cannot be established. A PipeWire-proxied stream reports the daemon as
its process, so Serein's own CPAL playback is recognised by the process ID in its client
name. It never falls back to a whole-output monitor or microphone. The ScreenCast portal
grants video only; audio uses the existing desktop audio access, including Flatpak's
PulseAudio socket permission. A separate bounded worker handles discovery, capture and
mixing outside video encoding and rendering. No applications are moved between outputs and
no virtual device is installed.

Windows uses native process loopback. Sharing a window captures only that window's
application; Store app windows belong to ApplicationFrameHost, so they capture like a screen
instead. The rest of this paragraph is about sharing a screen. On build 20348+ one capture uses
`PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE`, excluding Serein and its child
processes across outputs. Older Windows 10 builds capture each application's audio session
with `PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE`, skipping Serein, its children and
its ancestors, and mix the results; no exclude attempt is made on those builds, so audio starts
as soon as the sessions are listed. Playing applications are captured first and idle ones start
once those are up, and one may take the lane of an idle one when all 16 are in use.
Applications are activated in parallel, so one that is slow to start does not delay the others,
and a lane that receives nothing for four seconds while its application is playing is restarted.
Failed isolation reports an audio error that
names the Windows error code when there is one; so do a process list that cannot be read in
full, audio sessions that cannot be inspected, worker threads that cannot be created, and
capture of every playing application failing for eight seconds (45 when Windows only reports
a timeout) with none working. Idle or access-denied
applications and a single lane that restarts while others work are not failures.
With diagnostics on, the mixer reports 10 ms chunks the stream could not take as `drops`,
apart from per-application lane writes. Turn audio off to share video alone. There is no whole-output fallback. Neither adapter records to disk.

Native contracts: [PulseAudio per-stream monitoring](https://www.freedesktop.org/wiki/Software/PulseAudio/Documentation/Developer/Clients/WritingVolumeControlUIs/)
and [Microsoft process-loopback capture](https://learn.microsoft.com/en-us/samples/microsoft/windows-classic-samples/applicationloopbackaudio-sample/).

Both feed the existing stream RTC connection with 48 kHz stereo Opus at 128 kbps and
DAVE/transport encryption, independently of microphone mute. Capture output is gated
by secure readiness. The transport keeps at most 100 ms pending, sends one 20 ms frame
per tick, and clears queued/pending PCM on encryption transitions or a 100 ms stall.
Capture buffers carry their encryption generation; late buffers from an earlier
generation are discarded even if a pause and restart happen between worker iterations.
Stop sharing and call teardown release audio together with the screen capture.

The offline debug command is `cargo run --offline --locked -p discord-voice --example linux_screen`.
It compiles the actual portal/pipeline/worker modules on Linux with GStreamer,
checks pre-cancellation without D-Bus, and exercises synthetic preview, the secure-readiness
gate, stereo audio, bounded slow-consumer behavior, oversized-buffer rejection and software
H.264. It never captures a desktop or opens an audio device. Native Linux portal interaction,
VA-API/NVENC, package installation, performance and Discord viewing remain unverified.
Windows process exclusion, Linux application selection and actual remote sound still
require owner-controlled tests; synthetic samples do not establish those outcomes.
Use two clients with headphones, enable audio on the sender, play another app and speak
from the viewer: the app should be audible without the viewer's voice returning in the
stream. Repeat while starting/stopping apps, changing outputs, rekeying and stopping sharing.

## Previewing and changing a share

See the [screen sharing report audit](screen-sharing-audit.md) for reproduction checks and platform limits.

Choose a source, review the audio scope and select **Private preview**. No
stream request goes out before confirmation. Smooth motion selects 720p at
60 fps when the limit allows it. Clear text selects the highest offered resolution at 30 fps. The
individual resolution and frame rate controls can override either preset.

Use the gear on the current share to preview a replacement. The current
external window stays live when both captures can run together. For a desktop
share, macOS system picker or Linux portal, Serein pauses the old capture first
so the shared display cannot show the private preview. The sender
stops sharing audio and sends black frames while the microphone retains
its call settings. If black-frame encoding fails, the share stays paused
without sending video. Viewers may still see the last delivered picture.
Cancelling leaves that pause in effect. Resume opens the
picker again. Confirm a new preview or stop sharing.

On Windows, direct capture tests the replacement encoder on the first private
frame before showing the preview. If startup fails, the current share keeps
running. The test output is discarded. The stream menu also offers master
mute and volume for all watched streams alongside the individual stream level,
including in fullscreen.

On macOS before 15.2, Serein uses the explicit source list to avoid a picker
bridge lookup of unavailable filter properties. This path may require screen
recording access. See [audio selection limits](platform-support.md#screen-share-audio)
in the platform notes. Native switching and Discord behavior are
unverified until tested on the relevant system in a controlled call.

If no displayable picture arrives within 30 seconds of a watched stream first becoming secured, the viewer ends that watch and frees its slot for another attempt. Rekeying preserves the original deadline.

The native demo (`cargo run --locked -p serein -- --demo --demo-voice`) exposes a synthetic picker without OS source discovery or capture. Live screen sharing requires the same owner-controlled login gate as voice testing. See [compatibility and limits](discord-compatibility.md#outgoing-screen-sharing--september-11-2026).

## Camera in calls (macOS, Windows and Linux)

### Windows hardware encoder contracts

Camera and screen sharing use the same Media Foundation hardware encoder. Forced
keyframes use an unsigned `VT_UI4` value, as required by
[`CODECAPI_AVEncVideoForceKeyFrame`](https://learn.microsoft.com/en-us/windows/win32/medfound/codecapi-avencvideoforcekeyframe).
An encoder that rejects a differently typed control causes software fallback.

Rate control is peak-constrained VBR (peak 1.5× the mean, a 250 ms buffer, a
quality-leaning speed preset), not CBR. On an RX 6800 XT, AMD's MFT in CBR padded
every picture to exactly bitrate ÷ fps with filler NAL units, ignored the buffer size,
and sent a periodic IDR of about 240 KB at the 720p30 4 Mbps preset. That is roughly
half a second of the target rate in one picture. Without RTX every reported loss
forces a keyframe (at most every 500 ms), so oversized IDRs on a link already full of
filler can keep the pacer busy with IDRs. That matches a user report of about 5 fps
with block artifacts on that card; the live effect is unverified. The same synthetic 720p30 desktop
now averages about 0.7 Mbps with no filler. Screen sharing refreshes with a periodic
IDR only every 10 seconds; viewers request keyframes on join and on loss. The camera
keeps its periodic IDR cadence. Encoders that reject a control keep their defaults.
`cargo test --release -p discord-voice hardware_encoder_sends_no_filler -- --ignored`
checks the local hardware encoder for filler data and unrequested IDRs.

The MFT's [`cbSize`](https://learn.microsoft.com/en-us/windows/win32/api/mftransform/ns-mftransform-mft_output_stream_info)
is its minimum output-buffer capacity, not the compressed sample length. Caller-owned
output allocations may use up to the larger of one bounded 32-bit raw picture and
the existing encoded-frame cap. The actual sample length is still checked against
the original camera/screen-share encoded-frame limit before it is copied or sent.
Encoders that provide their own samples do not require a caller-owned output allocation.
Synthetic native-buffer tests cover these contracts without opening an encoder or
capture device; hardware acceptance and live Discord delivery remain unverified.

### Camera capture and delivery

The voice build can send a native camera after an explicit camera-on click in a
connected DM or guild call. The camera button remains available in narrow call controls.
A local preview replaces your avatar in both DM and guild call tiles, including when
you are alone or the participant roster has not arrived. Camera and screen-share
controls are available in the connected, waiting-for-others state.
Permission/device errors appear in the call stage.
Guild camera use requires STREAM permission. Camera-off, permission loss, call failure,
leave and logout stop capture. Peer join/leave rekeys preserve an enabled local camera;
outgoing media remains disabled until DAVE is ready, or — on an eligible Stage
channel negotiating transport-only encryption — until transport security is
ready. A transport reconnection stops
capture and requires another click. A resumable disconnect from the main Gateway preserves
the local camera preview for an established call; new camera activation still requires a
connected Gateway. Demo mode never requests camera or microphone access.

An explicitly started screen share also shows a separate local tile while alone.
The worker retains at most one RGBA preview at the captured picture size, which is the
source size unless the source is over the 3840×2160 budget and is scaled into the selected
quality, up to 3840×2160
(33,177,600 bytes), updated at the chosen frame rate while the preview is showing, plus the bounded UI
texture and upload copy. Color conversion runs on the capture worker and does not
shrink the picture. Native raw-frame limits still apply; encoding and network
transmission wait for secure media readiness.
Stop, source failure, permission loss, leaving and logout release the preview.
These paths have synthetic coverage; native camera/screen capture and live Discord
viewing still require owner-operated validation.

Native capture prefers the closest supported size to the 1280×720 encoder, with
a 1280×720 input ceiling (DirectShow preserves its existing 1920×1080 fallback).
macOS and Windows rank native modes by dimension
distance, then distance from the selected 15 or 30 fps; macOS explicitly locks the device format
and supported frame duration; AVFoundation aspect fitting preserves nonmatching
native ratios with black bars before the callback. Windows drivers without
frame-rate metadata retain their bounded fallback and rank after known rates at
the same resolution. Linux probes each candidate with its effective
V4L2 interval before ranking it and reapplies the selected interval after the final
format change. Drivers without interval metadata rank last at the same resolution.
Capture is converted to 1280×720 (other aspect ratios keep black bars), capped at the
selected 15 or 30 encoded frames/second, encoded on a worker with a 2.5 Mbit/s target (not
a measured bandwidth guarantee). The capture rate gate keeps a schedule
that advances one interval per admitted picture and admits a picture up to a quarter
interval before its slot, decided on arrival before decoding. A device at the selected rate
is therefore not halved by delivery jitter, while faster devices average at most that rate;
a schedule more than one interval behind restarts, so pauses never allow a burst. The
periodic IDR comes every four seconds at either rate. The worker prefers the platform
hardware H.264 encoder, the same VideoToolbox and Media Foundation encoders screen sharing
uses, and VA-API or NVENC through a private GStreamer pipeline on Linux. OpenH264 remains
the fallback when no hardware encoder is available and when one fails mid-capture, which
switches the remaining capture to software rather than ending it. Every path requests the
Baseline profile and codes predicted pictures between IDRs, which are periodic (every four
seconds) or requested. Each IDR carries its parameter sets. macOS retains one pending
BGRA frame (3,686,400 bytes). Windows validates each native buffer against a 6,635,520-byte
ceiling (including row padding), requests one source buffer and queues at most one
2,764,800-byte RGB frame. Linux requests two mapped buffers, accepts at most four of
4 MiB each, and decodes YUYV or MJPEG on the worker with a 4 MiB JPEG allocation limit.
One RGB preview, one encoded frame (256 KiB), up to four encoded frames waiting for the
voice transport (it drains at most four per 20 ms tick), and at most 464 RTP packets are retained; a new frame is queued only
while fewer than 160 packets wait, and the transport sends at most three camera packets
every 2 ms. Every encoded picture is numbered. The transport sends a predicted picture
only when it directly follows the last one sent; any gap (a full channel or backlog, a
flush mid-frame, camera off, a voice resume, or any DAVE rekey or group change such as
a participant joining) drops pictures until the next IDR and asks the encoder for one,
at most every 300 ms; DAVE transitions, group changes and resumes ask immediately and
clear that limit, so the first predicted picture rejected once sending resumes asks again. RTCP PLI or NACK for the camera SSRC also requests
an IDR, at most twice a second; the camera sender has no RTX history. In DAVE sessions, H264 frame encryption precedes RTP fragmentation and the existing
authenticated UDP transport; transport-only Stage sessions packetize H264
directly over that transport. No camera recording or cache is created; the codec is included on supported platforms.

Video SSRC assignment, H264 selection and opcode 12 announcements follow the
[public interoperability implementation](https://github.com/dank074/Discord-video-stream/blob/master/src/client/voice/BaseMediaConnection.ts)
(checked September 11, 2026); these normal-user video extensions remain unofficial and
live-unverified. The camera sender has no adaptive
bitrate or RTP retransmission. Physical
permission/device behavior, delivery to the official client and network-loss performance
require the owner-controlled live gate; an offline launch does not establish those results.

While a call can decode video, Serein acknowledges incoming camera video the same way it
acknowledges watched streams: one authenticated RTCP reception report per second for the
video sources that have sent packets (an empty report before any have, so
`receiver_reports_sent` counts reports, not received video), and at most two transport-wide arrival-feedback reports every
100 ms for authenticated media carrying the transport sequence extension. Sender reports
received in the call only update reception-report timing. Serein still generates no REMB
or claimed available bitrate. Without this feedback, an official macOS client sending
1280×720 camera video lowered its bitrate from about 1.8 Mbit/s to about 0.13 Mbit/s
within 15 seconds; with it, the same call held about 2.34 Mbit/s at 30 fps for a minute
(owner test, November 8, 2026). Diagnostics count these reports in `receiver_reports_sent`
and `twcc_received/sent/reported/missing/discarded`, and authenticated call video and RTX
datagrams, counted before RTX restoration, in `video_rtp_bytes/bps`.

Windows, macOS and Linux expose a camera picker in Voice & Video settings and beside both call
camera controls. Discovery runs on a worker without starting capture. macOS uses AVFoundation device
discovery and resolves the Sonoma external and Continuity Camera types only when present. On Ventura
it falls back to the legacy external camera type. Linux reads sysfs labels and node metadata for up to 64 V4L2 entries
without opening them. A direct device can still fail capability checks at start. Up to
32 device IDs (4 KiB each) and names (256 bytes each) are retained. The selected
ID is session-local. Refresh discovers added/removed devices; a missing selected
device is reported rather than silently opening another camera. Changing selection
stops active capture and requires another camera-on click. The camera settings menu
also offers **15 fps** and **30 fps**, defaulting to 30 for each session. Changing
the rate during a call restarts camera capture at the selected rate; changing it
during a local preview stops that preview.

Voice & Video also offers an explicit **Preview camera / Stop preview** control outside
calls. It reuses the bounded camera worker and latest-frame texture; frames have no
network sender and are never recorded. Closing the voice settings page, changing
camera, joining a call, logout, or an error stops the preview. During a camera-enabled
call, settings show the existing call preview. Demo mode never opens a camera.
Physical capture and native permission behavior still require owner verification.

Media Foundation selects a native mode at or below 1280×720 and uses its
video processor to resize/convert to 1280×720 RGB32.
DirectShow discovery/capture additionally covers virtual cameras such as OBS and
NVIDIA Broadcast, which may not appear in Media Foundation enumeration.
Its native input is limited to 1920×1080, converted to RGB24 and fitted into
1280×720 with aspect-preserving nearest-neighbor scaling and black bars. It retains
one callback frame (at most 8,294,400 bytes) and validates the negotiated input
allocator against eight buffers of at most that size each. Vendor-driver and
upstream decoder allocations remain separate from those application limits.
Default selection falls back to DirectShow when Media Foundation lists no devices.
Allow desktop camera access in Windows
Settings > Privacy & security > Camera; Windows N may require the Media Feature
Pack. On Linux the default camera requests [Camera portal access](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Camera.html)
after a camera-on or preview gesture. The desktop may remember permission.
GStreamer's PipeWire source uses the returned restricted connection and one
queued RGB frame. A denied, cancelled or unavailable portal never opens a
device node. The desktop needs a PipeWire camera, the Camera portal and the
GStreamer PipeWire, conversion and app plugins.

Explicitly selecting a V4L2 path uses direct capture and can occupy that
device exclusively. It requires permission to the selected node and supports
progressive single-plane YUYV/MJPEG. Both paths limit input to 1280×720 and
fit the picture to a 1280×720 RGB frame. The portal path accepts raw video only.
The device-free format-selection check is
`cargo run --locked -p discord-voice --example camera_format`; native negotiation
and performance still require owner-operated hardware validation.

Frame waits time out after five seconds without a usable frame; stop is checked at
most every 100 ms while waiting. Native driver initialization/teardown has no hard
deadline. The process-wide worker slot stays occupied until cleanup finishes so rapid
toggles cannot accumulate blocked capture workers. Native driver/codec allocations
are separate from application queue limits and are not a measured whole-process bound.

Windows uses the documented [asynchronous source reader](https://learn.microsoft.com/en-us/windows/win32/medfound/using-the-source-reader-in-asynchronous-mode)
and [bounded 2D buffer locking](https://learn.microsoft.com/en-us/windows/win32/api/mfobjects/nf-mfobjects-imf2dbuffer2-lock2dsize).
The virtual-camera fallback uses the documented DirectShow
[device enumerator](https://learn.microsoft.com/en-us/windows/win32/directshow/selecting-a-capture-device)
and [sample grabber](https://learn.microsoft.com/en-us/windows/win32/directshow/using-the-sample-grabber).
Linux follows the kernel's [V4L2 capture interface](https://www.kernel.org/doc/html/latest/userspace-api/media/v4l/capture.c.html).
Both feed the existing camera transport; no Discord wire behavior changed in this extension.

### Screen-share audio diagnostics

The existing opt-in `SEREIN_VOICE_DIAGNOSTICS=1` reporter now also emits `StreamSend`
and `StreamReceive` summaries. `StreamSend` encode calls count captured 20 ms audio
frames encoded, encrypted and sent. `StreamReceive` receive calls count accepted
DAVE audio packets; mix calls count decoded frames offered to the parent call's output.
StreamReceive drops count audio/video DAVE decryption failures or a full playback/
decoder handoff queue. `video_send` counts complete encrypted H.264 frames sent;
`video_receive` counts decrypted frames accepted by the decoder queue, not displayed frames.
Each stream report also counts ticks with the transport key, DAVE ready, group ready,
pending transition, waiting, announced, capture ready and audio enabled flags set,
plus audio chunks observed in the capture queue before draining. These distinguish
closed security gates, missing capture data and active outbound video. Tick counts
reset every report; receiver capture-ready and queued-audio counts are always zero.
Windows also emits `ScreenAudio`: `capture_read` counts successful native buffer reads,
`capture_queue` counts chunks handed to the stream, `stalls` counts 50-ms event
timeouts, and `drops` counts packets rejected by the ready/epoch/queue gates. Initial
start and epoch restarts emit bounded checkpoints before/after the native calls;
`capture_restart` counts completed starts/restarts, while `resets` counts attempted
epoch restarts. This separates missing wakeups, empty native buffers and blocked
restart calls without logging audio. Dropped packets before stream readiness are expected.
On an encryption epoch change, Windows recreates the process-loopback client instead
of restarting it with Stop/Reset/Start. Each client's captured audio retains its original
epoch until disposal, so queued samples cannot cross the encryption transition.
Zero sender encode calls means no PCM reached the secure sender; sender activity with
zero receiver receive calls narrows the failure to forwarding, mapping or decryption.
Successful receives/mixes with no sound narrows it to silent source PCM or parent
playback/device gates. These counts do not prove audible sound and do not contain PCM,
participant IDs, credentials or signaling contents. The existing eight-report queue and
8,192-report / 8-MiB process-lifetime limits still apply. Enable it on both endpoints
only for the owner's deliberate test, then disable it after collecting the summaries.

### Incoming stream recovery and pacing

Linux Go Live viewers additionally offer receive-only AV1 ahead of HEVC/H.264 after the
installed GStreamer `av1parse`, ranked decoder and bounded pipeline initialize. Sending
and cameras remain H.264; other platforms do not advertise AV1. Signaling uses `AV1`
(accepting the `AV1X` session alias), with advertised payloads 105/106 for video/RTX;
existing H.264 101/102 and HEVC 103/104 assignments are preserved. These assignments
belong to our offer, not fixed Discord protocol constants. Discord interoperability
remains unofficial. The October 24 owner test confirms sustained AV1 1440p60
playback. Reception supports up to 4K60; live 4K60 testing remains pending.

AV1 follows the [AOM RTP format v1.0.0](https://aomediacodec.github.io/av1-rtp-spec/v1.0.0.html):
aggregation and fragmentation retain the final size-less OBU needed by DAVE. After DAVE
authentication, Main-profile sequence headers are checked for 8/10-bit non-monochrome
4:2:0 and the shared UHD surface bound before native submission. Single spatial-layer
streams are accepted; temporal IDs are retained. New decoders require an inline sequence
header and a shown keyframe. Plaintext OBUs receive explicit lengths for GStreamer's
[OBU stream parser](https://gstreamer.freedesktop.org/documentation/videoparsersbad/av1parse.html).
TU-aligned native buffers additionally start with an empty temporal delimiter OBU.
RTP senders normally omit that OBU; it is restored only after DAVE authentication,
without changing authenticated wire framing or duplicating an existing leading delimiter.
The two-byte delimiter remains inside the existing AU byte bound.
Neither RTP nor codec syntax can bypass transport/DAVE or keyframe gates. AU size,
packet repair, playback queues and presentation tags retain their existing bounds.
Each RTP packet has at most 64 OBU elements and each frame at most 256 OBUs. Reassembly
uses two buffers, each capped at the 2 MiB + 64 KiB AU bound; fragment capacity above
256 KiB is released at frame reset. Decoder normalization temporarily retains at most
one additional bounded AU on the worker. No new dependency, recording or bandwidth
estimate is introduced. Codec preference does not promise a particular delivered bitrate.
Numeric `av1_packets`, `av1_frames` and `session_av1` distinguish admitted packets,
decrypted frames and outgoing session-selection announcements, as for HEVC/H.264.

Live H.264/H.265 reception accepts up to 4K (3840×2160), including 1440p and portrait/ultrawide
pictures within the same pixel and per-side bounds. The original 1080p cap was introduced
with the first RGBA receiver (`b0f57be`); its history identifies a frame-allocation bound,
not a demonstrated decoder or protocol limit. Live output now uses native planar YUV and
GPU conversion. Inline attachment playback and sending presets keep their own existing
limits. Native decoder availability and throughput still depend on the installed hardware
and plugins; larger received dimensions do not promise 4K60 on every machine.
The decoded display byte ceiling grows to 128 MiB, allocated on demand, so eight UHD YUV
pictures plus the latest picture fit. The eight-pending-picture limit, encoded access-unit
and packet/reorder limits, decoder age budget and A/V clocks are unchanged.

Linux Go Live viewers offer receive-only H.265 ahead of H.264 when GStreamer has
`h265parse` and a ranked HEVC decoder that can initialize. The bounded pipeline is
probed on a worker before advertising support; other platforms and stream senders
retain H.264. Codec selection and opcode 14 updates follow the
[public native receiver](https://github.com/dolfies/discord-native-voice/blob/master/discord/ext/native_voice/client.py)
and [session signaling implementation](https://github.com/dolfies/discord.py-self/blob/master/discord/gateway.py);
these remain unofficial interoperability behavior, requiring an owner-operated live test.

HEVC reassembly implements RFC 7798 single NAL, aggregation and fragmentation packets
for a single layer without DONL, as used by WebRTC. Transport authentication precedes
packet routing; DAVE authentication precedes NAL inspection and native decoding. Keyframe detection recognizes IRAP types 16–21; a new
HEVC decoder requires VPS/SPS/PPS with a recovery picture. SPS dimensions and bit depth
are checked before native submission (8/10-bit 4:2:0, at most 3840×2160 visible pixels within a 3840-pixel square,
with bounded coding-block padding). Incoming codec selection uses each authenticated
packet's advertised payload assignment independently per source. The session description's
`video_codec` is an outgoing selection and does not filter received formats. Forward primary
packets changing a source's codec discard that source's partial packets, retire its decoder
and pending video, and require a keyframe. Late packets/RTX from the previous codec cannot
switch it back. Session opcode 14 alone does not discard received video. Audio timing and
unrelated sources are preserved.
The existing RTP/RTX repair, byte/item bounds, decoded picture layout and presentation
tags apply to both codecs. Camera signaling/codec selection and all video encoding remain
unchanged; incoming cameras share the live decoder dimension bound.
Numeric `h264_packets`/`h265_packets` and `h264_frames`/`h265_frames` counters distinguish
transport packets from decrypted access units. `session_h264`/`session_h265` count outgoing
selection announcements; rejected payloads and source codec changes are counted separately.
No media or source identifiers are logged. This adds no receiver bandwidth estimator or bitrate promise.

Watched streams also acknowledge observed transport-wide sequence numbers using
WebRTC RTPFB/FMT=15 arrival feedback. The native one-byte RTP extension-5 mapping is
[unofficial](https://github.com/discord-userdoccers/discord-userdoccers/blob/master/pages/topics/voice-connections.mdx#native-rtp-header-extensions);
only the authenticated `0xBEDE` profile with one unambiguous two-byte value enables
feedback. Missing, malformed or unknown extension formats do not invent a sequence.
The [transport-wide feedback format](https://datatracker.ietf.org/doc/html/draft-holmer-rmcat-transport-wide-cc-extensions-01)
reports actual arrival times in 250 µs units, including signed deltas for reordering,
sequence gaps and wrap. The sender/SFU retains congestion-control decisions; Serein
generates neither REMB nor a claimed available bitrate.

This viewer-only feedback runs after secure readiness/announcement, across authenticated
media, RTX and payload-96 probes on the same RTC transport. Probes never enter DAVE or
media decoders. History holds at most 2,048 optional timestamps (32 KiB), for at most
one second before reporting; large sequence jumps/idle restarts retire old history.
At most two reports of 256 statuses are sent every 100 ms. Each encrypted datagram
is at most 628 bytes, below the 1,200-byte transport target. Already reported late
packets are ignored; later RTX carries its own transport sequence. No packet payload,
source ID or sequence value is logged. `twcc_received/sent/reported/missing/discarded`
count extensions, reports, received/missing statuses and discarded history slots.
`video_rtp_bytes/bps` counts authenticated video datagrams including headers, encryption,
padding and RTX, before source routing; `probe_packets/bytes` counts probes separately.
These complement complete decrypted `encoded_bytes/bps`, not physical/display quality.
The owner test records active feedback and sustained playback; feedback acceptance and
its causal effect on received bitrate have not been isolated.

Watched streams send authenticated RTCP reception reports every second and preserve
source RTP timestamps through reassembly. Incoming video can repair missing packets
across picture boundaries through announced RTX pairs and Generic NACKs; ordered input
has no intentional holdback. A hole initially allows 120 ms for repair. Requested hole
fills, including late responses, increase that source's allowance to the observed hole
age plus 40 ms, capped at 400 ms until the source is retired. At most 512 expired-hole
metadata records per source survive for one second; discarded media is never replayed.
Packet/byte bounds and three NACK attempts remain hard limits. Empty padding
packets do not invalidate picture references. Unrecoverable loss requests a keyframe from
the most recently active media source, at most once per 500 ms per source.

Watched video has one RTP-to-local clock, shared with timestamp-preserving stream
audio. Playback starts with 100 ms of buffering; arrival variation sets a bounded
60–240 ms target with fast attack and slow release. Packet and byte limits remain hard
limits, rather than latency targets. Audio keeps up to 128 compressed packets, enough
for the maximum target at legal 2.5 ms packetization plus scheduling headroom. Its sample
cursor corrects sustained occupancy/clock drift by at most five samples per 960-sample
output frame, using bounded interpolation. Playable audio timestamps anchor to the
producer clock so sample drift does not accumulate against the original nominal clock;
normal participant voice mixing is unchanged. Per-source arrival sequence/sample watermarks
distinguish reordered packets from a backwards audio epoch: a newer sequence with an older
sample timestamp restarts the audio buffer, rather than discarding incoming PCM and playing
concealment while slowly chasing the old cursor. Sequence/timestamp wrap remains supported.

Authenticated sender reports relate each same-owner 90 kHz video clock to the 48 kHz
audio master. Video correction uses elapsed time, a filtered error and a deadband, bounded
to 60 ms per second regardless of frame rate. Missing/expired reports retain independent
arrival-based pacing; they cannot establish lip sync. Audio rebuffering retires its old
RTP anchor/reference while keeping accepted PCM and queued video valid. Releasing an audio
reference slews the fallback target rather than rewinding video. Source retirement, rekeys
and teardown still invalidate the corresponding generation. Local video scheduling stays
monotonic across timestamp phase changes. A forward RTP step exceeding its arrival interval
by more than 100 ms, or a backwards sample epoch, continues the existing local timeline at
arrival cadence; sender reports then correct phase gradually. Sparse frames with matching
arrival/media gaps and ordinary packet-repair bursts retain RTP pacing. This is a bounded
continuity policy, not generic reordered-video-profile conformance.

Video retains at most 64 encoded pictures / 8 MiB, separately from the decoder queue.
Its intended presentation timestamp survives native asynchronous decoding via an opaque
per-picture tag. Decode starts early, with 8–100 ms lead based on measured decoder delay
and a small scheduling allowance. A new audio source allows at most 200 ms to establish
output timing, then falls back if playback timing is unavailable. Brief native pressure
is retried only on the decoder worker within the existing 150 ms age budget. Incoming
cameras retain immediate scheduling. Correlation retains at most 16 tags per decoder; sparse
input does not age out a tag while its native picture waits for the next input. An output
with an evicted/unknown tag is counted as stale and discarded.

Watched PCM retains its presentation timestamp through call mixing and device queues.
Stale stream PCM is rejected before mixing. Retiring a stream after mixing cannot discard
participant speech already queued for output; stale stream-only frames are still discarded.
The bridge between independently scheduled stream/call ticks retains at most eight frames
and starts with three queued frames (40 ms of scheduling headroom). This absorbs short
bursts without cutting whole audio frames; stalls of at least 80 ms and playback gates
still flush. Output timing includes this additional bridge delay.
The output callback uses CPAL's playback timestamp and sample position to publish a
smoothed estimate of when that media reaches output. It uses atomics only; codecs,
locks and allocation remain outside the callback. The UI holds at most eight decoded
pictures / 128 MiB (including the latest picture) and presents on that clock, skipping only decoded pictures when late
or under pressure, so decoder references remain intact. Device timing expires after two
seconds without a fresh sample. OS timestamps and UI repaint scheduling are estimates:
physical headset/monitor delay and exact display scanout are not measured.

For an owner-controlled comparison, watch the same moving stream at the same resolution
and frame rate for 10–15 minutes, check picture cadence and audio/video alignment, then
leave and rejoin once to check teardown/recovery. Capture numeric diagnostics only during
the deliberate test. Synthetic checks and one successful session do not establish behavior
on every network, device or platform.

### Owner playback validation — October 24, 2026

The final runtime candidate `e935dc7b` was watched by the owner at AV1 2560×1440/60.
A reviewed 696.615-second interval delivered 41,800 pictures (60.004 fps), averaging
7.892 Mbps of complete decrypted video payload and 8.249 Mbps of authenticated video
RTP datagrams. It recorded no decoder errors, stale/queue/playout drops or resets,
incomplete/DAVE-decrypt failures, audio concealment or rebufferings. Six packet repairs
completed without expiry, and transport-wide timing reports remained active. An earlier
80.133-second steady interval was also clean; startup had one audio rebuffer. The owner
reports smooth playback after the temporal-delimiter fix.

Reception supports up to 4K60, but live 4K60 validation remains pending. The measured
Linux evidence covers 1440p60. Same-stream official-client parity,
physical A/V latency and general Windows/macOS behavior are not established by these tests.

### Remote video diagnostics

Every report line carries `at_ms`, milliseconds since the first reporter started, so
lines from different scopes can be ordered. `Transport` (call camera video) and
`StreamReceive` (watching a screen share) lines append a `video:` group whenever any
remote video counter is non-zero. Each counter names one place a picture can be lost
between the UDP socket and the display, so a frozen viewer is diagnosed from one line:

- `encoded_bytes` / `encoded_bps`: complete, decrypted compressed-video bytes and their
  average bits/second over `window_ms`, before keyframe gating or decoder admission.
  These exclude incomplete pictures and transport/retransmission overhead; they are not
  the sender's configured bitrate or an available-bandwidth estimate.
- `video_size: last=WxH min=WxH max=WxH changes=N`: delivered decoded dimensions, ranges
  by pixel count and transitions. Camera scopes aggregate senders; snapshots are approximate
  at report boundaries. No pixels, participant IDs or encoded payloads are recorded.
- `packets` / `rtx`: accepted video RTP packets (including restored retransmissions),
  and received retransmission packets (payload 102/104/106). Announced RTX sources can repair
  gaps across pictures through bounded Generic NACKs.
- `nacks_sent` / `repaired_packets`: NACK datagrams and observed sequence holes filled
  before expiry. Filled holes include natural reordering, not only retransmitted losses.
- `repair_expired` / `repair_late`: sequence holes abandoned at the repair deadline and
  known expired holes subsequently filled. Each late hole counts once, within the bounded
  one-second metadata history. These count packets, while `incomplete` counts depacketizer events.
- `repair_response_ms` / `repair_budget_ms`: maximum first-NACK-to-hole-fill interval
  and current per-source repair allowance. Responses include natural reordering and retries;
  the measured interval is not a proven network RTT. Only requested holes train the allowance.
- `padding_packets`: authenticated empty video RTP payloads handled without picture loss.
- `playout_late` / `playout_resets` / `playout_drops` / `playout_depth`: late enqueue events,
  playback-clock resets, discarded queued pictures and maximum queue depth. Late inputs
  alone do not imply a dropped or visibly skipped frame.
- `playout_rewinds` / `playout_source_changes` / `playout_expired` / `playout_pressure` /
  `playout_ahead`: specific causes of playback recovery. Counts can overlap when one item
  violates multiple conditions; source/security changes still require normal recovery.
- `av_timeline_rebases`: timestamp phase changes absorbed without rewinding local video.
- `receiver_reports_sent`: authenticated RTCP reception reports sent while watching.
- `camera_send_drops`: outgoing camera datagrams the socket refused; each one discards
  the queued camera packets and requests a keyframe.
- `av_audio_reports` / `av_video_reports` / `av_video_synced`: accepted sender timing reports
  and video deadlines mapped to an audio clock. Zero mapped deadlines means the receiver
  has not confirmed a usable cross-media clock and is using fallback pacing.
- `av_offset_ms`: maximum video scheduling difference before gradual correction in the
  reporting window; this is not measured physical speaker/display lip-sync error.
- `av_device_offset_ms`: maximum positive logical-to-device timing estimate, including
  bridge/device queues and the OS playback estimate; separate from sender-clock correction.
- `stream_audio`: decoded/concealed sample totals, audio decode errors and rebufferings,
  faster/slower rate-correction sample counts, maximum queued RTP span/target in milliseconds,
  and bridge drops/underruns. Producer values are in `StreamReceive`; bridge values are in
  `Transport`. They aggregate sources and do not measure physical output continuity.
- `device_empty_frames` / `device_stale_frames` in `Audio`: 20 ms input frames replaced
  by silence because the device ring was empty, and frames rejected after source/security
  generation changes. Empty frames are expected during silence; compare against active
  stream production/bridge counters before treating them as underruns.
- `open_failed`: packets of any payload rejected by the transport AEAD.
- `not_ready`: video packets received before the DAVE session was ready or from a
  user outside the group; expected briefly after joining or an epoch change.
- `unknown_ssrc`: packets on a video SSRC no sender announced.
- `incomplete` / `complete`: pictures the RFC 6184 depacketizer discarded (sequence gap
  or missing marker) versus intact encrypted access units.
- `decrypt_failed`: access units that failed DAVE decryption.
- `gated`: predicted pictures rejected because a keyframe is still owed after loss.
- `queue_full`: frames dropped because the decoder thread was behind.
- `decode_queue_ms` / `stale_frames`: maximum decoder queue wait and pictures discarded
  after waiting over 150 ms. Discarding requests a fresh keyframe instead of replaying
  stale video. The native macOS pipeline drains every three submissions.
- `keyframes` / `keyframes_without_params`: keyframes handed to the decoder, and how
  many lacked inline SPS/PPS. A rebuilt decoder cannot start from those.
- `pli_sent`: Picture Loss Indications sent (at most one per owed sender per 500 ms).
- `awaiting_ticks`: 20 ms ticks spent waiting for at least one sender's keyframe.
- `decoder_errors`: decoder failures reported by the decoder thread.
- `pictures`: decoded pictures delivered to the display sink.
- `picture_gap_ms`: the longest gap between delivered pictures in the window (a
  maximum, not a sum). Zero until the first picture is delivered.
- `stall_ticks`: ticks where a source was announced but no picture had arrived for a
  second. Each of those ticks asks every announced sender for a keyframe.

A `signal:` group appears on the same lines whenever any signaling counter is non-zero.
It records opcodes only, never their contents, so a handshake that never completes names
its own missing step: `text` and `binary` count all received events, `other` counts text
opcodes without a dedicated slot, and `ready` (2), `session` (4), `clients` (11),
`sender` (12), `prepare_transition` (21), `execute_transition` (22), `prepare_epoch` (24),
`external_sender` (binary 25), `proposals` (binary 27) and `commit` (binary 29/30) count
the negotiation. Outbound messages are `key_package_sent`, `transition_ready_sent` (23),
`subscribe_sent` (12) and `sink_wants_sent` (15). Only `execute_transition` makes DAVE
ready, so a stream that reports a transport key with `dave_ready=0` and no
`execute_transition` stalled in the MLS handshake rather than in media.

Two recovery paths depend on these counters. A viewer refreshes its video sink wants
every five seconds, and every second while stalled, because Discord stops forwarding
video when that subscription lapses. Separately, video that stops cleanly leaves nothing
marked lost, so no per-picture signal would ever request recovery; after a second without
a decoded picture every announced sender is asked for a keyframe until one arrives.
Both are visible as `sink_wants_sent`, `stall_ticks` and `pli_sent`.

When Discord itself ends a stream, its `STREAM_DELETE` carries a `reason`. Both the
sharer's status and the viewer's notice now show a message derived from it (for example
"Discord reported the stream as ended") instead of the same text a local stop shows, and
an unrecognised value still reads "Discord ended the stream". A `user_requested` deletion
stays silent because it is the local stop acknowledging. With the diagnostics variable set,
the bounded raw value is also printed as `[Serein voice Stream] discord_delete_reason=…`.

Linux application audio reports under `ScreenAudio` as well: `capture_restart` counts
completed application enumerations, `capture_read` monitor reads, `capture_queue` chunks
handed to the stream, `resets` epoch or roster resets, `stalls` 100 ms stalls, and
`app_inputs`, `app_captures`, `app_excluded`, `app_chunks` count the applications the
enumeration allowed, monitor captures started, applications excluded after a failed
capture, and mixed chunks sent. `app_inputs=0` across a share means no other application
exposed a PulseAudio stream with `application.process.id` and
`application.process.binary`, so there was nothing to capture; `app_excluded` rising with
`app_captures` means the server refuses the isolated monitor for that application.
`app_captures` rising while `app_chunks` stays zero means captures start but the
enumerate/verify handshake never completes, which `resets` confirms when it matches `wakes`.

`app_ready` counts captures whose monitors all connected, the step before the confirming
enumeration; `app_captures` rising while `app_ready` stays zero means the monitors never
connect, and both rising while `app_chunks` stays zero means the confirmation keeps
restarting.

Per-application capture attaches to one sink input through PulseAudio's monitor-stream
interface. Sink-input indices are recycled as applications restart their streams, so an
attachment can name an index that is already gone; such an attachment never connects and
never fails either. Each attachment is therefore tracked on its own: it is dropped after a
second without connecting and retried from the next listing under a freshly listed index,
and it is only mixed once a later listing shows the same application still holding that
index. Applications are listed every 500 ms regardless of what the server reports, because
a roster that changes continuously must not stop the confirmations. `app_dropped` counts
attachments discarded this way; a steady trickle is normal for an application that keeps
restarting its stream, while `app_dropped` matching `app_captures` with `app_ready` at zero
means no attachment ever connects. Compare against
`parec --monitor-stream=INDEX -d SINK.monitor`, which uses the same interface.

Linux screen capture reports under `ScreenVideo`: `receive` counts pictures taken from the
pipeline, `encode` times the software encoder, `drops` counts pictures left in the pipeline
because the transport had not drained the previous one, and `stalls` counts passes where the
pipeline offered nothing. A share that freezes with `stalls` high and `drops` at zero means
the desktop stopped producing pictures; `drops` rising instead means the encoder or the
transport is behind and the pipeline is being held back, which throttles the capture source
until it drains. Software encoding a desktop is the usual reason for the latter, so compare
`encode` against the frame interval before concluding anything about the network.

A capture source with nothing new to send still emits a keepalive picture once a second, so
a frozen share shows as a run of seconds carrying only that keepalive rather than a gap
between pictures. Such a run is reported once it ends as
`[Serein voice Screen] capture_slow_ms=… withheld=…`. A `withheld` of zero means the desktop
stopped producing pictures while the transport was keeping up, which is a compositor or
portal matter; a non-zero `withheld` means the pipeline was held back waiting for the
transport to drain, which throttles the capture source until it catches up.

Three lines name why a share ended, because the status only shows the most recent message
and a later stop overwrites it: `[Serein voice Screen] capture_stopped=…` from the capture
worker, `stream_transport_stopped=…` from its RTC connection, and `share_stopped=…` for the
message the desktop finally acted on. Read them in that order; the first is the cause and
the others usually follow from it.

Reading a freeze: `packets` rising with `pictures` at zero and `picture_gap_ms` growing
confirms the viewer is starved, not the display. High `incomplete` with `gated` and
`awaiting_ticks` near the full window and `pli_sent` rising but `keyframes` at zero
means the sender is not honoring keyframe requests. `keyframes` rising alongside
`keyframes_without_params` and `decoder_errors` means the decoder cannot restart from
the sender's keyframes. `packets` at zero with `awaiting_ticks` high means the media
server stopped forwarding. These are counts only; no video, identifiers or signaling
contents are recorded.

On Windows, use `Start-Process` to attach stderr to the GUI executable; direct shell
redirection can leave an empty file. After closing the previous test instance, run
the intended build on each endpoint with separate output files:

```powershell
$env:SEREIN_VOICE_DIAGNOSTICS="1"
Start-Process .\dist\serein.exe -RedirectStandardError "$PWD\stream-debug-retest.log" -Wait
```

Start sharing promptly after launch so the bounded diagnostic budget covers the test.
Keep these local logs out of commits.

## Local microphone preview

Voice & Video settings has an explicit Start testing / Stop testing control, a live RMS
input meter and local playback through the selected speaker. Use headphones to avoid feedback.
The preview shares native device selection, microphone gain, speaker volume and the
selected processing profile with calls. It opens no Discord transport and records nothing. Opening settings
alone never opens streams. Leaving the voice settings page, joining a call, logout and exit
stop the preview. During a connected call, Start testing explicitly monitors the already
processed, permitted microphone through the existing speaker stream. It does not create a
second capture stream or transmit a second copy. The echo canceller receives actual speaker
output, so monitoring can indirectly affect processed outgoing audio. Closing settings,
muting, deafening, losing the microphone, changing devices or changing calls stops monitoring; it does not
resume automatically. Testing remains disabled in offline demo mode.
The existing eight-frame rings bound loopback PCM; meter state is one atomic value and is not
persisted. The meter is measured before the sensitivity gate; playback follows the gate.
`cargo run --locked -p serein --features demo -- --demo --demo-check-mic-preview`
checks settings rendering and capture guards without opening devices. Physical loopback and
microphone permission prompts remain owner-verified behavior.

Rapid mute/unmute invalidates partial callback PCM.

Recipient ringing consumes the confirmed local call scope. Session replacement or
local abandonment cancels initial and targeted ringing, clears dispatcher ownership
and rejects queued actions from the previous request. Targeted HTTP work checks the
latest ownership, membership revision and connection availability before polling
the network future; already accepted service writes cannot be undone.

Recipient actions also recheck latest validated service ringing and observed peer
presence when dequeued: Ring again requires an absent, non-ringing peer; Stop
ringing requires current service-confirmed ringing. Unknown ringing disables both
actions until call metadata arrives; relevant target/scope changes cancel pending writes.

Pending targeted ringing revalidates the requested recipient when call metadata
changes. An unrelated participant’s mute/camera update preserves an eligible
request; a target joining during a start, being removed, reaching the requested
service state, or losing its current call scope cancels obsolete work. The UI
continues to show service-confirmed state instead of reporting successful state
changes as failures.
