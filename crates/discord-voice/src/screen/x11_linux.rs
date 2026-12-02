//! Portal-free X11 sources: one entry per RandR monitor and per managed top-level window.
//! KDE's portal only implements ScreenCast on Wayland, so an X11 Plasma session otherwise
//! has nothing narrower than the whole desktop.
use super::{Source, SourceId};
use x11rb::{
	connection::Connection,
	protocol::{
		randr::ConnectionExt as _,
		xproto::{Atom, AtomEnum, ConnectionExt as _, MapState, Window},
	},
	rust_connection::RustConnection,
};

const MAX_SOURCES: usize = 64;
const MAX_NAME_BYTES: usize = 256;
/// Upper bound on `_NET_CLIENT_LIST` entries read, in 32-bit words.
const MAX_CLIENTS: u32 = 1024;

/// A monitor's root-window rectangle, packed into its `SourceId::Display` so capture needs no
/// second lookup. X11 root coordinates are non-negative and fit 16 bits; width is never zero,
/// so the id is never the invalid `Display(0)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Region {
	pub x: u16,
	pub y: u16,
	pub width: u16,
	pub height: u16,
}

impl Region {
	fn id(self) -> u64 {
		u64::from(self.x) << 48
			| u64::from(self.y) << 32
			| u64::from(self.width) << 16
			| u64::from(self.height)
	}

	pub(super) fn from_id(id: u64) -> Option<Self> {
		let region = Self {
			x: (id >> 48) as u16,
			y: (id >> 32) as u16,
			width: (id >> 16) as u16,
			height: id as u16,
		};
		(region.width > 0 && region.height > 0).then_some(region)
	}
}

fn bounded_name(mut name: String) -> String {
	if name.len() > MAX_NAME_BYTES {
		let mut end = MAX_NAME_BYTES;
		while !name.is_char_boundary(end) {
			end -= 1;
		}
		name.truncate(end);
	}
	name
}

struct Atoms {
	client_list: Atom,
	wm_name: Atom,
	utf8: Atom,
	pid: Atom,
	window_type: Atom,
	type_dock: Atom,
	type_desktop: Atom,
	state: Atom,
	skip_taskbar: Atom,
}

impl Atoms {
	fn new(conn: &RustConnection) -> Option<Self> {
		let atom = |name: &[u8]| -> Option<Atom> {
			Some(conn.intern_atom(false, name).ok()?.reply().ok()?.atom)
		};
		Some(Self {
			client_list: atom(b"_NET_CLIENT_LIST")?,
			wm_name: atom(b"_NET_WM_NAME")?,
			utf8: atom(b"UTF8_STRING")?,
			pid: atom(b"_NET_WM_PID")?,
			window_type: atom(b"_NET_WM_WINDOW_TYPE")?,
			type_dock: atom(b"_NET_WM_WINDOW_TYPE_DOCK")?,
			type_desktop: atom(b"_NET_WM_WINDOW_TYPE_DESKTOP")?,
			state: atom(b"_NET_WM_STATE")?,
			skip_taskbar: atom(b"_NET_WM_STATE_SKIP_TASKBAR")?,
		})
	}
}

fn words(conn: &RustConnection, window: Window, property: Atom, kind: impl Into<Atom>) -> Vec<u32> {
	conn.get_property(false, window, property, kind, 0, MAX_CLIENTS)
		.ok()
		.and_then(|cookie| cookie.reply().ok())
		.and_then(|reply| reply.value32().map(Iterator::collect))
		.unwrap_or_default()
}

fn title(conn: &RustConnection, atoms: &Atoms, window: Window) -> Option<String> {
	let read = |property: Atom, kind: Atom| {
		let reply = conn
			.get_property(
				false,
				window,
				property,
				kind,
				0,
				MAX_NAME_BYTES as u32 / 4 + 1,
			)
			.ok()?
			.reply()
			.ok()?;
		(!reply.value.is_empty()).then(|| String::from_utf8_lossy(&reply.value).into_owned())
	};
	read(atoms.wm_name, atoms.utf8)
		.or_else(|| read(AtomEnum::WM_NAME.into(), AtomEnum::STRING.into()))
		.filter(|title| !title.trim().is_empty())
}

fn monitors(conn: &RustConnection, root: Window, sources: &mut Vec<Source>) {
	let Some(reply) = conn
		.randr_get_monitors(root, true)
		.ok()
		.and_then(|cookie| cookie.reply().ok())
	else {
		return;
	};
	let count = reply.monitors.len();
	for (index, monitor) in reply.monitors.into_iter().enumerate() {
		let (Ok(x), Ok(y)) = (u16::try_from(monitor.x), u16::try_from(monitor.y)) else {
			continue;
		};
		let region = Region {
			x,
			y,
			width: monitor.width,
			height: monitor.height,
		};
		if region.width == 0 || region.height == 0 || sources.len() == MAX_SOURCES {
			continue;
		}
		let output = conn
			.get_atom_name(monitor.name)
			.ok()
			.and_then(|cookie| cookie.reply().ok())
			.map(|reply| String::from_utf8_lossy(&reply.name).into_owned())
			.unwrap_or_else(|| format!("{}", index + 1));
		let primary = if monitor.primary && count > 1 {
			" · primary"
		} else {
			""
		};
		sources.push(Source {
			id: SourceId::Display(region.id()),
			name: bounded_name(format!(
				"Screen {output} · {}×{}{primary}",
				region.width, region.height
			)),
			width: region.width.into(),
			height: region.height.into(),
			refresh_hz: 0,
		});
	}
}

fn windows(conn: &RustConnection, root: Window, sources: &mut Vec<Source>) {
	let Some(atoms) = Atoms::new(conn) else {
		return;
	};
	let own = std::process::id();
	for window in words(conn, root, atoms.client_list, AtomEnum::WINDOW) {
		if sources.len() == MAX_SOURCES {
			return;
		}
		// Serein's own windows would only show the picker itself.
		if words(conn, window, atoms.pid, AtomEnum::CARDINAL).first() == Some(&own) {
			continue;
		}
		let kinds = words(conn, window, atoms.window_type, AtomEnum::ATOM);
		if kinds.contains(&atoms.type_dock) || kinds.contains(&atoms.type_desktop) {
			continue;
		}
		if words(conn, window, atoms.state, AtomEnum::ATOM).contains(&atoms.skip_taskbar) {
			continue;
		}
		// A minimized window has no picture for XGetImage to read.
		let viewable = conn
			.get_window_attributes(window)
			.ok()
			.and_then(|cookie| cookie.reply().ok())
			.is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE);
		if !viewable {
			continue;
		}
		let Some(geometry) = conn
			.get_geometry(window)
			.ok()
			.and_then(|cookie| cookie.reply().ok())
		else {
			continue;
		};
		let Some(name) = title(conn, &atoms, window) else {
			continue;
		};
		if geometry.width == 0 || geometry.height == 0 {
			continue;
		}
		sources.push(Source {
			id: SourceId::Window(window.into()),
			name: bounded_name(name),
			width: geometry.width.into(),
			height: geometry.height.into(),
			refresh_hz: 0,
		});
	}
}

/// Monitors first, then windows in the window manager's stacking-independent client order.
/// Any X11 failure yields fewer entries, never an error: the whole-desktop entry remains.
pub(super) fn sources() -> Vec<Source> {
	let mut sources = Vec::new();
	let Ok((conn, screen)) = x11rb::connect(None) else {
		return sources;
	};
	let Some(root) = conn.setup().roots.get(screen).map(|screen| screen.root) else {
		return sources;
	};
	monitors(&conn, root, &mut sources);
	windows(&conn, root, &mut sources);
	sources
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn region_round_trips_through_the_display_id() {
		let region = Region {
			x: 1920,
			y: 0,
			width: 2560,
			height: 1440,
		};
		assert_eq!(Region::from_id(region.id()), Some(region));
		assert_ne!(region.id(), 0);
	}

	#[test]
	fn empty_region_is_rejected() {
		assert_eq!(Region::from_id(0), None);
		assert_eq!(Region::from_id(1 << 16), None);
	}

	#[test]
	fn long_names_are_cut_on_a_char_boundary() {
		let name = bounded_name("é".repeat(200));
		assert!(name.len() <= MAX_NAME_BYTES);
		assert!(name.chars().all(|c| c == 'é'));
	}
}
