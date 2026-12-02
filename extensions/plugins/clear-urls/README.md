# ClearURLs

Removes known tracking parameters (`utm_*`, `fbclid`, `gclid`, YouTube and Spotify `si`, Amazon `ref`, and similar) from `http`/`https` links in a message as you send it. Code spans and blocks are left alone; the list is built into Serein and works offline. This replaces the manual *Clear URL trackers* action in Offline Composer Tools for people who want it on every message.

Requires the `interface_tweaks` permission and a Serein build that supports the
`clean_outgoing_links` tweak (Preview). The plugin's activation turns the tweak on; disabling the
plugin turns it off. It reads no messages, makes no requests and stores nothing.

Written for Serein from scratch after the Vencord/Equicord plugin of the same name;
no upstream code is used.
