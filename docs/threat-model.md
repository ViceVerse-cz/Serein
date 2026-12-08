# Threat model

Community extensions add an untrusted-code boundary. Wasmi runs without imports,
WASI or native handles, with compilation, fuel, stack, linear-memory and output
limits. Only explicitly granted, user-selected context crosses that boundary.
The host renders validated descriptions and requires Apply for composer changes;
plugins cannot dispatch arbitrary Discord commands. Optional app snapshots have
separate grants for account/conversation context, channel directory, ordinary loaded
timeline rows, members, presence, voice state, read state and local reading settings.
The host exposes bounded data only, never credentials or raw media. Typed navigation,
clipboard, notice, existing-call and reading-setting proposals require explicit user
confirmation and revalidation in the ordinary host control path. Background handlers
cannot emit proposals. Permission/account changes invalidate copied app context;
voice actions also bind the original call request. Catalog downloads use a separate
credential-free client with bounded bodies, validated/pinned public DNS results,
redirect checks and expected hashes/lengths. Consent binds the reviewed flag and
exact artifact hash, so a cancelled local import cannot substitute for a catalog
release. Catalog review and hashes do not eliminate host/runtime vulnerabilities
or protect against a compromised catalog maintainer. Local extension data is
unencrypted; same-user filesystem tampering is outside the Wasm sandbox.

The opt-in [local API](local-api.md) adds a boundary with other programs on the same
computer. It listens only on a named pipe or Unix socket restricted to the current OS
user, never a TCP port, so web pages, other users and other machines cannot reach it.
A client must prove a 256-bit access key by HMAC challenge-response, and Serein proves
the key back, so a program that takes the address first learns nothing it can replay.
The proof is per connection and later frames are not signed, so a program already running
as the owner can relay a handshake and then read or alter the traffic; like reading the
credential store, that is same-user malware and is not defended against.
The key stays in the OS credential store, and device preferences hold an ID derived from
it; a stored key is loaded only while the preferences name it, so a reset, an unconfirmed
store write or unreadable preferences all end with a new key. A reset becomes permanent
when either the preferences or the store is written, and a crash before that leaves the
old key valid. A switch-off that cannot be saved, or is not yet saved when the app quits,
removes the stored key instead; if the store refuses that as well, the next launch loads
the old key, and Settings warns while the app runs. Only the
instance that owns the address reads or writes the stored key; a second instance that
never owned it can still save a stale key ID over a reset the store refused. Clients see only
the signed-in account's identity and the current call: its channel and server IDs, its
members, their voice flags and this device's volume and mute for each. Credentials,
messages, audio and other servers are never exposed. Voice changes need a second owner
opt-in, are limited to the owner's mute and deafen and the playback of people already in
the call, must name the session and room the app decided them on, are dropped if that or
the app's key no longer stands when they are applied, and are applied on the UI thread
under the rules of the owner's own controls. What they make Serein tell Discord is paced. Frames, connections,
handshake time and queues are bounded. Not addressed: software already running as the
same user, which can read the credential store or process memory, and an app the owner
gave the key to misusing what it is allowed to see or change. With voice control on, that
includes turning the owner's microphone on in a call they have joined, leaving them
unmuted for the next call they join, and changing settings as often as the queue allows;
it cannot join or start a call.

Protect session credentials, private messages, draft integrity, account isolation and platform permissions. Trust Discord as the service endpoint, but validate transport origins, lengths and response shapes. Server authorization is authoritative.

Credentials are non-serializable, non-Clone, redacted, zeroized in owned Rust buffers where practical, and saved through the OS credential store by default. The explicit Storage opt-in permits bounded unencrypted login files when an OS save fails; see [storage policy](storage-policy.md). Same-user software, administrators and backups can read those files. Temporary copies exist inside HTTP/WebSocket/JS/platform engines; no universal memory-erasure claim is made. A password is never entered into a Rust form. The login bridge is limited to its own newly-created Discord webview and never searches other apps or profiles.

Threats addressed: redirected Authorization leakage, header injection, bot-session substitution, oversized REST/WebSocket input, partial-update corruption, stale session callbacks, uncontrolled queues, automatic ambiguous-write retries, disk account mixing, plaintext-token files without explicit consent and background data collection.

Open risks: unofficial Discord account policy; third-party login page or platform-engine compromise; native dependency supply chain; untested embedded challenge/QR handoff; local users/backups reading unencrypted SQLite; sophisticated permissions/event gaps; incomplete event/subscription coverage; Markdown/font/accessibility coverage; and OS keychain denial/unavailability. No encryption is downgraded for voice; voice is unavailable.

Do not report secrets or raw HTTP/Gateway payloads. Error UI uses fixed categories. Default tests use synthetic markers and local transports. No live network account testing in CI.

Dependency audit policy uses `cargo audit --deny warnings`. ZIP parsing is pinned to
9.0.5 to address RUSTSEC-2026-0367/0368/0369; updater extraction still rejects links
and special files and never invokes bulk archive extraction. Narrow informational
exceptions in `.cargo/audit.toml` cover `ttf-parser` and the standalone `zvariant`,
`zvariant_derive` and `zbus_names` crates. The latter were folded into zbus 6; our
pinned zbus 5 and upstream portal, accessibility, tray and Secret Service dependencies
still require them. These are maintenance warnings, not ignored vulnerabilities.
Reassess these exceptions when the upstream dependency stack migrates to zbus 6.
The audit configuration ignores `RUSTSEC-2026-0387`, which currently affects `crypto-bigint` 0.5.5
(timing variability in operations intended to be constant-time). The affected paths are DAVE
P-256 signing-key generation and MLS key-package validation in `crates/discord-voice`. The DAVE
path arrives via `davey` -> `p256 0.13` -> `elliptic-curve` -> `crypto-bigint`; the MLS path arrives
via `openmls` -> `openmls_rust_crypto` -> `hpke-rs-rust-crypto` -> `p256 0.13` / `p384 0.13`. The upstream
dependencies have not yet migrated to `crypto-bigint >=0.7.6`. The voice subsystem owner maintains
this acceptance until both paths use compatible patched releases. It also ignores
`RUSTSEC-2026-0620`, an arithmetic bug in the AVX-512 backend of `curve25519-dalek` 4.1.3
(via `openmls` -> `ed25519-dalek` / `x25519-dalek`). Version 4.x enables that backend only on
nightly; Serein builds on the pinned stable toolchain, so the affected code is not compiled. The
fix is 5.1.0, which the dalek 2.x crates do not accept yet. These are the only vulnerability
exceptions. The other ignores in `.cargo/audit.toml` are informational "unmaintained" notices for
transitive crates without an independent update path: `ttf-parser` (RUSTSEC-2026-0192, via
`winit` -> `sctk-adwaita` -> `ab_glyph` -> `owned_ttf_parser`, so a newer egui pin does not remove
it) and `zvariant`, `zbus_names` and `zvariant_derive` (RUSTSEC-2026-0370 to -0372, via zbus 5). The audit also reports yanked crates, so a withdrawn release shows up as a warning.

The direct `pulldown-cmark` pin is now 0.13.6, addressing RUSTSEC-2026-0433's quadratic
nested-image wikilink parsing. Serein uses the default parser or enables only strikethrough;
it does not enable the affected `ENABLE_WIKILINKS` option. The patched release is used
without adding an advisory exception. See the [upstream fix](https://github.com/pulldown-cmark/pulldown-cmark/pull/1186).

Explicit public attachment hosting adds Catbox as a third-party recipient of one
user-selected file only after per-file consent. Anyone with its returned link can
read the unchanged file and embedded metadata; there is no private-hosting or remote
erasure guarantee. The independent fixed-origin credential-free transport refuses
redirects/retries, bounds streams/responses and validates returned file URLs. Consent
binds the stable selection key, filename/size and original session/conversation;
replaced selections and stale sessions cannot silently upload another file or
insert into another draft.
A concurrent writer restoring identical metadata remains outside observable file
change detection. The dialog offers explicit Copy/Add actions and never sends a
Discord message automatically. Cancellation can leave remote bytes without a link.
