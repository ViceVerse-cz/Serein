//! Per-user XDG autostart entry, read/written only by the existing startup worker.
use super::Settings;
use std::{
	ffi::OsStr,
	fs::{self, File, OpenOptions},
	io::{Read, Write},
	os::unix::fs::OpenOptionsExt,
	path::{Path, PathBuf},
};

const ENTRY_NAME: &str = "cz.viceverse.serein.desktop";
const MAX_BYTES: u64 = 16 * 1024;
const READ_ERROR: &str = "Could not read the Linux startup setting.";
const WRITE_ERROR: &str = "Could not update the Linux startup setting.";
const PATH_ERROR: &str = "This executable path cannot be registered for Linux startup.";
const INVALID_ENTRY: &str =
	"The Serein startup entry does not match this application. Turn startup on to replace it.";

pub(super) fn is_flatpak() -> bool {
	Path::new("/.flatpak-info").is_file()
		|| std::env::var_os("FLATPAK_ID").is_some_and(|value| !value.is_empty())
}

fn entry_path_from(
	xdg_config_home: Option<&OsStr>,
	home: Option<&OsStr>,
) -> Result<PathBuf, &'static str> {
	let config_dir = xdg_config_home
		.filter(|value| !value.is_empty())
		.map(PathBuf::from)
		.filter(|path| path.is_absolute())
		.or_else(|| {
			home.filter(|value| !value.is_empty())
				.map(PathBuf::from)
				.filter(|path| path.is_absolute())
				.map(|home| home.join(".config"))
		})
		.ok_or(PATH_ERROR)?;
	Ok(config_dir.join("autostart").join(ENTRY_NAME))
}

fn entry_path() -> Result<PathBuf, &'static str> {
	entry_path_from(
		std::env::var_os("XDG_CONFIG_HOME").as_deref(),
		std::env::var_os("HOME").as_deref(),
	)
}

fn resolve_wrapped_launcher(exe: PathBuf) -> PathBuf {
	// Nix wrapGAppsHook4 / makeWrapper moves `bin/serein` to `bin/.serein-wrapped`.
	if let (Some(parent), Some(name)) = (exe.parent(), exe.file_name().and_then(OsStr::to_str))
		&& let Some(unwrapped) = name
			.strip_prefix('.')
			.and_then(|rest| rest.strip_suffix("-wrapped"))
		&& !unwrapped.is_empty()
	{
		let candidate = parent.join(unwrapped);
		if candidate.is_file() {
			return candidate;
		}
	}
	exe
}

fn executable_path() -> Result<PathBuf, &'static str> {
	if let Some(appimage) = std::env::var_os("APPIMAGE")
		.filter(|value| !value.is_empty())
		.map(PathBuf::from)
		.filter(|path| path.is_absolute())
	{
		return Ok(appimage);
	}
	let exe = std::env::current_exe().map_err(|_| PATH_ERROR)?;
	Ok(resolve_wrapped_launcher(exe))
}

fn escape_desktop_exec_arg(arg: &str) -> String {
	// Desktop Entry Exec values undergo two unescaping passes:
	// 1. Desktop Entry string value unescaping (\s, \n, \t, \r, \\)
	// 2. Quoted Exec argument unescaping (\\, \", \`, \$) plus %% for literal %.
	let mut out = String::with_capacity(arg.len() + 8);
	for ch in arg.chars() {
		match ch {
			'\\' => out.push_str(r"\\\\"),
			'"' | '`' | '$' => {
				out.push_str(r"\\");
				out.push(ch);
			}
			'%' => out.push_str("%%"),
			_ => out.push(ch),
		}
	}
	out
}

fn entry(executable: &Path, minimized: bool) -> Result<String, &'static str> {
	let path = executable.to_str().ok_or(PATH_ERROR)?;
	if !executable.is_absolute()
		|| path.is_empty()
		|| path.len() > 4096
		|| path.chars().any(char::is_control)
	{
		return Err(PATH_ERROR);
	}
	let escaped = escape_desktop_exec_arg(path);
	let minimized_flag = if minimized { " --start-minimized" } else { "" };
	Ok(format!(
		"[Desktop Entry]\n\
Type=Application\n\
Version=1.0\n\
Name=Serein\n\
Comment=Experimental unofficial native Discord client\n\
Exec=\"{escaped}\" --autostart{minimized_flag}\n\
Icon=serein\n\
StartupWMClass=cz.viceverse.serein\n\
Terminal=false\n\
Categories=Network;InstantMessaging;\n\
X-GNOME-Autostart-enabled=true\n"
	))
}

fn load_at(path: &Path, executable: &Path) -> Result<Settings, &'static str> {
	let file = match File::open(path) {
		Ok(file) => file,
		Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
			return Ok(Settings::default());
		}
		Err(_) => return Err(READ_ERROR),
	};
	let mut data = String::new();
	file.take(MAX_BYTES + 1)
		.read_to_string(&mut data)
		.map_err(|_| READ_ERROR)?;
	if data.len() as u64 > MAX_BYTES {
		return Err(INVALID_ENTRY);
	}
	for minimized in [true, false] {
		if data == entry(executable, minimized)? {
			return Ok(Settings {
				enabled: true,
				minimized,
			});
		}
	}
	Err(INVALID_ENTRY)
}

fn save_at(path: &Path, executable: Option<&Path>, settings: Settings) -> Result<(), &'static str> {
	if !settings.enabled {
		return match fs::remove_file(path) {
			Ok(()) => Ok(()),
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
			Err(_) => Err(WRITE_ERROR),
		};
	}
	let executable = executable.ok_or(PATH_ERROR)?;
	let data = entry(executable, settings.minimized)?;
	if data.len() as u64 > MAX_BYTES {
		return Err(PATH_ERROR);
	}
	fs::create_dir_all(path.parent().ok_or(PATH_ERROR)?).map_err(|_| WRITE_ERROR)?;
	let mut nonce = [0_u8; 8];
	getrandom::fill(&mut nonce).map_err(|_| WRITE_ERROR)?;
	let temporary = path.with_extension(format!("{:016x}.tmp", u64::from_le_bytes(nonce)));
	let mut file = OpenOptions::new()
		.write(true)
		.create_new(true)
		.mode(0o600)
		.open(&temporary)
		.map_err(|_| WRITE_ERROR)?;
	let result = file
		.write_all(data.as_bytes())
		.and_then(|()| file.sync_all())
		.and_then(|()| fs::rename(&temporary, path));
	if result.is_err() {
		let _ = fs::remove_file(&temporary);
	}
	result.map_err(|_| WRITE_ERROR)
}

pub fn load() -> Result<Settings, &'static str> {
	if is_flatpak() {
		return flatpak::load();
	}
	let path = entry_path()?;
	let executable = executable_path()?;
	load_at(&path, &executable)
}

pub fn save(settings: Settings) -> Result<(), &'static str> {
	if is_flatpak() {
		return flatpak::save(settings);
	}
	let path = entry_path()?;
	let executable = settings.enabled.then(executable_path).transpose()?;
	save_at(&path, executable.as_deref(), settings)
}

/// Flatpak sandboxes cannot write the host XDG autostart directory. The XDG
/// Background portal creates and removes that entry for us using the exported
/// desktop file ID, rewriting `commandline` to `flatpak run --command=serein …`.
/// The portal has no state query and shows a permission dialog when enabling,
/// so `load()` reads the host entry's ownership marker and our bounded local
/// mirror; only `save()` calls the portal.
mod flatpak {
	use super::{MAX_BYTES, Settings, WRITE_ERROR};
	use ashpd::desktop::background::Background;
	use gtk4::glib::KeyFile;
	use std::{
		ffi::OsStr,
		fs::{self, File, OpenOptions},
		io::{Read, Write},
		os::unix::fs::OpenOptionsExt,
		path::{Path, PathBuf},
		time::Duration,
	};

	const COMMAND: &str = "serein";
	const REASON: &str = "Open Serein when you sign in.";
	const PORTAL_TIMEOUT: Duration = Duration::from_secs(10);
	const DISABLED: &[u8] = b"disabled\n";
	const ENABLED: &[u8] = b"enabled\n";
	const ENABLED_MINIMIZED: &[u8] = b"enabled-minimized\n";
	const READ_ERROR: &str = "Could not read the Flatpak startup setting.";
	const INVALID_STATE: &str =
		"The Serein Flatpak startup setting does not match this application.";
	const DENIED: &str = "Automatic startup was denied by the desktop session.";
	const MIRROR_ERROR: &str = "Startup was changed, but this build could not save its setting. Turn startup off to revoke it.";

	fn config_dir_from(
		xdg_config_home: Option<&OsStr>,
		home: Option<&OsStr>,
	) -> Result<PathBuf, &'static str> {
		xdg_config_home
			.filter(|value| !value.is_empty())
			.map(PathBuf::from)
			.filter(|path| path.is_absolute())
			.or_else(|| {
				home.filter(|value| !value.is_empty())
					.map(PathBuf::from)
					.filter(|path| path.is_absolute())
					.map(|home| home.join(".config"))
			})
			.ok_or(READ_ERROR)
	}

	fn config_dir() -> Result<PathBuf, &'static str> {
		config_dir_from(
			std::env::var_os("XDG_CONFIG_HOME").as_deref(),
			std::env::var_os("HOME").as_deref(),
		)
	}

	fn state_path_from(config_dir: &Path) -> PathBuf {
		config_dir.join("serein").join("autostart-portal")
	}

	fn entry_path(config_dir: &Path) -> PathBuf {
		config_dir.join("autostart").join(super::ENTRY_NAME)
	}

	fn load_from(path: &Path) -> Result<Settings, &'static str> {
		let file = match File::open(path) {
			Ok(file) => file,
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
				return Ok(Settings::default());
			}
			Err(_) => return Err(READ_ERROR),
		};
		let mut data = Vec::new();
		file.take(MAX_BYTES + 1)
			.read_to_end(&mut data)
			.map_err(|_| READ_ERROR)?;
		match data.as_slice() {
			b"" | DISABLED => Ok(Settings::default()),
			ENABLED => Ok(Settings {
				enabled: true,
				minimized: false,
			}),
			ENABLED_MINIMIZED => Ok(Settings {
				enabled: true,
				minimized: true,
			}),
			_ => Err(INVALID_STATE),
		}
	}

	/// The portal writes `X-XDP-Autostart` into the host's desktop entry;
	/// xdg-desktop-portal removes it (or unlinks the entry) when disabled.
	/// Native Serein never writes that marker, so a takeover is visible.
	fn portal_registered(entry: &Path) -> Result<bool, &'static str> {
		let mut data = String::new();
		match File::open(entry) {
			Ok(file) => {
				file.take(MAX_BYTES + 1)
					.read_to_string(&mut data)
					.map_err(|_| READ_ERROR)?;
			}
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
			Err(_) => return Err(READ_ERROR),
		}
		if data.len() as u64 > MAX_BYTES {
			return Err(INVALID_STATE);
		}
		let keyfile = KeyFile::new();
		keyfile
			.load_from_data(&data, gtk4::glib::KeyFileFlags::NONE)
			.map_err(|_| INVALID_STATE)?;
		Ok(keyfile
			.string("Desktop Entry", "X-XDP-Autostart")
			.is_ok_and(|owner| owner == std::env::var("FLATPAK_ID").as_deref().unwrap_or("")))
	}

	pub(super) fn load() -> Result<Settings, &'static str> {
		let config = config_dir()?;
		let settings = load_from(&state_path_from(&config))?;
		if settings.enabled && !portal_registered(&entry_path(&config))? {
			// Another build took over the shared desktop entry; do not claim it is ours.
			write_state(&state_path_from(&config), DISABLED).map_err(|_| MIRROR_ERROR)?;
			return Ok(Settings::default());
		}
		Ok(settings)
	}

	fn write_state(path: &Path, content: &[u8]) -> Result<(), &'static str> {
		if let Some(parent) = path.parent() {
			fs::create_dir_all(parent).map_err(|_| WRITE_ERROR)?;
		}
		let mut nonce = [0_u8; 8];
		getrandom::fill(&mut nonce).map_err(|_| WRITE_ERROR)?;
		let temporary = path.with_extension(format!("{:016x}.tmp", u64::from_le_bytes(nonce)));
		let mut file = OpenOptions::new()
			.write(true)
			.create_new(true)
			.mode(0o600)
			.open(&temporary)
			.map_err(|_| WRITE_ERROR)?;
		let result = file
			.write_all(content)
			.and_then(|()| file.sync_all())
			.and_then(|()| fs::rename(&temporary, path));
		if result.is_err() {
			let _ = fs::remove_file(&temporary);
		}
		result.map_err(|_| WRITE_ERROR)
	}

	/// Sends one `RequestBackground` call and requires both the portal's
	/// response and the requested autostart state to match.
	fn request(handle: &tokio::runtime::Handle, settings: Settings) -> Result<(), &'static str> {
		let mut command = vec![COMMAND.to_owned(), "--autostart".to_owned()];
		if settings.minimized {
			command.push("--start-minimized".to_owned());
		}
		// `send()` subscribes to Response before calling RequestBackground and
		// awaits the portal's answer; only an explicit toggle may show the prompt.
		let future = async {
			Background::request()
				.reason(REASON)
				.auto_start(settings.enabled)
				.command(if settings.enabled {
					command
				} else {
					Vec::new()
				})
				.send()
				.await?
				.response()
		};
		let response = handle
			.block_on(tokio::time::timeout(PORTAL_TIMEOUT, future))
			.map_err(|_| DENIED)??;
		if response.auto_start() != settings.enabled || !response.run_in_background() {
			return Err(DENIED);
		}
		Ok(())
	}

	pub(super) fn save(settings: Settings) -> Result<(), &'static str> {
		let config = config_dir()?;
		let path = state_path_from(&config);
		let entry = entry_path(&config);
		let handle = tokio::runtime::Handle::try_current().map_err(|_| WRITE_ERROR)?;
		request(&handle, settings)?;
		let content = match (settings.enabled, settings.minimized) {
			(false, _) => DISABLED,
			(true, false) => ENABLED,
			(true, true) => ENABLED_MINIMIZED,
		};
		write_state(&path, content).map_err(|_| MIRROR_ERROR)?;
		// Another build may have written the shared entry concurrently; reconcile.
		if settings.enabled && !portal_registered(&entry)? {
			request(&handle, Settings::default())?;
			write_state(&path, DISABLED).map_err(|_| MIRROR_ERROR)?;
			Err(INVALID_STATE)
		} else {
			Ok(())
		}
	}

	#[cfg(test)]
	mod tests {
		use super::*;
		use std::os::unix::fs::PermissionsExt;

		#[test]
		fn portal_state_round_trip_and_bounds() {
			let dir = tempfile::tempdir().unwrap();
			let path = state_path_from(dir.path());
			for settings in [
				Settings::default(),
				Settings {
					enabled: true,
					minimized: true,
				},
				Settings {
					enabled: true,
					minimized: false,
				},
				Settings::default(),
			] {
				let content = match (settings.enabled, settings.minimized) {
					(false, _) => DISABLED,
					(true, false) => ENABLED,
					(true, true) => ENABLED_MINIMIZED,
				};
				write_state(&path, content).unwrap();
				assert_eq!(load_from(&path), Ok(settings));
			}
			assert!(
				config_dir_from(Some(OsStr::new("relative")), Some(OsStr::new("relative")))
					.is_err()
			);
			write_state(&path, &vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
			assert!(load_from(&path).is_err());
			write_state(&path, b"unknown\n").unwrap();
			assert!(load_from(&path).is_err());
		}

		#[test]
		fn portal_registration_marker_distinguishes_native_and_portal_entries() {
			let dir = tempfile::tempdir().unwrap();
			let autostart = dir.path().join("autostart");
			fs::create_dir_all(&autostart).unwrap();
			let entry = autostart.join(super::super::ENTRY_NAME);
			assert!(!portal_registered(&entry).unwrap());
			fs::write(
				&entry,
				"[Desktop Entry]\nType=Application\nName=Serein\nExec=\"/opt/serein\" --autostart\n",
			)
			.unwrap();
			assert!(!portal_registered(&entry).unwrap());
			fs::write(
				&entry,
				"[Desktop Entry]\nType=Application\nName=Serein\nX-XDP-Autostart=cz.viceverse.serein\nExec=flatpak run --command=serein cz.viceverse.serein --autostart\n",
			)
			.unwrap();
			assert_eq!(
				portal_registered(&entry),
				Ok(std::env::var("FLATPAK_ID").as_deref().unwrap_or("") == "cz.viceverse.serein")
			);
		}

		#[test]
		fn unwritable_mirror_reports_partial_change() {
			let dir = tempfile::tempdir().unwrap();
			let serein = dir.path().join("serein");
			fs::create_dir_all(&serein).unwrap();
			let path = state_path_from(dir.path());
			fs::write(&path, DISABLED).unwrap();
			fs::set_permissions(&serein, fs::Permissions::from_mode(0o500)).unwrap();
			if write_state(&path, ENABLED).is_ok() {
				return; // Running as root bypasses directory permissions.
			}
			assert_eq!(load_from(&path), Ok(Settings::default()));
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Parses a Desktop Entry `Exec=` line using the freedesktop Desktop Entry Specification:
	/// first desktop string unescaping, then quoted-argument splitting and `%%` expansion.
	fn parse_desktop_exec(content: &str) -> Result<Vec<String>, &'static str> {
		let raw = content
			.lines()
			.find_map(|line| line.strip_prefix("Exec="))
			.ok_or("missing Exec=")?;
		// Pass 1: Desktop Entry string unescape
		let mut unescaped = String::with_capacity(raw.len());
		let mut chars = raw.chars();
		while let Some(ch) = chars.next() {
			if ch == '\\' {
				match chars.next() {
					Some('s') => unescaped.push(' '),
					Some('n') => unescaped.push('\n'),
					Some('t') => unescaped.push('\t'),
					Some('r') => unescaped.push('\r'),
					Some('\\') => unescaped.push('\\'),
					_ => return Err("invalid desktop string escape"),
				}
			} else {
				unescaped.push(ch);
			}
		}
		// Pass 2: Exec argument quoting + field code check
		let mut args = Vec::new();
		let mut cur = String::new();
		let mut in_quotes = false;
		let mut token_started = false;
		let mut it = unescaped.chars().peekable();
		while let Some(ch) = it.next() {
			if in_quotes {
				match ch {
					'"' => in_quotes = false,
					'\\' => match it.next() {
						Some(esc @ ('"' | '`' | '$' | '\\')) => cur.push(esc),
						_ => return Err("invalid quoted Exec escape"),
					},
					'%' => match it.next() {
						Some('%') => cur.push('%'),
						_ => return Err("unhandled Exec field code"),
					},
					other => cur.push(other),
				}
			} else {
				match ch {
					' ' | '\t' => {
						if token_started {
							args.push(std::mem::take(&mut cur));
							token_started = false;
						}
					}
					'"' => {
						in_quotes = true;
						token_started = true;
					}
					'%' => match it.next() {
						Some('%') => {
							cur.push('%');
							token_started = true;
						}
						_ => return Err("unhandled Exec field code"),
					},
					other => {
						cur.push(other);
						token_started = true;
					}
				}
			}
		}
		if in_quotes {
			return Err("unterminated quote in Exec");
		}
		if token_started {
			args.push(cur);
		}
		Ok(args)
	}

	#[test]
	fn desktop_entry_round_trip_escaping_and_removal() {
		let dir = tempfile::tempdir().unwrap();
		let desktop_path =
			entry_path_from(Some(dir.path().as_os_str()), Some(OsStr::new("/ignored"))).unwrap();
		assert_eq!(desktop_path, dir.path().join("autostart").join(ENTRY_NAME));
		let executable = Path::new("/opt/My Apps/100%full/Serein $1\"`\\\\test/serein");
		assert_eq!(load_at(&desktop_path, executable), Ok(Settings::default()));
		save_at(&desktop_path, None, Settings::default()).unwrap();

		for minimized in [false, true, false] {
			save_at(
				&desktop_path,
				Some(executable),
				Settings {
					enabled: true,
					minimized,
				},
			)
			.unwrap();
			let content = fs::read_to_string(&desktop_path).unwrap();
			let parsed = parse_desktop_exec(&content).unwrap();
			let mut expected = vec![
				executable.to_str().unwrap().to_string(),
				"--autostart".into(),
			];
			if minimized {
				expected.push("--start-minimized".into());
			}
			assert_eq!(parsed, expected);
			assert_eq!(
				load_at(&desktop_path, executable),
				Ok(Settings {
					enabled: true,
					minimized,
				})
			);
		}

		// Oversized or foreign entries fail cleanly without panicking.
		fs::write(&desktop_path, "x".repeat(MAX_BYTES as usize + 1)).unwrap();
		assert!(load_at(&desktop_path, executable).is_err());

		save_at(&desktop_path, None, Settings::default()).unwrap();
		assert!(!desktop_path.exists());
		assert_eq!(load_at(&desktop_path, executable), Ok(Settings::default()));
	}

	#[test]
	fn wrapped_nix_binary_resolves_to_sibling_launcher() {
		let dir = tempfile::tempdir().unwrap();
		let bin_dir = dir.path().join("bin");
		fs::create_dir_all(&bin_dir).unwrap();
		let wrapped = bin_dir.join(".serein-wrapped");
		let wrapper = bin_dir.join("serein");
		fs::write(&wrapped, b"").unwrap();
		fs::write(&wrapper, b"").unwrap();
		assert_eq!(resolve_wrapped_launcher(wrapped), wrapper);
		let plain = bin_dir.join("other");
		assert_eq!(resolve_wrapped_launcher(plain.clone()), plain);
	}

	#[test]
	fn rejects_relative_and_control_paths() {
		for bad in [
			"serein",
			"/tmp/bad\npath/serein",
			"/tmp/bad\0path/serein",
			"",
		] {
			assert!(entry(Path::new(bad), false).is_err());
		}
		assert!(
			entry_path_from(Some(OsStr::new("relative")), Some(OsStr::new("relative"))).is_err()
		);
	}
}
