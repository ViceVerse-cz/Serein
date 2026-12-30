# Linux packages

Release builds target native packages for Ubuntu 26.04 (`apt`, x86_64 and ARM64), Fedora 44/45 (`dnf`),
openSUSE Tumbleweed (`zypper`) and Arch (`pacman`), plus a
[Flatpak bundle](../flatpak/README.md) for distributions with a compatible Flatpak runtime.
The [AppImage](../appimage/README.md) supports in-app updates on Linux x86_64
and ARM64 with the documented host GTK4/WebKit6 runtime; its release builds
target Ubuntu 24.04 for glibc 2.39 compatibility.
Download the file labelled for your distribution from
[Releases](https://github.com/ViceVerse-cz/Serein/releases), then use its actual filename:

```sh
sudo apt install ./serein-*.deb                     # Ubuntu 26.04
sudo dnf install ./serein-*.fc44.*.rpm              # Fedora 44
sudo dnf install ./serein-*.fc45.*.rpm              # Fedora 45
sudo zypper install ./serein-*.suse.*.rpm           # openSUSE Tumbleweed
sudo pacman -U ./serein-*.pkg.tar.zst               # Arch
flatpak install --user ./serein-*.flatpak           # Flatpak bundle
```

Use a directory containing only the selected package. Local build artifacts are
unsigned; package-manager signature policy may require an operator-signed package.
The [signed repository setup](../repositories/README.md) prepares apt, dnf/zypper
and pacman repositories for normal package-manager upgrades. Hosting and signing
credentials must be configured before those repository URLs are usable. Serein is
not listed in distribution archives or Flathub by this change. An optional
[AUR binary recipe](../aur/README.md) is prepared in this repository for maintainer
submission; it does not configure a pacman repository or claim AUR publication.

Native DEB, RPM and Arch packages require the GStreamer Good plugin set, which
provides `autoaudiosink` used by WebKit. Package-manager installation pulls it in
even when recommended/optional packages are disabled. This changes future packages,
not already-published releases. Source builds and extracted directory archives do
not install system dependencies; on Arch/CachyOS install `gst-plugins-good` yourself.

Screen sharing additionally requires the Base plugins and the PipeWire source plugin;
these are native package dependencies (`gstreamer1.0-pipewire` on Debian/Ubuntu,
`pipewire-gstreamer` on Fedora, `gstreamer-plugin-pipewire` on openSUSE and
`gst-plugin-pipewire` on Arch). Use a ScreenCast-capable portal backend matching your
desktop; the GTK fallback alone does not provide screen capture. VA-API/NVENC and OpenGL
plugins plus compatible drivers enable hardware encoding; otherwise Serein uses bundled
OpenH264. Hardware plugin names/availability vary by distribution and repository.
Stream audio additionally links the system `libpulse` client library and uses individual
application monitors on PulseAudio or PipeWire-Pulse. Serein's playback is excluded;
no virtual device or output rerouting is required. Native package tools derive the
linked libpulse runtime dependency from the executable. Source builds require its
development package, installed by `install-build-deps.sh`.
Native screen capture and installation of the updated packages remain unverified.

## Native builds

Build on the target distribution; converting an Ubuntu binary to RPM or Arch does
not make its shared libraries compatible. The release workflow builds each format
inside its matching distribution container, as an unprivileged user. CI currently
targets x86_64 for every distribution and additionally ARM64 for Ubuntu 26.04,
on a native `ubuntu-24.04-arm` runner with an Ubuntu 26.04 container. Both builds
include voice. Download the Ubuntu asset ending in `_arm64.deb` for ARM64;
`_amd64.deb` is for x86_64. The AppImage is also built for ARM64 on an
`ubuntu-24.04-arm` runner; other Linux ARM architectures and ARM Flatpak are
not built by this workflow. Native ARM desktop behavior remains unverified.

```sh
cargo xtask package --format deb    # Debian/Ubuntu; also the default Linux format
cargo xtask package --format rpm    # Fedora or openSUSE
cargo xtask package --format arch   # Arch; makepkg must run without root
cargo xtask package --format dir    # dist/linux-root/usr, for the Flatpak SDK build
cargo xtask package --format appimage # requires packaging/appimage/install-tools.sh first
```

Arch packaging also accepts derivatives such as CachyOS and EndeavourOS when their
`/etc/os-release` lists `arch` in `ID_LIKE`. Packages depend on the owners of the
linked libraries (or `libz.so` for compatible zlib providers), not the exact
revisions installed on the builder. A derivative still needs libraries that
provide the ABI used by the binary; removing a version pin does not supply it.

`install-build-deps.sh` installs build dependencies as root on the explicitly
supported CI distributions. It is intended for fresh build containers. On openSUSE
Tumbleweed it refreshes repository metadata and runs `zypper dist-upgrade` with
explicit downgrade permission before installing dependencies, so the rolling
container and repository packages use consistent versions. This can downgrade
packages in the disposable builder when its image is ahead of the mirror. Normal
packaging runs without root and never installs or starts Serein. RPM uses
`rpmbuild` dependency generation; Arch derives native library package dependencies
from the host package database and uses `makepkg`. Both inspect package metadata,
payload contents/permissions and the native executable's library closure. Runtime
Vulkan/EGL, Wayland/X11, portal and credential-service requirements remain explicit.

Run the synthetic package checks on the corresponding build distribution:

```sh
python3 packaging/linux/test_package.py --format deb
python3 packaging/linux/test_package.py --format rpm
python3 packaging/linux/test_package.py --format arch
```

These package `/bin/true`, never Serein or a live account. Native application
builds and package inspection do not prove desktop login, graphics or physical audio.

## Debian / Ubuntu details

On a Debian/Ubuntu Linux build host, `cargo xtask package` produces the standard
`dist/serein_<version>-1_<architecture>.deb` including voice. Native `amd64` and `arm64`
ELF headers are accepted; a build does not prove desktop or audio support on that
architecture. These are unsigned host-distribution packages, not portable Linux
archives or a promise of compatibility with older distributions.

Install the native source-build dependencies in `docs/platform-support.md`, plus
`python3 dpkg-dev desktop-file-utils`. The packager uses Python's standard library,
`dpkg-shlibdeps`, `dpkg-deb`, `desktop-file-validate`, `readelf`, and `ldd`. It needs no root
privileges. It creates a fresh temporary staging tree on the native Linux
filesystem, normalizes file permissions and desktop-file line endings, and copies
only current license paths from the staged release output. Repository documentation
and source trees are not included. It excludes stale archives, nested voice outputs,
logs, and stale license files. Temporary files are removed when packaging finishes
or raises an error.

The archive installs `/usr/bin/serein`, a launcher in
`/usr/share/applications/cz.viceverse.serein.desktop`, and notices and licenses under
`/usr/share/doc/serein`. No maintainer
scripts, background updater, automatic launch or user-profile writes are added.
For a deliberate manual installation, use the local file:

```sh
sudo apt install --reinstall ./dist/serein_0.1.0-1_amd64.deb
```

These are user installation instructions; the build and smoke checks do not run
them. Remove the application with `sudo apt remove serein`; normal package
removal does not delete account data. Use in-app logout/cache controls as described
in the storage policy.

Dependencies are derived from the actual ELF using the host distribution's
installed shared-library symbols metadata. Missing libraries or dependency
metadata fail packaging. Explicit dependencies additionally cover GTK/WebKitGTK, which
Serein loads only when a login or verification window opens, dynamically loaded Vulkan/EGL, X11/Wayland libraries and the D-Bus/desktop-portal services that
ELF inspection cannot discover. A working graphical session, graphics driver,
portal backend are still necessary for the corresponding features. Keyrings and
desktop-specific portal backends are only suggested, so installing the package
never pulls in a desktop environment; the desktop already provides them. Without
any Secret Service provider, saved logins fall back to a private file. The GStreamer
good plugin set is required; base and libav remain recommended for inline attachment
video loaded at run time through `decodebin`; without the needed codecs the player
reports an unsupported format. Voice library requirements come from the built executable,
and packaging fails if that links GTK/WebKitGTK again. The
resulting version constraints target the build distribution; inspect `Depends`
with `dpkg-deb --field <package.deb> Depends` before distributing elsewhere.

Every package is inspected before being copied to `dist`: metadata, allowed file
paths, root ownership, executable/data permissions, exact contents, absence of
maintainer scripts, valid desktop syntax and the host ELF library closure must
pass. This does not launch the application, install the package, access credentials,
initialize audio, or prove Wayland/X11, authentication, accessibility or live calls.
Run the small additional regression check without building the application:

```sh
PYTHONDONTWRITEBYTECODE=1 python3 packaging/linux/test_package.py
```

It deliberately supplies synthetic documentation and source trees, verifies they are
omitted, then checks mismatched payload and invalid ELF detection. The fixture is not
a Serein build.

Tool contracts: [dpkg-shlibdeps](https://manpages.debian.org/trixie/dpkg-dev/dpkg-shlibdeps.1.en.html)
and [dpkg-deb](https://manpages.debian.org/trixie/dpkg/dpkg-deb.1.en.html).

## Gentoo (overlay source or binary)

Gentoo users can install Serein from the [vitaly-zdanevich-overlay](https://github.com/vitaly-zdanevich/gentoo-overlay) overlay. It provides a source ebuild ([net-im/serein](https://github.com/vitaly-zdanevich/gentoo-overlay/tree/main/net-im/serein)) and a prebuilt amd64 ebuild ([net-im/serein-bin](https://github.com/vitaly-zdanevich/gentoo-overlay/tree/main/net-im/serein-bin)).

```sh
sudo emerge --ask app-eselect/eselect-repository
sudo eselect repository add vitaly-zdanevich-overlay git https://github.com/vitaly-zdanevich/gentoo-overlay.git
sudo emaint sync -r vitaly-zdanevich-overlay
sudo mkdir -p /etc/portage/package.accept_keywords
echo 'net-im/serein ~amd64' | sudo tee /etc/portage/package.accept_keywords/serein
sudo emerge --ask net-im/serein
```

If `/etc/portage/package.accept_keywords` already exists as a regular file, skip the `mkdir` and `tee .../package.accept_keywords/serein` lines above and append the keyword to that file instead. The first (sudo) read adds a trailing newline only if the file lacks one, so the keyword does not land on a trailing comment line; if the read fails, the block stops instead of appending blindly:

```sh
(
  if ! last=$(sudo tail -c 1 /etc/portage/package.accept_keywords); then echo "Cannot read /etc/portage/package.accept_keywords; fix its permissions and retry." >&2; exit 1; fi
  if [ -n "$last" ]; then echo | sudo tee -a /etc/portage/package.accept_keywords; fi
  echo 'net-im/serein ~amd64' | sudo tee -a /etc/portage/package.accept_keywords
  sudo emerge --ask net-im/serein
)
```

Use `net-im/serein-bin` in the keyword file and emerge command to install the prebuilt binary instead. The source ebuild requires Rust 1.100 or newer. The binary ebuild targets amd64 systems with glibc 2.43 or newer. The two ebuilds install the same files, so choose one.
