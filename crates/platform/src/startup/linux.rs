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

fn executable_path() -> Result<PathBuf, &'static str> {
	if let Some(appimage) = std::env::var_os("APPIMAGE")
		.filter(|value| !value.is_empty())
		.map(PathBuf::from)
		.filter(|path| path.is_absolute())
	{
		return Ok(appimage);
	}
	std::env::current_exe().map_err(|_| PATH_ERROR)
}

fn escape_desktop_exec_arg(arg: &str) -> String {
	let mut out = String::with_capacity(arg.len() + 4);
	for ch in arg.chars() {
		match ch {
			'\\' | '"' | '`' | '$' => {
				out.push('\\');
				out.push(ch);
			}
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
	for minimized in [false, true] {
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
		return Err("Automatic startup is unavailable in sandboxed builds.");
	}
	let path = entry_path()?;
	let executable = executable_path()?;
	load_at(&path, &executable)
}

pub fn save(settings: Settings) -> Result<(), &'static str> {
	if is_flatpak() {
		return Err("Automatic startup is unavailable in sandboxed builds.");
	}
	let path = entry_path()?;
	let executable = settings.enabled.then(executable_path).transpose()?;
	save_at(&path, executable.as_deref(), settings)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn desktop_entry_round_trip_escaping_and_removal() {
		let dir = tempfile::tempdir().unwrap();
		let desktop_path =
			entry_path_from(Some(dir.path().as_os_str()), Some(OsStr::new("/ignored"))).unwrap();
		assert_eq!(desktop_path, dir.path().join("autostart").join(ENTRY_NAME));
		let executable = Path::new("/opt/My Apps/Serein $1\"\\test/serein");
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
			assert!(
				content.contains(r#"Exec="/opt/My Apps/Serein \$1\"\\test/serein" --autostart"#)
			);
			assert_eq!(content.contains("--start-minimized"), minimized);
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
