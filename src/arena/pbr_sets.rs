//! Loads scanned PBR texture sets (color, normal, packed occlusion/roughness/metallic) from
//! `assets/textures/<folder>/`, or reports that a caller should use its procedural fallback.

use std::path::Path;

use bevy::asset::AssetServer;
use bevy::image::{
    CompressedImageFormatSupport, CompressedImageFormats, ImageAddressMode, ImageLoaderSettings,
    ImageSampler, ImageSamplerDescriptor,
};
use bevy::math::Affine2;
use bevy::prelude::*;
use tracing::{info, warn};

/// One scanned surface. `arm` packs occlusion in red, roughness in green, and metallic in blue.
#[derive(Clone, Debug)]
pub struct PbrTextureSet {
    pub diffuse: Handle<Image>,
    pub normal: Handle<Image>,
    pub arm: Handle<Image>,
}

impl PbrTextureSet {
    /// Loads `assets/textures/<folder>/{diffuse,normal,arm}.ktx2`. Returns `None` when a map is
    /// missing or the GPU cannot sample BC-compressed textures.
    pub(crate) fn load(
        asset_server: &AssetServer,
        formats: Option<&CompressedImageFormatSupport>,
        folder: &str,
        address_mode: ImageAddressMode,
    ) -> Option<Self> {
        if formats.is_some_and(|f| !f.0.contains(CompressedImageFormats::BC)) {
            warn!(target: "ashbound::assets", set = folder, "GPU lacks BC textures; using fallback");
            return None;
        }
        let load = |map: &str, is_srgb: bool| {
            load_texture(
                asset_server,
                &format!("textures/{folder}/{map}.ktx2"),
                is_srgb,
                address_mode,
            )
        };
        let set = Self {
            diffuse: load("diffuse", true)?,
            normal: load("normal", false)?,
            arm: load("arm", false)?,
        };
        info!(target: "ashbound::assets", set = folder, "Loading scanned PBR texture set");
        Some(set)
    }

    /// Every map of the set, for sampler anisotropy updates.
    pub fn handles(&self) -> [Handle<Image>; 3] {
        [self.diffuse.clone(), self.normal.clone(), self.arm.clone()]
    }

    /// Points every map slot of `mat` at this set, repeating it `tiles` times per UV unit.
    pub fn apply_to(&self, mat: &mut StandardMaterial, tiles: f32) {
        mat.base_color_texture = Some(self.diffuse.clone());
        mat.normal_map_texture = Some(self.normal.clone());
        mat.metallic_roughness_texture = Some(self.arm.clone());
        mat.occlusion_texture = Some(self.arm.clone());
        mat.uv_transform = Affine2::from_scale(Vec2::splat(tiles));
    }
}

/// Loads `assets/<rel_path>` with anisotropic trilinear filtering, or `None` if it is missing.
pub(crate) fn load_texture(
    asset_server: &AssetServer,
    rel_path: &str,
    is_srgb: bool,
    address_mode: ImageAddressMode,
) -> Option<Handle<Image>> {
    if !Path::new("assets").join(rel_path).exists() {
        return None;
    }
    let handle = asset_server
        .load_builder()
        .with_settings(move |settings: &mut ImageLoaderSettings| {
            settings.is_srgb = is_srgb;
            settings.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
                address_mode_u: address_mode,
                address_mode_v: address_mode,
                address_mode_w: address_mode,
                anisotropy_clamp: 8,
                ..ImageSamplerDescriptor::linear()
            });
        })
        .load(rel_path.to_string());
    Some(handle)
}
