use std::time::Instant;

use bevy::asset::RenderAssetUsages;
use bevy::ecs::system::SystemParam;
use bevy::image::{
    CompressedImageFormatSupport, ImageAddressMode, ImageSampler, ImageSamplerDescriptor,
};
use bevy::math::Affine2;
use bevy::pbr::{ExtendedMaterial, ParallaxMappingMethod};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use tracing::{info, warn};

use crate::arena::foliage::{
    FoliageWindExtension, FoliageWindMaterial, FoliageWindUniform, make_foliage_card_images,
    make_tattered_banner_images,
};
use crate::arena::pbr_sets::{PbrTextureSet, load_texture};
use crate::arena::scenery::{LEVEL_WALL_TILES, SceneryMaterials, scenery_models_present};
use crate::arena::{
    ArenaMaterials, BRAZIER_COUNT, BrazierFlameMaterial, BrazierFlameUniform, FogGateMaterial,
    SanctuaryStoneExtension, SanctuaryStoneMaterial, SanctuaryStoneUniform, SunbeamMaterial,
    SunbeamUniform,
};

/// Keeps the scanned dark rock a cool charcoal beside the paler limestone pillars.
const DARK_STONE_TINT: Color = Color::linear_rgb(0.86, 0.94, 1.10);
/// Darkens the orange rust scan to old, sooted wrought iron.
const WROUGHT_IRON_TINT: Color = Color::linear_rgb(0.24, 0.50, 0.88);

/// Cools the warm limestone of the fort scan to match the pillars.
const FORT_TINT: Color = Color::linear_rgb(0.62, 0.70, 0.82);
const ROCK_TINT: Color = Color::linear_rgb(0.46, 0.58, 0.84);
/// The terrain's vertex colors are stored at 1/2.4 brightness to fit in `0..1`.
const TERRAIN_TINT: Color = Color::linear_rgb(2.06, 2.26, 2.64);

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
    formats: Option<Res<'w, CompressedImageFormatSupport>>,
    aniso_images: ResMut<'w, TrackedAnisotropyImages>,
}

impl ArenaMaterialSetupParams<'_> {
    /// Loads a scanned texture set and tracks it for the anisotropy setting.
    fn load_set(&mut self, folder: &str, address_mode: ImageAddressMode) -> Option<PbrTextureSet> {
        let set = PbrTextureSet::load(
            &self.asset_server,
            self.formats.as_deref(),
            folder,
            address_mode,
        );
        match &set {
            Some(set) => self.aniso_images.handles.extend(set.handles()),
            None => warn!(target: "ashbound::assets", set = folder, "Using procedural fallback"),
        }
        set
    }

    /// Loads the surfaces of the modeled scenery, or `None` unless every model and map is there.
    fn load_scenery(
        &mut self,
        terrain: Option<&PbrTextureSet>,
        paving: Option<&PbrTextureSet>,
        noise_atlas: &Handle<Image>,
    ) -> Option<SceneryMaterials> {
        if !scenery_models_present() {
            return None;
        }
        let (terrain, paving) = (terrain?, paving?);
        let mut load = |folder| self.load_set(folder, ImageAddressMode::Repeat);
        let (wall, trim) = (load("fort_wall")?, load("fort_trim")?);
        let (rock, cliff, statue) = (load("rock")?, load("cliff")?, load("statue")?);

        let surface = |set: Option<&PbrTextureSet>, tint: Color| {
            let mut base = StandardMaterial {
                base_color: tint,
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.36,
                ..default()
            };
            if let Some(set) = set {
                set.apply_to(&mut base, 1.0);
            }
            base
        };
        let mut stone = |set: &PbrTextureSet, tint: Color| {
            self.stone_materials.add(ExtendedMaterial {
                base: surface(Some(set), tint),
                extension: SanctuaryStoneExtension {
                    params: SanctuaryStoneUniform::pillar_default(),
                    noise_tex: noise_atlas.clone(),
                },
            })
        };
        Some(SceneryMaterials {
            fort_wall: stone(&wall, FORT_TINT),
            fort_trim: stone(&trim, FORT_TINT),
            rock: stone(&rock, ROCK_TINT),
            statue: self
                .materials
                .add(surface(Some(&statue), Color::linear_rgb(0.62, 0.66, 0.72))),
            vista: [
                surface(Some(terrain), TERRAIN_TINT),
                surface(Some(&wall), FORT_TINT),
                surface(Some(&trim), FORT_TINT),
                surface(Some(&cliff), Color::linear_rgb(0.42, 0.52, 0.66)),
                // Bark color is baked into the vertices.
                surface(None, Color::WHITE),
            ]
            .map(|material| self.materials.add(material)),
            level_wall: {
                let mut material = surface(Some(&wall), FORT_TINT);
                wall.apply_to(&mut material, LEVEL_WALL_TILES);
                self.materials.add(material)
            },
            level_floor: self
                .materials
                .add(surface(Some(paving), Color::srgb(0.51, 0.53, 0.58))),
        })
    }

    /// Adds generated fallback maps and tracks them for the anisotropy setting.
    fn add_set(&mut self, diffuse: Image, normal: Image, arm: Image) -> PbrTextureSet {
        let set = PbrTextureSet {
            diffuse: self.images.add(diffuse),
            normal: self.images.add(normal),
            arm: self.images.add(arm),
        };
        self.aniso_images.handles.extend(set.handles());
        set
    }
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
        // The quality setting raises anisotropy later, and that needs linear filtering.
        ..ImageSamplerDescriptor::linear()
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

/// Builds and inserts [`ArenaMaterials`] from the scanned PBR sets in `assets/textures/`, using
/// generated maps for any set that is missing. Stone goes through [`SanctuaryStoneMaterial`],
/// which adds world-space variation, puddles, and moss.
pub(crate) fn setup_arena_materials(mut commands: Commands, mut params: ArenaMaterialSetupParams) {
    let started = Instant::now();
    let noise_atlas = params.images.add(make_tileable_noise_atlas_image());

    let floor_set = params.load_set("floor", ImageAddressMode::Repeat);
    let floor_base = if let Some(set) = &floor_set {
        let mut base = StandardMaterial {
            base_color: Color::srgb(0.51, 0.53, 0.58),
            depth_map: load_texture(
                &params.asset_server,
                "textures/floor/depth.ktx2",
                false,
                ImageAddressMode::Repeat,
            ),
            parallax_depth_scale: 0.024,
            parallax_mapping_method: ParallaxMappingMethod::Occlusion,
            perceptual_roughness: 0.92,
            metallic: 0.02,
            reflectance: 0.36,
            clearcoat: 0.0,
            clearcoat_perceptual_roughness: 0.48,
            ..default()
        };
        set.apply_to(&mut base, 1.0);
        base
    } else {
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

    let mut dark_stone_base = StandardMaterial {
        perceptual_roughness: 0.96,
        metallic: 0.0,
        reflectance: 0.44,
        ..default()
    };
    let dark_stone_set = params.load_set("dark_stone", ImageAddressMode::Repeat);
    if let Some(set) = &dark_stone_set {
        dark_stone_base.base_color = DARK_STONE_TINT;
        set.apply_to(&mut dark_stone_base, 1.0);
    } else {
        let (diffuse, normal, arm) = make_carved_basalt_ashlar_images();
        dark_stone_base.base_color = Color::srgb(0.70, 0.73, 0.80);
        params
            .add_set(diffuse, normal, arm)
            .apply_to(&mut dark_stone_base, 1.0);
    }
    let dark_stone_mat = params.stone_materials.add(ExtendedMaterial {
        base: dark_stone_base,
        extension: SanctuaryStoneExtension {
            params: SanctuaryStoneUniform::dark_stone_default(),
            noise_tex: noise_atlas.clone(),
        },
    });

    let pillar_base = if let Some(set) = params.load_set("pillars", ImageAddressMode::Repeat) {
        let mut base = StandardMaterial {
            base_color: Color::srgb(0.70, 0.72, 0.76),
            perceptual_roughness: 0.88,
            metallic: 0.02,
            ..default()
        };
        set.apply_to(&mut base, 1.0);
        base
    } else {
        let mut fallback_img = make_procedural_stone_image([66, 70, 76], [30, 33, 38]);
        generate_rgba8_mipmaps(&mut fallback_img, false);
        let fallback = params.images.add(fallback_img);
        params.aniso_images.handles.push(fallback.clone());
        StandardMaterial {
            base_color_texture: Some(fallback),
            perceptual_roughness: 0.90,
            metallic: 0.03,
            ..default()
        }
    };
    let pillar_mat = params.stone_materials.add(ExtendedMaterial {
        base: pillar_base,
        extension: SanctuaryStoneExtension {
            params: SanctuaryStoneUniform::pillar_default(),
            noise_tex: noise_atlas.clone(),
        },
    });

    // Alpha-masked wind-swaying foliage (grass, ferns, hanging ivy) and tattered banners.
    let mut foliage_base = StandardMaterial {
        base_color: Color::linear_rgb(1.30, 1.35, 1.15),
        alpha_mode: AlphaMode::Mask(0.42),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.15,
        double_sided: true,
        cull_mode: None,
        ..default()
    };
    if let Some(set) = params.load_set("foliage", ImageAddressMode::ClampToEdge) {
        set.apply_to(&mut foliage_base, 1.0);
    } else {
        let (diffuse, normal) = make_foliage_card_images();
        let handles = [params.images.add(diffuse), params.images.add(normal)];
        params.aniso_images.handles.extend(handles.clone());
        let [diffuse, normal] = handles;
        foliage_base.base_color_texture = Some(diffuse);
        foliage_base.normal_map_texture = Some(normal);
        foliage_base.perceptual_roughness = 0.74;
    }
    let foliage_mat = params.foliage_materials.add(ExtendedMaterial {
        base: foliage_base,
        extension: FoliageWindExtension {
            params: FoliageWindUniform::foliage_default(),
        },
    });

    let mut banner_base = StandardMaterial {
        base_color: Color::WHITE,
        alpha_mode: AlphaMode::Mask(0.45),
        perceptual_roughness: 1.0,
        metallic: 1.0,
        reflectance: 0.24,
        double_sided: true,
        cull_mode: None,
        ..default()
    };
    if let Some(set) = params.load_set("banner", ImageAddressMode::ClampToEdge) {
        set.apply_to(&mut banner_base, 1.0);
    } else {
        let (diffuse, normal) = make_tattered_banner_images();
        let handles = [params.images.add(diffuse), params.images.add(normal)];
        params.aniso_images.handles.extend(handles.clone());
        let [diffuse, normal] = handles;
        banner_base.base_color_texture = Some(diffuse);
        banner_base.normal_map_texture = Some(normal);
        banner_base.perceptual_roughness = 0.88;
        banner_base.metallic = 0.04;
    }
    let banner_mat = params.foliage_materials.add(ExtendedMaterial {
        base: banner_base,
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

    // Scanned surfaces for characters, weapons, and ironwork. Without them the GLBs keep their
    // embedded maps and the procedural rigs use the generated ones above.
    let metal_set = params.load_set("metal", ImageAddressMode::Repeat);
    let cloth_set = params.load_set("cloth", ImageAddressMode::Repeat);
    let leather_set = params.load_set("leather", ImageAddressMode::Repeat);
    let wood_set = params.load_set("wood", ImageAddressMode::Repeat);

    let scenery = params.load_scenery(dark_stone_set.as_ref(), floor_set.as_ref(), &noise_atlas);

    let mut forged_orm_img = make_hammered_metal_orm_image(108, 30);
    generate_rgba8_mipmaps(&mut forged_orm_img, false);
    let metal_orm = params.images.add(forged_orm_img);
    params.aniso_images.handles.push(metal_orm.clone());

    let mut metal_base = StandardMaterial {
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
    };
    if let Some(set) = &metal_set {
        // Rust is not metallic, so it needs neither the metal response nor the clearcoat.
        metal_base.base_color = WROUGHT_IRON_TINT;
        metal_base.metallic = 0.0;
        metal_base.perceptual_roughness = 0.90;
        metal_base.clearcoat = 0.0;
        set.apply_to(&mut metal_base, 1.0);
    }
    let metal_mat = params.materials.add(metal_base);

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
        cloth_set,
        leather_set,
        wood_set,
        scenery,
        hammered_metal_normal,
        hammered_metal_orm: metal_orm,
        woven_cloth_normal,
        worn_leather_normal,
    });
    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        "Prepared arena materials"
    );
}

#[cfg(test)]
mod tests {
    use bevy::image::ImageFilterMode;

    use super::*;

    /// The quality setting makes these samplers anisotropic, and wgpu rejects anisotropic samplers
    /// that are not fully linear, which stops the renderer.
    #[test]
    fn every_generated_fallback_map_has_a_linear_sampler() {
        let (basalt, basalt_normal, basalt_arm) = make_carved_basalt_ashlar_images();
        let (foliage, foliage_normal) = make_foliage_card_images();
        let (banner, banner_normal) = make_tattered_banner_images();
        for (index, image) in [
            make_procedural_stone_image([78, 82, 90], [34, 37, 42]),
            basalt,
            basalt_normal,
            basalt_arm,
            foliage,
            foliage_normal,
            banner,
            banner_normal,
            make_hammered_metal_orm_image(108, 30),
            make_hammered_metal_normal_image(),
            make_woven_cloth_normal_image(),
            make_worn_leather_normal_image(),
        ]
        .into_iter()
        .enumerate()
        {
            let ImageSampler::Descriptor(sampler) = image.sampler else {
                panic!("fallback map {index} must set its own sampler");
            };
            let linear = [
                sampler.mag_filter,
                sampler.min_filter,
                sampler.mipmap_filter,
            ]
            .iter()
            .all(|filter| matches!(filter, ImageFilterMode::Linear));
            assert!(linear, "fallback map {index} must filter linearly");
        }
    }
}
