use super::Staged;
use std::{
	collections::HashSet,
	fs,
	io::{Read, Seek, SeekFrom, Write},
	path::{Component, Path, PathBuf},
	process::{Child, Command, Stdio},
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
};
const MAX_FILES: usize = 8192;
const MAX_UNPACKED: u64 = 1024 * 1024 * 1024;
#[cfg(any(windows, test))]
const MAX_HELPER_LOG: usize = 16 * 1024;
#[cfg(any(windows, test))]
const MAX_HELPER_LOG_TAIL: u64 = 1024;
#[cfg(windows)]
const HELPER_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
#[cfg(not(windows))]
const HELPER_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const WINDOWS_FILES: &[&str] = &[
	"serein.exe",
	"README.md",
	"LICENSE-MIT",
	"LICENSE-APACHE",
	"THIRD_PARTY_NOTICES.md",
	"docs",
	"licenses",
	"source",
	"install-notifications.ps1",
	"setup.ps1",
];

pub(super) fn flatpak_session() -> bool {
	static FLATPAK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*FLATPAK.get_or_init(|| {
		cfg!(target_os = "linux")
			&& (Path::new("/.flatpak-info").is_file() || std::env::var_os("FLATPAK_ID").is_some())
	})
}

pub(super) fn appimage_session() -> bool {
	static APPIMAGE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*APPIMAGE.get_or_init(|| {
		cfg!(all(
			target_os = "linux",
			any(target_arch = "x86_64", target_arch = "aarch64")
		)) && std::env::var_os("APPIMAGE").is_some_and(|p| Path::new(&p).is_absolute())
			&& std::env::var_os("APPDIR").is_some_and(|p| Path::new(&p).is_absolute())
	})
}

/// Nix store paths are read-only and versioned by the user's Nix configuration.
pub(super) fn nix_session() -> bool {
	static NIX: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
	*NIX.get_or_init(|| {
		cfg!(unix)
			&& std::env::current_exe()
				.and_then(fs::canonicalize)
				.is_ok_and(|exe| exe.starts_with("/nix/store"))
	})
}

pub(super) fn linux_package_manager_update_command() -> Option<&'static str> {
	if !cfg!(target_os = "linux") || flatpak_session() || appimage_session() || nix_session() {
		return None;
	}
	if let Ok(content) = fs::read_to_string("/etc/os-release") {
		let mut id = String::new();
		let mut id_like = String::new();
		for line in content.lines() {
			if let Some(val) = line.strip_prefix("ID=") {
				id = val.trim_matches('"').to_ascii_lowercase();
			} else if let Some(val) = line.strip_prefix("ID_LIKE=") {
				id_like = val.trim_matches('"').to_ascii_lowercase();
			}
		}
		if id == "fedora"
			|| id == "rhel"
			|| id == "centos"
			|| id_like.contains("fedora")
			|| id_like.contains("rhel")
		{
			return Some("sudo dnf upgrade serein");
		}
		if id == "ubuntu"
			|| id == "debian"
			|| id == "pop"
			|| id == "linuxmint"
			|| id_like.contains("debian")
			|| id_like.contains("ubuntu")
		{
			return Some("sudo apt update && sudo apt install --only-upgrade serein");
		}
		if id == "arch" || id == "manjaro" || id == "endeavouros" || id_like.contains("arch") {
			return Some("sudo pacman -Syu serein");
		}
		if id.contains("suse") || id_like.contains("suse") {
			return Some("sudo zypper update serein");
		}
	}
	if Path::new("/usr/bin/dnf").is_file() {
		Some("sudo dnf upgrade serein")
	} else if Path::new("/usr/bin/apt").is_file() {
		Some("sudo apt update && sudo apt install --only-upgrade serein")
	} else if Path::new("/usr/bin/pacman").is_file() {
		Some("sudo pacman -Syu serein")
	} else if Path::new("/usr/bin/zypper").is_file() {
		Some("sudo zypper update serein")
	} else {
		None
	}
}

fn appimage_header(header: &[u8]) -> bool {
	// ELF e_machine for the running architecture: 62 = x86-64, 183 = AArch64.
	let machine: [u8; 2] = if cfg!(target_arch = "aarch64") {
		[183, 0]
	} else {
		[62, 0]
	};
	header.len() >= 20
		&& header[..7] == *b"\x7fELF\x02\x01\x01"
		&& header[8..11] == *b"AI\x02"
		&& matches!(u16::from_le_bytes([header[16], header[17]]), 2 | 3)
		&& header[18..20] == machine
}

fn verify_appimage(path: &Path) -> Result<(), String> {
	let mut header = [0; 20];
	let mut file = fs::File::open(path).map_err(|_| "Cannot read the AppImage.")?;
	let metadata = file
		.metadata()
		.map_err(|_| "Cannot inspect the AppImage.")?;
	if !metadata.is_file()
		|| metadata.len() > super::MAX_DOWNLOAD
		|| file.read_exact(&mut header).is_err()
		|| !appimage_header(&header)
	{
		return Err("The update is not a supported Type 2 AppImage.".into());
	}
	Ok(())
}

/// Locates the installed macOS bundle for `exe` (`<bundle>.app/Contents/MacOS/serein`).
///
/// A newly downloaded, quarantined app that was never moved by Finder is run by
/// macOS from a read-only translocated copy, even when the user already dragged
/// a bundle into Applications (Terminal moves do not count, and moving the
/// bundle while this process runs does not move the running copy). Replacing
/// the translocated copy would fail, so the original bundle is recovered
/// through the Security framework instead. A launch straight from a mounted
/// disk image has no writable original to recover.
#[cfg(target_os = "macos")]
fn install_macos(exe: PathBuf) -> Result<PathBuf, String> {
	fn bundle_of(exe: &Path) -> Option<PathBuf> {
		let app = exe.parent()?.parent()?.parent()?;
		if exe.file_name().is_none_or(|name| name != "serein")
			|| exe
				.parent()
				.and_then(Path::file_name)
				.is_none_or(|name| name != "MacOS")
			|| app.extension().is_none_or(|extension| extension != "app")
		{
			return None;
		}
		Some(app.to_owned())
	}
	let running = bundle_of(&exe).ok_or(
		"Run the installed Serein.app to install updates; source builds cannot replace themselves.",
	)?;
	if platform::translocation::on_disk_image(&running) {
		return Err(
			"Move Serein to Applications or another writable folder before updating.".into(),
		);
	}
	if running
		.components()
		.any(|c| c.as_os_str() == "AppTranslocation")
	{
		return match exe
			.file_name()
			.and_then(|name| platform::translocation::original_bundle(&running, name))
		{
			Some(original) => Ok(original),
			None => Err(ui::i18n::translate(
				"updates-update-settings-macos-is-running-a-temporary-copy-of-serein-not-the-copy-in-your-applications-folder-quit-serein-then-in-finder-drag-the-original-serein-app-in-downloads-or-wherever-the-download-was-unpacked-into-applications-replacing-the-copy-there-if-asked-and-open-serein-from-applications-moving-the-app-while-serein-is-running-or-with-terminal-commands",
			)),
		};
	}
	Ok(running)
}

fn installation() -> Result<PathBuf, String> {
	let exe = std::env::current_exe()
		.and_then(fs::canonicalize)
		.map_err(|_| "Cannot locate the installed application.".to_owned())?;
	if nix_session() {
		return Err("Nix installations are updated through Nix.".into());
	}
	if cfg!(target_os = "linux") {
		if !appimage_session() {
			if flatpak_session() {
				return Err(
					"Flatpak updates are managed through its repository or `flatpak update`."
						.into(),
				);
			}
			return Err(
				"Use your package manager to update Serein, or run a release AppImage.".into(),
			);
		}
		let appdir = PathBuf::from(std::env::var_os("APPDIR").ok_or("Missing AppImage mount.")?);
		if fs::canonicalize(appdir.join("usr/bin/serein"))
			.ok()
			.as_ref()
			!= Some(&exe)
		{
			return Err("Run Serein from its AppImage to install updates.".into());
		}
		let image = PathBuf::from(std::env::var_os("APPIMAGE").ok_or("Missing AppImage path.")?);
		let image = fs::canonicalize(image).map_err(|_| "Cannot locate the installed AppImage.")?;
		verify_appimage(&image)?;
		return Ok(image);
	}
	// canonicalize returns extended Windows paths; PowerShell 5.1 expects ordinary drive/UNC paths.
	#[cfg(windows)]
	let exe = {
		let path = exe
			.to_str()
			.ok_or("The installation path cannot be represented by the update helper.")?;
		if let Some(path) = path.strip_prefix(r"\\?\UNC\") {
			PathBuf::from(format!(r"\\{path}"))
		} else if let Some(path) = path.strip_prefix(r"\\?\") {
			PathBuf::from(path)
		} else {
			exe
		}
	};
	#[cfg(target_os = "macos")]
	{
		install_macos(exe)
	}
	#[cfg(windows)]
	{
		let root = exe
			.parent()
			.ok_or("Cannot locate the installed application folder.")?;
		if exe.file_name().is_none_or(|name| name != "serein.exe")
			|| !root.join("THIRD_PARTY_NOTICES.md").is_file()
			|| !root.join("licenses").is_dir()
		{
			return Err("Run Serein from an extracted release package to install updates; source builds cannot replace themselves.".into());
		}
		Ok(root.to_owned())
	}
	#[cfg(not(any(target_os = "macos", windows)))]
	{
		Err("Use your package manager to update Serein on Linux.".into())
	}
}

pub(super) fn create_stage() -> Result<Staged, String> {
	let installation = installation()?;
	let parent = if cfg!(any(target_os = "macos", target_os = "linux")) {
		installation
			.parent()
			.ok_or("Cannot locate the application folder.")?
	} else {
		installation.as_path()
	};
	let lock_path = parent.join(".serein-update.lock");
	if fs::symlink_metadata(&lock_path).is_ok_and(|metadata| !metadata.is_file()) {
		return Err("Unexpected update lock file.".into());
	}
	let lock = fs::OpenOptions::new()
		.read(true)
		.write(true)
		.create(true)
		.truncate(false)
		.open(&lock_path)
		.map_err(|_| "The installation folder is not writable.".to_owned())?;
	lock.try_lock()
		.map_err(|_| "Another Serein instance is preparing update storage.".to_owned())?;
	// One bounded staging directory per installation; discard leftovers only after their owner exits.
	let mut count = 0;
	for entry in
		fs::read_dir(parent).map_err(|_| "Cannot read the installation folder.".to_owned())?
	{
		count += 1;
		if count > 16_384 {
			return Err("The installation folder contains too many entries. Move Serein into its own folder.".into());
		}
		let entry = entry.map_err(|_| "Cannot inspect update storage.".to_owned())?;
		let name = entry.file_name();
		let name = name.to_string_lossy();
		let Some(pid) = name
			.strip_prefix(".serein-update-")
			.and_then(|pid| pid.parse::<u32>().ok())
			.filter(|pid| *pid > 0)
		else {
			continue;
		};
		if !entry
			.file_type()
			.map_err(|_| "Cannot inspect update storage.".to_owned())?
			.is_dir()
		{
			return Err("An unexpected file is occupying update storage.".into());
		}
		let helper_alive = fs::read_to_string(entry.path().join("helper-ready"))
			.ok()
			.filter(|s| s.len() <= 16)
			.and_then(|s| s.trim().parse::<u32>().ok())
			.is_some_and(process_alive);
		if helper_alive || (pid != std::process::id() && process_alive(pid)) {
			return Err(
				"Another Serein instance is preparing an update. Close it and try again.".into(),
			);
		}
		if fs::read(entry.path().join("owner")).ok().as_deref() != Some(b"serein-updater-v1") {
			return Err(
				"An unrecognized directory occupies update storage; move it before trying again."
					.into(),
			);
		}
		let installed = entry.path().join("installed").is_file();
		if !installed
			&& (entry.path().join("previous.app").exists()
				|| entry.path().join("previous").exists()
				|| entry.path().join("failed.app").exists()
				|| entry.path().join("previous.AppImage").exists())
		{
			return Err(format!(
				"An interrupted update needs recovery before continuing. Its backup is in {}.",
				entry.path().display()
			));
		}
		cleanup(&entry.path());
		if entry.path().exists() {
			return Err(
				"Cannot remove an unfinished update. Check installation folder permissions.".into(),
			);
		}
	}
	let directory = parent.join(format!(".serein-update-{}", std::process::id()));
	let builder = fs::DirBuilder::new();
	#[cfg(unix)]
	let mut builder = builder;
	#[cfg(unix)]
	{
		use std::os::unix::fs::DirBuilderExt;
		builder.mode(0o700);
	}
	builder.create(&directory).map_err(|_| "The installation folder is not writable. Move Serein to a writable folder and try again.".to_owned())?;
	fs::write(directory.join("owner"), b"serein-updater-v1")
		.map_err(|_| "Cannot mark update storage ownership.".to_owned())?;
	Ok(Staged {
		directory,
		installation,
	})
}
fn process_alive(pid: u32) -> bool {
	#[cfg(unix)]
	{
		Command::new("/bin/kill")
			.args(["-0", &pid.to_string()])
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.status()
			.is_ok_and(|status| status.success())
	}
	#[cfg(windows)]
	{
		powershell()
			.args([
				"-NoProfile",
				"-NonInteractive",
				"-Command",
				&format!(
					"if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 0 }} else {{ exit 1 }}"
				),
			])
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.status()
			.is_ok_and(|status| status.success())
	}
	#[cfg(not(any(unix, windows)))]
	{
		let _ = pid;
		true
	}
}
pub(super) fn cleanup(directory: &Path) {
	let Ok(entries) = fs::read_dir(directory) else {
		return;
	};
	for entry in entries {
		let Ok(entry) = entry else { return };
		let name = entry.file_name();
		if matches!(name.to_str(), Some("owner" | "installed")) {
			continue;
		}
		let result = entry.file_type().and_then(|kind| {
			if kind.is_dir() {
				fs::remove_dir_all(entry.path())
			} else {
				fs::remove_file(entry.path())
			}
		});
		if result.is_err() {
			return;
		}
	}
	let has_leftovers = fs::read_dir(directory).map_or(true, |mut entries| {
		entries.any(|entry| {
			entry.is_err()
				|| entry.is_ok_and(|entry| {
					!matches!(entry.file_name().to_str(), Some("owner" | "installed"))
				})
		})
	});
	if has_leftovers {
		return;
	}
	match fs::remove_file(directory.join("installed")) {
		Ok(()) => {}
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
		Err(_) => return,
	}
	let owner = directory.join("owner");
	match fs::remove_file(&owner) {
		Ok(()) => {}
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
		Err(_) => return,
	}
	if fs::remove_dir(directory).is_err() {
		let _ = fs::write(owner, b"serein-updater-v1");
	}
}

fn safe_path(name: &str) -> Result<PathBuf, String> {
	if name.is_empty()
		|| name.len() > 1024
		|| name.contains('\\')
		|| name.chars().any(|c| c.is_control())
	{
		return Err("The update archive contains an invalid path.".into());
	}
	let path = Path::new(name);
	for part in path.components() {
		let Component::Normal(part) = part else {
			return Err("The update archive contains a path outside its package.".into());
		};
		let part = part
			.to_str()
			.ok_or("The update archive contains a non-Unicode path.")?;
		let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
		if part.ends_with([' ', '.'])
			|| part.chars().any(|c| ":<>\"|?*".contains(c))
			|| matches!(
				stem.as_str(),
				"CON"
					| "CONIN$"
					| "CONOUT$"
					| "PRN"
					| "AUX"
					| "NUL"
					| "COM¹"
					| "COM²"
					| "COM³"
					| "LPT¹"
					| "LPT²"
					| "LPT³"
					| "COM1"
					| "COM2"
					| "COM3"
					| "COM4"
					| "COM5"
					| "COM6"
					| "COM7"
					| "COM8"
					| "COM9"
					| "LPT1"
					| "LPT2"
					| "LPT3"
					| "LPT4"
					| "LPT5"
					| "LPT6"
					| "LPT7"
					| "LPT8"
					| "LPT9"
			) {
			return Err("The update archive contains an unsafe filename.".into());
		}
	}
	Ok(path.to_owned())
}

// Bound the ZIP directory before ZipArchive allocates its entry table. Release archives fit ZIP32.
fn preflight_zip(file: &mut (impl Read + Seek)) -> Result<u64, String> {
	let invalid = || "The update ZIP directory is invalid or exceeds its limits.".to_owned();
	let length = file.seek(SeekFrom::End(0)).map_err(|_| invalid())?;
	let tail_len = length.min(65_557) as usize;
	if tail_len < 22 {
		return Err(invalid());
	}
	file.seek(SeekFrom::End(-(tail_len as i64)))
		.map_err(|_| invalid())?;
	let mut tail = vec![0; tail_len];
	file.read_exact(&mut tail).map_err(|_| invalid())?;
	let offset = (0..=tail_len - 22)
		.rev()
		.find(|&offset| {
			tail[offset..].starts_with(b"PK\x05\x06")
				&& offset + 22 + u16::from_le_bytes([tail[offset + 20], tail[offset + 21]]) as usize
					== tail_len
		})
		.ok_or_else(invalid)?;
	let end = &tail[offset..];
	let u16_at = |i| u16::from_le_bytes([end[i], end[i + 1]]);
	let u32_at = |i| u32::from_le_bytes([end[i], end[i + 1], end[i + 2], end[i + 3]]);
	let count = u16_at(10) as usize;
	let size = u32_at(12) as u64;
	let start = u32_at(16) as u64;
	if u16_at(4) != 0
		|| u16_at(6) != 0
		|| u16_at(8) as usize != count
		|| count == 0
		|| count > MAX_FILES
		|| size > 4 * 1024 * 1024
		|| start + size != length - tail_len as u64 + offset as u64
	{
		return Err(invalid());
	}
	file.seek(SeekFrom::Start(start)).map_err(|_| invalid())?;
	let mut directory = vec![0; size as usize];
	file.read_exact(&mut directory).map_err(|_| invalid())?;
	if directory
		.windows(4)
		.chain(end[22..].windows(4))
		.any(|bytes| bytes == b"PK\x05\x06")
	{
		return Err(invalid());
	}
	let mut position = 0_usize;
	for _ in 0..count {
		let header = directory.get(position..position + 46).ok_or_else(invalid)?;
		if !header.starts_with(b"PK\x01\x02") {
			return Err(invalid());
		}
		let name = u16::from_le_bytes([header[28], header[29]]) as usize;
		let extra = u16::from_le_bytes([header[30], header[31]]) as usize;
		let comment = u16::from_le_bytes([header[32], header[33]]) as usize;
		if name > 1024
			|| header[34..36] != [0, 0]
			|| header[20..24] == [255; 4]
			|| header[24..28] == [255; 4]
			|| header[42..46] == [255; 4]
		{
			return Err(invalid());
		}
		let extras = directory
			.get(position + 46 + name..position + 46 + name + extra)
			.ok_or_else(invalid)?;
		let mut remaining = extras;
		while !remaining.is_empty() {
			if remaining.len() < 4 {
				return Err(invalid());
			}
			if remaining[..2] == [1, 0] {
				return Err(invalid());
			}
			let bytes = u16::from_le_bytes([remaining[2], remaining[3]]) as usize;
			remaining = remaining.get(4 + bytes..).ok_or_else(invalid)?;
		}
		position = position
			.checked_add(46 + name + extra + comment)
			.ok_or_else(invalid)?;
		if position > directory.len() {
			return Err(invalid());
		}
	}
	if position != directory.len() {
		return Err(invalid());
	}
	file.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
	Ok(start)
}

// ZipArchive retries older footer signatures on malformed metadata. Hide payload bytes while
// it discovers metadata so a forged footer inside compressed data cannot bypass preflight.
struct MetadataReader<R> {
	file: R,
	directory_start: u64,
	reading_metadata: Arc<AtomicBool>,
}
impl<R: Read + Seek> Read for MetadataReader<R> {
	fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
		if self.reading_metadata.load(Ordering::Relaxed) {
			let position = self.file.stream_position()?;
			if position < self.directory_start {
				let count = buffer.len().min((self.directory_start - position) as usize);
				buffer[..count].fill(0);
				self.file.seek(SeekFrom::Current(count as i64))?;
				return Ok(count);
			}
		}
		self.file.read(buffer)
	}
}
impl<R: Seek> Seek for MetadataReader<R> {
	fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
		self.file.seek(position)
	}
}

pub(super) fn unpack(
	directory: &Path,
	installed: &Path,
	cancel: &AtomicBool,
) -> Result<(), String> {
	if cfg!(target_os = "linux") {
		if cancel.load(Ordering::Relaxed) {
			return Err("Update cancelled.".into());
		}
		let download = directory.join("package.zip");
		verify_appimage(&download)?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			fs::set_permissions(&download, fs::Permissions::from_mode(0o755))
				.map_err(|_| "Cannot make the AppImage executable.")?;
		}
		fs::rename(download, directory.join("package.AppImage"))
			.map_err(|_| "Cannot stage the AppImage.")?;
		return Ok(());
	}
	let mut archive = fs::File::open(directory.join("package.zip"))
		.map_err(|_| "Cannot read the downloaded update.".to_owned())?;
	let directory_start = preflight_zip(&mut archive)?;
	let reading_metadata = Arc::new(AtomicBool::new(true));
	let guarded = MetadataReader {
		file: archive,
		directory_start,
		reading_metadata: Arc::clone(&reading_metadata),
	};
	let mut archive = zip::ZipArchive::with_config(
		zip::read::Config {
			archive_offset: zip::read::ArchiveOffset::Known(0),
		},
		guarded,
	)
	.map_err(|_| "The update is not a valid ZIP package.".to_owned())?;
	reading_metadata.store(false, Ordering::Relaxed);
	if archive.len() > MAX_FILES {
		return Err("The update archive contains too many files.".into());
	}
	let destination = directory.join("package");
	fs::create_dir(&destination).map_err(|_| "Cannot create update staging storage.".to_owned())?;
	let mut paths = HashSet::new();
	let mut total = 0_u64;
	for index in 0..archive.len() {
		if cancel.load(Ordering::Relaxed) {
			return Err("Update cancelled.".into());
		}
		let mut entry = archive
			.by_index(index)
			.map_err(|_| "Cannot read an update archive entry.".to_owned())?;
		let name = entry
			.name()
			.map_err(|_| "The update archive has an invalid filename.".to_owned())?;
		let path = safe_path(&name)?;
		if entry.encrypted()
			|| entry.is_symlink()
			|| entry
				.unix_mode()
				.is_some_and(|mode| !matches!(mode & 0o170000, 0 | 0o100000 | 0o040000))
		{
			return Err(
				"Encrypted files, links and special files are not allowed in updates.".into(),
			);
		}
		if !paths.insert(path.to_string_lossy().to_lowercase()) {
			return Err("The update archive contains duplicate filenames.".into());
		}
		total = total
			.checked_add(entry.size())
			.ok_or("Update size overflow.")?;
		if total > MAX_UNPACKED {
			return Err("The update archive exceeds its extracted size limit.".into());
		}
		// ditto resource-fork metadata is not executable bundle content.
		if path.starts_with("__MACOSX") {
			continue;
		}
		let top = path
			.components()
			.next()
			.and_then(|p| p.as_os_str().to_str())
			.ok_or("Invalid package path.")?;
		if cfg!(target_os = "macos") {
			if top != "Serein.app" && !WINDOWS_FILES.contains(&top) {
				return Err("The update contains unexpected package content.".into());
			}
		} else if !WINDOWS_FILES.contains(&top) {
			return Err("The update contains unexpected package content.".into());
		}
		let target = destination.join(&path);
		if entry.is_dir() {
			fs::create_dir_all(&target)
				.map_err(|_| "Cannot create update directories.".to_owned())?;
			continue;
		}
		if let Some(parent) = target.parent() {
			fs::create_dir_all(parent)
				.map_err(|_| "Cannot create update directories.".to_owned())?;
		}
		let expected = entry.size();
		let mode = entry.unix_mode();
		let mut file = fs::OpenOptions::new()
			.write(true)
			.create_new(true)
			.open(&target)
			.map_err(|_| "Cannot create an update file.".to_owned())?;
		let mut copied = 0_u64;
		let mut buffer = [0_u8; 64 * 1024];
		loop {
			if cancel.load(Ordering::Relaxed) {
				return Err("Update cancelled.".into());
			}
			let read = entry
				.read(&mut buffer)
				.map_err(|_| "The update archive is corrupt.".to_owned())?;
			if read == 0 {
				break;
			}
			copied = copied
				.checked_add(read as u64)
				.ok_or("Update size overflow.")?;
			if copied > expected {
				return Err("An update file exceeds its declared size.".into());
			}
			file.write_all(&buffer[..read])
				.map_err(|_| "Cannot extract the update. Check available disk space.".to_owned())?;
		}
		if copied != expected {
			return Err("An update file is incomplete.".into());
		}
		file.sync_all()
			.map_err(|_| "Cannot save the extracted update.".to_owned())?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			fs::set_permissions(
				&target,
				fs::Permissions::from_mode(if mode.is_some_and(|m| m & 0o111 != 0) {
					0o755
				} else {
					0o644
				}),
			)
			.map_err(|_| "Cannot set update file permissions.".to_owned())?;
		}
		#[cfg(not(unix))]
		{
			let _ = mode;
		}
	}
	if cfg!(target_os = "macos") {
		if !destination
			.join("Serein.app/Contents/MacOS/serein")
			.is_file()
		{
			return Err("The update does not contain Serein.app.".into());
		}
		verify_mac(&destination.join("Serein.app"), installed)?;
	} else if !destination.join("serein.exe").is_file()
		|| !destination.join("licenses").is_dir()
		|| !destination.join("THIRD_PARTY_NOTICES.md").is_file()
	{
		return Err("The update is missing its executable or bundled notices.".into());
	}
	fs::remove_file(directory.join("package.zip"))
		.map_err(|_| "Cannot clean the verified update archive.".to_owned())?;
	Ok(())
}
fn verify_mac(candidate: &Path, installed: &Path) -> Result<(), String> {
	if !cfg!(target_os = "macos") {
		return Ok(());
	}
	let status = Command::new("/usr/bin/codesign")
		.args(["--verify", "--deep", "--strict"])
		.arg(candidate)
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.status()
		.map_err(|_| "Cannot verify the update's code signature.".to_owned())?;
	if !status.success() {
		return Err("The update's macOS signature is invalid.".into());
	}
	fn identity(app: &Path) -> Result<(String, String), String> {
		let output = Command::new("/usr/bin/codesign")
			.args(["-d", "--verbose=4"])
			.arg(app)
			.output()
			.map_err(|_| "Cannot inspect the application signing identity.".to_owned())?;
		if !output.status.success() || output.stderr.len() > 64 * 1024 {
			return Err("Cannot inspect the application signing identity.".into());
		}
		let text = String::from_utf8_lossy(&output.stderr);
		let team = text
			.lines()
			.find_map(|line| line.strip_prefix("TeamIdentifier="))
			.filter(|team| team.len() == 10 && team.bytes().all(|b| b.is_ascii_alphanumeric()))
			.ok_or("In-app installation requires a Developer ID signed release of Serein.")?;
		let identifier = text
			.lines()
			.find_map(|line| line.strip_prefix("Identifier="))
			.ok_or("The update has no bundle signing identifier.")?;
		Ok((team.into(), identifier.into()))
	}
	let old = identity(installed)?;
	let new = identity(candidate)?;
	if old != new || new.1 != "cz.viceverse.serein" {
		return Err("The update was not signed by this Serein publisher.".into());
	}
	let status = Command::new("/usr/sbin/spctl")
		.args(["--assess", "--type", "execute"])
		.arg(candidate)
		.stdout(Stdio::null())
		.stderr(Stdio::null())
		.status()
		.map_err(|_| "Cannot assess the update with macOS Gatekeeper.".to_owned())?;
	if !status.success() {
		return Err("macOS Gatekeeper did not accept the update.".into());
	}
	Ok(())
}

/// A translocated launch updates the recovered original, which can be newer than the
/// running copy that the update was offered to. Returns the installed version and build,
/// which the helper compares again before it moves the bundle.
#[cfg(target_os = "macos")]
fn refuse_downgrade(installed: &Path, version: &str) -> Result<String, String> {
	let read = |key: &str| {
		Command::new("/usr/libexec/PlistBuddy")
			.arg("-c")
			.arg(format!("Print :{key}"))
			.arg(installed.join("Contents/Info.plist"))
			.stderr(Stdio::null())
			.output()
			.ok()
			.filter(|output| output.status.success())
			.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
	};
	let unknown = || ui::i18n::translate("updates-status-version-check");
	let short = read("CFBundleShortVersionString").ok_or_else(unknown)?;
	let build = read("CFBundleVersion").unwrap_or_default();
	let current = semver::Version::parse(&short).map_err(|_| unknown())?;
	let offered = semver::Version::parse(version).map_err(|_| unknown())?;
	// Release builds drop the nightly suffix from the short version and stamp
	// `CFBundleVersion` with the run number that the nightly suffix ends with.
	let offered_run = offered.pre.as_str().rsplit('.').next();
	let offered_run = offered_run.and_then(|run| run.parse::<u64>().ok());
	let installed_run = build
		.split('.')
		.next()
		.and_then(|run| run.parse::<u64>().ok());
	let older = match (offered.major, offered.minor, offered.patch).cmp(&(
		current.major,
		current.minor,
		current.patch,
	)) {
		std::cmp::Ordering::Less => true,
		std::cmp::Ordering::Greater => false,
		std::cmp::Ordering::Equal => installed_run
			.zip(offered_run)
			.is_some_and(|(installed, offered)| installed > offered),
	};
	if older {
		return Err(ui::i18n::translate("updates-status-newer-copy"));
	}
	Ok(format!("{short}|{build}"))
}

#[cfg(any(windows, test))]
struct HelperLog {
	state: std::sync::Mutex<(fs::File, Vec<u8>)>,
}
#[cfg(any(windows, test))]
impl HelperLog {
	fn create(path: &Path) -> Result<Arc<Self>, String> {
		let file = fs::OpenOptions::new()
			.write(true)
			.create(true)
			.truncate(true)
			.open(path)
			.map_err(|_| "Cannot prepare the update helper.".to_owned())?;
		Ok(Arc::new(Self {
			state: std::sync::Mutex::new((file, Vec::new())),
		}))
	}
	fn append(&self, bytes: &[u8]) {
		let Ok(mut state) = self.state.lock() else {
			return;
		};
		let (file, buffer) = &mut *state;
		buffer.extend_from_slice(bytes);
		if buffer.len() > MAX_HELPER_LOG {
			let excess = buffer.len() - MAX_HELPER_LOG;
			buffer.drain(..excess);
		}
		if file.seek(SeekFrom::Start(0)).is_ok() && file.write_all(buffer).is_ok() {
			let _ = file.set_len(buffer.len() as u64);
		} else {
			// A failed rewrite may have committed a prefix; resync the length to the bounded buffer.
			let _ = file.set_len(buffer.len() as u64);
		}
	}
}
#[cfg(windows)]
fn spawn_helper_log_reader<R: Read + Send + 'static>(
	mut reader: R,
	log: Arc<HelperLog>,
) -> std::thread::JoinHandle<()> {
	std::thread::spawn(move || {
		let mut buffer = [0_u8; 4096];
		loop {
			match reader.read(&mut buffer) {
				Ok(0) | Err(_) => break,
				Ok(read) => log.append(&buffer[..read]),
			}
		}
	})
}
#[cfg(any(windows, test))]
fn helper_log_tail(path: &Path) -> String {
	let Ok(mut file) = fs::File::open(path) else {
		return String::new();
	};
	let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
	if length > MAX_HELPER_LOG_TAIL
		&& file
			.seek(SeekFrom::Start(length - MAX_HELPER_LOG_TAIL))
			.is_err()
	{
		return String::new();
	}
	let mut bytes = Vec::new();
	if file
		.take(MAX_HELPER_LOG_TAIL)
		.read_to_end(&mut bytes)
		.is_err()
	{
		return String::new();
	}
	let text = String::from_utf8_lossy(&bytes);
	text.split_whitespace().collect::<Vec<_>>().join(" ")
}
#[cfg(any(windows, test))]
fn helper_failure_message(code: Option<i32>, timeout_secs: Option<u64>, output: &str) -> String {
	let mut message = match (code, timeout_secs) {
		(Some(code), _) => {
			let code = code.to_string();
			ui::i18n::translate_args("updates-helper-exited-with-code", &[("code", &code)])
		}
		(None, Some(seconds)) => {
			let seconds = seconds.to_string();
			ui::i18n::translate_args(
				"updates-helper-did-not-start-within-seconds",
				&[("seconds", &seconds)],
			)
		}
		(None, None) => ui::i18n::translate("updates-helper-exited"),
	};
	if !output.is_empty() {
		message.push(' ');
		message.push_str(&ui::i18n::translate_args(
			"updates-helper-output",
			&[("output", output)],
		));
	}
	message
}

pub(super) struct Prepared {
	pub(super) marker: PathBuf,
	child: Child,
	#[cfg(windows)]
	log_threads: Vec<std::thread::JoinHandle<()>>,
}
impl Prepared {
	pub(super) fn stop(mut self) {
		let _ = self.child.kill();
		let _ = self.child.wait();
		#[cfg(windows)]
		for thread in self.log_threads.drain(..) {
			let _ = thread.join();
		}
	}
}
pub(super) fn prepare_restart(
	directory: &Path,
	installation: &Path,
	version: Option<&str>,
	cancel: &AtomicBool,
) -> Result<Prepared, String> {
	let mut nonce = [0_u8; 8];
	getrandom::fill(&mut nonce)
		.map_err(|_| "Cannot create a unique restart handoff.".to_owned())?;
	let marker = directory.join(format!("commit-{:016x}", u64::from_ne_bytes(nonce)));
	let ready = directory.join("helper-ready");
	match fs::remove_file(&ready) {
		Ok(()) => {}
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
		Err(_) => return Err("Cannot reset the update handoff.".into()),
	}
	#[cfg(target_os = "macos")]
	let mut child = {
		verify_mac(&directory.join("package/Serein.app"), installation)?;
		let version =
			version.ok_or_else(|| ui::i18n::translate("updates-status-version-check"))?;
		let identity = refuse_downgrade(installation, version)?;
		let script = directory.join("install.sh");
		fs::write(&script, MAC_HELPER)
			.map_err(|_| "Cannot prepare the update helper.".to_owned())?;
		Command::new("/bin/sh")
			.arg(&script)
			.arg(directory)
			.arg(installation)
			.arg(std::process::id().to_string())
			.arg(&marker)
			.arg(identity)
			.current_dir("/")
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn()
			.map_err(|_| "Cannot start the update helper.".to_owned())?
	};
	#[cfg(target_os = "linux")]
	let mut child = {
		let _ = version;
		if self::installation()?.as_path() != installation {
			return Err("The installed AppImage moved; restart before updating.".into());
		}
		verify_appimage(&directory.join("package.AppImage"))?;
		let script = directory.join("install.sh");
		fs::write(&script, LINUX_HELPER).map_err(|_| "Cannot prepare the update helper.")?;
		Command::new("/bin/sh")
			.env_remove("LD_LIBRARY_PATH")
			.env_remove("LD_PRELOAD")
			.arg(&script)
			.arg(directory)
			.arg(installation)
			.arg(std::process::id().to_string())
			.arg(&marker)
			.current_dir("/")
			.stdin(Stdio::null())
			.stdout(Stdio::null())
			.stderr(Stdio::null())
			.spawn()
			.map_err(|_| "Cannot start the update helper.")?
	};
	#[cfg(windows)]
	let mut log_threads: Vec<std::thread::JoinHandle<()>> = Vec::new();
	#[cfg(windows)]
	let mut child = {
		let script = directory.join("install.ps1");
		fs::write(&script, WINDOWS_HELPER)
			.map_err(|_| "Cannot prepare the update helper.".to_owned())?;
		let plan = serde_json::json!({
			"installation": installation,
			"parent": std::process::id(),
			"files": WINDOWS_FILES,
			"marker": marker,
			"version": version,
		});
		fs::write(
			directory.join("plan.json"),
			serde_json::to_vec(&plan).map_err(|_| "Cannot encode the update plan.".to_owned())?,
		)
		.map_err(|_| "Cannot save the update plan.".to_owned())?;
		let log = HelperLog::create(&directory.join("helper.log"))?;
		let mut command = powershell();
		command
			.args([
				"-NoProfile",
				"-NonInteractive",
				"-ExecutionPolicy",
				"Bypass",
				"-File",
			])
			.arg(&script)
			.current_dir(std::env::temp_dir())
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped());
		let mut child = command
			.spawn()
			.map_err(|_| "Cannot start the update helper.".to_owned())?;
		if let Some(stdout) = child.stdout.take() {
			log_threads.push(spawn_helper_log_reader(stdout, Arc::clone(&log)));
		}
		if let Some(stderr) = child.stderr.take() {
			log_threads.push(spawn_helper_log_reader(stderr, Arc::clone(&log)));
		}
		child
	};
	#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
	{
		let _ = (installation, marker, version);
		Err("In-app installation is unsupported on this platform.".into())
	}
	#[cfg(any(target_os = "macos", target_os = "linux", windows))]
	{
		let deadline = std::time::Instant::now() + HELPER_READY_TIMEOUT;
		let mut exited = None;
		let mut cancelled = false;
		loop {
			if cancel.load(Ordering::Relaxed) {
				cancelled = true;
				break;
			}
			if let Ok(Some(status)) = child.try_wait() {
				exited = Some(status);
				break;
			}
			if ready.is_file() {
				return Ok(Prepared {
					marker,
					child,
					#[cfg(windows)]
					log_threads,
				});
			}
			if std::time::Instant::now() >= deadline {
				break;
			}
			std::thread::sleep(std::time::Duration::from_millis(10));
		}
		if exited.is_none() {
			let _ = child.kill();
		}
		let _ = child.wait();
		#[cfg(windows)]
		for thread in log_threads {
			let _ = thread.join();
		}
		if cancelled {
			return Err("Update cancelled.".into());
		}
		#[cfg(windows)]
		{
			let log_tail = helper_log_tail(&directory.join("helper.log"));
			let (code, timeout_secs) = match exited {
				Some(status) => (status.code(), None),
				None => (None, Some(HELPER_READY_TIMEOUT.as_secs())),
			};
			Err(helper_failure_message(code, timeout_secs, &log_tail))
		}
		#[cfg(not(windows))]
		{
			Err("The update helper did not start. Serein will remain open.".into())
		}
	}
}

#[cfg(windows)]
fn powershell() -> Command {
	use std::os::windows::process::CommandExt;
	let root = std::env::var_os("SystemRoot")
		.map(PathBuf::from)
		.unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
	let mut command = Command::new(root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
	command.creation_flags(0x0800_0000);
	command
}

#[cfg(target_os = "macos")]
const MAC_HELPER: &str = r#"#!/bin/sh
set -eu
stage=$1
installed=$2
parent=$3
commit=$4
expected=$5
printf '%s\n' "$$" > "$stage/helper-ready"
count=0
while [ ! -f "$commit" ]; do
  if ! /bin/kill -0 "$parent" 2>/dev/null; then
    [ -f "$commit" ] && break
    exit 0
  fi
  /bin/sleep 1
done
count=0
while /bin/kill -0 "$parent" 2>/dev/null; do
  count=$((count + 1)); [ "$count" -lt 120 ] || exit 0
  /bin/sleep 1
done
backup="$stage/previous.app"
if ! /bin/mv "$installed" "$backup"; then
  /usr/bin/open "$installed" || true
  exit 1
fi
# A bundle copied into place since the check is put back. Reading it after the move
# means it cannot change between the comparison and the replacement.
read_key() {
  /usr/libexec/PlistBuddy -c "Print :$1" "$backup/Contents/Info.plist" 2>/dev/null
}
short=$(read_key CFBundleShortVersionString) || short=
build=$(read_key CFBundleVersion) || build=
if [ "$short|$build" != "$expected" ]; then
  /bin/mv "$backup" "$installed"
  /usr/bin/open "$installed" || true
  exit 1
fi
if ! /bin/mv "$stage/package/Serein.app" "$installed"; then
  /bin/mv "$backup" "$installed"
  /usr/bin/open "$installed" || true
  exit 1
fi
if ! /usr/bin/open "$installed"; then
  /bin/mv "$installed" "$stage/failed.app"
  /bin/mv "$backup" "$installed"
  /usr/bin/open "$installed" || true
  exit 1
fi
/bin/rm -rf "$stage"
"#;

#[cfg(target_os = "linux")]
const LINUX_HELPER: &str = include_str!("updater_linux.sh");

#[cfg(windows)]
const WINDOWS_HELPER: &str = r#"[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$ErrorActionPreference = 'Stop'
$stage = $PSScriptRoot
$plan = Get-Content -LiteralPath (Join-Path $stage 'plan.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$installation = [string]$plan.installation
[IO.File]::WriteAllText((Join-Path $stage 'helper-ready'), [string]$PID)
while (!(Test-Path -LiteralPath $plan.marker)) {
  if (!(Get-Process -Id $plan.parent -ErrorAction SilentlyContinue)) {
    if (Test-Path -LiteralPath $plan.marker) { break }
    exit
  }
  Start-Sleep -Milliseconds 250
}
$process = Get-Process -Id $plan.parent -ErrorAction SilentlyContinue
if ($process -and !$process.WaitForExit(120000)) { exit }
$backup = Join-Path $stage 'previous'
[IO.Directory]::CreateDirectory($backup) | Out-Null
$moved = [Collections.Generic.List[string]]::new()
$replaced = [Collections.Generic.List[string]]::new()
try {
  foreach ($name in $plan.files) {
    $source = Join-Path (Join-Path $stage 'package') $name
    if (!(Test-Path -LiteralPath $source)) { continue }
    $target = Join-Path $installation $name
    if (Test-Path -LiteralPath $target) {
      Move-Item -LiteralPath $target -Destination (Join-Path $backup $name)
      $moved.Add($name)
    }
    Move-Item -LiteralPath $source -Destination $target
    $replaced.Add($name)
  }
  $uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Serein'
  if ($plan.version -and (Test-Path -LiteralPath $uninstallKey)) {
    Set-ItemProperty -LiteralPath $uninstallKey -Name 'DisplayVersion' -Value ([string]$plan.version) -ErrorAction SilentlyContinue
  }
  Start-Process -FilePath (Join-Path $installation 'serein.exe') -WorkingDirectory $installation
} catch {
  foreach ($name in $replaced) {
    $target = Join-Path $installation $name
    if (Test-Path -LiteralPath $target) { Move-Item -LiteralPath $target -Destination (Join-Path (Join-Path $stage 'package') $name) -ErrorAction SilentlyContinue }
  }
  foreach ($name in $moved) {
    Move-Item -LiteralPath (Join-Path $backup $name) -Destination (Join-Path $installation $name) -ErrorAction SilentlyContinue
  }
  Start-Process -FilePath (Join-Path $installation 'serein.exe') -WorkingDirectory $installation -ErrorAction SilentlyContinue
  exit 1
}
try {
  [IO.File]::WriteAllText((Join-Path $stage 'installed'), '')
} catch {
}
Get-ChildItem -LiteralPath $stage -Force |
  Where-Object { $_.Name -notin @('owner', 'installed') } |
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
$remaining = @(Get-ChildItem -LiteralPath $stage -Force |
  Where-Object { $_.Name -notin @('owner', 'installed') })
if ($remaining.Count -eq 0) {
  Remove-Item -LiteralPath (Join-Path $stage 'installed') -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath (Join-Path $stage 'installed')) { exit 0 }
  Remove-Item -LiteralPath (Join-Path $stage 'owner') -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath (Join-Path $stage 'owner')) { exit 0 }
  Remove-Item -LiteralPath $stage -Force -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $stage) {
    [IO.File]::WriteAllText((Join-Path $stage 'owner'), 'serein-updater-v1')
  }
}
"#;

#[cfg(any(test, feature = "demo"))]
pub(super) fn debug_check() -> Result<(), String> {
	let mut header = [0; 20];
	header[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
	header[8..11].copy_from_slice(b"AI\x02");
	header[16] = 2;
	header[18] = if cfg!(target_arch = "aarch64") {
		183
	} else {
		62
	};
	if !appimage_header(&header) || appimage_header(&header[..19]) {
		return Err("AppImage header validation failed.".into());
	}
	header[18] = if cfg!(target_arch = "aarch64") {
		62
	} else {
		183
	};
	if appimage_header(&header) {
		return Err("Wrong AppImage architecture accepted.".into());
	}

	for path in [
		"../escape",
		"/absolute",
		"C:/absolute",
		"a/../../b",
		"a\\b",
		"a/CON.txt",
		"a/file:stream",
		"a/file. ",
	] {
		if safe_path(path).is_ok() {
			return Err(format!("Archive path validation accepted {path}"));
		}
	}
	if safe_path("Serein.app/Contents/MacOS/serein").is_err() {
		return Err("Valid archive path rejected.".into());
	}
	let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
	writer
		.start_file(
			"Serein.app/Contents/MacOS/serein",
			zip::write::SimpleFileOptions::default(),
		)
		.map_err(|_| "Cannot create synthetic ZIP.")?;
	writer
		.write_all(b"synthetic")
		.map_err(|_| "Cannot create synthetic ZIP.")?;
	let mut archive = writer
		.finish()
		.map_err(|_| "Cannot finish synthetic ZIP.")?;
	let directory_start = preflight_zip(&mut archive)?;
	let reading_metadata = Arc::new(AtomicBool::new(true));
	let mut parsed = zip::ZipArchive::with_config(
		zip::read::Config {
			archive_offset: zip::read::ArchiveOffset::Known(0),
		},
		MetadataReader {
			file: archive.clone(),
			directory_start,
			reading_metadata: Arc::clone(&reading_metadata),
		},
	)
	.map_err(|_| "Guarded ZIP metadata failed.")?;
	reading_metadata.store(false, Ordering::Relaxed);
	let mut decoded = Vec::new();
	parsed
		.by_index(0)
		.map_err(|_| "Synthetic ZIP entry missing.")?
		.take(32)
		.read_to_end(&mut decoded)
		.map_err(|_| "Synthetic ZIP decoding failed.")?;
	if decoded != b"synthetic" {
		return Err("Guarded ZIP payload decoding failed.".into());
	}
	let mut bytes = archive.into_inner();
	let length = bytes.len();
	bytes[length - 12] = 0xff;
	bytes[length - 11] = 0xff;
	if preflight_zip(&mut std::io::Cursor::new(bytes)).is_ok() {
		return Err("Oversized ZIP directory accepted.".into());
	}

	#[cfg(windows)]
	{
		use std::os::windows::fs::OpenOptionsExt;

		let mut nonce = [0_u8; 8];
		getrandom::fill(&mut nonce).map_err(|_| "Cannot create cleanup check storage.")?;
		let directory = std::env::temp_dir().join(format!(
			"serein-update-cleanup-check-{:016x}",
			u64::from_ne_bytes(nonce)
		));
		fs::create_dir(&directory).map_err(|_| "Cannot create cleanup check storage.")?;
		fs::write(directory.join("owner"), b"serein-updater-v1")
			.map_err(|_| "Cannot create cleanup ownership marker.")?;
		let locked = fs::OpenOptions::new()
			.write(true)
			.create_new(true)
			.share_mode(0)
			.open(directory.join("locked"))
			.map_err(|_| "Cannot create locked cleanup fixture.")?;
		let installed = fs::OpenOptions::new()
			.write(true)
			.create_new(true)
			.share_mode(0)
			.open(directory.join("installed"))
			.map_err(|_| "Cannot create locked installed marker.")?;
		cleanup(&directory);
		if !directory.join("owner").is_file() || !directory.join("locked").is_file() {
			return Err("Partial cleanup discarded its ownership marker.".into());
		}
		drop(locked);
		cleanup(&directory);
		if !directory.join("owner").is_file() || !directory.join("installed").is_file() {
			return Err("Locked installed marker discarded stage ownership.".into());
		}
		drop(installed);
		cleanup(&directory);
		if directory.exists() {
			return Err("Unlocked update storage was not cleaned.".into());
		}
	}
	Ok(())
}

#[cfg(test)]
mod tests {
	#[test]
	fn guarded_zip_reader_and_archive_limits() {
		super::debug_check().unwrap();
	}

	// The release workflow strips the nightly suffix from `CFBundleShortVersionString`
	// and stamps `CFBundleVersion` as `<run number>.<attempt>`.
	#[cfg(target_os = "macos")]
	#[test]
	fn update_never_replaces_a_newer_installed_bundle() {
		let root = std::env::temp_dir().join(format!("serein-downgrade-{}", std::process::id()));
		let app = root.join("Serein.app");
		std::fs::create_dir_all(app.join("Contents")).unwrap();
		let check = |installed: &str, build: Option<&str>, offered: &str| {
			let build = build.map_or_else(String::new, |build| {
				format!("<key>CFBundleVersion</key><string>{build}</string>")
			});
			std::fs::write(
				app.join("Contents/Info.plist"),
				format!(
					"<plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key>\
					<string>{installed}</string>{build}</dict></plist>"
				),
			)
			.unwrap();
			super::refuse_downgrade(&app, offered).is_ok()
		};

		assert!(!check("1.2.0", Some("150.1"), "1.1.0"));
		assert!(!check("1.2.0", Some("150.1"), "1.1.0-nightly.20261224.160"));
		assert!(!check("1.2.0", Some("150.1"), "1.2.0-nightly.20261224.143"));

		assert!(check("1.2.0", Some("150.1"), "1.2.0"));
		assert!(check("1.2.0", Some("150.1"), "1.3.0"));
		assert!(check("1.2.0", Some("150.1"), "1.2.0-nightly.20261224.150"));
		assert!(check("1.2.0", Some("150.1"), "1.2.0-nightly.20261225.151"));
		assert!(check("1.2.0", Some("150.1"), "1.3.0-nightly.20261224.143"));
		// Bundles without a build number can only be ordered by release version.
		assert!(check("1.2.0", None, "1.2.0-nightly.20261224.143"));
		std::fs::remove_file(app.join("Contents/Info.plist")).unwrap();
		assert!(super::refuse_downgrade(&app, "9.0.0").is_err());

		std::fs::remove_dir_all(root).unwrap();
	}

	// A newer bundle can be copied into place after the restart check and before Serein quits.
	#[cfg(target_os = "macos")]
	#[test]
	fn update_helper_keeps_a_bundle_changed_after_the_check() {
		use std::process::Command;

		let root = std::env::temp_dir().join(format!("serein-helper-{}", std::process::id()));
		let installed = root.join("installed/Serein.app");
		let write = |app: &std::path::Path, version: &str, build: Option<&str>| {
			let build = build.map_or_else(String::new, |build| {
				format!("<key>CFBundleVersion</key><string>{build}</string>")
			});
			std::fs::create_dir_all(app.join("Contents")).unwrap();
			std::fs::write(
				app.join("Contents/Info.plist"),
				format!(
					"<plist version=\"1.0\"><dict><key>CFBundleShortVersionString</key>\
					<string>{version}</string>{build}</dict></plist>"
				),
			)
			.unwrap();
		};
		// Runs the helper as after Serein has quit, without launching anything.
		let replaces = |build: Option<&str>, changed: Option<(&str, Option<&str>)>| {
			let stage = root.join("stage");
			let _ = std::fs::remove_dir_all(&root);
			write(&installed, "1.2.0", build);
			write(&stage.join("package/Serein.app"), "1.3.0", Some("160.1"));
			let identity = super::refuse_downgrade(&installed, "1.3.0").unwrap();
			if let Some((version, build)) = changed {
				write(&installed, version, build);
			}
			let commit = stage.join("commit");
			std::fs::write(&commit, "").unwrap();
			let mut parent = Command::new("/usr/bin/true").spawn().unwrap();
			parent.wait().unwrap();
			Command::new("/bin/sh")
				.arg("-c")
				.arg(super::MAC_HELPER.replace("/usr/bin/open", "/usr/bin/true"))
				.arg("helper")
				.arg(&stage)
				.arg(&installed)
				.arg(parent.id().to_string())
				.arg(&commit)
				.arg(identity)
				.status()
				.unwrap();
			let plist = std::fs::read_to_string(installed.join("Contents/Info.plist")).unwrap();
			let replaced = plist.contains("<string>1.3.0</string>");
			// A refused update is never put in place, so nothing has to be rolled back.
			assert_eq!(stage.join("package/Serein.app").exists(), !replaced);
			assert!(!stage.join("failed.app").exists());
			replaced
		};

		assert!(replaces(Some("150.1"), None));
		assert!(replaces(None, None));
		assert!(!replaces(Some("150.1"), Some(("1.4.0", Some("170.1")))));
		assert!(!replaces(Some("150.1"), Some(("1.2.0", Some("155.1")))));
		assert!(!replaces(None, Some(("1.2.0", Some("155.1")))));

		std::fs::remove_dir_all(root).unwrap();
}

	#[test]
	fn windows_helper_log_is_bounded_and_its_tail_is_flattened() {
		ui::i18n::set_current(ui::i18n::Language::English);
		let path =
			std::env::temp_dir().join(format!("serein-helper-log-test-{}.log", std::process::id()));
		let log = super::HelperLog::create(&path).unwrap();
		log.append(&vec![b'a'; super::MAX_HELPER_LOG + 1024]);
		assert_eq!(
			std::fs::metadata(&path).unwrap().len() as usize,
			super::MAX_HELPER_LOG
		);
		log.append(b" final error");
		let tail = super::helper_log_tail(&path);
		assert!(tail.ends_with("final error"));
		drop(log);
		std::fs::write(&path, format!("old {}\nline two\tend\n", "x".repeat(4096))).unwrap();
		let tail = super::helper_log_tail(&path);
		assert!(tail.ends_with("x line two end"));
		assert!(tail.len() <= usize::try_from(super::MAX_HELPER_LOG_TAIL).unwrap());
		let message = super::helper_failure_message(Some(1), None, &tail);
		assert!(message.starts_with(
			"The update helper exited before it was ready (exit code \u{2068}1\u{2069}). Serein will remain open. Helper output: \u{2068}"
		));
		assert_eq!(
			super::helper_failure_message(None, None, ""),
			"The update helper exited before it was ready. Serein will remain open."
		);
		assert_eq!(
			super::helper_failure_message(None, Some(60), ""),
			"The update helper did not start within \u{2068}60\u{2069} seconds. Serein will remain open."
		);
		let _ = std::fs::remove_file(&path);
	}
}
