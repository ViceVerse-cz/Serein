> [!CAUTION]
> **An official native Discord client has been announced.** Discord's CTO [confirmed](https://x.com/svishnevskiy/status/2118081920194203799) on November 4, 2026 that the desktop app is being rebuilt in Rust with GPUI in place of Electron, aiming for user testing soon but without a date. Serein remains an independent, unofficial client with no connection to that build — see the [coverage](https://windowsforum.com/news/discord-phoenix-rust-and-gpui-replace-electron-on-windows-but-290mb-ram-claims-need-testing.450993/).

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
