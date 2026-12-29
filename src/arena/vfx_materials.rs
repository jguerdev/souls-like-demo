use std::f32::consts::PI;

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;

/// GPU uniform driving [`BrazierFlameMaterial`] (`assets/shaders/brazier_flame.wesl`).
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct BrazierFlameUniform {
    /// `rgb`: incandescent white-gold core HDR color, `a`: intensity multiplier.
    pub color_core: Vec4,
    /// `rgb`: molten amber mid-flame HDR color.
    pub color_mid: Vec4,
    /// `rgb`: deep crimson-orange ember tip HDR color.
    pub color_tip: Vec4,
    /// `x`: phase seed, `y`: live flicker multiplier, `z`: rise speed, `w`: domain-warp amplitude.
    pub params: Vec4,
}

impl BrazierFlameUniform {
    /// Creates a warm 2200K blackbody fire uniform seeded for brazier `phase`.
    pub fn for_phase(phase: f32) -> Self {
        Self {
            color_core: Vec4::new(9.8, 5.4, 1.35, 1.0),
            color_mid: Vec4::new(7.6, 1.75, 0.14, 1.0),
            color_tip: Vec4::new(2.8, 0.28, 0.015, 1.0),
            params: Vec4::new(phase, 1.0, 1.45, 0.42),
        }
    }
}

impl Default for BrazierFlameUniform {
    fn default() -> Self {
        Self::for_phase(0.0)
    }
}

/// Custom additive volumetric-style animated brazier flame material (`brazier_flame.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct BrazierFlameMaterial {
    #[uniform(0)]
    pub uniform: BrazierFlameUniform,
    #[texture(1)]
    #[sampler(2)]
    pub noise_tex: Handle<Image>,
}

impl Material for BrazierFlameMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/brazier_flame.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// GPU uniform driving [`FogGateMaterial`] (`assets/shaders/fog_gate.wesl`).
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct FogGateUniform {
    /// `rgb`: spectral cool ash-mist base color, `a`: peak opacity.
    pub base_color: Vec4,
    /// `rgb`: luminous crest/Fresnel color, `a`: emissive intensity scale.
    pub glow_color: Vec4,
    /// `x`: scroll speed, `y`: noise scale, `z`: Fresnel power, `w`: reserved.
    pub params: Vec4,
}

impl Default for FogGateUniform {
    fn default() -> Self {
        Self {
            base_color: Vec4::new(0.24, 0.29, 0.40, 0.78),
            glow_color: Vec4::new(1.45, 1.62, 2.05, 1.25),
            params: Vec4::new(0.55, 3.2, 2.0, 1.0),
        }
    }
}

/// Custom swirling spectral ash-fog gate material (`fog_gate.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FogGateMaterial {
    #[uniform(0)]
    pub uniform: FogGateUniform,
}

impl Material for FogGateMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/fog_gate.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// GPU uniform driving [`SlashRibbonMaterial`] (`assets/shaders/slash_ribbon.wesl`).
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct SlashRibbonUniform {
    /// `rgb`: leading blade-edge HDR color, `a`: brightness multiplier.
    pub edge_color: Vec4,
    /// `rgb`: trailing wake HDR color, `a`: alpha erosion progress `[0.0, 1.0]`.
    pub trail_color: Vec4,
    /// `x`: noise frequency, `y`: scroll speed, `z`: leading-edge sharpness, `w`: phase seed.
    pub params: Vec4,
}

impl Default for SlashRibbonUniform {
    fn default() -> Self {
        Self::player_steel()
    }
}

impl SlashRibbonUniform {
    /// Burnished steel-gold slash arc for the Paladin's battleaxe.
    pub fn player_steel() -> Self {
        Self {
            edge_color: Vec4::new(6.8, 5.6, 3.2, 1.0),
            trail_color: Vec4::new(2.6, 2.1, 1.3, 0.0),
            params: Vec4::new(3.6, 2.4, 3.2, 0.0),
        }
    }

    /// Silver-cyan deflect arc for the Paladin's timed heater-shield Parry.
    pub fn parry_sweep() -> Self {
        Self {
            edge_color: Vec4::new(5.5, 8.2, 12.5, 1.15),
            trail_color: Vec4::new(1.8, 3.4, 6.2, 0.0),
            params: Vec4::new(4.2, 3.0, 2.8, 1.7),
        }
    }

    /// Smoldering crimson-ash slash arc for Vaelor Phase 1.
    pub fn boss_phase1() -> Self {
        Self {
            edge_color: Vec4::new(9.5, 2.4, 0.45, 1.05),
            trail_color: Vec4::new(3.6, 0.52, 0.14, 0.0),
            params: Vec4::new(3.4, 2.8, 2.6, 3.1),
        }
    }

    /// Blazing ember-flame slash arc for Vaelor Phase 2.
    pub fn boss_phase2() -> Self {
        Self {
            edge_color: Vec4::new(16.0, 5.4, 0.75, 1.25),
            trail_color: Vec4::new(6.8, 1.15, 0.12, 0.0),
            params: Vec4::new(4.0, 3.4, 2.4, 5.3),
        }
    }

    /// Incandescent white-gold & roaring flame-orange slash ribbon for Vaelor's unblockable flame specials.
    pub fn boss_flame_special() -> Self {
        Self {
            edge_color: Vec4::new(26.0, 12.5, 2.6, 1.45),
            trail_color: Vec4::new(12.0, 3.1, 0.28, 0.0),
            params: Vec4::new(4.8, 4.2, 2.2, 7.9),
        }
    }

    /// Deep arterial crimson-steel chest-impale / wrench-out slash ribbon for critical Ripostes.
    pub fn riposte_crimson() -> Self {
        Self {
            edge_color: Vec4::new(4.8, 0.42, 0.24, 1.05),
            trail_color: Vec4::new(1.75, 0.06, 0.05, 0.0),
            params: Vec4::new(4.6, 3.8, 3.4, 2.1),
        }
    }
}

/// Custom alpha-eroded energy slash ribbon material (`slash_ribbon.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct SlashRibbonMaterial {
    #[uniform(0)]
    pub uniform: SlashRibbonUniform,
}

impl Material for SlashRibbonMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/slash_ribbon.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// GPU uniform driving [`SoftParticleMaterial`] (`assets/shaders/soft_mist.wesl`).
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct SoftParticleUniform {
    /// `rgb`: linear emissive/mist color, `a`: peak opacity.
    pub color: Vec4,
    /// `x`: noise_amount (`0.0` = clean radial mote, `1.0` = wispy mist), `y`: drift_speed,
    /// `z`: noise_scale, `w`: phase_seed.
    pub params: Vec4,
}

impl Default for SoftParticleUniform {
    fn default() -> Self {
        Self::ash_mote()
    }
}

impl SoftParticleUniform {
    /// Soft-edged ambient drifting ash flake.
    pub fn ash_mote() -> Self {
        Self {
            color: Vec4::new(0.42, 0.44, 0.50, 0.52),
            params: Vec4::new(0.15, 0.4, 2.0, 0.0),
        }
    }

    /// Soft-edged glowing ember cinder rising from braziers.
    pub fn ember_mote() -> Self {
        Self {
            color: Vec4::new(14.0, 3.8, 0.45, 0.95),
            params: Vec4::new(0.0, 0.0, 1.0, 0.0),
        }
    }

    /// Subtle ground-hugging outer sanctuary mist wisp.
    pub fn ground_mist(phase: f32) -> Self {
        Self {
            color: Vec4::new(0.18, 0.22, 0.32, 0.14),
            params: Vec4::new(0.95, 0.38, 2.4, phase),
        }
    }

    /// Sparse diagonal dusk drizzle / wind-mist streak.
    pub fn drizzle_streak() -> Self {
        Self {
            color: Vec4::new(0.54, 0.62, 0.78, 0.22),
            params: Vec4::new(0.0, 0.0, 1.0, 0.0),
        }
    }

    /// Billowing heavy-slam stone-dust plume burst.
    pub fn stone_dust() -> Self {
        Self {
            color: Vec4::new(0.32, 0.31, 0.30, 0.42),
            params: Vec4::new(0.88, 0.55, 2.6, 1.3),
        }
    }

    /// Fine dark crimson flesh-slash blood mist burst on melee impacts.
    pub fn blood_mist() -> Self {
        Self {
            color: Vec4::new(0.42, 0.025, 0.028, 0.58),
            params: Vec4::new(0.76, 0.45, 3.0, 2.7),
        }
    }
}

/// Soft radial / FBM-eroded translucent card material for mist wisps, ash flakes, and ember motes.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct SoftParticleMaterial {
    #[uniform(0)]
    pub uniform: SoftParticleUniform,
    #[texture(1)]
    #[sampler(2)]
    pub noise_tex: Handle<Image>,
    pub additive: bool,
}

impl Material for SoftParticleMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/soft_mist.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        if self.additive {
            AlphaMode::Add
        } else {
            AlphaMode::Blend
        }
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// GPU uniform driving [`AmbientParticleMaterial`] (`assets/shaders/ambient_particle.wesl`) for
/// batched GPU-animated ambient ash, brazier embers, dusk drizzle, and outer ground mist.
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct AmbientParticleUniform {
    /// `rgb`: linear emissive/mist tint, `a`: peak opacity.
    pub color: Vec4,
    /// `x`: mode (`0.0`=Ash, `1.0`=Ember, `2.0`=Drizzle, `3.0`=Mist),
    /// `y`: max visible `detail_tier`, `z`: noise_amount, `w`: noise_scale.
    pub params: Vec4,
}

impl Default for AmbientParticleUniform {
    fn default() -> Self {
        Self::ash_batch(2.0)
    }
}

impl AmbientParticleUniform {
    /// Batched falling ambient ash flakes.
    pub fn ash_batch(max_tier: f32) -> Self {
        Self {
            color: Vec4::new(0.42, 0.44, 0.50, 0.52),
            params: Vec4::new(0.0, max_tier, 0.15, 2.0),
        }
    }

    /// Batched rising incandescent brazier ember motes.
    pub fn ember_batch(max_tier: f32) -> Self {
        Self {
            color: Vec4::new(14.0, 3.8, 0.45, 0.95),
            params: Vec4::new(1.0, max_tier, 0.0, 1.0),
        }
    }

    /// Batched diagonal wind-driven twilight drizzle streaks.
    pub fn drizzle_batch(max_tier: f32) -> Self {
        Self {
            color: Vec4::new(0.54, 0.62, 0.78, 0.22),
            params: Vec4::new(2.0, max_tier, 0.0, 1.0),
        }
    }

    /// Batched subtle ground-hugging outer sanctuary & pillar-base mist cards.
    pub fn ground_mist_batch(max_tier: f32) -> Self {
        Self {
            color: Vec4::new(0.18, 0.22, 0.32, 0.14),
            params: Vec4::new(3.0, max_tier, 0.95, 2.4),
        }
    }
}

/// Custom GPU-animated, camera-billboarded batched particle material (`ambient_particle.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct AmbientParticleMaterial {
    #[uniform(0)]
    pub uniform: AmbientParticleUniform,
    #[texture(1)]
    #[sampler(2)]
    pub noise_tex: Handle<Image>,
    pub additive: bool,
}

impl Material for AmbientParticleMaterial {
    fn vertex_shader() -> ShaderRef {
        "shaders/ambient_particle.wesl".into()
    }

    fn fragment_shader() -> ShaderRef {
        "shaders/ambient_particle.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        if self.additive {
            AlphaMode::Add
        } else {
            AlphaMode::Blend
        }
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// GPU uniform driving [`SunbeamMaterial`] (`assets/shaders/sunbeam.wesl`) for sculpted diagonal
/// volumetric god-ray light shafts streaming through the North Cathedral Apse arches.
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct SunbeamUniform {
    /// `rgb`: volumetric shaft HDR tint, matching the overcast light, `a`: peak opacity/intensity (`0.0` on Low).
    pub color: Vec4,
    /// `x`: dust drift speed, `y`: noise scale, `z`: phase seed, `w`: transverse edge softness.
    pub params: Vec4,
}

impl Default for SunbeamUniform {
    fn default() -> Self {
        Self::for_phase(0.0, 0.14)
    }
}

impl SunbeamUniform {
    /// Creates a pale god-ray shaft uniform seeded by `phase` and `intensity`.
    pub fn for_phase(phase: f32, intensity: f32) -> Self {
        Self {
            color: Vec4::new(1.62, 1.64, 1.66, intensity),
            params: Vec4::new(0.42, 2.2, phase, 2.2),
        }
    }
}

/// Additive view-angle-softened volumetric god-ray shaft material (`sunbeam.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct SunbeamMaterial {
    #[uniform(0)]
    pub uniform: SunbeamUniform,
    #[texture(1)]
    #[sampler(2)]
    pub noise_tex: Handle<Image>,
}

impl Material for SunbeamMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/sunbeam.wesl".into()
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }

    fn enable_prepass() -> bool {
        false
    }

    fn enable_shadows() -> bool {
        false
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Builds a 2-plane crossed volumetric light-shaft ribbon (`±35°`) spanning `y = 0..length`
/// with flared lower spread so diagonal sunbeams read smoothly from any third-person camera angle.
pub fn build_sunbeam_shaft_mesh(top_half_w: f32, bot_half_w: f32, length: f32) -> Mesh {
    let angles = [-0.62_f32, 0.62_f32];
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(angles.len() * 4);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(angles.len() * 4);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(angles.len() * 4);
    let mut indices: Vec<u32> = Vec::with_capacity(angles.len() * 6);

    for &angle in &angles {
        let cx = angle.cos();
        let sz = angle.sin();
        let nx = -sz;
        let nz = cx;
        let base = positions.len() as u32;
        positions.push([-cx * bot_half_w, 0.0, -sz * bot_half_w]);
        positions.push([cx * bot_half_w, 0.0, sz * bot_half_w]);
        positions.push([cx * top_half_w, length, sz * top_half_w]);
        positions.push([-cx * top_half_w, length, -sz * top_half_w]);
        for _ in 0..4 {
            normals.push([nx, 0.0, nz]);
        }
        uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Builds a 3-plane crossed volumetric flame ribbon cluster (`0°`, `60°`, `120°`) with base at
/// `y = 0.0`, height `height`, and half-width `half_width` so brazier fire reads cleanly from
/// every camera azimuth with zero primitive cone silhouettes.
pub fn build_flame_ribbon_cluster_mesh(half_width: f32, height: f32) -> Mesh {
    let planes = 3_usize;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(planes * 4);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(planes * 4);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(planes * 4);
    let mut indices: Vec<u32> = Vec::with_capacity(planes * 6);

    for p in 0..planes {
        let angle = (p as f32 / planes as f32) * PI;
        let rx = angle.cos() * half_width;
        let rz = angle.sin() * half_width;
        let nx = -angle.sin();
        let nz = angle.cos();

        let base = positions.len() as u32;
        positions.push([-rx, 0.0, -rz]);
        positions.push([rx, 0.0, rz]);
        positions.push([rx, height, rz]);
        positions.push([-rx, height, -rz]);

        for _ in 0..4 {
            normals.push([nx, 0.0, nz]);
        }
        uvs.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Builds a tapered velocity-aligned needle/diamond spark streak mesh (`-Z` = leading bright tip,
/// `+Z` = sharp tapered tail) replacing blocky cuboid sparks.
pub fn build_tapered_spark_mesh(radius: f32, length: f32) -> Mesh {
    let tip_front = [0.0, 0.0, -length * 0.35];
    let tip_back = [0.0, 0.0, length * 0.65];
    let mid_z = -length * 0.08;
    let ring = [
        [radius, 0.0, mid_z],
        [0.0, radius, mid_z],
        [-radius, 0.0, mid_z],
        [0.0, -radius, mid_z],
    ];

    let mut positions = Vec::with_capacity(6);
    positions.push(tip_front);
    positions.extend_from_slice(&ring);
    positions.push(tip_back);

    let mut uvs = Vec::with_capacity(6);
    uvs.push([0.5, 1.0]);
    uvs.extend_from_slice(&[[1.0, 0.5], [0.5, 0.5], [0.0, 0.5], [0.5, 0.5]]);
    uvs.push([0.5, 0.0]);

    let mut indices = Vec::with_capacity(24);
    for i in 0..4_u32 {
        let next = (i + 1) % 4;
        // Front pyramid
        indices.extend_from_slice(&[0, 1 + i, 1 + next]);
        // Rear tapered tail
        indices.extend_from_slice(&[5, 1 + next, 1 + i]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();
    mesh
}

/// Builds a centered unit vertical quad in XY (`[-half_w..half_w] x [-half_h..half_h]`)
/// with clean `[0, 1] x [0, 1]` UVs for soft mist cards, ash flakes, and ember motes.
pub fn build_soft_card_mesh(half_w: f32, half_h: f32) -> Mesh {
    let positions = vec![
        [-half_w, -half_h, 0.0],
        [half_w, -half_h, 0.0],
        [half_w, half_h, 0.0],
        [-half_w, half_h, 0.0],
    ];
    let normals = vec![[0.0, 0.0, 1.0]; 4];
    let uvs = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let indices = vec![0_u32, 1, 2, 0, 2, 3];

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}
