# Serein's egui fork

Source: GitHub `emilk/egui`, commit `74e4dac7ac472446af76e8e6ec85581bb777fdfb` (egui 0.38.1
plus unreleased `main`, December 17, 2026), MIT OR Apache-2.0. Each crate directory is the output of
`cargo package --no-verify` for that crate after applying `patches/` on top of that commit:
it keeps upstream sources, the original manifest (`Cargo.toml.orig`) and both license files.
The packaged manifests point their egui-family dependencies at the same git revision as the
Serein workspace, and the root `[patch."https://github.com/emilk/egui"]` table maps the six
vendored crates here, so Cargo resolves one copy of each. Unpatched egui crates (`emath`,
`ecolor`, `epaint_default_fonts`, `egui_glow`) still come from the pinned git revision.
Serein's workspace `Cargo.lock` controls resolution.

## Patch series

`patches/` holds the series as `git format-patch` output, in application order. Upstream pull
requests are squashed from the PR head that was reviewed; all of them are unmerged upstream
(Preview) and may change before they land. Upstream merged #8766 (Control-click as a secondary
click on macOS), so that patch was dropped when moving to this revision and the later patches
were renumbered.

| Patch | Upstream | Crates | Effect |
| --- | --- | --- | --- |
| 0001 | [#8768](https://github.com/emilk/egui/pull/8768) | `egui`, `eframe` | `App::repaint_on_window_event`/`repaint_on_device_event` and `RawInput::repaint_on_pointer_move` let an app skip motion-only repaints. Serein declines repaints for raw device motion only. |
| 0002 | [#8775](https://github.com/emilk/egui/pull/8775) | `egui` | Dragging an `egui::Window` title bar no longer accumulates rounding drift. Combined with upstream #8955: `current_pos` still applies in title-bar drag mode when no drag is held. |
| 0003 | [#8710](https://github.com/emilk/egui/pull/8710) | `egui-winit` | Mouse buttons are not dropped after `CursorLeft` (Windows reports it when another window appears over the pointer). |
| 0004 | [#8764](https://github.com/emilk/egui/pull/8764) | `egui` | A click elsewhere takes focus from a widget only when that widget is shown. |
| 0005 | [#8801](https://github.com/emilk/egui/pull/8801) | `egui-wgpu` | `SurfaceConfig::pre_present_notify` (default on, unchanged behavior) can be turned off for immediate viewports on Wayland. Serein keeps the default. |
| 0006 | Serein | `egui-winit` | Windows drag repaints and Wayland image paste, described below. |
| 0007 | Serein | `epaint` | Opt-in RTL shaping metadata for logical message layout, described below. |
| 0008 | [#8774](https://github.com/emilk/egui/pull/8774) | `epaint` | Invisible shapes between two images on the same texture no longer split their draw batch. |
| 0009 | [#8732](https://github.com/emilk/egui/pull/8732) | `eframe`, `egui-winit` | Every native window gets the app's initial light/dark theme before it is first shown. Supersedes #8730. |
| 0010 | [#8737](https://github.com/emilk/egui/pull/8737) | `eframe` | A root window built with `with_visible(false)` stays hidden after the first frame. Serein's root is not built hidden. |
| 0011 | [#8785](https://github.com/emilk/egui/pull/8785) | `egui` | The AccessKit root window node is named after the viewport title. |
| 0012 | [#8810](https://github.com/emilk/egui/pull/8810) | `eframe` | Child viewports get their own AccessKit adapter. |
| 0013 | [#8799](https://github.com/emilk/egui/pull/8799) | `egui` | Resizing a panel below its content's minimum no longer shrinks its clip rect past that minimum. Rebased onto #8902's resize-line `HighlightState`. |
| 0014 | [#8705](https://github.com/emilk/egui/pull/8705) | `egui` | Explicitly sized widgets keep their size in sizing passes, so a bottom-pivoted `Area` no longer jumps on its first frame. The PR's demo snapshot image is not carried. |
| 0015 | [#8722](https://github.com/emilk/egui/pull/8722) | `egui`, `egui-winit`, `eframe` | Native and web key events keep keypad Enter's physical key; the logical key stays `Key::Enter`. |
| 0016 | [#5180](https://github.com/emilk/egui/pull/5180) | `egui` | Right-clicking a `TextEdit` keeps its cursor and selection (completed by 0018). |
| 0017 | [#8734](https://github.com/emilk/egui/pull/8734) | `egui` | A `ScrollArea` that cannot scroll on an axis passes that axis's scroll target to its parent. |
| 0018 | Serein | `egui` | Fixes 0016 for a right-click whose press and release arrive in one pass: it checked the button's state after the pass, so the cursor still moved. Adds `tests/text_edit_right_click.rs`; suggest upstream on #5180. |
| 0019 | Serein | `epaint`, `egui_system_font_provider` | Emoji-presentation clusters (🆕, or ♾ with U+FE0F) use a face that draws them in color instead of an earlier text font's plain glyph, and the system font provider asks for the emoji font first. Text presentation is unchanged. Fixes #913. |
| 0020 | [#8698](https://github.com/emilk/egui/pull/8698) | `epaint`, `egui` | Right-to-left runs get one glyph per char instead of `2n - 1`, so editor cursors stay inside the text (End then Ctrl+ArrowLeft in Arabic text no longer overflows). Merged with 0007's direction override, and ported to harfrust 0.15's in-place `Buffer`, which the PR head predates. |
| 0021 | Serein | `epaint` | Laying out a multi-paragraph job one paragraph at a time keeps an empty first section, which carries `Label`'s wrap indentation, so text continuing a line after an inline widget (a heading after a channel chip) is no longer painted over that line. |
| 0022 | Serein | `epaint` | The glyph atlas starts over once it outgrows 16 MiB, described below (lowered to 6 MiB with explicit trim in 0039). |
| 0023 | Serein | `egui` | Opt-in `SelectionOrder` keeps a label selection whose ends scroll out of a virtualized list, described below. |
| 0024 | Serein | egui | Exposes an explicit TextEdit undo checkpoint for the message composer. |
| 0025 | Serein | `eframe`, `egui-wgpu` | Paint-only frames: the root viewport's last pass is presented again without running the ui, described below. |
| 0026 | Serein | `egui-winit` | A pasted lone file path also sends the image copied beside it, described under image paste below. |
| 0027 | Serein | `epaint`, `egui` | `FontTweak::color_transfer_function` gives one face its own coverage ramp, described below. The font tweak UI hunk moved to `style/text_style.rs` (#8977). |
| 0028 | Serein | `eframe`, `egui-wgpu`, `egui-winit` | Bounds deferred native input and applies managed texture updates and frees while hidden (extended for Windows hidden-to-tray and swapchain drop in 0041). |
| 0029 | Serein | `egui` | With no widget focused, the label holding a text selection is reported as AccessKit focus, and `Context::register_accesskit_parent` is public; described below. |
| 0030 | [#8881](https://github.com/emilk/egui/pull/8881) | `egui`, `egui-winit` | On macOS a smooth-scrolling mouse (no gesture phase) is a `Wheel`, not a `Trackpad`: no rubber-banding, no second easing, and one `Line` event scrolls at most a page. |
| 0031 | Serein | `egui` | `InputState::scroll_anchor` scrolls the innermost `ScrollArea` at a point (or the one it names), wherever the pointer is; a press in a margin finds the closest area on its layer within 64 points. Serein's middle-click autoscroll drives any scroll area through it. |
| 0032 | Serein | `egui-wgpu` | Surface sizes are clamped to the adapter's max texture dimension, so a bogus resize extent cannot panic `Surface::configure`. |
| 0033 | Serein | `egui-wgpu` | Allows `unreachable_code` in the two surface constructors whose `Some(TopmostVisual)` arm is unreachable without the Windows `windows-present-above-child-windows` feature (upstream #9055), so newer rustc builds without warnings. |
| 0034 | Serein | `egui` | Submenu hover tests the button's clipped `interact_rect` instead of its unclipped `rect`, so a row scrolled out of a height-bounded menu cannot open its submenu. |
| 0035 | Serein | `egui` | The default theme no longer pins `TextEdit` content to the top left, so single-line fields center their text, hint and cursor as `TextEdit` documents. |
| 0036 | Serein | `egui`, `egui-winit` | Applies Firefox’s default GTK Wayland pixel gain (4×) and coasts on release using egui’s kinetic decay. winit 0.30 drops `axis_source`, so the adapter looks for a start phase or a switch from line to pixel deltas, and requires a stop phase to coast. |
| 0037 | Serein | `egui-wgpu` | `WgpuSetupCreateNew::fallback` starts over with another setup when the first cannot draw the first window, described below. |
| 0038 | Serein | `egui` | `Panel::resize_line_stroke` lets a panel paint its draggable separator with caller idle/interactive strokes, instead of the shared `visuals.widgets` hover/drag strokes. |
| 0039 | Serein | `epaint`, `egui` | Lowers the glyph atlas byte budget from 16 MiB to 6 MiB and adds `Fonts::trim_atlas_if_over` / `Context::trim_font_atlas_if_over`, described below. |
| 0040 | Serein | `egui-wgpu` | Drops unselected `available_adapters` in `RenderState::create` right after device creation so unused GPUs/WARP do not stay resident, described below. |
| 0041 | Serein | `eframe`, `egui-wgpu` | Treats invisible/minimized windows as hidden after first show (`EpiIntegration::pending_first_show`), drops the root swapchain via `Painter::drop_surface`, and skips zero-sized texture deltas in `update_textures_without_painting`, described below. |

## Serein patch: RTL shaping metadata

`FontsView::layout_single_line_with_clusters` shapes one already bidi-ordered visual line with
an explicit direction per section and returns the galley plus each native shaping cluster's
UTF-8 source range and advance rect. Serein (`crates/ui/src/rtl.rs`) does bounded logical line
breaking and per-line Unicode bidi ordering, then uses that cluster map for painting, hit
testing and logical selection/copy. The single-line path skips upstream's ascending-only
continuation-glyph bookkeeping, which misplaces RTL clusters. `FontsView::layout_generation`
is a process-wide counter that changes whenever fonts are rebuilt or native galleys are
invalidated (including atlas resets), so Serein's bounded layout cache never reuses meshes with
stale atlas UVs. Default `LayoutJob` layout is unchanged. The direction override is set on
harfrust 0.15's in-place `Buffer` (upstream #8874). Remove this patch when upstream exposes
equivalent direction and cluster-mapping APIs with correct wrapped bidi layout. It does not
provide bidirectional `TextEdit`, IME or screen-reader parity.

## Serein patch: glyph atlas byte budget

Upstream starts the shared glyph atlas over only when 80% of its rows are used. Its width is
`max_texture_side` (8192 with egui-wgpu's limits), so it could hold 256 MiB in RAM plus the same
texture on the GPU before that, mostly glyphs from text no longer shown. An installed Serein had
grown it to 8192×512 (16 MiB each side) after 23 hours. `Fonts::begin_pass` now also starts it
over past 6 MiB (lowered from 16 MiB by patch 0039), at most once per 600 passes since the previous clear. Text that outgrows the
budget again within that wait doubles the next wait (up to 4,800 passes) instead of being
rasterized again every few passes; a clear that holds for a whole wait restores 600. The wait
counts passes, not time: an app that stops painting keeps its atlas until it paints again,
and a session painting once a second may keep an oversized atlas for up to 80 minutes. Patch 0039
also adds `Fonts::trim_atlas_if_over(max_bytes)` and `Context::trim_font_atlas_if_over(max_bytes)`:
when `width * height * 4 > max_bytes`, `Fonts::trim_atlas_if_over` clears the atlas immediately,
and `Context::trim_font_atlas_if_over` wraps it and queues the replacement `TextureId::default()`
delta in `tex_manager` so hidden or minimized passes can reclaim GPU VRAM without waiting for the
next paint. Clears bump
`layout_generation` and empty the galley caches like the existing reset, so caches outside egui
that keep galleys must key on `layout_generation` (Serein's composer and RTL caches do).

Limit: a clear runs at any viewport's `begin_pass`. An immediate viewport opened in the middle of
its parent's pass could clear the atlas under the parent's already-queued text, as the upstream
reset could. Serein opens no immediate viewports.

## Serein patch: ordered label selection

Upstream pairs the two ends of a label selection by the order labels are shown in a pass and
drops the selection when either end is not shown, so scrolling an end out of Serein's
virtualized timeline lost it. `LabelSelectionState::ordered_label_text_selection` takes a
`SelectionOrder { item, index }` (Serein: message snowflake, or the nonce above 2^63 for a
pending row, then the label's place in its row). When both ends are in ordered labels, labels
are ranked by that order instead of by pass order or stale screen positions, unordered labels
are left out, and the selection is kept while an end is not laid out. It is cleared when an end
is missing between labels that are shown (the row was removed).

Copy with an end out of view assembles each ordered label's retained selected text (an
`Arc<LayoutJob>` and byte range, at most 4 MiB charged with its allocations and 4,096 labels).
It copies only when every label of the selection was shown with the characters the selection's
final ends give it since the selection last changed around it, so rows skipped by a jump or a
shift-click, or a label that did not fit, are never silently left out: Copy then copies nothing
until they are shown. `forget_items` marks edited or removed rows out of date the same way. A
widget that already copied in the pass (a focused text edit with a selection) keeps the
clipboard. `is_dragging` and `selection_rect` let Serein scroll the timeline while a selection
is dragged past its edge and keep right-clicks outside the shown selection for their own menus.

Unordered labels keep upstream behavior. Serein's bidi selection engine (`crates/ui/src/select`)
is separate and unchanged. Limit: Copy pressed in the same pass a drag moves an end past a
label that the drag rules skip (a centered rule outside the selection's column) uses that
pass's shown text, as upstream does.

## Serein patch: label selection as AccessKit focus

macOS text services (Look Up, PopClip, VoiceOver's selection commands) read the selected text of the
focused accessibility element, and AccessKit answers `AXSelectedText` only for a label (or
document/text-input) node with text runs. A label selection never takes keyboard focus, so upstream
reported the window as focused and the selection was unreachable.
`Context::set_accesskit_focus_fallback` names a node to report as the AccessKit focus for one pass
when `Memory::focused` is `None`; the label selection state sets it to the label holding the
selection's primary end (where the pointer was released) when the selection is non-empty and that
label was shown. The fallback is skipped when that node's role is `Unknown`, as for Serein's
channel, mention and game pill selection bands, whose text the pill's own button names, so focus
stays on the window instead of an unlabeled element. Keyboard focus is unchanged, so a focused text
edit (Serein's composer) stays both the keyboard and accessibility focus while a message is
selected. Limits: a selection across several labels reports only the primary end's label, whose own
`AXSelectedText` holds that label's part; Serein's bidi selection engine does not use label
selection and is not reported.
`Context::register_accesskit_parent` is public so Serein creates a selection band's label node where
the text is laid out, keeping it in reading order before the inline mentions and code blocks that
follow it.

## Serein patch: paint-only frames

A playing video changes one texture up to 60 times a second while no shape of the ui moves.
Upstream can only answer with a full pass per frame: logic, ui, layout, tessellation and a
fresh upload of every mesh. With this patch an app can instead present the last pass again.

- `Frame::paint_only_requester` returns a `PaintOnlyRequester` (cloneable, any thread). Its
  `request` asks for one frame of the root viewport that only paints; `request_after` asks
  for one when a picture is due later. Only the earliest pending request is kept, so the app
  asks again from `App::paint_only` (or from the pass that ran instead).
- eframe answers such a frame with `App::paint_only` only when nothing has asked for a ui pass
  since the last one: its own `request_redraw` for a due repaint marks the window, and a
  `RedrawRequested` nobody asked for (the windowing system's own) runs the ui as before. Input
  and `Context::request_repaint` therefore always get their full pass.
- `App::paint_only` changes what the last pass's textures show and returns `true`; eframe
  then paints the kept `ClippedPrimitive`s and presents. Returning `false` runs a full pass in
  the same redraw. No input is consumed and the pass counter does not move.
- The primitives are kept only while `App::keep_paint` returns `true`, only for the root
  viewport, and not for a pass that freed a texture (it is freed right after that paint). A
  pass of any other viewport drops them too, since it can free textures or start the shared
  glyph atlas over. A changed window size, a hidden window, a pending screenshot or
  unapplied texture deltas also take a full pass. Periodic saving still runs after a
  paint-only frame.
- `egui_wgpu::winit::Painter::paint_again` paints a viewport's last primitives without
  uploading them when `Renderer::buffers_generation` shows that nothing else has uploaded
  since and the surface has the size the upload was made for. `CallbackTrait::prepare` does not run then, so a paint callback must not depend on
  per-frame state prepared there (Serein's corner mask does not). A paint that drops its
  command buffers unsubmitted (no surface texture and nothing to capture, or upstream's capture
  of a zero-sized surface) forgets the upload, so the next repeat paint uploads again.

Serein uses it for inline attachment video (`apps/desktop/src/video.rs`), watched streams
(`watch.rs`) and remote cameras (`voice.rs`). Only the `wgpu`
backend paints this way; `glow` treats the request as a normal repaint, and the web backend
has no requester. Limits: one frame of meshes stays in memory while a video session exists;
immediate child viewports are not repainted by a paint-only frame (Serein opens none).

## Serein patch: hidden window memory

Native logic-only passes discard stale input for hidden, unfocused windows, while retaining
what ends a held state when rendering resumes: focus loss, key, button and touch releases,
empty modifiers, a pointer that left, the end of a scroll gesture and an empty preedit. Text
committed while hidden is not replayed: its commit becomes an empty preedit, which only clears
the composition. Other deferred batches retain at most 256 items per list and 64 MiB of input
payload. Trimming drops the oldest events first but keeps the last event of each of those
states (per key and button), a touch's start and its latest other event, and the scroll
gesture's last start and last end, so egui is not left with one latched or a live touch
unknown. That holds up to the 256-item cap: keys, buttons and the single states always fit,
and touches beyond it lose their moves first, then their oldest starts and ends. An IME
event whose text exceeds the payload budget becomes an empty preedit. A pasted image is
charged before the text sent beside it only when that text is a lone file path
(`egui_winit::is_file_reference`, made public for this); other text is a paste of its own.
This pairing is by adjacency, so an unrelated path pasted directly before an image is
treated the same. Hovered files describe the latest drag state. The
winit input adapter combines consecutive raw mouse deltas, including when the app skips
motion-only repaints.

A window skips painting when it reports itself minimized or occluded (`ViewportInfo::visible()`)
or invisible (`is_invisible_or_minimized`). Patch 0041 checks `is_invisible_or_minimized(window)` in
both `WgpuWinitRunning::run_ui_and_paint` and `is_viewport_or_descendant_visible`, bypassed while
`show_after_first_paint` or `EpiIntegration::pending_first_show()` is true so the initial hidden
root window still paints its first frame before `post_rendering` shows it. When `window_hidden`
is true (invisible or minimized after first show) once `render_state` exists, `Painter::set_window`
is skipped, the root viewport's swapchain and depth/MSAA views are released via
`Painter::drop_surface(viewport_id)` (which polls the device with `wgpu::PollType::Poll`), and
`update_textures_without_painting` skips `0×0` texture deltas. Occlusion alone skips painting
without releasing the swapchain. The swapchain is recreated lazily when the window becomes visible
again.

The wgpu backend applies texture updates and frees during logic-only passes without presenting
a frame. If a paint attempt cannot acquire a surface texture, it still submits queued writes and
releases retired textures. Texture changes made without a painted pass invalidate the root's kept
shapes so that the next frame derives its meshes from current state.

## Serein patch: Windows window-drag repaints

The drag changes in `egui-winit/src/lib.rs` apply on Windows only:

- `State::on_window_event`: a `WindowEvent::Moved(_)` arm schedules one delayed 500 ms
  repaint, so a final placement/monitor sample occurs even without subsequent client input.
  Upstream #8947 stopped repainting on `Moved` on every platform, so the immediate repaint this
  arm used to replace is gone; only the delayed sample is Serein's.
- `State::on_mouse_motion`: raw `DeviceEvent::MouseMotion` is no longer forwarded as
  `egui::Event::MouseMoved` and never requests a repaint. Serein reads neither that event nor
  `PointerState::motion`; `Response::drag_motion` falls back to pointer deltas.

Why: dragging the custom title strip enters the OS modal move loop. Every `WM_WINDOWPOSCHANGED`
became a repaint, and raw input kept arriving during the loop: each motion event requested a
repaint, and any frame that received the forwarded events requested the next one
(`InputState::wants_repaint_after`). The loop dispatches `WM_PAINT` synchronously, so the full UI
pass ran and the `PresentMode::Fifo` present blocked on vsync before the loop could advance — the
window moved at most once per refresh and trailed the cursor. Moving a window leaves its contents
unchanged, so neither repaint was needed; with either change alone the drag stays paced at the
refresh rate. Upstream tracks the symptom as
[emilk/egui#3953](https://github.com/emilk/egui/issues/3953) (open; #8947 fixed the `Moved` half,
the raw-motion half is still Serein's).

## Serein patch: clamp oversized surface sizes

A resize notification can briefly carry a bogus extent — on Windows an
external `SetWindowPos` reported a height of 65535 (Serein #1445) — and
`Surface::configure` panicked in wgpu validation, taking the app down.
`resize_and_generate_depth_texture_view_and_msaa_view` now clamps both
dimensions to the adapter's `max_texture_dimension_2d` (with a warning)
before configuring, so a bogus or simply oversized report degrades to a
clamped frame instead of a crash; the next correct resize reconfigures at
the real size. Legitimate sizes within the adapter limit are unchanged.

## Serein patch: fallback setup

Patch 0037: a `wgpu::Instance` loads the drivers of every backend it was asked for, and surfaces
and adapters belong to their instance, so an app had to load all of them to keep a fallback.
`WgpuSetupCreateNew::fallback` makes the setup to use when the first window's surface, adapter or
device fails with the current one; `Painter` then replaces the instance and creates the surface
again. Without a fallback, the default, nothing changes. Serein (`apps/desktop/src/gpu.rs`) uses it
on Linux and Windows to try Vulkan or DirectX 12, or the chosen API, before it loads the drivers
of the others.

## Serein patch: resize line stroke

Patch 0038: a panel's draggable separator is painted from the shared `visuals.widgets` — idle
from `noninteractive.bg_stroke`, hover fading to `hovered.fg_stroke`, dragging with
`active.fg_stroke`. Those hover/drag strokes are also the glyph colour of ordinary hovered
controls (Serein's inline add-reaction pill reads `fg_stroke` for its smile icon), so an app
cannot fade the line on hover/drag through the visuals without fading its icons too.
`Panel::resize_line_stroke(idle, interactive)` opts a panel into one caller stroke at idle
(only where the separator line itself is shown) and one while hovered or dragged; a
collapsed panel's grab handle shows only the interactive stroke, only while hovered or
dragged. Unset panels keep the stock strokes. Serein
(`crates/ui/src/design.rs::resize_line_edge`, wired in `lib.rs` and `interface_ui.rs`) paints
its navigation splitter in the theme accent at reduced alpha once desktop transparency shows
through, and `palette.border`/`palette.text_strong` when opaque — matching the sidebar/chat
header rules at idle with visible drag feedback.

## Serein patch: Wayland image paste and clipboard fixes

On Wayland, `Clipboard::get_image` first reads `image/png` through the patched smithay-clipboard
(32 MiB read, 64 MiB decode allocation) before falling back to arboard; see
`vendor/smithay-clipboard/SEREIN-PATCH.md`. Empty clipboard text counts as absent so image paste
can fall back, and image copies log success only on success. Other platform input behavior is
inherited from the pinned upstream revision.

Patch 0026: some screenshot tools (DankMaterialShell on niri) offer the saved file's path as
text beside `image/png`. When the pasted text is one absolute path or `file://` URI for the
current OS, paste also sends `Event::PasteImage` if the clipboard holds an image, so Serein's
composer attaches the screenshot instead of the path. Other text never triggers an image read,
so rich copies that carry a bitmap (spreadsheet cells) still paste as text.

## Serein patch: coverage ramp per face

Patch 0027: `TextOptions::color_transfer_function` ramps every glyph's coverage once per
appearance. Serein uses `Gamma(0.5)` in dark mode, which suits light text on dark surfaces, and
none in light mode, which suits dark text on light ones. A theme whose accent text falls on the
far side of its accent, such as black on a light purple, painted the labels on accent fills with
the ramp for the opposite polarity: too heavy and soft-edged in dark mode, too thin in light
mode. `FontTweak::color_transfer_function` (`Option`) lets a face carry its own ramp; `None`
keeps the global setting. Serein (`crates/ui/src/fonts.rs`) publishes a twin of each weight
family whose faces share their source's bytes and differ only in that ramp, and lays out only
text on accent fills in the twin (`design::ink_family`), so labels do not move. Color glyphs
still skip the transfer, and `egui`'s debug font tweak UI leaves the new field at its default.
Layout, shaping and atlas budgeting are unchanged.

## Serein patch: drop unselected wgpu adapters

Patch 0040: on non-wasm targets, `RenderState::create` drops `available_adapters` right after
`Renderer::new` and stores `available_adapters: Vec::new()`, preserving the struct layout while
releasing unused secondary GPU, WARP, and fallback adapter handles instead of keeping them
resident for the process lifetime.

## Updating

1. Check out the new upstream commit, apply `patches/` with `git am -3`, and drop any patch whose
   PR has merged. Refresh a PR patch from its current head when it changed upstream.
2. Run `cargo package --no-verify -p eframe -p egui -p egui-wgpu -p egui-winit
   -p egui_system_font_provider -p epaint`, extract each `.crate` here without `Cargo.lock`
   or `.cargo_vcs_info.json`, copy `LICENSE-APACHE`/`LICENSE-MIT`, and add `git`/`rev` to each
   `[*dependencies.<egui crate>]` table. Packaging keeps only `.rs` files of `epaint`, so also copy
   `src/text/test_fonts/` (fixtures for patch 0019's test).
3. Regenerate `patches/` with `git format-patch -N --zero-commit --no-signature`, update the
   revision in the root `Cargo.toml`, `THIRD_PARTY_NOTICES.md` and license provenance, and
   remove a crate from this directory and the `[patch]` table once none of its patches remain.
