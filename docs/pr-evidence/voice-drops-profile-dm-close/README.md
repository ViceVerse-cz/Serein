# Voice drops, partial profiles and DM close

Native synthetic `--demo` captures, Windows 11, 100% scale, 1120x760, debug demo builds
(`cargo build --locked -p serein --features demo`), `--demo-accent=c084fc`.

- Baseline: `c7cccf06`. After: `6f710eb9`.
- `*-dm.png`: `--demo --demo-friends`, pointer on the pinned Robin DM. The hovered row gains the
  close button, and the highlight stops 8 px short of the panel edge.
- `*-channels.png`: `--demo --demo-voice`. Selected channel and voice rows have the same 8 px gap.

The voice and profile changes have no visible demo change.
