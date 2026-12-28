mod ambient;
pub mod decals;
pub mod pool;

use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::info;

use crate::vfx::ambient::spawn_ambient_weather_batches;
pub use crate::vfx::ambient::{
    AMBIENT_ASH_COUNT, AmbientBatchKind, AmbientWeatherBatch, BRAZIER_EMBERS_PER_FIRE,
    DRIZZLE_STREAK_COUNT, GROUND_MIST_CARD_COUNT, build_batched_ambient_ash_mesh,
    build_batched_brazier_embers_mesh, build_batched_drizzle_mesh, build_batched_ground_mist_mesh,
};
pub use crate::vfx::decals::{
    BATTLE_DECAL_POOL_CAPACITY, BattleDecal, BattleDecalBudget, BattleDecalKind,
    BattleDecalMaterial, BattleDecalPool, BattleDecalUniform,
};
use crate::vfx::decals::{
    DecalSpawnSpec, emit_pooled_decal, spawn_battle_decal_pool, update_battle_decals,
};
pub use crate::vfx::pool::{
    ARMOR_SHARD_POOL_CAPACITY, ArmorPieceDebris, EntityRingPool, EruptingRockSlab, ExpandingVfx,
    FISSURE_POOL_CAPACITY, FLASH_LIGHT_POOL_CAPACITY, FlashLight, GroundFissureStrip,
    IMPACT_PUFF_POOL_CAPACITY, ImpactPuff, RING_POOL_CAPACITY, ROCK_SLAB_POOL_CAPACITY,
    SLASH_POOL_CAPACITY, SPARK_POOL_CAPACITY, SparkParticle, VfxPool,
};
use crate::vfx::pool::{
    ArmorShardSpawnSpec, FissureSpawnSpec, FlashLightSpawnSpec, ImpactPuffSpawnSpec, RingSpawnSpec,
    RockSlabSpawnSpec, SlashSpawnSpec, SparkSpawnSpec, VfxFloor, emit_pooled_armor_shard,
    emit_pooled_fissure, emit_pooled_flash_light, emit_pooled_impact_puff, emit_pooled_ring,
    emit_pooled_rock_slab, emit_pooled_slash, emit_pooled_spark, spawn_vfx_pools, sync_vfx_floor,
    update_armor_shard_debris, update_erupting_rock_slabs, update_expanding_vfx,
    update_flash_lights, update_ground_fissures, update_impact_puffs, update_spark_particles,
};

use crate::animation::BossSwordEmberLight;
use crate::animation::meshes::build_slash_crescent_mesh;
use crate::arena::{
    AmbientParticleMaterial, ArenaMaterials, SlashRibbonMaterial, SlashRibbonUniform,
    SoftParticleMaterial, SoftParticleUniform, build_soft_card_mesh, build_tapered_spark_mesh,
    make_tileable_noise_atlas_image,
};
use crate::boss::{BossPhaseTransitionMessage, BossVaelor};
use crate::combat::combatant::CombatantKind;
use crate::combat::damage::{
    DamageAppliedMessage, HealAppliedMessage, ParrySuccessMessage, RiposteImpactMessage,
    RipostePulloutMessage,
};
use crate::combat::state::{
    ActionState, AttackId, BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneSwordMessage,
    CutsceneSwordEvent, MoveTable, PHASE3_SWORD_EXTRACT_S,
};
use crate::combat::{FlameIgnitionMessage, ParryStartedMessage, SwingReleaseMessage};

/// Shared pre-allocated VFX meshes and custom shader materials for high-FPS combat juice.
#[derive(Resource)]
pub(crate) struct VfxAssets {
    pub noise_tex: Handle<Image>,
    pub spark_mesh: Handle<Mesh>,
    pub ring_mesh: Handle<Mesh>,
    pub slash_mesh: Handle<Mesh>,
    pub impact_puff_mesh: Handle<Mesh>,
    pub fissure_mesh: Handle<Mesh>,
    pub rock_slab_mesh: Handle<Mesh>,
    pub armor_shard_mesh: Handle<Mesh>,
    pub spark_steel_mat: Handle<StandardMaterial>,
    pub spark_gold_mat: Handle<StandardMaterial>,
    pub spark_ember_mat: Handle<StandardMaterial>,
    pub basalt_rock_mat: Handle<StandardMaterial>,
    pub dark_iron_armor_mat: Handle<StandardMaterial>,
    pub riposte_crimson_mat: Handle<StandardMaterial>,
    pub riposte_ichor_dark_mat: Handle<StandardMaterial>,
    pub heal_mote_mat: Handle<StandardMaterial>,
    pub stone_dust_mat: Handle<SoftParticleMaterial>,
    pub blood_mist_mat: Handle<SoftParticleMaterial>,
}

/// Tracks per-attack one-shot VFX flags and wind-up scrape spark cadence for Vaelor's moves.
#[derive(Resource, Default)]
struct BossMoveVfxTracker {
    active_move: Option<AttackId>,
    impact_spawned: bool,
    second_spin_spawned: bool,
    uproot_cracks_spawned: bool,
    scrape_accum_s: f32,
    sword_flame_accum_s: f32,
}

type PooledSparkQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut SparkParticle,
        &'static mut Transform,
        &'static mut Visibility,
        &'static mut MeshMaterial3d<StandardMaterial>,
    ),
>;

type PooledSlashQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ExpandingVfx,
        &'static mut Transform,
        &'static mut Visibility,
    ),
    (
        Without<SparkParticle>,
        Without<MeshMaterial3d<StandardMaterial>>,
    ),
>;

type PooledRingQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ExpandingVfx,
        &'static mut Transform,
        &'static mut Visibility,
        &'static mut MeshMaterial3d<StandardMaterial>,
    ),
    Without<SparkParticle>,
>;

type PooledFlashQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut FlashLight,
        &'static mut PointLight,
        &'static mut Transform,
        &'static mut Visibility,
    ),
    (Without<SparkParticle>, Without<ExpandingVfx>),
>;

type PooledFissureQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut GroundFissureStrip,
        &'static mut Transform,
        &'static mut Visibility,
    ),
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
        Without<EruptingRockSlab>,
        Without<ArmorPieceDebris>,
    ),
>;

type PooledRockSlabQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut EruptingRockSlab,
        &'static mut Transform,
        &'static mut Visibility,
    ),
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
        Without<GroundFissureStrip>,
        Without<ArmorPieceDebris>,
    ),
>;

type PooledArmorShardQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ArmorPieceDebris,
        &'static mut Transform,
        &'static mut Visibility,
    ),
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
        Without<GroundFissureStrip>,
        Without<EruptingRockSlab>,
    ),
>;

type PooledImpactPuffQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut ImpactPuff,
        &'static mut Transform,
        &'static mut Visibility,
        &'static mut MeshMaterial3d<SoftParticleMaterial>,
    ),
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
        Without<GroundFissureStrip>,
        Without<EruptingRockSlab>,
        Without<ArmorPieceDebris>,
        Without<BattleDecal>,
    ),
>;

type PooledDecalQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut BattleDecal,
        &'static mut Transform,
        &'static mut Visibility,
    ),
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
        Without<GroundFissureStrip>,
        Without<EruptingRockSlab>,
        Without<ArmorPieceDebris>,
        Without<ImpactPuff>,
    ),
>;

/// Bundled pool accessors for combat VFX emitters that spawn sparks, rings, and flash lights.
#[derive(SystemParam)]
struct CombatBurstPoolParams<'w, 's> {
    assets: Res<'w, VfxAssets>,
    pool: ResMut<'w, VfxPool>,
    sparks: PooledSparkQuery<'w, 's>,
    rings: PooledRingQuery<'w, 's>,
    lights: PooledFlashQuery<'w, 's>,
}

/// Bundled pooled decal + impact-puff writers for tactile blood mist, dust plumes, and floor scars.
#[derive(SystemParam)]
struct DecalAndPuffParams<'w, 's> {
    floor: Res<'w, VfxFloor>,
    budget: Res<'w, BattleDecalBudget>,
    decal_pool: ResMut<'w, BattleDecalPool>,
    decal_mats: ResMut<'w, Assets<BattleDecalMaterial>>,
    decals: PooledDecalQuery<'w, 's>,
    puffs: PooledImpactPuffQuery<'w, 's>,
}

/// Procedural PBR VFX plugin: pooled blade slash arcs, directional hit sparks, golden parry bursts,
/// Riposte flashes, Phase 2 ember eruptions, ground shockwave rings, wind-up blade-drag sparks,
/// healing motes, and ambient falling ash.
pub struct VfxPlugin;

impl Plugin for VfxPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            MaterialPlugin::<SlashRibbonMaterial>::default(),
            MaterialPlugin::<SoftParticleMaterial>::default(),
            MaterialPlugin::<AmbientParticleMaterial>::default(),
            MaterialPlugin::<BattleDecalMaterial>::default(),
        ))
        .init_resource::<BossMoveVfxTracker>()
        .init_resource::<BattleDecalBudget>()
        .init_resource::<VfxFloor>()
        .add_systems(
            Startup,
            (
                setup_vfx_assets,
                (
                    spawn_ambient_weather_batches,
                    spawn_vfx_pools,
                    spawn_battle_decal_pool,
                ),
            )
                .chain(),
        )
        .add_systems(PreUpdate, sync_vfx_floor)
        .add_systems(
            Update,
            (
                (
                    spawn_slash_arc_vfx,
                    spawn_parry_sweep_vfx,
                    spawn_damage_sparks_vfx,
                    spawn_parry_burst_vfx,
                    spawn_riposte_vfx,
                    spawn_heal_motes_vfx,
                    spawn_phase2_eruption_vfx,
                    spawn_cutscene_beat_vfx_system,
                    spawn_flame_ignition_vfx,
                    spawn_boss_move_vfx_system,
                    emit_phase3_flaming_sword_vfx_system,
                ),
                (
                    update_spark_particles,
                    update_expanding_vfx,
                    update_flash_lights,
                    update_ground_fissures,
                    update_erupting_rock_slabs,
                    update_armor_shard_debris,
                    update_impact_puffs,
                    update_battle_decals,
                ),
            ),
        );
    }
}

/// Pre-allocates shared tapered meshes and custom WESL shader materials for combat VFX.
fn setup_vfx_assets(
    mut commands: Commands,
    arena_mats: Option<Res<ArenaMaterials>>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut soft_mats: ResMut<Assets<SoftParticleMaterial>>,
) {
    let started = Instant::now();
    let noise_tex = arena_mats
        .as_deref()
        .map(|m| m.noise_atlas.clone())
        .unwrap_or_else(|| images.add(make_tileable_noise_atlas_image()));
    let spark_mesh = meshes.add(build_tapered_spark_mesh(0.026, 0.28));
    let ring_mesh = meshes.add(Torus::new(0.09, 1.0));
    let slash_mesh = meshes.add(build_slash_crescent_mesh(0.92, 1.54, 3.6));
    let impact_puff_mesh = meshes.add(build_soft_card_mesh(0.55, 0.55));
    let fissure_mesh = meshes.add(Cuboid::new(0.28, 0.028, 1.25));
    let rock_slab_mesh = meshes.add(Cuboid::new(0.46, 0.82, 0.28));
    let armor_shard_mesh = meshes.add(Cuboid::new(0.42, 0.14, 0.34));

    let spark_steel_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.86, 0.52),
        emissive: LinearRgba::new(14.0, 8.2, 2.2, 1.0),
        unlit: true,
        ..default()
    });
    let spark_gold_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.94, 0.45),
        emissive: LinearRgba::new(22.0, 15.0, 2.8, 1.0),
        unlit: true,
        ..default()
    });
    let spark_ember_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.40, 0.10),
        emissive: LinearRgba::new(18.0, 4.2, 0.55, 1.0),
        unlit: true,
        ..default()
    });
    let basalt_rock_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.10, 0.095, 0.105),
        emissive: LinearRgba::new(0.85, 0.16, 0.02, 1.0),
        metallic: 0.08,
        perceptual_roughness: 0.88,
        ..default()
    });
    let dark_iron_armor_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.15, 0.18),
        metallic: 0.92,
        perceptual_roughness: 0.32,
        ..default()
    });
    let riposte_crimson_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.46, 0.02, 0.025),
        emissive: LinearRgba::new(1.85, 0.04, 0.05, 1.0),
        perceptual_roughness: 0.20,
        metallic: 0.05,
        ..default()
    });
    let riposte_ichor_dark_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.20, 0.01, 0.015),
        emissive: LinearRgba::new(0.48, 0.01, 0.015, 1.0),
        perceptual_roughness: 0.18,
        metallic: 0.08,
        ..default()
    });
    let heal_mote_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.85, 0.35),
        emissive: LinearRgba::new(10.0, 7.6, 1.6, 1.0),
        unlit: true,
        ..default()
    });
    let stone_dust_mat = soft_mats.add(SoftParticleMaterial {
        uniform: SoftParticleUniform::stone_dust(),
        noise_tex: noise_tex.clone(),
        additive: false,
    });
    let blood_mist_mat = soft_mats.add(SoftParticleMaterial {
        uniform: SoftParticleUniform::blood_mist(),
        noise_tex: noise_tex.clone(),
        additive: false,
    });

    commands.insert_resource(VfxAssets {
        noise_tex,
        spark_mesh,
        ring_mesh,
        slash_mesh,
        impact_puff_mesh,
        fissure_mesh,
        rock_slab_mesh,
        armor_shard_mesh,
        spark_steel_mat,
        spark_gold_mat,
        spark_ember_mat,
        basalt_rock_mat,
        dark_iron_armor_mat,
        riposte_crimson_mat,
        riposte_ichor_dark_mat,
        heal_mote_mat,
        stone_dust_mat,
        blood_mist_mat,
    });

    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        "Initialized custom-shader combat VFX & mist asset pool"
    );
}

/// Activates a pooled tilted alpha-eroded slash ribbon VFX on the exact frame a blade releases.
fn spawn_slash_arc_vfx(
    mut pool: ResMut<VfxPool>,
    mut slash_mats: ResMut<Assets<SlashRibbonMaterial>>,
    mut swing_reader: MessageReader<SwingReleaseMessage>,
    transforms: Query<&Transform, Without<ExpandingVfx>>,
    boss_q: Query<&BossVaelor>,
    mut slashes_q: Query<(&mut ExpandingVfx, &mut Transform, &mut Visibility)>,
) {
    let boss_phase = boss_q.single().map(|b| b.phase).unwrap_or(1);

    for ev in swing_reader.read() {
        let Ok(tf) = transforms.get(ev.entity) else {
            continue;
        };
        let is_boss = matches!(ev.kind, CombatantKind::Boss);
        let uniform = if is_boss {
            if ev.move_id.is_flame_special() || boss_phase >= 3 {
                SlashRibbonUniform::boss_flame_special()
            } else if boss_phase >= 2 {
                SlashRibbonUniform::boss_phase2()
            } else {
                SlashRibbonUniform::boss_phase1()
            }
        } else {
            SlashRibbonUniform::player_steel()
        };

        let forward = Vec3::new(tf.forward().x, 0.0, tf.forward().z).normalize_or_zero();
        let (tilt, spin_dir, lifetime, origin, start_scale, end_scale) = match ev.move_id {
            AttackId::CataclysmicFlameFissure => (
                Quat::from_rotation_z(FRAC_PI_2),
                16.0,
                0.48,
                tf.translation + forward * 1.85 + Vec3::Y * 0.28,
                Vec3::new(1.50, 0.54, 1.50),
                Vec3::new(3.55, 0.16, 3.55),
            ),
            AttackId::TectonicInfernoSlam => (
                Quat::from_rotation_z(FRAC_PI_2),
                15.0,
                0.46,
                tf.translation + forward * 1.55 + Vec3::Y * 0.25,
                Vec3::new(1.45, 0.52, 1.45),
                Vec3::new(3.40, 0.16, 3.40),
            ),
            AttackId::DemonicEmberRampage => (
                Quat::from_rotation_z(-0.22),
                -17.0,
                0.42,
                tf.translation + forward * 1.50 + Vec3::Y * 0.18,
                Vec3::new(1.42, 0.52, 1.42),
                Vec3::new(3.35, 0.14, 3.35),
            ),
            AttackId::VolcanicUproot => (
                Quat::from_rotation_z(FRAC_PI_2),
                -16.5,
                0.44,
                tf.translation + forward * 1.15 + Vec3::Y * 0.45,
                Vec3::new(1.35, 0.50, 1.35),
                Vec3::new(3.15, 0.15, 3.15),
            ),
            AttackId::CinderChargeSlash => (
                Quat::from_rotation_z(0.14),
                15.5,
                0.42,
                tf.translation + forward * 1.45 + Vec3::Y * 0.14,
                Vec3::new(1.35, 0.50, 1.35),
                Vec3::new(3.15, 0.14, 3.15),
            ),
            AttackId::InfernoExecutionSlam => (
                Quat::from_rotation_z(FRAC_PI_2),
                14.5,
                0.44,
                tf.translation + forward * 1.55 + Vec3::Y * 0.25,
                Vec3::new(1.35, 0.48, 1.35),
                Vec3::new(3.05, 0.14, 3.05),
            ),
            AttackId::LungingThrust | AttackId::FeintBackhopThrust => (
                Quat::IDENTITY,
                0.0,
                0.30,
                tf.translation + forward * 1.85 + Vec3::Y * 0.12,
                Vec3::new(0.32, 0.30, 1.35),
                Vec3::new(0.55, 0.08, 2.85),
            ),
            AttackId::PommelBash => (
                Quat::from_rotation_x(FRAC_PI_2),
                6.0,
                0.24,
                tf.translation + forward * 1.45 + Vec3::Y * 0.22,
                Vec3::new(0.40, 0.40, 0.30),
                Vec3::new(1.55, 1.55, 0.10),
            ),
            AttackId::WhirlwindTempest => (
                Quat::from_rotation_z(0.10),
                18.0,
                0.46,
                tf.translation + Vec3::Y * 0.10,
                Vec3::new(1.20, 0.45, 1.20),
                Vec3::new(2.75, 0.12, 2.75),
            ),
            AttackId::ExecutionerUppercut => (
                Quat::from_rotation_z(FRAC_PI_2),
                -14.0,
                0.36,
                tf.translation + forward * 1.35 + Vec3::Y * 0.35,
                Vec3::new(1.10, 0.42, 1.10),
                Vec3::new(2.45, 0.12, 2.45),
            ),
            AttackId::EarthshakerSweep => (
                Quat::from_rotation_z(0.08),
                14.0,
                0.38,
                tf.translation + forward * 0.95 - Vec3::Y * 0.65,
                Vec3::new(1.15, 0.42, 1.15),
                Vec3::new(2.65, 0.12, 2.65),
            ),
            AttackId::BackstepSweep => (
                Quat::from_rotation_z(-0.18),
                15.0,
                0.34,
                tf.translation + forward * 0.75 + Vec3::Y * 0.10,
                Vec3::new(1.15, 0.38, 1.15),
                Vec3::new(2.50, 0.10, 2.50),
            ),
            AttackId::SidestepSlash => (
                Quat::from_rotation_z(0.16),
                13.5,
                0.32,
                tf.translation + forward * 1.20 + Vec3::Y * 0.08,
                Vec3::new(1.05, 0.36, 1.05),
                Vec3::new(2.30, 0.10, 2.30),
            ),
            AttackId::Heavy1 | AttackId::OverheadSlam | AttackId::AshJumpSlam => {
                let sm = if is_boss { 1.85 } else { 0.90 };
                (
                    Quat::from_rotation_z(FRAC_PI_2),
                    11.5,
                    if is_boss { 0.36 } else { 0.24 },
                    tf.translation + forward * (0.72 * sm) + Vec3::Y * 0.18,
                    Vec3::new(0.65 * sm, 0.35, 0.65 * sm),
                    Vec3::new(1.38 * sm, 0.08, 1.38 * sm),
                )
            }
            AttackId::Light2 | AttackId::Cleave2 => {
                let sm = if is_boss { 1.80 } else { 0.85 };
                (
                    Quat::from_rotation_z(-0.28),
                    -12.0,
                    if is_boss { 0.34 } else { 0.22 },
                    tf.translation + forward * (0.65 * sm) + Vec3::Y * 0.15,
                    Vec3::new(0.65 * sm, 0.35, 0.65 * sm),
                    Vec3::new(1.38 * sm, 0.08, 1.38 * sm),
                )
            }
            _ => {
                let sm = if is_boss { 1.78 } else { 0.85 };
                (
                    Quat::from_rotation_z(0.24),
                    11.5,
                    if is_boss { 0.34 } else { 0.22 },
                    tf.translation + forward * (0.65 * sm) + Vec3::Y * 0.15,
                    Vec3::new(0.65 * sm, 0.35, 0.65 * sm),
                    Vec3::new(1.36 * sm, 0.08, 1.36 * sm),
                )
            }
        };

        emit_pooled_slash(
            &mut pool,
            &mut slash_mats,
            &mut slashes_q,
            SlashSpawnSpec {
                origin,
                rotation: tf.rotation * tilt,
                lifetime,
                start_scale,
                end_scale,
                spin_rate_y: spin_dir,
                uniform,
            },
        );
    }
}

/// Activates a pooled bright silver-cyan deflect sweep arc across the player's heater shield on Parry.
fn spawn_parry_sweep_vfx(
    mut pool: ResMut<VfxPool>,
    mut slash_mats: ResMut<Assets<SlashRibbonMaterial>>,
    mut parry_reader: MessageReader<ParryStartedMessage>,
    transforms: Query<&Transform, Without<ExpandingVfx>>,
    mut slashes_q: Query<(&mut ExpandingVfx, &mut Transform, &mut Visibility)>,
) {
    for ev in parry_reader.read() {
        let Ok(tf) = transforms.get(ev.entity) else {
            continue;
        };
        let forward = Vec3::new(tf.forward().x, 0.0, tf.forward().z).normalize_or_zero();
        let origin = tf.translation + forward * 0.72 + Vec3::Y * 0.24;
        emit_pooled_slash(
            &mut pool,
            &mut slash_mats,
            &mut slashes_q,
            SlashSpawnSpec {
                origin,
                rotation: tf.rotation * Quat::from_rotation_z(-0.52),
                lifetime: 0.28,
                start_scale: Vec3::new(0.45, 0.25, 0.45),
                end_scale: Vec3::new(1.15, 0.08, 1.15),
                spin_rate_y: -14.0,
                uniform: SlashRibbonUniform::parry_sweep(),
            },
        );
    }
}

/// Emits directional pooled ballistic hit sparks, flesh-slash blood mist bursts, and persistent
/// pooled blood splatter decals on melee hits.
fn spawn_damage_sparks_vfx(
    assets: Res<VfxAssets>,
    mut pool: ResMut<VfxPool>,
    mut fx: DecalAndPuffParams,
    mut dmg_reader: MessageReader<DamageAppliedMessage>,
    mut sparks_q: PooledSparkQuery,
) {
    for ev in dmg_reader.read() {
        let count = if ev.damage >= 240.0 { 20 } else { 13 };
        let mat = if ev.damage >= 300.0 {
            assets.spark_ember_mat.clone()
        } else {
            assets.spark_steel_mat.clone()
        };

        // Persistent pooled dark crimson blood splatter decal on the cobblestones beneath impact
        let yaw = (-ev.attack_dir.x).atan2(-ev.attack_dir.z);
        let splat_r = if ev.damage >= 240.0 { 1.15 } else { 0.78 };
        emit_pooled_decal(
            &mut fx.decal_pool,
            &fx.budget,
            &mut fx.decal_mats,
            &mut fx.decals,
            DecalSpawnSpec {
                xz: Vec2::new(
                    ev.hit_point.x + ev.attack_dir.x * 0.35,
                    ev.hit_point.z + ev.attack_dir.z * 0.35,
                ),
                floor_y: fx.floor.0,
                yaw,
                radius: splat_r,
                lifetime: 18.0,
                kind: BattleDecalKind::BloodSplatter,
            },
        );

        // 2-3 pooled soft flesh-slash crimson mist puffs billowing outward along strike direction
        let puff_count = if ev.damage >= 240.0 { 3 } else { 2 };
        for p in 0..puff_count {
            let fp = p as f32;
            let spread = Vec3::new(
                (fp * 2.1).cos() * 0.45,
                0.25 + fp * 0.15,
                (fp * 2.1).sin() * 0.45,
            );
            emit_pooled_impact_puff(
                &mut pool,
                &mut fx.puffs,
                ImpactPuffSpawnSpec {
                    origin: ev.hit_point + ev.attack_dir * (0.12 + fp * 0.10),
                    velocity: (ev.attack_dir * 1.65 + spread) * (1.2 + fp * 0.35),
                    lifetime: 0.42 + fp * 0.10,
                    start_scale: Vec3::splat(0.45),
                    end_scale: Vec3::splat(1.35 + fp * 0.28),
                    spin_rate: if p % 2 == 0 { 1.8 } else { -1.6 },
                    material: assets.blood_mist_mat.clone(),
                },
            );
        }

        for i in 0..count {
            let fi = i as f32;
            let yaw = (fi / count as f32) * TAU + ev.hit_point.x * 0.7;
            let pitch = 0.25 + ((fi * 1.618) % 1.0) * 0.95;
            let spread = Vec3::new(
                yaw.cos() * pitch.cos(),
                pitch.sin(),
                yaw.sin() * pitch.cos(),
            );
            let dir = (ev.attack_dir * 0.65 + spread * 0.85).normalize_or_zero();
            let speed = 5.0 + ((fi * 3.17) % 1.0) * 6.5;

            emit_pooled_spark(
                &mut pool,
                &mut sparks_q,
                SparkSpawnSpec {
                    origin: ev.hit_point,
                    look_dir: Some(dir),
                    velocity: dir * speed,
                    gravity: 16.0,
                    drag: 2.2,
                    lifetime: 0.26 + ((fi * 0.73) % 0.16),
                    initial_scale: Vec3::new(1.0, 1.0, 1.4),
                    material: mat.clone(),
                },
            );
        }
    }
}

/// Spawns a pooled golden shockwave ring, flash point light, and 22 radial sparks on Parry success.
fn spawn_parry_burst_vfx(
    mut burst: CombatBurstPoolParams,
    mut parry_reader: MessageReader<ParrySuccessMessage>,
) {
    for ev in parry_reader.read() {
        emit_pooled_ring(
            &mut burst.pool,
            &mut burst.rings,
            RingSpawnSpec {
                origin: ev.hit_point,
                rotation: Quat::from_rotation_x(FRAC_PI_2),
                lifetime: 0.34,
                start_scale: Vec3::splat(0.35),
                end_scale: Vec3::splat(2.85),
                spin_rate_y: 8.0,
                material: burst.assets.spark_gold_mat.clone(),
            },
        );
        emit_pooled_flash_light(
            &mut burst.pool,
            &mut burst.lights,
            FlashLightSpawnSpec {
                origin: ev.hit_point + Vec3::Y * 0.25,
                color: Color::srgb(1.0, 0.88, 0.38),
                peak_intensity: 550_000.0,
                range: 14.0,
                lifetime: 0.28,
            },
        );

        for i in 0..22 {
            let fi = i as f32;
            let yaw = (fi / 22.0) * TAU;
            let elev = -0.2 + ((fi * 1.414) % 1.0) * 1.1;
            let dir = Vec3::new(
                yaw.cos() * elev.cos(),
                elev.sin().abs() + 0.15,
                yaw.sin() * elev.cos(),
            )
            .normalize_or_zero();
            let speed = 7.5 + ((fi * 2.71) % 1.0) * 6.0;
            emit_pooled_spark(
                &mut burst.pool,
                &mut burst.sparks,
                SparkSpawnSpec {
                    origin: ev.hit_point,
                    look_dir: Some(dir),
                    velocity: dir * speed,
                    gravity: 13.0,
                    drag: 1.8,
                    lifetime: 0.38 + ((fi * 0.37) % 0.18),
                    initial_scale: Vec3::new(1.2, 1.2, 1.8),
                    material: burst.assets.spark_gold_mat.clone(),
                },
            );
        }
    }
}

/// Bundled pool accessors for [`spawn_riposte_vfx`] (sparks + tight crimson slash arcs; no bomb rings).
#[derive(SystemParam)]
struct RiposteVfxPoolParams<'w, 's> {
    assets: Res<'w, VfxAssets>,
    pool: ResMut<'w, VfxPool>,
    slash_mats: ResMut<'w, Assets<SlashRibbonMaterial>>,
    sparks: PooledSparkQuery<'w, 's>,
    slashes: PooledSlashQuery<'w, 's>,
}

/// Emits directional chest-stab crimson/ichor spray, tight armor-piercing steel sparks, and a
/// compact directional chest slash ribbon at Vaelor's sternum on Riposte plunge & wrench-out
/// (zero expanding bomb rings and zero blinding orange explosion flashes).
fn spawn_riposte_vfx(
    mut p: RiposteVfxPoolParams,
    mut impact_reader: MessageReader<RiposteImpactMessage>,
    mut pullout_reader: MessageReader<RipostePulloutMessage>,
) {
    // Stage 2: Deep Chest Plunge — tight armor-piercing steel sparks + directional crimson spray
    for ev in impact_reader.read() {
        let stab_dir = Vec3::new(ev.stab_dir.x, 0.0, ev.stab_dir.z)
            .try_normalize()
            .unwrap_or(Vec3::NEG_Z);
        let back_spray = -stab_dir;
        let right = Vec3::new(-stab_dir.z, 0.0, stab_dir.x);
        let yaw = (-stab_dir.x).atan2(-stab_dir.z);

        // Tight directional crimson entry slash arc right across Vaelor's sternum
        emit_pooled_slash(
            &mut p.pool,
            &mut p.slash_mats,
            &mut p.slashes,
            SlashSpawnSpec {
                origin: ev.hit_point + back_spray * 0.12,
                rotation: Quat::from_rotation_y(yaw) * Quat::from_rotation_z(0.28),
                lifetime: 0.22,
                start_scale: Vec3::new(0.24, 0.14, 0.42),
                end_scale: Vec3::new(0.58, 0.05, 1.05),
                spin_rate_y: 8.5,
                uniform: SlashRibbonUniform::riposte_crimson(),
            },
        );

        // 10 crisp steel-on-armor penetration sparks ricocheting back from the cuirass entry point
        for i in 0..10 {
            let fi = i as f32;
            let fan = ((fi / 9.0) - 0.5) * 1.65;
            let elev = 0.08 + ((fi * 1.73) % 1.0) * 0.72;
            let dir =
                (back_spray * fan.cos() + right * fan.sin() + Vec3::Y * elev).normalize_or_zero();
            let speed = 5.5 + ((fi * 2.41) % 1.0) * 5.2;
            emit_pooled_spark(
                &mut p.pool,
                &mut p.sparks,
                SparkSpawnSpec {
                    origin: ev.hit_point,
                    look_dir: Some(dir),
                    velocity: dir * speed,
                    gravity: 17.0,
                    drag: 2.2,
                    lifetime: 0.18 + ((fi * 0.29) % 0.11),
                    initial_scale: Vec3::new(0.85, 0.85, 1.55),
                    material: p.assets.spark_steel_mat.clone(),
                },
            );
        }

        // 24 heavy arterial crimson/ichor droplets & streaks bursting along the chest impale axis
        for i in 0..24 {
            let fi = i as f32;
            let is_dark = i % 3 == 0;
            let fan = ((fi * 1.618 % 1.0) - 0.5) * 1.35;
            let elev = -0.10 + ((fi * 2.37) % 1.0) * 0.88;
            // Majority bursts outward from chest front; a tight jet exits through the rear
            let axis = if i % 5 == 0 { stab_dir } else { back_spray };
            let dir = (axis * 1.15 + right * (fan * 0.85) + Vec3::Y * elev).normalize_or_zero();
            let speed = 3.8 + ((fi * 3.17) % 1.0) * 5.6;
            let scale = if is_dark {
                Vec3::new(1.55, 1.55, 1.85)
            } else {
                Vec3::new(1.30, 1.30, 2.30)
            };
            emit_pooled_spark(
                &mut p.pool,
                &mut p.sparks,
                SparkSpawnSpec {
                    origin: ev.hit_point + axis * 0.06,
                    look_dir: Some(dir),
                    velocity: dir * speed,
                    gravity: 21.0,
                    drag: 1.5,
                    lifetime: 0.36 + ((fi * 0.31) % 0.24),
                    initial_scale: scale,
                    material: if is_dark {
                        p.assets.riposte_ichor_dark_mat.clone()
                    } else {
                        p.assets.riposte_crimson_mat.clone()
                    },
                },
            );
        }
    }

    // Stage 3: Violent Wrench-Out — outward directional crimson gush onto the flagstones
    for ev in pullout_reader.read() {
        let pull_dir = Vec3::new(ev.pull_dir.x, 0.0, ev.pull_dir.z)
            .try_normalize()
            .unwrap_or(Vec3::Z);
        let right = Vec3::new(-pull_dir.z, 0.0, pull_dir.x);
        let yaw = (-pull_dir.x).atan2(-pull_dir.z);

        emit_pooled_slash(
            &mut p.pool,
            &mut p.slash_mats,
            &mut p.slashes,
            SlashSpawnSpec {
                origin: ev.hit_point + pull_dir * 0.18,
                rotation: Quat::from_rotation_y(yaw) * Quat::from_rotation_z(-0.34),
                lifetime: 0.24,
                start_scale: Vec3::new(0.28, 0.16, 0.48),
                end_scale: Vec3::new(0.74, 0.06, 1.20),
                spin_rate_y: -11.0,
                uniform: SlashRibbonUniform::riposte_crimson(),
            },
        );

        for i in 0..26 {
            let fi = i as f32;
            let is_dark = i % 3 == 1;
            let fan = ((fi * 1.414 % 1.0) - 0.5) * 1.20;
            let elev = 0.02 + ((fi * 1.91) % 1.0) * 0.92;
            let dir = (pull_dir * 1.25 + right * (fan * 0.78) + Vec3::Y * elev).normalize_or_zero();
            let speed = 4.4 + ((fi * 2.83) % 1.0) * 6.4;
            let scale = if is_dark {
                Vec3::new(1.65, 1.65, 2.05)
            } else {
                Vec3::new(1.35, 1.35, 2.55)
            };
            emit_pooled_spark(
                &mut p.pool,
                &mut p.sparks,
                SparkSpawnSpec {
                    origin: ev.hit_point + pull_dir * 0.08,
                    look_dir: Some(dir),
                    velocity: dir * speed,
                    gravity: 22.5,
                    drag: 1.4,
                    lifetime: 0.40 + ((fi * 0.27) % 0.26),
                    initial_scale: scale,
                    material: if is_dark {
                        p.assets.riposte_ichor_dark_mat.clone()
                    } else {
                        p.assets.riposte_crimson_mat.clone()
                    },
                },
            );
        }
    }
}

/// Spawns a warm radiant sanctuary blessing burst of rising golden-ivory motes, a soft divine
/// point light, and an ascending sanctuary halo ring right on `HealAppliedMessage` (100% pooled).
fn spawn_heal_motes_vfx(
    mut burst: CombatBurstPoolParams,
    mut heal_reader: MessageReader<HealAppliedMessage>,
) {
    for ev in heal_reader.read() {
        emit_pooled_flash_light(
            &mut burst.pool,
            &mut burst.lights,
            FlashLightSpawnSpec {
                origin: ev.position + Vec3::Y * 0.95,
                color: Color::srgb(1.0, 0.88, 0.48),
                peak_intensity: 290_000.0,
                range: 11.5,
                lifetime: 0.55,
            },
        );
        emit_pooled_ring(
            &mut burst.pool,
            &mut burst.rings,
            RingSpawnSpec {
                origin: ev.position + Vec3::Y * 0.22,
                rotation: Quat::IDENTITY,
                lifetime: 0.56,
                start_scale: Vec3::new(0.48, 0.45, 0.48),
                end_scale: Vec3::new(1.95, 0.14, 1.95),
                spin_rate_y: 4.5,
                material: burst.assets.heal_mote_mat.clone(),
            },
        );

        let mote_count = 26;
        for i in 0..mote_count {
            let fi = i as f32;
            let theta = (fi / mote_count as f32) * TAU;
            let radius = 0.36 + (fi % 3.0) * 0.14;
            let offset = Vec3::new(
                theta.cos() * radius,
                -0.42 + (fi % 5.0) * 0.26,
                theta.sin() * radius,
            );
            // Gentle reverent spiral ascent around the bowed Paladin
            let tangent = Vec3::new(-theta.sin(), 0.0, theta.cos());
            let radial = Vec3::new(theta.cos(), 0.0, theta.sin());
            let vel = tangent * 1.15 + radial * 0.32 + Vec3::Y * (2.5 + (fi % 4.0) * 0.52);
            emit_pooled_spark(
                &mut burst.pool,
                &mut burst.sparks,
                SparkSpawnSpec {
                    origin: ev.position + offset,
                    look_dir: None,
                    velocity: vel,
                    gravity: -1.65,
                    drag: 0.75,
                    lifetime: 0.68 + (fi % 4.0) * 0.12,
                    initial_scale: Vec3::new(1.15, 1.15, 1.35),
                    material: burst.assets.heal_mote_mat.clone(),
                },
            );
        }
    }
}

/// Spawns a pooled expanding ember ring, flash light, and upward ember fountain on Phase 2 awakening.
fn spawn_phase2_eruption_vfx(
    mut burst: CombatBurstPoolParams,
    mut phase_reader: MessageReader<BossPhaseTransitionMessage>,
) {
    for ev in phase_reader.read() {
        let base = Vec3::new(ev.position.x, 0.25, ev.position.z);
        emit_pooled_ring(
            &mut burst.pool,
            &mut burst.rings,
            RingSpawnSpec {
                origin: base,
                rotation: Quat::IDENTITY,
                lifetime: 0.95,
                start_scale: Vec3::new(0.8, 1.6, 0.8),
                end_scale: Vec3::new(9.5, 0.25, 9.5),
                spin_rate_y: 3.0,
                material: burst.assets.spark_ember_mat.clone(),
            },
        );
        emit_pooled_flash_light(
            &mut burst.pool,
            &mut burst.lights,
            FlashLightSpawnSpec {
                origin: base + Vec3::Y * 2.2,
                color: Color::srgb(1.0, 0.36, 0.08),
                peak_intensity: 950_000.0,
                range: 26.0,
                lifetime: 1.15,
            },
        );

        for i in 0..32 {
            let fi = i as f32;
            let theta = (fi / 32.0) * TAU;
            let dir = Vec3::new(
                theta.cos() * 0.55,
                1.2 + (fi % 5.0) * 0.35,
                theta.sin() * 0.55,
            )
            .normalize();
            emit_pooled_spark(
                &mut burst.pool,
                &mut burst.sparks,
                SparkSpawnSpec {
                    origin: base + Vec3::Y * 0.8,
                    look_dir: Some(dir),
                    velocity: dir * (7.0 + (fi % 4.0) * 2.5),
                    gravity: 9.5,
                    drag: 1.1,
                    lifetime: 0.95 + (fi % 3.0) * 0.2,
                    initial_scale: Vec3::new(1.5, 1.5, 2.6),
                    material: burst.assets.spark_ember_mat.clone(),
                },
            );
        }
    }
}

type NonVfxTransformQuery<'w, 's> = Query<
    'w,
    's,
    &'static Transform,
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
    ),
>;

/// Emits an unmistakable pooled flame-ignition flare (incandescent ring, blazing flash light, and
/// swirling blade-fire sparks) right before Vaelor's unblockable flame-charged specials strike.
fn spawn_flame_ignition_vfx(
    mut burst: CombatBurstPoolParams,
    mut ignite_reader: MessageReader<FlameIgnitionMessage>,
    transforms: NonVfxTransformQuery,
) {
    for ev in ignite_reader.read() {
        let (origin, forward, right) = if let Ok(tf) = transforms.get(ev.entity) {
            let fwd = Vec3::new(tf.forward().x, 0.0, tf.forward().z).normalize_or_zero();
            let r = Vec3::new(-fwd.z, 0.0, fwd.x);
            let blade_anchor = match ev.move_id {
                AttackId::InfernoExecutionSlam => tf.translation + Vec3::Y * 2.15 - fwd * 0.25,
                _ => tf.translation + r * 0.85 - fwd * 0.65 + Vec3::Y * 0.25,
            };
            (blade_anchor, fwd, r)
        } else {
            (ev.position + Vec3::Y * 1.2, Vec3::Z, Vec3::X)
        };

        emit_pooled_flash_light(
            &mut burst.pool,
            &mut burst.lights,
            FlashLightSpawnSpec {
                origin,
                color: Color::srgb(1.0, 0.56, 0.14),
                peak_intensity: 880_000.0,
                range: 24.0,
                lifetime: 0.48,
            },
        );
        emit_pooled_ring(
            &mut burst.pool,
            &mut burst.rings,
            RingSpawnSpec {
                origin,
                rotation: Quat::from_rotation_x(FRAC_PI_2),
                lifetime: 0.34,
                start_scale: Vec3::splat(0.32),
                end_scale: Vec3::splat(2.65),
                spin_rate_y: 12.0,
                material: burst.assets.spark_gold_mat.clone(),
            },
        );

        for i in 0..22 {
            let fi = i as f32;
            let theta = (fi / 22.0) * TAU;
            let tangent = right * theta.cos() + forward * theta.sin();
            let dir = (tangent * 0.72 + Vec3::Y * (0.95 + (fi % 4.0) * 0.35)).normalize_or_zero();
            let speed = 5.2 + (fi % 5.0) * 1.85;
            let mat = if i % 3 == 0 {
                burst.assets.spark_gold_mat.clone()
            } else {
                burst.assets.spark_ember_mat.clone()
            };
            emit_pooled_spark(
                &mut burst.pool,
                &mut burst.sparks,
                SparkSpawnSpec {
                    origin: origin + tangent * 0.18,
                    look_dir: Some(dir),
                    velocity: dir * speed,
                    gravity: 7.5,
                    drag: 1.5,
                    lifetime: 0.36 + (fi % 4.0) * 0.08,
                    initial_scale: Vec3::new(1.3, 1.3, 2.2),
                    material: mat,
                },
            );
        }
    }
}
/// Bundled state for [`spawn_boss_move_vfx_system`].
#[derive(SystemParam)]
struct BossMoveVfxParams<'w, 's> {
    time: Res<'w, Time>,
    moves: Res<'w, MoveTable>,
    tracker: ResMut<'w, BossMoveVfxTracker>,
    slash_mats: ResMut<'w, Assets<SlashRibbonMaterial>>,
    burst: CombatBurstPoolParams<'w, 's>,
    slashes: PooledSlashQuery<'w, 's>,
    fissures: PooledFissureQuery<'w, 's>,
    rock_slabs: PooledRockSlabQuery<'w, 's>,
    fx: DecalAndPuffParams<'w, 's>,
}

type BossVfxQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static BossVaelor,
        &'static ActionState,
    ),
    (
        Without<SparkParticle>,
        Without<ExpandingVfx>,
        Without<FlashLight>,
        Without<GroundFissureStrip>,
        Without<EruptingRockSlab>,
        Without<ArmorPieceDebris>,
        Without<ImpactPuff>,
        Without<BattleDecal>,
    ),
>;

/// Emits bespoke pooled per-move VFX for Vaelor: ground-scrape wind-up sparks (`ExecutionerUppercut`,
/// `EarthshakerSweep`), expanding shockwave rings (`AshJumpSlam`, `EarthshakerSweep`,
/// `TectonicInfernoSlam`, `VolcanicUproot`), stone-impact spark bursts, and Dark Souls-style
/// animated ground fissures & erupting basalt rock slabs for all Phase 3 earth-shattering moves.
fn spawn_boss_move_vfx_system(mut p: BossMoveVfxParams, boss_q: BossVfxQuery) {
    let Ok((tf, boss, state)) = boss_q.single() else {
        return;
    };

    let ActionState::Attack {
        move_id, elapsed, ..
    } = *state
    else {
        p.tracker.active_move = None;
        p.tracker.impact_spawned = false;
        p.tracker.second_spin_spawned = false;
        p.tracker.uproot_cracks_spawned = false;
        p.tracker.scrape_accum_s = 0.0;
        return;
    };

    if p.tracker.active_move != Some(move_id) {
        p.tracker.active_move = Some(move_id);
        p.tracker.impact_spawned = false;
        p.tracker.second_spin_spawned = false;
        p.tracker.uproot_cracks_spawned = false;
        p.tracker.scrape_accum_s = 0.0;
    }

    let def = p.moves.get(move_id);
    let forward = Vec3::new(tf.forward().x, 0.0, tf.forward().z).normalize_or_zero();
    let right = Vec3::new(-forward.z, 0.0, forward.x);

    // VolcanicUproot wind-up telegraph: spiderweb glowing magma cracks around the buried greatsword!
    if move_id == AttackId::VolcanicUproot && !p.tracker.uproot_cracks_spawned && elapsed >= 0.40 {
        p.tracker.uproot_cracks_spawned = true;
        let center = Vec3::new(
            tf.translation.x + forward.x * 1.15,
            0.04,
            tf.translation.z + forward.z * 1.15,
        );
        for i in 0..8 {
            let fi = i as f32;
            let ang = (fi / 8.0) * TAU + 0.18;
            let dir = Vec3::new(ang.cos(), 0.0, ang.sin());
            let rot = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
            emit_pooled_fissure(
                &mut p.burst.pool,
                &mut p.fissures,
                FissureSpawnSpec {
                    origin: center + dir * (1.25 + (fi % 2.0) * 0.45),
                    rotation: rot,
                    delay_s: (fi % 3.0) * 0.06,
                    lifetime: 1.55,
                    target_scale: Vec3::new(0.85, 1.0, 2.2),
                },
            );
        }
    }

    let flame_blazing = move_id
        .flame_ignition_time(def)
        .is_some_and(|ignite_t| elapsed >= ignite_t && elapsed <= def.active_end);
    let scraping = (move_id == AttackId::ExecutionerUppercut && (0.22..1.08).contains(&elapsed))
        || (move_id == AttackId::EarthshakerSweep && (0.36..1.18).contains(&elapsed))
        || flame_blazing;
    if scraping {
        p.tracker.scrape_accum_s += p.time.delta_secs();
        let cadence = if flame_blazing { 0.045 } else { 0.06 };
        if p.tracker.scrape_accum_s >= cadence {
            p.tracker.scrape_accum_s = 0.0;
            let contact_pt = if flame_blazing {
                match move_id {
                    AttackId::InfernoExecutionSlam => {
                        tf.translation + Vec3::Y * 1.95 + forward * 0.35
                    }
                    _ => tf.translation + right * 0.75 + forward * 0.55 + Vec3::Y * 0.45,
                }
            } else if move_id == AttackId::ExecutionerUppercut {
                Vec3::new(
                    tf.translation.x + right.x * 0.95 - forward.x * 0.45,
                    0.08,
                    tf.translation.z + right.z * 0.95 - forward.z * 0.45,
                )
            } else {
                Vec3::new(
                    tf.translation.x + forward.x * 1.45,
                    0.08,
                    tf.translation.z + forward.z * 1.45,
                )
            };
            for i in 0..4 {
                let fi = i as f32;
                let angle = elapsed * 19.0 + fi * 1.57;
                let dir = Vec3::new(
                    angle.cos() * 0.55 - forward.x * 0.45,
                    0.85 + (fi * 0.35),
                    angle.sin() * 0.55 - forward.z * 0.45,
                )
                .normalize_or_zero();
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin: contact_pt,
                        look_dir: Some(dir),
                        velocity: dir * (3.6 + fi * 1.1),
                        gravity: if flame_blazing { 6.5 } else { 12.0 },
                        drag: 2.0,
                        lifetime: 0.28 + fi * 0.05,
                        initial_scale: if flame_blazing {
                            Vec3::new(1.15, 1.15, 1.85)
                        } else {
                            Vec3::new(0.85, 0.85, 1.3)
                        },
                        material: if flame_blazing && i == 0 {
                            p.burst.assets.spark_gold_mat.clone()
                        } else {
                            p.burst.assets.spark_ember_mat.clone()
                        },
                    },
                );
            }
        }
    }

    if move_id == AttackId::WhirlwindTempest && !p.tracker.second_spin_spawned {
        let mid_t = (def.active_start + def.active_end) * 0.5;
        if elapsed >= mid_t {
            p.tracker.second_spin_spawned = true;
            let uniform = if boss.phase >= 2 {
                SlashRibbonUniform::boss_phase2()
            } else {
                SlashRibbonUniform::boss_phase1()
            };
            emit_pooled_slash(
                &mut p.burst.pool,
                &mut p.slash_mats,
                &mut p.slashes,
                SlashSpawnSpec {
                    origin: tf.translation + Vec3::Y * 0.14,
                    rotation: tf.rotation * Quat::from_rotation_z(-0.12),
                    lifetime: 0.40,
                    start_scale: Vec3::new(1.25, 0.48, 1.25),
                    end_scale: Vec3::new(2.85, 0.10, 2.85),
                    spin_rate_y: 20.0,
                    uniform,
                },
            );
        }
    }

    if elapsed >= def.active_start && !p.tracker.impact_spawned {
        if move_id == AttackId::CataclysmicFlameFissure {
            p.tracker.impact_spawned = true;
            let yaw = (-forward.x).atan2(-forward.z);
            let base_rot = Quat::from_rotation_y(yaw);
            // Propagate a roaring forward line of 12 staggered molten fissures + 14 erupting basalt rock slabs!
            for i in 0..12 {
                let fi = i as f32;
                let dist = 1.4 + fi * 0.72;
                let zig = ((i % 2) as f32 * 2.0 - 1.0) * 0.24;
                let pt = Vec3::new(
                    tf.translation.x + forward.x * dist + right.x * zig,
                    0.04,
                    tf.translation.z + forward.z * dist + right.z * zig,
                );
                emit_pooled_fissure(
                    &mut p.burst.pool,
                    &mut p.fissures,
                    FissureSpawnSpec {
                        origin: pt,
                        rotation: base_rot * Quat::from_rotation_y(zig * 0.45),
                        delay_s: fi * 0.024,
                        lifetime: 1.85,
                        target_scale: Vec3::new(1.35 + (fi % 3.0) * 0.25, 1.0, 1.45),
                    },
                );
                if i < 7 {
                    for &side in &[-1.0_f32, 1.0_f32] {
                        let slab_pt = pt + right * (side * (0.68 + (fi % 2.0) * 0.25));
                        emit_pooled_rock_slab(
                            &mut p.burst.pool,
                            &mut p.rock_slabs,
                            RockSlabSpawnSpec {
                                base_pos: slab_pt,
                                base_rot,
                                peak_rot: base_rot
                                    * Quat::from_euler(
                                        EulerRot::XYZ,
                                        0.22,
                                        side * 0.35,
                                        -side * 0.52,
                                    ),
                                peak_rise_y: 0.42 + (fi % 3.0) * 0.14,
                                delay_s: fi * 0.028,
                                lifetime: 1.55,
                                scale: Vec3::new(0.85, 0.95 + (fi % 2.0) * 0.35, 1.15),
                            },
                        );
                    }
                }
            }
            let center_pt = tf.translation + forward * 3.8 + Vec3::Y * 0.8;
            emit_pooled_decal(
                &mut p.fx.decal_pool,
                &p.fx.budget,
                &mut p.fx.decal_mats,
                &mut p.fx.decals,
                DecalSpawnSpec {
                    xz: Vec2::new(center_pt.x, center_pt.z),
                    floor_y: p.fx.floor.0,
                    yaw,
                    radius: 2.85,
                    lifetime: 22.0,
                    kind: BattleDecalKind::EmberScorch,
                },
            );
            for k in 0..4 {
                let fk = k as f32;
                emit_pooled_impact_puff(
                    &mut p.burst.pool,
                    &mut p.fx.puffs,
                    ImpactPuffSpawnSpec {
                        origin: tf.translation + forward * (2.0 + fk * 1.45) + Vec3::Y * 0.35,
                        velocity: Vec3::new(
                            (fk * 1.7).cos() * 1.2,
                            1.85 + fk * 0.2,
                            (fk * 1.7).sin() * 1.2,
                        ),
                        lifetime: 0.85,
                        start_scale: Vec3::splat(0.85),
                        end_scale: Vec3::splat(2.85),
                        spin_rate: if k % 2 == 0 { 0.9 } else { -0.9 },
                        material: p.burst.assets.stone_dust_mat.clone(),
                    },
                );
            }
            emit_pooled_flash_light(
                &mut p.burst.pool,
                &mut p.burst.lights,
                FlashLightSpawnSpec {
                    origin: center_pt,
                    color: Color::srgb(1.0, 0.48, 0.10),
                    peak_intensity: 1_150_000.0,
                    range: 28.0,
                    lifetime: 0.55,
                },
            );
            for i in 0..28 {
                let fi = i as f32;
                let dist = 1.5 + (fi / 28.0) * 7.8;
                let spread_x = (((fi * 1.618) % 1.0) - 0.5) * 1.4;
                let origin = Vec3::new(
                    tf.translation.x + forward.x * dist + right.x * spread_x,
                    0.18,
                    tf.translation.z + forward.z * dist + right.z * spread_x,
                );
                let dir = (Vec3::Y * 1.45 + forward * 0.35 + right * (spread_x * 0.5)).normalize();
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin,
                        look_dir: Some(dir),
                        velocity: dir * (7.2 + (fi % 5.0) * 1.9),
                        gravity: 11.0,
                        drag: 1.4,
                        lifetime: 0.55 + (fi % 4.0) * 0.10,
                        initial_scale: Vec3::new(1.4, 1.4, 2.4),
                        material: if i % 3 == 0 {
                            p.burst.assets.spark_gold_mat.clone()
                        } else {
                            p.burst.assets.spark_ember_mat.clone()
                        },
                    },
                );
            }
        } else if move_id == AttackId::TectonicInfernoSlam || move_id == AttackId::VolcanicUproot {
            p.tracker.impact_spawned = true;
            let is_tectonic = move_id == AttackId::TectonicInfernoSlam;
            let (r_start, r_end) = move_id.shockwave_radius_range();
            let center = Vec3::new(tf.translation.x, 0.16, tf.translation.z);
            emit_pooled_decal(
                &mut p.fx.decal_pool,
                &p.fx.budget,
                &mut p.fx.decal_mats,
                &mut p.fx.decals,
                DecalSpawnSpec {
                    xz: Vec2::new(center.x, center.z),
                    floor_y: p.fx.floor.0,
                    yaw: 0.0,
                    radius: if is_tectonic { 3.4 } else { 2.6 },
                    lifetime: 24.0,
                    kind: BattleDecalKind::EmberScorch,
                },
            );
            for k in 0..5 {
                let a = (k as f32 / 5.0) * TAU;
                emit_pooled_impact_puff(
                    &mut p.burst.pool,
                    &mut p.fx.puffs,
                    ImpactPuffSpawnSpec {
                        origin: center + Vec3::new(a.cos() * 1.6, 0.25, a.sin() * 1.6),
                        velocity: Vec3::new(a.cos() * 2.6, 1.55, a.sin() * 2.6),
                        lifetime: 0.92,
                        start_scale: Vec3::splat(0.95),
                        end_scale: Vec3::splat(3.15),
                        spin_rate: if k % 2 == 0 { 0.8 } else { -0.8 },
                        material: p.burst.assets.stone_dust_mat.clone(),
                    },
                );
            }
            emit_pooled_ring(
                &mut p.burst.pool,
                &mut p.burst.rings,
                RingSpawnSpec {
                    origin: center,
                    rotation: Quat::IDENTITY,
                    lifetime: (def.active_end - def.active_start).max(0.38),
                    start_scale: Vec3::new(r_start, 1.6, r_start),
                    end_scale: Vec3::new(r_end, 0.28, r_end),
                    spin_rate_y: 6.2,
                    material: p.burst.assets.spark_ember_mat.clone(),
                },
            );
            emit_pooled_flash_light(
                &mut p.burst.pool,
                &mut p.burst.lights,
                FlashLightSpawnSpec {
                    origin: center + Vec3::Y * 1.6,
                    color: Color::srgb(1.0, 0.44, 0.10),
                    peak_intensity: if is_tectonic {
                        1_300_000.0
                    } else {
                        1_050_000.0
                    },
                    range: 28.0,
                    lifetime: 0.58,
                },
            );
            // Animated radial stone-shatter fracture web + erupting jagged basalt crater slabs
            let spokes = if is_tectonic { 12 } else { 10 };
            for i in 0..spokes {
                let fi = i as f32;
                let ang = (fi / spokes as f32) * TAU + if is_tectonic { 0.15 } else { 0.0 };
                let radial = Vec3::new(ang.cos(), 0.0, ang.sin());
                let rot = Quat::from_rotation_y((-radial.x).atan2(-radial.z));
                let ring_dist = if is_tectonic {
                    2.4 + (fi % 2.0) * 1.4
                } else {
                    1.9 + (fi % 2.0) * 1.1
                };
                emit_pooled_fissure(
                    &mut p.burst.pool,
                    &mut p.fissures,
                    FissureSpawnSpec {
                        origin: Vec3::new(
                            center.x + radial.x * ring_dist,
                            0.04,
                            center.z + radial.z * ring_dist,
                        ),
                        rotation: rot,
                        delay_s: (fi % 4.0) * 0.022,
                        lifetime: 2.0,
                        target_scale: Vec3::new(1.3, 1.0, if is_tectonic { 3.1 } else { 2.4 }),
                    },
                );
                emit_pooled_rock_slab(
                    &mut p.burst.pool,
                    &mut p.rock_slabs,
                    RockSlabSpawnSpec {
                        base_pos: Vec3::new(
                            center.x + radial.x * (ring_dist + 0.55),
                            0.0,
                            center.z + radial.z * (ring_dist + 0.55),
                        ),
                        base_rot: rot,
                        peak_rot: rot
                            * Quat::from_rotation_x(if is_tectonic { -0.56 } else { -0.42 }),
                        peak_rise_y: if is_tectonic {
                            0.62 + (fi % 3.0) * 0.18
                        } else {
                            0.74 + (fi % 3.0) * 0.22
                        },
                        delay_s: (fi % 3.0) * 0.025,
                        lifetime: 1.75,
                        scale: Vec3::new(1.15, 1.25 + (fi % 2.0) * 0.35, 1.05),
                    },
                );
            }
            for i in 0..30 {
                let fi = i as f32;
                let theta = (fi / 30.0) * TAU;
                let dir = if is_tectonic {
                    Vec3::new(
                        theta.cos() * 0.92,
                        0.88 + (fi % 4.0) * 0.35,
                        theta.sin() * 0.92,
                    )
                    .normalize()
                } else {
                    // VolcanicUproot vertical fire curtain
                    Vec3::new(
                        theta.cos() * 0.38,
                        1.45 + (fi % 4.0) * 0.42,
                        theta.sin() * 0.38,
                    )
                    .normalize()
                };
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin: center + Vec3::new(theta.cos() * 1.4, 0.22, theta.sin() * 1.4),
                        look_dir: Some(dir),
                        velocity: dir * (7.8 + (fi % 5.0) * 2.2),
                        gravity: if is_tectonic { 13.0 } else { 9.0 },
                        drag: 1.3,
                        lifetime: 0.62 + (fi % 3.0) * 0.14,
                        initial_scale: Vec3::new(1.45, 1.45, 2.5),
                        material: if i % 3 == 0 {
                            p.burst.assets.spark_gold_mat.clone()
                        } else {
                            p.burst.assets.spark_ember_mat.clone()
                        },
                    },
                );
            }
        } else if move_id == AttackId::DemonicEmberRampage {
            p.tracker.impact_spawned = true;
            let arc_pt = tf.translation + forward * 2.35 + Vec3::Y * 1.05;
            emit_pooled_flash_light(
                &mut p.burst.pool,
                &mut p.burst.lights,
                FlashLightSpawnSpec {
                    origin: arc_pt,
                    color: Color::srgb(1.0, 0.52, 0.14),
                    peak_intensity: 880_000.0,
                    range: 24.0,
                    lifetime: 0.40,
                },
            );
            // Scorching magma-arc ground cracks beneath the ferocious flame cleave
            for i in 0..5 {
                let fi = i as f32;
                let fan = (fi / 4.0 - 0.5) * 1.5;
                let dir = (forward * fan.cos() + right * fan.sin()).normalize_or_zero();
                let rot = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
                emit_pooled_fissure(
                    &mut p.burst.pool,
                    &mut p.fissures,
                    FissureSpawnSpec {
                        origin: Vec3::new(
                            tf.translation.x + dir.x * 2.45,
                            0.04,
                            tf.translation.z + dir.z * 2.45,
                        ),
                        rotation: rot,
                        delay_s: fi * 0.018,
                        lifetime: 1.25,
                        target_scale: Vec3::new(0.95, 1.0, 1.45),
                    },
                );
            }
            for i in 0..22 {
                let fi = i as f32;
                let fan = ((fi / 21.0) - 0.5) * 2.4;
                let dir =
                    (forward * fan.cos() + right * fan.sin() + Vec3::Y * 0.35).normalize_or_zero();
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin: arc_pt + right * (fan * 0.9),
                        look_dir: Some(dir),
                        velocity: dir * (7.8 + (fi % 4.0) * 2.3),
                        gravity: 10.5,
                        drag: 1.4,
                        lifetime: 0.45 + (fi % 3.0) * 0.10,
                        initial_scale: Vec3::new(1.3, 1.3, 2.3),
                        material: if i % 3 == 0 {
                            p.burst.assets.spark_gold_mat.clone()
                        } else {
                            p.burst.assets.spark_ember_mat.clone()
                        },
                    },
                );
            }
        } else if def.shockwave_ring {
            p.tracker.impact_spawned = true;
            let (r_start, r_end) = move_id.shockwave_radius_range();
            let center = Vec3::new(tf.translation.x, 0.16, tf.translation.z);
            let is_jump_slam = move_id == AttackId::AshJumpSlam;
            emit_pooled_decal(
                &mut p.fx.decal_pool,
                &p.fx.budget,
                &mut p.fx.decal_mats,
                &mut p.fx.decals,
                DecalSpawnSpec {
                    xz: Vec2::new(center.x, center.z),
                    floor_y: p.fx.floor.0,
                    yaw: 0.0,
                    radius: if is_jump_slam { 2.8 } else { 2.1 },
                    lifetime: 22.0,
                    kind: if is_jump_slam || boss.phase >= 2 {
                        BattleDecalKind::EmberScorch
                    } else {
                        BattleDecalKind::SlamCrack
                    },
                },
            );
            for k in 0..5 {
                let a = (k as f32 / 5.0) * TAU;
                emit_pooled_impact_puff(
                    &mut p.burst.pool,
                    &mut p.fx.puffs,
                    ImpactPuffSpawnSpec {
                        origin: center + Vec3::new(a.cos() * 1.6, 0.25, a.sin() * 1.6),
                        velocity: Vec3::new(a.cos() * 2.6, 1.55, a.sin() * 2.6),
                        lifetime: 0.92,
                        start_scale: Vec3::splat(0.95),
                        end_scale: Vec3::splat(3.15),
                        spin_rate: if k % 2 == 0 { 0.8 } else { -0.8 },
                        material: p.burst.assets.stone_dust_mat.clone(),
                    },
                );
            }
            emit_pooled_ring(
                &mut p.burst.pool,
                &mut p.burst.rings,
                RingSpawnSpec {
                    origin: center,
                    rotation: Quat::IDENTITY,
                    lifetime: (def.active_end - def.active_start).max(0.32),
                    start_scale: Vec3::new(r_start, 1.4, r_start),
                    end_scale: Vec3::new(r_end, 0.25, r_end),
                    spin_rate_y: 4.8,
                    material: p.burst.assets.spark_ember_mat.clone(),
                },
            );
            emit_pooled_flash_light(
                &mut p.burst.pool,
                &mut p.burst.lights,
                FlashLightSpawnSpec {
                    origin: center + Vec3::Y * 1.4,
                    color: Color::srgb(1.0, 0.42, 0.12),
                    peak_intensity: if move_id == AttackId::AshJumpSlam {
                        850_000.0
                    } else {
                        620_000.0
                    },
                    range: 22.0,
                    lifetime: 0.45,
                },
            );
            for i in 0..20 {
                let fi = i as f32;
                let theta = (fi / 20.0) * TAU;
                let dir = Vec3::new(
                    theta.cos() * 0.85,
                    0.75 + (fi % 3.0) * 0.35,
                    theta.sin() * 0.85,
                )
                .normalize();
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin: center + Vec3::Y * 0.2,
                        look_dir: Some(dir),
                        velocity: dir * (6.5 + (fi % 4.0) * 2.2),
                        gravity: 13.0,
                        drag: 1.5,
                        lifetime: 0.50 + (fi % 3.0) * 0.12,
                        initial_scale: Vec3::new(1.2, 1.2, 2.0),
                        material: p.burst.assets.spark_ember_mat.clone(),
                    },
                );
            }
        } else if matches!(
            move_id,
            AttackId::OverheadSlam | AttackId::InfernoExecutionSlam
        ) {
            p.tracker.impact_spawned = true;
            let is_inferno = move_id == AttackId::InfernoExecutionSlam;
            let impact_pt = Vec3::new(
                tf.translation.x + forward.x * if is_inferno { 2.75 } else { 2.4 },
                0.14,
                tf.translation.z + forward.z * if is_inferno { 2.75 } else { 2.4 },
            );
            emit_pooled_decal(
                &mut p.fx.decal_pool,
                &p.fx.budget,
                &mut p.fx.decal_mats,
                &mut p.fx.decals,
                DecalSpawnSpec {
                    xz: Vec2::new(impact_pt.x, impact_pt.z),
                    floor_y: p.fx.floor.0,
                    yaw: (-forward.x).atan2(-forward.z),
                    radius: if is_inferno { 2.35 } else { 1.65 },
                    lifetime: 20.0,
                    kind: if is_inferno || boss.phase >= 2 {
                        BattleDecalKind::EmberScorch
                    } else {
                        BattleDecalKind::SlamCrack
                    },
                },
            );
            for k in 0..4 {
                let a = (k as f32 / 4.0) * TAU + 0.4;
                emit_pooled_impact_puff(
                    &mut p.burst.pool,
                    &mut p.fx.puffs,
                    ImpactPuffSpawnSpec {
                        origin: impact_pt + Vec3::new(a.cos() * 0.75, 0.18, a.sin() * 0.75),
                        velocity: Vec3::new(a.cos() * 2.2, 1.35, a.sin() * 2.2),
                        lifetime: 0.78,
                        start_scale: Vec3::splat(0.75),
                        end_scale: Vec3::splat(2.45),
                        spin_rate: if k % 2 == 0 { 1.1 } else { -1.1 },
                        material: p.burst.assets.stone_dust_mat.clone(),
                    },
                );
            }
            emit_pooled_ring(
                &mut p.burst.pool,
                &mut p.burst.rings,
                RingSpawnSpec {
                    origin: impact_pt,
                    rotation: Quat::IDENTITY,
                    lifetime: if is_inferno { 0.46 } else { 0.32 },
                    start_scale: Vec3::new(0.55, 1.1, 0.55),
                    end_scale: if is_inferno {
                        Vec3::new(4.2, 0.18, 4.2)
                    } else {
                        Vec3::new(2.6, 0.15, 2.6)
                    },
                    spin_rate_y: if is_inferno { 7.5 } else { 5.0 },
                    material: p.burst.assets.spark_ember_mat.clone(),
                },
            );
            if is_inferno {
                emit_pooled_flash_light(
                    &mut p.burst.pool,
                    &mut p.burst.lights,
                    FlashLightSpawnSpec {
                        origin: impact_pt + Vec3::Y * 1.2,
                        color: Color::srgb(1.0, 0.48, 0.12),
                        peak_intensity: 900_000.0,
                        range: 24.0,
                        lifetime: 0.42,
                    },
                );
            }
            let spark_count = if is_inferno { 22 } else { 14 };
            for i in 0..spark_count {
                let fi = i as f32;
                let theta = (fi / spark_count as f32) * TAU;
                let dir = Vec3::new(
                    theta.cos() * 0.72,
                    0.95 + (fi % 3.0) * 0.35,
                    theta.sin() * 0.72,
                )
                .normalize();
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin: impact_pt,
                        look_dir: Some(dir),
                        velocity: dir * (5.8 + (fi % 4.0) * 2.1),
                        gravity: 14.0,
                        drag: 1.7,
                        lifetime: 0.45 + (fi % 3.0) * 0.12,
                        initial_scale: if is_inferno {
                            Vec3::new(1.25, 1.25, 2.15)
                        } else {
                            Vec3::new(1.0, 1.0, 1.7)
                        },
                        material: if is_inferno && i % 3 == 0 {
                            p.burst.assets.spark_gold_mat.clone()
                        } else {
                            p.burst.assets.spark_ember_mat.clone()
                        },
                    },
                );
            }
        } else if move_id == AttackId::CinderChargeSlash {
            p.tracker.impact_spawned = true;
            let arc_pt = tf.translation + forward * 2.25 + Vec3::Y * 1.1;
            emit_pooled_flash_light(
                &mut p.burst.pool,
                &mut p.burst.lights,
                FlashLightSpawnSpec {
                    origin: arc_pt,
                    color: Color::srgb(1.0, 0.50, 0.12),
                    peak_intensity: 760_000.0,
                    range: 22.0,
                    lifetime: 0.36,
                },
            );
            for i in 0..18 {
                let fi = i as f32;
                let fan = ((fi / 17.0) - 0.5) * 2.2;
                let dir =
                    (forward * fan.cos() + right * fan.sin() + Vec3::Y * 0.25).normalize_or_zero();
                emit_pooled_spark(
                    &mut p.burst.pool,
                    &mut p.burst.sparks,
                    SparkSpawnSpec {
                        origin: arc_pt + right * (fan * 0.8),
                        look_dir: Some(dir),
                        velocity: dir * (7.2 + (fi % 4.0) * 2.2),
                        gravity: 11.0,
                        drag: 1.5,
                        lifetime: 0.42 + (fi % 3.0) * 0.10,
                        initial_scale: Vec3::new(1.2, 1.2, 2.2),
                        material: if i % 3 == 0 {
                            p.burst.assets.spark_gold_mat.clone()
                        } else {
                            p.burst.assets.spark_ember_mat.clone()
                        },
                    },
                );
            }
        }
    }
}

/// Bundled pool accessors for [`spawn_cutscene_beat_vfx_system`].
#[derive(SystemParam)]
struct CutsceneBeatVfxParams<'w, 's> {
    burst: CombatBurstPoolParams<'w, 's>,
    fissures: PooledFissureQuery<'w, 's>,
    rock_slabs: PooledRockSlabQuery<'w, 's>,
    armor_shards: PooledArmorShardQuery<'w, 's>,
}

/// Emits pooled armor-plate debris, metallic tearing sparks, and the Beat 3 swirling ash/fire
/// burst hiding the seamless `boss.glb -> boss_phase3.glb` muscular transformation swap.
fn spawn_cutscene_beat_vfx_system(
    mut p: CutsceneBeatVfxParams,
    mut beat_reader: MessageReader<BossCutsceneBeatMessage>,
    mut sword_reader: MessageReader<BossCutsceneSwordMessage>,
) {
    for ev in sword_reader.read() {
        let fwd = Vec3::new(ev.forward.x, 0.0, ev.forward.z)
            .try_normalize()
            .unwrap_or(Vec3::Z);
        let impact = Vec3::new(
            ev.position.x + fwd.x * 0.95,
            0.05,
            ev.position.z + fwd.z * 0.95,
        );
        match ev.event {
            CutsceneSwordEvent::PlantImpact => {
                // Stone-cracking radial fissures + upturned rock slabs around the blade entry.
                for i in 0..10 {
                    let fi = i as f32;
                    let ang = (fi / 10.0) * TAU;
                    let dir = Vec3::new(ang.cos(), 0.0, ang.sin());
                    let rot = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
                    emit_pooled_fissure(
                        &mut p.burst.pool,
                        &mut p.fissures,
                        FissureSpawnSpec {
                            origin: impact + dir * (0.7 + (fi % 3.0) * 0.25),
                            rotation: rot,
                            delay_s: (fi % 4.0) * 0.012,
                            lifetime: 3.2,
                            target_scale: Vec3::new(0.9, 1.0, 1.9 + (fi % 3.0) * 0.4),
                        },
                    );
                }
                for i in 0..7 {
                    let fi = i as f32;
                    let ang = (fi / 7.0) * TAU + 0.3;
                    let dir = Vec3::new(ang.cos(), 0.0, ang.sin());
                    let rot = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
                    emit_pooled_rock_slab(
                        &mut p.burst.pool,
                        &mut p.rock_slabs,
                        RockSlabSpawnSpec {
                            base_pos: Vec3::new(
                                impact.x + dir.x * 0.85,
                                0.0,
                                impact.z + dir.z * 0.85,
                            ),
                            base_rot: rot,
                            peak_rot: rot * Quat::from_rotation_x(-0.62),
                            peak_rise_y: 0.30 + (fi % 3.0) * 0.12,
                            delay_s: fi * 0.012,
                            lifetime: 2.6,
                            scale: Vec3::new(0.7, 0.9, 0.7),
                        },
                    );
                }
                // Bright steel-on-stone spark spray.
                for i in 0..36 {
                    let fi = i as f32;
                    let theta = (fi / 36.0) * TAU;
                    let dir = Vec3::new(
                        theta.cos() * 0.85,
                        0.55 + (fi % 4.0) * 0.25,
                        theta.sin() * 0.85,
                    )
                    .normalize();
                    emit_pooled_spark(
                        &mut p.burst.pool,
                        &mut p.burst.sparks,
                        SparkSpawnSpec {
                            origin: impact + Vec3::Y * 0.08,
                            look_dir: Some(dir),
                            velocity: dir * (5.5 + (fi % 5.0) * 1.7),
                            gravity: 16.0,
                            drag: 1.4,
                            lifetime: 0.45 + (fi % 4.0) * 0.12,
                            initial_scale: Vec3::new(1.2, 1.2, 2.2),
                            material: if i % 3 == 0 {
                                p.burst.assets.spark_ember_mat.clone()
                            } else {
                                p.burst.assets.spark_steel_mat.clone()
                            },
                        },
                    );
                }
                // Ground dust / ember flash.
                emit_pooled_ring(
                    &mut p.burst.pool,
                    &mut p.burst.rings,
                    RingSpawnSpec {
                        origin: impact,
                        rotation: Quat::IDENTITY,
                        lifetime: 0.75,
                        start_scale: Vec3::new(0.5, 1.2, 0.5),
                        end_scale: Vec3::new(6.0, 0.2, 6.0),
                        spin_rate_y: 2.0,
                        material: p.burst.assets.spark_ember_mat.clone(),
                    },
                );
                emit_pooled_flash_light(
                    &mut p.burst.pool,
                    &mut p.burst.lights,
                    FlashLightSpawnSpec {
                        origin: impact + Vec3::Y * 0.6,
                        color: Color::srgb(1.0, 0.72, 0.38),
                        peak_intensity: 650_000.0,
                        range: 18.0,
                        lifetime: 0.45,
                    },
                );
            }
            CutsceneSwordEvent::Extraction => {
                // Violent upward flame column + swirling ember vortex along the blade.
                for i in 0..56 {
                    let fi = i as f32;
                    let theta = fi * 0.9;
                    let tang = Vec3::new(-theta.sin(), 0.0, theta.cos());
                    let rad = Vec3::new(theta.cos(), 0.0, theta.sin());
                    let dir =
                        (Vec3::Y * (2.6 + (fi % 5.0) * 0.5) + rad * 0.35 + tang * 0.55).normalize();
                    emit_pooled_spark(
                        &mut p.burst.pool,
                        &mut p.burst.sparks,
                        SparkSpawnSpec {
                            origin: impact + Vec3::Y * (0.2 + (fi % 7.0) * 0.28) + rad * 0.12,
                            look_dir: Some(dir),
                            velocity: dir * (8.0 + (fi % 6.0) * 2.4),
                            gravity: -3.0,
                            drag: 0.9,
                            lifetime: 0.9 + (fi % 5.0) * 0.16,
                            initial_scale: Vec3::new(1.8, 1.8, 3.0),
                            material: if i % 3 == 0 {
                                p.burst.assets.spark_gold_mat.clone()
                            } else {
                                p.burst.assets.spark_ember_mat.clone()
                            },
                        },
                    );
                }
                // Secondary rock debris + fissures from the extraction crater.
                for i in 0..6 {
                    let fi = i as f32;
                    let ang = (fi / 6.0) * TAU + 0.5;
                    let dir = Vec3::new(ang.cos(), 0.0, ang.sin());
                    let rot = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
                    emit_pooled_rock_slab(
                        &mut p.burst.pool,
                        &mut p.rock_slabs,
                        RockSlabSpawnSpec {
                            base_pos: Vec3::new(
                                impact.x + dir.x * 1.3,
                                0.0,
                                impact.z + dir.z * 1.3,
                            ),
                            base_rot: rot,
                            peak_rot: rot * Quat::from_rotation_x(-0.55),
                            peak_rise_y: 0.7 + (fi % 3.0) * 0.2,
                            delay_s: fi * 0.02,
                            lifetime: 2.0,
                            scale: Vec3::new(0.9, 1.1, 0.9),
                        },
                    );
                    emit_pooled_fissure(
                        &mut p.burst.pool,
                        &mut p.fissures,
                        FissureSpawnSpec {
                            origin: impact + dir * 1.8,
                            rotation: rot,
                            delay_s: fi * 0.02,
                            lifetime: 2.4,
                            target_scale: Vec3::new(1.1, 1.0, 2.4),
                        },
                    );
                }
                // Wide expanding fiery shockwave ring.
                emit_pooled_ring(
                    &mut p.burst.pool,
                    &mut p.burst.rings,
                    RingSpawnSpec {
                        origin: impact,
                        rotation: Quat::IDENTITY,
                        lifetime: 1.1,
                        start_scale: Vec3::new(0.8, 2.8, 0.8),
                        end_scale: Vec3::new(14.0, 0.3, 14.0),
                        spin_rate_y: 4.0,
                        material: p.burst.assets.spark_ember_mat.clone(),
                    },
                );
                // Incandescent flash (~1.6M lm).
                emit_pooled_flash_light(
                    &mut p.burst.pool,
                    &mut p.burst.lights,
                    FlashLightSpawnSpec {
                        origin: impact + Vec3::Y * 1.8,
                        color: Color::srgb(1.0, 0.52, 0.12),
                        peak_intensity: 1_600_000.0,
                        range: 34.0,
                        lifetime: 1.2,
                    },
                );
            }
        }
    }

    for ev in beat_reader.read() {
        let fwd = Vec3::new(ev.forward.x, 0.0, ev.forward.z)
            .try_normalize()
            .unwrap_or(Vec3::Z);
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        let chest_origin = Vec3::new(ev.position.x, 1.75, ev.position.z);

        match ev.beat {
            BossCutsceneBeat::RipLeftPauldron | BossCutsceneBeat::RipRightPauldron => {
                let side = if matches!(ev.beat, BossCutsceneBeat::RipLeftPauldron) {
                    -1.0_f32
                } else {
                    1.0_f32
                };
                let shoulder_origin = chest_origin + right * (side * 0.62) + Vec3::Y * 0.32;
                for i in 0..4 {
                    let fi = i as f32;
                    let vel = right * (side * (4.4 + fi * 1.1))
                        + fwd * (1.2 + (fi % 2.0) * 1.3)
                        + Vec3::Y * (3.2 + fi * 0.85);
                    emit_pooled_armor_shard(
                        &mut p.burst.pool,
                        &mut p.armor_shards,
                        ArmorShardSpawnSpec {
                            origin: shoulder_origin + Vec3::Y * (fi * 0.05),
                            velocity: vel,
                            angular_vel: Vec3::new(8.0 + fi * 2.5, side * 11.0, -side * 7.5),
                            lifetime: 3.4,
                            scale: Vec3::new(1.15 - fi * 0.14, 1.0, 1.05 - fi * 0.12),
                        },
                    );
                }
                emit_pooled_flash_light(
                    &mut p.burst.pool,
                    &mut p.burst.lights,
                    FlashLightSpawnSpec {
                        origin: shoulder_origin,
                        color: Color::srgb(1.0, 0.68, 0.25),
                        peak_intensity: 420_000.0,
                        range: 14.0,
                        lifetime: 0.28,
                    },
                );
                for i in 0..16 {
                    let fi = i as f32;
                    let theta = (fi / 16.0) * TAU;
                    let dir = (right * (side * 0.9)
                        + Vec3::new(theta.cos() * 0.5, 0.7 + (fi % 3.0) * 0.3, theta.sin() * 0.5))
                    .normalize();
                    emit_pooled_spark(
                        &mut p.burst.pool,
                        &mut p.burst.sparks,
                        SparkSpawnSpec {
                            origin: shoulder_origin,
                            look_dir: Some(dir),
                            velocity: dir * (5.2 + (fi % 4.0) * 1.8),
                            gravity: 15.0,
                            drag: 1.8,
                            lifetime: 0.38 + (fi % 3.0) * 0.10,
                            initial_scale: Vec3::new(1.1, 1.1, 1.9),
                            material: if i % 2 == 0 {
                                p.burst.assets.spark_steel_mat.clone()
                            } else {
                                p.burst.assets.spark_ember_mat.clone()
                            },
                        },
                    );
                }
            }
            BossCutsceneBeat::RipCuirass => {
                // Violently wrench the heavy iron cuirass off his sternum in two flying halves + shards
                for i in 0..8 {
                    let fi = i as f32;
                    let side = if i % 2 == 0 { -1.0_f32 } else { 1.0_f32 };
                    let vel = right * (side * (4.6 + (fi % 4.0) * 1.25))
                        + fwd * (2.6 + (fi % 3.0) * 1.1)
                        + Vec3::Y * (3.6 + (fi % 3.0) * 1.1);
                    emit_pooled_armor_shard(
                        &mut p.burst.pool,
                        &mut p.armor_shards,
                        ArmorShardSpawnSpec {
                            origin: chest_origin + fwd * 0.24 + right * (side * 0.25),
                            velocity: vel,
                            angular_vel: Vec3::new(9.5 + fi * 1.8, side * 12.5, side * 8.5),
                            lifetime: 3.8,
                            scale: Vec3::new(
                                1.35 - (fi % 3.0) * 0.20,
                                1.15,
                                1.25 - (fi % 3.0) * 0.16,
                            ),
                        },
                    );
                }
                emit_pooled_flash_light(
                    &mut p.burst.pool,
                    &mut p.burst.lights,
                    FlashLightSpawnSpec {
                        origin: chest_origin + fwd * 0.3,
                        color: Color::srgb(1.0, 0.56, 0.16),
                        peak_intensity: 760_000.0,
                        range: 20.0,
                        lifetime: 0.42,
                    },
                );
                for i in 0..24 {
                    let fi = i as f32;
                    let theta = (fi / 24.0) * TAU;
                    let dir = (fwd * 0.85
                        + Vec3::new(
                            theta.cos() * 0.9,
                            0.65 + (fi % 4.0) * 0.3,
                            theta.sin() * 0.9,
                        ))
                    .normalize();
                    emit_pooled_spark(
                        &mut p.burst.pool,
                        &mut p.burst.sparks,
                        SparkSpawnSpec {
                            origin: chest_origin + fwd * 0.2,
                            look_dir: Some(dir),
                            velocity: dir * (6.2 + (fi % 5.0) * 1.9),
                            gravity: 14.0,
                            drag: 1.6,
                            lifetime: 0.48 + (fi % 3.0) * 0.12,
                            initial_scale: Vec3::new(1.25, 1.25, 2.2),
                            material: if i % 3 == 0 {
                                p.burst.assets.spark_steel_mat.clone()
                            } else {
                                p.burst.assets.spark_ember_mat.clone()
                            },
                        },
                    );
                }
            }
            BossCutsceneBeat::MuscularAscension => {
                // Explosive swirling fire & ash eruption masking the boss.glb -> boss_phase3.glb swap!
                let base = Vec3::new(ev.position.x, 0.18, ev.position.z);
                emit_pooled_ring(
                    &mut p.burst.pool,
                    &mut p.burst.rings,
                    RingSpawnSpec {
                        origin: base,
                        rotation: Quat::IDENTITY,
                        lifetime: 1.15,
                        start_scale: Vec3::new(0.8, 2.4, 0.8),
                        end_scale: Vec3::new(11.5, 0.30, 11.5),
                        spin_rate_y: 4.5,
                        material: p.burst.assets.spark_ember_mat.clone(),
                    },
                );
                emit_pooled_flash_light(
                    &mut p.burst.pool,
                    &mut p.burst.lights,
                    FlashLightSpawnSpec {
                        origin: base + Vec3::Y * 2.2,
                        color: Color::srgb(1.0, 0.44, 0.08),
                        peak_intensity: 1_450_000.0,
                        range: 30.0,
                        lifetime: 1.25,
                    },
                );
                for i in 0..8 {
                    let fi = i as f32;
                    let ang = (fi / 8.0) * TAU;
                    let dir = Vec3::new(ang.cos(), 0.0, ang.sin());
                    let rot = Quat::from_rotation_y((-dir.x).atan2(-dir.z));
                    emit_pooled_fissure(
                        &mut p.burst.pool,
                        &mut p.fissures,
                        FissureSpawnSpec {
                            origin: Vec3::new(base.x + dir.x * 2.1, 0.04, base.z + dir.z * 2.1),
                            rotation: rot,
                            delay_s: fi * 0.015,
                            lifetime: 2.2,
                            target_scale: Vec3::new(1.25, 1.0, 2.6),
                        },
                    );
                    emit_pooled_rock_slab(
                        &mut p.burst.pool,
                        &mut p.rock_slabs,
                        RockSlabSpawnSpec {
                            base_pos: Vec3::new(base.x + dir.x * 2.8, 0.0, base.z + dir.z * 2.8),
                            base_rot: rot,
                            peak_rot: rot * Quat::from_rotation_x(-0.48),
                            peak_rise_y: 0.56 + (fi % 3.0) * 0.16,
                            delay_s: fi * 0.02,
                            lifetime: 1.9,
                            scale: Vec3::new(1.0, 1.15, 0.95),
                        },
                    );
                }
                for i in 0..42 {
                    let fi = i as f32;
                    let theta = (fi / 42.0) * TAU;
                    let tang = Vec3::new(-theta.sin(), 0.0, theta.cos());
                    let rad = Vec3::new(theta.cos(), 0.0, theta.sin());
                    let dir = (rad * 0.55 + tang * 0.45 + Vec3::Y * (1.25 + (fi % 5.0) * 0.35))
                        .normalize();
                    emit_pooled_spark(
                        &mut p.burst.pool,
                        &mut p.burst.sparks,
                        SparkSpawnSpec {
                            origin: base
                                + rad * (0.4 + (fi % 3.0) * 0.35)
                                + Vec3::Y * (0.5 + (fi % 4.0) * 0.4),
                            look_dir: Some(dir),
                            velocity: dir * (7.5 + (fi % 5.0) * 2.4),
                            gravity: 7.5,
                            drag: 1.1,
                            lifetime: 0.95 + (fi % 4.0) * 0.18,
                            initial_scale: Vec3::new(1.65, 1.65, 2.8),
                            material: if i % 3 == 0 {
                                p.burst.assets.spark_gold_mat.clone()
                            } else {
                                p.burst.assets.spark_ember_mat.clone()
                            },
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

/// Continuously emits pooled roaring fire & ember particles along Vaelor's constantly flaming
/// greatsword throughout Phase 3 (zero runtime entity spawn/despawn churn).
fn emit_phase3_flaming_sword_vfx_system(
    time: Res<Time>,
    assets: Res<VfxAssets>,
    mut tracker: ResMut<BossMoveVfxTracker>,
    mut pool: ResMut<VfxPool>,
    boss_q: Query<(Entity, &BossVaelor, &ActionState)>,
    sword_lights_q: Query<(&BossSwordEmberLight, &GlobalTransform, &InheritedVisibility)>,
    mut sparks_q: PooledSparkQuery,
) {
    let Ok((boss_e, boss, state)) = boss_q.single() else {
        return;
    };
    if boss.phase < 3 || state.is_dead() {
        return;
    }
    if let ActionState::Phase3Cutscene { elapsed, .. } = *state
        && elapsed < PHASE3_SWORD_EXTRACT_S
    {
        return;
    }

    tracker.sword_flame_accum_s += time.delta_secs();
    if tracker.sword_flame_accum_s < 0.032 {
        return;
    }
    tracker.sword_flame_accum_s = 0.0;

    let Some((_, light_gtf, _)) = sword_lights_q
        .iter()
        .find(|(cfg, _, vis)| cfg.owner == boss_e && vis.get())
        .or_else(|| sword_lights_q.iter().find(|(cfg, ..)| cfg.owner == boss_e))
    else {
        return;
    };

    let t = time.elapsed_secs();
    let blade_mid = light_gtf.translation();
    let blade_up = light_gtf.up().as_vec3().normalize_or_zero();
    let blade_right = light_gtf.right().as_vec3().normalize_or_zero();

    for i in 0..3 {
        let fi = i as f32;
        let along = -0.85 + fi * 0.85 + ((t * 17.3 + fi * 2.1).sin()) * 0.22;
        let origin = blade_mid + blade_up * along + blade_right * ((t * 23.0 + fi).cos() * 0.07);
        let swirl = Vec3::new(
            (t * 13.0 + fi * 2.3).cos() * 0.55,
            1.35 + (fi * 0.25),
            (t * 15.0 + fi * 1.9).sin() * 0.55,
        )
        .normalize();
        emit_pooled_spark(
            &mut pool,
            &mut sparks_q,
            SparkSpawnSpec {
                origin,
                look_dir: Some(swirl),
                velocity: swirl * (2.6 + (fi % 3.0) * 1.15),
                gravity: -2.4, // Buoyant rising flame tongues along the blazing greatsword!
                drag: 1.6,
                lifetime: 0.28 + fi * 0.07,
                initial_scale: Vec3::new(1.25, 1.25, 1.95),
                material: if i == 1 {
                    assets.spark_gold_mat.clone()
                } else {
                    assets.spark_ember_mat.clone()
                },
            },
        );
    }
}
