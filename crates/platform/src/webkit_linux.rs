//! GTK 4 and WebKitGTK, mapped by the first login or verification window.
//!
//! Linking the two libraries maps about 150 more at every start and relocates them, which costs
//! tens of megabytes and startup time for a window most launches never open. `gtk4` and `webkit6`
//! call plain C symbols, so this module defines the ones Serein uses as jumps through a table
//! that [`load`] fills. Nothing then refers to the shared libraries themselves, and the linker's
//! `--as-needed` leaves them out of the executable.
//!
//! A binding used for the first time still links: the linker takes the missing symbol from the
//! library, which brings the dependency back. `cargo xtask package` fails on that; add the symbol
//! to the list below. Other architectures link the libraries as usual.

/// The loader error, for the log, when the libraries are not installed or are too old.
pub(crate) fn load() -> Result<(), String> {
	#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
	return table::load();
	#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
	Ok(())
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[allow(unsafe_code)]
mod table {
	use std::ffi::{CStr, c_void};
	use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

	/// Depends on the matching GTK, JavaScriptCore and libsoup, so its handle finds every symbol.
	const LIBRARY: &str = "libwebkitgtk-6.0.so.4";

	#[cfg(target_arch = "x86_64")]
	macro_rules! jump {
		($name:ident) => {
			concat!(
				"endbr64\njmp qword ptr [rip + serein_webkit_",
				stringify!($name),
				"]\n"
			)
		};
	}
	// x16 is the register the ABI leaves to such linker stubs.
	#[cfg(target_arch = "aarch64")]
	macro_rules! jump {
		($name:ident) => {
			concat!(
				"hint #34\nadrp x16, serein_webkit_",
				stringify!($name),
				"\nldr x16, [x16, :lo12:serein_webkit_",
				stringify!($name),
				"]\nbr x16\n"
			)
		};
	}

	macro_rules! symbols {
		($($name:ident)*) => {
			/// In the order of the slots below.
			const NAMES: &[&str] = &[$(concat!(stringify!($name), "\0")),*];
			// Hidden, so the libraries keep resolving these names to their own definitions.
			std::arch::global_asm!(
				".pushsection .bss.serein_webkit,\"aw\",@nobits",
				".balign 8",
				".hidden serein_webkit_slots",
				".globl serein_webkit_slots",
				"serein_webkit_slots:",
				$(concat!("serein_webkit_", stringify!($name), ": .skip 8"),)*
				".popsection",
				".pushsection .text.serein_webkit,\"ax\",@progbits",
				$(concat!(
					".balign 16\n.globl ", stringify!($name),
					"\n.hidden ", stringify!($name),
					"\n.type ", stringify!($name), ", @function\n",
					stringify!($name), ":\n",
					jump!($name),
					".size ", stringify!($name), ", . - ", stringify!($name)
				),)*
				".popsection",
			);
			unsafe extern "C" {
				#[link_name = "serein_webkit_slots"]
				static SLOTS: [AtomicPtr<c_void>; NAMES.len()];
			}
		};
	}

	symbols! {
		gdk_display_flush
		gtk_init_check
		gtk_is_initialized
		gtk_widget_get_display
		gtk_widget_get_type
		gtk_widget_set_hexpand
		gtk_widget_set_vexpand
		gtk_window_close
		gtk_window_destroy
		gtk_window_get_type
		gtk_window_present
		gtk_window_set_child
		jsc_value_is_boolean
		jsc_value_is_string
		jsc_value_to_boolean
		jsc_value_to_string
		soup_message_headers_get_one
		soup_message_headers_ref
		soup_message_headers_unref
		webkit_authentication_request_cancel
		webkit_download_cancel
		webkit_file_chooser_request_cancel
		webkit_navigation_action_copy
		webkit_navigation_action_free
		webkit_navigation_action_get_request
		webkit_navigation_policy_decision_get_navigation_action
		webkit_navigation_policy_decision_get_type
		webkit_network_proxy_settings_free
		webkit_network_proxy_settings_new
		webkit_network_session_get_type
		webkit_network_session_new_ephemeral
		webkit_network_session_set_persistent_credential_storage_enabled
		webkit_network_session_set_proxy_settings
		webkit_network_session_set_tls_errors_policy
		webkit_permission_request_allow
		webkit_permission_request_deny
		webkit_permission_state_query_finish
		webkit_policy_decision_ignore
		webkit_policy_decision_use
		webkit_response_policy_decision_get_request
		webkit_response_policy_decision_get_type
		webkit_response_policy_decision_is_main_frame_main_resource
		webkit_response_policy_decision_is_mime_type_supported
		webkit_settings_get_type
		webkit_settings_new
		webkit_settings_set_allow_file_access_from_file_urls
		webkit_settings_set_allow_modal_dialogs
		webkit_settings_set_allow_top_navigation_to_data_urls
		webkit_settings_set_allow_universal_access_from_file_urls
		webkit_settings_set_enable_developer_extras
		webkit_settings_set_enable_media
		webkit_settings_set_enable_media_stream
		webkit_settings_set_enable_webaudio
		webkit_settings_set_enable_webrtc
		webkit_settings_set_enable_write_console_messages_to_stdout
		webkit_settings_set_hardware_acceleration_policy
		webkit_settings_set_javascript_can_access_clipboard
		webkit_settings_set_javascript_can_open_windows_automatically
		webkit_settings_set_user_agent
		webkit_uri_request_get_http_headers
		webkit_uri_request_get_uri
		webkit_user_content_manager_add_script
		webkit_user_content_manager_get_type
		webkit_user_content_manager_new
		webkit_user_content_manager_register_script_message_handler
		webkit_user_content_manager_remove_all_scripts
		webkit_user_content_manager_unregister_script_message_handler
		webkit_user_script_new
		webkit_user_script_unref
		webkit_web_view_evaluate_javascript
		webkit_web_view_evaluate_javascript_finish
		webkit_web_view_get_type
		webkit_web_view_get_uri
		webkit_web_view_load_html
		webkit_web_view_load_uri
		webkit_web_view_stop_loading
		webkit_web_view_terminate_web_process
		webkit_website_data_access_permission_request_get_current_domain
		webkit_website_data_access_permission_request_get_requesting_domain
		webkit_website_data_access_permission_request_get_type
	}

	pub(super) fn load() -> Result<(), String> {
		// Only success is kept, so a library installed meanwhile is found by the next window.
		static LOADED: AtomicBool = AtomicBool::new(false);
		if LOADED.load(Ordering::Acquire) {
			return Ok(());
		}
		// SAFETY: this maps the distribution's own toolkit, whose initializers are the ones
		// the dynamic loader ran at startup when it was linked.
		let library = unsafe { libloading::os::unix::Library::new(LIBRARY) }
			.map_err(|error| error.to_string())?;
		// GLib types registered by the libraries can never be unloaded.
		let library = std::mem::ManuallyDrop::new(library);
		// Resolve everything before publishing anything: a table with gaps would crash later.
		let mut found = [std::ptr::null_mut(); NAMES.len()];
		for (name, slot) in NAMES.iter().zip(&mut found) {
			let name =
				CStr::from_bytes_with_nul(name.as_bytes()).map_err(|error| error.to_string())?;
			// SAFETY: the symbol is only stored here; its signature is the binding's.
			*slot = unsafe { library.get::<*mut c_void>(name.to_bytes_with_nul()) }
				.map_err(|error| error.to_string())?
				.into_raw();
		}
		// SAFETY: the assembly above reserves one zeroed pointer per name.
		let slots = unsafe { &SLOTS };
		for (slot, symbol) in slots.iter().zip(found) {
			slot.store(symbol, Ordering::Release);
		}
		LOADED.store(true, Ordering::Release);
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	#[test]
	fn jumps_reach_the_library_function_of_the_same_name() {
		use webkit6::glib::{prelude::StaticType, types::Type};
		super::load().expect("installed WebKitGTK");
		// First and last entries of the list besides one from the middle; a shifted table would
		// return another function's result. None of them needs a display.
		let names = [
			gtk4::Window::static_type(),
			webkit6::Settings::static_type(),
			webkit6::WebView::static_type(),
		]
		.map(Type::name);
		assert_eq!(names, ["GtkWindow", "WebKitSettings", "WebKitWebView"]);
	}
}
