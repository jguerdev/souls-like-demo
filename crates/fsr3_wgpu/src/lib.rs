//! Safe Rust + `wgpu` (Vulkan) wrapper around AMD FidelityFX SDK FSR 3.1 Temporal Upscaling
//! (`ffx_api` + `ffx_upscale` + `ffx_backend_vk`).
//!
//! All `unsafe` Vulkan handle extraction (`wgpu::hal::api::Vulkan`) and FidelityFX C ABI calls are
//! encapsulated inside this crate.

mod ffi;

use std::ffi::{CStr, c_void};
use std::ptr;

use ash::vk::{self, Handle};
use thiserror::Error;
use tracing::{error, info, warn};
use wgpu::hal::api::Vulkan;
use wgpu_types::{TextureFormat, TextureTransition, TextureUsages, TextureUses};

/// Official AMD FidelityFX FSR 3.1 quality presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Fsr3QualityMode {
    /// 1.0x per-dimension ratio (native resolution temporal anti-aliasing).
    NativeAA,
    /// 1.5x per-dimension ratio (~67% internal resolution per axis).
    #[default]
    Quality,
    /// 1.7x per-dimension ratio (~59% internal resolution per axis).
    Balanced,
    /// 2.0x per-dimension ratio (50% internal resolution per axis).
    Performance,
    /// 3.0x per-dimension ratio (~33% internal resolution per axis).
    UltraPerformance,
}

impl Fsr3QualityMode {
    /// Converts to the official `FfxApiUpscaleQualityMode` enum constant.
    pub const fn to_ffi(self) -> u32 {
        match self {
            Self::NativeAA => ffi::FFX_UPSCALE_QUALITY_MODE_NATIVEAA,
            Self::Quality => ffi::FFX_UPSCALE_QUALITY_MODE_QUALITY,
            Self::Balanced => ffi::FFX_UPSCALE_QUALITY_MODE_BALANCED,
            Self::Performance => ffi::FFX_UPSCALE_QUALITY_MODE_PERFORMANCE,
            Self::UltraPerformance => ffi::FFX_UPSCALE_QUALITY_MODE_ULTRA_PERFORMANCE,
        }
    }
}

/// Bitflags configuring FSR 3.1 upscaler context creation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fsr3CreateFlags(u32);

impl Fsr3CreateFlags {
    pub const HIGH_DYNAMIC_RANGE: Self = Self(ffi::FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE);
    pub const DISPLAY_RESOLUTION_MOTION_VECTORS: Self =
        Self(ffi::FFX_UPSCALE_ENABLE_DISPLAY_RESOLUTION_MOTION_VECTORS);
    pub const MOTION_VECTORS_JITTER_CANCELLATION: Self =
        Self(ffi::FFX_UPSCALE_ENABLE_MOTION_VECTORS_JITTER_CANCELLATION);
    pub const DEPTH_INVERTED: Self = Self(ffi::FFX_UPSCALE_ENABLE_DEPTH_INVERTED);
    pub const DEPTH_INFINITE: Self = Self(ffi::FFX_UPSCALE_ENABLE_DEPTH_INFINITE);
    pub const AUTO_EXPOSURE: Self = Self(ffi::FFX_UPSCALE_ENABLE_AUTO_EXPOSURE);
    pub const DYNAMIC_RESOLUTION: Self = Self(ffi::FFX_UPSCALE_ENABLE_DYNAMIC_RESOLUTION);
    pub const DEBUG_CHECKING: Self = Self(ffi::FFX_UPSCALE_ENABLE_DEBUG_CHECKING);

    pub const fn bits(self) -> u32 {
        self.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl std::ops::BitOr for Fsr3CreateFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

/// Errors returned by FidelityFX FSR 3.1 initialization, queries, or dispatches.
#[derive(Debug, Error)]
pub enum Fsr3Error {
    #[error("wgpu backend is not Vulkan (FSR 3.1 requires Vulkan)")]
    NotVulkanBackend,
    #[error("unsupported wgpu texture format for FidelityFX resource: {0:?}")]
    UnsupportedTextureFormat(TextureFormat),
    #[error("failed to extract raw Vulkan handle for {0}")]
    MissingVulkanHandle(&'static str),
    #[error("FidelityFX API call `{call}` failed with return code {code}")]
    FfxApiError { call: &'static str, code: u32 },
}

fn check_ffx(call: &'static str, code: ffi::FfxReturnCode) -> Result<(), Fsr3Error> {
    if code == ffi::FFX_API_RETURN_OK {
        Ok(())
    } else {
        Err(Fsr3Error::FfxApiError { call, code })
    }
}

/// Registers any Vulkan instance extensions helpful for FidelityFX SDK `ffx_backend_vk`.
///
/// # Safety
/// Must be called from `wgpu_hal::vulkan::Instance::init_with_callback`. Only adds extensions
/// supported by the Vulkan loader and never removes existing extensions.
pub unsafe fn register_instance_extensions(
    args: &mut wgpu_hal::vulkan::CreateInstanceCallbackArgs<'_, '_, '_>,
) {
    // VK_KHR_get_physical_device_properties2 is core in Vulkan 1.1+ and already enabled by wgpu
    // when available, so we only append it if missing and advertised by the loader.
    let ext = ash::khr::get_physical_device_properties2::NAME;
    if !args.extensions.contains(&ext)
        && let Ok(props) = unsafe { args.entry.enumerate_instance_extension_properties(None) }
    {
        let supported = props.iter().any(|p| {
            // SAFETY: extension_name is a NUL-terminated fixed-size char array from Vulkan.
            unsafe { CStr::from_ptr(p.extension_name.as_ptr()) == ext }
        });
        if supported {
            args.extensions.push(ext);
        }
    }
}

/// Queries Vulkan physical device capabilities and enables device extensions required or
/// leveraged by `ffx_backend_vk` (e.g., `VK_KHR_get_memory_requirements2`,
/// `VK_KHR_shader_float16_int8`, `VK_KHR_16bit_storage`, `VK_EXT_subgroup_size_control`).
///
/// Returns `true` when the Vulkan device meets the minimum requirements for FSR 3.1
/// (Vulkan 1.1+ compute capability).
///
/// # Safety
/// Must be called from `wgpu_hal::vulkan::Adapter::open_with_callback`. Only adds extensions
/// that the adapter reports as supported and never removes existing extensions or features.
pub unsafe fn register_device_extensions(
    args: &mut wgpu_hal::vulkan::CreateDeviceCallbackArgs<'_, '_, '_>,
    adapter: &wgpu_hal::vulkan::Adapter,
) -> bool {
    let caps = adapter.physical_device_capabilities();
    let props = caps.properties();
    let api_version = props.api_version;

    // FSR 3.1 SPIR-V shaders target vulkan1.2 (or Vulkan 1.1+ with SPIR-V extensions).
    if api_version < vk::make_api_version(0, 1, 1, 0) {
        warn!(
            target: "ashbound::startup",
            major = vk::api_version_major(api_version),
            minor = vk::api_version_minor(api_version),
            "Vulkan physical device API version < 1.1; FSR 3.1 disabled"
        );
        return false;
    }

    let optional_exts: &[&'static CStr] = &[
        ash::khr::get_memory_requirements2::NAME,
        ash::khr::shader_float16_int8::NAME,
        ash::khr::_16bit_storage::NAME,
        ash::ext::subgroup_size_control::NAME,
    ];

    for &ext in optional_exts {
        if caps.supports_extension(ext) && !args.extensions.contains(&ext) {
            args.extensions.push(ext);
        }
    }

    info!(
        target: "ashbound::startup",
        vk_api = format_args!(
            "{}.{}.{}",
            vk::api_version_major(api_version),
            vk::api_version_minor(api_version),
            vk::api_version_patch(api_version)
        ),
        fp16_ext = caps.supports_extension(ash::khr::shader_float16_int8::NAME),
        subgroup_size_control = caps.supports_extension(ash::ext::subgroup_size_control::NAME),
        "Registered Vulkan extensions for AMD FidelityFX FSR 3.1"
    );
    true
}

/// Queries AMD FidelityFX's official per-dimension upscale ratio for a quality mode.
pub fn query_upscale_ratio(mode: Fsr3QualityMode) -> Result<f32, Fsr3Error> {
    let mut ratio = 1.0f32;
    let mut desc = ffi::FfxQueryDescUpscaleGetUpscaleRatioFromQualityMode {
        header: ffi::FfxApiHeader {
            type_: ffi::FFX_API_QUERY_DESC_TYPE_UPSCALE_GETUPSCALERATIOFROMQUALITYMODE,
            p_next: ptr::null_mut(),
        },
        quality_mode: mode.to_ffi(),
        p_out_upscale_ratio: &mut ratio,
    };
    // SAFETY: `desc` has valid header type and writable `p_out_upscale_ratio`; query is stateless.
    let rc = unsafe { ffi::ffxQuery(ptr::null_mut(), &mut desc.header) };
    check_ffx("ffxQuery(GetUpscaleRatioFromQualityMode)", rc)?;
    Ok(ratio)
}

/// Queries AMD FidelityFX's official internal render resolution for a display resolution and mode.
pub fn query_render_resolution(
    display_resolution: [u32; 2],
    mode: Fsr3QualityMode,
) -> Result<[u32; 2], Fsr3Error> {
    let mut render_w = 0u32;
    let mut render_h = 0u32;
    let mut desc = ffi::FfxQueryDescUpscaleGetRenderResolutionFromQualityMode {
        header: ffi::FfxApiHeader {
            type_: ffi::FFX_API_QUERY_DESC_TYPE_UPSCALE_GETRENDERRESOLUTIONFROMQUALITYMODE,
            p_next: ptr::null_mut(),
        },
        display_width: display_resolution[0].max(1),
        display_height: display_resolution[1].max(1),
        quality_mode: mode.to_ffi(),
        p_out_render_width: &mut render_w,
        p_out_render_height: &mut render_h,
    };
    // SAFETY: `desc` has valid header type and valid output pointers; query is stateless.
    let rc = unsafe { ffi::ffxQuery(ptr::null_mut(), &mut desc.header) };
    check_ffx("ffxQuery(GetRenderResolutionFromQualityMode)", rc)?;
    Ok([render_w.max(1), render_h.max(1)])
}

/// Queries AMD FidelityFX's official Halton jitter phase count for `(render_width, display_width)`.
pub fn query_jitter_phase_count(render_width: u32, display_width: u32) -> Result<i32, Fsr3Error> {
    let mut phase_count = 8i32;
    let mut desc = ffi::FfxQueryDescUpscaleGetJitterPhaseCount {
        header: ffi::FfxApiHeader {
            type_: ffi::FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTERPHASECOUNT,
            p_next: ptr::null_mut(),
        },
        render_width: render_width.max(1),
        display_width: display_width.max(1),
        p_out_phase_count: &mut phase_count,
    };
    // SAFETY: `desc` has valid header type and output pointer; query is stateless.
    let rc = unsafe { ffi::ffxQuery(ptr::null_mut(), &mut desc.header) };
    check_ffx("ffxQuery(GetJitterPhaseCount)", rc)?;
    Ok(phase_count.max(1))
}

/// Queries AMD FidelityFX's official Halton(2, 3) subpixel jitter offset in pixel space `[-0.5, 0.5]`.
pub fn query_jitter_offset(index: i32, phase_count: i32) -> Result<[f32; 2], Fsr3Error> {
    let mut jx = 0.0f32;
    let mut jy = 0.0f32;
    let mut desc = ffi::FfxQueryDescUpscaleGetJitterOffset {
        header: ffi::FfxApiHeader {
            type_: ffi::FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTEROFFSET,
            p_next: ptr::null_mut(),
        },
        index,
        phase_count: phase_count.max(1),
        p_out_x: &mut jx,
        p_out_y: &mut jy,
    };
    // SAFETY: `desc` has valid header type and output pointers; query is stateless.
    let rc = unsafe { ffi::ffxQuery(ptr::null_mut(), &mut desc.header) };
    check_ffx("ffxQuery(GetJitterOffset)", rc)?;
    Ok([jx, jy])
}

/// Computes AMD's official FSR 3 texture mip-bias formula: `-log2(display_w / render_w) - 1.0`.
pub fn suggested_mip_bias(render_width: u32, display_width: u32) -> f32 {
    let ratio = (display_width.max(1) as f32) / (render_width.max(1) as f32);
    -ratio.log2() - 1.0
}

/// Per-frame parameters for dispatching AMD FidelityFX FSR 3.1 Temporal Upscaling.
pub struct Fsr3DispatchParams<'a> {
    pub color: &'a wgpu::Texture,
    pub depth: &'a wgpu::Texture,
    pub motion_vectors: &'a wgpu::Texture,
    pub reactive: Option<&'a wgpu::Texture>,
    pub output: &'a wgpu::Texture,
    pub jitter_offset: [f32; 2],
    pub motion_vector_scale: [f32; 2],
    pub render_size: [u32; 2],
    pub upscale_size: [u32; 2],
    pub enable_sharpening: bool,
    pub sharpness: f32,
    pub frame_time_delta_ms: f32,
    pub pre_exposure: f32,
    pub reset: bool,
    pub camera_near: f32,
    pub camera_far: f32,
    pub camera_fov_angle_vertical: f32,
    pub view_space_to_meters_factor: f32,
}

/// Safe RAII wrapper owning a FidelityFX FSR 3.1 `ffxContext` on a `wgpu` Vulkan device.
pub struct Fsr3UpscalerContext {
    context: ffi::FfxContext,
    wgpu_device: wgpu::Device,
    max_render_size: [u32; 2],
    max_upscale_size: [u32; 2],
    flags: Fsr3CreateFlags,
    provider_version: String,
    vram_usage_bytes: u64,
}

// SAFETY: `Fsr3UpscalerContext` owns an opaque FidelityFX context handle that is only accessed
// through `&mut self` (synchronized externally via Mutex in Bevy's render world).
unsafe impl Send for Fsr3UpscalerContext {}

impl Fsr3UpscalerContext {
    /// Creates a new FidelityFX FSR 3.1 upscaler context bound to `device`'s underlying Vulkan
    /// logical and physical devices.
    pub fn new(
        device: &wgpu::Device,
        max_render_size: [u32; 2],
        max_upscale_size: [u32; 2],
        flags: Fsr3CreateFlags,
    ) -> Result<Self, Fsr3Error> {
        let (vk_device, vk_physical_device, vk_device_proc_addr) = {
            // SAFETY: We only read non-owning handles from wgpu's active Vulkan device without
            // destroying or mutating wgpu ownership.
            let hal_dev =
                unsafe { device.as_hal::<Vulkan>() }.ok_or(Fsr3Error::NotVulkanBackend)?;
            let vk_dev = hal_dev.raw_device().handle();
            let vk_phys = hal_dev.raw_physical_device();
            let proc_addr = hal_dev
                .shared_instance()
                .raw_instance()
                .fp_v1_0()
                .get_device_proc_addr;
            (vk_dev, vk_phys, proc_addr)
        };

        let mut backend_desc = ffi::FfxCreateBackendVkDesc {
            header: ffi::FfxApiHeader {
                type_: ffi::FFX_API_CREATE_CONTEXT_DESC_TYPE_BACKEND_VK,
                p_next: ptr::null_mut(),
            },
            vk_device,
            vk_physical_device,
            vk_device_proc_addr,
        };

        let mut upscale_desc = ffi::FfxCreateContextDescUpscale {
            header: ffi::FfxApiHeader {
                type_: ffi::FFX_API_CREATE_CONTEXT_DESC_TYPE_UPSCALE,
                p_next: &mut backend_desc.header,
            },
            flags: flags.bits(),
            max_render_size: ffi::FfxApiDimensions2D {
                width: max_render_size[0].max(1),
                height: max_render_size[1].max(1),
            },
            max_upscale_size: ffi::FfxApiDimensions2D {
                width: max_upscale_size[0].max(1),
                height: max_upscale_size[1].max(1),
            },
            fp_message: Some(ffx_tracing_message_callback),
        };

        let mut context: ffi::FfxContext = ptr::null_mut();
        // SAFETY: `upscale_desc` and chained `backend_desc` stay live on stack for the duration of
        // `ffxCreateContext`; `vk_device` and `vk_physical_device` are kept alive by `wgpu_device`
        // clone stored inside `Self` until `Drop` destroys `context`.
        let rc =
            unsafe { ffi::ffxCreateContext(&mut context, &mut upscale_desc.header, ptr::null()) };
        check_ffx("ffxCreateContext(Upscale)", rc)?;

        let provider_version =
            query_provider_version(&mut context).unwrap_or_else(|| "3.1.4".into());
        let vram_usage_bytes = query_vram_usage(&mut context).unwrap_or(0);

        info!(
            target: "ashbound::startup",
            version = %provider_version,
            render_w = max_render_size[0],
            render_h = max_render_size[1],
            display_w = max_upscale_size[0],
            display_h = max_upscale_size[1],
            vram_mb = format_args!("{:.2}", vram_usage_bytes as f64 / (1024.0 * 1024.0)),
            "Created AMD FidelityFX FSR 3.1 Vulkan upscaler context"
        );

        Ok(Self {
            context,
            wgpu_device: device.clone(),
            max_render_size,
            max_upscale_size,
            flags,
            provider_version,
            vram_usage_bytes,
        })
    }

    pub fn max_render_size(&self) -> [u32; 2] {
        self.max_render_size
    }

    pub fn max_upscale_size(&self) -> [u32; 2] {
        self.max_upscale_size
    }

    pub fn flags(&self) -> Fsr3CreateFlags {
        self.flags
    }

    pub fn provider_version(&self) -> &str {
        &self.provider_version
    }

    pub fn vram_usage_bytes(&self) -> u64 {
        self.vram_usage_bytes
    }

    /// Transitions wgpu resources into Vulkan layouts expected by FidelityFX, records the FSR 3.1
    /// temporal upscaling compute passes onto a dedicated `wgpu::CommandBuffer`, and restores
    /// depth image layouts so subsequent wgpu passes remain 100% validation-clean.
    pub fn dispatch(
        &mut self,
        device: &wgpu::Device,
        pre_encoder: &mut wgpu::CommandEncoder,
        params: Fsr3DispatchParams<'_>,
    ) -> Result<wgpu::CommandBuffer, Fsr3Error> {
        let mut transitions = Vec::with_capacity(5);
        transitions.push(TextureTransition {
            texture: params.color,
            selector: None,
            state: TextureUses::RESOURCE,
        });
        transitions.push(TextureTransition {
            texture: params.depth,
            selector: None,
            state: TextureUses::RESOURCE,
        });
        transitions.push(TextureTransition {
            texture: params.motion_vectors,
            selector: None,
            state: TextureUses::RESOURCE,
        });
        if let Some(reactive) = params.reactive {
            transitions.push(TextureTransition {
                texture: reactive,
                selector: None,
                state: TextureUses::RESOURCE,
            });
        }
        transitions.push(TextureTransition {
            texture: params.output,
            selector: None,
            state: TextureUses::STORAGE_WRITE_ONLY,
        });

        // Transition inputs to SHADER_READ_ONLY_OPTIMAL (or DEPTH_STENCIL_READ_ONLY_OPTIMAL for
        // depth) and output to GENERAL inside Bevy's active wgpu command encoder before our raw
        // Vulkan command buffer runs.
        pre_encoder.transition_resources(std::iter::empty(), transitions.into_iter());

        let color_res = make_ffx_texture_resource(
            params.color,
            ffi::FFX_API_RESOURCE_STATE_COMPUTE_READ,
            false,
        )?;
        let depth_res = make_ffx_texture_resource(
            params.depth,
            ffi::FFX_API_RESOURCE_STATE_COMPUTE_READ,
            false,
        )?;
        let mv_res = make_ffx_texture_resource(
            params.motion_vectors,
            ffi::FFX_API_RESOURCE_STATE_COMPUTE_READ,
            false,
        )?;
        let reactive_res = match params.reactive {
            Some(tex) => {
                make_ffx_texture_resource(tex, ffi::FFX_API_RESOURCE_STATE_COMPUTE_READ, false)?
            }
            None => ffi::FfxApiResource::default(),
        };
        let output_res = make_ffx_texture_resource(
            params.output,
            ffi::FFX_API_RESOURCE_STATE_UNORDERED_ACCESS,
            true,
        )?;

        let depth_vk_image = extract_vk_image(params.depth)?;
        let depth_aspect = depth_aspect_mask(params.depth.format());

        let mut fsr_encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("fsr3_upscale_vk"),
        });

        let dispatch_result: Result<(), Fsr3Error> = {
            // SAFETY: We obtain a non-owning reference to wgpu_hal's Vulkan Device to emit layout
            // barriers on `depth` before/after FidelityFX's compute passes.
            let hal_dev =
                unsafe { device.as_hal::<Vulkan>() }.ok_or(Fsr3Error::NotVulkanBackend)?;
            let raw_dev = hal_dev.raw_device();

            // SAFETY: `fsr_encoder` is freshly created and exclusively used for raw Vulkan
            // recording; we never end or destroy the VkCommandBuffer (wgpu does on `finish()`).
            unsafe {
                fsr_encoder.as_hal_mut::<Vulkan, _, _>(|hal_enc| {
                    let Some(hal_enc) = hal_enc else {
                        return Err(Fsr3Error::NotVulkanBackend);
                    };
                    let vk_cmd = hal_enc.raw_handle();

                    // wgpu-hal transitions depth textures with `TextureUses::RESOURCE` into
                    // `VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL`, whereas FidelityFX
                    // `FFX_API_RESOURCE_STATE_COMPUTE_READ` expects `SHADER_READ_ONLY_OPTIMAL`.
                    transition_depth_layout(
                        raw_dev,
                        vk_cmd,
                        depth_vk_image,
                        depth_aspect,
                        vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                    );

                    let desc = ffi::FfxDispatchDescUpscale {
                        header: ffi::FfxApiHeader {
                            type_: ffi::FFX_API_DISPATCH_DESC_TYPE_UPSCALE,
                            p_next: ptr::null_mut(),
                        },
                        command_list: vk_cmd.as_raw() as *mut c_void,
                        color: color_res,
                        depth: depth_res,
                        motion_vectors: mv_res,
                        exposure: ffi::FfxApiResource::default(),
                        reactive: reactive_res,
                        transparency_and_composition: ffi::FfxApiResource::default(),
                        output: output_res,
                        jitter_offset: ffi::FfxApiFloatCoords2D {
                            x: params.jitter_offset[0],
                            y: params.jitter_offset[1],
                        },
                        motion_vector_scale: ffi::FfxApiFloatCoords2D {
                            x: params.motion_vector_scale[0],
                            y: params.motion_vector_scale[1],
                        },
                        render_size: ffi::FfxApiDimensions2D {
                            width: params.render_size[0],
                            height: params.render_size[1],
                        },
                        upscale_size: ffi::FfxApiDimensions2D {
                            width: params.upscale_size[0],
                            height: params.upscale_size[1],
                        },
                        enable_sharpening: params.enable_sharpening,
                        sharpness: params.sharpness.clamp(0.0, 1.0),
                        frame_time_delta: params.frame_time_delta_ms.clamp(0.1, 250.0),
                        pre_exposure: params.pre_exposure.max(1e-4),
                        reset: params.reset,
                        camera_near: params.camera_near,
                        camera_far: params.camera_far,
                        camera_fov_angle_vertical: params.camera_fov_angle_vertical,
                        view_space_to_meters_factor: params.view_space_to_meters_factor,
                        flags: 0,
                    };

                    let rc = ffi::ffxDispatch(&mut self.context, &desc.header);

                    // Restore depth back to wgpu's expected DEPTH_STENCIL_READ_ONLY_OPTIMAL layout
                    // (FidelityFX `UnregisterResourcesVK` leaves it in SHADER_READ_ONLY_OPTIMAL).
                    transition_depth_layout(
                        raw_dev,
                        vk_cmd,
                        depth_vk_image,
                        depth_aspect,
                        vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL,
                        vk::ImageLayout::DEPTH_STENCIL_READ_ONLY_OPTIMAL,
                    );

                    check_ffx("ffxDispatch(Upscale)", rc)
                })
            }
        };

        dispatch_result?;
        Ok(fsr_encoder.finish())
    }
}

impl Drop for Fsr3UpscalerContext {
    fn drop(&mut self) {
        if self.context.is_null() {
            return;
        }
        // SAFETY: Wait for the Vulkan device to finish all queued frames before FidelityFX
        // destroys its internal compute pipelines, descriptor pools, and history images.
        unsafe {
            if let Some(hal_dev) = self.wgpu_device.as_hal::<Vulkan>() {
                let _ = hal_dev.raw_device().device_wait_idle();
            }
            let rc = ffi::ffxDestroyContext(&mut self.context, ptr::null());
            if rc != ffi::FFX_API_RETURN_OK {
                warn!(
                    target: "ashbound::camera",
                    return_code = rc,
                    "ffxDestroyContext returned non-zero status on drop"
                );
            }
        }
    }
}

fn query_provider_version(context: &mut ffi::FfxContext) -> Option<String> {
    let mut q = ffi::FfxQueryGetProviderVersion {
        header: ffi::FfxApiHeader {
            type_: ffi::FFX_API_QUERY_DESC_TYPE_GET_PROVIDER_VERSION,
            p_next: ptr::null_mut(),
        },
        version_id: 0,
        version_name: ptr::null(),
    };
    // SAFETY: `context` is valid and `q` is stack-allocated with matching header type.
    let rc = unsafe { ffi::ffxQuery(context, &mut q.header) };
    if rc == ffi::FFX_API_RETURN_OK && !q.version_name.is_null() {
        // SAFETY: FidelityFX returns a static NUL-terminated UTF-8 string literal.
        let s = unsafe { CStr::from_ptr(q.version_name) }
            .to_string_lossy()
            .into_owned();
        Some(s)
    } else {
        None
    }
}

fn query_vram_usage(context: &mut ffi::FfxContext) -> Option<u64> {
    let mut mem = ffi::FfxApiEffectMemoryUsage::default();
    let mut q = ffi::FfxQueryDescUpscaleGetGpuMemoryUsage {
        header: ffi::FfxApiHeader {
            type_: ffi::FFX_API_QUERY_DESC_TYPE_UPSCALE_GPU_MEMORY_USAGE,
            p_next: ptr::null_mut(),
        },
        gpu_memory_usage_upscaler: &mut mem,
    };
    // SAFETY: `context` is valid and `mem` stays live for the duration of `ffxQuery`.
    let rc = unsafe { ffi::ffxQuery(context, &mut q.header) };
    if rc == ffi::FFX_API_RETURN_OK {
        Some(mem.total_usage_in_bytes)
    } else {
        None
    }
}

fn extract_vk_image(texture: &wgpu::Texture) -> Result<vk::Image, Fsr3Error> {
    // SAFETY: Non-owning read of the underlying VkImage handle; never destroyed by caller.
    let hal_tex = unsafe { texture.as_hal::<Vulkan>() }
        .ok_or(Fsr3Error::MissingVulkanHandle("wgpu::Texture"))?;
    Ok(unsafe { hal_tex.raw_handle() })
}

fn make_ffx_texture_resource(
    texture: &wgpu::Texture,
    state: u32,
    is_uav_output: bool,
) -> Result<ffi::FfxApiResource, Fsr3Error> {
    let vk_image = extract_vk_image(texture)?;
    let size = texture.size();
    let fmt = texture.format();
    let ffx_format = map_wgpu_format_to_ffx(fmt)?;

    let mut usage = ffi::FFX_API_RESOURCE_USAGE_READ_ONLY;
    if fmt.is_depth_stencil_format() {
        usage |= ffi::FFX_API_RESOURCE_USAGE_DEPTHTARGET;
    }
    if is_uav_output || texture.usage().contains(TextureUsages::STORAGE_BINDING) {
        usage |= ffi::FFX_API_RESOURCE_USAGE_UAV;
    }
    if texture.usage().contains(TextureUsages::RENDER_ATTACHMENT) && !fmt.is_depth_stencil_format()
    {
        usage |= ffi::FFX_API_RESOURCE_USAGE_RENDERTARGET;
    }

    Ok(ffi::FfxApiResource {
        resource: vk_image.as_raw() as *mut c_void,
        description: ffi::FfxApiResourceDescription {
            type_: ffi::FFX_API_RESOURCE_TYPE_TEXTURE2D,
            format: ffx_format,
            width: size.width,
            height: size.height,
            depth: size.depth_or_array_layers,
            mip_count: texture.mip_level_count(),
            flags: ffi::FFX_API_RESOURCE_FLAGS_NONE,
            usage,
        },
        state,
    })
}

fn map_wgpu_format_to_ffx(format: TextureFormat) -> Result<u32, Fsr3Error> {
    let mapped = match format {
        TextureFormat::Rgba32Float => ffi::FFX_API_SURFACE_FORMAT_R32G32B32A32_FLOAT,
        TextureFormat::Rgba16Float => ffi::FFX_API_SURFACE_FORMAT_R16G16B16A16_FLOAT,
        TextureFormat::Rg32Float => ffi::FFX_API_SURFACE_FORMAT_R32G32_FLOAT,
        TextureFormat::Rgba8Unorm => ffi::FFX_API_SURFACE_FORMAT_R8G8B8A8_UNORM,
        TextureFormat::Rgba8Snorm => ffi::FFX_API_SURFACE_FORMAT_R8G8B8A8_SNORM,
        TextureFormat::Rgba8UnormSrgb => ffi::FFX_API_SURFACE_FORMAT_R8G8B8A8_SRGB,
        TextureFormat::Bgra8Unorm => ffi::FFX_API_SURFACE_FORMAT_B8G8R8A8_UNORM,
        TextureFormat::Bgra8UnormSrgb => ffi::FFX_API_SURFACE_FORMAT_B8G8R8A8_SRGB,
        TextureFormat::Rg11b10Ufloat => ffi::FFX_API_SURFACE_FORMAT_R11G11B10_FLOAT,
        TextureFormat::Rgb10a2Unorm => ffi::FFX_API_SURFACE_FORMAT_R10G10B10A2_UNORM,
        TextureFormat::Rg16Float => ffi::FFX_API_SURFACE_FORMAT_R16G16_FLOAT,
        TextureFormat::R16Float => ffi::FFX_API_SURFACE_FORMAT_R16_FLOAT,
        TextureFormat::R16Unorm | TextureFormat::Depth16Unorm => {
            ffi::FFX_API_SURFACE_FORMAT_R16_UNORM
        }
        TextureFormat::R8Unorm => ffi::FFX_API_SURFACE_FORMAT_R8_UNORM,
        TextureFormat::Rg8Unorm => ffi::FFX_API_SURFACE_FORMAT_R8G8_UNORM,
        TextureFormat::R32Float
        | TextureFormat::Depth32Float
        | TextureFormat::Depth32FloatStencil8 => ffi::FFX_API_SURFACE_FORMAT_R32_FLOAT,
        TextureFormat::Rgb9e5Ufloat => ffi::FFX_API_SURFACE_FORMAT_R9G9B9E5_SHAREDEXP,
        other => return Err(Fsr3Error::UnsupportedTextureFormat(other)),
    };
    Ok(mapped)
}

fn depth_aspect_mask(format: TextureFormat) -> vk::ImageAspectFlags {
    match format {
        TextureFormat::Depth24PlusStencil8 | TextureFormat::Depth32FloatStencil8 => {
            vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL
        }
        _ => vk::ImageAspectFlags::DEPTH,
    }
}

/// # Safety
/// `vk_cmd` must be in the recording state on `raw_dev`, and `image` must currently be in
/// `old_layout`.
unsafe fn transition_depth_layout(
    raw_dev: &ash::Device,
    vk_cmd: vk::CommandBuffer,
    image: vk::Image,
    aspect_mask: vk::ImageAspectFlags,
    old_layout: vk::ImageLayout,
    new_layout: vk::ImageLayout,
) {
    let barrier = vk::ImageMemoryBarrier::default()
        .src_access_mask(
            vk::AccessFlags::SHADER_READ | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ,
        )
        .dst_access_mask(vk::AccessFlags::SHADER_READ)
        .old_layout(old_layout)
        .new_layout(new_layout)
        .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
        .image(image)
        .subresource_range(vk::ImageSubresourceRange {
            aspect_mask,
            base_mip_level: 0,
            level_count: 1,
            base_array_layer: 0,
            layer_count: 1,
        });

    unsafe {
        raw_dev.cmd_pipeline_barrier(
            vk_cmd,
            vk::PipelineStageFlags::COMPUTE_SHADER
                | vk::PipelineStageFlags::FRAGMENT_SHADER
                | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS
                | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS,
            vk::PipelineStageFlags::COMPUTE_SHADER | vk::PipelineStageFlags::FRAGMENT_SHADER,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
    }
}

/// FidelityFX SDK diagnostic callback routed cleanly into `tracing`.
///
/// # Safety
/// `message` must be null or a valid NUL-terminated wide C string (`wchar_t*`).
unsafe extern "C" fn ffx_tracing_message_callback(msg_type: u32, message: *const ffi::FfxWChar) {
    if message.is_null() {
        return;
    }

    let decoded = unsafe { decode_wide_cstr(message) };
    if msg_type == ffi::FFX_API_MESSAGE_TYPE_ERROR {
        error!(target: "ashbound::camera", sdk_msg = %decoded, "FidelityFX FSR 3.1 SDK error");
    } else {
        warn!(target: "ashbound::camera", sdk_msg = %decoded, "FidelityFX FSR 3.1 SDK warning");
    }
}

#[cfg(not(windows))]
unsafe fn decode_wide_cstr(mut ptr: *const ffi::FfxWChar) -> String {
    let mut out = String::new();
    while unsafe { *ptr } != 0 {
        let code = unsafe { *ptr } as u32;
        if let Some(ch) = char::from_u32(code) {
            out.push(ch);
        }
        ptr = unsafe { ptr.add(1) };
    }
    out
}

#[cfg(windows)]
unsafe fn decode_wide_cstr(ptr: *const ffi::FfxWChar) -> String {
    let mut len = 0usize;
    while unsafe { *ptr.add(len) } != 0 {
        len += 1;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    String::from_utf16_lossy(slice)
}
