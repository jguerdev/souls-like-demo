use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat,
};
use bevy::shader::ShaderRef;

use crate::arena::architecture::with_tangents;
use crate::arena::batching::StaticMeshBatcher;
use crate::arena::materials::generate_rgba8_mipmaps;
use crate::arena::sky::DUSK_SUN_DIRECTION;
use crate::arena::{ARENA_RADIUS, PILLAR_HEIGHT, PILLAR_RADIUS, pillar_positions};

/// GPU uniform block driving synchronized vertex wind sway and backlit subsurface translucency
/// for foliage (grass, withered ferns, hanging ivy, moss) and tattered sanctuary banners.
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct FoliageWindUniform {
    /// `x`: sway_amplitude_m, `y`: wind_speed, `z`: spatial_freq, `w`: flutter_amp
    pub wind_params: Vec4,
    /// `xyz`: normalized world wind direction, `w`: backlit translucency strength
    pub wind_dir_and_sss: Vec4,
    /// `rgb`: warm dusk backlit subsurface tint, `a`: tip color variation
    pub sss_tint: Vec4,
    /// `xyz`: normalized dusk sun direction, `w`: mode (`0.0` = foliage, `1.0` = banner cloth)
    pub sun_dir_and_mode: Vec4,
}

impl Default for FoliageWindUniform {
    fn default() -> Self {
        Self::foliage_default()
    }
}

impl FoliageWindUniform {
    /// Synchronized organic breeze for crevice grass tufts, withered ferns, hanging ivy, and moss.
    pub fn foliage_default() -> Self {
        let wind_dir = Vec3::new(0.82, 0.0, 0.57).normalize();
        let sun_dir = DUSK_SUN_DIRECTION.normalize();
        Self {
            wind_params: Vec4::new(0.075, 1.65, 0.42, 0.020),
            wind_dir_and_sss: Vec4::new(wind_dir.x, wind_dir.y, wind_dir.z, 0.14),
            sss_tint: Vec4::new(0.45, 0.36, 0.12, 0.58),
            sun_dir_and_mode: Vec4::new(sun_dir.x, sun_dir.y, sun_dir.z, 0.0),
        }
    }

    /// Deep traveling cloth-ripple wind for tattered Gothic sanctuary banners hanging from piers.
    pub fn banner_default() -> Self {
        let wind_dir = Vec3::new(0.32, 0.0, 0.95).normalize();
        let sun_dir = DUSK_SUN_DIRECTION.normalize();
        Self {
            wind_params: Vec4::new(0.16, 1.85, 0.28, 0.035),
            wind_dir_and_sss: Vec4::new(wind_dir.x, wind_dir.y, wind_dir.z, 0.12),
            sss_tint: Vec4::new(0.55, 0.18, 0.08, 0.25),
            sun_dir_and_mode: Vec4::new(sun_dir.x, sun_dir.y, sun_dir.z, 1.0),
        }
    }
}

/// Custom Bevy `0.20.1` [`MaterialExtension`] providing GPU vertex wind sway (with exact
/// prepass/motion-vector displacement for TAA & FSR 3.1) and backlit subsurface translucency.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FoliageWindExtension {
    #[uniform(100)]
    pub params: FoliageWindUniform,
}

impl MaterialExtension for FoliageWindExtension {
    fn vertex_shader() -> ShaderRef {
        "shaders/foliage_wind.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "shaders/foliage_wind.wesl".into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        "shaders/foliage_wind.wesl".into()
    }

    fn deferred_vertex_shader() -> ShaderRef {
        "shaders/foliage_wind.wesl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "shaders/foliage_wind.wesl".into()
    }
}

/// Extended PBR wind-animated foliage & banner cloth material.
pub type FoliageWindMaterial = ExtendedMaterial<StandardMaterial, FoliageWindExtension>;

/// Marker on static batched foliage/banner entities allowing `GraphicsQuality` presets to toggle
/// foliage density tiers cleanly (`0` = primary hero overgrowth & banners visible on Medium+,
/// `1` = dense secondary grass/ferns/moss visible on High+).
#[derive(Component, Debug, Clone, Copy)]
pub struct SanctuaryFoliageBatch {
    pub detail_tier: u8,
}

#[inline]
fn hash_f(x: u32, y: u32) -> f32 {
    let mut n = x
        .wrapping_mul(374_761_393)
        .wrapping_add(y.wrapping_mul(668_265_263));
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
}

/// Column of the foliage atlas a card samples. Columns split only `u`, because the wind shader
/// reads `v` as the distance from the root. `scripts/texture_composites.py` packs the same layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoliageCard {
    Grass,
    Fern,
    Ivy,
}

impl FoliageCard {
    pub const ALL: [Self; 3] = [Self::Grass, Self::Fern, Self::Ivy];

    /// `u` range `(left, right)` of this column.
    pub fn u_range(self) -> (f32, f32) {
        match self {
            Self::Grass => (0.0, 0.5),
            Self::Fern => (0.5, 0.75),
            Self::Ivy => (0.75, 1.0),
        }
    }
}

/// Generates the fallback pre-mipped `512x256` foliage atlas ([`FoliageCard`] columns, roots at
/// `v = 0`), an alpha-masked foliage texture pair (`albedo_rgba`,
/// `tangent_normal`) depicting lush weathered dark-fantasy grass/fern/ivy blades with central
/// midrib veins, subtle serrated edges, and rich olive-moss-to-amber-tip gradients.
pub fn make_foliage_card_images() -> (Image, Image) {
    let size = 256_usize;
    let width = size * 2;
    let mut albedo = vec![0_u8; width * size * 4];
    let mut normal = vec![0_u8; width * size * 4];

    for y in 0..size {
        // The first image row is v = 0, the root.
        let v = (y as f32 + 0.5) / size as f32;
        for x in 0..width {
            let atlas_u = (x as f32 + 0.5) / width as f32;
            let (u0, u1) = FoliageCard::ALL
                .map(FoliageCard::u_range)
                .into_iter()
                .find(|&(_, u1)| atlas_u < u1)
                .unwrap_or((0.0, 1.0));
            let u = (atlas_u - u0) / (u1 - u0);
            // 11 slender, gracefully arching dark-fantasy grass blades & serrated leaflets
            let mut best_alpha = 0.0_f32;
            let mut best_rib = 0.0_f32;
            let mut best_nx = 0.0_f32;
            let mut shade_var = 0.0_f32;

            let blades: [(f32, f32, f32, f32); 11] = [
                (0.14, 0.036, -0.09, 0.68),
                (0.22, 0.042, -0.06, 0.86),
                (0.29, 0.034, -0.10, 0.72),
                (0.37, 0.046, -0.03, 0.95),
                (0.44, 0.038, 0.02, 0.82),
                (0.50, 0.048, 0.01, 0.99),
                (0.57, 0.036, 0.05, 0.88),
                (0.64, 0.044, 0.08, 0.92),
                (0.72, 0.034, 0.11, 0.76),
                (0.80, 0.040, 0.07, 0.84),
                (0.87, 0.032, 0.10, 0.64),
            ];
            for (fi, &(cx0, half_w0, bend, max_h)) in blades.iter().enumerate() {
                let lv = (v / max_h).clamp(0.0, 1.2);
                if lv > 1.0 {
                    continue;
                }
                let cx = cx0 + bend * lv * lv;
                let serration =
                    1.0 + 0.14 * (lv * 32.0 + fi as f32 * 1.7).sin() * smoothstep(0.20, 0.65, lv);
                let taper = (1.0 - lv.powf(1.25)) * (0.72 + 0.28 * smoothstep(0.0, 0.14, lv));
                let hw = (half_w0 * taper * serration).max(0.003);
                let dx = (u - cx) / hw;
                let dist = dx.abs();
                if dist < 1.04 {
                    let a = (1.0 - smoothstep(0.68, 1.02, dist)).clamp(0.0, 1.0);
                    if a > best_alpha {
                        best_alpha = a;
                        best_rib = (1.0 - (dist * 4.0).min(1.0)) * 0.45;
                        best_nx = dx.clamp(-1.0, 1.0) * 0.62;
                        shade_var = (fi % 4) as f32 * 0.06;
                    }
                }
            }

            let grain = (hash_f(x as u32, y as u32) - 0.5) * 0.08;
            // Deep grounded Witcher 3 / Dark Souls 3 muted damp moss-olive to withered bronze tip
            let root_col = Vec3::new(0.038, 0.065, 0.028);
            let mid_col = Vec3::new(0.082, 0.125, 0.046);
            let tip_col = Vec3::new(0.175, 0.155, 0.072);
            let base = if v < 0.55 {
                root_col.lerp(mid_col, (v / 0.55).clamp(0.0, 1.0))
            } else {
                mid_col.lerp(tip_col, ((v - 0.55) / 0.45).clamp(0.0, 1.0))
            };
            let rgb =
                (base * (0.92 + best_rib * 0.22 - shade_var + grain)).clamp(Vec3::ZERO, Vec3::ONE);

            let idx = (y * width + x) * 4;
            albedo[idx] = (rgb.x * 255.0) as u8;
            albedo[idx + 1] = (rgb.y * 255.0) as u8;
            albedo[idx + 2] = (rgb.z * 255.0) as u8;
            albedo[idx + 3] = (best_alpha * 255.0) as u8;

            let n = Vec3::new(best_nx, -0.15 + grain * 0.8, 1.0).normalize();
            normal[idx] = ((n.x * 0.5 + 0.5) * 255.0) as u8;
            normal[idx + 1] = ((n.y * 0.5 + 0.5) * 255.0) as u8;
            normal[idx + 2] = ((n.z * 0.5 + 0.5) * 255.0) as u8;
            normal[idx + 3] = 255;
        }
    }

    let make_img = |data: Vec<u8>, fmt: TextureFormat, is_norm: bool| -> Image {
        let mut img = Image::new(
            Extent3d {
                width: width as u32,
                height: size as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            fmt,
            RenderAssetUsages::default(),
        );
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            address_mode_w: ImageAddressMode::ClampToEdge,
            anisotropy_clamp: 8,
            ..ImageSamplerDescriptor::linear()
        });
        generate_rgba8_mipmaps(&mut img, is_norm);
        img
    };

    (
        make_img(albedo, TextureFormat::Rgba8UnormSrgb, false),
        make_img(normal, TextureFormat::Rgba8Unorm, true),
    )
}

/// Generates a procedural pre-mipped `256x256` tattered dark-crimson & gold Gothic sanctuary
/// banner texture pair (`albedo_rgba` with torn bottom tatters in alpha, `woven_normal`).
pub fn make_tattered_banner_images() -> (Image, Image) {
    let size = 256_usize;
    let mut albedo = vec![0_u8; size * size * 4];
    let mut normal = vec![0_u8; size * size * 4];

    for y in 0..size {
        // v = 0 at top crossbar rod, v = 1 at bottom tattered hem
        let v = (y as f32 + 0.5) / size as f32;
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32;
            let weave = ((x % 4) as f32 * 0.25 + (y % 4) as f32 * 0.25).sin() * 0.04;
            let grain = (hash_f(x as u32, y as u32) - 0.5) * 0.07;

            // Swallowtail V-cut + jagged wind-shredded tatters along lower 30%
            let dx = (u - 0.5).abs();
            let swallowtail = 0.72 + dx * 0.34;
            let shred = ((u * 29.0).sin() * 0.055 + (u * 61.0 + 1.4).cos() * 0.032)
                * smoothstep(0.55, 0.85, v);
            let cut_y = swallowtail + shred;
            let mut alpha = if v < cut_y { 1.0 } else { 0.0 };

            // Small worn bullet/arrow fray slits near bottom edge
            let hole = ((u * 19.0 - 0.6).sin() * (v * 23.0 + 0.8).cos()).abs();
            if v > 0.62 && hole > 0.92 {
                alpha = 0.0;
            }
            // Side edge fray
            let edge_fray = 0.025 + 0.018 * (v * 37.0).sin().abs();
            if u < edge_fray || u > 1.0 - edge_fray {
                alpha = 0.0;
            }

            // Deep weathered crimson-burgundy wool with tarnished gold border & sanctuary cross sigil
            let border =
                (u > 0.075 && u < 0.125) || (u > 0.875 && u < 0.925) || (v > 0.04 && v < 0.08);
            let in_cross_v = dx < 0.042 && v > 0.18 && v < 0.58;
            let in_cross_h = dx < 0.175 && (v - 0.32).abs() < 0.032;
            let in_ring = {
                let d = Vec2::new((u - 0.5) * 1.0, (v - 0.32) * 1.4).length();
                (d - 0.18).abs() < 0.018
            };
            let is_gold = border || in_cross_v || in_cross_h || in_ring;

            let base_col = if is_gold {
                Vec3::new(0.52, 0.39, 0.14)
            } else {
                Vec3::new(0.24, 0.048, 0.052)
            };
            let fade_wear = 1.0 - smoothstep(0.45, 0.95, v) * 0.28 + weave + grain;
            let rgb = (base_col * fade_wear).clamp(Vec3::ZERO, Vec3::ONE);

            let idx = (y * size + x) * 4;
            albedo[idx] = (rgb.x * 255.0) as u8;
            albedo[idx + 1] = (rgb.y * 255.0) as u8;
            albedo[idx + 2] = (rgb.z * 255.0) as u8;
            albedo[idx + 3] = (alpha * 255.0) as u8;

            let nx = ((x as f32 * 1.57).sin() * 0.18 + grain * 0.6).clamp(-0.6, 0.6);
            let ny = ((y as f32 * 1.57).cos() * 0.18).clamp(-0.6, 0.6);
            let n = Vec3::new(nx, ny, 1.0).normalize();
            normal[idx] = ((n.x * 0.5 + 0.5) * 255.0) as u8;
            normal[idx + 1] = ((n.y * 0.5 + 0.5) * 255.0) as u8;
            normal[idx + 2] = ((n.z * 0.5 + 0.5) * 255.0) as u8;
            normal[idx + 3] = 255;
        }
    }

    let make_img = |data: Vec<u8>, fmt: TextureFormat, is_norm: bool| -> Image {
        let mut img = Image::new(
            Extent3d {
                width: size as u32,
                height: size as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            data,
            fmt,
            RenderAssetUsages::default(),
        );
        img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::ClampToEdge,
            address_mode_v: ImageAddressMode::ClampToEdge,
            address_mode_w: ImageAddressMode::ClampToEdge,
            anisotropy_clamp: 8,
            ..ImageSamplerDescriptor::linear()
        });
        generate_rgba8_mipmaps(&mut img, is_norm);
        img
    };

    (
        make_img(albedo, TextureFormat::Rgba8UnormSrgb, false),
        make_img(normal, TextureFormat::Rgba8Unorm, true),
    )
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Builds a multi-blade curved 3D crevice grass tuft mesh (`uv.y = 0` at root, `1` at arched tip
/// for GPU wind sway) with upward-biased normals for soft natural terrain blending.
pub fn build_grass_tuft_mesh(radius: f32, height: f32, blade_cards: usize, seed: u32) -> Mesh {
    let cards = blade_cards.max(3);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(cards * 6);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(cards * 6);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(cards * 6);
    let mut indices: Vec<u32> = Vec::with_capacity(cards * 12);
    let (u0, u1) = FoliageCard::Grass.u_range();
    let s = seed as f32 * 1.73;

    for i in 0..cards {
        let fi = i as f32;
        let angle = (fi / cards as f32) * TAU + (s + fi * 1.1).sin() * 0.35;
        let radial_off = radius * (0.12 + 0.32 * ((fi * 2.3 + s).cos() * 0.5 + 0.5));
        let cx = angle.cos() * radial_off;
        let cz = angle.sin() * radial_off;
        let hw = radius * (0.48 + 0.22 * ((fi * 1.7 - s).sin() * 0.5 + 0.5));
        let h = height * (0.76 + 0.42 * ((fi * 3.1 + s).cos() * 0.5 + 0.5));
        let lean = radius * (0.34 + 0.24 * ((fi * 2.9).sin() * 0.5 + 0.5));

        let tx = -angle.sin();
        let tz = angle.cos();
        let ox = angle.cos();
        let oz = angle.sin();
        // Upward-biased soft normal so grass cards never show harsh planar crease shading
        let n = Vec3::new(ox * 0.35, 0.94, oz * 0.35).normalize().to_array();

        let base = positions.len() as u32;
        // Row 0: rooted at y = -0.02 (tucked cleanly into mortar/soil)
        positions.push([cx - tx * hw, -0.02, cz - tz * hw]);
        positions.push([cx + tx * hw, -0.02, cz + tz * hw]);
        // Row 1: mid-height slight outward bow
        positions.push([
            cx - tx * hw * 0.88 + ox * lean * 0.35,
            h * 0.52,
            cz - tz * hw * 0.88 + oz * lean * 0.35,
        ]);
        positions.push([
            cx + tx * hw * 0.88 + ox * lean * 0.35,
            h * 0.52,
            cz + tz * hw * 0.88 + oz * lean * 0.35,
        ]);
        // Row 2: arched swaying tip
        positions.push([
            cx - tx * hw * 0.65 + ox * lean,
            h,
            cz - tz * hw * 0.65 + oz * lean,
        ]);
        positions.push([
            cx + tx * hw * 0.65 + ox * lean,
            h,
            cz + tz * hw * 0.65 + oz * lean,
        ]);

        normals.extend_from_slice(&[n; 6]);
        uvs.extend_from_slice(&[
            [u0, 0.0],
            [u1, 0.0],
            [u0, 0.52],
            [u1, 0.52],
            [u0, 1.0],
            [u1, 1.0],
        ]);
        indices.extend_from_slice(&[
            base,
            base + 1,
            base + 3,
            base,
            base + 3,
            base + 2,
            base + 2,
            base + 3,
            base + 5,
            base + 2,
            base + 5,
            base + 4,
        ]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    with_tangents(mesh)
}

/// Builds a withered dark-fantasy fern cluster with 7 gracefully arching 3-segment fronds.
pub fn build_withered_fern_mesh(radius: f32, height: f32, fronds: usize, seed: u32) -> Mesh {
    let count = fronds.max(5);
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(count * 8);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(count * 8);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(count * 8);
    let mut indices: Vec<u32> = Vec::with_capacity(count * 18);
    let (u0, u1) = FoliageCard::Fern.u_range();
    let s = seed as f32 * 2.11;

    for i in 0..count {
        let fi = i as f32;
        let angle = (fi / count as f32) * TAU + (s + fi).sin() * 0.22;
        let ox = angle.cos();
        let oz = angle.sin();
        let tx = -oz;
        let tz = ox;
        let reach = radius * (0.82 + 0.30 * ((fi * 1.9 + s).cos() * 0.5 + 0.5));
        let peak_h = height * (0.78 + 0.34 * ((fi * 2.7 - s).sin() * 0.5 + 0.5));
        let hw = reach * 0.24;

        let base = positions.len() as u32;
        let rows: [(f32, f32, f32, f32); 4] = [
            (0.04, 0.0, 0.45, 0.0),
            (0.35, 0.68, 1.0, 0.33),
            (0.72, 1.0, 0.85, 0.68),
            (1.0, 0.72, 0.32, 1.0),
        ];
        for (r_frac, h_frac, w_frac, v) in rows {
            let r = reach * r_frac;
            let y = peak_h * h_frac - 0.01;
            let w = hw * w_frac;
            let n = Vec3::new(ox * 0.28, 0.96, oz * 0.28).normalize().to_array();
            positions.push([ox * r - tx * w, y, oz * r - tz * w]);
            positions.push([ox * r + tx * w, y, oz * r + tz * w]);
            normals.extend_from_slice(&[n, n]);
            uvs.extend_from_slice(&[[u0, v], [u1, v]]);
        }
        for seg in 0..3_u32 {
            let r0 = base + seg * 2;
            indices.extend_from_slice(&[r0, r0 + 1, r0 + 3, r0, r0 + 3, r0 + 2]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    with_tangents(mesh)
}

/// Builds a cascading hanging ivy vine cluster anchored at `y = 0` and draping downward to
/// `y = -drop_len` along `+Z` (local outward normal `+Z`), with `uv.y = 0` at top anchor and
/// `1.0` at swaying lower tendrils.
pub fn build_hanging_ivy_vine_mesh(width: f32, drop_len: f32, seed: u32) -> Mesh {
    let strands = 3_usize;
    let segs = 4_usize;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let (u0, u1) = FoliageCard::Ivy.u_range();
    let s = seed as f32 * 1.97;

    for st in 0..strands {
        let fst = st as f32;
        let x_off = (fst - 1.0) * width * 0.44;
        let len = drop_len * (0.72 + 0.36 * ((fst * 2.1 + s).cos() * 0.5 + 0.5));
        let hw = width * 0.36;
        let base = positions.len() as u32;

        for r in 0..=segs {
            let t = r as f32 / segs as f32;
            let y = -t * len;
            let z_bow = 0.04 + (t * PI).sin() * 0.14 + t * 0.08;
            let x_wiggle = x_off + (t * 4.5 + s + fst * 2.0).sin() * width * 0.14;
            // Strands start narrow where they root, so no straight edge shows at the top.
            let w_scale = (0.3 + t * 2.8).min(1.0) * (1.0 - t * 0.32);
            let n = Vec3::new(0.0, 0.22, 0.97).normalize().to_array();
            positions.push([x_wiggle - hw * w_scale, y, z_bow]);
            positions.push([x_wiggle + hw * w_scale, y, z_bow]);
            normals.extend_from_slice(&[n, n]);
            uvs.extend_from_slice(&[[u0, t], [u1, t]]);
        }
        for r in 0..segs as u32 {
            let r0 = base + r * 2;
            indices.extend_from_slice(&[r0, r0 + 1, r0 + 3, r0, r0 + 3, r0 + 2]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    with_tangents(mesh)
}

/// Builds a subdivided hanging tattered sanctuary banner cloth mesh (`y = 0` at iron rod down to
/// `y = -height`), with `uv.y = 0` at top rod and `1.0` at tattered bottom hem for smooth GPU wind waves.
pub fn build_tattered_banner_mesh(width: f32, height: f32) -> Mesh {
    let cols = 5_usize;
    let rows = 9_usize;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity((cols + 1) * (rows + 1));
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity((cols + 1) * (rows + 1));
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity((cols + 1) * (rows + 1));
    let mut indices: Vec<u32> = Vec::with_capacity(cols * rows * 6);

    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        let y = -v * height;
        for c in 0..=cols {
            let u = c as f32 / cols as f32;
            let x = (u - 0.5) * width;
            // Subtle natural vertical drapery pleats
            let pleat_z = (u * PI * 3.0).sin() * 0.045 * (0.25 + 0.75 * v);
            positions.push([x, y, pleat_z]);
            normals.push([0.0, 0.0, 1.0]);
            uvs.push([u, v]);
        }
    }

    let stride = (cols + 1) as u32;
    for r in 0..rows as u32 {
        for c in 0..cols as u32 {
            let a = r * stride + c;
            let b = a + 1;
            let d = (r + 1) * stride + c;
            let e = d + 1;
            indices.extend_from_slice(&[a, b, e, a, e, d]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();
    with_tangents(mesh)
}

/// Anchors of the vines over the coping of the procedural perimeter walls.
pub fn procedural_wall_ivy() -> Vec<Transform> {
    (0..40_usize)
        .step_by(4)
        .map(|i| (i, (i as f32 / 40.0) * TAU + 0.08))
        // Both gateways stay clear.
        .filter(|(_, theta)| theta.cos().abs() <= 0.96)
        .map(|(i, theta)| {
            let radius = ARENA_RADIUS - 0.12;
            let y = if i % 8 == 0 { 2.28 } else { 1.62 };
            Transform::from_xyz(theta.sin() * radius, y, theta.cos() * radius)
                .with_rotation(Quat::from_rotation_y(theta + PI))
        })
        .collect()
}

/// Populates batched static foliage meshes (primary overgrowth tier 0, dense secondary tier 1),
/// tattered sanctuary banners, and banner wrought-iron hanging rods into the provided batchers.
/// All foliage stays strictly around pillar bases, rubble piles, and the outer parapet rim so
/// the playable inner combat floor remains completely clear.
///
/// `wall_ivy` holds the anchors of the vines on the perimeter walls, whose height depends on the
/// walls in use.
pub fn populate_sanctuary_foliage_and_banners(
    wall_ivy: &[Transform],
    foliage_primary: &mut StaticMeshBatcher,
    foliage_dense: &mut StaticMeshBatcher,
    banners_batch: &mut StaticMeshBatcher,
    ironwork_batch: &mut StaticMeshBatcher,
) {
    let grass_small = build_grass_tuft_mesh(0.42, 0.50, 4, 1);
    let grass_tall = build_grass_tuft_mesh(0.56, 0.72, 5, 2);
    let fern_a = build_withered_fern_mesh(0.72, 0.56, 7, 3);
    let fern_b = build_withered_fern_mesh(0.58, 0.44, 6, 4);
    let ivy_long = build_hanging_ivy_vine_mesh(0.58, 2.55, 5);
    let ivy_short = build_hanging_ivy_vine_mesh(0.48, 1.55, 6);

    // 1. Overgrowth hugging all 8 Gothic pillar plinths + cascading ivy vines down the shafts
    for (i, p) in pillar_positions().into_iter().enumerate() {
        let out_dir = Vec3::new(p.x, 0.0, p.z).normalize_or_zero();
        let tangent = Vec3::new(-out_dir.z, 0.0, out_dir.x);

        // Crevice grass & withered ferns nestled against plinth corners (outside collider radius)
        for k in 0..5_usize {
            let a = (k as f32 / 5.0) * TAU + i as f32 * 0.7;
            let r_off = PILLAR_RADIUS * 1.44 + (k % 2) as f32 * 0.24;
            let pos = Vec3::new(p.x + a.cos() * r_off, 0.0, p.z + a.sin() * r_off);
            let tf = Transform::from_translation(pos)
                .with_rotation(Quat::from_rotation_y(a * 1.7 + i as f32))
                .with_scale(Vec3::splat(0.88 + (k % 3) as f32 * 0.14));
            if k % 2 == 0 {
                foliage_primary.push_mesh(if k == 0 { &fern_a } else { &grass_tall }, tf);
            } else {
                foliage_dense.push_mesh(if k == 1 { &fern_b } else { &grass_small }, tf);
            }
        }

        // Mossy grass around the rubble cluster near each pillar
        let rubble_pos = p + out_dir * 2.55 + tangent * (if i % 2 == 0 { 1.8 } else { -1.9 });
        for k in 0..3_usize {
            let a = (k as f32 / 3.0) * TAU + i as f32;
            let gpos = rubble_pos + Vec3::new(a.cos() * 0.82, 0.0, a.sin() * 0.82);
            let tf = Transform::from_translation(gpos)
                .with_rotation(Quat::from_rotation_y(a))
                .with_scale(Vec3::splat(0.95));
            foliage_primary.push_mesh(if k == 0 { &fern_b } else { &grass_small }, tf);
        }

        // Hanging ivy vines draping from upper broken pillar drums
        let broken_h = PILLAR_HEIGHT + 1.4 - ((i * 3) % 4) as f32 * 0.95;
        let ivy_yaw = (-p.x).atan2(-p.z);
        for &side_ang in &[-0.65_f32, 0.72_f32] {
            let theta = ivy_yaw + side_ang;
            let iv_r = PILLAR_RADIUS * 1.03;
            let iv_y = (broken_h * 0.76).clamp(3.2, 6.8);
            let pos = Vec3::new(p.x + theta.sin() * iv_r, iv_y, p.z + theta.cos() * iv_r);
            let tf = Transform::from_translation(pos).with_rotation(Quat::from_rotation_y(theta));
            if side_ang < 0.0 {
                foliage_primary.push_mesh(&ivy_long, tf);
            } else {
                foliage_dense.push_mesh(&ivy_short, tf);
            }
        }
    }

    // 2. Perimeter parapet crevice grass, withered ferns, and coping ivy vines
    let perimeter_clusters = 40_usize;
    for i in 0..perimeter_clusters {
        let theta = (i as f32 / perimeter_clusters as f32) * TAU + 0.08;
        // Leave South Fog-Gate portal threshold clean
        if theta.cos() > 0.96 {
            continue;
        }
        let r = ARENA_RADIUS - 0.55 - ((i * 3) % 4) as f32 * 0.34;
        let pos = Vec3::new(theta.sin() * r, 0.0, theta.cos() * r);
        let tf = Transform::from_translation(pos)
            .with_rotation(Quat::from_rotation_y(theta + i as f32 * 0.9))
            .with_scale(Vec3::splat(0.84 + (i % 4) as f32 * 0.14));

        if i % 3 == 0 {
            foliage_primary.push_mesh(&fern_a, tf);
        } else if i % 3 == 1 {
            foliage_primary.push_mesh(&grass_tall, tf);
        } else {
            foliage_dense.push_mesh(&grass_small, tf);
        }
    }
    for &anchor in wall_ivy {
        foliage_primary.push_mesh(&ivy_short, anchor);
    }

    // 3. Creeping ivy draping down the towering North Cathedral Apse piers
    let apse_z = -(ARENA_RADIUS + 0.65);
    for (idx, &x) in [-7.6_f32, -3.2, 3.2, 7.6].iter().enumerate() {
        let pos = Vec3::new(x, 7.2 + (idx % 2) as f32 * 1.1, apse_z + 0.92);
        foliage_primary.push_mesh(&ivy_long, Transform::from_translation(pos));
    }

    // 4. Tattered wind-blown crimson-and-gold sanctuary banners hanging from the North Apse & pillars
    let banner_mesh = build_tattered_banner_mesh(1.18, 4.15);
    let rod_mesh = with_tangents(Cylinder::new(0.042, 1.52).into());
    let bracket_mesh = with_tangents(Cylinder::new(0.032, 0.55).into());

    // Two grand hero banners flanking the North Cathedral Apse central lancet arch
    for &x in &[-3.2_f32, 3.2_f32] {
        let rod_y = 7.35;
        let banner_z = apse_z + 1.18;
        ironwork_batch.push_mesh(
            &rod_mesh,
            Transform::from_xyz(x, rod_y, banner_z)
                .with_rotation(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
        );
        ironwork_batch.push_mesh(
            &bracket_mesh,
            Transform::from_xyz(x, rod_y, banner_z - 0.25)
                .with_rotation(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
        );
        banners_batch.push_mesh(&banner_mesh, Transform::from_xyz(x, rod_y - 0.04, banner_z));
    }

    // Four weathered sanctuary banners hanging from the inner face of alternating Gothic pillars
    let pillar_banner_mesh = build_tattered_banner_mesh(0.92, 3.25);
    let pillar_rod_mesh = with_tangents(Cylinder::new(0.036, 1.24).into());
    for (i, p) in pillar_positions().into_iter().enumerate() {
        if i % 2 != 0 {
            continue;
        }
        let inward = Vec3::new(-p.x, 0.0, -p.z).normalize_or_zero();
        let yaw = inward.x.atan2(inward.z);
        let rod_pos = Vec3::new(p.x, 5.45, p.z) + inward * (PILLAR_RADIUS + 0.36);
        let rot = Quat::from_rotation_y(yaw);
        ironwork_batch.push_mesh(
            &pillar_rod_mesh,
            Transform::from_translation(rod_pos)
                .with_rotation(rot * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)),
        );
        banners_batch.push_mesh(
            &pillar_banner_mesh,
            Transform::from_translation(rod_pos - Vec3::Y * 0.04).with_rotation(rot),
        );
    }
}
