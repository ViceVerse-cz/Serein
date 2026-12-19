//! XDG activation for the existing window.
//!
//! Wayland has no client request to unminimize, raise or focus a surface. GNOME's
//! notification service sends an `ActivationToken` with a notification click; applying it
//! through `xdg-activation-v1` is the supported way to ask the compositor to activate the
//! window. winit's Wayland backend treats `set_visible`, `set_minimized(false)` and
//! `focus_window` as no-ops, so the token is applied to the surface winit already owns.
#![allow(unsafe_code)]

#[cfg(target_os = "linux")]
mod wayland {
	use wayland_client::{
		Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
		protocol::{wl_registry, wl_surface},
	};
	use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;
	use winit::raw_window_handle::{
		HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
	};

	/// A borrowed xdg-activation binding for the main window. It retains the window so the
	/// borrowed display and surface cannot be destroyed while any clone is usable; proxies
	/// are declared before the owner and drop first.
	#[derive(Clone)]
	pub struct Activation {
		connection: Connection,
		activation: XdgActivationV1,
		surface: wl_surface::WlSurface,
		_window: std::sync::Arc<winit::window::Window>,
	}

	#[derive(Default)]
	struct State {
		activation: Option<XdgActivationV1>,
	}

	impl Activation {
		/// `None` on X11, or when the compositor does not advertise xdg-activation. The
		/// returned handle keeps `window` alive for as long as any clone exists.
		pub fn detect(window: &std::sync::Arc<winit::window::Window>) -> Option<Self> {
			let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else {
				return None;
			};
			let RawWindowHandle::Wayland(handle) = window.window_handle().ok()?.as_raw() else {
				return None;
			};
			// SAFETY: the handle retains `window`, so the foreign display and its surface
			// stay alive until the proxies are dropped.
			let backend = unsafe {
				wayland_backend::sys::client::Backend::from_foreign_display(
					display.display.as_ptr().cast(),
				)
			};
			let connection = Connection::from_backend(backend);
			let mut queue = connection.new_event_queue();
			let _registry = connection.display().get_registry(&queue.handle(), ());
			let mut state = State::default();
			queue.roundtrip(&mut state).ok()?;
			// SAFETY: the surface is live and owned by the winit window; this only wraps it
			// so xdg-activation can name it.
			let id = unsafe {
				wayland_backend::sys::client::ObjectId::from_ptr(
					wl_surface::WlSurface::interface(),
					handle.surface.as_ptr().cast(),
				)
			}
			.ok()?;
			let surface = wl_surface::WlSurface::from_id(&connection, id).ok()?;
			Some(Self {
				connection,
				activation: state.activation?,
				surface,
				_window: std::sync::Arc::clone(window),
			})
		}

		/// Asks the compositor to unminimize, raise and focus the window. Tokens are
		/// single-use; an expired token is ignored by the compositor.
		pub fn activate(&self, token: &str) {
			if token.is_empty() {
				return;
			}
			self.activation.activate(token.to_owned(), &self.surface);
			let _ = self.connection.flush();
		}
	}

	impl Dispatch<wl_registry::WlRegistry, ()> for State {
		fn event(
			state: &mut Self,
			registry: &wl_registry::WlRegistry,
			event: wl_registry::Event,
			_: &(),
			_: &Connection,
			queue: &QueueHandle<Self>,
		) {
			if let wl_registry::Event::Global {
				name,
				interface,
				version,
			} = event
				&& interface == "xdg_activation_v1"
				&& version >= 1
				&& state.activation.is_none()
			{
				state.activation = Some(registry.bind(name, 1, queue, ()));
			}
		}
	}
	delegate_noop!(State: ignore XdgActivationV1);
	delegate_noop!(State: ignore wl_surface::WlSurface);
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone)]
pub struct Activation;

#[cfg(not(target_os = "linux"))]
impl Activation {
	pub fn detect(_: &std::sync::Arc<winit::window::Window>) -> Option<Self> {
		None
	}
	pub fn activate(&self, _: &str) {}
}

#[cfg(target_os = "linux")]
pub use wayland::Activation;
