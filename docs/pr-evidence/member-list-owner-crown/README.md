# Member-list owner crown evidence

Synthetic captures only; no account, network or live Discord session was used.

- Baseline: `origin/main` at `5dabd113` (standalone worktree).
- After: `feat/member-list-owner-crown` at `fecbd1a1` (the evidence commit changes only this directory).
- Both images were rendered through `ui::MessagingUi::show` with `test_support::demo_state()` in a
  temporary eframe/wgpu screenshot harness at 1120×760, dark theme, 100% scale, English locale.
- This host lacks the GTK 4, WebKitGTK, Pango and gdk-pixbuf development files required to build
  the `serein` desktop binary, so the standalone harness avoids `platform` and desktop window
  chrome. The UI crate and synthetic fixtures are the same as the app; native desktop integration
  is absent from these captures.
- The server scenario sets synthetic guild 10's owner to Robin (`Id(2)`) in the after build. The
  baseline permission model already has `permissions::Guild.owner` and applies owner updates in
  `client_core::permissions::Event::Owner`, but the baseline synthetic
  `test_support::permission_snapshot` initializes that field to `Id(u64::MAX)` (no visible
  member), so no crown appears in the baseline capture. The after override exercises that existing
  guild-owner path.
- The group DM scenario sets synthetic group DM 29's new channel `owner` field to Robin (`Id(2)`)
  in the after build; the baseline `model::Channel` has no channel-owner field, so group DM
  ownership could not be represented before this change. Messages, members, viewport, theme and
  display scale are otherwise identical between the baseline and after captures.

`before.png` / `after.png`: guild member list; the crown is absent before and sits immediately
right of `Robin (synthetic)` after, while message authors remain unchanged.

`before-group-dm.png` / `after-group-dm.png`: group DM member list; the crown is absent before and
sits immediately right of `Robin (synthetic)` after, while message authors remain unchanged.
