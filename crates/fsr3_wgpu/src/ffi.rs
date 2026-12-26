//! Minimal, auditable `#[repr(C)]` FFI bindings for AMD FidelityFX SDK `ffx_api` v1.1
//! (FSR 3.1 Temporal Upscaling + Vulkan backend).
//!
//! Layout matches `ffx-api/include/ffx_api/{ffx_api.h, ffx_api_types.h, ffx_upscale.h, vk/ffx_api_vk.h}`.

#![allow(dead_code, non_camel_case_types)]

use std::ffi::{c_char, c_void};

use ash::vk;

pub type FfxContext = *mut c_void;
pub type FfxReturnCode = u32;
pub type FfxStructType = u64;

#[cfg(windows)]
pub type FfxWChar = u16;
#[cfg(not(windows))]
pub type FfxWChar = i32;

pub type FfxApiMessage = unsafe extern "C" fn(msg_type: u32, message: *const FfxWChar);

pub const FFX_API_RETURN_OK: FfxReturnCode = 0;
pub const FFX_API_RETURN_ERROR: FfxReturnCode = 1;
pub const FFX_API_RETURN_ERROR_UNKNOWN_DESCTYPE: FfxReturnCode = 2;
pub const FFX_API_RETURN_ERROR_RUNTIME_ERROR: FfxReturnCode = 3;
pub const FFX_API_RETURN_NO_PROVIDER: FfxReturnCode = 4;
pub const FFX_API_RETURN_ERROR_MEMORY: FfxReturnCode = 5;
pub const FFX_API_RETURN_ERROR_PARAMETER: FfxReturnCode = 6;

pub const FFX_API_MESSAGE_TYPE_ERROR: u32 = 0;
pub const FFX_API_MESSAGE_TYPE_WARNING: u32 = 1;

// Descriptor structure type IDs
pub const FFX_API_CONFIGURE_DESC_TYPE_GLOBALDEBUG1: FfxStructType = 0x0000_0001;
pub const FFX_API_CREATE_CONTEXT_DESC_TYPE_BACKEND_VK: FfxStructType = 0x0000_0003;
pub const FFX_API_QUERY_DESC_TYPE_GET_PROVIDER_VERSION: FfxStructType = 0x0000_0006;

pub const FFX_API_CREATE_CONTEXT_DESC_TYPE_UPSCALE: FfxStructType = 0x0001_0000;
pub const FFX_API_DISPATCH_DESC_TYPE_UPSCALE: FfxStructType = 0x0001_0001;
pub const FFX_API_QUERY_DESC_TYPE_UPSCALE_GETUPSCALERATIOFROMQUALITYMODE: FfxStructType =
    0x0001_0002;
pub const FFX_API_QUERY_DESC_TYPE_UPSCALE_GETRENDERRESOLUTIONFROMQUALITYMODE: FfxStructType =
    0x0001_0003;
pub const FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTERPHASECOUNT: FfxStructType = 0x0001_0004;
pub const FFX_API_QUERY_DESC_TYPE_UPSCALE_GETJITTEROFFSET: FfxStructType = 0x0001_0005;
pub const FFX_API_DISPATCH_DESC_TYPE_UPSCALE_GENERATEREACTIVEMASK: FfxStructType = 0x0001_0006;
pub const FFX_API_CONFIGURE_DESC_TYPE_UPSCALE_KEYVALUE: FfxStructType = 0x0001_0007;
pub const FFX_API_QUERY_DESC_TYPE_UPSCALE_GPU_MEMORY_USAGE: FfxStructType = 0x0001_0008;

// Quality modes
pub const FFX_UPSCALE_QUALITY_MODE_NATIVEAA: u32 = 0;
pub const FFX_UPSCALE_QUALITY_MODE_QUALITY: u32 = 1;
pub const FFX_UPSCALE_QUALITY_MODE_BALANCED: u32 = 2;
pub const FFX_UPSCALE_QUALITY_MODE_PERFORMANCE: u32 = 3;
pub const FFX_UPSCALE_QUALITY_MODE_ULTRA_PERFORMANCE: u32 = 4;

// Context creation flags
pub const FFX_UPSCALE_ENABLE_HIGH_DYNAMIC_RANGE: u32 = 1 << 0;
pub const FFX_UPSCALE_ENABLE_DISPLAY_RESOLUTION_MOTION_VECTORS: u32 = 1 << 1;
pub const FFX_UPSCALE_ENABLE_MOTION_VECTORS_JITTER_CANCELLATION: u32 = 1 << 2;
pub const FFX_UPSCALE_ENABLE_DEPTH_INVERTED: u32 = 1 << 3;
pub const FFX_UPSCALE_ENABLE_DEPTH_INFINITE: u32 = 1 << 4;
pub const FFX_UPSCALE_ENABLE_AUTO_EXPOSURE: u32 = 1 << 5;
pub const FFX_UPSCALE_ENABLE_DYNAMIC_RESOLUTION: u32 = 1 << 6;
pub const FFX_UPSCALE_ENABLE_DEBUG_CHECKING: u32 = 1 << 7;

// Surface formats (matches enum FfxApiSurfaceFormat)
pub const FFX_API_SURFACE_FORMAT_UNKNOWN: u32 = 0;
pub const FFX_API_SURFACE_FORMAT_R32G32B32A32_FLOAT: u32 = 3;
pub const FFX_API_SURFACE_FORMAT_R16G16B16A16_FLOAT: u32 = 4;
pub const FFX_API_SURFACE_FORMAT_R32G32_FLOAT: u32 = 6;
pub const FFX_API_SURFACE_FORMAT_R8G8B8A8_UNORM: u32 = 10;
pub const FFX_API_SURFACE_FORMAT_R8G8B8A8_SNORM: u32 = 11;
pub const FFX_API_SURFACE_FORMAT_R8G8B8A8_SRGB: u32 = 12;
pub const FFX_API_SURFACE_FORMAT_B8G8R8A8_UNORM: u32 = 14;
pub const FFX_API_SURFACE_FORMAT_B8G8R8A8_SRGB: u32 = 15;
pub const FFX_API_SURFACE_FORMAT_R11G11B10_FLOAT: u32 = 16;
pub const FFX_API_SURFACE_FORMAT_R10G10B10A2_UNORM: u32 = 17;
pub const FFX_API_SURFACE_FORMAT_R16G16_FLOAT: u32 = 18;
pub const FFX_API_SURFACE_FORMAT_R16_FLOAT: u32 = 21;
pub const FFX_API_SURFACE_FORMAT_R16_UNORM: u32 = 23;
pub const FFX_API_SURFACE_FORMAT_R8_UNORM: u32 = 25;
pub const FFX_API_SURFACE_FORMAT_R8G8_UNORM: u32 = 26;
pub const FFX_API_SURFACE_FORMAT_R32_FLOAT: u32 = 28;
pub const FFX_API_SURFACE_FORMAT_R9G9B9E5_SHAREDEXP: u32 = 29;

// Resource usage flags
pub const FFX_API_RESOURCE_USAGE_READ_ONLY: u32 = 0;
pub const FFX_API_RESOURCE_USAGE_RENDERTARGET: u32 = 1 << 0;
pub const FFX_API_RESOURCE_USAGE_UAV: u32 = 1 << 1;
pub const FFX_API_RESOURCE_USAGE_DEPTHTARGET: u32 = 1 << 2;
pub const FFX_API_RESOURCE_USAGE_STENCILTARGET: u32 = 1 << 5;

// Resource state flags
pub const FFX_API_RESOURCE_STATE_COMMON: u32 = 1 << 0;
pub const FFX_API_RESOURCE_STATE_UNORDERED_ACCESS: u32 = 1 << 1;
pub const FFX_API_RESOURCE_STATE_COMPUTE_READ: u32 = 1 << 2;
pub const FFX_API_RESOURCE_STATE_PIXEL_READ: u32 = 1 << 3;
pub const FFX_API_RESOURCE_STATE_PIXEL_COMPUTE_READ: u32 =
    FFX_API_RESOURCE_STATE_PIXEL_READ | FFX_API_RESOURCE_STATE_COMPUTE_READ;

// Resource types & flags
pub const FFX_API_RESOURCE_FLAGS_NONE: u32 = 0;
pub const FFX_API_RESOURCE_TYPE_TEXTURE2D: u32 = 2;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FfxApiHeader {
    pub type_: FfxStructType,
    pub p_next: *mut FfxApiHeader,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FfxApiDimensions2D {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FfxApiFloatCoords2D {
    pub x: f32,
    pub y: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FfxApiResourceDescription {
    pub type_: u32,
    pub format: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_count: u32,
    pub flags: u32,
    pub usage: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FfxApiResource {
    pub resource: *mut c_void,
    pub description: FfxApiResourceDescription,
    pub state: u32,
}

impl Default for FfxApiResource {
    fn default() -> Self {
        Self {
            resource: std::ptr::null_mut(),
            description: FfxApiResourceDescription::default(),
            state: 0,
        }
    }
}

#[repr(C)]
pub struct FfxCreateBackendVkDesc {
    pub header: FfxApiHeader,
    pub vk_device: vk::Device,
    pub vk_physical_device: vk::PhysicalDevice,
    pub vk_device_proc_addr: vk::PFN_vkGetDeviceProcAddr,
}

#[repr(C)]
pub struct FfxCreateContextDescUpscale {
    pub header: FfxApiHeader,
    pub flags: u32,
    pub max_render_size: FfxApiDimensions2D,
    pub max_upscale_size: FfxApiDimensions2D,
    pub fp_message: Option<FfxApiMessage>,
}

#[repr(C)]
pub struct FfxDispatchDescUpscale {
    pub header: FfxApiHeader,
    pub command_list: *mut c_void,
    pub color: FfxApiResource,
    pub depth: FfxApiResource,
    pub motion_vectors: FfxApiResource,
    pub exposure: FfxApiResource,
    pub reactive: FfxApiResource,
    pub transparency_and_composition: FfxApiResource,
    pub output: FfxApiResource,
    pub jitter_offset: FfxApiFloatCoords2D,
    pub motion_vector_scale: FfxApiFloatCoords2D,
    pub render_size: FfxApiDimensions2D,
    pub upscale_size: FfxApiDimensions2D,
    pub enable_sharpening: bool,
    pub sharpness: f32,
    pub frame_time_delta: f32,
    pub pre_exposure: f32,
    pub reset: bool,
    pub camera_near: f32,
    pub camera_far: f32,
    pub camera_fov_angle_vertical: f32,
    pub view_space_to_meters_factor: f32,
    pub flags: u32,
}

#[repr(C)]
pub struct FfxQueryDescUpscaleGetUpscaleRatioFromQualityMode {
    pub header: FfxApiHeader,
    pub quality_mode: u32,
    pub p_out_upscale_ratio: *mut f32,
}

#[repr(C)]
pub struct FfxQueryDescUpscaleGetRenderResolutionFromQualityMode {
    pub header: FfxApiHeader,
    pub display_width: u32,
    pub display_height: u32,
    pub quality_mode: u32,
    pub p_out_render_width: *mut u32,
    pub p_out_render_height: *mut u32,
}

#[repr(C)]
pub struct FfxQueryDescUpscaleGetJitterPhaseCount {
    pub header: FfxApiHeader,
    pub render_width: u32,
    pub display_width: u32,
    pub p_out_phase_count: *mut i32,
}

#[repr(C)]
pub struct FfxQueryDescUpscaleGetJitterOffset {
    pub header: FfxApiHeader,
    pub index: i32,
    pub phase_count: i32,
    pub p_out_x: *mut f32,
    pub p_out_y: *mut f32,
}

#[repr(C)]
pub struct FfxQueryGetProviderVersion {
    pub header: FfxApiHeader,
    pub version_id: u64,
    pub version_name: *const c_char,
}

#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct FfxApiEffectMemoryUsage {
    pub total_usage_in_bytes: u64,
    pub aliasable_usage_in_bytes: u64,
}

#[repr(C)]
pub struct FfxQueryDescUpscaleGetGpuMemoryUsage {
    pub header: FfxApiHeader,
    pub gpu_memory_usage_upscaler: *mut FfxApiEffectMemoryUsage,
}

#[repr(C)]
pub struct FfxAllocationCallbacks {
    pub p_user_data: *mut c_void,
    pub alloc: Option<unsafe extern "C" fn(p_user_data: *mut c_void, size: u64) -> *mut c_void>,
    pub dealloc: Option<unsafe extern "C" fn(p_user_data: *mut c_void, p_mem: *mut c_void)>,
}

unsafe extern "C" {
    pub fn ffxCreateContext(
        context: *mut FfxContext,
        desc: *mut FfxApiHeader,
        mem_cb: *const FfxAllocationCallbacks,
    ) -> FfxReturnCode;

    pub fn ffxDestroyContext(
        context: *mut FfxContext,
        mem_cb: *const FfxAllocationCallbacks,
    ) -> FfxReturnCode;

    pub fn ffxConfigure(context: *mut FfxContext, desc: *const FfxApiHeader) -> FfxReturnCode;

    pub fn ffxQuery(context: *mut FfxContext, desc: *mut FfxApiHeader) -> FfxReturnCode;

    pub fn ffxDispatch(context: *mut FfxContext, desc: *const FfxApiHeader) -> FfxReturnCode;
}
