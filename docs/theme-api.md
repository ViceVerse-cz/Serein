# Theme API

A `.serein-extension` theme package contains a version 1 manifest with
`"kind": "theme"`, empty capabilities/actions, and a `theme` object. There is no
Wasm module. Import the package from Settings > Themes to try it locally.
The packages in [`extensions/themes`](../extensions/themes) are complete examples.

Theme package IDs are normalized to ASCII lowercase when parsed, so an imported
`Golden-Theme` uses the same identity as `golden-theme`. Other ID restrictions
(including path separators, non-ASCII characters and reserved device names) still
apply. Plugin IDs and reviewed catalog manifests remain strictly lowercase.

The official theme catalog and packages live in [`extensions/`](../extensions/README.md),
including Forest Piano and Soft White Theme. The catalog pins each package to a source
commit, SHA-256 and exact byte length. See that README for publishing.
Normal builds fetch catalog metadata when Themes opens; installation and updates
remain explicit. Installed themes and the last valid catalog work offline.
Local edits/imports are preserved, and updating an inactive theme does not change
the current selection. Removing a listing never uninstalls it from a device.
The eight-installed-theme limit remains unchanged.
Offline test/demo fixtures read those canonical packages from `extensions/`; they are
not embedded in normal builds.

The `light` and `dark` objects each accept `colors`, an optional `backdrop`,
and optional `background` image settings.
Color values are `#RRGGBB` or `#RRGGBBAA`. Supported color names are:

| Area | Tokens |
| --- | --- |
| Surfaces | `base`, `sidebar`, `chat`, `raised`, `hover`, `selected`, `border` |
| Text | `text_strong`, `text`, `muted`, `link` |
| Actions and states | `accent`, `accent_text`, `positive`, `warning`, `danger` |
| Mentions | `mention_bg`, `mention_text` |

`backdrop` is a two-color array for the existing top-to-bottom background
gradient. Omitted colors fall back to the selected built-in appearance; omitting
`backdrop` uses flat surfaces. The user's custom accent takes precedence.
Small controls and popouts composite translucent surfaces into opaque colors.

The optional `style` object customizes shared native controls in both appearances.
Every field is optional; omitted fields use the defaults below. Distances and
font sizes are whole logical pixels, before the user's display scale.

| Field | Default | Allowed range |
| --- | --- | --- |
| `transparency_blur` | `true` (requires Appearance opt-in) | `true` or `false` |
| `transparency` | user Appearance setting | 0–100 |
| `blur` | user Appearance setting | 0–100 |
| `body_size` | 15 | 10–28 |
| `heading_size` | 20 | 12–40 |
| `button_size` | 14 | 10–28 |
| `icon_size` | 20 | 16–24 |
| `small_size` | 12 | 10–28 |
| `monospace_size` | 14 | 10–28 |
| `item_spacing` | [8, 8] | Each axis 0–24 |
| `button_padding` | [12, 6] | Each axis 0–24 |
| `control_height` | 32 | 24–56 |
| `widget_radius` | 8 | 0–24 |
| `window_radius` | 12 | 0–24 |
| `menu_radius` | 12 | 0–24 |

For example, this `theme` value provides a flatter, roomier appearance:

```json
{
  "light": {"colors": {"accent": "#087F8C", "accent_text": "#FFFFFF"}},
  "dark": {"colors": {"chat": "#15252A", "accent": "#55CBD7", "accent_text": "#15252A"}},
  "style": {
    "body_size": 16,
    "icon_size": 20,
    "button_padding": [16, 8],
    "control_height": 36,
    "widget_radius": 2,
    "window_radius": 4,
    "menu_radius": 4
  }
}
```

Unknown fields and out-of-range metrics are rejected before installation.
Existing color-only packages continue to work. Disabling or resetting a theme
restores built-in control metrics as well as colors; `Ctrl+Shift+F12` is the
emergency reset shortcut. Reset keeps installed themes available for re-selection;
Disable removes the selected package and its local data.

The Appearance **Transparency & blur** switch is the device-wide opt-in and requires
restarting Serein after enabling or disabling it. Disabled launches use an opaque
native window and GPU surface, with no blur or transparency compositor requests.
Themes cannot enable window effects while this switch is off. Once enabled, the
optional theme `transparency_blur` value can disable effects for that theme;
omitting it permits effects. Theme percentages override the Appearance defaults.
`transparency` controls how much desktop shows through every surface: the server rail,
sidebars, headers, conversation and composer. The retired `transparent_all` field is
still accepted for older themes and ignored.
These values and theme overrides update live within an enabled session.
`blur` at zero disables native compositor blur; nonzero values request it. Every
supported compositor (macOS, Windows 11 acrylic, KDE and Wayland blur) applies its own
fixed radius, so Appearance and the theme editor show blur as a switch. Systems without
native blur keep translucency.
Setting transparency to zero disables blur and restores the native opaque-window
hint where supported; only restarting with the Appearance switch off releases the
alpha-capable GPU surface. X11 cannot change its native hint after window creation.
The synthetic native preview can opt in without saved settings using
`cargo run --locked -p serein --features demo -- --demo --demo-transparency`.

`icon_size` scales shared icon glyphs relative to the 20-pixel baseline without changing
button hit regions. Custom-painted glyphs and fixed atlas geometry may opt out. **Preview
SDK — PR #937, not yet released.** Older hosts reject unknown `style` fields.

These metrics affect controls that inherit the shared native style. Custom
painted elements, explicit text sizes, fixed-height rows and per-widget padding
or radius overrides retain their own geometry. Shop thumbnails preview palette
colors with omitted values from the built-in preset, not the currently selected
theme or all control metrics. Themes cannot rearrange application panels,
inject CSS/scripts, load fonts from outside the package, fetch image URLs, or change
message data.

## Avatar shape, status rings, gradients, fonts and emoji

These fields are additions on the `theme-features` branch. Hosts without them reject
packages that use them, because unknown fields are refused.

**Avatar shape and presence.** Two more `style` fields:

| Field | Default | Range |
|---|---|---|
| `avatar_radius` | 50 | 0–50, percent of the avatar's size (0 square, 50 circle) |
| `status_style` | `"dot"` | `"dot"` (Discord's corner glyph) or `"ring"` (a ring around the avatar) |

The ring is traced just inside the avatar's edge with a small gap in the surface
colour, so layout is unchanged; it follows `avatar_radius`. Each palette may also
set four presence colors: `status_online`, `status_idle`, `status_dnd` and
`status_offline` (also used for invisible). Omitted ones keep Discord's colors.

**Title bar.** A theme's optional top-level `title` (1–64 characters) replaces the caption
in Serein's own title bar, and the palette color `title_bar_text` colors that bar's text,
icons and window buttons; pair it with a `top_bar` gradient below. On Linux, Serein's own
title bar is opt-in: Settings > General > Custom title bar. Under the system title bar a
theme cannot change it.

```json
"title": "ROBCO Industries (tm)",
"dark": {"colors": {"title_bar_text": "#4AEF98"}, "gradients": {"top_bar": ["#021405", "#000900"]}}
```

**Section gradients.** A palette's optional `gradients` object gives any of
`top_bar`, `server_list`, `channel_list`, `message_list`, `member_list` and
`composer` a two-color top-to-bottom gradient that replaces its flat surface.
`top_bar` covers both the window title bar and the channel header. Over a window
background image each section's coverage from `background.sections` applies to
both stops.

```json
"dark": {
  "colors": {"status_online": "#39FF14", "status_dnd": "#FF0000"},
  "gradients": {
    "top_bar": ["#3A3A3A", "#000000"],
    "channel_list": ["#1A1A1C", "#2E3036"]
  }
},
"style": {"avatar_radius": 10, "status_style": "ring"}
```

**Fonts.** A package may carry `font` (interface text) and `monospace_font` (code),
each a byte array of a TTF or OTF file up to 4 MiB, like `background_image`. The
host validates each face before use; a font the user picked in Appearance still
takes precedence over the theme's. Variable fonts render the interface's regular,
medium and semibold weights. Check the font's licence allows redistribution
(OFL fonts such as Share Tech Mono, DM Mono or Quicksand do).

**Emoji sets.** `emoji_atlas` is a base64 PNG (at most 8 MiB of text) laid out cell
for cell like the bundled Twemoji atlas: 2048×2016 pixels, 64 columns of 32-pixel
cells in `assets/twemoji/index.tsv` order. While it is active, large emoji use the
atlas art too. Build one from an openly licensed set (Noto Emoji, OpenMoji, Fluent)
with `tools/generate-emoji-set.py`, which keeps Twemoji for anything the set lacks. It
searches subfolders and accepts code-point (`1f600.png`) or Discord shortcode
(`grinning.png`, `wave_tone1.png`, `flag_us.png`) file names:

```sh
python3 tools/generate-emoji-set.py --source noto-emoji/2D/png/72 \
  --package my-theme.serein-extension --out my-theme-noto.serein-extension
```

Apple, Samsung, Facebook and WhatsApp emoji are not licensed for redistribution.
Only theme packages may carry fonts or an emoji atlas; plugins may not.

Run the offline validation/application example with:

```sh
cargo run --locked -p ui --example theme_api
```

## Theme maker and embedded backgrounds

Settings > Themes > Create theme opens the editor inside the Themes settings page.
Basics, Background, Colors and Advanced tabs keep required identity fields visible
and related controls together. Preview and Save stay above the scrolling controls.
Background shows a clickable synthetic app map: select a top bar, list or message
area to edit that section's opacity. The image is shared, while colors and surface
opacity can differ between Dark and Light. Choosing Save opens the tab with the
first invalid field and shows a nearby error.
The selected image has its own thumbnail. Customize on an installed theme or
offline demo fixture creates a new unreviewed identity; demo fixtures do not
require installation first.
Local themes retain their Edit theme action and save to the same identity.
Installed inactive themes show Use theme, which switches and persists the active
appearance without reinstalling. A filled Active badge identifies the current theme;
Disable remains a separate action that removes the installed theme and its data.
Clicking an installed theme or demo fixture thumbnail temporarily previews its
appearance in the app. Remote themes must be installed first.
Back to themes restores the saved appearance and discards the temporary preview draft;
Customize restores the saved appearance and opens that draft in the editor.
Colors, alpha, gradients,
typography, spacing and corners use the fields and bounds above. Preview in app
temporarily applies the draft and closes Settings to show the normal conversation
view, including the current account's loaded conversations. A persistent
Back to theme editor button restores the saved appearance and reopens the same
draft. Opening Settings again also ends preview; edits remain available. Preview
does not save changes or send messages. Save and apply uses the existing
installed-theme store, while Export writes a portable `.serein-extension` package.
Local saves can replace only a theme previously created by the editor; imported
or reviewed packages must be duplicated first. The eight-theme limit still applies.
A local theme may leave the manifest `source` empty. Catalog entries still require a
credential-free HTTPS source repository. Complete source, author and licensing
metadata before sharing a package, and include attribution required by image licenses.

A theme package may contain one `background_image` field: a JSON byte array holding
a PNG or JPEG, at most 2 MiB compressed. There are no paths or remote image URLs in
the package. Both palettes share this image and can set different image settings:

An optional, separate `cover_image` byte array holds a PNG or JPEG for the theme
card in Settings > Themes. It is also capped at 2 MiB, uses the same static-image
decode limits, and shrinks to at most 640 x 360 for the card. The card center-crops
the image to 16:9; removing it restores the automatic palette preview. It has no
effect on the conversation background. Local themes made in the editor, including
copies of installed themes, can be edited and saved with their existing ID. Imported
and catalog themes must be duplicated before saving, so their package is preserved.

```json
{
  "background": {
    "opacity": 100, "fit": "cover", "target": "window",
    "sections": {
      "top_bar": 85, "server_list": 85, "channel_list": 85,
      "message_list": 75, "member_list": 85, "composer": 90
    }
  }
}
```

Opacity is an integer from 0 to 100. Fit is `cover` (center crop) or `contain`
(centered whole image); defaults are 25 and `cover`. Target is `chat` for the message
area or `window` for the whole-window backdrop. Missing targets retain `window`
for existing packages; newly chosen editor images default to the whole window.
The optional `sections` object sets independent surface coverage, from 0 (clear)
to 100 (solid), over that one image. It covers both title/channel bars, the server
rail, the left DM/channel list, message list, right member/search list and the
message input area. These percentages affect surface fills, not their text or
controls. Missing section fields use the defaults shown above. Older packages
without `sections` retain their previous chat/window behavior.
A missing setting inherits the
underlying image settings. A supplied background object replaces those settings
when an appearance plugin overlays the selected theme. Plugins cannot supply bytes,
open an image file, or fetch an image URL.

Preview `tick` actions may replace a plugin's appearance overlay over time. The host
eases shared hex color keys from the currently displayed value; background settings,
style metrics and keys present on only one side change immediately.

Images are decoded on the extension worker, with at most 4,096 pixels per edge,
4,000,000 pixels, and 32 MiB decoder allocation. Only a static decoded image is used.
Invalid images fail before installation or export. The 16 MiB serialized package
limit includes both embedded byte arrays. Older packages remain valid and keep their
appearance; older clients may reject packages with the new background fields.

Legacy message-area images paint above the chat surface and below messages, clipped
to the message area. Whole-window images paint after the base/gradient and before
main surfaces. With `sections`, each main surface gets its own coverage, so changing
one section does not change its neighbors. Popouts and small controls keep their
readable composited surfaces. Opacity changes reuse the texture;
changing, removing or resetting the background releases the previous texture.
The custom accent preference still overrides theme accents, and Ctrl+Shift+F12
remains available during editing and app preview.
