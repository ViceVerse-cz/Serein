# Show Roles in Chat

A manual, bounded adaptation of EquicordPlus `ShowRolesInChat`.

Choose **Show Highest Loaded Role** from a user's context menu to display the
highest role that can be determined from that user's already-loaded member
record and the matching guild's loaded role labels. The action requires the
selected context's guild and channel to match the fresh member-details
snapshot.

The extension does not add automatic chat decorations or role-hiding settings.
If the member's role IDs or the role catalog is partial, a role label is
missing, or multiple roles tie at the highest supplied position, it reports
that the highest role is unknown instead of guessing. Role positions are the
host-supplied ordering value; the extension does not inspect permissions or
infer a complete hierarchy.

## Data and permissions

- `context_menus` lets the user invoke the action for one selected user.
- `member_details` provides up to 20 already-loaded member records and up to 32
  already-loaded role labels from a matching selected guild channel.
- The handler checks the selected user, guild and channel IDs before reading
  role data. It requires a complete role-ID list and catalog for the selected
  member before reporting a highest loaded role.
- The extension makes no network requests, stores no data, and proposes no
  app action.

## Upstream

The behavior reference is
[EquicordPlus `ShowRolesInChat`](https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/showRolesInChat).
The port adapts its highest-role display to a user-invoked panel action; it
does not copy upstream implementation code. The source is licensed under
GPL-3.0-or-later.

## Build and package

Build from `extensions/`:

```powershell
cargo build --locked --release --target wasm32-unknown-unknown -p show-roles-in-chat
python pack.py plugins/show-roles-in-chat/manifest.json target/wasm32-unknown-unknown/release/show_roles_in_chat.wasm plugins/packages/show-roles-in-chat.serein-extension --license licenses/Equicord-GPL-3.0.txt
```

The source is present on the feature branch, but the catalog package is not
available until the Wasm module is built, reviewed and packaged.

## License

GPL-3.0-or-later. See the repository license and third-party notices.
