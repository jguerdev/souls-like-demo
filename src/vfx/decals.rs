use std::f32::consts::FRAC_PI_2;
use std::time::Instant;

use bevy::ecs::query::QueryFilter;
use bevy::light::NotShadowCaster;
use bevy::mesh::MeshVertexBufferLayoutRef;
use bevy::pbr::{MaterialPipeline, MaterialPipelineKey};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;
use tracing::info;

use crate::arena::{ARENA_RADIUS, build_soft_card_mesh};
use crate::boss::RematchRequestMessage;
use crate::vfx::pool::EntityRingPool;

/// Maximum pre-allocated battle decals in the pooled ring buffer (Ultra = 48, High = 36, Medium = 24, Low = 0).
pub const BATTLE_DECAL_POOL_CAPACITY: usize = 48;

/// Categorizes persistent combat ground decals rendered by `battle_decal.wesl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BattleDecalKind {
    /// Shattered stone impact cracks left by heavy slams and overhead strikes.
    SlamCrack,
    /// Charred soot & cooling ember veins from Vaelor's Phase 2/3 flame attacks.
    EmberScorch,
    /// Dark wet arterial blood splatters from melee hits and critical Ripostes.
    BloodSplatter,
}

impl BattleDecalKind {
    /// Numeric shader discriminator passed in `BattleDecalUniform::params.x`.
    #[inline]
    pub const fn shader_id(self) -> f32 {
        match self {
            Self::SlamCrack => 0.0,
            Self::EmberScorch => 1.0,
            Self::BloodSplatter => 2.0,
        }
    }
}

/// GPU uniform driving [`BattleDecalMaterial`] (`assets/shaders/battle_decal.wesl`).
#[derive(ShaderType, Reflect, Clone, Copy, Debug, PartialEq)]
pub struct BattleDecalUniform {
    /// `rgb`: primary decal color, `a`: peak opacity.
    pub color_primary: Vec4,
    /// `rgb`: secondary accent / ember glow / wet blood rim, `a`: accent/ember strength.
    pub color_secondary: Vec4,
    /// `x`: kind (`0=crack`, `1=scorch`, `2=blood`), `y`: fade `[0..1]`, `z`: pattern seed, `w`: reserved.
    pub params: Vec4,
}

impl Default for BattleDecalUniform {
    fn default() -> Self {
        Self::for_kind(BattleDecalKind::SlamCrack, 1.0)
    }
}

impl BattleDecalUniform {
    /// Builds tuned dark-fantasy colors for `kind` and deterministic `seed`.
    pub fn for_kind(kind: BattleDecalKind, seed: f32) -> Self {
        match kind {
            BattleDecalKind::SlamCrack => Self {
                color_primary: Vec4::new(0.015, 0.016, 0.020, 0.84),
                color_secondary: Vec4::new(0.10, 0.095, 0.09, 0.25),
                params: Vec4::new(kind.shader_id(), 1.0, seed, 1.0),
            },
            BattleDecalKind::EmberScorch => Self {
                color_primary: Vec4::new(0.012, 0.010, 0.012, 0.88),
                color_secondary: Vec4::new(6.8, 1.65, 0.16, 1.0),
                params: Vec4::new(kind.shader_id(), 1.0, seed, 1.0),
            },
            BattleDecalKind::BloodSplatter => Self {
                color_primary: Vec4::new(0.11, 0.008, 0.010, 0.86),
                color_secondary: Vec4::new(0.28, 0.018, 0.022, 0.45),
                params: Vec4::new(kind.shader_id(), 1.0, seed, 1.0),
            },
        }
    }
}

/// Depth-bias-safe ground battle decal material (`battle_decal.wesl`).
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct BattleDecalMaterial {
    #[uniform(0)]
    pub uniform: BattleDecalUniform,
}

impl Material for BattleDecalMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/battle_decal.wesl".into()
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

/// Active pooled battle decal instance resting flush above the cobblestones (`y ≈ 0.013..0.021`).
#[derive(Component, Debug, Clone)]
pub struct BattleDecal {
    pub active: bool,
    pub slot_index: usize,
    pub kind: BattleDecalKind,
    pub age: f32,
    pub lifetime: f32,
    pub material: Handle<BattleDecalMaterial>,
    pub last_fade: f32,
    pub last_ember: f32,
}

/// Resource controlling the active battle decal cap based on `GraphicsQuality` (`0..=48`).
#[derive(Resource, Debug, Clone, Copy)]
pub struct BattleDecalBudget {
    pub max_active: usize,
}

impl Default for BattleDecalBudget {
    fn default() -> Self {
        Self { max_active: 36 }
    }
}

/// Pre-allocated ring pool of persistent combat ground decals (zero per-hit allocations).
#[derive(Resource, Default)]
pub struct BattleDecalPool {
    pub ring: EntityRingPool,
    pub seed_counter: u32,
}

/// Spawns all `BATTLE_DECAL_POOL_CAPACITY` hidden ground decal quads at startup.
pub(crate) fn spawn_battle_decal_pool(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut decal_mats: ResMut<Assets<BattleDecalMaterial>>,
) {
    let started = Instant::now();
    let quad_mesh = meshes.add(build_soft_card_mesh(0.5, 0.5));
    let mut pool = BattleDecalPool {
        ring: EntityRingPool::with_capacity(BATTLE_DECAL_POOL_CAPACITY),
        seed_counter: 1,
    };

    for slot in 0..BATTLE_DECAL_POOL_CAPACITY {
        let mat = decal_mats.add(BattleDecalMaterial::default());
        let e = commands
            .spawn((
                Name::new("PooledBattleDecal"),
                NotShadowCaster,
                BattleDecal {
                    active: false,
                    slot_index: slot,
                    kind: BattleDecalKind::SlamCrack,
                    age: 0.0,
                    lifetime: 16.0,
                    material: mat.clone(),
                    last_fade: 0.0,
                    last_ember: 0.0,
                },
                Mesh3d(quad_mesh.clone()),
                MeshMaterial3d(mat),
                Transform::from_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
                Visibility::Hidden,
            ))
            .id();
        pool.ring.push(e);
    }

    commands.insert_resource(pool);
    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        pool_slots = BATTLE_DECAL_POOL_CAPACITY,
        "Spawned pooled battle decal ring"
    );
}

/// Parameters for placing a pooled persistent ground battle decal.
pub(crate) struct DecalSpawnSpec {
    pub xz: Vec2,
    pub floor_y: f32,
    pub yaw: f32,
    pub radius: f32,
    pub lifetime: f32,
    pub kind: BattleDecalKind,
}

/// Activates a pooled battle decal within the active [`BattleDecalBudget`] without heap allocation.
pub(crate) fn emit_pooled_decal<F: QueryFilter>(
    pool: &mut BattleDecalPool,
    budget: &BattleDecalBudget,
    decal_mats: &mut Assets<BattleDecalMaterial>,
    decals_q: &mut Query<(&mut BattleDecal, &mut Transform, &mut Visibility), F>,
    spec: DecalSpawnSpec,
) {
    if budget.max_active == 0 {
        return;
    }
    // Keep decals off the sanctuary parapet, but leave the areas beyond it alone.
    let dist = spec.xz.length();
    let on_parapet = (ARENA_RADIUS - 1.2..ARENA_RADIUS + 1.2).contains(&dist);
    let clamped_xz = if on_parapet {
        spec.xz.normalize_or_zero() * (ARENA_RADIUS - 1.2)
    } else {
        spec.xz
    };

    let limit = budget.max_active.min(pool.ring.len());
    let Some(entity) = pool.ring.acquire(|e| {
        decals_q
            .get(e)
            .is_ok_and(|(d, ..)| d.slot_index < limit && !d.active)
    }) else {
        return;
    };

    if let Ok((mut d, mut tf, mut vis)) = decals_q.get_mut(entity) {
        if d.slot_index >= limit {
            return;
        }
        pool.seed_counter = pool.seed_counter.wrapping_add(1);
        let seed = (pool.seed_counter as f32 * 2.371) % 97.0 + 0.5;
        d.active = true;
        d.kind = spec.kind;
        d.age = 0.0;
        d.lifetime = spec.lifetime.max(2.0);
        d.last_fade = 1.0;
        d.last_ember = if spec.kind == BattleDecalKind::EmberScorch {
            1.0
        } else {
            0.25
        };

        if let Some(mut mat) = decal_mats.get_mut(&d.material) {
            mat.uniform = BattleDecalUniform::for_kind(spec.kind, seed);
        }

        // Tiny deterministic vertical stagger prevents Z-fighting between overlapping scars
        let y = spec.floor_y + 0.013 + (d.slot_index % 16) as f32 * 0.0005;
        let diameter = (spec.radius * 2.0).clamp(0.45, 7.5);
        *tf = Transform::from_xyz(clamped_xz.x, y, clamped_xz.y)
            .with_rotation(Quat::from_rotation_y(spec.yaw) * Quat::from_rotation_x(-FRAC_PI_2))
            .with_scale(Vec3::new(diameter, diameter, 1.0));
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }
}

/// Smoothly cools ember scorch veins, fades expiring battle decals, enforces live budget caps,
/// and clears all decals cleanly when a rematch begins.
pub(crate) fn update_battle_decals(
    time: Res<Time>,
    budget: Res<BattleDecalBudget>,
    mut rematch_reader: MessageReader<RematchRequestMessage>,
    mut decal_mats: ResMut<Assets<BattleDecalMaterial>>,
    mut q: Query<(&mut BattleDecal, &mut Visibility)>,
) {
    let reset = rematch_reader.read().next().is_some();
    if reset {
        for (mut d, mut vis) in &mut q {
            d.active = false;
            d.age = 0.0;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
        return;
    }

    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }

    for (mut d, mut vis) in &mut q {
        if !d.active {
            continue;
        }
        if d.slot_index >= budget.max_active {
            d.active = false;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }

        d.age += dt;
        if d.age >= d.lifetime {
            d.active = false;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }

        let frac = (d.age / d.lifetime).clamp(0.0, 1.0);
        // Stay solid for 70% of lifetime, then fade smoothly to 0
        let fade = if frac > 0.70 {
            1.0 - ((frac - 0.70) / 0.30).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let ember = if d.kind == BattleDecalKind::EmberScorch {
            // Molten scorch veins cool down quickly over the first 4.5s into charred basalt
            (1.0 - (d.age / 4.5).clamp(0.0, 1.0)).powi(2)
        } else {
            d.last_ember
        };

        let changed = (d.last_fade - fade).abs() > 0.015 || (d.last_ember - ember).abs() > 0.02;
        if changed && let Some(mut mat) = decal_mats.get_mut(&d.material) {
            mat.uniform.params.y = fade;
            if d.kind == BattleDecalKind::EmberScorch {
                mat.uniform.color_secondary.w = ember;
            }
            d.last_fade = fade;
            d.last_ember = ember;
        }
    }
}
