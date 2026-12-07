# Local API evidence

Baseline: `5777f0766e3111553452043ce60632da9de7eb08`, the `main` commit the stack is
based on, built from an untouched separate worktree. The candidate is the whole stack on
that commit: the read-only local API, key storage and voice control, with the review
fixes of all three steps. Both use the pinned Rust 1.100.1 MSVC toolchain and the
lockfile. No account, Discord connection, microphone or live media was used; every
client below is a synthetic script on the same computer.

The screenshots, the client checks and the idle and latency figures were taken on
`aefbbeec`, and `before.png` on the baseline. The package size and the credential-store
timings are from later commits, marked where they appear; the review fixes in between
add no work while the API idles. Only `motivation.png` is older.

Environment: Windows 11 Pro 10.0.26300, Intel Core i9-14900KS, 95.7 GiB RAM, NVIDIA RTX PRO
6000, display scale 1.0.

## Why

`motivation.png` is the owner's Stream Deck + in the Stream Deck app. A voice-channel
plugin is assigned to the keys, one of them set to mute a person in the call, and with
Serein as the client it has nothing to connect to, so every key reads "No bridge". This
is the only image here that is not Serein's synthetic fixture. It shows the Stream Deck
app's own profile picture and no Serein or Discord account or conversation data.

## Native synthetic screenshots

Debug builds with `--features demo`, launched with `--demo --demo-settings=storage`, the
window sized to 1280 × 900. Only the app window is captured. The fixture ignores saved
preferences, never uses the credential store and never persists these edits.

- `before.png`: the baseline page ends with Image cache and Your privacy.
- `after-off.png`: scrolled to the Local API group in its default state, both switches
  off.
- `after.png`: launched with `--demo-local-api=control`, one synthetic client connected
  under the name it gave itself. The key row says the key is not saved, as it is for the
  fixture. The outline on **Copy key** is keyboard focus left by the capture script.
- `after-light-narrow.png`: 840 × 650, `--demo-light`.

Linux and macOS surfaces are untested.

```sh
cargo build --locked -p serein --features demo --bin serein
target/debug/serein --demo --demo-settings=storage --demo-local-api=control
```

## Behavior checked against the running fixture

A Node.js script speaking the documented protocol over `\\.\pipe\serein-api`, against the
candidate launched with `--demo --demo-voice --demo-local-api=control`. The key was taken
with the page's own **Copy key** button and the switches were operated through the
window's accessibility tree.

| Check | Result |
| --- | --- |
| API off (default) | The pipe does not exist |
| Wrong key | `{"op":"error","code":"unauthorized"}`, then closed |
| Request before the proof | `bad_request`, nothing about the session |
| 4097-byte frame before the proof | `bad_frame` |
| Silent client | `timeout` after five seconds |
| Right key | `ready`, and Serein's proof verified by the client |
| `subscribe` to `session` and `voice` | The fixture's account and its three call members; no token, email or message fields |
| `voice.set_self` with the state's `scope` | Accepted, then a `self` event with the new mute state |
| `voice.set_user` volume 150 for a call member | Accepted, then `member_update` with `volume: 150` |
| `voice.set_user` for an ID not in the call, and for the owner | `unknown_user` |
| Unknown method | `unknown_method` |
| `voice.set_self` without a `scope` | `bad_request` |
| `voice.set_self` with another scope | `stale` |
| 40 `voice.set_self` toggles written at once | 32 accepted, 8 `busy`; the state afterwards is the last accepted one |
| Connected app | Listed by name in the group while connected |
| **Reset key** with a client connected | The client is disconnected, the old key gets `unauthorized`, the new key is accepted |
| **Enable the local API** switched off | The connection closes and the pipe no longer exists |

The fixture cannot move the owner, lose its Gateway or fail a call, and it sends nothing
to Discord. These are covered by unit tests, not by this script: control switched off
(`forbidden`); a request made while the owner was being moved (`stale`); a queued change
dropped after a move, after the call ended or after the person left; a queued change
discarded once its key is reset; the pacing of what Discord is told; a mute closing the
microphone while Discord cannot be told; and a failed call not barring an unmute. How
the desktop loop puts these together (one application per pass, the paced send, the
order of reset and drain) has no test.

The fixture never uses the credential store or the device preference. The key lifecycle,
including a reset whose writes fail, land late or are cut short, is covered by unit tests
with a store double. Separately, the store functions themselves (save, overwrite, load,
forget, forget again, and a refused non-key) were run against the Windows Credential
Manager under a throwaway scoped entry name, with a temporary test that is not part of
this change; the entry read back as machine-local and nothing was left in the store.
The whole path with a signed-in account, a real store and saved preferences was not run.

## Measurements

Package size and idle process figures are against the baseline above. The
credential-store timings are for this change alone, since the baseline makes no such
calls.

### Package size

`cargo xtask package`, release profile, both builds; the full stack on `ee3b543a`. The
compressed size is the whole `dist/` folder zipped by Windows PowerShell 5.1's
`Compress-Archive -CompressionLevel Optimal`, both the same way.

| | Baseline | Full stack | Delta |
| --- | --- | --- | --- |
| `serein.exe` | 115,252,224 B | 115,719,680 B | +467,456 B (+0.41%) |
| `dist/` payload, 238 files | 120,352,193 B | 120,819,937 B | +467,744 B (+0.39%) |
| `dist/` zipped | 66,583,637 B | 66,755,909 B | +172,272 B (+0.26%) |

### Credential store

On `7f7621d6` (key storage), through `platform::local_api_key` against the Windows
Credential Manager, under a throwaway entry, with a temporary test that is not part of
this change: one warm-up round, then 20 rounds of save, load and remove.

| Call | Median | p90 | Max |
| --- | --- | --- | --- |
| Save | 13.3 ms | 15.8 ms | 16.5 ms |
| Load | 11.7 ms | 13.1 ms | 13.2 ms |
| Remove | 0.74 ms | 1.0 ms | 1.1 ms |

The entry was gone afterwards. These calls run on the credential worker, never on the UI
thread, and only at a switch-on, a reset, a switch-off that could not be saved, or a
quit before a switch-off is on disk.

### Idle process and request latency

On `aefbbeec`. These use the debug demo builds above, not release binaries, at 1280 × 900 with the
fixture's three-member call (`--demo --demo-voice`). Each row is a 12-second warmup and
three runs of 20 one-second samples. CPU is the process's processor time over elapsed
time (100% is one core); memory is the middle of the three runs' median working set and
private bytes.

| Scenario | CPU per run | Working set | Private bytes |
| --- | --- | --- | --- |
| Baseline | 0.4%, 1.1%, 1.1% | 359.5 MiB | 421.0 MiB |
| Candidate, API off (default) | 0.7%, 0.7%, 0.7% | 360.1 MiB | 419.5 MiB |
| Candidate, API on, one subscribed client, settings open | 1.0%, 0.9%, 0.8% | 357.8 MiB | 414.1 MiB |
| Baseline, repeated last | 0.8%, 0.8%, 1.2% | 359.5 MiB | 421.8 MiB |

No row can be told apart from the baseline's own spread. Idle CPU on this machine has
wandered between about 1% and 12% from run to run in earlier sessions, baseline included,
so these twelve runs do not rule out a small cost. The third row also has the settings
page open, which the others do not.

Request latency, debug build: a `get` of the `voice` topic, 2,000 requests after 200
warmup requests on one connection, timed by the client around write and read: median
73 µs, p99 275 µs, max 734 µs.

This is a debug build on one machine with uncontrolled background load, including the
client's own overhead. It is not a release figure, a throughput figure or a measurement
of event delivery, which also waits for the next UI frame. Release CPU and RSS, frame
latency, Linux and macOS were not measured.
