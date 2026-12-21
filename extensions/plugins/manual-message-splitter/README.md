# Manual Message Splitter

A consent-first adaptation of EquicordPlus's **SplitLargeMessages** plugin.
The source is pinned to Chaython/EquicordPlus commit
[`81419e965380b30c5345c79097a1d9d7d2cbdad5`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/splitLargeMessages).
The upstream Vencord GPL notice is retained in `src/lib.rs`; this package is
licensed `GPL-3.0-or-later`.

## How it works

Invoke **Split draft into parts** on the current draft. The panel divides it at
newlines or spaces when a useful boundary is available, otherwise at a Unicode
scalar boundary. Each part is limited to 2,000 UTF-16 code units and 4,096 UTF-8
bytes. It preserves all input text and shows up to 15 individually labeled
parts.

Each **Copy part N** button proposes copying only that part. The host displays
the exact clipboard operation and waits for Apply; paste and send each part
manually, in order. The extension never sends messages, intercepts sends, reads
the clipboard, persists the draft, or bypasses native message limits. Drafts
larger than 15,000 bytes or requiring more than 15 parts are left untouched.

The extension requests only `composer` and `clipboard_write`. Chunk text remains
in the host's current panel form, not extension storage. A panel callback checks
the selected part's limits again before proposing the clipboard operation.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm
custom section:

```sh
python pack.py plugins/manual-message-splitter/manifest.json target/wasm32-unknown-unknown/release/manual_message_splitter.wasm plugins/packages/manual-message-splitter.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

Native handler tests cover lossless Unicode chunking, chunk bounds and the
Apply-reviewed copy action. These tests are not Wasm sandbox or live-service
compatibility evidence.
