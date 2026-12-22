# Discord voice adapter

Native media for an explicitly joined one-to-one or group Discord DM or server voice or Stage channel (up to 4,096 participants including yourself when DAVE version 1 is active). The desktop owns call intent, main Gateway/REST signaling and the audio-device lifetime. This crate owns the separate voice WebSocket, UDP transport, codec and ephemeral DAVE group. It never records audio, persists voice keys or contacts a project relay.

Protocol evidence checked September 10, 2026:

- [Discord voice connections](https://docs.discord.com/developers/topics/voice-connections): voice WebSocket version 8, heartbeat acknowledgements, Identify/Resume, UDP discovery, RTP, Opus, the required XChaCha20-Poly1305 RTP-size transport mode, and DAVE enforcement.
- [Discord DAVE whitepaper](https://daveprotocol.com/): version 1 group setup, external proposals, MLSMessage framing, welcome/commit transitions, invalid-group recovery, ephemeral identity keys and frame encryption.
- [Davey vendored HEAD (0.2.1 line) source](https://github.com/Snazzah/davey): OpenMLS-based interoperable primitives. This is an unofficial implementation, not Discord's libdave or an assertion of an independent security audit. Opcode 26 carries the raw TLS KeyPackage, following the reference implementations described below. Additional guards reject unexpected channel group IDs, users outside the authenticated voice participant list, duplicate membership, non-external proposals and proposal types other than Add/Remove. One-to-one DM membership remains restricted to its original two users; group DMs use the authenticated voice-server roster. All `tracing` output is compiled out because upstream trace statements can contain cryptographic secrets.
- [Opus2](https://github.com/cijiugechu/opus2), bundled libopus and [CPAL](https://github.com/RustAudio/cpal): native codec and device bindings. The audio engine accepts 48 kHz mono frames; each mono capture frame is sent as dual-mono stereo Opus at 510 kbit/s constant bitrate (Audio application, Music signal, fullband, complexity 10, no DTX/FEC, 20 ms), while received audio is decoded to mono. Screen-share audio uses stereo at 128 kbit/s.

Non-Stage calls and streams negotiate only DAVE version 1, and in DAVE sessions no media is sent before an authenticated group and its transition have completed. Stage channels and Stage Go Live streams advertise DAVE version 1 and accept it when offered, or operate with mandatory XChaCha20-Poly1305 RTP-size transport encryption only when Discord negotiates `dave_protocol_version: 0` (emitting `Status::Ready { privacy_code: None }`, skipping MLS key packages and empty-room DAVE waiting, and keeping the bounded 63-speaker mixer and 16-source video limits); non-Stage calls and streams remain strictly fail-closed on DAVE version 1. In DAVE sessions, group DM and guild membership follows bounded voice WebSocket opcodes 11/13; joins and departures pause media until the next validated MLS transition, and an empty room stays joined with audio devices enabled for local microphone detection while its epoch-zero group waits for a peer. Transport-only Stage sessions ignore opcode 11, do not pause media for membership changes, and have no DAVE readiness or empty-room waiting. Empty-room capture is consumed locally without retaining frames for transmission; mute, deafen, push-to-talk and SPEAK permission still apply. Encryption downgrades, unannounced group members and unsupported control states fail closed. The displayed privacy code compares the current group epoch; ephemeral identities are regenerated on rejoin and are not remembered or vouched for across sessions.

Budgets: 2 MiB voice WebSocket frames/messages; 4 KiB UDP receive limit; 1,275-byte encoded Opus frames; eight PCM frames per device queue; one decoder per recent remote speaker (at most 63); a reorder buffer per speaker with eight encoded packets (10,200 encoded bytes), a 40 ms startup shortened when the queue fills, and up to three consecutive packet-loss concealment packets (previous packet duration, at most 120 ms each, streamed in 20 ms ticks), followed by immediate recovery from the nearest buffered successor; a fixed 5,760-sample mono buffer per speaker (23,040 bytes, at most 120 ms) for packet durations longer than one playback tick; three invalid-group recoveries; 1,024 group transitions/reinitializations before requiring rejoin; 256 control messages per second before disconnect. Initial connection is limited to 15 seconds, UDP discovery to eight seconds and group negotiation to 90 seconds (30 seconds for a subsequent transition). Authenticated empty-room waiting has no negotiation deadline; a participant arrival restarts it. Normal sole-member resets use the transition budget, not the invalid-group recovery budget. Two consecutive voice WebSocket resumes are allowed, preserving live UDP/MLS state and the acknowledged cursor; an acknowledged heartbeat on the resumed socket renews the budget. A heartbeat interval may pass unacknowledged once; a second silent interval resumes the voice socket (stream sockets end). Rejected/failed resumption requires explicit rejoin. Voice socket destinations must be Discord media hosts with normal certificate validation; UDP destinations must be public addresses supplied by the authenticated voice server.

`cargo test -p discord-voice --lib` uses synthetic keys and local sockets only. It exercises real MLS group creation, DAVE encryption/decryption and tamper/replay rejection; RTP authentication/truncation/nonce exhaustion; Opus encode/decode; bounded reorder/loss handling; and the actual voice event loop through local WebSocket + UDP discovery and two-way encrypted audio, followed by socket resumption. The three-party tests cover join/removal, post-removal decryption rejection, independent SSRC decoder state, simultaneous mixing, empty-room waiting, guild Identify/Resume IDs, and media resumption. The audio module separately tests its device-free resampling and capture gates. `cargo test --locked -p discord-voice --release synthetic_mix_workload -- --ignored --nocapture` measures device-free 1/8/63-speaker decoding/mixing (one warmup and five 1,000-tick runs); it does not measure live audio, callback latency or process RSS. A test-only path module checks the exact vendored HPKE SHAKE adapter against independent 32/64-byte output vectors.

These tests do not establish Discord compatibility or microphone/speaker quality. Actual two-way audio with an official Discord client remains an owner-operated live gate. No hardware audio access is performed by default tests. Receive streams mix into one 20 ms playback frame that passes a 1 ms lookahead peak limiter instead of hard clipping; this is not an automatic gain controller. This implementation has fixed jitter buffering, profile-controlled AEC3 echo cancellation, system-default fallback for selected devices absent when opening audio, and no globally captured push-to-talk. Use headphones for live validation. Windows/Linux audio and macOS microphone permission remain unverified until explicitly exercised on those systems.

The HPKE dependency has a small [source security backport](../../vendor/hpke-rs/SEREIN-PATCH.md) replacing its affected SHAKE dependency with RustCrypto sha3. All modified MPL-2.0 component source ships in voice packages. Current dependency findings and remediation are recorded in [the audit](../../docs/dependency-audit.md).

`Audio::set_gain(input_percent, output_percent)` adjusts software levels (persisted by the desktop) without
opening/restarting devices. Values are clamped to 0..=200%, with 100% defaults. Two integer
atomics survive device replacement. Capture gain is applied on the worker after the selected processing.
During a call the desktop also passes the speaker level in `Controls::output_volume`; the transport
ramps it across each frame and applies it after mixing, before the limiter. The microphone test
applies the playback level on the worker. The callback only resamples: finite samples are clamped
to [-1, 1] as a safeguard; invalid PCM becomes silence. Callbacks retain preallocated lock-free rings; codec/protocol behavior is unchanged. Already-captured resampler endpoints and queued frames keep
their existing latency; gain is not a privacy substitute for mute/deafen. Existing gates reset
the callback buffers. Synthetic helper tests exercise the same processing used by CPAL, without
constructing a host/device/stream. Physical audio quality and real-time timing remain unverified.


Device changes and encrypted-readiness pauses during an in-flight open invalidate a monotonic
audio revision. An established stream stays open across a brief security pause, while callbacks
are gated and old PCM is flushed. Only streams acknowledged for the current revision enable
callbacks or the connected UI state; late readiness/errors from replaced streams cannot
acknowledge a newer configuration.
Microphone open/start/callback failures and five seconds without callbacks disable capture only, with a recoverable UI warning. Silence is not a device failure. Speaker open failures try the default output.
An output callback failure prefers the default speaker on the next attempt instead of reopening the same failing
virtual device indefinitely; a later manual selection restarts the bounded recovery budget.
Listen-only guild calls with denied SPEAK open only an output stream. Permission changes update
input availability independently of mute and focused push-to-talk, which never reopen streams.
Incoming 2.5/5/10 ms Opus packets fill one 20 ms playback tick with at most eight decodes per
speaker; longer packets retain their remaining PCM for subsequent ticks. No queue budget grew.
Voice close 4015 can use the existing resume budget; terminal closes still stop the call.
DAVE proposals before local group creation are bounded and ignored, following the
[initial-group procedure](https://daveprotocol.com/#initial-group-creation).


### Key-package interoperability correction

Opcode 26 now carries the raw TLS KeyPackage after the opcode byte, matching
[libdave serialization](https://github.com/discord/libdave/blob/5cb8952a8e6f08071d8c24edae2496199d7a9197/cpp/src/mls/session.cpp#L625-L635)
and the [reference client send path](https://github.com/dolfies/discord.py-self/blob/2ba64a9a997e151a9c259984e0a179b1fdf4aff4/discord/voice_state.py#L329-L340).
The written [whitepaper](https://daveprotocol.com/#dave_mls_key_package-26) instead describes an
MLSMessage wrapper. We follow those implementation paths here; the previous extra four bytes
also appeared in our test server's assumed format. The fixture now independently deserializes
and cryptographically validates a raw KeyPackage. This resolves a reference-format mismatch,
but does not prove that the owner's live no-audio report is resolved.

When enabled, AEC uses Sonora 0.2.0 with its default adaptive delay estimator and
high-pass filter, in two 10 ms blocks per 20 ms mono frame. WebRTC suppression shares
this processor; optional RNNoise or DeepFilterNet follows it. Digital-only AGC, when
enabled, follows denoising and is capped at 20 dB. Manual gain, the local input meter
and optional sensitivity gating follow; Studio bypasses all DSP and sensitivity gating.
The rendered-reference ring holds eight frames (30,720 PCM bytes / 160 ms), in
addition to existing input/output rings. A single worker owns the processor;
its fixed mono/rate configuration bounds internal filter/render history. Full
callback rings discard new frames and signal a worker reset/drain; no growing
queue or AEC processing runs in CPAL callbacks. Mute/deafen transitions discard processor
history without reopening devices. New device/security revisions recreate it.
The offline debug example uses the same AEC wrapper as the worker. Hardware
delay, long-term clock drift and echo quality remain unverified.

macOS microphone authorization uses a small isolated Objective-C boundary in
`src/audio/permission_macos.rs`. Only that module permits unsafe code; the rest
of this crate denies it. The two AVFoundation class calls use the framework audio
media constant and an owned completion block with a one-item result channel.
Authorization runs on the device worker, before input creation; no callback or
render-thread blocking and no camera/system-audio permissions are requested.
The completion handler cannot open devices; the worker rechecks the active
revision after permission is granted.

Outgoing capture is paced FIFO with one 20 ms lookahead frame. Callback batches
are preserved during ordinary ticks; the previous drain-to-latest policy could
drop valid speech. The channel stays capped at eight frames, plus one lookahead
frame (34,560 PCM bytes combined). Mute/security gates and gaps of at least 80 ms
between transport ticks flush it. `cargo run --locked -p discord-voice --example echo`
checks batched capture continuity and gate/stall flushing alongside synthetic AEC.

The desktop persists Voice Isolation, Studio and Custom profiles via the shared
`VoiceProcessing` model. Voice Isolation selects automatic suppression, AEC3, digital AGC
and −55 dBFS sensitivity; Studio retains only manual gain and privacy/permission gates.
Custom selects Off, RNNoise (nnnoiseless 0.5.2), WebRTC (levels 0–3),
DeepFilterNet (DFN3 in `crates/deepfilternet`, levels 0–3; adds 30 ms), or Automatic
(DeepFilterNet until it averages over 3 ms per 10 ms hop for half a second, then RNNoise),
independent echo cancellation/AGC and optional −80..=0 dBFS sensitivity. Sensitivity
uses 3 dB hysteresis, 200 ms release and a 5 ms ramp. Local activity uses the selected
threshold, or −70 dBFS when open; remote indicators remain display-only at −45 dBFS.
Older saved settings migrate to Custom with the prior suppression choice and AEC on,
without AGC or a sensitivity gate.

`Audio::set_processing` replaces one fixed-size watch value, without reopening devices.
Processing and state reset run on the audio worker, never render/audio callbacks.

## Optional outgoing screen video

`screen::Worker` owns native capture and encoding outside rendering. Linux uses the
ScreenCast portal/PipeWire/GStreamer path with hardware H.264 attempts and OpenH264
fallback. `run_stream` owns a separate Discord RTC connection and shares the parent
call's ephemeral `Identity`. Outgoing media waits for DAVE readiness, or — for an
eligible guild Stage share negotiating `dave_protocol_version: 0` — for transport
security alone. `video` handles bounded Annex-B/FU-A RTP packetization; DAVE
sessions encrypt frames before packetization, while transport-only Stage shares
packetize H.264 directly. Both paths still require
`aead_xchacha20_poly1305_rtpsize` transport encryption.

Optional system audio uses macOS ScreenCaptureKit, Windows process loopback excluding
Serein's process tree (build 20348+), or Linux PulseAudio/PipeWire per-application monitors
excluding Serein and unknown identities. Windows/Linux still include other applications
when sharing one window. Linux has a separate bounded audio worker so video encoding
cannot delay its sampling. Audio reaches the existing
stereo Opus sender through four bounded chunks (up to 38,400 PCM bytes each), plus
100 ms / 38,400 bytes pending at the sender. Buffers are tagged before queueing with
the capture generation so a rekey rejects late old audio. Native and wire behavior,
platform limits and the unverified live gate are in [the compatibility addendum](../../docs/discord-compatibility.md#outgoing-screen-sharing--september-11-2026).

`Audio::preview` reuses the native worker for explicitly started, local-only microphone
loopback. Processed frames go straight to the existing eight-frame output ring; no network,
recording, extra PCM queue or callback-side processing is added. The meter reports bounded
RMS dBFS after processing/manual gain and before sensitivity gating; playback follows the gate. Preview owners must enable readiness
only after a user request and drop the worker when testing ends.
