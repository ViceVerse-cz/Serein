# Loaded Pronouns

A manual, bounded adaptation of EquicordPlus `UserMessagesPronouns`.

Choose **Show Loaded Author Pronouns** from a message menu to display the
author's pronouns when they are already present in the selected guild channel's
loaded member details. The extension does not alter message rendering, request
profiles, use a third-party pronoun service, or infer pronouns from names.

The SDK does not expose arbitrary global user profiles. Direct messages, an
unloaded member pane, a missing profile, and truncated member details can
therefore leave pronouns unavailable. The extension reports that limitation
instead of fetching or guessing.

## Data and permissions

- The `selected_message` grant makes a selected-message reference available;
  the handler uses its channel, guild, and author IDs, not its text.
- `member_details` supplies at most 20 already-loaded member records for the
  selected guild channel. The handler requires channel and guild IDs to match
  the selected message and reads only the matching member's loaded profile
  pronouns.
- The extension makes no network requests, stores no data, and proposes no
  app action.

## Upstream

The behavior reference is
[EquicordPlus `UserMessagesPronouns`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/plugins/userMessagesPronouns).
The port preserves the user-invoked display behavior where Serein already has
the profile data; it does not copy upstream implementation code. The source is
licensed under GPL-3.0-or-later.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p loaded-pronouns
python pack.py plugins/loaded-pronouns/manifest.json target/wasm32-unknown-unknown/release/loaded_pronouns.wasm plugins/packages/loaded-pronouns.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
