use std::time::Instant;

use bevy::ecs::query::QueryFilter;
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use tracing::info;

use crate::arena::{SlashRibbonMaterial, SlashRibbonUniform, SoftParticleMaterial};
use crate::camera::CameraRig;
use crate::player::Player;
use crate::world::ground::GroundState;

/// Pre-allocated pool capacities sized for peak combat intensity (parry + riposte + Phase 3
/// earth-shattering fire moves + continuous flaming sword + armor-rip debris + dust/blood puffs)
/// with zero runtime entity spawn/despawn or material asset allocation.
pub const SPARK_POOL_CAPACITY: usize = 192;
pub const SLASH_POOL_CAPACITY: usize = 12;
pub const RING_POOL_CAPACITY: usize = 10;
pub const FLASH_LIGHT_POOL_CAPACITY: usize = 6;
pub const FISSURE_POOL_CAPACITY: usize = 48;
pub const ROCK_SLAB_POOL_CAPACITY: usize = 40;
pub const ARMOR_SHARD_POOL_CAPACITY: usize = 20;
pub const IMPACT_PUFF_POOL_CAPACITY: usize = 28;

/// Short-lived ballistic spark/mote particle with velocity-stretched streak orientation.
#[derive(Component, Debug, Clone)]
pub struct SparkParticle {
    pub active: bool,
    pub velocity: Vec3,
    pub gravity: f32,
    pub drag: f32,
    pub age: f32,
    pub lifetime: f32,
    pub initial_scale: Vec3,
}

impl Default for SparkParticle {
    fn default() -> Self {
        Self {
            active: false,
            velocity: Vec3::ZERO,
            gravity: 16.0,
            drag: 2.0,
            age: 0.0,
            lifetime: 0.3,
            initial_scale: Vec3::ONE,
        }
    }
}

/// Short-lived expanding shockwave / parry ring or custom shader slash arc.
#[derive(Component, Debug, Clone)]
pub struct ExpandingVfx {
    pub active: bool,
    pub age: f32,
    pub lifetime: f32,
    pub start_scale: Vec3,
    pub end_scale: Vec3,
    pub spin_rate_y: f32,
    pub slash_material: Option<Handle<SlashRibbonMaterial>>,
}

impl Default for ExpandingVfx {
    fn default() -> Self {
        Self {
            active: false,
            age: 0.0,
            lifetime: 0.3,
            start_scale: Vec3::ONE,
            end_scale: Vec3::ONE,
            spin_rate_y: 0.0,
            slash_material: None,
        }
    }
}

/// Brief combat flash light (e.g. Parry burst, Riposte impact, Phase 2 eruption).
#[derive(Component, Debug, Clone)]
pub struct FlashLight {
    pub active: bool,
    pub age: f32,
    pub lifetime: f32,
    pub peak_intensity: f32,
}

impl Default for FlashLight {
    fn default() -> Self {
        Self {
            active: false,
            age: 0.0,
            lifetime: 0.3,
            peak_intensity: 0.0,
        }
    }
}

/// Pooled animated molten ground fissure decal/crack strip lying flush above the flagstones
/// (`y ≈ 0.04`). Propagates outward via `delay_s`, flares bright molten orange-white, cools to
/// glowing dark ember, and hides cleanly with zero floor-collider deformation.
#[derive(Component, Debug, Clone)]
pub struct GroundFissureStrip {
    pub active: bool,
    pub delay_s: f32,
    pub age: f32,
    pub lifetime: f32,
    pub target_scale: Vec3,
    pub material: Handle<StandardMaterial>,
}

/// Pooled erupting jagged dark-basalt rock wedge that violently tilts/heaves upward out of the
/// floor on earth-shattering impacts, holds amid fire sparks, and sinks back down cleanly.
#[derive(Component, Debug, Clone)]
pub struct EruptingRockSlab {
    pub active: bool,
    pub delay_s: f32,
    pub age: f32,
    pub lifetime: f32,
    pub base_pos: Vec3,
    pub peak_rise_y: f32,
    pub base_rot: Quat,
    pub peak_rot: Quat,
    pub scale: Vec3,
}

impl Default for EruptingRockSlab {
    fn default() -> Self {
        Self {
            active: false,
            delay_s: 0.0,
            age: 0.0,
            lifetime: 1.4,
            base_pos: Vec3::ZERO,
            peak_rise_y: 0.6,
            base_rot: Quat::IDENTITY,
            peak_rot: Quat::IDENTITY,
            scale: Vec3::ONE,
        }
    }
}

/// Pooled spinning iron armor plate shard launched tumbling and bouncing across the flagstones
/// during Beat 2 of Vaelor's Phase 3 armor-ripping transformation cutscene.
#[derive(Component, Debug, Clone)]
pub struct ArmorPieceDebris {
    pub active: bool,
    pub velocity: Vec3,
    pub angular_vel: Vec3,
    pub age: f32,
    pub lifetime: f32,
    pub scale: Vec3,
}

impl Default for ArmorPieceDebris {
    fn default() -> Self {
        Self {
            active: false,
            velocity: Vec3::ZERO,
            angular_vel: Vec3::ZERO,
            age: 0.0,
            lifetime: 3.5,
            scale: Vec3::ONE,
        }
    }
}

/// Ring-buffer entity pool eliminating mid-combat `Commands::spawn`/`despawn` and `Assets::add` churn.
/// Slots are recycled in round-robin order (free slots first, then oldest active slot if saturated).
#[derive(Debug, Default)]
pub struct EntityRingPool {
    slots: Vec<Entity>,
    cursor: usize,
}

impl EntityRingPool {
    /// Creates an empty ring pool pre-sized for `capacity` slots.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            slots: Vec::with_capacity(capacity),
            cursor: 0,
        }
    }

    /// Registers a pre-spawned entity into the pool.
    pub fn push(&mut self, entity: Entity) {
        self.slots.push(entity);
    }

    /// Returns total pre-allocated slot count.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Returns `true` when the pool has no slots.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Acquires the next slot entity using `is_free` to prefer inactive slots before stealing the
    /// oldest active slot when saturated.
    pub fn acquire(&mut self, mut is_free: impl FnMut(Entity) -> bool) -> Option<Entity> {
        let len = self.slots.len();
        if len == 0 {
            return None;
        }
        for offset in 0..len {
            let idx = (self.cursor + offset) % len;
            let e = self.slots[idx];
            if is_free(e) {
                self.cursor = (idx + 1) % len;
                return Some(e);
            }
        }
        let stolen = self.slots[self.cursor];
        self.cursor = (self.cursor + 1) % len;
        Some(stolen)
    }
}

/// Pooled soft-card volumetric puff for flesh-slash blood mist bursts and heavy-slam stone-dust plumes.
#[derive(Component, Debug, Clone)]
pub struct ImpactPuff {
    pub active: bool,
    pub velocity: Vec3,
    pub age: f32,
    pub lifetime: f32,
    pub start_scale: Vec3,
    pub end_scale: Vec3,
    pub spin_rate: f32,
}

impl Default for ImpactPuff {
    fn default() -> Self {
        Self {
            active: false,
            velocity: Vec3::ZERO,
            age: 0.0,
            lifetime: 0.45,
            start_scale: Vec3::splat(0.35),
            end_scale: Vec3::splat(1.35),
            spin_rate: 1.5,
        }
    }
}

/// Resource holding all pre-spawned combat VFX entity pools and pre-allocated slash ribbon materials.
#[derive(Resource, Default)]
pub struct VfxPool {
    pub sparks: EntityRingPool,
    pub slash_ribbons: EntityRingPool,
    pub rings: EntityRingPool,
    pub flash_lights: EntityRingPool,
    pub fissures: EntityRingPool,
    pub rock_slabs: EntityRingPool,
    pub armor_shards: EntityRingPool,
    pub impact_puffs: EntityRingPool,
}

/// Spawns all pooled combat VFX entities hidden at startup so combat triggers zero spawns/despawns.
pub(crate) fn spawn_vfx_pools(
    mut commands: Commands,
    assets: Res<super::VfxAssets>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut slash_mats: ResMut<Assets<SlashRibbonMaterial>>,
) {
    let started = Instant::now();
    let mut pool = VfxPool {
        sparks: EntityRingPool::with_capacity(SPARK_POOL_CAPACITY),
        slash_ribbons: EntityRingPool::with_capacity(SLASH_POOL_CAPACITY),
        rings: EntityRingPool::with_capacity(RING_POOL_CAPACITY),
        flash_lights: EntityRingPool::with_capacity(FLASH_LIGHT_POOL_CAPACITY),
        fissures: EntityRingPool::with_capacity(FISSURE_POOL_CAPACITY),
        rock_slabs: EntityRingPool::with_capacity(ROCK_SLAB_POOL_CAPACITY),
        armor_shards: EntityRingPool::with_capacity(ARMOR_SHARD_POOL_CAPACITY),
        impact_puffs: EntityRingPool::with_capacity(IMPACT_PUFF_POOL_CAPACITY),
    };

    for _ in 0..SPARK_POOL_CAPACITY {
        let e = commands
            .spawn((
                Name::new("PooledSparkVfx"),
                NotShadowCaster,
                SparkParticle::default(),
                Mesh3d(assets.spark_mesh.clone()),
                MeshMaterial3d(assets.spark_steel_mat.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.sparks.push(e);
    }

    for _ in 0..SLASH_POOL_CAPACITY {
        let mat = slash_mats.add(SlashRibbonMaterial {
            uniform: SlashRibbonUniform::player_steel(),
        });
        let e = commands
            .spawn((
                Name::new("PooledSlashRibbonVfx"),
                NotShadowCaster,
                ExpandingVfx {
                    slash_material: Some(mat.clone()),
                    ..default()
                },
                Mesh3d(assets.slash_mesh.clone()),
                MeshMaterial3d(mat),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.slash_ribbons.push(e);
    }

    for _ in 0..RING_POOL_CAPACITY {
        let e = commands
            .spawn((
                Name::new("PooledRingVfx"),
                NotShadowCaster,
                ExpandingVfx::default(),
                Mesh3d(assets.ring_mesh.clone()),
                MeshMaterial3d(assets.spark_ember_mat.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.rings.push(e);
    }

    for _ in 0..FLASH_LIGHT_POOL_CAPACITY {
        let e = commands
            .spawn((
                Name::new("PooledFlashLight"),
                FlashLight::default(),
                PointLight {
                    color: Color::srgb(1.0, 0.88, 0.38),
                    intensity: 0.0,
                    range: 16.0,
                    ..default()
                },
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.flash_lights.push(e);
    }

    for _ in 0..FISSURE_POOL_CAPACITY {
        let mat = materials.add(StandardMaterial {
            base_color: Color::srgb(0.16, 0.04, 0.01),
            emissive: LinearRgba::new(18.0, 5.5, 0.8, 1.0),
            unlit: true,
            ..default()
        });
        let e = commands
            .spawn((
                Name::new("PooledGroundFissure"),
                NotShadowCaster,
                GroundFissureStrip {
                    active: false,
                    delay_s: 0.0,
                    age: 0.0,
                    lifetime: 1.6,
                    target_scale: Vec3::ONE,
                    material: mat.clone(),
                },
                Mesh3d(assets.fissure_mesh.clone()),
                MeshMaterial3d(mat),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.fissures.push(e);
    }

    for _ in 0..ROCK_SLAB_POOL_CAPACITY {
        let e = commands
            .spawn((
                Name::new("PooledRockSlab"),
                NotShadowCaster,
                EruptingRockSlab::default(),
                Mesh3d(assets.rock_slab_mesh.clone()),
                MeshMaterial3d(assets.basalt_rock_mat.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.rock_slabs.push(e);
    }

    for _ in 0..ARMOR_SHARD_POOL_CAPACITY {
        let e = commands
            .spawn((
                Name::new("PooledArmorShard"),
                NotShadowCaster,
                ArmorPieceDebris::default(),
                Mesh3d(assets.armor_shard_mesh.clone()),
                MeshMaterial3d(assets.dark_iron_armor_mat.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.armor_shards.push(e);
    }

    for _ in 0..IMPACT_PUFF_POOL_CAPACITY {
        let e = commands
            .spawn((
                Name::new("PooledImpactPuff"),
                NotShadowCaster,
                ImpactPuff::default(),
                Mesh3d(assets.impact_puff_mesh.clone()),
                MeshMaterial3d(assets.stone_dust_mat.clone()),
                Transform::IDENTITY,
                Visibility::Hidden,
            ))
            .id();
        pool.impact_puffs.push(e);
    }

    let slot_count = pool.sparks.len()
        + pool.slash_ribbons.len()
        + pool.rings.len()
        + pool.flash_lights.len()
        + pool.fissures.len()
        + pool.rock_slabs.len()
        + pool.armor_shards.len()
        + pool.impact_puffs.len();
    commands.insert_resource(pool);
    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        slot_count,
        "Spawned pooled combat VFX entity ring"
    );
}

/// Parameters for activating a pooled ballistic spark or healing mote.
pub(crate) struct SparkSpawnSpec {
    pub origin: Vec3,
    pub look_dir: Option<Vec3>,
    pub velocity: Vec3,
    pub gravity: f32,
    pub drag: f32,
    pub lifetime: f32,
    pub initial_scale: Vec3,
    pub material: Handle<StandardMaterial>,
}

/// Activates a pooled spark slot without allocating a new entity.
pub(crate) fn emit_pooled_spark<F: QueryFilter>(
    pool: &mut VfxPool,
    sparks_q: &mut Query<
        (
            &mut SparkParticle,
            &mut Transform,
            &mut Visibility,
            &mut MeshMaterial3d<StandardMaterial>,
        ),
        F,
    >,
    spec: SparkSpawnSpec,
) {
    let Some(entity) = pool
        .sparks
        .acquire(|e| sparks_q.get(e).is_ok_and(|(p, ..)| !p.active))
    else {
        return;
    };
    if let Ok((mut p, mut tf, mut vis, mut mat)) = sparks_q.get_mut(entity) {
        p.active = true;
        p.velocity = spec.velocity;
        p.gravity = spec.gravity;
        p.drag = spec.drag;
        p.age = 0.0;
        p.lifetime = spec.lifetime;
        p.initial_scale = spec.initial_scale;
        let mut next_tf = Transform::from_translation(spec.origin).with_scale(spec.initial_scale);
        if let Some(dir) = spec.look_dir
            && dir.length_squared() > 1e-4
        {
            next_tf.look_to(dir, Vec3::Y);
        }
        *tf = next_tf;
        if mat.0 != spec.material {
            mat.0 = spec.material;
        }
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }
}

/// Parameters for activating a pooled custom-shader slash ribbon arc.
pub(crate) struct SlashSpawnSpec {
    pub origin: Vec3,
    pub rotation: Quat,
    pub lifetime: f32,
    pub start_scale: Vec3,
    pub end_scale: Vec3,
    pub spin_rate_y: f32,
    pub uniform: SlashRibbonUniform,
}

/// Activates a pooled slash ribbon entity and updates its pre-allocated `SlashRibbonMaterial`.
pub(crate) fn emit_pooled_slash<F: QueryFilter>(
    pool: &mut VfxPool,
    slash_mats: &mut Assets<SlashRibbonMaterial>,
    expanding_q: &mut Query<(&mut ExpandingVfx, &mut Transform, &mut Visibility), F>,
    spec: SlashSpawnSpec,
) {
    let Some(entity) = pool
        .slash_ribbons
        .acquire(|e| expanding_q.get(e).is_ok_and(|(v, ..)| !v.active))
    else {
        return;
    };
    if let Ok((mut v, mut tf, mut vis)) = expanding_q.get_mut(entity) {
        v.active = true;
        v.age = 0.0;
        v.lifetime = spec.lifetime;
        v.start_scale = spec.start_scale;
        v.end_scale = spec.end_scale;
        v.spin_rate_y = spec.spin_rate_y;
        if let Some(ref mat_h) = v.slash_material
            && let Some(mut mat) = slash_mats.get_mut(mat_h)
        {
            mat.uniform = spec.uniform;
        }
        *tf = Transform::from_translation(spec.origin)
            .with_rotation(spec.rotation)
            .with_scale(spec.start_scale);
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }
}

/// Parameters for activating a pooled shockwave / parry ring.
pub(crate) struct RingSpawnSpec {
    pub origin: Vec3,
    pub rotation: Quat,
    pub lifetime: f32,
    pub start_scale: Vec3,
    pub end_scale: Vec3,
    pub spin_rate_y: f32,
    pub material: Handle<StandardMaterial>,
}

/// Activates a pooled shockwave ring entity.
pub(crate) fn emit_pooled_ring<F: QueryFilter>(
    pool: &mut VfxPool,
    rings_q: &mut Query<
        (
            &mut ExpandingVfx,
            &mut Transform,
            &mut Visibility,
            &mut MeshMaterial3d<StandardMaterial>,
        ),
        F,
    >,
    spec: RingSpawnSpec,
) {
    let Some(entity) = pool
        .rings
        .acquire(|e| rings_q.get(e).is_ok_and(|(v, ..)| !v.active))
    else {
        return;
    };
    if let Ok((mut v, mut tf, mut vis, mut mat)) = rings_q.get_mut(entity) {
        v.active = true;
        v.age = 0.0;
        v.lifetime = spec.lifetime;
        v.start_scale = spec.start_scale;
        v.end_scale = spec.end_scale;
        v.spin_rate_y = spec.spin_rate_y;
        *tf = Transform::from_translation(spec.origin)
            .with_rotation(spec.rotation)
            .with_scale(spec.start_scale);
        if mat.0 != spec.material {
            mat.0 = spec.material;
        }
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }
}

/// Parameters for activating a pooled transient combat flash light.
pub(crate) struct FlashLightSpawnSpec {
    pub origin: Vec3,
    pub color: Color,
    pub peak_intensity: f32,
    pub range: f32,
    pub lifetime: f32,
}

/// Activates a pooled transient `PointLight` flash.
pub(crate) fn emit_pooled_flash_light<F: QueryFilter>(
    pool: &mut VfxPool,
    lights_q: &mut Query<
        (
            &mut FlashLight,
            &mut PointLight,
            &mut Transform,
            &mut Visibility,
        ),
        F,
    >,
    spec: FlashLightSpawnSpec,
) {
    let Some(entity) = pool
        .flash_lights
        .acquire(|e| lights_q.get(e).is_ok_and(|(f, ..)| !f.active))
    else {
        return;
    };
    if let Ok((mut f, mut light, mut tf, mut vis)) = lights_q.get_mut(entity) {
        f.active = true;
        f.age = 0.0;
        f.lifetime = spec.lifetime;
        f.peak_intensity = spec.peak_intensity;
        light.color = spec.color;
        light.intensity = spec.peak_intensity;
        light.range = spec.range;
        tf.translation = spec.origin;
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }
}

/// Height of the floor under the player. Fights always happen near the player, so pooled debris and
/// decals use it as their resting height instead of probing the ground per particle.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub(crate) struct VfxFloor(pub f32);

/// Tracks the floor under the player for [`VfxFloor`].
pub(crate) fn sync_vfx_floor(
    mut floor: ResMut<VfxFloor>,
    player_q: Query<&GroundState, With<Player>>,
) {
    if let Ok(ground) = player_q.single()
        && floor.0 != ground.floor_y
    {
        floor.0 = ground.floor_y;
    }
}

/// Integrates active ballistic sparks with floor bounce, velocity-stretched orientation,
/// drag, scale decay, and zero-allocation pool recycling on expiry.
pub(crate) fn update_spark_particles(
    time: Res<Time>,
    floor: Res<VfxFloor>,
    mut q: Query<(&mut Transform, &mut SparkParticle, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    for (mut tf, mut p, mut vis) in &mut q {
        if !p.active {
            continue;
        }
        p.age += dt;
        if p.age >= p.lifetime {
            p.active = false;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }
        p.velocity.y -= p.gravity * dt;
        let damp = (1.0 - p.drag * dt).max(0.1);
        p.velocity *= damp;
        tf.translation += p.velocity * dt;
        let rest_y = floor.0 + 0.03;
        if tf.translation.y < rest_y {
            tf.translation.y = rest_y;
            p.velocity.y = -p.velocity.y * 0.35;
        }
        let speed = p.velocity.length();
        if speed > 0.25 {
            let dir = p.velocity / speed;
            let up = if dir.y.abs() > 0.94 { Vec3::X } else { Vec3::Y };
            tf.look_to(dir, up);
        }
        let life_frac = (1.0 - (p.age / p.lifetime)).max(0.05);
        let stretch_z = (speed * 0.18).clamp(0.55, 2.6);
        tf.scale = Vec3::new(
            p.initial_scale.x * life_frac,
            p.initial_scale.y * life_frac,
            p.initial_scale.z * life_frac * stretch_z,
        );
    }
}

/// Animates active expanding rings and pooled custom-shader slash arcs, recycling on expiry.
pub(crate) fn update_expanding_vfx(
    time: Res<Time>,
    mut slash_mats: ResMut<Assets<SlashRibbonMaterial>>,
    mut q: Query<(&mut Transform, &mut ExpandingVfx, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    for (mut tf, mut v, mut vis) in &mut q {
        if !v.active {
            continue;
        }
        v.age += dt;
        if v.age >= v.lifetime {
            v.active = false;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }
        let t = (v.age / v.lifetime).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t) * (1.0 - t);
        tf.scale = v.start_scale.lerp(v.end_scale, eased);
        if v.spin_rate_y.abs() > 0.01 {
            tf.rotate_local_y(v.spin_rate_y * dt);
        }
        if let Some(ref handle) = v.slash_material {
            let erosion = t * t;
            let needs_update = slash_mats
                .get(handle)
                .is_some_and(|m| (m.uniform.trail_color.w - erosion).abs() > 1e-4);
            if needs_update && let Some(mut mat) = slash_mats.get_mut(handle) {
                mat.uniform.trail_color.w = erosion;
            }
        }
    }
}

/// Decays active pooled combat flash lights quadratically and hides them cleanly on expiry.
pub(crate) fn update_flash_lights(
    time: Res<Time>,
    mut q: Query<(&mut PointLight, &mut FlashLight, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    for (mut light, mut f, mut vis) in &mut q {
        if !f.active {
            continue;
        }
        f.age += dt;
        if f.age >= f.lifetime {
            f.active = false;
            light.intensity = 0.0;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }
        let rem = 1.0 - (f.age / f.lifetime);
        light.intensity = f.peak_intensity * rem * rem;
    }
}

/// Parameters for activating a pooled molten ground fissure strip.
pub(crate) struct FissureSpawnSpec {
    pub origin: Vec3,
    pub rotation: Quat,
    pub delay_s: f32,
    pub lifetime: f32,
    pub target_scale: Vec3,
}

/// Activates a pooled glowing ground fissure strip without allocating an entity.
pub(crate) fn emit_pooled_fissure<F: QueryFilter>(
    pool: &mut VfxPool,
    fissures_q: &mut Query<(&mut GroundFissureStrip, &mut Transform, &mut Visibility), F>,
    spec: FissureSpawnSpec,
) {
    let Some(entity) = pool
        .fissures
        .acquire(|e| fissures_q.get(e).is_ok_and(|(f, ..)| !f.active))
    else {
        return;
    };
    if let Ok((mut f, mut tf, mut vis)) = fissures_q.get_mut(entity) {
        f.active = true;
        f.delay_s = spec.delay_s.max(0.0);
        f.age = 0.0;
        f.lifetime = spec.lifetime.max(0.25);
        f.target_scale = spec.target_scale;
        *tf = Transform::from_translation(spec.origin)
            .with_rotation(spec.rotation)
            .with_scale(Vec3::new(spec.target_scale.x, spec.target_scale.y, 0.05));
        *vis = if f.delay_s > 0.0 {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }
}

/// Parameters for activating a pooled erupting basalt rock slab.
pub(crate) struct RockSlabSpawnSpec {
    pub base_pos: Vec3,
    pub base_rot: Quat,
    pub peak_rot: Quat,
    pub peak_rise_y: f32,
    pub delay_s: f32,
    pub lifetime: f32,
    pub scale: Vec3,
}

/// Activates a pooled jagged basalt rock wedge erupting from the flagstones.
pub(crate) fn emit_pooled_rock_slab<F: QueryFilter>(
    pool: &mut VfxPool,
    slabs_q: &mut Query<(&mut EruptingRockSlab, &mut Transform, &mut Visibility), F>,
    spec: RockSlabSpawnSpec,
) {
    let Some(entity) = pool
        .rock_slabs
        .acquire(|e| slabs_q.get(e).is_ok_and(|(s, ..)| !s.active))
    else {
        return;
    };
    if let Ok((mut s, mut tf, mut vis)) = slabs_q.get_mut(entity) {
        s.active = true;
        s.delay_s = spec.delay_s.max(0.0);
        s.age = 0.0;
        s.lifetime = spec.lifetime.max(0.4);
        s.base_pos = spec.base_pos;
        s.peak_rise_y = spec.peak_rise_y;
        s.base_rot = spec.base_rot;
        s.peak_rot = spec.peak_rot;
        s.scale = spec.scale;
        *tf = Transform::from_translation(spec.base_pos - Vec3::Y * 0.45)
            .with_rotation(spec.base_rot)
            .with_scale(spec.scale * 0.2);
        *vis = if s.delay_s > 0.0 {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
    }
}

/// Parameters for launching a pooled spinning iron armor plate shard during Beat 2.
pub(crate) struct ArmorShardSpawnSpec {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub angular_vel: Vec3,
    pub lifetime: f32,
    pub scale: Vec3,
}

/// Launches a pooled iron armor plate piece tumbling across the sanctuary flagstones.
pub(crate) fn emit_pooled_armor_shard<F: QueryFilter>(
    pool: &mut VfxPool,
    shards_q: &mut Query<(&mut ArmorPieceDebris, &mut Transform, &mut Visibility), F>,
    spec: ArmorShardSpawnSpec,
) {
    let Some(entity) = pool
        .armor_shards
        .acquire(|e| shards_q.get(e).is_ok_and(|(a, ..)| !a.active))
    else {
        return;
    };
    if let Ok((mut a, mut tf, mut vis)) = shards_q.get_mut(entity) {
        a.active = true;
        a.velocity = spec.velocity;
        a.angular_vel = spec.angular_vel;
        a.age = 0.0;
        a.lifetime = spec.lifetime.max(0.5);
        a.scale = spec.scale;
        *tf = Transform::from_translation(spec.origin).with_scale(spec.scale);
        *vis = Visibility::Inherited;
    }
}

/// Animates pooled molten ground fissure strips: rapid outward crack snap -> incandescent flare ->
/// molten ember cool-down -> clean fade & hide.
pub(crate) fn update_ground_fissures(
    time: Res<Time>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut q: Query<(&mut Transform, &mut GroundFissureStrip, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    for (mut tf, mut f, mut vis) in &mut q {
        if !f.active {
            continue;
        }
        if f.delay_s > 0.0 {
            f.delay_s = (f.delay_s - dt).max(0.0);
            if f.delay_s > 0.0 {
                continue;
            }
            *vis = Visibility::Inherited;
        }
        f.age += dt;
        if f.age >= f.lifetime {
            f.active = false;
            *vis = Visibility::Hidden;
            continue;
        }
        let u = (f.age / f.lifetime).clamp(0.0, 1.0);
        let crack_grow = (u / 0.14).clamp(0.0, 1.0);
        let crack_ease = 1.0 - (1.0 - crack_grow) * (1.0 - crack_grow);
        let shrink_tail = if u > 0.72 {
            (1.0 - (u - 0.72) / 0.28).clamp(0.0, 1.0)
        } else {
            1.0
        };
        tf.scale = Vec3::new(
            f.target_scale.x * (0.35 + 0.65 * crack_ease) * shrink_tail.max(0.05),
            f.target_scale.y,
            f.target_scale.z * crack_ease,
        );

        let heat = if u < 0.18 {
            1.0
        } else {
            (1.0 - (u - 0.18) / 0.82).powf(1.65)
        };
        let target_emissive = LinearRgba::new(
            32.0 * heat + 0.6 * shrink_tail,
            13.5 * heat * heat,
            2.8 * heat * heat * heat,
            1.0,
        );
        if let Some(mut mat) = materials.get_mut(&f.material) {
            mat.emissive = target_emissive;
        }
    }
}

/// Animates pooled erupting dark-basalt rock wedges: violent heave & tilt upward out of the floor,
/// brief hold amid flames, and smooth sink/crumble back below the flagstones.
pub(crate) fn update_erupting_rock_slabs(
    time: Res<Time>,
    mut q: Query<(&mut Transform, &mut EruptingRockSlab, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    for (mut tf, mut s, mut vis) in &mut q {
        if !s.active {
            continue;
        }
        if s.delay_s > 0.0 {
            s.delay_s = (s.delay_s - dt).max(0.0);
            if s.delay_s > 0.0 {
                continue;
            }
            *vis = Visibility::Inherited;
        }
        s.age += dt;
        if s.age >= s.lifetime {
            s.active = false;
            *vis = Visibility::Hidden;
            continue;
        }
        let u = (s.age / s.lifetime).clamp(0.0, 1.0);
        let (rise_frac, scale_frac) = if u < 0.16 {
            let p = u / 0.16;
            let ease = 1.0 - (1.0 - p).powi(3);
            (ease, 0.35 + 0.65 * ease)
        } else if u < 0.68 {
            (1.0, 1.0)
        } else {
            let p = (u - 0.68) / 0.32;
            let sink = 1.0 - p * p;
            (sink, sink.max(0.05))
        };
        tf.translation = Vec3::new(
            s.base_pos.x,
            s.base_pos.y - 0.42 + (s.peak_rise_y + 0.42) * rise_frac,
            s.base_pos.z,
        );
        tf.rotation = s.base_rot.slerp(s.peak_rot, rise_frac);
        tf.scale = s.scale * scale_frac;
    }
}

/// Integrates pooled spinning iron armor plate debris with gravity, stone bounce, and tumble friction.
pub(crate) fn update_armor_shard_debris(
    time: Res<Time>,
    floor: Res<VfxFloor>,
    mut q: Query<(&mut Transform, &mut ArmorPieceDebris, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    for (mut tf, mut a, mut vis) in &mut q {
        if !a.active {
            continue;
        }
        a.age += dt;
        if a.age >= a.lifetime {
            a.active = false;
            *vis = Visibility::Hidden;
            continue;
        }
        a.velocity.y -= 18.5 * dt;
        tf.translation += a.velocity * dt;
        let rest_y = floor.0 + 0.06;
        if tf.translation.y < rest_y {
            tf.translation.y = rest_y;
            if a.velocity.y < -0.6 {
                a.velocity.y = -a.velocity.y * 0.38;
                a.velocity.x *= 0.68;
                a.velocity.z *= 0.68;
                a.angular_vel *= 0.65;
            } else {
                a.velocity.y = 0.0;
                a.velocity.x *= (1.0 - 4.5 * dt).max(0.0);
                a.velocity.z *= (1.0 - 4.5 * dt).max(0.0);
                a.angular_vel *= (1.0 - 5.5 * dt).max(0.0);
            }
        }
        let spin_step = Quat::from_euler(
            EulerRot::XYZ,
            a.angular_vel.x * dt,
            a.angular_vel.y * dt,
            a.angular_vel.z * dt,
        );
        tf.rotation = (spin_step * tf.rotation).normalize();
        let u = (a.age / a.lifetime).clamp(0.0, 1.0);
        let tail = if u > 0.78 {
            (1.0 - (u - 0.78) / 0.22).clamp(0.0, 1.0)
        } else {
            1.0
        };
        tf.scale = a.scale * tail.max(0.02);
    }
}

/// Parameters for activating a pooled soft blood-mist or stone-dust impact puff.
pub(crate) struct ImpactPuffSpawnSpec {
    pub origin: Vec3,
    pub velocity: Vec3,
    pub lifetime: f32,
    pub start_scale: Vec3,
    pub end_scale: Vec3,
    pub spin_rate: f32,
    pub material: Handle<SoftParticleMaterial>,
}

/// Activates a pooled impact puff (blood mist burst or stone-dust plume) with zero heap allocation.
pub(crate) fn emit_pooled_impact_puff<F: QueryFilter>(
    pool: &mut VfxPool,
    puffs_q: &mut Query<
        (
            &mut ImpactPuff,
            &mut Transform,
            &mut Visibility,
            &mut MeshMaterial3d<SoftParticleMaterial>,
        ),
        F,
    >,
    spec: ImpactPuffSpawnSpec,
) {
    let Some(entity) = pool
        .impact_puffs
        .acquire(|e| puffs_q.get(e).is_ok_and(|(p, ..)| !p.active))
    else {
        return;
    };
    if let Ok((mut p, mut tf, mut vis, mut mat)) = puffs_q.get_mut(entity) {
        p.active = true;
        p.velocity = spec.velocity;
        p.age = 0.0;
        p.lifetime = spec.lifetime.max(0.15);
        p.start_scale = spec.start_scale;
        p.end_scale = spec.end_scale;
        p.spin_rate = spec.spin_rate;
        *tf = Transform::from_translation(spec.origin).with_scale(spec.start_scale);
        if mat.0 != spec.material {
            mat.0 = spec.material;
        }
        if *vis != Visibility::Inherited {
            *vis = Visibility::Inherited;
        }
    }
}

type CamRotNoPuff<'w, 's> =
    Query<'w, 's, &'static Transform, (With<CameraRig>, Without<ImpactPuff>)>;

/// Integrates active pooled blood-mist and stone-dust impact puffs, keeping them camera-facing.
pub(crate) fn update_impact_puffs(
    time: Res<Time>,
    floor: Res<VfxFloor>,
    cam_q: CamRotNoPuff,
    mut q: Query<(&mut Transform, &mut ImpactPuff, &mut Visibility)>,
) {
    let dt = time.delta_secs().min(0.05);
    if dt == 0.0 {
        return;
    }
    let cam_rot = cam_q.single().map(|c| c.rotation).unwrap_or(Quat::IDENTITY);
    for (mut tf, mut p, mut vis) in &mut q {
        if !p.active {
            continue;
        }
        p.age += dt;
        if p.age >= p.lifetime {
            p.active = false;
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
            continue;
        }
        let u = (p.age / p.lifetime).clamp(0.0, 1.0);
        let drag = (1.0 - 2.6 * dt).max(0.2);
        p.velocity *= drag;
        tf.translation += p.velocity * dt;
        tf.translation.y = tf.translation.y.max(floor.0 + 0.12);
        let eased = 1.0 - (1.0 - u) * (1.0 - u);
        let shrink_tail = if u > 0.65 {
            1.0 - ((u - 0.65) / 0.35) * 0.45
        } else {
            1.0
        };
        tf.scale = p.start_scale.lerp(p.end_scale, eased) * shrink_tail;
        tf.rotation = cam_rot * Quat::from_rotation_z(p.age * p.spin_rate);
    }
}
