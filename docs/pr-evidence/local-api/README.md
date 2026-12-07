# Local API evidence

Baseline: `5835bac7529ca692f6946b76421455216bfe4459` (`origin/main` when this was
measured), built from an untouched separate worktree. The candidate is the read-only
local API, the step below this one in the stack, on that same commit. Both use the pinned
Rust 1.100.1 MSVC toolchain and the lockfile. No account, Discord connection, microphone
or live media was used; every client below is a synthetic script on the same computer.

The stack was then rebased onto `5777f076` (14 commits later). For the step below, the
full check, the client checks and the three `after` screenshots were repeated on the
rebased code. `before.png`, the package sizes and the idle samples were not: they
compare the two builds on the earlier commit.

Environment: Windows 11 Pro 10.0.26300, Intel Core i9-14900KS, 95.7 GiB RAM, NVIDIA RTX PRO
6000, display scale 1.0.

## What this step adds, and what was not repeated

This step keeps the access key in the OS credential store and names it in device
preferences. The `--demo` fixture never reads or writes either, so its screens and its
behavior over the pipe are the same as in the step below: the key row still says the key
is not saved. The screenshots, client checks and the measurements under
[Measurements](#measurements) were therefore taken on the step below and were **not
repeated** on this one. This step's own measurements are under
[Measured for this step](#measured-for-this-step).

What was checked for this step:

- The key lifecycle is covered by unit tests with a store double: a stored key is loaded
  only while preferences name it; a reset whose store write is refused, lands late or is
  cut short by switching off; a store that cannot be read; a provider that goes away;
  preferences that could not be read; a key another copy of Serein may have reset; a
  stored key replaced from elsewhere; and the removal of the stored key for a switch-off
  that could not be saved.
- Over a real pipe with a store double that never answers: after **Reset key** an app
  connects with the new key while the store is still being asked.
- The record of what the disk holds for the switch and the key ID follows the save that
  carried the values, not the values in force when it finished.
- The store functions themselves (save, overwrite, load, forget, forget again, and a
  refused non-key) were run against the Windows Credential Manager under a throwaway
  scoped entry name, with a temporary test that is not part of this change. The entry
  read back as machine-local, and nothing was left in the store.

Not run: the whole path with a signed-in account, a real store and saved preferences;
two copies of Serein at once; a preference save that fails in a running app (the retry,
the Settings line and the removal are wired in `main.rs` and have no test); any Linux or
macOS keyring.

### Measured for this step

Same machine.

- Release package, `cargo xtask package`, on `fabb363e`, the last code change of this
  step, against `main` at `5777f076` packaged the same way. This includes the read-only
  step below. The compressed size is the whole `dist/` folder zipped by Windows
  PowerShell 5.1's `Compress-Archive -CompressionLevel Optimal`, both the same way.

  | | Baseline | This step | Delta |
  | --- | --- | --- | --- |
  | `serein.exe` | 115,252,224 B | 115,636,736 B | +384,512 B (+0.33%) |
  | `dist/` payload, 238 files | 120,352,193 B | 120,736,965 B | +384,772 B (+0.32%) |
  | `dist/` zipped | 66,583,637 B | 66,742,445 B | +158,808 B (+0.24%) |

- Credential-store calls on `7f7621d6`, through `platform::local_api_key` against the
  Windows Credential Manager, under a throwaway entry, with a temporary test that is not
  part of this change: one warm-up round, then 20 rounds of save, load and remove. The
  later commits do not change these calls.

  | Call | Median | p90 | Max |
  | --- | --- | --- | --- |
  | Save | 13.3 ms | 15.8 ms | 16.5 ms |
  | Load | 11.7 ms | 13.1 ms | 13.2 ms |
  | Remove | 0.74 ms | 1.0 ms | 1.1 ms |

  The entry was gone afterwards. These calls run on the credential worker, never on the
  UI thread, and only at a switch-on, a reset, a switch-off that could not be saved, or
  a quit before a switch-off is on disk, which waits at most two seconds for them.
  Nothing in this step runs while the API idles, so the idle and latency figures below
  were not repeated.

Not measured: the preference save, which is the existing device-preference write that
every setting uses; Linux and macOS keyrings.

## Why

`motivation.png` is the owner's Stream Deck + in the Stream Deck app. A voice-channel
plugin is assigned to the keys, and with Serein as the client it has nothing to connect
to, so every key reads "No bridge". This PR is the read-only part of what such a plugin
needs: who is in the call and their state. The key in the picture is set to mute a
person, which this PR does not do. This is the only image here that is not Serein's
synthetic fixture. It shows the Stream Deck app's own profile picture and no Serein or
Discord account or conversation data.

## Native synthetic screenshots

Debug builds with `--features demo`, launched with `--demo --demo-settings=storage`, the
window sized to 1280 × 900. Only the app window is captured. The fixture ignores saved
preferences and never persists these edits.

- `before.png`: the baseline page ends with Image cache and Your privacy.
- `after-off.png`: scrolled to the new Local API group in its default state, switched
  off.
- `after.png`: launched with `--demo-local-api`, one synthetic client connected under
  the name it gave itself.
- `after-light-narrow.png`: 840 × 650, `--demo-light`.

Linux and macOS surfaces are untested.

```sh
cargo build --locked -p serein --features demo --bin serein
target/debug/serein --demo --demo-settings=storage --demo-local-api
```

## Behavior checked against the running fixture

A Node.js script speaking the documented protocol over `\\.\pipe\serein-api`, against the
candidate launched with `--demo --demo-voice --demo-local-api`. The key was taken with
the page's own **Copy key** button and the switch was operated through the window's
accessibility tree.

| Check | Result |
| --- | --- |
| API off (default) | The pipe does not exist |
| Wrong key | `{"op":"error","code":"unauthorized"}`, then closed |
| Request before the proof | `bad_request`, nothing about the session |
| 4097-byte frame before the proof | `bad_frame` |
| Silent client | `timeout` after five seconds |
| Right key | `ready`, and Serein's proof verified by the client |
| `subscribe` to `session` and `voice` | The fixture's account and its three call members; no token, email or message fields |
| A `call` request asking to mute | `unknown_op`; nothing changes |
| Connected app | Listed by name in the group while connected |
| **Reset key** with a client connected | The client is disconnected, the old key gets `unauthorized`, the new key is accepted |
| **Enable the local API** switched off | The connection closes and the pipe no longer exists |

These were run on the final, rebased code of the step below. The idle samples below were taken
earlier, before review fixes to the hang-up ordering and to the characters removed from
app names.

## Measurements

### Package size

`cargo xtask package`, release profile, both builds on the earlier commit. The candidate
was packaged before a last four-line ordering change in the hang-up path and before the
rebase, and was not packaged again.

| | Baseline | This PR | Delta |
| --- | --- | --- | --- |
| `serein.exe` | 114,802,688 B | 115,039,232 B | +236,544 B (+0.21%) |
| `dist/` payload, 238 files | 119,902,657 B | 120,139,461 B | +236,804 B (+0.20%) |

### Idle process and request latency

These use the debug demo builds above, not release binaries, at 1280 × 900 with the
fixture's three-member call (`--demo --demo-voice`). Each row is a 12-second warmup and
three runs of 20 one-second samples. CPU is the process's processor time over elapsed
time (100% is one core); memory is the median working set and private bytes.

| Scenario | CPU per run | Working set | Private bytes |
| --- | --- | --- | --- |
| Baseline | 0.8%, 0.9%, 1.1% | 360.0 MiB | 422.3 MiB |
| Candidate, API off (default) | 0.9%, 1.1%, 0.8% | 360.3 MiB | 421.0 MiB |
| Candidate, API on, one subscribed client, settings open | 6.2%, 1.5%, 1.5% | 357.5 MiB | 413.9 MiB |
| Baseline, repeated last | 1.2%, 1.2%, 1.2% | 359.5 MiB | 419.4 MiB |

Memory is the middle of the three runs. Idle CPU on this machine has wandered between
about 1% and 12% from run to run in earlier sessions, baseline included, so the 6.2% run
cannot be told apart from noise by this method; the two runs after it are within 0.4
points of the baseline. The third row also has the settings page open, which the others
do not.

Request latency, debug build of the final code: a `get` of the `voice` topic, 2,000
requests after 200 warmup requests on one connection, timed by the client around write
and read. Three runs: median 64, 65 and 112 µs; p99 196, 232 and 332 µs; max 366, 610
and 1,248 µs.

This is a debug build on one machine with uncontrolled background load, including the
client's own overhead. It is not a release figure, a throughput figure or a measurement
of event delivery, which also waits for the next UI frame. Release CPU and RSS, frame
latency, Linux and macOS were not measured.
