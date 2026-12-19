# Activity Rotator

A Serein plugin demonstrating the preview **scheduled** tick capability: a
rotation tool in the shape of the status-rotation family of client mods
(upstream reference: [EquicordPlus](https://github.com/Chaython/EquicordPlus)
at commit `81419e965380b30c5345c79097a1d9d7d2cbdad5`, GPL-3.0-or-later —
this is a native Serein demonstration, not a direct port of one plugin).

Serein has no persistent plugin process, so the rotation is expressed as a
`scheduled` tick: while the plugin is enabled, a completion-paced tick runs on
the shared extension worker, self-throttles through `tick_ms`, and once the
configured interval has passed advances the contributed custom activity
through the saved list. Publication still follows the account's
activity-sharing preference, and the contribution is revoked when the plugin
is disabled.

The panel saves an application ID, application name, up to eight activity
texts and an interval of 1-1440 minutes in the plugin's granted storage;
activation restores the current entry. Capabilities: `scheduled`, `storage`,
`rich_presence`.
