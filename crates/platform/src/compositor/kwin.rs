//! KWin hiding through its D-Bus scripting interface. On native Wayland winit can only minimize,
//! which leaves the taskbar entry; a KWin script can also skip the taskbar, pager and switcher.

use std::path::{Path, PathBuf};
use std::sync::{
	Arc,
	atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio::sync::mpsc;

use super::{Restored, Valid};

type Error = Box<dyn std::error::Error + Send + Sync>;

const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
	Shown = 0,
	Hidden = 1,
	Minimized = 2,
}

/// One queued state change. `unconditional` marks direct tray actions, which a full batch
/// must not evict in favour of a conditionally-valid notification restore.
struct Queued {
	state: State,
	valid: Valid,
	unconditional: bool,
}

/// Commands one background worker; the newest still-wanted state wins.
#[derive(Clone, Debug)]
pub struct KWin {
	desired: mpsc::UnboundedSender<Queued>,
	available: Arc<AtomicBool>,
	/// The worker targets the app ID because a Flatpak's PID is namespaced. Such a target can
	/// match another instance's window, so notification restores must not use it.
	app_scoped: bool,
}

impl KWin {
	/// Starts the worker on the current Tokio runtime for a KDE Plasma session.
	pub fn detect() -> Option<Self> {
		let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok()?;
		if !desktop
			.split(':')
			.any(|name| name.eq_ignore_ascii_case("KDE"))
		{
			return None;
		}
		let runtime = tokio::runtime::Handle::try_current().ok()?;
		let mut dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
		// A Flatpak's process IDs are namespaced, so match its Wayland app ID instead. Its
		// per-app runtime directory is the only one KWin can read at the same path.
		let (target, app_scoped) = match std::env::var("FLATPAK_ID") {
			Ok(id) if valid_app_id(&id) => {
				dir = dir.join("app").join(&id);
				(Target::App(id), true)
			}
			_ => (Target::Pid(std::process::id()), false),
		};
		let (desired, changes) = mpsc::unbounded_channel();
		let available = Arc::new(AtomicBool::new(false));
		runtime.spawn(worker(changes, available.clone(), dir, target));
		Some(Self {
			desired,
			available,
			app_scoped,
		})
	}

	/// False until KWin's scripting interface answered; callers then fall back to minimizing.
	pub fn available(&self) -> bool {
		self.available.load(Ordering::Acquire)
	}

	pub fn set(&self, state: State) {
		self.queue(state, Arc::new(|| true), true);
	}

	/// Queues a state change that is dropped when `valid` no longer holds at execution time.
	pub fn set_when(&self, state: State, valid: Valid) {
		self.queue(state, valid, false);
	}

	/// Like [`Self::set_when`], but skips an app-wide target. A notification restore has no
	/// handle on the originating window, so it must not touch another instance sharing the ID.
	pub fn set_when_scoped(&self, state: State, valid: Valid) {
		if !self.app_scoped {
			self.set_when(state, valid);
		}
	}

	fn queue(&self, state: State, valid: Valid, unconditional: bool) {
		let _ = self.desired.send(Queued {
			state,
			valid,
			unconditional,
		});
	}
}

enum Target {
	Pid(u32),
	App(String),
}

fn valid_app_id(id: &str) -> bool {
	id.len() <= 255
		&& id.starts_with(|first: char| first.is_ascii_alphanumeric())
		&& id
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Supports both the KWin 6 (`windowList`, `activeWindow`, `desktops`) and KWin 5 APIs.
fn script(state: State, target: &Target) -> String {
	let matches = match target {
		Target::Pid(pid) => format!("w.pid === {pid}"),
		Target::App(id) => {
			let id = serde_json::to_string(id).unwrap_or_default();
			format!("w.desktopFileName === {id} || String(w.resourceClass) === {id}")
		}
	};
	let action = match state {
		State::Hidden => "skip(w, true); w.minimized = true;",
		State::Minimized => "skip(w, false); w.minimized = true;",
		State::Shown => {
			"skip(w, false); w.minimized = false;
		if (!w.onAllDesktops) {
			if (kwin6) w.desktops = [workspace.currentDesktop];
			else w.desktop = workspace.currentDesktop;
		}
		if (kwin6) workspace.activeWindow = w;
		else workspace.activeClient = w;"
		}
	};
	format!(
		"const kwin6 = typeof workspace.windowList === \"function\";
function skip(w, value) {{
	w.skipTaskbar = value;
	w.skipPager = value;
	w.skipSwitcher = value;
}}
for (const w of kwin6 ? workspace.windowList() : workspace.clientList()) {{
	if ({matches}) {{
		{action}
	}}
}}
"
	)
}

async fn worker(
	mut changes: mpsc::UnboundedReceiver<Queued>,
	available: Arc<AtomicBool>,
	dir: PathBuf,
	target: Target,
) {
	let name = format!("serein-tray-{}", std::process::id());
	let paths = [State::Shown, State::Hidden, State::Minimized]
		.map(|state| dir.join(format!("{name}-{}.js", state as u8)));
	let connected = tokio::time::timeout(TIMEOUT, async {
		let bus = zbus::Connection::session().await?;
		let scripting =
			zbus::Proxy::new(&bus, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting").await?;
		let _: bool = scripting.call("isScriptLoaded", &(name.as_str(),)).await?;
		for (state, path) in [State::Shown, State::Hidden, State::Minimized]
			.into_iter()
			.zip(&paths)
		{
			std::fs::write(path, script(state, &target))?;
		}
		Ok::<_, Error>((bus, scripting))
	})
	.await;
	let (bus, scripting) = match connected {
		Ok(Ok(connected)) => connected,
		failure => {
			let reason = match failure {
				Ok(Err(error)) => error.to_string(),
				_ => "timed out".into(),
			};
			eprintln!("KWin scripting unavailable ({reason}); Close will minimize instead.");
			return;
		}
	};
	available.store(true, Ordering::Release);
	while let Some(first) = changes.recv().await {
		let mut batch = super::request_batch(
			std::iter::once(first).chain(std::iter::from_fn(|| changes.try_recv().ok())),
			|queued| (queued.valid)(),
			|queued| queued.unconditional,
		);
		while let Some(queued) = super::take_newest_valid(&mut batch, |queued| (queued.valid)()) {
			let path = &paths[queued.state as usize];
			match tokio::time::timeout(TIMEOUT, run(&bus, &scripting, &name, path, &queued.valid))
				.await
			{
				Ok(Ok(Restored::Done)) => break,
				Ok(Ok(Restored::Cancelled)) => continue,
				Ok(Ok(Restored::Failed(error))) => {
					eprintln!("KWin window hiding failed: {error}");
					if queued.unconditional {
						break;
					}
					continue;
				}
				Ok(Err(error)) => {
					eprintln!("KWin window hiding failed: {error}");
					break;
				}
				Err(_) => {
					eprintln!("KWin window hiding failed: timed out");
					break;
				}
			}
		}
	}
	let _ = tokio::time::timeout(
		TIMEOUT,
		scripting.call::<_, _, bool>("unloadScript", &(name.as_str(),)),
	)
	.await;
	for path in &paths {
		let _ = std::fs::remove_file(path);
	}
}

async fn run(
	bus: &zbus::Connection,
	scripting: &zbus::Proxy<'_>,
	name: &str,
	path: &Path,
	valid: &Valid,
) -> Result<Restored, Error> {
	// KWin reads a script asynchronously after `run`, so the previous one is unloaded only now.
	if let Err(error) = scripting.call::<_, _, bool>("unloadScript", &(name,)).await {
		return Ok(failed(valid, error));
	}
	let Some(path) = path.to_str() else {
		return Ok(failed(valid, "script path is not UTF-8"));
	};
	let id = match scripting
		.call::<_, _, i32>("loadScript", &(path, name))
		.await
	{
		Ok(id) => id,
		Err(error) => return Ok(failed(valid, error)),
	};
	if id < 0 {
		return Ok(failed(valid, "KWin rejected the script"));
	}
	// KWin 6 exports loaded scripts below /Scripting, KWin 5 at the root.
	let mut last = None;
	let mut dispatched = false;
	for object in [format!("/Scripting/Script{id}"), format!("/{id}")] {
		// `run` is the IPC that hides, restores or focuses the window; skip it after a dismissal.
		if !valid() {
			return if dispatched {
				Err("KWin run outcome unknown after an earlier attempt".into())
			} else {
				Ok(Restored::Cancelled)
			};
		}
		let script =
			match zbus::Proxy::new(bus, "org.kde.KWin", object.as_str(), "org.kde.kwin.Script")
				.await
			{
				Ok(script) => script,
				// A proxy failure after an earlier `run` cannot prove the window was untouched.
				Err(error) if dispatched => return Err(error.into()),
				Err(error) => return Ok(failed(valid, error)),
			};
		match script.call::<_, _, ()>("run", &()).await {
			Ok(()) => return Ok(Restored::Done),
			// The script may have run before the reply failed, so the result is unknown.
			Err(error) => {
				dispatched = true;
				last = Some(error);
			}
		}
	}
	Err(last
		.map_or_else(|| "script not found".into(), |error| error.to_string())
		.into())
}

/// A setup failure changed no window. It is cancellable when the click was already dismissed
/// and otherwise still lets an earlier tray action run.
fn failed(valid: &Valid, error: impl std::fmt::Display) -> Restored {
	if valid() {
		Restored::Failed(error.to_string())
	} else {
		Restored::Cancelled
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn app_wide_targets_skip_notification_restores() {
		let (send, mut receive) = mpsc::unbounded_channel();
		let scoped = KWin {
			desired: send.clone(),
			available: Arc::new(AtomicBool::new(true)),
			app_scoped: true,
		};
		scoped.set_when_scoped(State::Shown, Arc::new(|| true));
		assert!(
			receive.try_recv().is_err(),
			"an app-wide target cannot scope a notification restore"
		);

		let precise = KWin {
			app_scoped: false,
			..scoped
		};
		precise.set_when_scoped(State::Shown, Arc::new(|| true));
		assert!(receive.try_recv().is_ok());
	}

	#[test]
	fn scripts_match_this_window_only() {
		let pid = script(State::Hidden, &Target::Pid(42));
		assert!(pid.contains("w.pid === 42"));
		assert!(pid.contains("skip(w, true); w.minimized = true;"));
		let app = script(State::Shown, &Target::App("cz.viceverse.serein".into()));
		assert!(app.contains("w.desktopFileName === \"cz.viceverse.serein\""));
		assert!(app.contains("workspace.activeWindow = w"));
		assert!(valid_app_id("cz.viceverse.serein"));
		assert!(!valid_app_id("../x"));
		assert!(!valid_app_id(".."));
		assert!(!valid_app_id("a\"b"));
	}
}
