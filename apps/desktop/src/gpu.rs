//! GPU adapter selection and device configuration for the window surface.
//!
//! wgpu's `LowPower` hint ranks the integrated GPU above the discrete one on every platform,
//! but the display is usually wired to the discrete card. On Wayland that combination fails
//! outright: the compositor cannot import buffers from a GPU that drives no output, which
//! surfaces as `importing the supplied dmabufs failed` and then a panic inside `egui-wgpu`
//! (`The surface isn't supported by this adapter`). Rank the adapters that can actually
//! present instead, ordered by the device preference, so a preference can never pick a
//! device the window cannot use. A saved graphics API takes priority among presentable
//! adapters; the automatic candidates remain available if that API loses its driver.

use eframe::wgpu;
use model::{GpuPreference, GraphicsApi};

/// Apply rendering preferences while preserving eframe's device requirements.
///
/// On Linux and Windows every backend of an instance maps its drivers (Mesa's Gallium/LLVM or a
/// Windows OpenGL ICD). Start with the backend that normally wins and load the others only when
/// it cannot draw the window with a suitable hardware GPU.
pub fn setup(
	preference: GpuPreference,
	api: GraphicsApi,
	transparency: bool,
) -> eframe::egui_wgpu::WgpuSetupCreateNew {
	let mut setup = complete_setup(preference, api, transparency);
	let Some(first) = first_backend(
		api,
		wgpu::Backends::from_env(),
		setup.instance_descriptor.backends,
	) else {
		// Without a second attempt this one must see every driver, the software one included.
		platform::vulkan_drivers::restore();
		return setup;
	};
	setup.instance_descriptor.backends = first.into();
	setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, surface| {
		let adapter = best(preference, None, adapters, surface)
			.ok_or_else(|| format!("no {first:?} adapter can draw this window"))?;
		let info = adapter.get_info();
		let gpus = if first == wgpu::Backend::Dx12 {
			1
		} else {
			platform::vulkan_drivers::gpu_count()
		};
		if !settles(
			&info,
			prefer_integrated(preference),
			api != GraphicsApi::Automatic,
			gpus,
		) {
			return Err(format!("{} may not be the best adapter", describe(&info)));
		}
		eprintln!("[Serein] GPU adapter: {}", describe(&info));
		Ok(adapter)
	}));
	setup.fallback = Some(std::sync::Arc::new(move || {
		platform::vulkan_drivers::restore();
		complete_setup(preference, api, transparency)
	}));
	setup
}

/// The one backend to try alone, if the others only serve as its fallback.
fn first_backend(
	api: GraphicsApi,
	environment: Option<wgpu::Backends>,
	candidates: wgpu::Backends,
) -> Option<wgpu::Backend> {
	if !cfg!(any(target_os = "linux", target_os = "windows")) || environment.is_some() {
		return None;
	}
	let default_backend = if cfg!(target_os = "windows") {
		wgpu::Backend::Dx12
	} else {
		wgpu::Backend::Vulkan
	};
	let first = backend(api).unwrap_or(default_backend);
	(candidates.contains(first.into()) && candidates != first.into()).then_some(first)
}

/// Whether no adapter of the backends left out could rank above `info`, the best one of the
/// first backend. Another GPU that only OpenGL drives might, unless it is the chosen API.
fn settles(
	info: &wgpu::AdapterInfo,
	prefer_integrated: bool,
	chosen_api: bool,
	gpus: usize,
) -> bool {
	!software(info) && (chosen_api || gpus == 1 || rank(info, prefer_integrated).1 == 0)
}

/// Every backend this platform supports, ranked by [`select`].
fn complete_setup(
	preference: GpuPreference,
	api: GraphicsApi,
	_transparency: bool,
) -> eframe::egui_wgpu::WgpuSetupCreateNew {
	let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
	let environment = wgpu::Backends::from_env();
	let (backends, preferred) =
		backend_policy(api, environment, wgpu::Instance::enabled_backend_features());
	if api != GraphicsApi::Automatic && environment.is_none() && preferred.is_none() {
		eprintln!(
			"[Serein] Preferred graphics API {} is unsupported by this build; using Automatic",
			api.label()
		);
	}
	setup.instance_descriptor.backends = backends;
	#[cfg(target_os = "windows")]
	if _transparency && wgpu::Dx12SwapchainKind::from_env().is_none() {
		// Only DirectComposition swapchains carry alpha to the Windows desktop.
		setup
			.instance_descriptor
			.backend_options
			.dx12
			.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
	}
	setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters, surface| {
		select(preference, preferred, adapters, surface)
	}));
	let device_descriptor = setup.device_descriptor;
	setup.device_descriptor = std::sync::Arc::new(move |adapter| {
		// The drivers are loaded; programs Serein starts must see all of them.
		platform::vulkan_drivers::restore();
		let mut descriptor = device_descriptor(adapter);
		configure_memory(adapter.get_info().backend, &mut descriptor);
		descriptor
	});
	setup
}

fn backend(api: GraphicsApi) -> Option<wgpu::Backend> {
	match api {
		GraphicsApi::Automatic => None,
		GraphicsApi::Vulkan => Some(wgpu::Backend::Vulkan),
		GraphicsApi::DirectX12 => Some(wgpu::Backend::Dx12),
		GraphicsApi::Metal => Some(wgpu::Backend::Metal),
		GraphicsApi::OpenGl => Some(wgpu::Backend::Gl),
	}
}

/// List platform/build support without initializing drivers, particularly Intel Vulkan on Windows.
pub fn available_apis() -> Vec<GraphicsApi> {
	let enabled = wgpu::Instance::enabled_backend_features();
	GraphicsApi::ALL
		.into_iter()
		.filter(|api| backend(*api).is_none_or(|backend| enabled.contains(backend.into())))
		.collect()
}

fn backend_policy(
	api: GraphicsApi,
	environment: Option<wgpu::Backends>,
	enabled: wgpu::Backends,
) -> (wgpu::Backends, Option<wgpu::Backend>) {
	if let Some(backends) = environment {
		return (backends, None);
	}
	// Preserve automatic startup policy; Vulkan on Windows requires an explicit opt-in.
	let defaults = if cfg!(target_os = "windows") {
		wgpu::Backends::DX12 | wgpu::Backends::GL
	} else {
		wgpu::Backends::PRIMARY | wgpu::Backends::GL
	} & enabled;
	let preferred = backend(api).filter(|backend| enabled.contains((*backend).into()));
	// Keep the normal candidates as a recovery path if a saved API loses its driver or surface.
	(
		defaults | preferred.map_or(wgpu::Backends::empty(), Into::into),
		preferred,
	)
}

fn selection_rank(
	info: &wgpu::AdapterInfo,
	prefer_integrated: bool,
	preferred: Option<wgpu::Backend>,
) -> (u8, (u8, u8, u8)) {
	(
		u8::from(preferred.is_some_and(|backend| info.backend != backend)),
		rank(info, prefer_integrated),
	)
}

/// Caps the DX12 shader-visible CBV/SRV/UAV descriptor heap; egui needs far fewer than 1M slots.
const DX12_MAX_NON_SAMPLER_BINDINGS: u32 = 16_384;

fn configure_memory(backend: wgpu::Backend, descriptor: &mut wgpu::DeviceDescriptor<'_>) {
	if matches!(backend, wgpu::Backend::Dx12 | wgpu::Backend::Vulkan) {
		// Smaller allocation blocks, not a cap on texture sizes or total memory.
		// On integrated GPUs Vulkan device memory is backed directly by system RAM.
		descriptor.memory_hints = wgpu::MemoryHints::MemoryUsage;
	}
	if backend == wgpu::Backend::Dx12 {
		descriptor.required_limits.max_non_sampler_bindings = descriptor
			.required_limits
			.max_non_sampler_bindings
			.min(DX12_MAX_NON_SAMPLER_BINDINGS);
	}
}

/// Software rasterizers report themselves as either a CPU device or a well-known adapter name.
/// Windows falls back to WARP ("Microsoft Basic Render Driver") for DX12 on hardware that
/// predates it, which draws the whole client on the CPU; the same GPU presents through OpenGL.
fn software(info: &wgpu::AdapterInfo) -> bool {
	const NAMES: [&str; 5] = [
		"microsoft basic render",
		"llvmpipe",
		"swiftshader",
		"software adapter",
		"software rasterizer",
	];
	info.device_type == wgpu::DeviceType::Cpu || {
		let name = info.name.to_ascii_lowercase();
		NAMES.iter().any(|known| name.contains(known))
	}
}

/// Sort key for an adapter; lower is better.
fn rank(info: &wgpu::AdapterInfo, prefer_integrated: bool) -> (u8, u8, u8) {
	let device = match info.device_type {
		wgpu::DeviceType::DiscreteGpu => u8::from(prefer_integrated),
		wgpu::DeviceType::IntegratedGpu => u8::from(!prefer_integrated),
		wgpu::DeviceType::VirtualGpu => 2,
		wgpu::DeviceType::Other => 3,
		wgpu::DeviceType::Cpu => 4,
	};
	// The GL backend is the compatibility fallback; native APIs present far better.
	let backend = u8::from(info.backend == wgpu::Backend::Gl);
	// Only after a real GPU: a software rasterizer is slower however it presents.
	(u8::from(software(info)), device, backend)
}

/// Whether the saved preference asks for the integrated GPU.
fn prefer_integrated(preference: GpuPreference) -> bool {
	match preference {
		GpuPreference::PowerSaving => true,
		GpuPreference::HighPerformance => false,
		// On Windows laptops, prefer the integrated GPU for a 2D chat client unless overridden.
		GpuPreference::Automatic => match wgpu::PowerPreference::from_env() {
			Some(wgpu::PowerPreference::LowPower) => true,
			Some(wgpu::PowerPreference::HighPerformance) => false,
			_ => cfg!(target_os = "windows"),
		},
	}
}

/// Describes an adapter for settings and bug reports.
pub fn describe(info: &wgpu::AdapterInfo) -> String {
	format!("{} ({:?})", info.name, info.backend)
}

/// Legacy Intel OpenGL drivers on Windows compute the presented surface origin from the
/// window's `WS_CAPTION`/`WS_THICKFRAME` styles even when winit clears the non-client area in
/// `WM_NCCALCSIZE`, shifting the rendered frame down and right while pointer hit testing keeps
/// the real client origin (#965, #1126). Keep the native Windows title bar on Intel OpenGL.
pub fn requires_native_title_bar(info: &wgpu::AdapterInfo) -> bool {
	requires_native_title_bar_on(cfg!(target_os = "windows"), info)
}

fn requires_native_title_bar_on(windows: bool, info: &wgpu::AdapterInfo) -> bool {
	const INTEL_PCI_VENDOR: u32 = 0x8086;
	windows
		&& info.backend == wgpu::Backend::Gl
		&& !software(info)
		&& (info.vendor == INTEL_PCI_VENDOR || info.name.to_ascii_lowercase().contains("intel"))
}

/// The highest ranked adapter that can present to `surface`.
fn best(
	preference: GpuPreference,
	preferred: Option<wgpu::Backend>,
	adapters: &[wgpu::Adapter],
	surface: Option<&wgpu::Surface<'_>>,
) -> Option<wgpu::Adapter> {
	let prefer_integrated = prefer_integrated(preference);
	// An adapter without surface formats cannot configure the swapchain; egui would panic later.
	adapters
		.iter()
		.filter(|adapter| {
			surface.is_none_or(|surface| !surface.get_capabilities(adapter).formats.is_empty())
		})
		.min_by_key(|adapter| selection_rank(&adapter.get_info(), prefer_integrated, preferred))
		.cloned()
}

/// Picks the adapter used for the window surface, or explains why none of them works.
fn select(
	preference: GpuPreference,
	preferred: Option<wgpu::Backend>,
	adapters: &[wgpu::Adapter],
	surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
	let Some(adapter) = best(preference, preferred, adapters, surface) else {
		let available = adapters
			.iter()
			.map(|adapter| describe(&adapter.get_info()))
			.collect::<Vec<_>>()
			.join(", ");
		return Err(if available.is_empty() {
			"no GPU adapter found; install a Vulkan, Metal, DirectX or OpenGL driver".to_owned()
		} else {
			format!("no GPU adapter can draw this window; found {available}")
		});
	};
	let info = adapter.get_info();
	if let Some(preferred) = preferred
		&& info.backend != preferred
	{
		eprintln!(
			"[Serein] Preferred graphics API {preferred:?} cannot draw this window; using Automatic"
		);
	}
	eprintln!("[Serein] GPU adapter: {}", describe(&info));
	if software(&info) {
		// Already on OpenGL, the override has nothing left to try.
		if info.backend == wgpu::Backend::Gl {
			eprintln!(
				"[Serein] GPU adapter is a software OpenGL rasterizer; install the GPU's graphics driver"
			);
		} else {
			eprintln!(
				"[Serein] GPU adapter is a software rasterizer; set WGPU_BACKEND=gl to try the GPU's OpenGL driver"
			);
		}
	}
	Ok(adapter)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn saved_api_selection_honors_override_and_recovers_missing_backends() {
		let enabled = wgpu::Backends::VULKAN | wgpu::Backends::GL;
		let (candidates, preferred) = backend_policy(GraphicsApi::OpenGl, None, enabled);
		assert_eq!(preferred, Some(wgpu::Backend::Gl));
		assert!(candidates.contains(wgpu::Backends::GL));
		assert_eq!(
			backend_policy(GraphicsApi::OpenGl, Some(wgpu::Backends::VULKAN), enabled),
			(wgpu::Backends::VULKAN, None)
		);
		assert_eq!(
			backend_policy(GraphicsApi::DirectX12, None, enabled),
			backend_policy(GraphicsApi::Automatic, None, enabled)
		);
		let (automatic, _) = backend_policy(GraphicsApi::Automatic, None, enabled);
		assert_eq!(
			automatic.contains(wgpu::Backends::VULKAN),
			!cfg!(target_os = "windows")
		);
		assert!(
			backend_policy(GraphicsApi::Vulkan, None, enabled)
				.0
				.contains(wgpu::Backends::VULKAN)
		);
		let native = info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
		let gl = info(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Gl);
		assert!(selection_rank(&gl, false, preferred) < selection_rank(&native, false, preferred));
		// If the preferred adapter cannot present, the remaining candidates retain Automatic ranking.
		let software = info(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan);
		assert!(
			selection_rank(&native, false, preferred) < selection_rank(&software, false, preferred)
		);
	}

	#[test]
	fn the_first_backend_settles_only_when_no_other_could_win() {
		let candidates = wgpu::Backends::VULKAN | wgpu::Backends::GL;
		let first = |api, environment| first_backend(api, environment, candidates);
		if cfg!(target_os = "linux") {
			assert_eq!(
				first(GraphicsApi::Automatic, None),
				Some(wgpu::Backend::Vulkan)
			);
			assert_eq!(first(GraphicsApi::OpenGl, None), Some(wgpu::Backend::Gl));
		}
		if cfg!(target_os = "windows") {
			let win_candidates = wgpu::Backends::DX12 | wgpu::Backends::GL;
			assert_eq!(
				first_backend(GraphicsApi::Automatic, None, win_candidates),
				Some(wgpu::Backend::Dx12)
			);
			assert_eq!(
				first_backend(GraphicsApi::OpenGl, None, win_candidates),
				Some(wgpu::Backend::Gl)
			);
		}
		assert_eq!(first(GraphicsApi::Automatic, Some(candidates)), None);

		let discrete = info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
		let integrated = info(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Vulkan);
		let llvmpipe = info(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan);
		assert!(settles(&discrete, false, false, 2));
		assert!(settles(&integrated, false, false, 1));
		// An older discrete card may only have an OpenGL driver.
		assert!(!settles(&integrated, false, false, 2));
		assert!(settles(&integrated, true, false, 2));
		assert!(settles(&integrated, false, true, 2));
		assert!(!settles(&llvmpipe, false, true, 1));
	}

	#[test]
	fn memory_policy_preserves_device_requirements_and_other_backends() {
		let inherited = wgpu::DeviceDescriptor {
			label: Some("inherited device"),
			required_features: wgpu::Features::TEXTURE_COMPRESSION_BC,
			required_limits: wgpu::Limits {
				max_texture_dimension_2d: 8192,
				max_bind_groups: 3,
				..Default::default()
			},
			memory_hints: wgpu::MemoryHints::Manual {
				suballocated_device_memory_block_size: 16 * 1024 * 1024..48 * 1024 * 1024,
			},
			..Default::default()
		};
		for backend in wgpu::Backend::ALL {
			let mut descriptor = inherited.clone();
			configure_memory(backend, &mut descriptor);
			assert_eq!(descriptor.label, inherited.label);
			assert_eq!(descriptor.required_features, inherited.required_features);
			if backend == wgpu::Backend::Dx12 {
				let expected_limits = wgpu::Limits {
					max_non_sampler_bindings: DX12_MAX_NON_SAMPLER_BINDINGS,
					..inherited.required_limits.clone()
				};
				assert_eq!(descriptor.required_limits, expected_limits);
			} else {
				assert_eq!(descriptor.required_limits, inherited.required_limits);
			}
			if matches!(backend, wgpu::Backend::Dx12 | wgpu::Backend::Vulkan) {
				assert!(matches!(
					descriptor.memory_hints,
					wgpu::MemoryHints::MemoryUsage
				));
			} else {
				assert!(matches!(
					descriptor.memory_hints,
					wgpu::MemoryHints::Manual { suballocated_device_memory_block_size }
						if suballocated_device_memory_block_size == (16 * 1024 * 1024..48 * 1024 * 1024)
				));
			}
		}
	}

	fn info(device_type: wgpu::DeviceType, backend: wgpu::Backend) -> wgpu::AdapterInfo {
		wgpu::AdapterInfo::new(device_type, backend)
	}

	fn named(
		name: &str,
		device_type: wgpu::DeviceType,
		backend: wgpu::Backend,
	) -> wgpu::AdapterInfo {
		let mut info = info(device_type, backend);
		info.name = name.to_owned();
		info
	}

	#[test]
	fn a_software_rasterizer_never_outranks_the_gpu_it_replaces() {
		// A machine without DX12 support gets WARP as its only Direct3D adapter, while the same
		// GPU still presents through OpenGL; drawing on the CPU made the client unusable.
		let warp = named(
			"Microsoft Basic Render Driver",
			wgpu::DeviceType::Other,
			wgpu::Backend::Dx12,
		);
		let opengl = named(
			"GeForce GTX 550 Ti/PCIe/SSE2",
			wgpu::DeviceType::Other,
			wgpu::Backend::Gl,
		);
		assert!(software(&warp));
		assert!(rank(&opengl, false) < rank(&warp, false));
		assert!(rank(&opengl, true) < rank(&warp, true));
		// A CPU-typed adapter is software even when its name says nothing.
		assert!(software(&info(
			wgpu::DeviceType::Cpu,
			wgpu::Backend::Vulkan
		)));
		// A real native adapter keeps its lead over the GL fallback.
		let native = named(
			"Synthetic GPU",
			wgpu::DeviceType::DiscreteGpu,
			wgpu::Backend::Vulkan,
		);
		assert!(rank(&native, false) < rank(&opengl, false));
		assert!(!software(&native) && !software(&opengl));
	}

	#[test]
	fn discrete_gpu_wins_by_default() {
		let discrete = info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
		let integrated = info(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Vulkan);
		assert!(rank(&discrete, false) < rank(&integrated, false));
		assert!(!prefer_integrated(GpuPreference::HighPerformance));

		{
			let discrete = info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
			let integrated = info(wgpu::DeviceType::IntegratedGpu, wgpu::Backend::Vulkan);
			assert!(prefer_integrated(GpuPreference::PowerSaving));
			assert!(rank(&integrated, true) < rank(&discrete, true));
		}

		{
			let vulkan = info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Vulkan);
			let gl = info(wgpu::DeviceType::DiscreteGpu, wgpu::Backend::Gl);
			let llvmpipe = info(wgpu::DeviceType::Cpu, wgpu::Backend::Vulkan);
			assert!(rank(&vulkan, false) < rank(&gl, false));
			assert!(rank(&gl, false) < rank(&llvmpipe, false));
			assert!(rank(&gl, true) < rank(&llvmpipe, true));
		}
	}

	#[test]
	fn windows_intel_opengl_requires_native_title_bar() {
		let mut hd4600 = named(
			"Intel(R) HD Graphics 4600",
			wgpu::DeviceType::IntegratedGpu,
			wgpu::Backend::Gl,
		);
		hd4600.vendor = 0x8086;
		assert!(requires_native_title_bar_on(true, &hd4600));
		assert!(!requires_native_title_bar_on(false, &hd4600));

		// Vendor ID alone also catches Intel GL adapters with generic renderer strings.
		let mut generic_intel = named(
			"HD Graphics",
			wgpu::DeviceType::IntegratedGpu,
			wgpu::Backend::Gl,
		);
		generic_intel.vendor = 0x8086;
		assert!(requires_native_title_bar_on(true, &generic_intel));

		// Modern Intel DX12/Vulkan and non-Intel OpenGL keep the custom Windows title bar.
		let mut intel_dx12 = named(
			"Intel(R) UHD Graphics 620",
			wgpu::DeviceType::IntegratedGpu,
			wgpu::Backend::Dx12,
		);
		intel_dx12.vendor = 0x8086;
		assert!(!requires_native_title_bar_on(true, &intel_dx12));

		let mut nvidia_gl = named(
			"NVIDIA GeForce GTX 1060 3GB/PCIe/SSE2",
			wgpu::DeviceType::DiscreteGpu,
			wgpu::Backend::Gl,
		);
		nvidia_gl.vendor = 0x10DE;
		assert!(!requires_native_title_bar_on(true, &nvidia_gl));

		let warp = named(
			"Microsoft Basic Render Driver",
			wgpu::DeviceType::Cpu,
			wgpu::Backend::Gl,
		);
		assert!(!requires_native_title_bar_on(true, &warp));
	}
}
