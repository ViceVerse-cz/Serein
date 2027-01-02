# Serein interface direction

Serein follows the familiar three-column messaging layout and density of a modern desktop chat
client, but it is not a visual clone: it uses its own cool blue-grey neutrals, the Serein azure
accent, softer corner radii and its own server-rail selection language. The palette, typography
and spacing live in `crates/ui/src/design.rs`; every view resolves colours through
`design::palette(ui)`.

## Theme tokens and presets

The `Palette` carries surface roles: `base` (title strip, server rail and member list), `sidebar`
(channel list), `chat`, `raised` (composer, cards, search field, popovers), `hover`,
`selected`, `border`, `text_strong`/`text`/`muted`, `link`, `accent` (Serein azure `#1a72e8`),
presence
colours, mention colours and an optional two-stop `backdrop` gradient. `canvas` and `surface`
remain as aliases of `chat` and `sidebar` for older call sites.

A process-wide `Variant` recolours the whole application on top of egui's light/dark preference:

| Preset | Surfaces |
|---|---|
| Serein | House neutral greys: dark (`#0e0e10` / `#141416` / `#18181b` / `#202023`) or light (`#e4e4e7` / `#f2f2f4` / `#fcfcfc`), following System/Light/Dark |
| Eclipse | Deep black surfaces for OLED displays; light (`#f4f4f6` / `#f8f8fa` / `#fcfcfc`) |
| Slate | Blue-grey surfaces: dark (`#1b1f2a` / `#262b38` / `#2c3140`) or light (`#d5dbe6` / `#e6eaf1` / `#f4f6fa`) |
| Nightfall, Ember, Verdant, Afterglow | Gradient backdrop under translucent surfaces: a deep one under black coats, or a pastel one under white coats in light mode |

Gradient presets paint a full-window mesh in the background layer each frame and use
translucent panel fills. Translucent coats stack, so the title bar, server rail, account strip and
member list each paint exactly one (`design::layered_sections`). Every preset follows
System/Light/Dark. Presets are chosen from the account card's
settings menu (swatch row) and persist in the application-wide SQLite `theme_variant` row next
to the light/dark appearance; unknown keys fall back to Serein. The keys written by earlier
builds (`onyx`, `ash`, `midnight-blurple`, `crimson-moon`, `forest`, `sunset`) still resolve to
their renamed presets, so a stored preference survives the rename. `--demo --demo-theme=<key>` and
`--demo-light` open fixtures in a preset for screenshots; `--demo-accent=rrggbb` previews a custom
primary colour.

User settings (`settings.rs`, laid out by `settings_page.rs`) open on Quick Settings, the few options
most people change. Every page is one centred column of titled sections separated by rules, not
boxed cards; the sidebar lists the open page's sections and follows its scroll. Fold rarely changed
options with `settings_page::more` and point to neighbouring pages with `settings_page::related`.

While the desktop shows through the main window, its stock buttons, fields and separators use the
composer's glass and hairline (`design::frost_controls`); menus and dialogs stay opaque.

Message cards use a thin tint only on the conversation surface when chat is translucent.
Search previews, profile code blocks, component modals and opaque component containers keep
their normal card/code fills. Pending upload cards and their preview wells retain their
palette surfaces in both message and forum composers, independently of chat transparency.

## Brand mark and server rail

The application mark is the Serein chat-wave (`assets/brand/`), not a third-party logo. Its
silhouette is rasterized into the shared icon atlas as `serein-mark` and painted wherever the
client identifies itself: the loading screen, the sign-in card and its button, the login header
and the Direct Messages tile at the top of the server rail.

Server tiles keep one constant rounded-square silhouette instead of morphing between a circle and
a squircle. Selection and unread state are shown by `notifications::rail_indicator`: a 3px accent
underline below the tile (wide when selected, narrower on hover), a short neutral tick for unread,
and a 2px accent ring around the selected tile. Controls use an 8px widget radius and 12px
window/menu radius, softer than the 4px/8px pair the layout started from.

## Typography

Inter (Regular, Medium, SemiBold, and Light for the `light_text` tweak; SIL OFL 1.1) leads proportional text; egui's default faces and
the bundled Noto CJK/Arabic fallbacks follow in every family. egui has no synthetic bold, so
`design::semibold`/`design::medium` select the heavier families for author names, headings,
channel names and uppercase 12px eyebrows. Body is 15px, small 12px. Until `fonts::install`
marks a context, the weight families resolve to the default face so headless tests never
reference an unknown family.

Appearance → Typography can import one TTF or OTF file up to 8 MiB, apply it immediately,
or reset to Inter. The selected face leads all proportional families; variable fonts use
400/500/600 weights while static fonts retain their supplied weight. Code stays monospace,
and bundled/system missing-glyph fallbacks remain available. A bounded local copy survives
restart and logout; import and persistence failures leave the current font in use.

Text is rasterized by egui on the CPU as grayscale coverage, not by DirectWrite or Core Text.
That cannot reproduce ClearType. `design::apply` turns TrueType hinting off and sub-pixel
binning on. Dark mode remaps coverage with `FontColorTransferFunction::Gamma(0.5)`. Light
mode leaves the transfer function off. Inter faces set `FontTweak.hinting` to `Some(false)`.
The bundled faces remain upstream's hinted TrueType builds. See `assets/README.md`.

Each ramp suits text that contrasts with its appearance: light on dark in dark mode, dark on
light in light mode. While a theme's accent text falls on the far side of its accent, such as
black on a light purple, `design::ink_family` lays out text on that fill in twin faces that
carry the other ramp, so labels keep the designed weight instead of the ramp for the wrong
polarity. The twins share their sources' bytes, lay out exactly like them and are published
only while such a palette is active.

## Layout

- 36px title strip (`base`): hidden native title bar on macOS with traffic lights inline, centred
  context title, session status text and an OFFLINE PREVIEW / EXPERIMENTAL pill. Eframe centres the
  native macOS buttons in the active title strip every frame, including after resizing or zooming;
  sign-in and login use their taller headers. Windows renders native-fidelity caption buttons
  (minimize, maximize/restore, close) flush in the top-right corner, and resize hit testing excludes
  the caption area so corner clicks hit Close. Windows and macOS General settings can hide the app strip
  and use native window decorations instead. Linux always omits the app strip and defaults to system
  decorations, with the Adwaita Wayland fallback on GNOME. General → Window can hide Linux decorations
  immediately for tiling window managers; the device preference also applies at startup.
- 64px server rail (`base`): 40px home button and server icons (circle, rounded square when
  hovered/selected), white edge pill (8px unread, 20px hover, 40px selected), red mention badges.
  The Show server list setting and the Toggle Server List shortcut hide it. The column keeps
  its width and the lists take the rail's 64px, so the account card below keeps its width. A
  28px home button sits beside the server name, and the lists' left corners are square.
  Hovering a tile opens one card (`design::rail_card`) with the name in bold, followed by voice
  avatars or a folder's server count when there are any.
- Dragged channels, pinned messages and voice members (`drag.rs`) lift a copy of their own row,
  icons and avatars included, which follows the pointer inside the list while the original dims.
- The lists and conversation share one rounded surface beside the rail. Channel sidebar
  (240px default, resizable): 48px header with the server name, category eyebrows with chevrons,
  32px rows with `#`/speaker/forum/thread glyphs, `selected`/`hover` fills, unread edge pill,
  mention badge; DM rows are 44px with 32px avatars. Forum rows open their post archive.
  Channel settings lead with the channel and its category, then Overview, Permissions, Invites and
  Integrations. Permissions opens with whether the channel follows its category (Sync Now copies the
  category's overwrites into the draft) and the private switch, whose card groups direct grants and
  inherited access. Advanced permissions below pairs a roles/members column with a searchable list of
  deny / inherit / allow rows; the list is the role editor's own table without server-only entries.
  Account card at the bottom (`raised`, avatar with presence dot, name, status, settings gear).
- Conversation header (48px): channel glyph (with the list's lock corner) or DM avatar, semibold name,
  the channel description on one line (hover shows all of it), then icon buttons
  (reload, threads/archive, pins, member list toggle), a 144px search field and DM call/voice
  controls. A thin notice strip appears only for loading/stale/archive/history states.
- Split chat: from 760px of body width, a thread or forum post opens in a right column beside its
  parent, and a voice channel's text chat beside its stage. The column starts at 42% of the body
  (352–480px) and resizes, with its own header (glyph, name, `⋯`, close). A dragged width is remembered on
  this device, separately for threads and voice chat; a narrow window only limits it, and Reset layout
  clears it. One conversation is active at a time; the
  other column renders its parked window, and a press in it activates it in place. A forum post adds
  a React to Post / Follow bar under its opening message. Closing returns to the parent, and Open in
  Full View gives the thread the whole body. Narrower bodies show one conversation as before.
- Sheets: the split chat column is its own rounded sheet. An 8px seam in the title bar's colour runs
  down between it and the conversation (`design::paint_seam`). The member list shares that colour, so
  it continues the title bar around the conversation's rounded edge.
- Motion (`crates/ui/src/motion.rs`): menus, submenus, dialogs and popouts grow from where they were
  opened (about 110ms) and fade on close (about 75ms); a sheet glides in when it opens. Only painted
  shapes move, so clicks and focus never wait. Appearance › Motion offers Sync with system (default), On and Off;
  reduced motion zeroes `animation_time`, so new animations should derive from it or `motion::time`.
- Menus: every context menu, dropdown and submenu is built from `crates/ui/src/menu.rs` rows (34px,
  14px medium labels, optional leading icon/role dot/avatar and subtext, trailing chevron, checkbox,
  radio or check). Separators collapse around absent groups. Roles are picked from one component,
  `role_picker.rs`, in the member menu, the profile card and the Members page.
- Search → More filters → Date uses removable calendar rows. Before and After can be
  combined into a range. During matches one day, with UTC boundaries consistent with
  typed date filters. Date changes take effect when Apply filters is selected.
- Timeline: 16px gutters, 40px avatars, content at 72px, medium-weight author names, 12px muted
  timestamps, `hover` row highlight, date dividers with a centred label, red "New messages"
  divider, floating hover toolbar overlapping the row above. Normal hover follows quick
  reactions → Translate → Add Reaction → Edit → Reply → More. Shift hides quick reactions and More
  and exposes Copy ID/Link, Mark Unread, Pin, Reply, Translate, Add Reaction, Edit, Forward, then a
  red Delete. Right-click and Shift+F10 retain the full menu in either mode. Copy Text stays in
  that menu. Translate requests an offline translation of that message from the installed
  Firefox Translations model; the translated body replaces the original with a "Translated from"
  footer and a Show original toggle. A missing model shows a download popover anchored to the
  message, never a browser handoff. When the catalog itself is unavailable the footer shows the
  failure; open Settings › Language & Time › Translation to retry the catalog fetch. Message text stays on the device; results are session-only. A bookmark is not
  shown because Serein has no bookmark store/service path.
- Settings › Language & Time › Translation mirrors Firefox's language manager: it chooses the
  target language (default: display language), lists each downloadable language with its full
  download size, shows download progress and failed/retry rows, and confirms deletion before
  removing a language's models. Downloads use Mozilla's released desktop catalog with hashes
  verified before files enter the bounded local model store.
- GIF, sticker and emoji picker: pill tabs, one search field and a footer naming what the pointer is
  on. Stickers sit four to a row under collapsible server sections, with a rail that jumps to each;
  people who can manage a server's stickers get an Add Sticker tile.
- The composer (`composer_dock.rs`) keeps the account card's 8px margins and hairline. Messages reach
  its edge unshaded and fade out behind it by its middle; where the desktop or an image shows through
  they end at the edge instead.
- Composer: rounded `raised` bar with attach (+), placeholder `Message #channel`, emoji picker
  and send icons; a character counter appears within 200 characters of the limit.
  Typing `@game` offers a game-search option. Selecting it leaves an `@game` filter chip
  and opens a scrollable catalog above the composer; names match case-insensitively by
  prefix and substring, including multiword names. Click, Tab or Enter inserts a game
  name/icon chip while retaining the application reference in the editor's text model.
  Arrow keys select results and Escape dismisses the picker. Loading, no matches and an
  unavailable catalog have explicit states; Retry (or Enter in the failed picker) retries
  a failed lookup. Empty or loading results leave Enter available to send the draft and
  Tab available for normal focus navigation. The catalog also resolves game references
  in messages and reply previews.
  Leading `@silent` is offered in autocomplete for new messages and shows a quiet-send
  indicator below the editor; confirmed messages carrying the suppression flag show the
  same indicator. `@time` opens a native timestamp dialog without sending or changing the
  draft. Date, time and an explicit UTC offset start from the current local clock. The
  dialog offers the default timestamp format and all nine documented Discord styles, with a local
  preview and raw syntax. Insert replaces only the original shortcut in the unchanged
  draft; Cancel/Escape preserves it. Conversation, account or edit-target changes close
  the dialog. The shortcut also works while editing a message; `@silent` remains literal
  in edits and is not suggested there.
  Escape that nothing else claims (no overlay, popup, picker, edit, reply or other focused
  field) marks the open channel read, clears the New Messages bar and returns to the present.
- Member list (240px): ONLINE/OFFLINE eyebrows with counts; group DMs show a localized
  Members — N heading including the current account, updated with participant changes. 42px rows with
  presence dots, custom status and hover fill; opens a Members window on narrow layouts.

Confirmed empty guild text, announcement and thread histories show a welcome above the
composer: a circular channel-kind icon, a wrapped semibold channel heading and a short
description, using the active palette. Loading, unavailable, incomplete and historical
pages keep their existing status treatment; pending messages suppress the welcome.
`--features demo -- --demo --demo-empty-channel` previews this state offline;
`--demo-empty-channel-long` exercises a long Unicode name and `--demo-light` selects light mode.

Loading states are static skeletons from `crates/ui/src/skeleton.rs`: one fill colour (card and
panel frames and form controls use fixed lighter tints of it, so the data on them stays
legible), the real headings kept, and one accessible label per region. Action and media spinners
remain. Avatars, server and group icons, badges, role and app icons, game covers and banners
show a neutral placeholder while their image downloads, and initials, the generic glyph or the
fallback colour only once the image failed or stalled for 30 s.

`--demo-loading` leaves every fixture fetch unanswered, so loading states stay on screen; it also
withholds the synthetic artwork (avatars, icons, badges, covers, banners) and keeps open profile
cards loading. It combines with the surface flags (e.g. `--demo-pins`, `--demo-gifs`,
`--demo-server-settings`). `=partial` instead keeps the latest history page and the first People
rows with their artwork, so only older history and further People rows stay pending.

Channel references and bare Discord message links share one inline pill. The leading icon
distinguishes text, announcement, voice, thread, forum, forum post, direct and group
conversations; message links append a chevron and message glyph, or the post name for forum
posts, and links to another joined server lead with its icon and name. Pills wrap like text,
keep one hit region per row and one keyboard stop, and expose a localized accessible label.
Destination names come only from metadata the session may view and read; hidden or unknown
targets show `unknown-channel` or `unknown-conversation`. Untrusted names are sanitized and
bounded before layout. Masked links retain their text, inline/fenced code stays literal, and
hidden spoilers remain concealed. Drag selection copies a link pill's original URL, and two
adjacent copies of the same URL stay separate. Click, Enter and Space activate native
navigation; the timeline centers and briefly highlights the exact target.
`--features demo -- --demo --demo-message-links` exercises these states with an offline
fixture; `--demo-light` selects the light appearance.

Icons are [Phosphor Icons](https://phosphoricons.com) 2.1.1 (MIT) in the fill/bold weights,
rasterized once into `assets/icons/atlas.png` (37 white glyphs in 64px cells) and tinted at
draw time by `crates/ui/src/icons.rs`; there is no icon font. Standard icon buttons use a 70%
glyph/hitbox ratio (20px on a 28px button), quick reactions use 22px idle/24px hovered glyphs,
and Delete uses its semantic danger color. `style.icon_size` scales shared glyphs by a bounded
16–24px baseline without resizing hit regions. Provenance and the regeneration command are in
`assets/icons/README.md`. The profile popout keeps its 300px Discord-style card.

Shortcut capture also accepts egui's browser, media and system keys, including Caps Lock,
Pause and the macOS Fn key, when the OS delivers them to the focused window. These bindings
persist through the existing device settings. Global availability remains limited by the
native shortcut adapter; unsupported global bindings continue to work while Serein is focused.

Voice follows Discord's call screens: a black stage with 80px participant avatars (DM calls,
above the conversation) or 16:9 tiles with name badges (guild channels), a bottom control bar
of dark pills (mute with settings chevron, camera, screen share, activities, soundboard, more)
and a red hang-up button, a green "In a call" badge in the header, mute/deafen toggles in the
account card, and a "Voice Connected" panel above it while connected. While this device's
screen share is capturing, a live section above "Voice Connected" shows the source, chosen
height/frame rate and a stop control. Activities and soundboard are shown disabled.

A Stage keeps that call layout: a topic header with the live state, the same 16:9 tiles for
speakers, and collapsible sections for raised hands and the audience, which renders at most 120
avatars. Only people who can manage speakers see the requests section; others see a hand badge.
Dragging a DM call's lower edge resizes it, and the height is remembered per layout (voice, video).

Settings > Chat also offers an original native adaptation of Equicord's `noBlockedMessages`
behavior (upstream reference `0d4da19faff378b7f62fd7fd31e78499a5e03e5b`, GPL-3.0-or-later), not
its renderer patches or another restrictions manager. The default-off preference filters visible
rows from known blocked authors through the existing bounded timeline iterator; a second option
includes known ignored authors. It covers thread starters and removes the row from virtual-list
measurement rather than leaving blank space. Unknown relationship state stays visible, retained
messages are unchanged, and unread/read behavior is not rewritten. Both choices are device-local
and survive restart; no new endpoint, account list, per-message ID store or server write exists.

With the preference off, consecutive messages from known blocked (or ignored) authors fold into
one Discord-style row: an eye-slash glyph in the avatar column, muted "N Blocked Messages" text,
an em dash and a link-colored "Show messages" action that becomes "Hide messages" while the run
is open above its messages. The bar keeps its place on screen when a run opens or closes, day and
"New messages" dividers end a run, and opened runs reset when the channel changes.

## Verification notes

Native macOS captures at 1120×760 in Serein dark, Eclipse, Slate, Nightfall and light were
inspected on September 10, 2026 with the offline fixtures (`--demo`, `--demo-chat`,
`--demo-notifications`, `--demo-voice`). Keyboard reachability of channel rows, the forum row,
toolbar actions and members is covered by headless egui tests. Screen-reader/IME behaviour and
Windows/Linux rendering (including the inline title bar, which is macOS-only) remain unverified.
Palette contrast is asserted by a unit test for every opaque preset: body text ≥ 7:1 on `chat`,
muted text ≥ 4.5:1 on `sidebar`, accent text ≥ 4.5:1 on `accent`. Gradient presets are checked over both ends of their backdrop:
body text ≥ 4.5:1, muted text ≥ 4.5:1 in light and ≥ 3:1 in dark mode.

The empty-channel welcome was inspected natively on Ubuntu 26.04.1 at 1120×760
and at 760×520 with a long Unicode name in light/dark mode. The committed pair
uses an isolated Xvfb display; the offline composer was also exercised by typing
and pressing Enter, which replaced the welcome with the synthetic message.

Server Notification Settings are available from the server dropdown and server
icon context menu, independently of administrative Server Settings. The shared
modal uses four radio choices, mute and mention-suppression switches, and an
explicit Save changes action. The content scrolls in short/narrow viewports while
the footer remains accessible. `--demo --demo-chat --demo-server-notifications`
with `--features demo` opens the synthetic editor without contacting Discord.

Poll cards follow the desktop layout shown in Discord's
[Polls FAQ](https://support.discord.com/hc/en-us/articles/22163184112407-Polls-FAQ):
a question above stacked, left-aligned answer rows, right-edge selection circles
and checkmarks, separate vote counts and percentages, and a compact vote/expiry
footer. The card spans up to 472px including padding. Long answers wrap while
their selection markers stay aligned; narrow result rows put tallies beneath the
answer. Colors continue to resolve from the active Serein palette.

Once results show, an answer row with votes opens the list of its voters. The footer's vote count
opens the first answer that has votes, including before voting. The dialog is titled with the
answer and lists accounts like the reaction dialog, without answer tabs.

Open poll creation from Create a poll in the composer's `+` menu.
The creation dialog uses uppercase field labels, inset question/answer fields,
answer removal icons, a duration row and a separate footer with multiple-choice
and Post controls. Its content scrolls while the footer remains available. Escape,
the close icon and a backdrop click dismiss an idle editor; a pending submission
keeps it open. Unknown results and expired but unfinalized polls retain explicit
status text. `--features demo -- --demo --demo-polls` previews the fixture offline.
