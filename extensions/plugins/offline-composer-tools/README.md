# Offline Composer Tools

Five deterministic, user-invoked composer actions ported from Equicord/Vencord to
Serein's sandboxed Rust extension API.

## Upstream and deliberate differences

The upstream reference is exactly
[`Equicord/Equicord@200dba124066146a8f043fde7fc8b05e3dc5e68e`](https://github.com/Equicord/Equicord/tree/200dba124066146a8f043fde7fc8b05e3dc5e68e).
The `/sentences` adaptation also covers EquicordPlus
[`WriteUpperCase`](https://github.com/Chaython/EquicordPlus/blob/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/writeUpperCase/index.ts).
The `/upper`, `/lower` and `/repeat` transformations adapt the offline text
transforms from EquicordPlus
[`MoreCommands`](https://github.com/Chaython/EquicordPlus/blob/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/moreCommands/index.ts).

This port deliberately provides **one plugin package with five composer actions**.
It has no automatic send interception, no message sending, no network access, and
no upstream live-UI hooks or monkey patches. The host applies returned replacement
text only after the user invokes an action. Character count uses a bounded native
SDK panel rather than live UI. The package requests no storage, event, secret,
account, or message capabilities.

## Actions

- **Clear URL trackers** parses inline HTTP/HTTPS URLs with the `url` crate and
  removes `utm_*`, `fbclid`, `gclid`, `dclid`, `msclkid`, `mc_cid`, `mc_eid`,
  `igshid`, `ref_src`, `spm`, and `scm` query keys. Other query values and
  encodings, fragments, surrounding prose, Markdown delimiters, malformed URLs,
  and non-HTTP(S) text are preserved. It never resolves or fetches a URL.
- **Unindent code blocks** dedents the bodies of complete multiline backtick or
  tilde fences. It expands body tabs to four spaces, removes the common space
  indentation from nonblank body lines, and leaves prose, fences, CRLF/LF line
  endings, and unmatched fences unchanged.
- **Convert units** replaces explicit numeric measurements with the corresponding
  value in the opposite unit: C ↔ F, km ↔ mi, kg ↔ lb, cm ↔ in, and m ↔ ft.
  Reverse directions use `mi`, `lb`, `in`, `ft`, and `F`. An optional degree sign
  is accepted for temperatures. Spaces or tabs between a number and its unit are
  retained. Scientific notation is accepted, but infinities, NaNs, overflowing
  results, identifiers, and unit substrings are left alone. For example,
  `10 km` becomes `6.21 mi`, `20°C` becomes `68°F`, and `12in` becomes `30.48cm`.
  Converted numbers have at most two decimal places, with trailing zeros removed.
  Compound-unit inference is intentionally unsupported.
- **Transform text** recognizes only an exact, case-sensitive command at the very
  beginning of the draft. The command and whitespace immediately following it are
  removed before transforming the remaining body:
  - `/mock` applies deterministic lowercase/uppercase alternation to cased
    Unicode scalars, starting with lowercase. Uncased characters do not advance
    the alternation. Unicode case expansions are retained.
  - `/uwuify` applies the upstream case-insensitive whole-word substitutions
    (`small` → `smol`, `cute` → `kawaii`, and related rules), or lowercase
    `n`/`l`/`r` replacements when no word rule matches.
    Whitespace, repeated-character tokens and lowercase `https://` URLs are
    preserved. The random ending, automatic send hook and display hooks are omitted.
  - `/reverse` reverses Unicode scalar values, not grapheme clusters.
  - `/morse` maps ASCII letters, digits, and standard punctuation to Morse. It
    inserts one space between symbols and ` / ` between Unicode-whitespace-
    delimited words. Unsupported characters are copied literally; leading,
    trailing, and repeated word-separating whitespace is normalized.
  - `/wordcount` replaces the draft with the body's Unicode-whitespace-delimited
    word count as a decimal number.
  - `/sentences` uppercases the first Unicode scalar at the start of the draft and
    after `.`, `!` or `?` followed by optional closing punctuation and whitespace.
    It preserves whitespace and skips sentence starts beginning with `http`, `https`
    or `ok`, case-insensitively. Unlike upstream's automatic pre-send hook, this
    transformation runs only when explicitly invoked; the exclusion list is fixed.
  - `/upper` and `/lower` apply Unicode uppercase or lowercase conversion to the
    body.
  - `/repeat <count> <text>` repeats nonempty text from zero to 4096 times, with
    generated output capped at one eighth of the SDK I/O byte limit. Invalid,
    oversized or incomplete commands leave the draft unchanged.

  `/mock hello` therefore produces `hElLo`. `/mocking hello`, `/Mock hello`, and
  drafts without one of these exact prefixes are returned completely unchanged.
- **Character count** shows a panel containing Unicode scalar values, UTF-8 bytes,
  UTF-16 code units, and Unicode-whitespace-delimited words. It never replaces
  the draft.

Processing is offline and linear in the bounded SDK input size. Repetition has
explicit count and byte limits; other unexpectedly large generated expansions fall
back to the original draft. The SDK independently enforces its serialized ABI byte
limit. No result is sent anywhere automatically.

Copyright Vendicated and contributors. Licensed under GPL-3.0-or-later; the Serein
port retains those upstream notices in `src/lib.rs`.

## Packaging

Package from `extensions/` with the license text embedded as an inert Wasm custom section:

```sh
python pack.py plugins/offline-composer-tools/manifest.json target/wasm32-unknown-unknown/release/offline_composer_tools.wasm plugins/packages/offline-composer-tools.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The host ignores custom sections, so this does not change the executable ABI.
