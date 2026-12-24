//! macOS App Translocation: recover the bundle a quarantined app was launched from.
//!
//! LaunchServices copies a newly downloaded, quarantined app that was never moved
//! by Finder into a read-only, randomized mount (`.../AppTranslocation/...`) and
//! runs that copy, even when another copy of the bundle sits in `/Applications`.
//! The running copy's executable path therefore cannot identify the installed
//! bundle an updater must replace. Launching straight from a mounted disk
//! image (`/Volumes/...`) is separate: there is no writable original to
//! recover, so [`on_disk_image`] lets callers say so instead.
//!
//! The Security framework exposes the original location of a translocated
//! bundle through `SecTranslocateCreateOriginalPathForURL`. That symbol has no
//! public header to link against, so it is resolved at runtime, as other
//! native macOS applications do. Every failure path returns `None`; callers
//! must not guess a path from string surgery.
use std::path::{Path, PathBuf};

/// Where a translocated bundle came from, and why not when it cannot be used.
#[derive(Debug, PartialEq)]
pub enum Original {
	/// The validated original bundle to update in place.
	Bundle(PathBuf),
	/// The original sits on a mounted disk image, which cannot be replaced.
	OnDiskImage,
	/// No usable original: not translocated, unanswerable, or implausible.
	Unavailable,
}

/// The original (non-translocated) bundle path for the translocated bundle
/// `running`, when macOS reports where it was launched from.
///
/// A disk-image original is reported distinctly ([`Original::OnDiskImage`])
/// so callers can give eject-and-drag guidance instead of generic recovery
/// text. Every other unusable answer is [`Original::Unavailable`]: not
/// translocated, unanswerable, or not a plausible bundle for the running
/// executable (named `<bundle>.app`, not itself translocated, same
/// `Contents/MacOS/<exe>` file). `exe_name` is the running executable's
/// file name.
pub fn original_bundle(running: &Path, exe_name: &std::ffi::OsStr) -> Original {
	let Some(original) = translocated_original(running) else {
		return Original::Unavailable;
	};
	if on_disk_image(&original) {
		return Original::OnDiskImage;
	}
	match validate_original(&original, exe_name) {
		Some(path) => Original::Bundle(path),
		None => Original::Unavailable,
	}
}

/// Returns `Some(original)` only when `original` could be the bundle the
/// running executable (`exe_name` inside `Contents/MacOS/`) was copied from.
fn validate_original(original: &Path, exe_name: &std::ffi::OsStr) -> Option<PathBuf> {
	if on_disk_image(original)
		|| original
			.components()
			.any(|c| c.as_os_str() == "AppTranslocation")
		|| !matches!(original.extension().and_then(|e| e.to_str()), Some(ext) if ext.eq_ignore_ascii_case("app"))
		|| !original.join("Contents/MacOS").join(exe_name).is_file()
	{
		return None;
	}
	Some(original.to_owned())
}

/// Whether `running` sits on a mounted disk image (`/Volumes`), where the
/// bundle cannot be replaced in place. A translocated launch is recoverable
/// through [`original_bundle`]; a disk-image launch has no writable original
/// at the mount point, so callers must ask the user to install first.
pub fn on_disk_image(running: &Path) -> bool {
	running.starts_with("/Volumes")
}

/// Asks the Security framework where a translocated bundle came from.
///
/// The framework is loaded dynamically: `SecTranslocateIsTranslocatedURL` and
/// `SecTranslocateCreateOriginalPathForURL` are private symbols with no public
/// header to link against. All pointers are null-checked, the returned URL is
/// owned by `CFRetained` and released on drop, and the framework handle is
/// closed after the calls return.
#[allow(unsafe_code)]
fn translocated_original(running: &Path) -> Option<PathBuf> {
	use objc2_core_foundation::{CFRetained, CFURL};
	use std::ffi::{CString, c_char, c_void};
	use std::ptr::null_mut;

	type IsTranslocated =
		unsafe extern "C-unwind" fn(*const CFURL, *mut bool, *mut std::ffi::c_void) -> bool;
	type CreateOriginal =
		unsafe extern "C-unwind" fn(*const CFURL, *mut std::ffi::c_void) -> *const CFURL;

	unsafe extern "C" {
		fn dlopen(filename: *const c_char, flag: i32) -> *mut c_void;
		fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
		fn dlclose(handle: *mut c_void) -> i32;
	}
	const RTLD_LAZY: i32 = 1;

	let url = CFURL::from_directory_path(running)?;
	let framework = CString::new("/System/Library/Frameworks/Security.framework/Security").ok()?;
	// SAFETY: `framework` is a NUL-terminated string owned for the call.
	let library = unsafe { dlopen(framework.as_ptr(), RTLD_LAZY) };
	if library.is_null() {
		return None;
	}
	let result = (|| {
		let is_name = CString::new("SecTranslocateIsTranslocatedURL").ok()?;
		let create_name = CString::new("SecTranslocateCreateOriginalPathForURL").ok()?;
		// SAFETY: both symbol names are NUL-terminated constants owned for the call.
		let is_ptr = unsafe { dlsym(library, is_name.as_ptr()) };
		let create_ptr = unsafe { dlsym(library, create_name.as_ptr()) };
		if is_ptr.is_null() || create_ptr.is_null() {
			return None;
		}
		// SAFETY: the symbols were just resolved from the Security framework and
		// are only called with a live CFURL and a valid bool out-parameter while
		// the framework stays loaded.
		let is_translocated: IsTranslocated = unsafe { std::mem::transmute(is_ptr) };
		let create_original: CreateOriginal = unsafe { std::mem::transmute(create_ptr) };
		let mut translocated = false;
		if !unsafe { is_translocated(&*url, &mut translocated, null_mut()) } || !translocated {
			return None;
		}
		let original = unsafe { create_original(&*url, null_mut()) };
		if original.is_null() {
			return None;
		}
		// SAFETY: the returned URL follows the Create rule; CFRetained takes ownership.
		let original =
			unsafe { CFRetained::from_raw(std::ptr::NonNull::new(original.cast_mut())?) };
		original.to_file_path()
	})();
	// SAFETY: `library` came from dlopen above and is closed exactly once here.
	unsafe { dlclose(library) };
	result
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::ffi::OsStr;

	#[cfg(target_os = "macos")]
	#[test]
	fn original_must_keep_bundle_layout_and_exist() {
		let root = std::env::temp_dir().join(format!("serein-transloc-{}", std::process::id()));
		let _ = std::fs::remove_dir_all(&root);
		let original = root.join("Serein.app");
		let exe = original.join("Contents/MacOS/serein");
		std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
		std::fs::write(&exe, b"synthetic").unwrap();
		assert_eq!(
			validate_original(&original, OsStr::new("serein")),
			Some(original.clone())
		);
		// A same-named answer outside a bundle, a missing bundle, and a
		// translocated answer are all rejected rather than trusted.
		assert_eq!(
			validate_original(&root.join("elsewhere"), OsStr::new("serein")),
			None
		);
		assert_eq!(
			validate_original(&root.join("Missing.app"), OsStr::new("serein")),
			None
		);
		let translocated = root.join("AppTranslocation/x/Serein.app");
		let translocated_exe = translocated.join("Contents/MacOS/serein");
		std::fs::create_dir_all(translocated_exe.parent().unwrap()).unwrap();
		std::fs::write(&translocated_exe, b"synthetic").unwrap();
		assert_eq!(validate_original(&translocated, OsStr::new("serein")), None);
		let _ = std::fs::remove_dir_all(&root);
	}

	#[test]
	fn disk_image_detection_is_path_based() {
		assert!(on_disk_image(Path::new("/Volumes/Serein/Serein.app")));
		assert!(!on_disk_image(Path::new("/Applications/Serein.app")));
		assert!(!on_disk_image(Path::new(
			"/private/var/folders/AppTranslocation/x/Serein.app"
		)));
	}
}
