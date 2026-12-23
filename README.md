# Serein

<p align="center">
  <a href="https://github.com/ViceVerse-cz/Serein">
    <img src="docs/preview.png" alt="Serein Native Discord Client" width="900" style="max-width: 100%; height: auto; border-radius: 8px; box-shadow: 0 4px 20px rgba(0,0,0,0.3);" />
  </a>
</p>

<p align="center">
  <strong>A lightweight, native Discord desktop client written in Rust, powered by egui and wgpu.</strong>
</p>

<h3 align="center">
  <a href="https://discord.gg/UqTDGCENaN">Join our Discord server for updates</a>
</h3>

<p align="center">
  <a href="#downloads--installation"><strong>Downloads</strong></a> &nbsp;•&nbsp;
  <a href="#highlights"><strong>Highlights</strong></a> &nbsp;•&nbsp;
  <a href="#feature-showcase"><strong>Showcase</strong></a> &nbsp;•&nbsp;
  <a href="#measured-performance-vs-official-discord"><strong>Benchmarks</strong></a> &nbsp;•&nbsp;
  <a href="CONTRIBUTING.md#quick-dev-start-guide"><strong>Quick Dev Start</strong></a> &nbsp;•&nbsp;
  <a href="docs/features.md"><strong>Features</strong></a> &nbsp;•&nbsp;
  <a href="#architecture-overview"><strong>Architecture</strong></a>
</p>

<p align="center">
  <a href="https://discord.gg/UqTDGCENaN"><img src="https://img.shields.io/badge/Discord-Join%20our%20Discord%20server%20for%20updates-5865F2?logo=discord&logoColor=white" alt="Discord" /></a>
  <a href="https://github.com/ViceVerse-cz/Serein/releases"><img src="https://img.shields.io/github/v/release/ViceVerse-cz/Serein?label=release&color=blue" alt="GitHub Release" /></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/rust-1.100.1_pinned-blue.svg?logo=rust" alt="Rust 1.100.1 Pinned" /></a>
  <a href="crates/ui"><img src="https://img.shields.io/badge/ui-egui%20%2F%20wgpu-orange.svg" alt="UI egui/wgpu" /></a>
  <a href="docs/platform-support.md"><img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-informational.svg" alt="Platform Support" /></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-green.svg" alt="License: MIT or Apache-2.0" /></a>
</p>

---

## Downloads & Installation

Go to [GitHub Releases](https://github.com/ViceVerse-cz/Serein/releases) to download pre-compiled releases for macOS (compressed .app), Linux (.AppImage) and Windows (.exe).

**Linux**

Flatpak ([packaging guide](packaging/flatpak/README.md)):

```sh
flatpak install --user https://viceverse-cz.github.io/Serein/flatpak/serein.flatpakref
```

Signed repositories for Debian 13, Ubuntu 26.04, Fedora, openSUSE & Arch-based distros ([repo detail & guide](packaging/repositories/README.md)):

```sh
curl -fsSL https://viceverse-cz.github.io/Serein/setup.sh | sh
```

[Nix flake](packaging/nix/README.md) · [Gentoo overlay](packaging/linux/README.md#gentoo-overlay-source-or-binary) · [AppImage guide](packaging/appimage/README.md)

**macOS**

Homebrew:

```sh
brew install --cask viceverse-cz/serein/serein
```

Or download the installer zip package from Releases, extract it, and drag `Serein.app` to `/Applications`.

**Windows**

Install the `.exe` from GitHub Releases, or use [PowerShell setup and portable installer](packaging/windows/README.md).

---

> [!WARNING]
> **Unofficial and not endorsed by Discord.**
> Serein communicates directly with Discord's public gateway and REST endpoints for your existing account. Automating normal accounts outside the official OAuth2/bot API violates Discord's Terms of Service and carries risk of account termination. Technical interoperability does not imply platform approval. Review the [compatibility matrix](docs/discord-compatibility.md) and [authentication guide](docs/authentication.md) before use.

---

## Highlights

- ⚡ **Pure native performance:** Rust, `egui`, and `wgpu`; minimal idle CPU, low memory, fast launch; no Electron or web runtime.
- 🌐 **Direct transports:** Discord gateway and REST with rate-limit cooldowns, heartbeat/reconnect/resume, and partial payload patching.
- 🎙️ **Voice, video & screen sharing:** 1-to-1/group DM and server voice, push-to-talk, acoustic echo cancellation and noise suppression, Opus, DAVE v1 encryption, native screen capture, and hardware-accelerated playback (Linux native capture remains unverified; live Discord interoperability and physical audio are untested).
- 🔒 **Secure sign-in and storage:** ephemeral native login webview with origin-checked handoff; tokens in the OS credential store by default; bounded, account-isolated local SQLite cache; sanitary logout.
- 🧵 **Full client surface:** forums and threads, server administration (profiles, roles, audit log, invites, moderation), profile editor, GIF/Twemoji picker, multi-file uploads, keybinds, and Discord Rich Presence/game detection.
- 🎨 **Extensions & themes:** opt-in Wasm plugins and a community theme shop with permission review and preview cards.

See the [Feature Matrix](docs/features.md) for the full capability list, and [Discord Compatibility](docs/discord-compatibility.md) for protocol details and evidence.

---


## Supported languages

- 🇺🇸 English (`en-US`)
- 🇪🇸 Español (`es`)
- 🇫🇷 Français (`fr`)
- 🇩🇪 Deutsch (`de`)
- 🇷🇺 Русский (`ru`)
- 🇧🇷 Português (Brasil) (`pt-BR`)
- 🇹🇷 Türkçe (`tr`)
- 🇯🇵 日本語 (`ja`)
- 🇰🇷 한국어 (`ko`)
- 🇵🇱 Polski (`pl`)
- 🇮🇹 Italiano (`it`)
- 🇨🇿 Čeština (`cs`)
- 🇹🇼 繁體中文 (`zh-TW`)
- 🇨🇳 简体中文 (`zh-CN`)
- 🇻🇳 Tiếng Việt (`vi`)
- 🇩🇿 Arabic (العربية) (`ar`) — native right-to-left (RTL) interface support

## Feature Showcase

| Voice Calls & Live Screen Sharing | User Settings & Profile Customizer |
| :---: | :---: |
| <img src="docs/screenshots/voice-calls-screenshare.png" alt="Voice Calls & Screen Sharing" width="450" /> | <img src="docs/screenshots/user-settings.png" alt="User Settings & Profile Customizer" width="450" /> |
| **Server Administration & Profiles** | **Threads & Forum Channels** |
| <img src="docs/screenshots/server-settings.png" alt="Server Administration & Profiles" width="450" /> | <img src="docs/screenshots/threads-forums.png" alt="Threads & Forum Channels" width="450" /> |
| **Multi-File Attachment Uploads** | **GIFs & Twemoji Picker** |
| <img src="docs/screenshots/file-uploads.png" alt="Multi-File Attachment Uploads" width="450" /> | <img src="docs/screenshots/gifs-and-emojis.png" alt="GIFs & Twemoji Picker" width="450" /> |

---

## Measured Performance vs. Official Discord

> **Testing scenario:** browsing channels while joined in a voice channel and streaming screen at 60 FPS on macOS.

| Metric | Official Discord client (Electron) | Serein (native Rust + egui/wgpu) | Advantage |
|---|:---:|:---:|:---:|
| **Memory (RAM)** | **1,178.4 MB** *(across 7 helper processes)* | **129.7 MB** *(single unified process)* | **~9× less memory (-89%)** |
| **CPU usage** | **22.8%** *(renderer + helper processes)* | **8.1%** | **~2.8× lower CPU (-64%)** |

| Official Discord (Electron) | Serein (Native Rust) |
| :---: | :---: |
| **RAM: ~1,178.4 MB across 7 processes** | **RAM: 129.7 MB single process** |
| <img src="docs/screenshots/perf-discord-ram.png" alt="Discord RAM Usage" width="450" /> | <img src="docs/screenshots/perf-serein-ram.png" alt="Serein RAM Usage" width="450" /> |
| **CPU: 22.8% total** | **CPU: 8.1% total** |
| <img src="docs/screenshots/perf-discord-cpu.png" alt="Discord CPU Usage" width="450" /> | <img src="docs/screenshots/perf-serein-cpu.png" alt="Serein CPU Usage" width="450" /> |

---

## Quick Start

### Prerequisites
Rust **1.100.1** is pinned. Ensure you have the standard C/C++ toolchain, CMake, Git and libclang installed for your platform (the bundled BoringSSL TLS library is built from source):
- **macOS:** Xcode command-line tools (`xcode-select --install`)
- **Linux:** GCC/Clang, ALSA development headers, `pkg-config`, GTK 4, WebKitGTK 6.0, fontconfig, and Vulkan drivers (see [Platform Support](docs/platform-support.md))
- **Windows:** Visual Studio C++ build tools and WebView2 Runtime

### Running Locally

```sh
# 1. Run synthetic conversations; extension browsing uses public GitHub downloads
cargo run --locked --features demo -- --demo

# 2. Launch standard client with voice (uses saved login or official webview)
cargo run --locked
```

Default source builds keep SQLite, image caches, extensions and game metadata in the OS-local
`serein-development` directory, isolated from installed Serein data and safe from `cargo clean`.
Set `SEREIN_DATA_DIR` to another absolute path when development copies need separate data roots;
packaged builds use the normal `serein` directory when the variable is absent. Login tokens remain
in the operating-system credential store under separate development and packaged-build entries.

### Workspace Commands

```sh
# Run full workspace validation (formatting, Clippy, tests, policy checks)
cargo xtask check

# Run release reducer benchmark
cargo replay

# Run authentication bridge JS test harness
node tests/login-handoff.cjs

# Package release including voice (macOS .app bundle, Linux .deb by default)
cargo xtask package
```

---

## Feature Matrix

| Capability | Status | Notes |
|---|---|---|
| **Navigation & Guilds** | Implemented | Collapsible categories, cached icons, guild channels, forum channels, active threads, DM lists, People pane, and server channel context menus |
| **Message Timeline** | Implemented | Virtualized variable-height rows, inline link confirmations, spoiler text/media reveal, unread message banners, deleted message protector, and local timezone timestamps |
| **Markdown & System Messages** | Implemented | Bold, italics, code blocks, blockquotes, clickable links, and styled system events with tinted Phosphor icons and clickable member names |
| **Reactions & Emojis** | Implemented | Twemoji rendering, native reaction counts, eight-emoji quick picker, full emoji picker integration, custom guild emojis, and add/remove reaction controls |
| **GIFs & Media Search** | Implemented | KLIPY GIF picker with search, favorites category, and one-click direct sending |
| **User Mentions & Autocomplete** | Implemented | Clickable user mentions with interactive composer autocompletion and visual highlight styling |
| **Media Previews & Video Player** | Implemented | Inline MOV, MP4, and WebM playback where platform codecs are available; media copy/save context menus, inline image cards, embed cards, related embed image galleries, and full-resolution image viewer modals |
| **File & Attachment Uploads** | Implemented | Multi-attachment batch staging with file-type badges (PDF, ZIP, STL, images), thumbnail previews, individual file removal, upload progress bar, and drag-and-drop |
| **Voice Engine & Calls** | Implemented | 1-to-1/group DM calls & server channels, Opus codec, DAVE v1 E2EE, Sonora AEC3 acoustic echo cancellation, RNNoise or DeepFilterNet suppression, push-to-talk (`V`), audio device selector |
| **Voice Messages** | Implemented | Inline voice message playback with interactive waveforms and bounded streaming audio buffering |
| **Screen Sharing & Video** | Implemented | Native screen capture (macOS ScreenCaptureKit, Windows Graphics Capture, Linux portal/PipeWire with VA-API/NVENC hardware encoding and software fallback; Linux native capture remains unverified), quality presets (480p/720p/1080p/1440p/2160p, up to 60fps), and local camera/screen previews |
| **Camera Video & Stream Viewing** | Implemented | Hardware-accelerated decoding (macOS VideoToolbox, Linux VA-API, Windows DXVA/D3D11) for incoming screen streams and camera video feeds |
| **Threads & Forum Channels** | Implemented | Forum post listing, recent activity sorting, active thread browsing, and new forum post / thread creation |
| **Server Administration** | Implemented | Server profile editor (banners, icons, traits), custom sticker upload/edit/delete, role management with permissions matrix, audit log viewer, invite tracking and revocation, integrations/webhooks, and member moderation |
| **Extensions & Theme Shop** | Implemented | Git-backed plugins, community theme catalog with preview cards and color presets, permission prompt modals, and deleted-message protector |
| **Keybinds & Shortcuts** | Implemented | In-app keybind cheat sheet with raised keycaps, quick edit (`Up`), quick delete (`Backspace`), and keyboard navigation hotkeys |
| **Rich Presence & Game IPC** | Implemented | Discord IPC and WebSocket RPC servers plus running-game detection; displays activities in member rosters, DMs, and user profiles; opt-in system tray |
| **Profile Cards & Editing** | Implemented | On-demand profile popouts with banners, bios, badges, connections; native in-app editor for display name, bio, pronouns, and custom accent color with live preview |
| **Server & Group Actions** | Implemented | Server dropdown with friend invites and leave server; group DM actions (edit name/icon preview, mute, leave) |
| **Context Menus & Shortcuts** | Implemented | Right-click context menus for messages, media (save/copy), server channels, and members |
| **Typing Indicators** | Implemented | Displays incoming typing with short expiry; Serein strictly avoids emitting outgoing typing signals |
| **Persistence & Drafts** | Implemented | Bounded SQLite cache for history, drafts, settings, and diagnostics; OS credential store for auth tokens; sanitary logout |
| **Internationalization** | Partial | Bundled Inter font, CJK and Arabic font fallbacks included; Arabic (`ar`) UI localization and native right-to-left (RTL) layout support are implemented; full IME and bidirectional editing remain unverified |
Screenshots and further measurements: [Performance findings](docs/performance.md#headline-comparison-serein-vs-official-discord).

---

## Architecture Overview

Serein is a multi-crate Cargo workspace that isolates UI rendering from networking, persistence, and service protocols: `ui` renders and virtualizes panels, `client-core` owns state, and the `discord-*` crates handle wire protocol, REST, gateway, and voice, with `local-store` and `platform` providing bounded persistence and OS integration. Voice ships in every desktop build. See [Architecture](docs/architecture.md) for the crate map and invariants.

---

## Security & Storage Policy

- **Token protection:** tokens use the OS credential store by default (macOS Keychain, Windows Credential Manager, Linux Secret Service), remain redacted in memory, and support an explicit unencrypted plaintext fallback only when the keyring does not work.
- **Bounded local data:** history, drafts, settings, diagnostics, and image previews live in an account-isolated SQLite store with byte/count bounds; it is **not** encrypted by the application, and explicit logout erases the account's data.
- **No bypasses or telemetry:** no CAPTCHA/MFA bypasses, bot substitutions, token scrapers, analytics, or tracking beacons.

Full details: [Storage Policy](docs/storage-policy.md), [Threat Model](docs/threat-model.md), [Authentication](docs/authentication.md), and [Security Policy](SECURITY.md).

---

## Documentation

- [Feature Matrix](docs/features.md) · [Architecture](docs/architecture.md) · [Discord Compatibility](docs/discord-compatibility.md)
- [Authentication](docs/authentication.md) · [User-Solved Invite Verification](docs/invite-verification.md) · [Storage Policy](docs/storage-policy.md)
- [Platform Support](docs/platform-support.md) · [Performance Findings](docs/performance.md) · [Voice](docs/voice.md) · [Design](docs/design.md)
- [Threat Model](docs/threat-model.md) · [Security Policy](SECURITY.md)
- Extensions and themes: [Community Extensions](docs/extensions.md) · [SDK Overview](docs/extension-sdk-overview.md) · [SDK Reference](docs/extension-sdk-reference.md) · [SDK Actions](docs/extension-sdk-actions.md) · [SDK Troubleshooting](docs/extension-sdk-troubleshooting.md) · [First-Plugin Tutorial](examples/extensions/README.md) · [Catalog](extensions/README.md) · [Catalog Plugins](extensions/plugins/README.md) · [Theme API](docs/theme-api.md) · [Extension SDK Creator Wiki](https://github.com/ViceVerse-cz/Serein/wiki)
- Packaging: [Linux](packaging/linux/README.md) · [Flatpak](packaging/flatpak/README.md) · [Signed Repositories](packaging/repositories/README.md) · [AUR](packaging/aur/README.md) · [Nix](packaging/nix/README.md) · [Windows](packaging/windows/README.md) · [macOS](packaging/macos/README.md)
- Development: [Contributing](CONTRIBUTING.md) · [Fuzzing](fuzz/README.md)
- [Third-Party Licenses & Notices](THIRD_PARTY_NOTICES.md)

---

## License

Original Serein code is dual-licensed under either:

- **MIT License** ([LICENSE-MIT](LICENSE-MIT))
- **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE))

at your option. Third-party library notices, bundled font licenses (Inter, Noto Sans CJK/Arabic), and Twemoji graphics licenses are cataloged in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
