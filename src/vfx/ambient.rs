use std::f32::consts::TAU;
use std::time::Instant;

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::light::NotShadowCaster;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::*;

use crate::arena::{
    ARENA_RADIUS, AmbientParticleMaterial, AmbientParticleUniform, PILLAR_RING_RADIUS,
    brazier_positions, pillar_positions,
};

/// Number of continuously drifting ash flakes packed into the single GPU-animated ash mesh.
pub const AMBIENT_ASH_COUNT: usize = 96;

/// Number of rising ember motes per sanctuary brazier packed into the single GPU-animated ember mesh.
pub const BRAZIER_EMBERS_PER_FIRE: usize = 9;

/// Number of subtle ground-hugging drifting mist cards packed into the single GPU-animated mist mesh.
pub const GROUND_MIST_CARD_COUNT: usize = 20;

/// Number of sparse diagonal wind-driven dusk drizzle streaks packed into the single drizzle mesh.
pub const DRIZZLE_STREAK_COUNT: usize = 36;

/// Classifies one of the 4 GPU-animated batched ambient weather particle meshes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbientBatchKind {
    Ash,
    BrazierEmbers,
    GroundMist,
    Drizzle,
}

/// Marker attached to each of the 4 GPU-animated ambient weather batch entities so
/// `apply_graphics_quality_preset` can toggle visibility or scale visible particle density in O(1).
#[derive(Component, Debug, Clone)]
pub struct AmbientWeatherBatch {
    pub kind: AmbientBatchKind,
    pub material: Handle<AmbientParticleMaterial>,
}

/// Builder accumulating GPU-animated billboard quads into a single static batched Bevy [`Mesh`].
struct ParticleBatchBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    half_sizes: Vec<[f32; 2]>,
    meta_colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl ParticleBatchBuilder {
    fn with_capacity(quad_count: usize) -> Self {
        Self {
            positions: Vec::with_capacity(quad_count * 4),
            normals: Vec::with_capacity(quad_count * 4),
            uvs: Vec::with_capacity(quad_count * 4),
            half_sizes: Vec::with_capacity(quad_count * 4),
            meta_colors: Vec::with_capacity(quad_count * 4),
            indices: Vec::with_capacity(quad_count * 6),
        }
    }

    fn push_particle(
        &mut self,
        anchor: Vec3,
        kinematics: [f32; 3],
        half_size: [f32; 2],
        meta: [f32; 4],
    ) {
        let base = self.positions.len() as u32;
        let pos = anchor.to_array();
        for _ in 0..4 {
            self.positions.push(pos);
            self.normals.push(kinematics);
            self.half_sizes.push(half_size);
            self.meta_colors.push(meta);
        }
        self.uvs
            .extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn build(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, self.half_sizes);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.meta_colors);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

/// Builds the single batched GPU-animated ambient ash mesh (`AMBIENT_ASH_COUNT` quads).
pub fn build_batched_ambient_ash_mesh() -> Mesh {
    let mut b = ParticleBatchBuilder::with_capacity(AMBIENT_ASH_COUNT);
    for i in 0..AMBIENT_ASH_COUNT {
        let fi = i as f32;
        let r = ((fi + 0.5) / AMBIENT_ASH_COUNT as f32).sqrt() * (ARENA_RADIUS - 1.5);
        let theta = fi * 2.399_963_2;
        let x = theta.cos() * r;
        let z = theta.sin() * r;
        let initial_y = (fi * 1.73) % 11.0 + 0.5;
        let scale = 0.72 + (i % 4) as f32 * 0.24;
        let fall_speed = 0.45 + (fi % 5.0) * 0.14;
        let drift_radius = 0.48 + (fi % 3.0) * 0.28;
        let phase = fi * 0.91;
        let tier = (i % 3) as f32;
        b.push_particle(
            Vec3::new(x, initial_y, z),
            [fall_speed, drift_radius, phase],
            [0.040, 0.040],
            [tier, initial_y, 11.5, scale],
        );
    }
    b.build()
}

/// Builds the single batched GPU-animated rising brazier ember mesh (`6 * 9 = 54` quads).
pub fn build_batched_brazier_embers_mesh() -> Mesh {
    let positions = brazier_positions();
    let total = positions.len() * BRAZIER_EMBERS_PER_FIRE;
    let mut b = ParticleBatchBuilder::with_capacity(total);
    for (b_idx, b_pos) in positions.into_iter().enumerate() {
        for j in 0..BRAZIER_EMBERS_PER_FIRE {
            let fj = (b_idx * BRAZIER_EMBERS_PER_FIRE + j) as f32;
            let origin = Vec3::new(b_pos.x, 1.85, b_pos.z);
            let rise_speed = 0.78 + (j as f32 % 4.0) * 0.26;
            let max_height = 3.8 + (j as f32 % 3.0) * 1.05;
            let swirl_radius = 0.24 + (j as f32 % 3.0) * 0.15;
            let phase = fj * 1.37;
            b.push_particle(
                origin,
                [rise_speed, max_height, phase],
                [0.032, 0.032],
                [0.0, swirl_radius, 0.0, 0.92],
            );
        }
    }
    b.build()
}

/// Builds the single batched GPU-animated outer-ring & pillar-base ground mist mesh.
pub fn build_batched_ground_mist_mesh() -> Mesh {
    let pillars = pillar_positions();
    let mut b = ParticleBatchBuilder::with_capacity(GROUND_MIST_CARD_COUNT);
    for i in 0..GROUND_MIST_CARD_COUNT {
        let fi = i as f32;
        let (angle, radius, base_y, detail_tier) = if i < 12 {
            let a = (fi / 12.0) * TAU + 0.2;
            let r = 13.8 + ((i * 5) % 4) as f32 * 1.7;
            let y = 0.85 + ((i * 3) % 3) as f32 * 0.28;
            (a, r, y, if i % 2 == 0 { 0.0 } else { 1.0 })
        } else {
            let p = pillars[(i - 12) % pillars.len()];
            let a = p.x.atan2(p.z);
            (a, PILLAR_RING_RADIUS - 1.15, 0.72, 1.0)
        };
        let drift_speed = 0.016 + (i % 3) as f32 * 0.008;
        let phase = fi * 1.47;
        b.push_particle(
            Vec3::new(angle.sin() * radius, base_y, angle.cos() * radius),
            [drift_speed, 0.0, phase],
            [3.20, 1.15],
            [detail_tier, angle, radius, 1.0],
        );
    }
    b.build()
}

/// Builds the single batched GPU-animated diagonal twilight drizzle streak mesh.
pub fn build_batched_drizzle_mesh() -> Mesh {
    let mut b = ParticleBatchBuilder::with_capacity(DRIZZLE_STREAK_COUNT);
    for i in 0..DRIZZLE_STREAK_COUNT {
        let fi = i as f32;
        let r = ((fi + 0.5) / DRIZZLE_STREAK_COUNT as f32).sqrt() * (ARENA_RADIUS - 2.0);
        let theta = fi * 2.399_963_2 + 0.6;
        let x = theta.cos() * r;
        let z = theta.sin() * r;
        let fall_speed = 9.5 + (i % 4) as f32 * 1.6;
        let phase = fi * 0.73;
        let detail_tier = if i < DRIZZLE_STREAK_COUNT / 2 {
            1.0
        } else {
            2.0
        };
        b.push_particle(
            Vec3::new(x, 6.0, z),
            [fall_speed, 12.0, phase],
            [0.012, 0.32],
            [detail_tier, 2.1, 1.4, 1.0],
        );
    }
    b.build()
}

/// Spawns all 4 GPU-animated batched ambient weather particle entities (`AmbientAshBatch`,
/// `BrazierEmbersBatch`, `GroundMistBatch`, `DuskDrizzleBatch`) — replacing 210 CPU-mutated
/// billboard entities with 4 static draw calls and zero per-frame CPU update cost.
pub(crate) fn spawn_ambient_weather_batches(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut ambient_mats: ResMut<Assets<AmbientParticleMaterial>>,
    assets: Res<super::VfxAssets>,
) {
    let started = Instant::now();
    let noise_tex = assets.noise_tex.clone();

    let ash_mat = ambient_mats.add(AmbientParticleMaterial {
        uniform: AmbientParticleUniform::ash_batch(2.0),
        noise_tex: noise_tex.clone(),
        additive: false,
    });
    commands.spawn((
        Name::new("AmbientAshBatch"),
        NotShadowCaster,
        NoFrustumCulling,
        AmbientWeatherBatch {
            kind: AmbientBatchKind::Ash,
            material: ash_mat.clone(),
        },
        Mesh3d(meshes.add(build_batched_ambient_ash_mesh())),
        MeshMaterial3d(ash_mat),
        Transform::IDENTITY,
    ));

    let ember_mat = ambient_mats.add(AmbientParticleMaterial {
        uniform: AmbientParticleUniform::ember_batch(2.0),
        noise_tex: noise_tex.clone(),
        additive: true,
    });
    commands.spawn((
        Name::new("BrazierEmbersBatch"),
        NotShadowCaster,
        NoFrustumCulling,
        AmbientWeatherBatch {
            kind: AmbientBatchKind::BrazierEmbers,
            material: ember_mat.clone(),
        },
        Mesh3d(meshes.add(build_batched_brazier_embers_mesh())),
        MeshMaterial3d(ember_mat),
        Transform::IDENTITY,
    ));

    let mist_mat = ambient_mats.add(AmbientParticleMaterial {
        uniform: AmbientParticleUniform::ground_mist_batch(1.0),
        noise_tex: noise_tex.clone(),
        additive: false,
    });
    commands.spawn((
        Name::new("GroundMistBatch"),
        NotShadowCaster,
        NoFrustumCulling,
        AmbientWeatherBatch {
            kind: AmbientBatchKind::GroundMist,
            material: mist_mat.clone(),
        },
        Mesh3d(meshes.add(build_batched_ground_mist_mesh())),
        MeshMaterial3d(mist_mat),
        Transform::IDENTITY,
    ));

    let drizzle_mat = ambient_mats.add(AmbientParticleMaterial {
        uniform: AmbientParticleUniform::drizzle_batch(1.0),
        noise_tex,
        additive: true,
    });
    commands.spawn((
        Name::new("DuskDrizzleBatch"),
        NotShadowCaster,
        NoFrustumCulling,
        AmbientWeatherBatch {
            kind: AmbientBatchKind::Drizzle,
            material: drizzle_mat.clone(),
        },
        Mesh3d(meshes.add(build_batched_drizzle_mesh())),
        MeshMaterial3d(drizzle_mat),
        Transform::IDENTITY,
    ));
    tracing::info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        "Spawned batched ambient weather meshes"
    );
}
