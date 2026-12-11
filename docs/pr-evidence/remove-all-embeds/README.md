# Remove All Embeds — demo evidence

Synthetic native `--demo` captures only (no account, no network). Window 1120x760,
`--demo --demo-accent=c084fc`, PrintWindow capture, isolated `SEREIN_DATA_DIR` per run.

- Baseline: commit `41b857bd` (parent of the feature branch), debug build
  `cargo build --locked -p serein --features demo` with
  `CARGO_TARGET_DIR=C:/serein-target-base`.
- After: feature branch head at capture time (`357c4db9`, code-identical to the PR head;
  the evidence commit itself changes no code), same build command.

Scenario: the fixture's latest own message ("You (synthetic)", id 500) carries three
embeds plus image/file attachments. Right-click the message text:

- `before.png` — baseline menu: Edit and Delete, no embed-removal item.
- `after.png` — feature menu: **Remove All Embeds** between Edit message and Delete message….
- `after-dialog.png` — activating it opens the confirmation
  ("Are you sure?" / "This will remove all embeds on this message for everyone." /
  Hold-Shift note / Cancel + Remove All Embeds).
- `after-cleared.png` — confirming clears the embeds (an "(edited)" marker appears and
  earlier messages scroll into the freed space); the message's own image/file
  attachments remain, as they should.

The demo executor mirrors the API arm offline; live Discord acceptance is unverified
(see `docs/discord-compatibility.md`).
