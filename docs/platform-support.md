# Platform support and packaging

## Window size and placement

Normal window size is saved in logical pixels in the existing device-local SQLite
preferences. Outer position is saved in physical pixels where the window system
supports it (including Linux X11); disconnected-monitor positions are ignored.
Restoration fits the complete outer window to the selected monitor's dimensions,
shrinking it and moving it inward when the display has become smaller. The normal
minimum size is relaxed if necessary to fit that display and recalculated when
the window moves or its native scale changes, restoring 600 × 520 logical pixels
when the current display can accommodate the window and its decorations.
Minimized, hidden, maximized and fullscreen states do not replace normal geometry.
Closing frames do not overwrite the saved geometry.
A changed placement is saved once sampled unchanged for at least 500 ms, so a drag or resize queues no
write per frame. Maximizing retains the latest sampled normal placement for restoration; a placement sampled just before the window closes or hides is still saved.
The offline `--demo` ignores saved geometry and does not save its window state.

Wayland does not expose global window coordinates to ordinary clients, so window
placement belongs to the compositor. Niri also controls tiled column sizes and can
override the application's requested size. To allow Serein's saved width, add to
`~/.config/niri/config.kdl`:

```kdl
window-rule {
    match app-id=r#"^cz\.viceverse\.serein$"#
    default-column-width {}
}
```

For compositor-controlled placement, use Niri's `open-on-workspace`, `open-on-output`
or floating-window rules. See [Niri window rules](https://github.com/niri-wm/niri/wiki/Configuration:-Window-Rules)
and [Niri's application-selected width](https://github.com/niri-wm/niri/wiki/Configuration:-Layout#default-column-width),
and [winit's platform limitations](https://docs.rs/winit/0.30.13/winit/window/struct.Window.html#method.outer_position).
Native restart/resize behavior on Niri and other Linux desktops remains unverified.

## Build and runtime support

Target platforms are Windows, macOS and Linux. **macOS arm64, Windows x64 and Linux x64 have local build evidence.** The release workflow also targets Windows arm64 and Ubuntu 26.04 ARM64 on native GitHub Actions runners; build and runtime validation remain pending. macOS has native visual checks; Windows has offline tests and a process/window startup smoke check only. Minimum OS versions, other architectures, real screen-reader support and native login-method support are not certified.

Windows defaults to DirectX 12 to avoid reported startup access violations in Intel's
Vulkan driver (`igvk64.dll`). The existing `WGPU_BACKEND` environment override remains
available (for example, `dx12` or `vulkan`). Affected users confirmed that forcing
DX12 launches successfully; the new default still needs native Windows validation.
macOS and Linux retain their existing backend defaults.

General → Graphics now offers a **Graphics API** picker alongside the GPU preference.
It lists Automatic and the APIs compiled for the current platform (Vulkan, DirectX 12,
Metal or OpenGL); an installed driver and a presentable adapter are still required.
The device-local choice is saved in SQLite and applies on the next launch. An explicit
API is ranked before the GPU preference; when no adapter for it can present, selection
falls back to the normal Automatic candidates and reports the fallback on stderr.
Automatic retains the Windows DirectX 12 / OpenGL policy and other platform defaults.
`WGPU_BACKEND` takes precedence over the saved API and disables the picker for that
launch. The current adapter/backend remains visible in settings, and bug reports include
the requested API and whether an environment override is active. Driver initialization
crashes cannot be caught by this fallback; Windows Vulkan remains an explicit opt-in.

Adapter selection prefers a real GPU over a software rasterizer whichever backend presents it.
Windows offers WARP ("Microsoft Basic Render Driver") as its Direct3D adapter on hardware that
predates DX12, and drawing the client on the CPU that way freezes a machine whose GPU still
presents through OpenGL. Windows therefore enumerates DirectX 12 and OpenGL (Vulkan stays out
for the reason above), so both candidates exist for that ranking, and the chosen adapter is
still printed to stderr. When only a software rasterizer is left, the client logs that fact and
names the `WGPU_BACKEND=gl` override, which forces the OpenGL driver; when that software
adapter is already an OpenGL one, it suggests installing the GPU driver instead.

Windows turns off winit's undecorated drop-shadow hack after the window exists, including
after title-bar changes. egui-winit enables that hack for custom chrome. While restored it
adds one pixel to `WM_NCCALCSIZE` top and bottom. Maximizing skips the shift, which is why
only that state looked sharp. `ViewportBuilder::with_has_shadow` is macOS-only and does not
disable the Windows hack. Native DPI and eframe's physical surface sizing remain unchanged.
macOS/Linux window creation is unchanged.
The custom Windows frame requests DWM's rounded-corner treatment on Windows 11. Windows keeps
maximized windows square, and older releases ignore the unsupported preference.
For offline inspection, run `cargo run --locked -p serein --features demo -- --demo --demo-rendering`.
The diagnostic shows the physical client size, logical viewport, native/egui scale and WGPU
surface dimensions sampled by a render callback, plus alternating one-pixel stripes.
The surface sample is from the previous paint: compare at rest after resizing, maximizing,
restoring, toggling the title bar and moving between monitors (including mixed DPI).
Surface/client dimensions should match and stripes/text/images should stay sharp. If dimensions
match but blur persists, the surface-resolution hypothesis is not established; investigate
driver/DWM presentation on that machine. Windows visual acceptance remains unverified.

The custom title strip requests a native window move on the initial primary-button press,
including over its nonselectable context title. It does not wait for egui's text/drag threshold.
On Windows, the custom title strip paints native-fidelity Windows 11 caption buttons
(minimize, maximize/restore, close) flush in the top-right corner. Custom resize hit testing
excludes the caption buttons area so edge/corner resizing does not intercept corner clicks on
Close. Caption buttons keep their own actions; Windows double-click maximize/restore remains
available. Synthetic egui input tests check command dispatch, including corner hit testing.
On Windows, dragging the strip runs the OS move loop, which paints synchronously and waits for
vsync before the next move. Through Serein's patched egui-winit (see `vendor/egui/SEREIN-PATCH.md`)
Serein therefore ignores raw mouse motion and repaints for window moves at most once per 500 ms,
enough to sample and save where the window comes to rest; it also reapplies the minimum size only
when it changes. An otherwise idle window follows the cursor like a native one. Continuous
rendering, such as an animation or playing video, still paces a drag to the display refresh rate.
Synthetic `SendInput` drags on Windows 11 are measured in `docs/performance.md`; physical-mouse
behavior on other machines and native macOS/Linux window movement remain unverified.
On Windows and macOS, General settings can hide this 36 px strip and use the native title bar
and window buttons instead. The device preference defaults to showing the custom strip and
is saved with other app preferences; older saved settings keep that default. When Windows runs
on an Intel OpenGL adapter, Serein automatically uses the native Windows title bar and locks
the switch on for that session without overwriting the saved preference: legacy Intel WGL
drivers (such as Intel HD Graphics 4600) offset undecorated `WM_NCCALCSIZE` surfaces by the
standard non-client frame insets, clipping the bottom-right edges and misaligning clicks.
Offline tests and the Windows synthetic fixture cover this path; physical Intel HD Graphics
4600 validation remains pending. macOS switches
without restarting and keeps its native traffic lights. Linux always omits the app strip and
defaults to system decorations; on Wayland compositors without server decorations, including GNOME,
winit uses its Adwaita frame instead of the basic fallback. GNOME rendering remains unverified
in this macOS fast local pass. Linux General → Window includes **Hide window decorations**,
which requests a borderless window immediately and persists across restarts. Moving, resizing
and closing then use the window manager's controls. The compositor controls whether decoration
requests are honored; native X11/Wayland verification of this toggle remains pending.

| Platform | Build/runtime requirements | Status |
|---|---|---|
| macOS | Rust 1.99.1, Xcode command-line tools, CMake; Metal/wgpu, system WKWebView, Keychain | Local arm64 build and native synthetic window tested on macOS 27.0 beta, Apple M1 Pro / 16 GiB |
| Windows | Rust MSVC toolchain, Visual Studio C++ build tools, CMake, Git, LLVM (libclang), NASM on x64, system graphics drivers, WebView2 Runtime 101+ (current supported runtime recommended), Credential Manager | Local x64 checks and unsigned release packaging on Windows 11 build 26200; synthetic process/window startup passed. Visual interaction, InPrivate behavior, IME and accessibility unverified |
| Linux | Rust, C/C++ compiler, CMake, Git, libclang, binutils, pkg-config, GTK >=4.10, WebKitGTK 6.0, fontconfig, libxkbcommon, X11/Wayland development packages, Vulkan-compatible GPU/driver, Secret Service session bus/keyring | Ubuntu 26.04 x64 / WSL2 text and voice releases and Debian package smoke passed; X11/Wayland rendering and login window unverified |

Debian/Ubuntu development packages typically include `build-essential cmake git libclang-dev pkg-config libgtk-4-dev libwebkitgtk-6.0-dev libfontconfig1-dev libxkbcommon-dev libwayland-dev libx11-dev libxi-dev libxrandr-dev libxcursor-dev libvulkan-dev`. Package names vary by distribution. SQLite is bundled through rusqlite; it is an embedded client cache, with no database service.

TLS is BoringSSL, built from the source bundled in `btls-sys` (through wreq) on every platform; no system OpenSSL is used. Its build script needs CMake, Git (it applies its patches with `git apply`) and libclang (bindgen); set `LIBCLANG_PATH` when libclang is not on the default search path. On Linux the BoringSSL symbols are prefixed with `nm`/`objcopy` so they cannot collide with an OpenSSL loaded by WebKitGTK or GStreamer plugins. Windows x64 assembles BoringSSL with NASM; Windows ARM64 builds it without assembly (`packaging/windows/boringssl-arm64-msvc.cmake`, selected in `.cargo/config.toml`) because MSBuild cannot assemble BoringSSL's ARM64 sources, so TLS ciphers there use the portable C implementations.

Linux packaging uses the target distribution's native tools: `dpkg-dev` for Debian,
`rpm-build` for Fedora/openSUSE, or `makepkg` for Arch, plus Python 3 and
`desktop-file-utils`. See [Linux packaging](../packaging/linux/README.md) for build
dependencies, installation commands and supported distribution versions.

`cargo xtask package --format appimage` creates a Linux x86_64 Type 2 AppImage
including voice. A separate Ubuntu 24.04 (glibc 2.39) release job publishes it
alongside the native packages and release checksums. It uses host GTK4/WebKitGTK 6.0,
audio and graphics libraries, rather than bundling a separate browser runtime. See
[AppImage setup and builds](../packaging/appimage/README.md) for installation
requirements, pinned tooling and package inspection. Native AppImage startup and
upgrading remain unverified in
the initial fast local pass.

`cargo xtask package` builds the locked default release configuration. macOS gets `dist/Serein.app`; Windows gets an executable plus license files; Debian/Ubuntu Linux additionally produces a `.deb` with desktop integration and dependency metadata. On macOS, packaging replaces the executable through a fresh sibling file and rename, then seals the completed bundle with `codesign --force --sign -` and runs `codesign --verify --strict`. This is a **local ad-hoc signature**, with no signing identity, Developer ID certificate, or notarization. It verifies the staged bundle's integrity and does not certify Gatekeeper acceptance or a trusted publisher. The distinction between signature validity and trust is described in [Apple's code-signing guidance](https://developer.apple.com/library/archive/technotes/tn2206/_index.html).

Windows/Linux local staging artifacts remain unsigned. These are not certified installers. Use `ditto -c -k --keepParent dist/Serein.app dist/Serein-macos.zip` on macOS; normal archive tools may package Windows staging output. Do not modify bundle resources after sealing; rerun packaging when source documentation changes. Linux additionally supports `--format rpm`, `--format arch` and `--format dir`; release jobs target Ubuntu 26.04 (x86_64 and ARM64), Fedora 43/44, openSUSE Tumbleweed and Arch independently. Fedora 43 packaging was added in a local fast pass; its build and installation remain unverified until Linux CI and desktop validation. [Flatpak](../packaging/flatpak/README.md) builds offline against GNOME SDK 51 with the pinned Rust compiler and locked vendored sources. Its sandbox currently excludes direct V4L2 camera access, and host game IPC needs the documented socket link; desktop login/keyring/audio still need Linux runtime validation. [Signed repository preparation](../packaging/repositories/README.md) supports apt, dnf/zypper and pacman, but requires configured signing credentials and an HTTPS host; preparing artifacts does not publish repositories. Windows installer/signing and release reproducibility remain open work.

The webview lives only during login: WKWebView on macOS, WebView2 on Windows, GTK/WebKitGTK on Linux. Linux uses a separate GTK authentication window and pumps it only while login is active. Voice is built in. Audio devices open only for explicit playback, device testing, or a call reaching required encrypted readiness. Popup-dependent authentication and third-party embedded challenges may not work; do not claim all Discord login methods without live tests.

## Linux notifications

Linux alerts send `desktop-entry=cz.viceverse.serein` to the notification service.
The packaged launcher declares `X-GNOME-UsesNotifications=true`, which lets KDE
list Serein in System Settings > Notifications before its first alert. The same
launcher is used by native packages, AppImage, Flatpak and Nix.

Message delivery still depends on Serein's notification preferences, Discord
status and channel settings. A local test notification accepted by Plasma does
not verify delivery of incoming Discord messages.

## Linux system appearance

Appearance set to System reads the freedesktop Settings portal's color-scheme on
the existing runtime, then listens for changes. Signals trigger a fresh property
read so an older queued signal cannot replace a newer initial value. A closed or
unavailable portal is reconnected after a three-second delay, with one connection
and subscription active at a time. Reads have a three-second timeout; the latest
known preference remains in effect during reconnection.

When the initial portal attempt fails, a one-shot GNOME gsettings fallback has a
two-second process limit and at most 256 output bytes. An explicit dark preference
selects Dark; no preference selects Light. If detection fails entirely, the
existing Dark fallback remains. Windows/macOS retain winit's system theme events.
Real Linux desktop/portal rendering is unverified in this macOS repair session.

## Go idle when away

The Notifications setting shows Idle after the account's inactivity timeout
(default 10 minutes) without system-wide keyboard or mouse input, or right away
while the computer is locked, so Discord can send notifications to the phone.
It is not applied during voice calls. Input age comes from `GetLastInputInfo` on
Windows and CoreGraphics on macOS. On Linux Serein asks GNOME Mutter's
IdleMonitor, then the Wayland `ext-idle-notify-v1` protocol (KDE Plasma, wlroots
compositors, COSMIC), then `org.freedesktop.ScreenSaver` (KDE on X11), then X11
XScreenSaver, which is skipped under Wayland. Wayland compositors with none of
these stay online, and idle inhibitors such as video playback keep the session
active. A lock is read from the WTS session state on Windows, the CGSession
dictionary on macOS, and logind's `LockedHint` (then the ScreenSaver service's
`GetActive`) on Linux. The check runs every 5 seconds off the UI thread, so locking applies
within about that long. The timeout is read when Serein connects and saved to
the account when changed here; edits from another device apply on the next
connect. Serein also shows your own status as Idle while it applies. macOS and
Linux behavior is unverified on a live session. A setting change invalidates an
in-flight idle sample; its result is discarded before another query starts.
The poller retains one blocking query at a time. A stalled Linux bus handshake,
Wayland roundtrip or X11 query can stop idle detection without accumulating
workers; the setting can still clear AFK. Wayland currently observes one seat,
so activity on other seats in a multi-seat session is not included.

## Window transparency and blur

Enable Transparency & blur in Appearance and restart to create an alpha-capable
rendering surface. Transparency works where the OS/compositor supports alpha windows.
Blur is requested through macOS winit support, Windows 11 22H2+ desktop Acrylic,
Wayland [`ext-background-effect-v1`](https://isaacfreund.com/docs/wayland/ext-background-effect-v1/)
(including compatible Mutter/GNOME), with the
existing KDE Wayland protocol as fallback, and the KDE blur property on X11.
Unsupported compositors/older Windows retain transparency without native blur;
system accessibility and appearance preferences can also suppress effects.
The compositor determines blur strength; zero disables it. Standard Wayland blur
capability changes are processed without blocking the rendering loop. Linux and
Windows native appearance remains unverified in this macOS local pass.

## Variable refresh rate displays

Serein redraws only when something changes: about twice a second while the composer's text
cursor blinks, and up to the display's refresh rate during input. On Windows its DirectX 12
swap chain moves to hardware independent flip while frames arrive quickly, so a variable refresh
rate (VRR, G-SYNC, FreeSync) display can follow that cadence while Serein is the active window.
Many panels flicker visibly when the rate swings between their limits, OLED panels in particular.

General › Graphics › Steady refresh rate is off by default. When it is on, Serein draws at the
display's refresh rate while its window is focused and not minimized, so the display can hold one
rate. A window that macOS or X11 reports as covered pauses it as well; Windows and Wayland do not
report that, so a focused window under an always-on-top one keeps drawing. Every refresh runs a
full interface pass, which costs CPU time and power in proportion to the refresh rate: about a
quarter of one core at 3840×2160 and 120 Hz in the November 5, 2026 entry of
[performance findings](performance.md). Unfocused, minimized and hidden windows redraw only on
change again. The setting applies immediately and is saved with the other device preferences.

On Windows x64, Serein asks the NVIDIA driver at startup whether an attached display has G-SYNC
switched on, and if so offers the setting once after first-run setup. Either answer is saved and
ends the check; turning the setting on by hand does too. The check loads `nvapi64.dll` from the
system directory only, on a worker thread, reads each display's variable refresh rate state
through NVIDIA's published NVAPI interface, changes no driver setting and unloads the library
again. It reported a display with G-SYNC on in about 27 ms on Windows 11 with an RTX PRO 6000
(driver 32.0.16.2114). A display with G-SYNC switched off, a computer without an NVIDIA
driver, and FreeSync or other variable refresh rate on AMD and Intel GPUs were not tested; the
latter are not detected, so there the setting stays a manual choice.

Excluding `serein.exe` from VRR in the graphics driver, such as NVIDIA's per-program Monitor
Technology setting, avoids the swings without the extra frames. Present cadence was verified
with PresentMon on Windows 11 with an RTX 5060 Ti; the panel's own refresh readout and macOS and
Linux VRR behavior remain unverified.

## Built-in voice

Linux device discovery and call streams prefer CPAL's PulseAudio backend, including
PipeWire through `pipewire-pulse`. This lists the server's sources and sinks, including
connected Bluetooth devices and virtual filter-chain endpoints exposed by that server,
instead of ALSA hardware modes. ALSA remains the fallback when the desktop audio server
is unavailable. Native Linux device discovery and physical playback/capture still need
verification on the affected system.

`cargo run --locked` includes native DM and guild audio. Source builds require CMake and a C/C++ toolchain for statically bundled libopus; Linux also needs ALSA development headers (`libasound2-dev` on Debian/Ubuntu). CPAL uses native system audio. See [the voice adapter](../crates/discord-voice/README.md) for codec/protocol dependencies and limitations.

`cargo xtask package` stages the standard release including voice under `dist` (`dist/Serein.app` on macOS). The macOS bundle includes its microphone-use description; actual microphone permission, capture/playback, device switching and sleep/resume have not been exercised. Windows x64 voice release packaging and synthetic protocol/audio tests pass; physical audio and live calls remain unverified on Windows. Linux x64 text/voice release builds and Debian package smoke passed on Ubuntu 26.04 under WSL2; native Linux desktop/audio runtime remains unverified. CMake is a source-build dependency, not a runtime voice service.

Device choices, voice keybinds and the owner's mute/deafen intent are device-local. Mute and deafen can be changed while idle, survive restart and apply to the first voice-state packet when the next call is joined. Voice bindings with a modifier use native global registration on supported Windows/macOS/Linux X11 setups and the desktop GlobalShortcuts portal on Wayland. Like Discord, single keys (V by default for Push to Talk), numpad keys and mouse buttons are not registered: on Windows, macOS and X11 a background thread reads the physical key state every 10 ms during a call (30 ms otherwise), so the key still reaches the focused app. It runs only while such a binding exists, watches keyboard keys only while another app is focused, and watches Push to Talk only in push-to-talk mode. Voice actions can also use a lone Left or Right Ctrl, Shift or Alt (Option on macOS); the same thread watches it even while Serein is focused, because focused shortcuts never match a modifier on its own, so it needs global keybinds enabled and is unavailable on Wayland (unverified on X11 hardware). On Windows the Left Ctrl that AltGr reports is ignored. macOS reports a right-side modifier under its left key code, so sides come from the device modifier flags instead; Right Shift and Right Option fire on a built-in MacBook keyboard, which has no Right Control. macOS asks for Input Monitoring when a push-to-talk call starts, as Discord does (unverified on hardware). On Wayland, single keys stay focused-only. Known limits: on macOS a watched letter is the key at its US position, so it differs from what a non-US layout types there; a modified keypad digit registers as the top-row digit; Windows reading keys while an elevated app is focused is unverified. Missing/denied portal access and unavailable/conflicting registrations fall back to focused input. Use headphones because there is no acoustic echo cancellation. No signing, desktop integration, physical audio or live-compatibility claim follows from compilation alone.

Wayland shortcut requests use the [XDG shortcut specification](https://specifications.freedesktop.org/shortcuts/latest/)
and XKB keysyms (for example `CTRL+SHIFT+m`, `CTRL+1`, and `CTRL+Down`),
rather than physical key-code names such as `KeyM` or `Digit1`. To check a portal
registration without joining voice, enable global keybinds, approve the desktop
dialog, move focus to another application and use Toggle Mute/Toggle Deafen.
The mute/deafen intent should change when returning to Serein. Flatpak needs a host
portal backend implementing GlobalShortcuts; the encoding regression test does not
verify compositor approval or delivery on a particular desktop. Outside Flatpak, Serein
registers the portal app ID `cz.viceverse.serein` through the host Registry
(xdg-desktop-portal 1.19+), which needs the installed `cz.viceverse.serein.desktop` entry;
source runs and unintegrated AppImages without it fall back to focused input. Shortcut IDs
are stable per action (`toggle-mute`, `toggle-deafen`, `push-to-talk`, `push-to-mute`);
extra triggers for one action are numbered, such as `toggle-mute-2`. Hyprland only delivers
portal shortcuts to keys bound in its config and does not apply the suggested trigger, so
the check above needs a bind such as
`bind = CTRL SHIFT, M, global, cz.viceverse.serein:toggle-mute`. Update existing binds that
used the earlier `cz.viceverse.serein:serein-N` IDs.

Native emoji use eframe system-font fallback and installed OS color fonts. macOS
Apple Color Emoji was visually checked with a synthetic moon status on September
10, 2026. Windows/Linux emoji coverage is unverified and depends on installed fonts
(e.g. Segoe UI Emoji / Noto Color Emoji); no OS font is redistributed.


## Camera capture (September 12, 2026)

Outgoing in-call capture uses AVFoundation on macOS, Media Foundation and DirectShow on Windows,
and V4L2 on Linux. The existing camera button becomes available after the voice
server negotiates H264; capture starts only after an explicit click in a connected
call. All adapters send 640×480 video at a selectable 15 or 30 encoded frames/s. Native capture now
selects the closest supported dimensions/rate within a 1280×720 input ceiling
(DirectShow preserves its existing 1920×1080 fallback) and
converts to the existing encoder size; hardware negotiation remains unverified.
Windows needs desktop camera permission; Linux needs an accessible streaming
`/dev/videoN` node supporting progressive YUYV or MJPEG. Linux portal-only camera
access is not implemented. All three platforms have a device picker in settings and call controls,
including DirectShow virtual cameras on Windows, AVFoundation discovery on macOS,
and single-plane streaming V4L2 devices on Linux. Settings also provide an explicit
local camera preview outside calls. Physical selection/preview remains unverified.
See [camera limits and validation](voice.md#camera-in-calls-macos-windows-and-linux).
Windows compilation and isolated Linux adapter tests do not establish working
physical capture or delivery to an official Discord client; these remain unverified.

## Invite verification (September 13, 2026)

Invite verification uses a temporary WebView2 child on Windows, WKWebView child on
macOS, and a separate GTK4/WebKit6 window on Linux. It
loads a local verification page and hCaptcha's official widget after the user
chooses Verify. The page is addressed as `https://discord.com/channels/@me` but is never
fetched: macOS and Linux load it as a string with that base URL, and Windows serves it
through an in-view `discord` custom protocol that WebView2 maps to that address. It is not
Discord's page, a public server or an account-login surface. No account token enters it. Domain restrictions,
provider rejection and missing native webview runtimes fail visibly. macOS/Linux
live CAPTCHA acceptance remains unverified. Widget
loading and synthetic checks do not establish live Discord challenge acceptance.

## Persistent tray icon and close behavior (October 2, 2026)

Serein keeps its native tray/menu-bar icon while running, independently of the
on-by-default minimize-to-tray preference. The preference controls window Close:
when enabled and registration is available, Close hides the window; otherwise
Close follows ordinary exit checks. Turning the preference off or losing the
tray host restores a hidden window. Normal taskbar/Dock minimizing is unchanged.
On native Wayland under niri or Sway, which have no minimize and no hiding IPC Serein uses,
Close exits through the same checks instead and the custom title bar has no Minimize button
(user-reported on niri; no niri or Sway session has verified the fix).
Show restores the window, and Quit follows the existing unsaved-work and download
checks.

Windows tray activation shows a hidden or already visible window without resetting
maximization; only an actually minimized window receives native restoration.
The synthetic native regression covers tray clicks, the Show menu, repeated Show,
minimized maximized windows and preserved normal geometry. On an interactive
Windows desktop, run:

```text
cargo test --locked -p platform --lib tray::native::tests::native_minimize_restore_restart_quit_and_cleanup -- --exact --ignored --test-threads=1
```

Cross-compilation alone does not verify desktop behavior.
The user-run Windows x64 synthetic regression reproduced the maximization failure
before this fix and passed after it. Full-application visual validation remains pending.

Windows voice state changes the icon and tooltip for speaking, muted and deafened
states. Fixed-size icons are created once and destroyed with the registration;
failed updates are retried on the next logic tick. Explorer recovery restores the
current icon and tooltip. Voice and tray updates run once in background-capable
logic, with a 50 ms repaint request while a call is active. No audio device opens
merely to update the icon. Windows shell behavior remains unverified in this macOS
repair session; synthetic update-state tests do not prove native shell behavior.

macOS retains its 18-point template Serein menu-bar mark and Show/Quit actions.
Linux uses ksni StatusNotifierItem with Show, Minimize and Quit. A StatusNotifier
host is required. Registration failures remain visible independently of the Close
preference; toggling that preference retries registration while healthy icons stay
registered. Demo setting changes are session-only.

**Hyprland / native Wayland:** winit cannot hide, unhide, focus or unminimize a native
Wayland window. On Hyprland, Close and tray Minimize instead park Serein on
`special:serein-tray` through the compositor socket; Show moves it to the active
workspace. This first uses `movetoworkspacesilent` with the numeric workspace `id`
for restoration or the named special workspace for hiding. A compositor rejection
falls back to `hl.dsp.window.move` with `follow = false`, preserving the workspace
`address` when supplied, otherwise its numeric `id`. Transport failures are not
retried. Workspace names are bounded and escaped before Lua dispatch.
On KDE Plasma (`XDG_CURRENT_DESKTOP` contains `KDE`), Close loads a small KWin script
over D-Bus (`org.kde.KWin` `/Scripting`) that minimizes Serein and skips the taskbar,
pager and task switcher; Show and Quit unminimize and activate it first, so Quit no
longer renders into a minimized surface. Tray Minimize keeps the taskbar entry. Native
installs match the process ID; Flatpak matches its app ID and writes scripts to its
shared per-app runtime directory. If KWin scripting is unreachable, Close falls back
to minimizing. KDE Plasma behavior is not yet verified on a live session.
Other Wayland compositors receive minimize/restore requests and may require their
own window controls. Native Wayland remains the default on Wayland sessions, with no
application-level XWayland fallback or backend override.
Quit remains explicit and runs the existing unsaved-work/download/extension checks;
cancelling Quit restores close-to-tray behavior.

Offline lifecycle check: `cargo run --locked -p tray-debug`. On Linux, use
`dbus-run-session -- cargo run --locked -p tray-debug` to additionally exercise
registration, missing/lost host, icon activation and all three menu actions on a private
synthetic bus. These checks do not establish compositor behavior. This refresh was
prepared on macOS; NixOS/Hyprland and Flatpak desktop validation remain pending.

## Opt-in automatic startup

General settings offer automatic launch at Windows sign-in and a dependent Start
Serein minimized preference. Both default off. Registration uses the current user's
Run key; no administrator access, service, scheduled task or new dependency is needed.
Windows Startup Apps can override this registration. Disable startup before deleting
a portable installation, or re-enable it after moving the executable.
Minimized launches stay in the taskbar even when the saved tray preference is enabled;
the tray can attach safely after a minimized launch. Tray failures leave the window
recoverable. Without a tray icon the Close button still exits, and the tray Quit action retains unsaved
work checks. macOS registers a per-user `~/Library/LaunchAgents/cz.viceverse.serein.startup.plist`
for the next graphical login, with the same launch flags. Turning it off removes only
that file. It does not launch a second client when enabled or restart after Quit.
Re-enable startup after moving the executable; disable it before uninstalling. macOS
Login Items settings can independently block launch. Built-in Linux autostart remains
unavailable; desktop-session entries can launch `serein --start-minimized`, while ordinary
launches without the flag remain visible.
Native macOS sign-out/sign-in remains unverified.
Offline tests cover isolated registry writes/removal, launch flags and settings
interaction; an actual Windows sign-out/sign-in has not been exercised.

## In-app updates

Settings → Updates provides automatic checking/downloading, Production and Nightly
release channels, a manual check and an explicit restart action. The title strip
shows an available or downloaded update on macOS, Windows and Linux. Update controls are
also accessible from the signed-out screen. Automatic checking runs at startup
once saved preferences are available, then every hour while running; turning
it off disables automatic downloads while background checks and title-bar notices
remain active. Nightly is the default channel and automatic downloads are off by
default. Switching channels never installs an
older semantic version. Nightly checks inspect the latest 100 published releases.

Packages come from this repository's existing GitHub releases and must match the
platform/architecture asset name, published length and `SHA256SUMS.txt`. Downloads
and installation preparation run outside rendering; installation is handed off
only after the application's existing close/unsaved-work gates permit shutdown.
GitHub HTTPS and repository access are the update trust boundary; release checksums
alone are not an independent publisher signature. Linux AppImages use this same
trust boundary; other Linux installations use their package manager.

AppImage downloads first try the selected release's `.zsync` sidecar, verified
against the same checksum list. The updater scans the installed image for reusable
blocks and downloads missing HTTPS ranges, then verifies the entire result with
SHA-256. Missing/incompatible delta metadata or reconstruction failure falls back
to a full download. The built-in implementation supports the zsync 0.6.2/MD4 format
produced by the Ubuntu packaging job; it does not run an external updater. Offline
debug checks cover shifted-block reuse and integrity rejection; real release-to-release
bandwidth savings and Linux upgrade behavior remain unverified.

The local `--features demo -- --demo --demo-check-updates` debug path exercises
synthetic update states, preference compatibility and settings rendering without
network access or replacing an installation. It is not evidence of a successful
live release upgrade or of Windows native installation behavior.

In-app installation requires an extracted Windows release or an installed,
writable macOS `.app` outside a mounted disk image/App Translocation, or a running
x86-64 AppImage in a writable directory on a filesystem supporting hard links.
AppImages retain their original filename, validate the Type 2 ELF architecture,
and atomically replace the outer image after shutdown. An immediate launch failure
restores the previous image; the two-second check is not an application-health test.
macOS checks
strict code-signature validity, the existing publisher's TeamIdentifier and bundle
identifier, and Gatekeeper acceptance. Windows currently relies on the repository's
HTTPS/checksum trust boundary because its published packages are unsigned. When
installed via the per-user installer (`%LOCALAPPDATA%\Programs\Serein`), write
permissions are maintained without administrator elevation, and the update helper
automatically updates the Windows uninstall `DisplayVersion` registry key upon
successful upgrade. Native helpers wait for the old process to exit, retain a rollback
copy during replacement, and relaunch Serein. A failed recovery leaves its backup
available with a visible recovery path on the next update attempt.

## Linux screen sharing

The system screen-sharing picker requires PipeWire, a ScreenCast-capable portal backend for the current
desktop (GNOME, KDE or the compositor-specific backend), and GStreamer Base/Good plus
the PipeWire source plugin. GStreamer 1.24+ is recommended; GPU scaling/encoding also
needs the applicable VA, NVCodec and OpenGL plugins and working driver support.
Native packages declare the PipeWire and Base runtime plugins; hardware codec availability
still depends on distribution packaging and drivers. The software fallback reuses bundled
OpenH264. Flatpak needs compatible plugins/GPU access inside its runtime; no extra sandbox
permission or host socket access is added. Native Linux validation remains pending.

Niri portal capture normalizes frame timestamps at arrival before frame-rate filtering,
including on Niri 26.04 where presentation timestamps remain constant. This preserves
the existing VA-API/NVENC/OpenH264 selection and bounded buffers. Other desktops and
native X11 retain their existing timestamp handling. The offline `linux_screen --niri-timestamps` regression is synthetic; native capture and Discord delivery remain
unverified. See [the screen-sharing checks](voice.md) for build/run commands.

Screen sharing also tries the legacy `vaapih264enc` element when modern VA encoding
fails. This optional system plugin uses CPU scaling and hardware H.264 encoding;
it does not require `vaapipostproc`. Check availability with
`gst-inspect-1.0 vaapih264enc` in the same runtime as Serein. Installing the modern
`va` plugin alone does not provide this legacy element. Driver compatibility still
requires an actual encode test; `vainfo` only advertises capabilities.

Native X11 sessions can instead explicitly select “Entire X11 desktop · all monitors ·
no portal”. This uses `ximagesrc` from GStreamer Good, already a native package
dependency, and shares the whole desktop. No direct capture starts after a failed or
cancelled portal request. X11 capture and live delivery remain unverified.

Optional Linux stream audio uses native `libpulse` per-application monitoring on
PulseAudio or PipeWire's PulseAudio server. Source builds need the libpulse development
package (`libpulse-dev`, `pulseaudio-libs-devel`, `libpulse-devel` or Arch's `libpulse`).
The existing Flatpak PulseAudio socket permission covers this access; the ScreenCast
portal's PipeWire remote grants video only. Windows uses native process loopback: one
exclude-Serein capture on build 20348+ (Windows 11 / Server 2022), and per-application
captures on older Windows 10 builds. Both exclude Serein's playback. Sharing a window captures
only that window's application, as Discord does; sharing a screen captures other applications. There is no whole-output fallback. Hardware
exclusion and receiving sound in an official client remain unverified.

## High-resolution video attachments

Inline playback accepts source resolutions supported by the installed native codec and device,
including sources larger than 4K. Larger sources are fitted, without upscaling, into the existing
playback surface: at most 3840 pixels per side and 3840×2160 pixels in total. Portrait and
ultrawide aspect ratios are preserved to integer-pixel rounding. This is a playback surface
budget, not a source-resolution rejection. Windows requests resized Media Foundation output,
macOS asks AVFoundation for pictures of the fitted size on the system lane and scales into a bounded VideoToolbox pixel buffer on the owned lane, and Linux scales after applying rotation and
before queuing decoded video. The original attachment is unchanged.

On macOS the system player's pictures, scaled ones included, and an owned-lane VideoToolbox
picture that needs no scaling stay on their IOSurface and the Metal renderer samples them in
place; a picture VideoToolbox had to scale, a software decoder's plain buffer or a non-Metal
renderer copies the planes as before. Linux and Windows copy every picture. A
playing attachment, a watched stream and remote cameras present each new picture over the
last ui pass's shapes without running the ui again (wgpu renderer; unverified on Windows),
until input, a state change or a visible seek bar asks for a pass. Stream and camera pictures
are still copied on every platform.

Codec profiles, hardware capabilities, the 100 MiB encoded attachment limit and the two-hour
duration limit still apply. Supporting a source does not promise native-resolution rendering
or a particular frame rate. Live screen sharing has its separate existing limits.

## Attachment video lanes

Before any decoder is created, a header probe reads the container header and codec
configuration through the same bounded range reader: container (MP4/M4V, QuickTime, WebM,
Matroska; Ogg, AVI, MPEG-TS and FLV are recognised and refused), video codec with profile,
bit depth, chroma format, transfer function and Dolby Vision profile, audio codec, size and
duration. It reads the MP4 `moov` (at most 32 MiB) or the EBML header, Info and Tracks (at
most 1 MiB each) and no media. The probe then routes the attachment to one of two lanes or
to a specific message in the video card:

* **System lane**: the operating system's own. macOS: the system player (`AVPlayer`),
  described below. Windows: Media Foundation, when `MFTEnumEx` lists a
  video decoder for the codec. Linux: GStreamer `decodebin` restricted to an element
  allowlist, when the registry holds the allowlisted demuxer for the container and an
  allowlisted decoder for the track (see "Linux system lane" below).
* **Owned lane**: Serein's own bounded MP4 and WebM/Matroska demuxers with bundled decoders.
  AV1 uses rav1d (the Rust port of dav1d; at most four threads, 10-bit pictures reduced to
  8-bit, film grain applied) and H.264 uses OpenH264 (8-bit 4:2:0 only) on every platform.
  On macOS the owned lane also uses VideoToolbox for H.264, HEVC, VP9 (its supplemental
  decoder) and, where the Mac decodes AV1 in hardware, AV1; those pictures stay on the
  IOSurface. Audio is AAC, Vorbis, FLAC, MP3 and ALAC through
  Symphonia, Opus through libopus with its pre-skip removed, and PCM in Matroska; mono or
  stereo only.

Routing: macOS sends WebM/Matroska to the owned lane; VP8 is refused (no VP8 decoder is
bundled). Plain MP4/MOV also goes to the owned lane first: 8-bit 4:2:0 SDR H.264 or HEVC,
with no sound or mono/stereo AAC, MP3, ALAC, FLAC or Opus, and no edit list beyond one edit
at normal speed that starts within half a second of the media's beginning and shows it to
within half a second of its end. It starts sooner there and
needs no AVFoundation byte cache. Every other MP4/MOV goes to the system player: 10-bit
HEVC (which covers HDR10 files whose container carries no colour box), PQ, HLG or BT.2020
tagging, Dolby Vision other than profile 5, 4:2:2 and 4:4:4, ProRes, MPEG-4 Part 2, VP9,
AV1 on a Mac with hardware AV1 (without it AV1 is the owned lane's), AC-3/E-AC-3, PCM,
multichannel or unrecognised sound, longer or multiple edits, and fragmented files. The
channel count is the MP4 sample entry's, which can understate an AAC stream's; such a file
reaches the system player through the retry below.
Windows and Linux keep every codec their system decodes on the system lane; without a
system decoder, AV1 and 8-bit H.264 go to the owned lane, and HEVC, VP9 and VP8 are refused
with a message naming what to install (HEVC Video Extensions or VP9 Video Extensions from
the Microsoft Store; the distribution's GStreamer package on Linux). On Linux a container
whose GStreamer demuxer is missing also goes to the owned lane when that lane decodes the
codec. Dolby Vision profile 5 (from the MP4 sample entry or a Matroska block-addition
mapping) and 10-bit or 4:2:2/4:4:4 H.264 without a system decoder are refused by name; AV1
coded as RGB (identity matrix) is refused by the owned lane. A system lane that refuses the format,
codec or stream, at open or later during playback, is retried once on the owned lane when
that lane decodes the codec, resuming at the last displayed position; on macOS that covers
a file `AVPlayer` refuses, one whose video track shows no picture within a second of
playing, and a failure after pictures were shown. On macOS the retry also runs the other
way: an MP4/MOV the owned lane was given first and refuses or fails on is reopened in
`AVPlayer` at the last displayed position. There is one such retry per playback, and the
first lane's reason is shown when both refuse. Inside the owned lane,
a VideoToolbox session that opens but refuses the first packets of an AV1 or H.264 track
is replaced by rav1d or OpenH264 before any picture is shown. Nothing is installed,
downloaded or converted, and no external helper process runs; the earlier optional FFmpeg
transcode on macOS is removed.

The macOS system lane: `AVPlayer` demuxes, decodes, keeps audio and video in sync and plays
the audio on the default output device. It is given a private URL that names nothing and
asks Serein for byte ranges, which are answered from the same bounded attachment reader, at
most 256 KiB per response, so no attachment URL or token reaches AVFoundation; the probe's
container picks the type it is told (MPEG-4 or QuickTime). AirPlay is turned off for these
players. Serein paces what the player may read: each request is answered with at most
2 MiB, and in total with a burst of about twelve seconds of media (at least 4 MiB), renewed
by a seek, plus what has played since at 1.25 times the file's average byte rate; a player
left waiting for data is given more. On a synthetic 60-second, 6 Mbit/s 1080p60 clip that
was 18 MiB read ten seconds into playback, where the unpaced player had read 38 MiB; what
AVFoundation then keeps in memory is its own. The player and its item are created,
controlled and released on the main thread; pictures are pulled on the playback thread as
8-bit IOSurfaces. An SDR source's pictures keep the decoder's own YCbCr, range and colour
tags, so nothing is converted and the renderer applies the tagged matrix as for the owned
lane; a source whose header or track description says PQ, HLG or BT.2020 is converted to
BT.709 SDR by AVFoundation. Spatial audio rendering is turned off for these players. The
item's clock is read from the output about four times a second while it runs and carried
on by the host clock in between. On a synthetic 1080p60 H.264 clip in release demo builds
the system player used about 1.4 points of a core more than the owned lane (17.4% against
16.0%, three alternating runs each on a machine that was otherwise in use) and 40 MiB more
resident memory, 32 MiB of it AVFoundation's own byte cache, and showed its first moving
pictures about a third of a second later; that is why plain MP4/MOV is routed to the owned
lane first. With that route the same clip measured the same as the owned lane alone
(15.6–16.3% against 15.1–15.9%, 214–215 MiB both). A seek first
lands on a keyframe within a quarter second of the target when there is one, then on the
exact picture once seeking stops. Idle-stage posters and everything else that pulls single
pictures use the owned lane on macOS, which decodes MP4 H.264 and HEVC through VideoToolbox
too; the earlier separate MP4-to-VideoToolbox system decoder is removed.

Software decoders accept sources up to twice the playback surface in pixels and average
them down by a whole factor; larger sources are refused. MP4 PCM, AC-3/E-AC-3 and
multichannel audio are not decoded by the owned lane, which then reports the attachment as
unsupported rather than playing it silently. Edit lists are not applied.

Verification: offline with synthetic fixtures on macOS (Apple silicon): probe, routing
policy for all three systems, WebM demuxing including malformed input, VP9 and AV1 through
VideoToolbox, AV1 through rav1d and H.264 through OpenH264 compared picture by picture
with VideoToolbox, Opus and AAC timing, seeking, and the open-time handover to the owned
lane. The macOS routes were checked offline on the same Mac with synthetic clips in the
demo app: 8-bit H.264 with AAC played on the owned lane; 10-bit HDR10-tagged HEVC, ProRes
and H.264 with 5.1 AAC played in `AVPlayer`, as H.264, HEVC (`hvc1`), VP9 and AV1 in MP4
had before plain files were routed away from it; VP9 and AV1 in WebM played on the owned
lane. Both retries were seen once each: an HEVC MP4 tagged `hev1` with a delayed sound
track, which `AVPlayer` refused, played on the owned lane, and an H.264 MP4 whose sample
entry claims stereo for a 5.1 AAC stream, which the owned lane refused, played in
`AVPlayer`. A failure in the middle of playback on either lane, attachments served by Discord's CDN, Intel Macs, the system's media
keys and Now Playing controls, and the look of the HDR conversion are unverified. The Linux
build and the rav1d/OpenH264 paths are exercised in a container without a
display. The Windows decoder check and Windows routing are compiled by CI only and
unverified at runtime; Windows on ARM builds rav1d without assembly. No attachment from
Discord was played, and software AV1 speed at high resolutions is unmeasured.

Windows passes MPEG-4/MOV and WebM/Matroska attachments to Media Foundation; a recognized container can still fail when its video or audio codec is not installed.

### Linux system lane

Attachment pipelines plug only allowlisted GStreamer elements. The allowlist is applied to
each attachment's `decodebin` through its `autoplug-select` and `autoplug-sort` signals; the
registry and its ranks are not changed, so live streams, camera video, screen sharing and
WebKit are unaffected.

* Demuxers: `qtdemux` (MP4/MOV) and `matroskademux` (WebM/Matroska).
* Parsers: `h264parse`, `h265parse`, `av1parse`, `vp9parse`, `mpeg4videoparse`, `aacparse`,
  `opusparse`, `vorbisparse`, `flacparse`, `mpegaudioparse`, `ac3parse`.
* Hardware video decoders, tried before software: the H.264, HEVC, VP8, VP9 and AV1
  decoders of the `va` (`va*dec`), legacy `vaapi` (`vaapi*dec`), `video4linux2`
  (`v4l2*dec`) and `v4l2codecs` (`v4l2sl*dec`) plugins, except wrapper bins such as
  `vaapidecodebin` and `vavp9alphadecodebin`, which create children the allowlist never
  sees. If a pipeline that plugged a hardware decoder fails to open, it is opened once
  more with software decoders only; when no software decoder exists either, the message
  says the hardware decoder failed rather than that no decoder is installed.
* Software video decoders: `vp8dec`, `vp9dec`, `dav1ddec`, `av1dec`, `openh264dec`, and
  from libav only `avdec_h264`, `avdec_h265`, `avdec_vp8`, `avdec_vp9`, `avdec_mpeg4` and
  `avdec_prores`.
* Audio decoders: `avdec_aac`, `faad`, `fdkaacdec`, `opusdec`, `vorbisdec`, `flacdec`,
  `mpg123audiodec`, `avdec_mp3`, `avdec_alac`, `avdec_ac3`, `avdec_eac3`.

Every other element is skipped and logged once per process to standard error (at most 32
names), with one line describing the demuxers and decoders found. A video whose only
installed decoder is outside the allowlist reports that instead of a missing decoder.
NVIDIA's `nvcodec` decoders are not on the allowlist: they outrank `avdec_h264`, and several
inline videos starting together hung the NVIDIA driver and froze the X11 desktop on a
GTX 750 Ti (driver 580).

Routing uses the same allowlist: for a codec the header probe names, a file is sent to
GStreamer only when an allowlisted demuxer and decoder are registered for it. A track the
probe cannot name is sent to GStreamer, where the allowlist accepts or refuses it at open.
Native packages require only the Base and Good plugin sets, which hold
both demuxers, VP8, VP9, Opus, Vorbis, FLAC and MP3 but no H.264, HEVC, AV1 or AAC decoder.
On such an install:

| Video | Lane |
| --- | --- |
| H.264 (8-bit 4:2:0) and AV1 in MP4/MOV/WebM/Matroska | Owned lane (OpenH264, rav1d, Symphonia, libopus) |
| VP9, VP8 | System lane (`vp9dec`, `vp8dec`) |
| HEVC | Refused: install the GPU's VA-API driver with the Bad plugins, or `gstreamer1.0-libav` built on a full FFmpeg |
| 10-bit or 4:2:2/4:4:4 H.264, MPEG-4 Part 2, ProRes | Refused: install `gstreamer1.0-libav` (`gstreamer1-plugin-libav` on Fedora, `gst-libav` on Arch) |

The system lane plays a video without sound when no allowlisted decoder for
its audio track is installed (for example AAC next to VP9 without libav, `faad` or
`fdkaacdec`).

Pictures are bounded before they reach an application queue. Software and V4L2 decoders
use `videoflip video-direction=auto`, `videoscale` and `videoconvert`. A decoder that
leaves pictures in VA memory uses `vapostproc` to scale on the GPU, then `videoflip`; a
`vapostproc` that cannot be linked falls back to the software chain. Pictures are still
copied to system memory (no DMA-BUF import).

Verification (offline, synthetic fixtures, containers on arm64 without a GPU; Debian 13,
GStreamer 1.26.2): with Base, Good, Bad and libav installed, the H.264, VP9 and AV1
fixtures play on the system lane and every plugged element is on the allowlist; with only
Base and Good, the H.264 MOV and the AV1 MP4/WebM fixtures play on the owned lane and the
VP9 WebM fixture on the system lane; a Motion JPEG Matroska file, decodable only by the
installed but refused `jpegdec`, fails with the allowlist message. The demo build was also
run under Xvfb with llvmpipe and a local clip without audio (the containers have no audio
device): 720p H.264 MP4 with only Base and Good, and 720p VP9 WebM with all plugin sets,
both showed advancing frames. Unverified: every
hardware decoder (VA, VA-API, V4L2), the hardware-first order on a real registry, the
software retry after a hardware failure, the `vapostproc` branch, x86-64, and any
distribution other than Debian 13. No attachment from Discord was played.

## HEIC still images

Windows HEIC/HEIF attachment previews and composer thumbnails use Windows Imaging
Component (WIC) and its installed HEIF/HEVC codecs. Install the Microsoft HEIF
Image Extensions and an applicable HEVC codec if decoding is unavailable. No codec
library, installer or DLL is bundled; only the existing `windows` crate gains its
Imaging bindings. Executable/package size changes have not been measured.

Only the primary still frame is decoded, on existing blocking workers, within the
existing encoded-byte, source-dimension and scaled RGBA allocation limits (also
capped at 32 MiB encoded, 8192 pixels per edge and 128 MiB RGBA). OS codec scratch allocations are
not controlled by Serein. WIC scales to the requested output edge before Serein
allocates RGBA pixels, so large sources can produce bounded composer thumbnails.
Originals remain unchanged when uploaded, with image/heic
or image/heif MIME types. Incoming attachments prefer Discord's existing image
proxy; attachment originals can fall back to the validated CDN URL even without
a HEIC filename suffix.
On Windows, attachment viewers prefer that original, with the existing 4096-pixel
longest-edge display limit; larger photos are downscaled. Missing service dimensions
use decoded pixels for the aspect ratio and displayed resolution, so that resolution
is the decoded rendition, not necessarily the full source photo. Original downloads
remain unchanged.
Missing codecs or corrupt/oversized files retain the existing failed-preview state.
macOS and Linux have no local HEIC decoder in this implementation; proxy-provided
PNG/JPEG/WebP renditions can still display. The offline Windows check decodes an
original synthetic 6000x4000 HEIC both at source size and as a 320px thumbnail,
checking dimensions and pixel conversion. Owner photos and live Discord remain unverified.

## Windows screenshots-and-recording permission — November 4, 2026

Windows 11 builds that expose Settings > Privacy & security > Screenshots and screen recording keep
a per-application consent for programmatic Graphics Capture. On Windows 11 build 26300 a locally
built, unpackaged executable was denied at the capture item with `E_ACCESSDENIED` ("You do not have
permission to capture the given monitor"), and the Settings page listed no request; the installed
copy at its own path had a consent record from earlier capture and worked. Serein now asks the
platform for that consent with `GraphicsCaptureAccess.RequestAccessAsync(Programmatic)` when a share
starts. An unpackaged executable answers `NotDeclaredByApp`, so the capture item keeps deciding;
`DeniedByUser` or `DeniedBySystem` names the setting in the share dialog. The diagnostic log records
the start failure with its reason instead of a generic message. The permission is per executable
path, so a build run from a different folder (a local release build beside an installed copy) needs
its own allowance even when the other copy works. The capture pipeline itself is unchanged.
