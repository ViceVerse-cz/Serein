//! Native background blur; transparency itself remains owned by winit/eframe.
use std::sync::Arc;
use winit::window::Window;

#[cfg(target_os = "windows")]
mod dwm;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(target_os = "linux")]
pub use wayland::unmap;
#[cfg(target_os = "linux")]
mod x11;

/// Whether Windows visual styles are on. With them off (the classic look) native windows are
/// square, so Serein's window should not ask DWM for rounded corners either.
#[cfg(target_os = "windows")]
pub fn visual_styles() -> bool {
	dwm::visual_styles()
}

pub struct Blur {
	#[cfg(target_os = "linux")]
	wayland: Option<wayland::Blur>,
	#[cfg(target_os = "macos")]
	macos: Option<macos::Blur>,
	native_enabled: bool,
	#[cfg(target_os = "windows")]
	decorated: bool,
	#[cfg(target_os = "windows")]
	surface_cleared: bool,
	#[cfg(target_os = "windows")]
	frame_requested: bool,
	// Keep the native display and surface alive until the protocol objects are dropped.
	window: Arc<Window>,
}

impl Blur {
	/// Initialize once on the window thread, before rendering starts.
	pub fn new(window: Arc<Window>) -> Self {
		Self {
			#[cfg(target_os = "linux")]
			wayland: wayland::Blur::new(&window),
			#[cfg(target_os = "macos")]
			macos: macos::Blur::new(&window),
			native_enabled: false,
			#[cfg(target_os = "windows")]
			decorated: window.is_decorated(),
			#[cfg(target_os = "windows")]
			surface_cleared: false,
			#[cfg(target_os = "windows")]
			frame_requested: false,
			window,
		}
	}

	/// Linux Wayland: keep the blur inside a rounded window of `[width, height, radius]`
	/// surface-local pixels, or `None` for the whole surface. Applied by the next `set_enabled`.
	pub fn set_rounded_shape(&mut self, shape: Option<[i32; 3]>) {
		#[cfg(target_os = "linux")]
		if let Some(wayland) = &mut self.wayland {
			wayland.set_shape(shape);
		}
		#[cfg(not(target_os = "linux"))]
		let _ = shape;
	}

	/// Windows: once the window is on screen, drop the opaque pixels its startup left beneath the
	/// swapchain. GDI cannot draw to a hidden window, so call this every frame. True asks, once, for
	/// the frame after the one that shows the window.
	pub fn clear_surface(&mut self) -> bool {
		#[cfg(target_os = "windows")]
		if !self.surface_cleared {
			// A window kept in the tray or minimized retries when its restore draws a frame.
			if self.window.is_visible() != Some(true) || self.window.is_minimized() == Some(true) {
				return !std::mem::replace(&mut self.frame_requested, true);
			}
			self.surface_cleared = true;
			if let Err(error) = dwm::clear_gdi_surface(&self.window) {
				eprintln!("Window transparency: {error}");
			}
		}
		false
	}

	pub fn set_enabled(&mut self, enabled: bool) {
		#[cfg(target_os = "linux")]
		let enabled = if let Some(wayland) = &mut self.wayland {
			// Prefer the standard protocol; retain winit's KDE fallback without stacking effects.
			let supported = wayland.set_enabled(enabled);
			enabled && !supported
		} else {
			enabled
		};
		let unchanged = enabled == self.native_enabled;
		#[cfg(target_os = "windows")]
		let unchanged = unchanged && self.decorated == self.window.is_decorated();
		if unchanged {
			return;
		}
		self.native_enabled = enabled;
		#[cfg(target_os = "windows")]
		{
			use winit::platform::windows::{BackdropType, WindowExtWindows};
			self.decorated = self.window.is_decorated();
			if let Err(error) = dwm::extend_frame(&self.window, enabled) {
				eprintln!("Window blur: {error}");
			}
			self.window.set_system_backdrop(if enabled {
				BackdropType::TransientWindow
			} else {
				BackdropType::None
			});
		}
		#[cfg(target_os = "linux")]
		{
			use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
			if matches!(
				self.window.window_handle().map(|h| h.as_raw()),
				Ok(RawWindowHandle::Xlib(_))
			) {
				if let Err(error) = x11::set_blur(&self.window, enabled) {
					eprintln!("Window blur: {error}");
				}
			} else {
				self.window.set_blur(enabled);
			}
		}
		#[cfg(target_os = "macos")]
		if let Some(macos) = &self.macos {
			macos.set_enabled(enabled);
		} else {
			self.window.set_blur(enabled);
		}
		#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
		self.window.set_blur(enabled);
	}
}
