//! AMD FidelityFX FSR 3.1 Temporal Upscaling (`ffxUpscale`) integration for Bevy `0.20.1`.
//!
//! Mirrors Bevy `0.20.1`'s `DlssInitPlugin` + `DlssPlugin` architecture (`MainPassResolutionOverride`,
//! `TemporalJitter`, `MipBias`, `Core3dSystems::EarlyPostProcess`, and `CameraMainTextureUsages`).
//!
//! # Reactive Mask Note
//! Fast additive VFX (`SlashRibbonVfx`, `ParrySweepArcVfx`, `BrazierFlame`, `AshFogGate`, `HitSpark`)
//! do not write depth or motion vectors. Currently `reactive` is bound as `None` (clean and
//! validation-free in FidelityFX SDK v1.1.4). A dedicated opaque-vs-transparent reactive mask pass
//! via `ffxDispatchDescUpscaleGenerateReactiveMask` is deferred as a clean follow-up once Bevy
//! exposes a pre-transparent color snapshot hook in `Core3d`.

use bevy::camera::Hdr;
use bevy::core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass};
use bevy::prelude::*;
use bevy::render::camera::{MipBias, TemporalJitter};
use serde::{Deserialize, Serialize};

use crate::world::respawn::WorldResetMessage;

#[cfg(feature = "fsr3")]
mod gpu {
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use bevy::camera::{
        Camera3d, CameraMainTextureUsages, Hdr, MainPassResolutionOverride, Projection,
    };
    use bevy::core_pipeline::prepass::{DepthPrepass, MotionVectorPrepass, ViewPrepassTextures};
    use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
    use bevy::diagnostic::FrameCount;
    use bevy::math::Vec4Swizzles;
    use bevy::prelude::*;
    use bevy::render::camera::{MipBias, TemporalJitter};
    use bevy::render::diagnostic::RecordDiagnostics;
    use bevy::render::render_resource::{
        LoadOp, Operations, RenderPassColorAttachment, RenderPassDescriptor, StoreOp, TextureId,
        TextureUsages,
    };
    use bevy::render::renderer::raw_vulkan_init::{
        AdditionalVulkanFeatures, RawVulkanInitSettings,
    };
    use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
    use bevy::render::sync_world::RenderEntity;
    use bevy::render::view::{ExtractedView, ViewTarget, prepare_view_targets};
    use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};
    use tracing::{error, info, warn};

    use super::{Fsr3QualityMode, Fsr3RuntimeStats, Fsr3Supported, Fsr3Upscaler};

    #[derive(Resource, Clone, Default)]
    pub(super) struct SharedFsr3Stats(pub Arc<Mutex<Fsr3RuntimeStats>>);

    #[derive(Component, Clone)]
    pub(super) struct ExtractedFsr3Params {
        pub upscaler: Fsr3Upscaler,
        pub camera_near: f32,
        pub camera_fov: f32,
        pub frame_time_delta_ms: f32,
    }

    #[derive(Component)]
    pub(super) struct Fsr3RenderContext {
        pub context: Mutex<fsr3_wgpu::Fsr3UpscalerContext>,
        pub render_resolution: UVec2,
        pub display_resolution: UVec2,
        pub quality: Fsr3QualityMode,
        pub flags: fsr3_wgpu::Fsr3CreateFlags,
        pub needs_initial_reset: Mutex<bool>,
        pub initialized_outputs: Mutex<HashSet<TextureId>>,
    }

    pub(super) fn register_raw_vulkan_callbacks(app: &mut App) {
        let mut raw_vulkan_settings = app
            .world_mut()
            .get_resource_or_init::<RawVulkanInitSettings>();

        // SAFETY: `register_instance_extensions` only adds supported instance extensions and never
        // removes existing extensions or features.
        unsafe {
            raw_vulkan_settings.add_create_instance_callback(
                move |args, _additional_vulkan_features| {
                    fsr3_wgpu::register_instance_extensions(args);
                },
            );
        }

        // SAFETY: `register_device_extensions` only enables adapter-supported Vulkan extensions
        // needed by `ffx_backend_vk` and never disables existing extensions or features.
        unsafe {
            raw_vulkan_settings.add_create_device_callback(
                move |args, adapter, additional_vulkan_features| {
                    if fsr3_wgpu::register_device_extensions(args, adapter) {
                        additional_vulkan_features.insert::<Fsr3Supported>();
                    } else {
                        additional_vulkan_features.remove::<Fsr3Supported>();
                    }
                },
            );
        }
    }

    pub(super) fn finish_render_plugin(app: &mut App) {
        let supported = app
            .sub_app(RenderApp)
            .world()
            .get_resource::<AdditionalVulkanFeatures>()
            .is_some_and(|f| f.has::<Fsr3Supported>());

        if !supported {
            warn!(
                target: "ashbound::startup",
                "AMD FidelityFX FSR 3.1 not supported on current GPU/backend; keeping standard AA"
            );
            return;
        }

        info!(
            target: "ashbound::startup",
            "AMD FidelityFX FSR 3.1 Temporal Upscaling supported and enabled on Vulkan device"
        );

        let shared_stats = SharedFsr3Stats::default();
        app.insert_resource(Fsr3Supported)
            .insert_resource(shared_stats.clone());

        app.sub_app_mut(RenderApp)
            .insert_resource(shared_stats)
            .add_systems(ExtractSchedule, extract_fsr3)
            .add_systems(
                Render,
                prepare_fsr3
                    .in_set(RenderSystems::PrepareViews)
                    .before(prepare_view_targets),
            )
            .add_systems(
                Core3d,
                fsr3_upscale_node.in_set(Core3dSystems::EarlyPostProcess),
            );
    }

    pub(super) fn sync_runtime_stats_to_main(
        shared: Option<Res<SharedFsr3Stats>>,
        mut stats: ResMut<Fsr3RuntimeStats>,
    ) {
        let Some(shared) = shared else {
            return;
        };
        if let Ok(guard) = shared.0.lock() {
            let changed = stats.active != guard.active
                || stats.quality != guard.quality
                || stats.render_resolution != guard.render_resolution
                || stats.display_resolution != guard.display_resolution
                || stats.dispatches != guard.dispatches
                || stats.provider_version != guard.provider_version;
            if changed {
                stats.active = guard.active;
                stats.quality = guard.quality;
                stats.render_resolution = guard.render_resolution;
                stats.display_resolution = guard.display_resolution;
                stats.dispatches = guard.dispatches;
                if stats.provider_version != guard.provider_version {
                    stats.provider_version.clone_from(&guard.provider_version);
                }
            }
        }
    }

    fn extract_fsr3(
        mut commands: Commands,
        mut main_world: ResMut<MainWorld>,
        cleanup_query: Query<Has<ExtractedFsr3Params>>,
        shared_stats: Res<SharedFsr3Stats>,
    ) {
        let real_dt_ms = main_world
            .get_resource::<Time<Real>>()
            .map(|t| (t.delta_secs() * 1000.0).clamp(0.1, 250.0))
            .unwrap_or(16.667);

        let mut cameras_3d = main_world.query_filtered::<(
            RenderEntity,
            &Camera,
            &Projection,
            Option<&mut Fsr3Upscaler>,
        ), With<Hdr>>();

        let mut any_active = false;
        for (entity, camera, projection, fsr3) in cameras_3d.iter_mut(&mut main_world) {
            let Ok(mut entity_commands) = commands.get_entity(entity) else {
                continue;
            };

            if let (Some(fsr3_comp), Projection::Perspective(persp)) = (fsr3.as_deref(), projection)
                && camera.is_active
            {
                any_active = true;
                entity_commands.insert(ExtractedFsr3Params {
                    upscaler: fsr3_comp.clone(),
                    camera_near: persp.near,
                    camera_fov: persp.fov,
                    frame_time_delta_ms: real_dt_ms,
                });
                if let Some(mut comp) = fsr3 {
                    comp.reset = false;
                }
            } else if cleanup_query.get(entity) == Ok(true) {
                entity_commands.remove::<(
                    ExtractedFsr3Params,
                    Fsr3RenderContext,
                    MainPassResolutionOverride,
                )>();
            }
        }

        if !any_active && let Ok(mut s) = shared_stats.0.lock() {
            s.active = false;
            s.quality = None;
            s.render_resolution = UVec2::ZERO;
        }
    }

    type PrepareFsr3Query<'a> = (
        Entity,
        &'a ExtractedView,
        &'a ExtractedFsr3Params,
        &'a mut Camera3d,
        &'a mut CameraMainTextureUsages,
        &'a mut TemporalJitter,
        &'a mut MipBias,
        Option<&'a MainPassResolutionOverride>,
        Option<&'a mut Fsr3RenderContext>,
    );

    type PrepareFsr3Filter = (
        With<Camera3d>,
        With<TemporalJitter>,
        With<DepthPrepass>,
        With<MotionVectorPrepass>,
    );

    fn prepare_fsr3(
        mut query: Query<PrepareFsr3Query, PrepareFsr3Filter>,
        render_device: Res<RenderDevice>,
        frame_count: Res<FrameCount>,
        shared_stats: Res<SharedFsr3Stats>,
        mut commands: Commands,
    ) {
        for (
            entity,
            view,
            extracted,
            mut camera_3d,
            mut camera_main_texture_usages,
            mut temporal_jitter,
            mut mip_bias,
            current_override,
            mut existing_ctx,
        ) in &mut query
        {
            // FSR 3.1 compute passes write directly to `view_target.destination` via UAV storage.
            camera_main_texture_usages.0 |= TextureUsages::STORAGE_BINDING;

            // Ensure depth prepass texture can be bound as a sampled texture in compute shaders.
            let mut depth_usages = TextureUsages::from(camera_3d.depth_texture_usages);
            depth_usages |= TextureUsages::TEXTURE_BINDING;
            camera_3d.depth_texture_usages = depth_usages.into();

            let display_resolution = view.viewport.zw();
            if display_resolution.x == 0 || display_resolution.y == 0 {
                continue;
            }

            let quality = extracted.upscaler.quality;
            let render_resolution = quality.render_resolution(display_resolution);

            // Bevy uses HDR linear color, reverse-Z depth (`1 -> 0`) with infinite far plane, and
            // render-resolution motion vectors.
            let flags = fsr3_wgpu::Fsr3CreateFlags::HIGH_DYNAMIC_RANGE
                | fsr3_wgpu::Fsr3CreateFlags::DEPTH_INVERTED
                | fsr3_wgpu::Fsr3CreateFlags::DEPTH_INFINITE
                | fsr3_wgpu::Fsr3CreateFlags::AUTO_EXPOSURE;

            let phase_count =
                Fsr3QualityMode::jitter_phase_count(render_resolution.x, display_resolution.x);
            let jitter_px = Fsr3QualityMode::jitter_offset(frame_count.0 as i32, phase_count);

            // Bevy's `TemporalJitter::jitter_projection` adds `offset * (2, -2) / view_size` to
            // `clip_from_view.z_axis.{x, y}` where `clip.w = -z`, which shifts NDC by `-offset`.
            // Negating `jitter_px` here aligns Bevy's projection matrix with AMD's Halton formula
            // so `(-temporal_jitter.offset)` equals `jitter_px` during `ffxDispatch`.
            temporal_jitter.offset = -jitter_px;
            // Clamp negative LOD bias to -1.5 so 2K/4K KTX2 textures stay crisp without
            // excessive texture-cache thrashing at Performance/Ultra Performance ratios.
            mip_bias.0 =
                Fsr3QualityMode::mip_bias(render_resolution.x, display_resolution.x).max(-1.5);

            let needs_recreate = match existing_ctx.as_deref() {
                Some(ctx) => {
                    ctx.render_resolution != render_resolution
                        || ctx.display_resolution != display_resolution
                        || ctx.flags != flags
                }
                None => true,
            };

            if needs_recreate {
                // Drop any old FSR context cleanly before allocating the new one.
                if existing_ctx.is_some() {
                    commands.entity(entity).remove::<Fsr3RenderContext>();
                }
                let create_started = Instant::now();
                match fsr3_wgpu::Fsr3UpscalerContext::new(
                    render_device.wgpu_device(),
                    render_resolution.to_array(),
                    display_resolution.to_array(),
                    flags,
                ) {
                    Ok(ctx) => {
                        let version = ctx.provider_version().to_string();
                        info!(
                            target: "ashbound::camera",
                            elapsed_ms = format_args!("{:.2}", create_started.elapsed().as_secs_f64() * 1000.0),
                            quality = quality.display_name(),
                            render_w = render_resolution.x,
                            render_h = render_resolution.y,
                            display_w = display_resolution.x,
                            display_h = display_resolution.y,
                            phase_count,
                            mip_bias = format_args!("{:.3}", mip_bias.0),
                            "Prepared FSR 3.1 context ({}x{} -> {}x{})",
                            render_resolution.x,
                            render_resolution.y,
                            display_resolution.x,
                            display_resolution.y
                        );
                        if let Ok(mut s) = shared_stats.0.lock() {
                            s.active = true;
                            s.quality = Some(quality);
                            s.render_resolution = render_resolution;
                            s.display_resolution = display_resolution;
                            s.provider_version = version;
                        }
                        commands.entity(entity).insert((
                            Fsr3RenderContext {
                                context: Mutex::new(ctx),
                                render_resolution,
                                display_resolution,
                                quality,
                                flags,
                                needs_initial_reset: Mutex::new(true),
                                initialized_outputs: Mutex::new(HashSet::new()),
                            },
                            MainPassResolutionOverride(render_resolution),
                        ));
                    }
                    Err(err) => {
                        error!(
                            target: "ashbound::camera",
                            error = %err,
                            "Failed to create AMD FidelityFX FSR 3.1 context"
                        );
                        commands
                            .entity(entity)
                            .remove::<MainPassResolutionOverride>();
                    }
                }
            } else if let Some(ctx) = existing_ctx.as_deref_mut() {
                let quality_changed = ctx.quality != quality;
                ctx.quality = quality;
                if current_override.is_none_or(|ov| ov.0 != render_resolution) {
                    commands
                        .entity(entity)
                        .insert(MainPassResolutionOverride(render_resolution));
                }
                if quality_changed && let Ok(mut s) = shared_stats.0.lock() {
                    s.active = true;
                    s.quality = Some(quality);
                    s.render_resolution = render_resolution;
                    s.display_resolution = display_resolution;
                }
            }
        }
    }

    fn fsr3_upscale_node(
        view: ViewQuery<(
            &ExtractedFsr3Params,
            &Fsr3RenderContext,
            &MainPassResolutionOverride,
            &TemporalJitter,
            &ViewTarget,
            &ViewPrepassTextures,
        )>,
        shared_stats: Res<SharedFsr3Stats>,
        mut ctx: RenderContext,
    ) {
        let (extracted, fsr3_ctx, res_override, temporal_jitter, view_target, prepass_textures) =
            view.into_inner();

        let (Some(depth_tex), Some(mv_tex)) =
            (&prepass_textures.depth, &prepass_textures.motion_vectors)
        else {
            return;
        };

        let post_write = view_target.post_process_write();

        // Ensure wgpu's internal `TextureInitTracker` marks `destination` as initialized the very
        // first time a given texture ID is used as an FSR 3.1 UAV output; otherwise wgpu would
        // inject a lazy clear-to-black before downstream Bloom/Tonemapping reads it.
        let dest_id = post_write.destination_texture.id();
        let needs_init_clear = fsr3_ctx
            .initialized_outputs
            .lock()
            .map(|mut set| set.insert(dest_id))
            .unwrap_or(false);
        if needs_init_clear {
            let _init_pass = ctx
                .command_encoder()
                .begin_render_pass(&RenderPassDescriptor {
                    label: Some("fsr3_output_init_clear"),
                    color_attachments: &[Some(RenderPassColorAttachment {
                        view: post_write.destination,
                        depth_slice: None,
                        resolve_target: None,
                        ops: Operations {
                            load: LoadOp::Clear(Default::default()),
                            store: StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
        }

        let diagnostics = ctx.diagnostic_recorder();
        let diagnostics = diagnostics.as_deref();
        let time_span = diagnostics.time_span(ctx.command_encoder(), "fsr3_upscale");

        let render_resolution = res_override.0;
        let display_resolution = fsr3_ctx.display_resolution;
        let initial_reset = fsr3_ctx
            .needs_initial_reset
            .lock()
            .map(|mut flag| std::mem::replace(&mut *flag, false))
            .unwrap_or(false);

        let wgpu_device = ctx.render_device().wgpu_device().clone();
        let dispatch_params = fsr3_wgpu::Fsr3DispatchParams {
            color: post_write.source_texture,
            depth: &depth_tex.texture.texture,
            motion_vectors: &mv_tex.texture.texture,
            reactive: None,
            output: post_write.destination_texture,
            jitter_offset: (-temporal_jitter.offset).to_array(),
            motion_vector_scale: (-render_resolution.as_vec2()).to_array(),
            render_size: render_resolution.to_array(),
            upscale_size: display_resolution.to_array(),
            enable_sharpening: extracted.upscaler.enable_rcas,
            sharpness: extracted.upscaler.sharpness,
            frame_time_delta_ms: extracted.frame_time_delta_ms,
            pre_exposure: 1.0,
            reset: extracted.upscaler.reset || initial_reset,
            // Per AMD `ffx_fsr3upscaler.cpp` lines 266-282: with
            // `DEPTH_INVERTED | DEPTH_INFINITE`, `cameraNear` MUST be `FLT_MAX` and `cameraFar`
            // holds the perspective camera's near plane distance.
            camera_near: f32::MAX,
            camera_far: extracted.camera_near.max(0.075),
            camera_fov_angle_vertical: extracted.camera_fov,
            view_space_to_meters_factor: 1.0,
        };

        let mut upscaler_guard = fsr3_ctx.context.lock().unwrap();
        match upscaler_guard.dispatch(&wgpu_device, ctx.command_encoder(), dispatch_params) {
            Ok(fsr_cmd_buf) => {
                ctx.add_command_buffer(fsr_cmd_buf);
                if let Ok(mut s) = shared_stats.0.lock() {
                    s.dispatches += 1;
                }
            }
            Err(err) => {
                error!(
                    target: "ashbound::camera",
                    error = %err,
                    "FSR 3.1 dispatch failed"
                );
            }
        }

        time_span.end(ctx.command_encoder());
    }
}

/// Official AMD FidelityFX FSR 3.1 upscaling quality presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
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
    /// All five official FSR 3.1 quality modes ordered from highest image quality to highest FPS.
    pub const ALL: [Self; 5] = [
        Self::NativeAA,
        Self::Quality,
        Self::Balanced,
        Self::Performance,
        Self::UltraPerformance,
    ];

    /// Short uppercase label used in Settings menu segmented controls.
    pub const fn label(self) -> &'static str {
        match self {
            Self::NativeAA => "NATIVE AA",
            Self::Quality => "QUALITY",
            Self::Balanced => "BALANCED",
            Self::Performance => "PERFORMANCE",
            Self::UltraPerformance => "ULTRA PERF",
        }
    }

    /// Human-readable display name for logs and the `F3` Debug HUD.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::NativeAA => "Native AA",
            Self::Quality => "Quality",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
            Self::UltraPerformance => "Ultra Performance",
        }
    }

    /// Parses a CLI mode string (`native`, `quality`, `balanced`, `performance`, `ultra`).
    pub fn from_cli_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "native" | "nativeaa" | "native_aa" => Some(Self::NativeAA),
            "quality" => Some(Self::Quality),
            "balanced" => Some(Self::Balanced),
            "performance" | "perf" => Some(Self::Performance),
            "ultra" | "ultraperf" | "ultra_performance" | "ultra-performance" => {
                Some(Self::UltraPerformance)
            }
            _ => None,
        }
    }

    /// Converts to `fsr3_wgpu::Fsr3QualityMode` when the `fsr3` feature is active.
    #[cfg(feature = "fsr3")]
    pub const fn to_wgpu(self) -> fsr3_wgpu::Fsr3QualityMode {
        match self {
            Self::NativeAA => fsr3_wgpu::Fsr3QualityMode::NativeAA,
            Self::Quality => fsr3_wgpu::Fsr3QualityMode::Quality,
            Self::Balanced => fsr3_wgpu::Fsr3QualityMode::Balanced,
            Self::Performance => fsr3_wgpu::Fsr3QualityMode::Performance,
            Self::UltraPerformance => fsr3_wgpu::Fsr3QualityMode::UltraPerformance,
        }
    }

    /// Returns AMD's official per-dimension upscale ratio (`1.0`, `1.5`, `1.7`, `2.0`, `3.0`).
    pub fn upscale_ratio(self) -> f32 {
        #[cfg(feature = "fsr3")]
        if let Ok(ratio) = fsr3_wgpu::query_upscale_ratio(self.to_wgpu()) {
            return ratio;
        }
        match self {
            Self::NativeAA => 1.0,
            Self::Quality => 1.5,
            Self::Balanced => 1.7,
            Self::Performance => 2.0,
            Self::UltraPerformance => 3.0,
        }
    }

    /// Computes internal render resolution `(width, height)` for `display_resolution` using
    /// AMD's `ffxQueryDescUpscaleGetRenderResolutionFromQualityMode` (or exact equivalent math
    /// when compiled without the `fsr3` feature).
    pub fn render_resolution(self, display_resolution: UVec2) -> UVec2 {
        let dw = display_resolution.x.max(1);
        let dh = display_resolution.y.max(1);
        #[cfg(feature = "fsr3")]
        if let Ok([rw, rh]) = fsr3_wgpu::query_render_resolution([dw, dh], self.to_wgpu()) {
            return UVec2::new(rw.max(1), rh.max(1));
        }
        let ratio = self.upscale_ratio();
        let rw = ((dw as f32) / ratio).floor().max(1.0) as u32;
        let rh = ((dh as f32) / ratio).floor().max(1.0) as u32;
        UVec2::new(rw, rh)
    }

    /// Computes AMD's official jitter phase count `ceil(8.0 * (display_w / render_w)^2)`.
    pub fn jitter_phase_count(render_width: u32, display_width: u32) -> i32 {
        let rw = render_width.max(1);
        let dw = display_width.max(1);
        #[cfg(feature = "fsr3")]
        if let Ok(count) = fsr3_wgpu::query_jitter_phase_count(rw, dw) {
            return count.max(1);
        }
        let scale = (dw as f32) / (rw as f32);
        (8.0 * scale * scale).ceil().max(1.0) as i32
    }

    /// Computes AMD's Halton(2, 3) subpixel jitter offset in pixel coordinates `[-0.5, 0.5]`.
    pub fn jitter_offset(index: i32, phase_count: i32) -> Vec2 {
        let phase = phase_count.max(1);
        #[cfg(feature = "fsr3")]
        if let Ok([jx, jy]) = fsr3_wgpu::query_jitter_offset(index, phase) {
            return Vec2::new(jx, jy);
        }
        let i = (index.rem_euclid(phase) + 1) as u32;
        let jx = halton(i, 2) - 0.5;
        let jy = halton(i, 3) - 0.5;
        Vec2::new(jx, jy)
    }

    /// Computes AMD's official FSR 3 texture mip-bias formula: `-log2(display_w / render_w) - 1.0`.
    pub fn mip_bias(render_width: u32, display_width: u32) -> f32 {
        let ratio = (display_width.max(1) as f32) / (render_width.max(1) as f32);
        -ratio.log2() - 1.0
    }
}

fn halton(mut index: u32, base: u32) -> f32 {
    let mut f = 1.0f32;
    let mut result = 0.0f32;
    let inv_base = 1.0 / (base as f32);
    while index > 0 {
        f *= inv_base;
        result += f * ((index % base) as f32);
        index /= base;
    }
    result
}

/// Camera component enabling AMD FidelityFX FSR 3.1 Temporal Upscaling on a 3D HDR perspective
/// camera. Mutually exclusive with `TemporalAntiAliasing` and `Fxaa`.
#[derive(Component, Debug, Clone)]
#[require(Hdr, DepthPrepass, MotionVectorPrepass, TemporalJitter, MipBias)]
pub struct Fsr3Upscaler {
    pub quality: Fsr3QualityMode,
    /// Built-in RCAS sharpening strength in `[0.0, 1.0]`.
    pub sharpness: f32,
    /// Whether to enable FSR 3.1's integrated RCAS sharpening pass.
    pub enable_rcas: bool,
    /// When `true`, resets FSR 3.1 temporal history for the current frame (automatically cleared
    /// to `false` after extraction).
    pub reset: bool,
}

impl Default for Fsr3Upscaler {
    fn default() -> Self {
        Self {
            quality: Fsr3QualityMode::Quality,
            sharpness: 0.45,
            enable_rcas: true,
            reset: true,
        }
    }
}

/// Marker resource present in the Main World when the binary was built with `--features fsr3`
/// AND the active Vulkan GPU supports AMD FidelityFX FSR 3.1.
#[derive(Resource, Debug, Clone, Copy)]
pub struct Fsr3Supported;

/// Live runtime telemetry for AMD FidelityFX FSR 3.1 (consumed by the `F3` Debug HUD and smoke
/// test summary logs).
#[derive(Resource, Debug, Clone, Default)]
pub struct Fsr3RuntimeStats {
    pub active: bool,
    pub quality: Option<Fsr3QualityMode>,
    pub render_resolution: UVec2,
    pub display_resolution: UVec2,
    pub provider_version: String,
    pub dispatches: u64,
}

/// Must be registered **before** `DefaultPlugins` / `RenderPlugin` to configure Vulkan instance
/// and device extensions required by FidelityFX SDK `ffx_backend_vk`.
#[derive(Default)]
pub struct Fsr3InitPlugin;

impl Plugin for Fsr3InitPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(feature = "fsr3")]
        gpu::register_raw_vulkan_callbacks(app);

        #[cfg(not(feature = "fsr3"))]
        let _ = app;
    }
}

/// Bevy `0.20.1` plugin driving AMD FidelityFX FSR 3.1 Temporal Upscaling.
///
/// Requires [`Fsr3InitPlugin`] to be registered before `DefaultPlugins`. When compiled without the
/// `fsr3` feature or running on an unsupported backend, this plugin gracefully stays dormant and
/// leaves [`Fsr3Supported`] absent.
#[derive(Default)]
pub struct Fsr3Plugin;

impl Plugin for Fsr3Plugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Fsr3RuntimeStats>()
            .add_systems(Update, reset_fsr3_on_world_reset);

        #[cfg(feature = "fsr3")]
        app.add_systems(Update, gpu::sync_runtime_stats_to_main);
    }

    fn finish(&self, app: &mut App) {
        #[cfg(feature = "fsr3")]
        gpu::finish_render_plugin(app);

        #[cfg(not(feature = "fsr3"))]
        let _ = app;
    }
}

/// Automatically flags `Fsr3Upscaler::reset = true` for 1 frame whenever the world resets player
/// and boss transforms discontinuously, preventing single-frame ghosting smears.
fn reset_fsr3_on_world_reset(
    mut reset_reader: MessageReader<WorldResetMessage>,
    mut upscalers: Query<&mut Fsr3Upscaler>,
) {
    if reset_reader.read().next().is_none() {
        return;
    }
    for mut upscaler in &mut upscalers {
        upscaler.reset = true;
    }
}
