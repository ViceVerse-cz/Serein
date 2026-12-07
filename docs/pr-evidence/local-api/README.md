# Local API evidence

Baseline: `5835bac7529ca692f6946b76421455216bfe4459` (`origin/main` when this was
measured), built from an untouched separate worktree. The candidate is the whole stack
on that same commit: the read-only local API, key storage and voice control. Both use
the pinned Rust 1.100.1 MSVC toolchain and the lockfile. No account, Discord connection,
microphone or live media was used; every client below is a synthetic script on the same
computer.

The stack was then rebased onto `5777f076` (14 commits later). For this step only the
full check was repeated on the rebased code. Every screenshot, client check and
measurement in this file is from before the rebase and is to be taken again when this
step is opened for review.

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
| `voice.set_self` | Accepted, then a `self` event with the new mute state |
| `voice.set_user` volume 150 for a call member | Accepted, then `member_update` with `volume: 150` |
| `voice.set_user` for an ID not in the call, and for the owner | `unknown_user` |
| Unknown method | `unknown_method` |
| Connected app | Listed by name in the group while connected |
| **Reset key** with a client connected | The client is disconnected, the old key gets `unauthorized`, the new key is accepted |
| **Enable the local API** switched off | The connection closes and the pipe no longer exists |

Control switched off (`forbidden`), the queue limit (`busy`) and a change outliving its
call are covered by unit tests, not by this script. The rule that ignores an unmute where
the owner may not speak has no test: the fixture has no such channel.

The fixture never uses the credential store or the device preference. The key lifecycle,
including a reset whose writes fail, land late or are cut short, is covered by unit tests
with a store double. Separately, the store functions themselves (save, overwrite, load,
forget, forget again, and a refused non-key) were run once against the Windows Credential
Manager on the development entry with a temporary test that is not part of this change.
The whole path with a signed-in account, a real store and saved preferences was not run.

## Measurements

The package and idle rows were measured on the full stack one build before the last
review fixes (text, a stricter `user_id`, the unmute rule and tests) and were not
repeated. The client checks and the latency figure are from the build after those
fixes, one four-line ordering change in the hang-up path before the final commit.

### Package size

`cargo xtask package`, release profile, both builds.

| | Baseline | Full stack | Delta |
| --- | --- | --- | --- |
| `serein.exe` | 114,802,688 B | 115,139,584 B | +336,896 B (+0.29%) |
| `dist/` payload, 238 files | 119,902,657 B | 120,239,841 B | +337,184 B (+0.28%) |

### Idle process and request latency

These use the debug demo builds above, not release binaries, at 1280 × 900 with the
fixture's three-member call (`--demo --demo-voice`). Each row is a 12-second warmup and
three runs of 20 one-second samples. CPU is the process's processor time over elapsed
time (100% is one core); memory is the median working set and private bytes.

| Scenario | CPU per run | Working set | Private bytes |
| --- | --- | --- | --- |
| Baseline | 0.8%, 1.1%, 2.5% | 359.9 MiB | 419.8 MiB |
| Candidate, API off (default) | 11.5%, 3.9%, 0.8% | 361.0 MiB | 420.9 MiB |
| Candidate, API on, one subscribed client, settings open | 1.2%, 1.1%, 1.4% | 365.7 MiB | 422.6 MiB |
| Baseline, repeated last | 0.8%, 1.3%, 1.1% | 361.1 MiB | 422.7 MiB |

Idle CPU on this machine wanders between about 1% and 12% from run to run, baseline
included in earlier sessions, so the 11.5% run is noise this method cannot separate from
a cost. With the API on and a client subscribed the process stayed at the baseline's
level. The third row also has the settings page open, which the others do not.

Request latency, debug build: a `get` of the `voice` topic, 2,000 requests after 200
warmup requests on one connection, timed by the client around write and read: median
63 µs, p99 191 µs, max 338 µs.

This is a debug build on one machine with uncontrolled background load, including the
client's own overhead. It is not a release figure, a throughput figure or a measurement
of event delivery, which also waits for the next UI frame. Release CPU and RSS, frame
latency, Linux and macOS were not measured.
