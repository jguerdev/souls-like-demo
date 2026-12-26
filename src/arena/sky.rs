use std::f32::consts::{PI, TAU};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::asset::RenderAssetUsages;
use bevy::light::{EnvironmentMapLight, GeneratedEnvironmentMapLight, Skybox};
use bevy::pbr::generate::{GeneratorBindGroups, GeneratorPipelines, RenderEnvironmentMap};
use bevy::prelude::*;
use bevy::render::render_resource::{
    Extent3d, PipelineCache, TextureDimension, TextureFormat, TextureViewDescriptor,
    TextureViewDimension,
};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on, poll_once};
use tracing::info;

/// Direction toward the sanctuary's low-angle late-dusk sun (~25° elevation cutting diagonally
/// through the North Cathedral Apse to cast long sculptural shadows across the flagstones).
pub const DUSK_SUN_DIRECTION: Vec3 = Vec3::new(-0.46, 0.4226, -0.781);

/// Backwards-compatible alias for [`DUSK_SUN_DIRECTION`].
pub const MOON_DIRECTION: Vec3 = DUSK_SUN_DIRECTION;

/// Cubemap face resolution used when converting `dusk_sky.hdr` for crisp sky clouds and sharp
/// specular IBL reflections on burnished armor and wet cobblestones.
pub const HDRI_CUBEMAP_FACE_SIZE: u32 = 512;

/// Azimuthal rotation (radians) aligning `dusk_sky.hdr`'s solar peak (`lon ≈ +35.9°`) with
/// [`DUSK_SUN_DIRECTION`] (`lon ≈ -120.5°`) behind the North Cathedral Apse.
const HDRI_AZIMUTH_ALIGN_RAD: f32 = 2.729;

/// Shared atomic handshake between `RenderApp` (after `filtering_system`) and the Main World so
/// `GeneratedEnvironmentMapLight` is ONLY retired once all 5 IBL compute pipelines have compiled
/// and genuinely executed on the final cubemap resolution (preventing black unbaked IBL).
#[derive(Resource, Clone, Default)]
pub struct IblBakeTracker {
    inner: Arc<IblBakeTrackerInner>,
}

#[derive(Default)]
struct IblBakeTrackerInner {
    expected_face_size: AtomicU32,
    baked_passes: AtomicU32,
}

impl IblBakeTracker {
    /// Resets the pass counter and sets the target cubemap face size to wait for.
    pub fn reset(&self, expected_face_size: u32) {
        self.inner
            .expected_face_size
            .store(expected_face_size, Ordering::Release);
        self.inner.baked_passes.store(0, Ordering::Release);
    }

    /// Returns the expected cubemap face width (`128` procedural fallback or `512` HDRI).
    pub fn expected_face_size(&self) -> u32 {
        self.inner.expected_face_size.load(Ordering::Acquire)
    }

    /// Increments the count of completed GPU IBL downsampling + filtering frames.
    pub fn record_baked_pass(&self) {
        self.inner.baked_passes.fetch_add(1, Ordering::AcqRel);
    }

    /// Returns how many render frames have genuinely executed the GPU IBL compute passes.
    pub fn baked_passes(&self) -> u32 {
        self.inner.baked_passes.load(Ordering::Acquire)
    }
}

/// Render-world system scheduled immediately after Bevy's `filtering_system` that confirms all 5
/// IBL compute pipelines are compiled and executed on the expected cubemap resolution.
pub fn track_ibl_bake_completion(
    tracker: Res<IblBakeTracker>,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Option<Res<GeneratorPipelines>>,
    query: Query<(&GeneratorBindGroups, &RenderEnvironmentMap)>,
) {
    let Some(pipelines) = pipelines else {
        return;
    };
    let all_ready = pipeline_cache
        .get_compute_pipeline(pipelines.copy)
        .is_some()
        && pipeline_cache
            .get_compute_pipeline(pipelines.downsample_first)
            .is_some()
        && pipeline_cache
            .get_compute_pipeline(pipelines.downsample_second)
            .is_some()
        && pipeline_cache
            .get_compute_pipeline(pipelines.radiance)
            .is_some()
        && pipeline_cache
            .get_compute_pipeline(pipelines.irradiance)
            .is_some();
    if !all_ready {
        return;
    }
    let expected = tracker.expected_face_size();
    if expected == 0 {
        return;
    }
    if query
        .iter()
        .any(|(_, env_map)| env_map.specular_map.texture_descriptor.size.width == expected)
    {
        tracker.record_baked_pass();
    }
}

/// Holds the active late-dusk HDR cubemap handle, optional async equirectangular HDRI source,
/// and background [`AsyncComputeTaskPool`] conversion task so upgrading to 512px never stalls a frame.
#[derive(Resource)]
pub struct SanctuaryEnvironment {
    pub cubemap: Handle<Image>,
    pub source_hdri: Option<Handle<Image>>,
    pub pending_hdri_task: Option<Task<Option<Image>>>,
    pub upgraded_from_hdri: bool,
    /// True once the final IBL cubemap has been genuinely baked on GPU and
    /// `GeneratedEnvironmentMapLight` is retired.
    pub ibl_finalized: bool,
}

/// Deterministic 3D hash returning `[0.0, 1.0]`.
#[inline]
fn hash3(ix: i32, iy: i32, iz: i32) -> f32 {
    let mut n = ix
        .wrapping_mul(374_761_393)
        .wrapping_add(iy.wrapping_mul(668_265_263))
        .wrapping_add(iz.wrapping_mul(2_147_483_647));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) as u32 & 0x00FF_FFFF) as f32 * (1.0 / 16_777_215.0)
}

/// Smooth 3D value noise for seamless spherical cloud strata and atmospheric haze.
#[inline]
fn value_noise_3d(p: Vec3) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let (ix, iy, iz) = (i.x as i32, i.y as i32, i.z as i32);

    let c000 = hash3(ix, iy, iz);
    let c100 = hash3(ix + 1, iy, iz);
    let c010 = hash3(ix, iy + 1, iz);
    let c110 = hash3(ix + 1, iy + 1, iz);
    let c001 = hash3(ix, iy, iz + 1);
    let c101 = hash3(ix + 1, iy, iz + 1);
    let c011 = hash3(ix, iy + 1, iz + 1);
    let c111 = hash3(ix + 1, iy + 1, iz + 1);

    let x00 = c000 + (c100 - c000) * u.x;
    let x10 = c010 + (c110 - c010) * u.x;
    let x01 = c001 + (c101 - c001) * u.x;
    let x11 = c011 + (c111 - c011) * u.x;
    let y0 = x00 + (x10 - x00) * u.y;
    let y1 = x01 + (x11 - x01) * u.y;
    y0 + (y1 - y0) * u.z
}

/// 4-octave fractal Brownian motion for turbulent Lothric/Irithyll storm cloud decks.
fn fbm3(mut p: Vec3) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.52;
    for _ in 0..4 {
        sum += amp * value_noise_3d(p);
        p = p * 2.07 + Vec3::new(13.7, -7.3, 5.1);
        amp *= 0.5;
    }
    sum
}

/// Maps cubemap face index (`0..6` = `+X, -X, +Y, -Y, +Z, -Z`) and normalized `u, v in [-1, 1]`
/// to a seamless 3D unit direction vector matching WebGPU/Vulkan cubemap conventions.
#[inline]
fn cubemap_face_dir(face: u32, u: f32, v: f32) -> Vec3 {
    let raw = match face {
        0 => Vec3::new(1.0, -v, -u),
        1 => Vec3::new(-1.0, -v, u),
        2 => Vec3::new(u, 1.0, v),
        3 => Vec3::new(u, -1.0, -v),
        4 => Vec3::new(u, -v, 1.0),
        _ => Vec3::new(-u, -v, -1.0),
    };
    raw.normalize()
}

/// Evaluates the procedural dark-fantasy late-dusk twilight sky + low solar corona in linear HDR
/// (used immediately at startup and whenever `assets/environment/dusk_sky.hdr` is absent).
fn eval_ds3_sky_hdr(dir: Vec3, sun_dir: Vec3) -> [f32; 4] {
    let elev = dir.y;
    let sun_dot = dir.dot(sun_dir).clamp(-1.0, 1.0);
    let sun_pos = sun_dot.max(0.0);

    // Deep Lothric/Irithyll indigo zenith -> moody slate twilight -> smoldering amber-dusk horizon
    let zenith = Vec3::new(0.036, 0.058, 0.130);
    let mid_sky = Vec3::new(0.090, 0.125, 0.215);
    let horizon_haze = Vec3::new(0.19, 0.175, 0.225);
    let warm_sun_haze = Vec3::new(1.05, 0.44, 0.15);
    let ground_bounce = Vec3::new(0.055, 0.060, 0.082);

    let mut col = if elev >= 0.0 {
        let h_blend = (1.0 - elev).powf(2.9);
        let z_blend = elev.powf(0.55);
        mid_sky.lerp(zenith, z_blend).lerp(horizon_haze, h_blend)
    } else {
        let g = (-elev * 4.5).clamp(0.0, 1.0);
        horizon_haze.lerp(ground_bounce, g)
    };

    if elev > -0.05 {
        let horizon_fade = ((elev + 0.04) / 0.18).clamp(0.0, 1.0);
        // Two layered storm cloud decks: lower brooding shelf + upper streaky twilight strata
        let cloud_pos = Vec3::new(dir.x * 2.6, dir.y * 5.2, dir.z * 2.6);
        let n1 = fbm3(cloud_pos + Vec3::new(1.2, 0.4, -2.3));
        let n2 = fbm3(cloud_pos * 2.15 + Vec3::new(-4.1, 2.7, 3.8));
        let cloud_density = ((n1 * 0.62 + n2 * 0.38 - 0.35) * 2.35).clamp(0.0, 1.0);

        let cloud_shade = Vec3::new(0.030, 0.038, 0.068);
        let cloud_silver =
            Vec3::new(0.28, 0.25, 0.30) + Vec3::new(1.35, 0.56, 0.18) * sun_pos.powi(3);
        let rim_t = (n2 * 1.45 - 0.32).clamp(0.0, 1.0);
        let cloud_col = cloud_shade.lerp(cloud_silver, rim_t * (0.35 + 0.65 * sun_pos));
        col = col.lerp(cloud_col, cloud_density * 0.80 * horizon_fade);

        let horizon_band = (-(elev * 5.2).powi(2)).exp();
        let sun_azimuth = (sun_dot * 0.5 + 0.5).clamp(0.0, 1.0).powi(3);
        col += warm_sun_haze * horizon_band * (0.04 + 0.58 * sun_azimuth);
    }

    let sp2 = sun_pos * sun_pos;
    let sp4 = sp2 * sp2;
    let sp8 = sp4 * sp4;
    let sp64 = {
        let sp16 = sp8 * sp8;
        let sp32 = sp16 * sp16;
        sp32 * sp32
    };
    let sun_disc = ((sun_dot - 0.9972) * (1.0 / 0.0018)).clamp(0.0, 1.0);
    col += Vec3::new(1.02, 0.58, 0.24) * (sp8 * 0.46 + sp64 * 2.1);
    col += Vec3::new(6.8, 4.5, 2.2) * sun_disc;

    [col.x.max(0.0), col.y.max(0.0), col.z.max(0.0), 1.0]
}

/// Packages pre-encoded RGBA32F little-endian byte data for 6 stacked square faces into a Bevy Cube [`Image`].
fn build_cubemap_image_from_bytes(face_size: u32, bytes: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: face_size,
            height: face_size,
            depth_or_array_layers: 6,
        },
        TextureDimension::D2,
        bytes,
        TextureFormat::Rgba32Float,
        RenderAssetUsages::default(),
    );
    img.texture_view_descriptor = Some(TextureViewDescriptor {
        dimension: Some(TextureViewDimension::Cube),
        ..default()
    });
    img
}

/// Appends one RGBA32F pixel directly into `out` in little-endian byte order.
#[inline]
fn push_rgba32f_bytes(out: &mut Vec<u8>, rgba: [f32; 4]) {
    out.extend_from_slice(&rgba[0].to_le_bytes());
    out.extend_from_slice(&rgba[1].to_le_bytes());
    out.extend_from_slice(&rgba[2].to_le_bytes());
    out.extend_from_slice(&rgba[3].to_le_bytes());
}

/// Generates the procedural Dark Souls 3 ash-twilight HDR cubemap synchronously at startup.
pub fn generate_procedural_ds3_cubemap(face_size: u32) -> Image {
    let mut bytes = Vec::with_capacity((face_size as usize) * (face_size as usize) * 6 * 16);
    let sun_dir = DUSK_SUN_DIRECTION.normalize();
    let inv_size = 2.0 / face_size as f32;

    for face in 0..6_u32 {
        for y in 0..face_size {
            let v = (y as f32 + 0.5) * inv_size - 1.0;
            for x in 0..face_size {
                let u = (x as f32 + 0.5) * inv_size - 1.0;
                let dir = cubemap_face_dir(face, u, v);
                push_rgba32f_bytes(&mut bytes, eval_ds3_sky_hdr(dir, sun_dir));
            }
        }
    }
    build_cubemap_image_from_bytes(face_size, bytes)
}

/// Fast bilinear sample of a pre-validated `Rgba32Float` equirectangular buffer.
#[inline]
fn sample_equirect_rgba32f_unchecked(
    data: &[u8],
    w: usize,
    h: usize,
    dir: Vec3,
    lon_offset: f32,
) -> Vec3 {
    const INV_TAU: f32 = 1.0 / TAU;
    const INV_PI: f32 = 1.0 / PI;

    let lon = dir.z.atan2(dir.x) + lon_offset;
    let lat = dir.y.clamp(-1.0, 1.0).asin();
    let u = (lon * INV_TAU + 0.5).rem_euclid(1.0);
    let v = (0.5 - lat * INV_PI).clamp(0.0, 0.9999);

    let fx = u * w as f32;
    let fy = v * (h - 1) as f32;
    let x0 = (fx as usize) % w;
    let x1 = if x0 + 1 == w { 0 } else { x0 + 1 };
    let y0 = (fy as usize).min(h - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - fx.floor();
    let ty = fy - fy.floor();

    let read_px = |x: usize, y: usize| -> Vec3 {
        let base = (y * w + x) * 16;
        let r = f32::from_le_bytes([data[base], data[base + 1], data[base + 2], data[base + 3]]);
        let g = f32::from_le_bytes([
            data[base + 4],
            data[base + 5],
            data[base + 6],
            data[base + 7],
        ]);
        let b = f32::from_le_bytes([
            data[base + 8],
            data[base + 9],
            data[base + 10],
            data[base + 11],
        ]);
        Vec3::new(r.clamp(0.0, 24.0), g.clamp(0.0, 24.0), b.clamp(0.0, 24.0))
    };

    let c00 = read_px(x0, y0);
    let c10 = read_px(x1, y0);
    let c01 = read_px(x0, y1);
    let c11 = read_px(x1, y1);
    c00.lerp(c10, tx).lerp(c01.lerp(c11, tx), ty)
}

/// Evaluates one cubemap face (`face in 0..6`) from raw `Rgba32Float` equirectangular HDRI bytes
/// into packed little-endian RGBA32F bytes.
fn build_cubemap_face_from_hdri_bytes(
    face: u32,
    width: usize,
    height: usize,
    data: &[u8],
    face_size: u32,
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((face_size as usize) * (face_size as usize) * 16);
    let sun_dir = DUSK_SUN_DIRECTION.normalize();
    let inv_size = 2.0 / face_size as f32;

    // Deep cinematic Dark Souls 3 / Witcher 3 twilight palette: rich indigo zenith, brooding
    // storm clouds with copper-amber undersides, soft ground bounce for metallic armor fill,
    // and balanced solar corona behind the North Apse.
    let zenith_sky = Vec3::new(0.085, 0.145, 0.30);
    let mid_sky = Vec3::new(0.175, 0.24, 0.41);
    let horizon_sky = Vec3::new(0.30, 0.26, 0.33);
    let dusk_gold = Vec3::new(1.55, 0.72, 0.28);
    let ground_col = Vec3::new(0.088, 0.095, 0.128);
    let hdri_grade = Vec3::new(0.90, 0.98, 1.30);
    let c_dark = Vec3::new(0.068, 0.086, 0.142);

    for y in 0..face_size {
        let v = (y as f32 + 0.5) * inv_size - 1.0;
        for x in 0..face_size {
            let u = (x as f32 + 0.5) * inv_size - 1.0;
            let dir = cubemap_face_dir(face, u, v);
            let elev = dir.y;
            let sun_dot = dir.dot(sun_dir).clamp(-1.0, 1.0);
            let sun_pos = sun_dot.max(0.0);

            let sky_base = if elev >= 0.0 {
                let z_t = elev.powf(0.52);
                let one_minus = 1.0 - elev;
                let h_t = one_minus * one_minus * one_minus;
                mid_sky.lerp(zenith_sky, z_t).lerp(horizon_sky, h_t)
            } else {
                let g_t = (-elev * 4.5).clamp(0.0, 1.0);
                horizon_sky.lerp(ground_col, g_t)
            };

            let hdri_sky_mask = ((elev - 0.06) * (1.0 / 0.14)).clamp(0.0, 1.0);
            let mut col = if hdri_sky_mask > 0.0 {
                let raw = sample_equirect_rgba32f_unchecked(
                    data,
                    width,
                    height,
                    dir,
                    HDRI_AZIMUTH_ALIGN_RAD,
                );
                let hdri_graded = raw.min(Vec3::splat(3.2)) * hdri_grade;
                sky_base.lerp(sky_base * 0.45 + hdri_graded * 0.52, hdri_sky_mask)
            } else {
                sky_base
            };

            if elev > 0.01 {
                let horizon_fade = ((elev - 0.01) * (1.0 / 0.16)).clamp(0.0, 1.0);
                let cp = Vec3::new(dir.x * 2.7, dir.y * 5.4, dir.z * 2.7);
                let c1 = value_noise_3d(cp + Vec3::new(1.4, 0.3, -2.1));
                let c2 = value_noise_3d(cp * 2.2 + Vec3::new(-3.7, 2.1, 4.3));
                let c3 = value_noise_3d(cp * 4.3 + Vec3::new(5.1, -1.9, -2.7));
                let cloud = ((c1 * 0.56 + c2 * 0.30 + c3 * 0.14 - 0.40) * 2.6).clamp(0.0, 1.0);
                let c_lit = Vec3::new(0.40, 0.38, 0.46)
                    + Vec3::new(1.65, 0.72, 0.24) * (sun_pos * sun_pos * sun_pos);
                let edge_lit = ((c2 * 0.8 + c3 * 0.5) - 0.24).clamp(0.0, 1.0);
                let c_col = c_dark.lerp(c_lit, edge_lit * (0.38 + 0.62 * sun_pos));
                col = col.lerp(c_col, cloud * 0.72 * horizon_fade);
            }

            let hb_x = elev * 5.2;
            let horizon_band = (-(hb_x * hb_x)).exp();
            let sun_hemi_lin = (sun_dot * 0.5 + 0.5).clamp(0.0, 1.0);
            let sun_hemi_pow = sun_hemi_lin * sun_hemi_lin * sun_hemi_lin;
            col += dusk_gold * horizon_band * (0.05 + 0.68 * sun_hemi_pow);

            let sp2 = sun_pos * sun_pos;
            let sp4 = sp2 * sp2;
            let sp8 = sp4 * sp4;
            let sp64 = {
                let sp16 = sp8 * sp8;
                let sp32 = sp16 * sp16;
                sp32 * sp32
            };
            let sun_disc = ((sun_dot - 0.9974) * (1.0 / 0.0016)).clamp(0.0, 1.0);
            col += Vec3::new(1.04, 0.60, 0.25) * (sp8 * 0.58 + sp64 * 2.4);
            col += Vec3::new(7.8, 5.2, 2.6) * sun_disc;

            push_rgba32f_bytes(
                &mut bytes,
                [col.x.max(0.0), col.y.max(0.0), col.z.max(0.0), 1.0],
            );
        }
    }

    bytes
}

/// Converts raw `Rgba32Float` equirectangular HDRI pixel bytes into a `face_size`-px late-dusk
/// HDR cubemap. Designed to run off the main thread on [`AsyncComputeTaskPool`] with zero
/// intermediate `Vec<f32>` allocations.
pub fn build_cubemap_from_hdri_bytes(
    width: usize,
    height: usize,
    data: &[u8],
    face_size: u32,
) -> Option<Image> {
    if width == 0 || height == 0 || face_size == 0 || data.len() < width * height * 16 {
        return None;
    }

    let mut bytes = Vec::with_capacity((face_size as usize) * (face_size as usize) * 6 * 16);
    for face in 0..6_u32 {
        let face_bytes = build_cubemap_face_from_hdri_bytes(face, width, height, data, face_size);
        bytes.extend_from_slice(&face_bytes);
    }

    Some(build_cubemap_image_from_bytes(face_size, bytes))
}

/// Spawns 6 parallel per-face cubemap conversion jobs on [`AsyncComputeTaskPool`] sharing the
/// equirectangular HDRI bytes via `Arc<[u8]>`, assembling the final `512px` cubemap off-thread.
fn spawn_parallel_hdri_cubemap_task(
    width: usize,
    height: usize,
    data: Vec<u8>,
    face_size: u32,
) -> Task<Option<Image>> {
    let pool = AsyncComputeTaskPool::get();
    if width == 0 || height == 0 || face_size == 0 || data.len() < width * height * 16 {
        return pool.spawn(async { None });
    }
    let shared: Arc<[u8]> = Arc::from(data);
    let face_tasks: Vec<Task<Vec<u8>>> = (0..6_u32)
        .map(|face| {
            let buf = Arc::clone(&shared);
            pool.spawn(async move {
                build_cubemap_face_from_hdri_bytes(face, width, height, &buf, face_size)
            })
        })
        .collect();

    pool.spawn(async move {
        let mut bytes = Vec::with_capacity((face_size as usize) * (face_size as usize) * 6 * 16);
        for task in face_tasks {
            let face_bytes = task.await;
            bytes.extend_from_slice(&face_bytes);
        }
        Some(build_cubemap_image_from_bytes(face_size, bytes))
    })
}

/// Initializes [`SanctuaryEnvironment`] with an immediate late-dusk HDR cubemap and queues
/// `assets/environment/dusk_sky.hdr` for non-blocking background upgrade to `512px` per face.
pub fn setup_sanctuary_environment(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    mut images: ResMut<Assets<Image>>,
) {
    let cubemap = images.add(generate_procedural_ds3_cubemap(128));
    let source_hdri = if Path::new("assets/environment/dusk_sky.hdr").exists() {
        Some(asset_server.load("environment/dusk_sky.hdr"))
    } else {
        None
    };

    commands.insert_resource(SanctuaryEnvironment {
        cubemap,
        source_hdri,
        pending_hdri_task: None,
        upgraded_from_hdri: false,
        ibl_finalized: false,
    });
    info!(
        target: "ashbound::assets",
        "Initialized late-dusk HDR cubemap skybox & IBL environment"
    );
}

type CamerasWithSkyQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut Skybox,
        Option<&'static mut GeneratedEnvironmentMapLight>,
        Option<&'static EnvironmentMapLight>,
    ),
    With<Camera3d>,
>;

/// Attaches [`Skybox`] and [`GeneratedEnvironmentMapLight`] to any `Camera3d` missing them,
/// dispatches HDRI-to-cubemap conversion onto [`AsyncComputeTaskPool`] once `dusk_sky.hdr`
/// finishes loading (zero main-thread stall), swaps in the 512px cubemap when ready, and retires
/// `GeneratedEnvironmentMapLight` after baking completes so Bevy stops running ~1ms/frame of
/// redundant lightprobe compute shaders for our static skybox.
pub fn sync_sanctuary_skybox_and_ibl(
    mut commands: Commands,
    mut env: ResMut<SanctuaryEnvironment>,
    tracker: Option<Res<IblBakeTracker>>,
    mut images: ResMut<Assets<Image>>,
    cameras_without_sky: Query<Entity, (With<Camera3d>, Without<Skybox>)>,
    mut cameras_with_sky: CamerasWithSkyQuery,
) {
    // Fast short-circuit once skybox & static IBL are finalized and attached to all cameras.
    if env.ibl_finalized && cameras_without_sky.is_empty() {
        return;
    }

    // 1. Kick off async cubemap generation as soon as the source equirectangular HDRI loads.
    if !env.upgraded_from_hdri
        && env.pending_hdri_task.is_none()
        && let Some(src_handle) = env.source_hdri.clone()
        && let Some(src_img) = images.get(&src_handle)
    {
        if src_img.texture_descriptor.format == TextureFormat::Rgba32Float
            && let Some(data) = src_img.data.clone()
        {
            let width = src_img.texture_descriptor.size.width as usize;
            let height = src_img.texture_descriptor.size.height as usize;
            env.pending_hdri_task = Some(spawn_parallel_hdri_cubemap_task(
                width,
                height,
                data,
                HDRI_CUBEMAP_FACE_SIZE,
            ));
        }
        // Release the raw equirectangular source handle & ~32 MB CPU/GPU buffer immediately.
        env.source_hdri = None;
        let _ = images.remove(&src_handle);
    }

    // 2. Non-blocking poll of the background cubemap task; swap into camera Skybox/IBL when done.
    if let Some(ref mut task) = env.pending_hdri_task
        && let Some(result) = block_on(poll_once(task))
    {
        env.pending_hdri_task = None;
        env.upgraded_from_hdri = true;
        env.ibl_finalized = false;
        if let Some(upgraded) = result {
            let new_handle = images.add(upgraded);
            env.cubemap = new_handle.clone();
            if let Some(ref t) = tracker {
                t.reset(HDRI_CUBEMAP_FACE_SIZE);
            }
            for (cam_e, mut skybox, ibl_opt, _) in &mut cameras_with_sky {
                skybox.image = Some(new_handle.clone());
                if let Some(mut ibl) = ibl_opt {
                    ibl.environment_map = new_handle.clone();
                } else {
                    commands.entity(cam_e).insert(GeneratedEnvironmentMapLight {
                        environment_map: new_handle.clone(),
                        intensity: 900.0,
                        rotation: Quat::IDENTITY,
                        affects_lightmapped_mesh_diffuse: true,
                    });
                }
                // Force Bevy's `generate_environment_map_light` to allocate a matching 512px
                // (10-mip) specular/diffuse IBL texture pair rather than reusing the 128px (8-mip) one.
                commands.entity(cam_e).remove::<EnvironmentMapLight>();
            }
            info!(
                target: "ashbound::assets",
                hdri = "environment/dusk_sky.hdr",
                face_size = HDRI_CUBEMAP_FACE_SIZE,
                "Upgraded Skybox and IBL cubemap from Poly Haven HDRI (async)"
            );
        }
    }

    for cam_e in &cameras_without_sky {
        env.ibl_finalized = false;
        if let Some(ref t) = tracker {
            let expected = if env.upgraded_from_hdri {
                HDRI_CUBEMAP_FACE_SIZE
            } else {
                128
            };
            t.reset(expected);
        }
        commands.entity(cam_e).insert((
            Skybox {
                image: Some(env.cubemap.clone()),
                brightness: 520.0,
                rotation: Quat::IDENTITY,
            },
            GeneratedEnvironmentMapLight {
                environment_map: env.cubemap.clone(),
                intensity: 900.0,
                rotation: Quat::IDENTITY,
                affects_lightmapped_mesh_diffuse: true,
            },
        ));
    }

    // 3. Once the final cubemap (HDRI or procedural fallback) has genuinely been baked by all 5
    // GPU lightprobe compute pipelines for >= 2 render frames, remove `GeneratedEnvironmentMapLight`
    // while keeping the baked `EnvironmentMapLight` so Bevy stops running ~1ms/frame of redundant
    // radiance/irradiance compute shaders every frame.
    let cubemap_final =
        env.upgraded_from_hdri || (env.source_hdri.is_none() && env.pending_hdri_task.is_none());
    if cubemap_final && !cameras_with_sky.is_empty() {
        let all_have_baked = cameras_with_sky
            .iter()
            .all(|(_, _, _, baked)| baked.is_some());
        if all_have_baked && let Some(ref t) = tracker {
            let expected = if env.upgraded_from_hdri {
                HDRI_CUBEMAP_FACE_SIZE
            } else {
                128
            };
            if t.expected_face_size() != expected {
                t.reset(expected);
            } else if t.baked_passes() >= 2 {
                for (cam_e, _, gen_opt, _) in &cameras_with_sky {
                    if gen_opt.is_some() {
                        commands
                            .entity(cam_e)
                            .remove::<GeneratedEnvironmentMapLight>();
                    }
                }
                env.ibl_finalized = true;
                info!(
                    target: "ashbound::assets",
                    face_size = expected,
                    baked_passes = t.baked_passes(),
                    "Finalized static IBL EnvironmentMapLight and retired per-frame generator"
                );
            }
        }
    }
}
