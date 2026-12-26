use bevy::pbr::{ExtendedMaterial, MaterialExtension};
use bevy::prelude::*;
use bevy::render::render_resource::{AsBindGroup, ShaderType};
use bevy::shader::ShaderRef;

use crate::arena::{ARENA_RADIUS, PILLAR_RING_RADIUS, brazier_positions};

/// GPU uniform block driving world-space anti-tiling macro weathering, height-blended rain
/// puddles with animated ripples, close-range micro-normal detail, analytic contact AO skirts,
/// brazier scorch marks, and architectural base contact moss/grime in `sanctuary_stone.wesl`.
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct SanctuaryStoneUniform {
    /// `x`: macro_strength, `y`: puddle_strength, `z`: grime_height, `w`: wear_and_scorch
    pub flags_and_macro: Vec4,
    /// `rgb`: linear moss/grime tint, `a`: grime blend strength
    pub grime_tint: Vec4,
    /// `x`: puddle_threshold, `y`: puddle_roughness, `z`: damp_rim_darken, `w`: arena_radius
    pub puddle_params: Vec4,
    /// `x`: ripple_strength (`0.0` on Low), `y`: close micro-normal strength,
    /// `z`: analytic contact AO strength, `w`: pillar ring radius
    pub detail_and_ripples: Vec4,
    /// Packed XZ world coordinates of all 6 sanctuary braziers (`(b0.x, b0.z, b1.x, b1.z)`, ...).
    pub brazier_xz: [Vec4; 3],
}

impl Default for SanctuaryStoneUniform {
    fn default() -> Self {
        Self::floor_default()
    }
}

impl SanctuaryStoneUniform {
    /// Packs the 6 sanctuary brazier XZ world positions into three `Vec4` registers.
    pub fn packed_brazier_positions() -> [Vec4; 3] {
        let positions = brazier_positions();
        let get = |idx: usize| positions.get(idx).copied().unwrap_or(Vec3::ZERO);
        [
            Vec4::new(get(0).x, get(0).z, get(1).x, get(1).z),
            Vec4::new(get(2).x, get(2).z, get(3).x, get(3).z),
            Vec4::new(get(4).x, get(4).z, get(5).x, get(5).z),
        ]
    }

    /// Tuned defaults for the 44 m damp cobblestone sanctuary floor: macro anti-tiling,
    /// height-blended rain puddles with animated ripples (`roughness ~0.05`), crevice moss & ash
    /// drift, analytic pillar/parapet/brazier contact AO skirts, and close-range micro-normals.
    pub fn floor_default() -> Self {
        Self {
            flags_and_macro: Vec4::new(0.46, 1.0, 0.0, 1.0),
            grime_tint: Vec4::new(0.055, 0.085, 0.042, 0.42),
            puddle_params: Vec4::new(0.56, 0.085, 0.34, ARENA_RADIUS),
            detail_and_ripples: Vec4::new(0.85, 0.65, 0.88, PILLAR_RING_RADIUS),
            brazier_xz: Self::packed_brazier_positions(),
        }
    }

    /// Tuned defaults for primary Gothic limestone pillars, arches, and parapet walls:
    /// anti-tiling mineral breakup, close-range stone grain micro-normals, and height-cued
    /// organic moss & rising damp grounding (`y = 0..1.65 m`).
    pub fn pillar_default() -> Self {
        Self {
            flags_and_macro: Vec4::new(0.38, 0.0, 1.65, 0.0),
            grime_tint: Vec4::new(0.052, 0.088, 0.040, 0.78),
            puddle_params: Vec4::new(1.0, 0.90, 0.0, ARENA_RADIUS),
            detail_and_ripples: Vec4::new(0.0, 0.55, 0.75, PILLAR_RING_RADIUS),
            brazier_xz: Self::packed_brazier_positions(),
        }
    }

    /// Tuned defaults for carved dark basalt plinths, buttresses, coping stones, and distant ruins:
    /// deeper ash-moss grounding gradient (`y = 0..1.50 m`) and crisp close-range chisel micro-grain.
    pub fn dark_stone_default() -> Self {
        Self {
            flags_and_macro: Vec4::new(0.42, 0.0, 1.50, 0.0),
            grime_tint: Vec4::new(0.045, 0.068, 0.042, 0.80),
            puddle_params: Vec4::new(1.0, 0.92, 0.0, ARENA_RADIUS),
            detail_and_ripples: Vec4::new(0.0, 0.50, 0.70, PILLAR_RING_RADIUS),
            brazier_xz: Self::packed_brazier_positions(),
        }
    }
}

/// Custom Bevy `0.20.1` [`MaterialExtension`] adding world-space anti-tiling, height-blended
/// rain puddles with animated ripples, close-range micro-detail normals, analytic contact AO
/// skirts, and base contact moss/grime on top of `StandardMaterial` (works in both Forward
/// and Deferred+SSR pipelines).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct SanctuaryStoneExtension {
    #[uniform(100)]
    pub params: SanctuaryStoneUniform,
    #[texture(101)]
    #[sampler(102)]
    pub noise_tex: Handle<Image>,
}

impl MaterialExtension for SanctuaryStoneExtension {
    fn fragment_shader() -> ShaderRef {
        "shaders/sanctuary_stone.wesl".into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        "shaders/sanctuary_stone.wesl".into()
    }
}

/// Extended PBR stone material used for sanctuary cobblestones, pillars, arches, and masonry.
pub type SanctuaryStoneMaterial = ExtendedMaterial<StandardMaterial, SanctuaryStoneExtension>;
