use std::path::Path;
use std::time::Instant;

use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::image::{ImageAddressMode, ImageLoaderSettings, ImageSampler, ImageSamplerDescriptor};
use bevy::math::Affine2;
use bevy::pbr::{ExtendedMaterial, ParallaxMappingMethod};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use tracing::{info, warn};

use crate::animation::gltf_rig::{BOSS_GLB_ASSET, PLAYER_GLB_ASSET};
use crate::arena::foliage::{
    FoliageWindExtension, FoliageWindMaterial, FoliageWindUniform, make_foliage_card_images,
    make_tattered_banner_images,
};
use crate::arena::{
    ArenaMaterials, BRAZIER_COUNT, BrazierFlameMaterial, BrazierFlameUniform, FogGateMaterial,
    SanctuaryStoneExtension, SanctuaryStoneMaterial, SanctuaryStoneUniform, SunbeamMaterial,
    SunbeamUniform,
};

/// Tracks loaded 2K/4K PBR images awaiting full mipmap-chain generation so high-res tiled stone
/// and metal textures stay razor-sharp without moiré or aliasing at grazing angles.
#[derive(Resource, Default)]
pub(crate) struct PendingMipmapTextures {
    pending: Vec<(Handle<Image>, bool)>, // (handle, is_normal_map)
}

/// Tracks repeating PBR textures whose sampler `anisotropy_clamp` scales with [`GraphicsQuality`]
/// (`1x` on Low, `4x` on Medium, `8x` on High/Ultra).
#[derive(Resource, Default)]
pub struct TrackedAnisotropyImages {
    pub handles: Vec<Handle<Image>>,
}

/// Bundled asset registries needed to initialize [`ArenaMaterials`] at startup.
#[derive(SystemParam)]
pub(crate) struct ArenaMaterialSetupParams<'w> {
    asset_server: Res<'w, AssetServer>,
    images: ResMut<'w, Assets<Image>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    stone_materials: ResMut<'w, Assets<SanctuaryStoneMaterial>>,
    foliage_materials: ResMut<'w, Assets<FoliageWindMaterial>>,
    flame_materials: ResMut<'w, Assets<BrazierFlameMaterial>>,
    fog_gate_materials: ResMut<'w, Assets<FogGateMaterial>>,
    sunbeam_materials: ResMut<'w, Assets<SunbeamMaterial>>,
    mip_queue: ResMut<'w, PendingMipmapTextures>,
    aniso_images: ResMut<'w, TrackedAnisotropyImages>,
}

/// Loads a tiled texture from `assets/<rel_path>` with repeating UV addressing and anisotropic
/// trilinear filtering, returning `None` if the file does not exist on disk.
pub fn load_repeating_texture(
    asset_server: &AssetServer,
    rel_path: &str,
    is_srgb: bool,
) -> Option<Handle<Image>> {
    let disk_path = Path::new("assets").join(rel_path);
    if !disk_path.exists() {
        return None;
    }

    let handle = asset_server
        .load_builder()
        .with_settings(move |settings: &mut ImageLoaderSettings| {
            settings.is_srgb = is_srgb;
            settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: ImageAddressMode::Repeat,
                address_mode_v: ImageAddressMode::Repeat,
                address_mode_w: ImageAddressMode::Repeat,
                anisotropy_clamp: 8,
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load(rel_path.to_string());
    Some(handle)
}

/// Generates a shared tileable `256×256` RGBA8 pre-mipped procedural noise/weathering atlas
/// replacing expensive per-pixel procedural FBM/hash loops in `sanctuary_stone.wesl`,
/// `brazier_flame.wesl`, `soft_mist.wesl`, and `sunbeam.wesl`:
/// - `R`: 3-octave macro low-frequency FBM (periods 4, 8, 16)
/// - `G`: 2-octave mid-frequency FBM (periods 8, 16)
/// - `B`: high-frequency tileable grain/ripple noise (period 32)
/// - `A`: secondary seed-offset 3-octave FBM (puddle basin & domain-warp Y)
pub fn make_tileable_noise_atlas_image() -> Image {
    let size = 256_usize;
    let hash_periodic = |ix: usize, iy: usize, period: usize, seed: u32| -> f32 {
        let px = (ix % period) as u32;
        let py = (iy % period) as u32;
        let mut n = px
            .wrapping_mul(374_761_393)
            .wrapping_add(py.wrapping_mul(668_265_263))
            .wrapping_add(seed.wrapping_mul(1_597_334_677));
        n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
        ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
    };

    let tile_value_noise = |u: f32, v: f32, period: usize, seed: u32| -> f32 {
        let fx = u * period as f32;
        let fy = v * period as f32;
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let tx = fx - fx.floor();
        let ty = fy - fy.floor();
        let sx = tx * tx * (3.0 - 2.0 * tx);
        let sy = ty * ty * (3.0 - 2.0 * ty);
        let a = hash_periodic(x0, y0, period, seed);
        let b = hash_periodic(x0 + 1, y0, period, seed);
        let c = hash_periodic(x0, y0 + 1, period, seed);
        let d = hash_periodic(x0 + 1, y0 + 1, period, seed);
        let x_top = a + (b - a) * sx;
        let x_bot = c + (d - c) * sx;
        x_top + (x_bot - x_top) * sy
    };

    let mut data = vec![0_u8; size * size * 4];
    let inv_size = 1.0 / size as f32;
    for y in 0..size {
        let v = y as f32 * inv_size;
        for x in 0..size {
            let u = x as f32 * inv_size;
            let r = tile_value_noise(u, v, 4, 11) * 0.571_428_6
                + tile_value_noise(u, v, 8, 23) * 0.285_714_3
                + tile_value_noise(u, v, 16, 37) * 0.142_857_1;
            let g = tile_value_noise(u, v, 8, 53) * 0.666_666_7
                + tile_value_noise(u, v, 16, 71) * 0.333_333_3;
            let b = tile_value_noise(u, v, 32, 97);
            let a = tile_value_noise(u, v, 4, 131) * 0.571_428_6
                + tile_value_noise(u, v, 8, 157) * 0.285_714_3
                + tile_value_noise(u, v, 16, 191) * 0.142_857_1;

            let idx = (y * size + x) * 4;
            data[idx] = (r.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data[idx + 1] = (g.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data[idx + 2] = (b.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            data[idx + 3] = (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        }
    }

    let mut img = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        anisotropy_clamp: 1,
        ..ImageSamplerDescriptor::linear()
    });
    generate_rgba8_mipmaps(&mut img, false);
    img
}

/// Generates a deterministic tileable procedural stone/metal albedo texture when external
/// Poly Haven textures are absent.
fn make_procedural_stone_image(base_rgb: [u8; 3], mortar_rgb: [u8; 3]) -> Image {
    let size = 128_u32;
    let mut data = vec![0_u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let mortar = x % 32 < 2 || y % 32 < 2;
            let hash = ((x.wrapping_mul(73856093)) ^ (y.wrapping_mul(19349663))) & 0x1F;
            let grain = hash as i16 - 16;
            let src = if mortar { mortar_rgb } else { base_rgb };
            data[idx] = (src[0] as i16 + grain / 2).clamp(0, 255) as u8;
            data[idx + 1] = (src[1] as i16 + grain / 2).clamp(0, 255) as u8;
            data[idx + 2] = (src[2] as i16 + grain / 2).clamp(0, 255) as u8;
            data[idx + 3] = 255;
        }
    }
    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        ..default()
    });
    img
}

/// Generates a tileable procedural metallic-roughness ORM texture (`R=AO, G=Roughness, B=Metallic=255`)
/// with hammered steel dimples and battle-worn micro-scratches for dark iron & plate armor.
pub fn make_hammered_metal_orm_image(base_rough: u8, variation: i16) -> Image {
    let size = 128_u32;
    let mut data = vec![0_u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let h1 = ((x.wrapping_mul(374_761_393)) ^ (y.wrapping_mul(668_265_263))) >> 16;
            let scratch = if (x.wrapping_add(y.wrapping_mul(3))) % 29 == 0 && (h1 & 3) == 0 {
                -36_i16
            } else {
                0
            };
            let dimple =
                (((x as f32 * 0.45).sin() * (y as f32 * 0.45).cos()) * variation as f32) as i16;
            let rough = (base_rough as i16 + dimple + scratch + ((h1 & 15) as i16 - 8))
                .clamp(38, 225) as u8;
            let ao = (235_i16 - (dimple.abs() / 2)).clamp(170, 255) as u8;
            data[idx] = ao; // R: occlusion
            data[idx + 1] = rough; // G: perceptual roughness
            data[idx + 2] = 255; // B: full metallic multiplier
            data[idx + 3] = 255;
        }
    }
    let mut img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        anisotropy_clamp: 8,
        ..ImageSamplerDescriptor::linear()
    });
    img
}

/// Generates a tileable `256x256` pre-mipped tangent-space normal map depicting hammered steel
/// peen dimples, directional brushed grain, and fine battle-worn micro-scratches for armor & blades.
pub fn make_hammered_metal_normal_image() -> Image {
    let size = 256_usize;
    let mut height = vec![0.0_f32; size * size];
    let hash_u = |x: usize, y: usize| -> f32 {
        let mut n = (x as u32)
            .wrapping_mul(374_761_393)
            .wrapping_add((y as u32).wrapping_mul(668_265_263));
        n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
        ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
    };

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 * (std::f32::consts::TAU / size as f32);
            let fy = y as f32 * (std::f32::consts::TAU / size as f32);
            // Organic hammered steel peen ripples + brushed directional micro-grain
            let dimple =
                (fx * 6.0).sin() * (fy * 6.0).cos() * 0.24 + (fx * 11.0 + fy * 5.0).cos() * 0.14;
            let brush = ((fy * 28.0).sin() * 0.08) + (hash_u(x / 4, y) - 0.5) * 0.12;
            // Diagonal battle scratches
            let diag1 = (x.wrapping_add(y.wrapping_mul(2))) % 64;
            let diag2 = (x.wrapping_mul(2).wrapping_add(size - y)) % 83;
            let scratch = if diag1 == 0 {
                -0.34
            } else if diag2 == 0 {
                -0.24
            } else {
                0.0
            };
            height[y * size + x] = (0.5 + dimple + brush + scratch).clamp(0.0, 1.0);
        }
    }

    build_normal_map_from_height(&height, size, 1.85)
}

/// Generates a tileable `256x256` pre-mipped tangent-space normal map depicting heavy medieval
/// woven linen/wool warp-and-weft thread micro-relief for cloaks, tabards, and tunics.
pub fn make_woven_cloth_normal_image() -> Image {
    let size = 256_usize;
    let mut height = vec![0.0_f32; size * size];
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 * (std::f32::consts::TAU / 8.0);
            let fy = y as f32 * (std::f32::consts::TAU / 8.0);
            let warp = fx.sin() * 0.34;
            let weft = fy.sin() * 0.34;
            let over_under = ((x / 4 + y / 4) % 2) as f32 * 2.0 - 1.0;
            let thread = warp * (0.5 + 0.35 * over_under) + weft * (0.5 - 0.35 * over_under);
            // Gentle fabric slub irregularity
            let slub = ((x as f32 * 0.19).sin() * (y as f32 * 0.11).cos()) * 0.10;
            height[y * size + x] = (0.5 + thread * 0.55 + slub).clamp(0.0, 1.0);
        }
    }
    build_normal_map_from_height(&height, size, 1.65)
}

/// Generates a tileable `256x256` pre-mipped tangent-space normal map depicting pebbled, creased
/// worn medieval leather for belts, grip wraps, straps, and gauntlets.
pub fn make_worn_leather_normal_image() -> Image {
    let size = 256_usize;
    let mut height = vec![0.0_f32; size * size];
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 * (std::f32::consts::TAU / size as f32);
            let fy = y as f32 * (std::f32::consts::TAU / size as f32);
            let pebble =
                (fx * 16.0).sin() * (fy * 16.0).sin() * 0.18 + (fx * 25.0 + fy * 13.0).cos() * 0.12;
            let crease = ((fx * 3.0 + (fy * 5.0).sin() * 0.5).sin().abs()).powf(0.45) * 0.24;
            height[y * size + x] = (0.35 + pebble + crease).clamp(0.0, 1.0);
        }
    }
    build_normal_map_from_height(&height, size, 2.05)
}

/// Converts a square tileable heightfield into a pre-mipped repeating tangent-space normal map.
fn build_normal_map_from_height(height: &[f32], size: usize, strength: f32) -> Image {
    let mut norm_data = vec![0_u8; size * size * 4];
    for y in 0..size {
        let ym = (y + size - 1) % size;
        let yp = (y + 1) % size;
        for x in 0..size {
            let xm = (x + size - 1) % size;
            let xp = (x + 1) % size;
            let dx = (height[y * size + xp] - height[y * size + xm]) * strength;
            let dy = (height[yp * size + x] - height[ym * size + x]) * strength;
            let n = Vec3::new(-dx, -dy, 1.0).normalize();
            let idx = (y * size + x) * 4;
            norm_data[idx] = ((n.x * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            norm_data[idx + 1] = ((n.y * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            norm_data[idx + 2] = ((n.z * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            norm_data[idx + 3] = 255;
        }
    }
    let mut img = Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        norm_data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::default(),
    );
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        anisotropy_clamp: 8,
        ..ImageSamplerDescriptor::linear()
    });
    generate_rgba8_mipmaps(&mut img, true);
    img
}

/// Generates a tileable procedural carved dark-basalt Gothic ashlar PBR texture triplet
/// (`albedo`, `tangent_normal`, `orm`) with prebuilt mipmaps so plinths, copings, buttresses,
/// arch trim, and distant cathedral spires read as distinct dressed dark masonry.
pub fn make_carved_basalt_ashlar_images() -> (Image, Image, Image) {
    let size = 256_usize;
    let mut height = vec![0.0_f32; size * size];
    let mut albedo_data = vec![0_u8; size * size * 4];
    let mut orm_data = vec![0_u8; size * size * 4];

    let hash_u = |x: usize, y: usize| -> f32 {
        let mut n = (x as u32)
            .wrapping_mul(374_761_393)
            .wrapping_add((y as u32).wrapping_mul(668_265_263));
        n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
        ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
    };

    // 4 ashlar courses vertically (64 px tall), staggered 128 px wide blocks with chiseled bevels
    for y in 0..size {
        let row = y / 64;
        let ly = y % 64;
        let x_shift = if row % 2 == 1 { 64 } else { 0 };
        for x in 0..size {
            let sx = (x + x_shift) % size;
            let col = sx / 128;
            let lx = sx % 128;

            let dy = ly.min(63 - ly) as f32;
            let dx = lx.min(127 - lx) as f32;
            let edge_d = dx.min(dy);
            let bevel = ((edge_d - 1.5) / 5.5).clamp(0.0, 1.0);
            let mortar = if edge_d < 2.0 { 1.0 } else { 0.0 };

            let block_tone = (hash_u(col + 17, row + 31) - 0.5) * 0.18;
            let grain = (hash_u(x, y) - 0.5) * 0.09;
            let chisel = (((x as f32 * 0.25 + row as f32 * 1.7).sin() * (y as f32 * 0.65).cos())
                * 0.04)
                * bevel;

            let h_val = (0.18 + 0.72 * bevel + chisel + grain * 0.65).clamp(0.0, 1.0);
            height[y * size + x] = h_val;

            let base_luma = if mortar > 0.5 {
                0.15 + grain * 0.25
            } else {
                (0.32 + block_tone + grain * 0.55 + chisel * 0.4) * (0.76 + 0.24 * bevel)
            };
            let r = (base_luma * 0.94 * 255.0).clamp(18.0, 255.0) as u8;
            let g = (base_luma * 0.97 * 255.0).clamp(18.0, 255.0) as u8;
            let b = (base_luma * 1.06 * 255.0).clamp(20.0, 255.0) as u8;

            let idx = (y * size + x) * 4;
            albedo_data[idx] = r;
            albedo_data[idx + 1] = g;
            albedo_data[idx + 2] = b;
            albedo_data[idx + 3] = 255;

            let ao = ((0.42 + 0.58 * bevel) * 255.0).clamp(0.0, 255.0) as u8;
            let rough = if mortar > 0.5 {
                244
            } else {
                ((0.76 - block_tone * 0.45 + grain * 0.5) * 255.0).clamp(135.0, 245.0) as u8
            };
            orm_data[idx] = ao;
            orm_data[idx + 1] = rough;
            orm_data[idx + 2] = 12;
            orm_data[idx + 3] = 255;
        }
    }

    let mut norm_data = vec![0_u8; size * size * 4];
    let strength = 2.6_f32;
    for y in 0..size {
        let ym = (y + size - 1) % size;
        let yp = (y + 1) % size;
        for x in 0..size {
            let xm = (x + size - 1) % size;
            let xp = (x + 1) % size;
            let dx = (height[y * size + xp] - height[y * size + xm]) * strength;
            let dy = (height[yp * size + x] - height[ym * size + x]) * strength;
            let n = Vec3::new(-dx, -dy, 1.0).normalize();
            let idx = (y * size + x) * 4;
            norm_data[idx] = ((n.x * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            norm_data[idx + 1] = ((n.y * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            norm_data[idx + 2] = ((n.z * 0.5 + 0.5) * 255.0).clamp(0.0, 255.0) as u8;
            norm_data[idx + 3] = 255;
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
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            address_mode_w: ImageAddressMode::Repeat,
            anisotropy_clamp: 8,
            ..ImageSamplerDescriptor::linear()
        });
        generate_rgba8_mipmaps(&mut img, is_norm);
        img
    };

    (
        make_img(albedo_data, TextureFormat::Rgba8UnormSrgb, false),
        make_img(norm_data, TextureFormat::Rgba8Unorm, true),
        make_img(orm_data, TextureFormat::Rgba8Unorm, false),
    )
}

/// Loads the first existing texture from `candidates` (preferring pre-mipped `.ktx2` before
/// `.jpg`/`.png`) with repeating UV addressing and 8x anisotropic trilinear filtering, returning
/// `(handle, needs_cpu_mipmaps)`.
fn load_first_repeating_texture(
    asset_server: &AssetServer,
    candidates: &[&str],
    is_srgb: bool,
) -> Option<(Handle<Image>, bool)> {
    for rel_path in candidates {
        if let Some(h) = load_repeating_texture(asset_server, rel_path, is_srgb) {
            let needs_mips = !rel_path.ends_with(".ktx2");
            return Some((h, needs_mips));
        }
    }
    None
}

/// Generates a full mipmap chain in-place for an `Rgba8Unorm` or `Rgba8UnormSrgb` 2D image
/// (`2x2` box downsample, renormalizing tangent-space vectors when `is_normal_map` is `true`).
pub fn generate_rgba8_mipmaps(img: &mut Image, is_normal_map: bool) -> bool {
    let fmt = img.texture_descriptor.format;
    if !matches!(
        fmt,
        TextureFormat::Rgba8Unorm | TextureFormat::Rgba8UnormSrgb
    ) {
        return false;
    }
    if img.texture_descriptor.mip_level_count > 1
        || img.texture_descriptor.dimension != TextureDimension::D2
        || img.texture_descriptor.size.depth_or_array_layers != 1
    {
        return false;
    }
    let mut w = img.texture_descriptor.size.width as usize;
    let mut h = img.texture_descriptor.size.height as usize;
    if w < 2 || h < 2 {
        return false;
    }
    let Some(ref mut data) = img.data else {
        return false;
    };
    if data.len() != w * h * 4 {
        return false;
    }

    let is_srgb = fmt == TextureFormat::Rgba8UnormSrgb;
    let srgb_to_lin = |c: u8| -> f32 {
        let v = c as f32 / 255.0;
        if is_srgb { v * v } else { v }
    };
    let lin_to_srgb = |v: f32| -> u8 {
        let out = if is_srgb { v.max(0.0).sqrt() } else { v };
        (out.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
    };

    let mut mip_count = 1_u32;
    let mut prev_offset = 0_usize;

    while w > 1 || h > 1 {
        let nw = (w / 2).max(1);
        let nh = (h / 2).max(1);
        let next_offset = data.len();
        data.resize(next_offset + nw * nh * 4, 255);

        for ny in 0..nh {
            let sy0 = (ny * 2).min(h - 1);
            let sy1 = (sy0 + 1).min(h - 1);
            for nx in 0..nw {
                let sx0 = (nx * 2).min(w - 1);
                let sx1 = (sx0 + 1).min(w - 1);
                let idx = |x: usize, y: usize| prev_offset + (y * w + x) * 4;
                let i00 = idx(sx0, sy0);
                let i10 = idx(sx1, sy0);
                let i01 = idx(sx0, sy1);
                let i11 = idx(sx1, sy1);

                let dst = next_offset + (ny * nw + nx) * 4;
                if is_normal_map {
                    let mut n = Vec3::ZERO;
                    for ii in [i00, i10, i01, i11] {
                        n += Vec3::new(
                            data[ii] as f32 / 127.5 - 1.0,
                            data[ii + 1] as f32 / 127.5 - 1.0,
                            data[ii + 2] as f32 / 127.5 - 1.0,
                        );
                    }
                    let nn = n.normalize_or(Vec3::Z);
                    data[dst] = ((nn.x * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    data[dst + 1] = ((nn.y * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    data[dst + 2] = ((nn.z * 0.5 + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    data[dst + 3] = 255;
                } else {
                    for c in 0..3 {
                        let avg = 0.25
                            * (srgb_to_lin(data[i00 + c])
                                + srgb_to_lin(data[i10 + c])
                                + srgb_to_lin(data[i01 + c])
                                + srgb_to_lin(data[i11 + c]));
                        data[dst + c] = lin_to_srgb(avg);
                    }
                    let a_avg = (data[i00 + 3] as u16
                        + data[i10 + 3] as u16
                        + data[i01 + 3] as u16
                        + data[i11 + 3] as u16
                        + 2)
                        / 4;
                    data[dst + 3] = a_avg as u8;
                }
            }
        }

        prev_offset = next_offset;
        w = nw;
        h = nh;
        mip_count += 1;
    }

    img.texture_descriptor.mip_level_count = mip_count;
    true
}

fn generate_next_pending_mipmap(
    pending: &mut PendingMipmapTextures,
    images: &mut Assets<Image>,
) -> bool {
    let Some(index) = pending
        .pending
        .iter()
        .position(|(handle, _)| images.get(handle).is_some())
    else {
        return false;
    };
    let (handle, is_normal) = pending.pending.remove(index);
    if let Some(mut img) = images.get_mut(&handle) {
        generate_rgba8_mipmaps(&mut img, is_normal);
    }
    true
}

/// Generates full mip chains for queued 2K/4K PNG/JPG PBR textures incrementally, one per frame.
pub(crate) fn generate_pending_texture_mipmaps(
    mut pending: ResMut<PendingMipmapTextures>,
    mut images: ResMut<Assets<Image>>,
) {
    generate_next_pending_mipmap(&mut pending, &mut images);
}

/// Returns `true` if either external character `.glb` is missing and thus the procedural fallback
/// knight rig will need the optional `assets/textures/metal/` PBR maps.
fn needs_fallback_metal_textures() -> bool {
    let assets_dir = Path::new("assets");
    !assets_dir.join(PLAYER_GLB_ASSET).exists() || !assets_dir.join(BOSS_GLB_ASSET).exists()
}

/// Builds and inserts [`ArenaMaterials`], preferring fetched 4K/2K Poly Haven PBR sets with
/// packed ARM (`R=AO, G=Roughness, B=Metallic`), Relief Parallax depth mapping, custom world-space
/// anti-tiling / rain-puddle / moss-grime [`SanctuaryStoneMaterial`], and full mipmaps.
pub(crate) fn setup_arena_materials(mut commands: Commands, mut params: ArenaMaterialSetupParams) {
    let started = Instant::now();
    let noise_atlas = params.images.add(make_tileable_noise_atlas_image());

    let mut queue_mip = |opt: &Option<(Handle<Image>, bool)>, is_normal: bool| {
        if let Some((h, needs_mips)) = opt
            && *needs_mips
        {
            params.mip_queue.pending.push((h.clone(), is_normal));
        }
    };

    let floor_diff_loaded = load_first_repeating_texture(
        &params.asset_server,
        &[
            "textures/floor/diffuse.ktx2",
            "textures/floor/diffuse.jpg",
            "textures/floor/diffuse.png",
        ],
        true,
    );
    let floor_norm_loaded = load_first_repeating_texture(
        &params.asset_server,
        &[
            "textures/floor/normal.ktx2",
            "textures/floor/normal.png",
            "textures/floor/normal.jpg",
        ],
        false,
    );
    let floor_arm_loaded = load_first_repeating_texture(
        &params.asset_server,
        &[
            "textures/floor/arm.ktx2",
            "textures/floor/arm.png",
            "textures/floor/arm.jpg",
        ],
        false,
    );
    let floor_depth_loaded = load_first_repeating_texture(
        &params.asset_server,
        &["textures/floor/depth.ktx2", "textures/floor/depth.png"],
        false,
    );
    queue_mip(&floor_diff_loaded, false);
    queue_mip(&floor_norm_loaded, true);
    queue_mip(&floor_arm_loaded, false);

    let floor_diff = floor_diff_loaded.map(|(h, _)| h);
    let floor_norm = floor_norm_loaded.map(|(h, _)| h);
    let floor_arm = floor_arm_loaded.map(|(h, _)| h);
    let floor_depth = floor_depth_loaded.map(|(h, _)| h);

    let floor_base = if let Some(diff) = floor_diff {
        params.aniso_images.handles.push(diff.clone());
        if let Some(ref h) = floor_norm {
            params.aniso_images.handles.push(h.clone());
        }
        if let Some(ref h) = floor_arm {
            params.aniso_images.handles.push(h.clone());
        }
        info!(
            target: "ashbound::assets",
            set = "floor",
            has_arm = floor_arm.is_some(),
            has_parallax = floor_depth.is_some(),
            "Loaded 2K pre-mipped PBR cobblestone floor textures (ARM + Parallax + Rain Puddle Shader)"
        );
        StandardMaterial {
            base_color: Color::srgb(0.56, 0.58, 0.63),
            base_color_texture: Some(diff),
            normal_map_texture: floor_norm,
            metallic_roughness_texture: floor_arm.clone(),
            occlusion_texture: floor_arm,
            depth_map: floor_depth,
            parallax_depth_scale: 0.024,
            parallax_mapping_method: ParallaxMappingMethod::Occlusion,
            perceptual_roughness: 0.92,
            metallic: 0.02,
            reflectance: 0.36,
            clearcoat: 0.0,
            clearcoat_perceptual_roughness: 0.48,
            ..default()
        }
    } else {
        warn!(target: "ashbound::assets", set = "floor", "Using procedural PBR floor fallback");
        let mut fallback_img = make_procedural_stone_image([78, 82, 90], [34, 37, 42]);
        generate_rgba8_mipmaps(&mut fallback_img, false);
        let fallback = params.images.add(fallback_img);
        params.aniso_images.handles.push(fallback.clone());
        StandardMaterial {
            base_color_texture: Some(fallback),
            perceptual_roughness: 0.86,
            metallic: 0.03,
            uv_transform: Affine2::from_scale(Vec2::splat(2.0)),
            ..default()
        }
    };
    let floor_mat = params.stone_materials.add(ExtendedMaterial {
        base: floor_base,
        extension: SanctuaryStoneExtension {
            params: SanctuaryStoneUniform::floor_default(),
            noise_tex: noise_atlas.clone(),
        },
    });

    let pillar_diff_loaded = load_first_repeating_texture(
        &params.asset_server,
        &[
            "textures/pillars/diffuse.ktx2",
            "textures/pillars/diffuse.png",
            "textures/pillars/diffuse.jpg",
        ],
        true,
    );
    let pillar_norm_loaded = load_first_repeating_texture(
        &params.asset_server,
        &[
            "textures/pillars/normal.ktx2",
            "textures/pillars/normal.png",
            "textures/pillars/normal.jpg",
        ],
        false,
    );
    let pillar_arm_loaded = load_first_repeating_texture(
        &params.asset_server,
        &[
            "textures/pillars/arm.ktx2",
            "textures/pillars/arm.png",
            "textures/pillars/arm.jpg",
        ],
        false,
    );
    queue_mip(&pillar_diff_loaded, false);
    queue_mip(&pillar_norm_loaded, true);
    queue_mip(&pillar_arm_loaded, false);

    let pillar_diff = pillar_diff_loaded.map(|(h, _)| h);
    let pillar_norm = pillar_norm_loaded.map(|(h, _)| h);
    let pillar_arm = pillar_arm_loaded.map(|(h, _)| h);

    let (basalt_diff_img, basalt_norm_img, basalt_orm_img) = make_carved_basalt_ashlar_images();
    let basalt_diff = params.images.add(basalt_diff_img);
    let basalt_norm = params.images.add(basalt_norm_img);
    let basalt_orm = params.images.add(basalt_orm_img);
    params.aniso_images.handles.extend([
        basalt_diff.clone(),
        basalt_norm.clone(),
        basalt_orm.clone(),
    ]);

    let dark_stone_mat = params.stone_materials.add(ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::srgb(0.70, 0.73, 0.80),
            base_color_texture: Some(basalt_diff),
            normal_map_texture: Some(basalt_norm),
            metallic_roughness_texture: Some(basalt_orm.clone()),
            occlusion_texture: Some(basalt_orm),
            perceptual_roughness: 0.88,
            metallic: 0.04,
            reflectance: 0.44,
            ..default()
        },
        extension: SanctuaryStoneExtension {
            params: SanctuaryStoneUniform::dark_stone_default(),
            noise_tex: noise_atlas.clone(),
        },
    });

    let pillar_mat = if let Some(diff) = pillar_diff {
        params.aniso_images.handles.push(diff.clone());
        if let Some(ref h) = pillar_norm {
            params.aniso_images.handles.push(h.clone());
        }
        if let Some(ref h) = pillar_arm {
            params.aniso_images.handles.push(h.clone());
        }
        info!(
            target: "ashbound::assets",
            set = "pillars",
            has_arm = pillar_arm.is_some(),
            "Loaded 2K pre-mipped PBR pillar textures + carved dark-basalt ashlar trim"
        );
        params.stone_materials.add(ExtendedMaterial {
            base: StandardMaterial {
                base_color: Color::srgb(0.70, 0.72, 0.76),
                base_color_texture: Some(diff),
                normal_map_texture: pillar_norm,
                metallic_roughness_texture: pillar_arm.clone(),
                occlusion_texture: pillar_arm,
                perceptual_roughness: 0.88,
                metallic: 0.02,
                ..default()
            },
            extension: SanctuaryStoneExtension {
                params: SanctuaryStoneUniform::pillar_default(),
                noise_tex: noise_atlas.clone(),
            },
        })
    } else {
        warn!(target: "ashbound::assets", set = "pillars", "Using procedural PBR pillar fallback");
        let mut fallback_img = make_procedural_stone_image([66, 70, 76], [30, 33, 38]);
        generate_rgba8_mipmaps(&mut fallback_img, false);
        let fallback = params.images.add(fallback_img);
        params.aniso_images.handles.push(fallback.clone());
        params.stone_materials.add(ExtendedMaterial {
            base: StandardMaterial {
                base_color_texture: Some(fallback),
                perceptual_roughness: 0.90,
                metallic: 0.03,
                ..default()
            },
            extension: SanctuaryStoneExtension {
                params: SanctuaryStoneUniform::pillar_default(),
                noise_tex: noise_atlas.clone(),
            },
        })
    };

    // Procedural alpha-masked wind-swaying foliage (grass, ferns, hanging ivy) & tattered banners
    let (foliage_diff_img, foliage_norm_img) = make_foliage_card_images();
    let foliage_diff = params.images.add(foliage_diff_img);
    let foliage_norm = params.images.add(foliage_norm_img);
    params
        .aniso_images
        .handles
        .extend([foliage_diff.clone(), foliage_norm.clone()]);
    let foliage_mat = params.foliage_materials.add(ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::srgb(0.88, 0.92, 0.84),
            base_color_texture: Some(foliage_diff),
            normal_map_texture: Some(foliage_norm),
            alpha_mode: AlphaMode::Mask(0.42),
            perceptual_roughness: 0.74,
            metallic: 0.0,
            reflectance: 0.34,
            double_sided: true,
            cull_mode: None,
            ..default()
        },
        extension: FoliageWindExtension {
            params: FoliageWindUniform::foliage_default(),
        },
    });

    let (banner_diff_img, banner_norm_img) = make_tattered_banner_images();
    let banner_diff = params.images.add(banner_diff_img);
    let banner_norm = params.images.add(banner_norm_img);
    params
        .aniso_images
        .handles
        .extend([banner_diff.clone(), banner_norm.clone()]);
    let banner_mat = params.foliage_materials.add(ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(banner_diff),
            normal_map_texture: Some(banner_norm),
            alpha_mode: AlphaMode::Mask(0.45),
            perceptual_roughness: 0.88,
            metallic: 0.04,
            reflectance: 0.28,
            double_sided: true,
            cull_mode: None,
            ..default()
        },
        extension: FoliageWindExtension {
            params: FoliageWindUniform::banner_default(),
        },
    });

    // Procedural pre-mipped character/armor detail normal & ORM textures
    let hammered_metal_normal = params.images.add(make_hammered_metal_normal_image());
    let woven_cloth_normal = params.images.add(make_woven_cloth_normal_image());
    let worn_leather_normal = params.images.add(make_worn_leather_normal_image());
    params.aniso_images.handles.extend([
        hammered_metal_normal.clone(),
        woven_cloth_normal.clone(),
        worn_leather_normal.clone(),
    ]);

    // Only load optional 2K metal diffuse/normal textures when procedural fallback knight rigs
    // are needed (arena wrought iron uses procedural hammered ORM, and external GLBs embed their own).
    let (metal_diff, metal_norm) = if needs_fallback_metal_textures() {
        let metal_diff_loaded = load_first_repeating_texture(
            &params.asset_server,
            &[
                "textures/metal/diffuse.ktx2",
                "textures/metal/diffuse.png",
                "textures/metal/diffuse.jpg",
            ],
            true,
        );
        let metal_norm_loaded = load_first_repeating_texture(
            &params.asset_server,
            &[
                "textures/metal/normal.ktx2",
                "textures/metal/normal.png",
                "textures/metal/normal.jpg",
            ],
            false,
        );
        queue_mip(&metal_diff_loaded, false);
        queue_mip(&metal_norm_loaded, true);
        (
            metal_diff_loaded.map(|(h, _)| h),
            metal_norm_loaded.map(|(h, _)| h),
        )
    } else {
        (None, None)
    };

    let mut forged_orm_img = make_hammered_metal_orm_image(108, 30);
    generate_rgba8_mipmaps(&mut forged_orm_img, false);
    let metal_orm = params.images.add(forged_orm_img);
    params.aniso_images.handles.push(metal_orm.clone());

    let metal_mat = params.materials.add(StandardMaterial {
        base_color: Color::srgb(0.36, 0.37, 0.41),
        normal_map_texture: Some(hammered_metal_normal.clone()),
        metallic_roughness_texture: Some(metal_orm.clone()),
        occlusion_texture: Some(metal_orm.clone()),
        metallic: 0.88,
        perceptual_roughness: 0.84,
        reflectance: 0.50,
        clearcoat: 0.14,
        clearcoat_perceptual_roughness: 0.34,
        ..default()
    });

    let coal_bed_mat = params.materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.03, 0.015),
        emissive: LinearRgba::new(11.5, 2.4, 0.24, 1.0),
        perceptual_roughness: 0.92,
        ..default()
    });

    let brazier_flames: Vec<Handle<BrazierFlameMaterial>> = (0..BRAZIER_COUNT)
        .map(|i| {
            params.flame_materials.add(BrazierFlameMaterial {
                uniform: BrazierFlameUniform::for_phase(i as f32 * 1.73),
                noise_tex: noise_atlas.clone(),
            })
        })
        .collect();

    let sunbeam_materials: Vec<Handle<SunbeamMaterial>> = (0..5_usize)
        .map(|i| {
            let intensity = if i == 2 { 0.135 } else { 0.095 };
            params.sunbeam_materials.add(SunbeamMaterial {
                uniform: SunbeamUniform::for_phase(i as f32 * 1.41, intensity),
                noise_tex: noise_atlas.clone(),
            })
        })
        .collect();

    let fog_gate_mat = params.fog_gate_materials.add(FogGateMaterial::default());

    commands.insert_resource(ArenaMaterials {
        floor: floor_mat,
        pillar: pillar_mat,
        dark_stone: dark_stone_mat,
        foliage: foliage_mat,
        banner: banner_mat,
        sunbeam_materials,
        metal: metal_mat,
        coal_bed: coal_bed_mat,
        brazier_flames,
        fog_gate: fog_gate_mat,
        noise_atlas,
        metal_diffuse_tex: metal_diff,
        metal_normal_tex: metal_norm,
        hammered_metal_normal,
        hammered_metal_orm: metal_orm,
        woven_cloth_normal,
        worn_leather_normal,
    });
    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        pending_mipmaps = params.mip_queue.pending.len(),
        "Prepared arena materials"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_mipmap_source_image() -> Image {
        Image::new(
            Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            vec![255; 4 * 4 * 4],
            TextureFormat::Rgba8Unorm,
            RenderAssetUsages::default(),
        )
    }

    #[test]
    fn pending_texture_mipmaps_generate_at_most_one_per_frame() {
        let mut images = Assets::<Image>::default();
        let mut pending = PendingMipmapTextures::default();
        let first = images.add(tiny_mipmap_source_image());
        let second = images.add(tiny_mipmap_source_image());
        pending.pending.push((first.clone(), false));
        pending.pending.push((second.clone(), false));

        assert!(generate_next_pending_mipmap(&mut pending, &mut images));
        assert_eq!(pending.pending.len(), 1);
        assert_eq!(
            images
                .get(&first)
                .unwrap()
                .texture_descriptor
                .mip_level_count,
            3
        );
        assert_eq!(
            images
                .get(&second)
                .unwrap()
                .texture_descriptor
                .mip_level_count,
            1
        );

        assert!(generate_next_pending_mipmap(&mut pending, &mut images));
        assert!(pending.pending.is_empty());
        assert_eq!(
            images
                .get(&second)
                .unwrap()
                .texture_descriptor
                .mip_level_count,
            3
        );
        assert!(!generate_next_pending_mipmap(&mut pending, &mut images));
    }
}
