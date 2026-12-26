//! Keeps the Vulkan loader from mapping Mesa drivers whose hardware is not in this computer.
//!
//! Distributions install a driver for every GPU, and the loader maps each one to ask for devices.
//! Some pull in LLVM, so one Vulkan instance costs tens of megabytes for drivers that find
//! nothing. The loader reads `VK_LOADER_DRIVERS_DISABLE` (since 1.3.234) when an instance is
//! created; [`skip_absent_hardware`] sets it at startup and [`restore`] removes it again.

/// Set by the person or their distribution to choose drivers; Serein then changes nothing.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const CHOICES: [&str; 5] = [
	DISABLE,
	"VK_LOADER_DRIVERS_SELECT",
	"VK_DRIVER_FILES",
	"VK_ICD_FILENAMES",
	"VK_ADD_DRIVER_FILES",
];
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const DISABLE: &str = "VK_LOADER_DRIVERS_DISABLE";
#[cfg(all(target_os = "linux", target_env = "gnu"))]
static LIMITED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Mesa's manifest names, and the kernel drivers that each one works with.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
const MESA: [(&str, &[&str]); 12] = [
	("radeon_icd", &["amdgpu", "radeon"]),
	("intel_icd", &["i915", "xe"]),
	("intel_hasvk_icd", &["i915"]),
	("nouveau_icd", &["nouveau", "nova"]),
	("asahi_icd", &["asahi"]),
	("freedreno_icd", &["msm"]),
	("panfrost_icd", &["panfrost", "panthor"]),
	("broadcom_icd", &["v3d", "vc4"]),
	("powervr_mesa_icd", &["powervr"]),
	// Virtual machines and WSL, then the software rasterizer.
	("gfxstream_vk_icd", &[]),
	("dzn_icd", &[]),
	("lvp_icd", &[]),
];

/// The filter for these kernel drivers, or `None` when any of them is unknown. A virtual GPU is
/// left unknown on purpose: the driver of the host's hardware can reach it.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn absent(present: &[String]) -> Option<String> {
	let known = |driver: &String| {
		driver == "nvidia" || MESA.iter().any(|(_, kernel)| kernel.contains(&&**driver))
	};
	if present.is_empty() || !present.iter().all(known) {
		return None;
	}
	let absent = MESA
		.iter()
		.filter(|(_, kernel)| !present.iter().any(|driver| kernel.contains(&&**driver)))
		.map(|(manifest, _)| format!("{manifest}*"))
		.collect::<Vec<_>>();
	Some(absent.join(","))
}

/// The kernel driver of each GPU that can render.
#[cfg(target_os = "linux")]
fn present() -> Vec<String> {
	let Ok(nodes) = std::fs::read_dir("/sys/class/drm") else {
		return Vec::new();
	};
	nodes
		.flatten()
		.filter(|node| node.file_name().to_string_lossy().starts_with("renderD"))
		.map(|node| {
			std::fs::read_link(node.path().join("device/driver"))
				.ok()
				.and_then(|driver| Some(driver.file_name()?.to_str()?.to_owned()))
				// Counts as an unknown driver.
				.unwrap_or_default()
		})
		.take(64)
		.collect()
}

/// How many GPUs can render, or 0 when the system does not tell.
pub fn gpu_count() -> usize {
	#[cfg(target_os = "linux")]
	return present().len();
	#[cfg(not(target_os = "linux"))]
	0
}

/// Call at the start of `main`, before any other thread exists.
#[allow(unsafe_code)]
pub fn skip_absent_hardware() {
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	{
		if CHOICES.iter().any(|name| std::env::var_os(name).is_some()) {
			return;
		}
		if let Some(filter) = absent(&present()) {
			// SAFETY: the caller guarantees that no other thread reads the environment.
			unsafe { std::env::set_var(DISABLE, filter) };
			LIMITED.store(true, std::sync::atomic::Ordering::Relaxed);
		}
	}
}

/// Makes every driver available again, for a second attempt and for programs Serein starts.
#[allow(unsafe_code)]
pub fn restore() {
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	if LIMITED.swap(false, std::sync::atomic::Ordering::Relaxed) {
		// SAFETY: std locks the environment against other Rust code. C code may read it at the
		// same time: glibc's unsetenv moves later entries of the array down by one pointer and
		// frees nothing, so a concurrent getenv sees valid strings and at worst misses one.
		unsafe { std::env::remove_var(DISABLE) };
	}
}

#[cfg(test)]
mod tests {
	use super::absent;

	fn skipped(present: &[&str]) -> Option<Vec<String>> {
		let present = present
			.iter()
			.map(|&name| name.to_owned())
			.collect::<Vec<_>>();
		Some(absent(&present)?.split(',').map(str::to_owned).collect())
	}

	#[test]
	fn drivers_are_skipped_only_when_all_hardware_is_known() {
		let hybrid = skipped(&["i915", "nvidia"]).unwrap();
		assert!(hybrid.contains(&"radeon_icd*".into()) && hybrid.contains(&"lvp_icd*".into()));
		assert!(!hybrid.iter().any(|name| name.starts_with("intel")));
		assert!(
			!skipped(&["amdgpu"])
				.unwrap()
				.contains(&"radeon_icd*".into())
		);
		// No GPU needs the software rasterizer; a virtual or new one may use any driver.
		for present in [&[][..], &["virtio_gpu"], &["amdgpu", "brand_new"], &[""]] {
			assert_eq!(skipped(present), None);
		}
	}
}
