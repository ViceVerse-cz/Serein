# Local API

The local API lets another program on the same computer, such as a Stream Deck plugin, a
status light or a script, read what Serein is doing and, if the owner allows it, change
voice settings. It is Serein's own protocol, version 1, and is not Discord's RPC. A
client never talks to Discord through it; when a client mutes or deafens the owner in a
call, Serein sends that as its own voice state, as it does for the owner's button.

It is off by default. The owner turns it on in **Settings → Data & Privacy → Local API**,
which also shows the address, the access key actions and the apps that are connected.

Tested with synthetic clients only, on Windows. No third-party app has been verified
against it. The Unix socket shares its transport with game activity but is otherwise
unverified on Linux and macOS, and a Flatpak build keeps the socket in the sandbox's own
runtime directory, which a program outside the sandbox may not be able to reach.

## Security model

Who can do what:

| Who | Result |
| --- | --- |
| A web page, another computer, anything on the network | Cannot connect. There is no TCP or UDP port. |
| Another user account on this computer | Cannot connect. It can take the address before Serein does, which leaves the API **Unavailable** and gives it nothing from Serein. What such a pipe can do to a client that opens it is under [For client authors on Windows](#for-client-authors-on-windows). |
| A program running as the owner, without the key | Can open the address. Nothing about the session is sent before the key is proven. It can occupy the eight connections, each for up to about eleven seconds, which keeps other apps out and shows it nothing. |
| A program the owner gave the key to | Reads the state listed under [Topics](#topics). Changes voice only if the second switch is on. Removed by **Reset key**. |
| Malware already running as the owner | Not stopped. It can read the credential store or Serein's memory, or sit between an app and Serein (see [Limits](#the-access-key)). |

| Layer | What it does |
| --- | --- |
| Opt-in | Nothing is bound until the owner enables it. Turning it off closes the address and every connection. |
| No network | A named pipe on Windows and a Unix socket elsewhere. There is no TCP port, so web pages and other computers cannot connect. |
| Same user only | The pipe's access list names only the current Windows user and refuses remote clients. The socket has mode `0600` and each peer's user ID is checked. Its directory must be owned by the user or root and not writable by others; the one exception is a root-owned sticky directory such as the `/tmp` fallback, where another user could claim the name first and leave the API **Unavailable**, but still could not connect to it or pose as Serein. |
| Access key | A random 256-bit key. A client proves it holds the key with HMAC-SHA256; the key itself never crosses the connection. Serein proves it too, so a program that merely took the address cannot pass as Serein. |
| Least data | Clients get the signed-in account's ID, name and avatar hash, and the current call: its channel and server IDs, each member's ID, name, avatar hash, mute, deafen and speaking flags, and the volume and mute this device applies to them. Never the login, messages, audio or any other server or channel. |
| Control is separate | Changing mute, deafen or a person's playback needs a second switch, **Allow apps to control voice**. |
| Bounds | Eight connections, 4 KiB requests, a five-second handshake, 64 call members, 32 waiting voice changes, and no per-client queue. |

### The access key

The key is kept in the OS credential store. This device's preferences keep a 16-character
ID derived from it (HMAC-SHA256 under the key, truncated), which names the key without
revealing it. **A stored key is loaded only when the preferences name it.** Every doubtful
case therefore ends with a new key, never with a key that was reset or replaced coming
back:

- Preferences that could not be read, or that name another key: the stored key is
  replaced.
- A store write that is refused, or that passes its five-second limit and may still land
  later: that key is not named, so the next launch does not load it. Settings says the key
  is not saved and lasts until Serein closes, through any number of off and on switches.
- A store that cannot be read is left untouched, since it may hold the named key, which
  nobody reset. Serein uses a key of its own until the store answers; switching the API
  off and on asks it again.
- A key that is in the store but that the preferences could not be made to name: the
  next launch replaces it. Settings says so while that is the case, and Serein repeats
  the save every five seconds while it runs.
- Two copies of Serein running at once, which macOS allows and Linux allows when the
  single-instance claim fails: only the copy that owns the endpoint reads or writes the
  stored key, and it reads it after taking the endpoint. The one exception is the removal
  for a switch-off that could not be saved, below. A copy that was refused the
  endpoint twice, a second apart, starts with a new key when it does get it, because the
  other copy may have reset the key in between. A copy that saved the key itself checks
  at every switch-on that the store still holds it.

**Reset key** puts a new key in force at once and disconnects every app before anything
is stored. Two independent writes then make the reset permanent, and either one is
enough: the preferences stop naming the old key, and the store's entry is overwritten, or
deleted if the new key cannot be saved. The listener accepts connections with the new key
while the store is asked. Switching the API off during a slow reset, even in the same
instant, does not stop the first of the two writes.

**Switching the API off** is saved to device preferences like any setting. If that save
fails, or the storage queue refuses it, Serein repeats it every five seconds while it
runs and removes the stored key, asking the store again with each retry if it refuses.
If Serein quits before the save is on disk, it waits up to a second for a save still
under way to land and for the switch-off to be written after it. If that does not land
either, it removes the stored key, waiting up to two seconds for the store. If the app
closes with the switch-off still unsaved, the API is on again at the next launch, but
with a new key that no app holds, unless the store refused every removal or did not
answer within those two seconds. A refusal while Serein runs is shown in Settings; one
at exit is not. The removed key is not put back when the save does land: it is stored
again when the API is next switched on in the same run, and otherwise the next
switch-on makes a new key. Only the key the preferences on disk name is removed, and at
exit also the one a save still under way names, since those are the only ones a restart
could load. A key another copy of Serein stored after this one let go of the endpoint is
left alone, unless the store cannot be read: a key that cannot be read may be the named
one, so it is removed. Serein holds the endpoint
while it reads and clears the store, when the endpoint is free, so no other copy stores a
key in between; a copy switched on meanwhile is refused the endpoint as by any other
holder, and starts with a new key if that lasts past its retry a second later. When
another copy holds the endpoint, the removal goes ahead without it, and a key that copy
stores in that same moment could be removed. A copy of Serein that has not owned the
endpoint removes nothing.

On Windows the entry is written as local to the machine, so it does not roam with a
domain profile while the preference that names it stays behind. A data root chosen with
`SEREIN_DATA_DIR` has an entry of its own.

The offline preview that a build with the `demo` feature opens from the sign-in screen
keeps the API off, since it runs beside the real credential store. A `--demo` launch
never uses the store.

Limits:

- The reset is permanent once the first of those writes is on disk. That follows the
  click by a moment that was not measured, and Serein does not wait for it when it
  closes. If it is closed or killed, or the computer loses power, before that, the old
  key is valid again at the next launch. After a crash that follows a reset, reset again.
- If both writes are refused, Settings warns that the old key could work again after a
  restart. The preference is tried again every five seconds while Serein runs, and the
  store when the key is reset again or the API is switched off and on. A storage worker
  that has stopped answering altogether is not detected.
- A second copy of Serein that never owned the endpoint still saves its own preferences,
  with the key ID it read when it started. If the owning copy's reset was refused by the
  store in both forms, that save names the old key again, and it is loaded at the next
  launch. Run one copy of Serein per data root.
- A switch-off whose save fails and whose stored key cannot be removed either leaves the
  API on, with the same key, at the next launch. Settings warns about it, also when the
  switch-off came before the stored key was first read.
- Only the Windows Credential Manager was exercised. What a locked or prompting keyring
  on Linux or macOS answers is untested: if it reports no entry instead of an error, the
  stored key is replaced, which costs the apps their key but never brings an old one
  back.
- The key is proven once per connection, and the frames that follow are not signed. A
  program already running as the owner that places itself between an app and Serein can
  pass the handshake along and then read or change what follows. On Windows and Linux
  such a program can read the key from the credential store just as easily; where a
  keychain asks the owner first, as macOS may (untested), the relay is the easier
  route. Either way this is the malware row above, not a way around the key for anyone
  else.
- Unproven connections count toward the eight. One is dropped after the five-second
  handshake limit plus the time it takes to deliver the refusal: at most five more
  seconds to write it and one to let the peer hang up. A program running as the owner
  can keep the API busy this way without the key; it cannot read or change anything.
- **Copy key** puts the key on the OS clipboard. Clipboard history and clipboard sync,
  where the owner has them on, may keep it.
- Every credential-store call is limited to five seconds, so a provider that stops
  answering cannot keep the API on, keep old apps connected or hold up closing Serein.
- The name an app gives itself is whatever it sent. Any app holding the key can use any
  name.

Give the key only to apps you trust.

### For client authors on Windows

A pipe name that is free can be created by any program, including one running as another
user while Serein is closed. Serein never joins such a pipe. A client that connects to one
gets no valid `ready` proof, so check the proof before trusting anything it sends.

The proof arrives after the pipe is open, so it does not limit what a pipe's server can do
to its client. Unless the client restricts it, a server may act as the user who connected.
Windows documents that this needs the impersonate privilege, which services and
administrators hold and ordinary accounts do not. Open the pipe with
`SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION` in `CreateFile`, or your runtime's
equivalent, such as `TokenImpersonationLevel.Identification` in .NET or
`security_qos_flags` in Rust.

Node.js cannot: `net.connect` opens the pipe with no such flags and offers no option for
them, so the [example](#example-nodejs) below connects at Windows' default level. That is
acceptable where the computer's other accounts and services are trusted. Where they are
not, open the pipe from native code.

## Address

| Platform | Address |
| --- | --- |
| Windows | `\\.\pipe\serein-api` |
| Linux, macOS | `serein-api.sock` in `$XDG_RUNTIME_DIR`, else `$TMPDIR`, `$TMP`, `$TEMP`, else `/tmp` |

Settings shows the exact address with a Copy button. If another program already owns the
address, Serein reports **Unavailable** and retries every second; it never joins or
replaces that program's endpoint.

## Frames

Every message in both directions is one frame: a little-endian `u32` byte length followed
by that many bytes of UTF-8 JSON, one object per frame. Serein refuses requests over
4096 bytes. Its own frames can be longer: a call of 64 people is tens of kilobytes. They
stay under 64 KiB, so a client that accepts that much never has to refuse one. IDs are
strings, because Discord IDs do not fit in a JavaScript number.

## Handshake

1. Serein sends `{"op":"hello","v":1,"nonce":"<64 hex>"}`.
2. The client answers within five seconds:
   `{"op":"auth","name":"My plugin","nonce":"<64 hex>","proof":"<64 hex>"}`.
   `nonce` is 32 fresh random bytes as hex. `name` is shown in Settings (32 characters).
3. Serein answers `{"op":"ready","v":1,"proof":"<64 hex>","topics":["session","voice"]}`.

Both proofs are HMAC-SHA256, hex encoded. The HMAC key is the access key text exactly as
copied from Settings. The message is this ASCII string, with single spaces and both
nonces exactly as they were sent:

```text
serein-local-api/1 client <hello nonce> <auth nonce>     the client's proof
serein-local-api/1 server <hello nonce> <auth nonce>     Serein's proof
```

A client should check Serein's proof before trusting anything it receives. Nothing about
the session is sent before the proof is accepted. A handshake that fails gets
`{"op":"error","code":"<code>"}` and the connection closes:

| Code | Meaning |
| --- | --- |
| `unauthorized` | The proof does not match the access key. |
| `bad_request` | The first frame is not an `auth` message, or its `nonce` is not 64 hex characters. |
| `bad_frame` | The frame is longer than 4096 bytes or is not JSON. |
| `timeout` | The handshake did not finish within five seconds. |

Test vector: key `0123456789abcdef` repeated four times, hello nonce `11` repeated 32
times, auth nonce `22` repeated 32 times.

```text
client  72021e203224508142d4cf926521ca6b9c904aae47ff176774cf3045d0fa769a
server  2e51534838c33f5e4a9ed4878544f57fc5c78e7f5c56d2e2836dc083ab1172a6
```

## Requests

A request may carry an `id` (a number or string) that the answer repeats.

| Request | Answer |
| --- | --- |
| `{"op":"subscribe","id":1,"topics":["voice"]}` | The current state of each named topic in `data`; events follow as it changes. |
| `{"op":"get","id":2,"topics":["session","voice"]}` | The same state, without subscribing. |
| `{"op":"unsubscribe","id":3,"topics":["voice"]}` | Stops that topic's events. |
| `{"op":"call","id":4,"method":"voice.set_self","params":{"mute":true,"scope":"3.1.32.0"}}` | Accepts or refuses a voice change. |

Answers are `{"op":"result","id":1,"ok":true,"data":{...}}` or
`{"op":"result","id":1,"ok":false,"error":"<code>"}`.

| Error | Meaning |
| --- | --- |
| `bad_request` | `topics` is missing, empty or not a list, or a `call` has a missing or wrongly typed field. |
| `unknown_op` | `op` is missing or is not part of this version. |
| `unknown_topic`, `unknown_method` | The name is not part of this version. |
| `forbidden` | The owner has not allowed apps to control voice. |
| `stale` | The `scope` is not that of the newest `voice` state. Read the state again before deciding. |
| `unknown_user` | The person is not someone else listed in `members`. |
| `unavailable` | Nobody is signed in. |
| `busy` | Too many changes are waiting; try again. |

A frame that is too long or is not JSON gets `{"op":"error","code":"bad_frame"}` and the
connection closes.

## Topics

### `session`

```json
{ "signed_in": true, "control": false,
  "user": { "id": "10", "name": "Mina", "avatar": null } }
```

`control` is whether `call` requests are allowed. `user` is `null` when signed out.
`avatar` is Discord's avatar hash or `null`. Any change sends the whole object again as a
`state` event.

### `voice`

```json
{ "connected": true, "scope": "3.1.32.0", "channel_id": "50", "guild_id": null,
  "mute": false, "deaf": false,
  "members": [
    { "user_id": "20", "name": "Ada", "avatar": null, "volume": 100,
      "muted": false, "self_mute": true, "self_deaf": false, "speaking": false }
  ] }
```

`scope` names the account and the room this state describes. Treat it as opaque text: it
changes whenever the owner signs in or out, joins, leaves or is moved to another room,
and a [voice change](#voice-control) has to repeat it. The newest scope always arrives as
a `state` event, also when the room is the same one joined again or moved back to; a
client that reads slowly may miss the ones in between, as described below.

`mute` and `deaf` are the owner's own choice; deafened always reads as muted. A mute or
deafen a server moderator applied to the owner, and the owner sitting in a Stage
audience, are not reported. `members` lists up to 64 people in the call, sorted by ID.
The owner is one of them once Serein has their own voice state. `volume` is that
person's playback on this device from 0 to 200, and `muted` is the device-only mute.
For the owner, `self_mute` and `self_deaf` repeat `mute` and `deaf`. For anyone else they
are true whether that person, a server moderator or a stage that has not let them speak
is the cause; Serein does not tell these apart. `name` is the person's nickname in
the call's own server, else their username; a nickname from another server is never
used, and it is empty when Serein has no name for them yet. A call over 64 people lists
the owner and the 63 lowest IDs. `connected` is true from the moment a call starts
joining or ringing. Outside a call it is false, both IDs are `null` and `members` is
empty.

Events arrive as `{"op":"event","topic":"voice","type":"<type>","data":{...}}`:

| Type | Data | When |
| --- | --- | --- |
| `state` | The whole object | Joining, leaving or moving to another call |
| `self` | `{ "mute", "deaf" }` | The owner's mute or deafen changed |
| `member_join` | A member | Someone entered `members` |
| `member_update` | A member | Their name, avatar, volume or mute flags changed. It carries the whole member, `speaking` included: replace the one you hold |
| `member_leave` | `{ "user_id" }` | Someone left `members` |
| `speaking` | `{ "user_id", "speaking" }` | Someone started or stopped speaking and nothing else about them changed |

Member events describe `members`, not the call. In a call over 64 people, someone with a
lower ID who joins pushes the highest listed ID out: that person gets a `member_leave`
and is still in the call.

A client that reads slowly is not sent a backlog. It receives the difference between the
last state it was told about and the newest one, so short-lived changes in between may be
skipped but the state it ends up with is always current. A client that stops reading is
disconnected once a frame has waited five seconds to be written.

## Voice control

These need **Allow apps to control voice**. `ok` means the change was accepted; the
result itself arrives as events.

Switching voice control off is saved like the API switch, and a quit before it is on
disk writes it as described there. If that does not land, voice control is back at the
next launch: no key is removed for it, since that would also cut off apps that only read.

| Method | Params | Effect |
| --- | --- | --- |
| `voice.set_self` | `scope`, with `mute` and/or `deaf` (booleans) | Mutes, unmutes, deafens or undeafens the owner, in or out of a call. Unmuting while deafened also undeafens, as in Discord. |
| `voice.set_user` | `scope` and `user_id` (strings), with `volume` (0–200) and/or `mute` | Sets one other call member's playback on this device. A volume outside the range is clamped. Only people listed in `members` can be set, so in a call over 64 people the rest get `unknown_user`. |

**Every change repeats the `scope` of the `voice` state it was decided on.** Serein
compares it with its own newest state and answers `stale` when they differ, so a request
sent while the owner was being moved, or was leaving one call for another, does not land
in a room the app never saw. Read `voice` with `get` or `subscribe` first; a subscriber
already has the new state by the time it reads `stale`, since events are sent before the
answer.

**Unmuting is real.** In a call, `{"mute":false}` turns the owner's microphone on, or,
with push-to-talk, lets it transmit while the owner holds the key. Out of a call it
changes the saved choice, so the next call the owner joins starts unmuted.
Where the owner is not allowed to speak, an unmute is ignored, as the owner's own button
is disabled there. Neither method starts, joins or leaves a call, and neither changes
which microphone is used or the microphone permission.

In a call, an unmute or undeafen is carried out only together with the message that
tells Discord. If that message cannot go out right away, the request is ignored: nothing
is kept to open the microphone later. That is the case while Serein has lost its
connection to Discord, when an app has used up the pace described below, and for a
quarter of a second after Serein last sent Discord anything about the call, for the
owner or an app: a voice state that follows another that closely is held back and
combined with the next. The `voice` state then keeps reading muted, and the app may ask
again. Just after Serein reconnects to Discord, the message can still follow the unmute
by up to an eighth of a second.

The message is handed to Serein's connection to Discord in the same pass. If the
connection refuses it, as when it has just closed, the unmute or undeafen is undone in
that pass, before the call's audio changes. Past that hand-off, Discord hears of it as
of the owner's own button: a write that stalls is given up after five seconds, and
Discord hears of the change only once Serein has reconnected and sent it again. A
connection whose queue for call messages is full stops, and the call's audio stops with
it.

A mute or deafen always closes the microphone or the speakers on this computer at once,
also while the connection to Discord is away (the call's audio can keep running then),
and is reported to Discord when it can be. Until the connection is back, the owner's own
mute and deafen buttons do not change the call either, so what an app closed then stays
closed until Serein can tell Discord the owner's choice.

Per-person volume and mute are device preferences and are not sent to Discord. Serein
remembers 64 per-person volumes and 64 local mutes. A 65th volume replaces the one
stored first; a 65th mute is not applied. Both limits are shared with the owner's own
slider and menu. Each change that takes effect is saved.

An app may ask as often as the queue of 32 allows. The changes that arrive together are
applied as one: the call takes their combined result and one toggle sound plays. Discord
is then told the owner's mute and deafen at most five times in a row and once every two
seconds after that, always with the newest values, so an app that toggles in a loop
cannot use up the messages Serein may send to Discord or end the call. A mute or deafen
that has to wait its turn has already closed the microphone or the speakers. An unmute
or undeafen with no turn left is ignored, as above; an app that unmutes and mutes for
each thing the owner says can do so about once every four seconds.

A change is accepted for the room the client was looking at and is applied a moment
later. If by then the owner has left that call, joined another, been moved, switched
account or withdrawn control, or the person has left, the change is dropped silently
rather than landing somewhere else. So is a change from an app whose key has been reset
or that was connected before the API was last switched off, even if it was accepted
first. Treat the events, not `ok`, as the result.

A Serein without voice control answers `call` with `unknown_op` and has no `control`
field in `session`.

## Example (Node.js)

On Windows this example cannot limit what the pipe's server may do as the connecting
user; see [For client authors on Windows](#for-client-authors-on-windows).

```js
const net = require("node:net");
const crypto = require("node:crypto");

const KEY = process.env.SEREIN_API_KEY; // copied from Settings → Data & Privacy → Local API
// The address Settings shows: this pipe on Windows, the socket's full path elsewhere.
const ADDRESS = process.env.SEREIN_API_ADDRESS ?? String.raw`\\.\pipe\serein-api`;
const socket = net.connect(ADDRESS);
const proof = (role, hello, mine) =>
  crypto.createHmac("sha256", KEY)
    .update(`serein-local-api/1 ${role} ${hello} ${mine}`).digest("hex");
const send = (message) => {
  const body = Buffer.from(JSON.stringify(message));
  const head = Buffer.alloc(4);
  head.writeUInt32LE(body.length);
  socket.write(Buffer.concat([head, body]));
};

let buffered = Buffer.alloc(0), hello, mine, proven = false;
socket.on("data", (chunk) => {
  buffered = Buffer.concat([buffered, chunk]);
  while (buffered.length >= 4 && buffered.length >= 4 + buffered.readUInt32LE(0)) {
    const length = buffered.readUInt32LE(0);
    const message = JSON.parse(buffered.subarray(4, 4 + length));
    buffered = buffered.subarray(4 + length);
    if (message.op === "hello") {
      hello = message.nonce;
      mine = crypto.randomBytes(32).toString("hex");
      send({ op: "auth", name: "Example", nonce: mine, proof: proof("client", hello, mine) });
    } else if (message.op === "ready") {
      const expected = Buffer.from(proof("server", hello, mine), "hex");
      const given = Buffer.from(String(message.proof), "hex");
      if (given.length !== expected.length || !crypto.timingSafeEqual(given, expected)) {
        return socket.destroy(); // not Serein
      }
      proven = true;
      send({ op: "subscribe", id: 1, topics: ["session", "voice"] });
    } else if (proven) {
      console.log(message);
    } else {
      return socket.destroy(); // refused, or not Serein: nothing is trusted before the proof
    }
  }
});
```

A build with the `demo` feature can serve synthetic data to develop against:
`--demo --demo-local-api` turns the API on, `--demo-local-api=control` also allows voice
control, and `--demo-voice` adds a call. In the demo the access key is not saved and
changes every launch.
