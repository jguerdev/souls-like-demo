use avian3d::prelude::*;
use bevy::anti_alias::contrast_adaptive_sharpening::ContrastAdaptiveSharpening;
use bevy::anti_alias::taa::TemporalAntiAliasing;
use bevy::camera::{CameraMainTextureUsages, Hdr};
use bevy::core_pipeline::prepass::DeferredPrepass;
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::ecs::system::SystemParam;
use bevy::light::ShadowFilteringMethod;
use bevy::pbr::{
    DistanceFog, FogFalloff, ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel,
};
use bevy::post_process::bloom::{Bloom, BloomPrefilter};
use bevy::prelude::*;
use bevy::render::render_resource::TextureUsages;
use bevy::render::view::{ColorGrading, ColorGradingGlobal, ColorGradingSection, Msaa};
use tracing::info;

use crate::boss::BossVaelor;
use crate::combat::damage::{
    DamageAppliedMessage, ParrySuccessMessage, RiposteImpactMessage, RipostePulloutMessage,
};
use crate::combat::state::{
    BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneState, BossCutsceneSwordMessage,
    CutsceneSwordEvent, PHASE3_CUTSCENE_ASCENSION_S, PHASE3_CUTSCENE_BEAT1_END_S,
    PHASE3_CUTSCENE_CAMERA_RETURN_S, PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_SWORD_PLANT_S,
    PHASE3_CUTSCENE_SWORD_PULL_S, SWORD_PLANT_IMPACT_FRAC, SWORD_PULL_EXTRACT_FRAC,
};
use crate::combat::{CameraBasis, GameLayer, LockOnTarget};
use crate::input::PlayerInputState;
use crate::player::{Player, lerp_angle};
use crate::telemetry::RunConfig;
use crate::world::ground::GroundState;
use crate::world::respawn::{RespawnPoint, WorldResetMessage};

/// Maximum range (meters) to acquire a Lock-On target.
pub const LOCK_ON_ACQUIRE_RANGE: f32 = 24.0;

/// Maximum range (meters) before an active Lock-On breaks automatically.
pub const LOCK_ON_BREAK_RANGE: f32 = 28.0;

/// Minimum vertical camera pitch angle (radians).
pub const MIN_PITCH_RAD: f32 = -0.35;

/// Maximum vertical camera pitch angle (radians).
pub const MAX_PITCH_RAD: f32 = 0.85;

/// Third-person Souls-style orbit + Lock-On + spring-arm camera controller state.
#[derive(Component, Debug, Clone)]
pub struct CameraRig {
    pub yaw: f32,
    pub pitch: f32,
    pub desired_distance: f32,
    pub current_distance: f32,
    pub pivot_height: f32,
    pub shoulder_offset_x: f32,
    pub locked_target: Option<Entity>,
    pub trauma: f32,
    /// Smoothed height of the floor under the player, so stairs never jolt the view.
    pub floor_y: f32,
}

impl Default for CameraRig {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.24,
            desired_distance: 5.8,
            current_distance: 5.8,
            pivot_height: 1.75,
            shoulder_offset_x: 0.42,
            locked_target: None,
            trauma: 0.0,
            floor_y: 0.0,
        }
    }
}

/// Clamps camera pitch within comfortable third-person vertical bounds.
pub fn clamp_pitch(pitch: f32) -> f32 {
    pitch.clamp(MIN_PITCH_RAD, MAX_PITCH_RAD)
}

/// Computes the unit horizontal forward & right basis vectors from camera `yaw`.
/// At `yaw = 0.0`, camera looks along `-Z` and right is `+X`.
pub fn compute_horizontal_basis(yaw: f32) -> (Vec3, Vec3) {
    let forward = Vec3::new(-yaw.sin(), 0.0, -yaw.cos()).normalize_or_zero();
    let right = Vec3::new(yaw.cos(), 0.0, -yaw.sin()).normalize_or_zero();
    (forward, right)
}

/// Computes camera offset behind the pivot given `yaw`, `pitch`, and `distance`.
pub fn compute_orbit_offset(yaw: f32, pitch: f32, distance: f32) -> Vec3 {
    let rot = Quat::from_euler(EulerRot::YXZ, yaw, -pitch, 0.0);
    rot * Vec3::new(0.0, 0.0, distance)
}

/// Computes ideal over-the-shoulder yaw and elevated pitch to keep both player and target framed.
pub fn compute_lock_on_yaw_pitch(player_pivot: Vec3, target_pos: Vec3) -> (f32, f32) {
    let to_target = target_pos - player_pivot;
    let horiz_dist = Vec2::new(to_target.x, to_target.z).length().max(0.01);
    let yaw = (-to_target.x).atan2(-to_target.z);
    let natural_pitch = (-to_target.y).atan2(horiz_dist) + 0.18;
    (yaw, clamp_pitch(natural_pitch))
}

/// Computes spring-arm pullback distance given a wall hit distance along the ray.
pub fn compute_spring_arm_distance(
    desired_distance: f32,
    hit_distance: Option<f32>,
    margin: f32,
    min_distance: f32,
) -> f32 {
    match hit_distance {
        Some(d) => (d - margin).clamp(min_distance, desired_distance),
        None => desired_distance,
    }
}

/// Eases the camera's floor height toward `target`, snapping across teleport-sized jumps.
pub fn follow_floor(current: f32, target: f32, dt: f32) -> f32 {
    const SNAP_DISTANCE: f32 = 3.0;
    if (target - current).abs() > SNAP_DISTANCE {
        target
    } else {
        current + (target - current) * (12.0 * dt).min(1.0)
    }
}

/// Spawns and updates the main 3D PBR camera with HDR, ACES tonemapping, Bloom,
/// VolumetricFog, DistanceFog, Lock-On framing, and Avian3D spring-arm collision.
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraBasis>()
            .add_systems(Startup, spawn_main_camera)
            .add_systems(
                Update,
                (
                    reset_camera_on_world_reset,
                    apply_camera_combat_trauma,
                    update_lock_on_target,
                    update_camera_rig,
                )
                    .chain(),
            );
    }
}

/// Spawns the primary 3D camera configured with dark-fantasy late-dusk rendering: HDR, AgX
/// tonemapping (preserving rich amber fire hues), subtle S-curve ColorGrading with true black
/// shadows (`lift = 0.0`), TAA + CAS sharpening, SSAO, ContactShadows, Temporal shadow filtering,
/// restrained Bloom, Mie-scattering VolumetricFog, and deep dusk-slate DistanceFog.
fn spawn_main_camera(mut commands: Commands, respawn: Res<RespawnPoint>) {
    let rig = CameraRig {
        yaw: respawn.yaw,
        floor_y: respawn.feet.y,
        ..default()
    };
    let pivot = respawn.feet + Vec3::Y * rig.pivot_height;
    let cam_pos = pivot + compute_orbit_offset(rig.yaw, rig.pitch, rig.desired_distance);

    let dusk_grading = ColorGrading {
        global: ColorGradingGlobal {
            exposure: -0.04,
            temperature: -0.03,
            tint: 0.0,
            post_saturation: 1.06,
            ..default()
        },
        shadows: ColorGradingSection {
            saturation: 1.04,
            contrast: 1.03,
            gamma: 0.99,
            gain: 1.0,
            lift: 0.0,
        },
        midtones: ColorGradingSection {
            saturation: 1.03,
            contrast: 1.05,
            gamma: 1.0,
            gain: 1.0,
            lift: 0.0,
        },
        highlights: ColorGradingSection {
            saturation: 1.02,
            contrast: 0.98,
            gamma: 1.0,
            gain: 0.96,
            lift: 0.0,
        },
    };

    commands.spawn((
        Name::new("MainCamera"),
        Camera3d::default(),
        CameraMainTextureUsages::default().with(TextureUsages::STORAGE_BINDING),
        DeferredPrepass,
        Hdr,
        Msaa::Off,
        TemporalAntiAliasing::default(),
        ContrastAdaptiveSharpening {
            enabled: true,
            sharpening_strength: 0.45,
            denoise: false,
        },
        ShadowFilteringMethod::Gaussian,
        ScreenSpaceAmbientOcclusion {
            quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Low,
            radius: 0.80,
            constant_object_thickness: 0.28,
        },
        (
            Tonemapping::AgX,
            dusk_grading,
            Bloom {
                intensity: 0.075,
                low_frequency_boost: 0.45,
                low_frequency_boost_curvature: 0.85,
                prefilter: BloomPrefilter {
                    threshold: 1.15,
                    threshold_softness: 0.45,
                },
                ..Bloom::NATURAL
            },
            DistanceFog {
                color: Color::srgb(0.105, 0.112, 0.155),
                directional_light_color: Color::srgba(1.0, 0.72, 0.42, 0.56),
                directional_light_exponent: 16.0,
                falloff: FogFalloff::ExponentialSquared { density: 0.0072 },
            },
        ),
        rig,
        Transform::from_translation(cam_pos).looking_at(pivot, Vec3::Y),
    ));

    info!(
        target: "ashbound::camera",
        "Spawned MainCamera with optimized late-dusk Deferred filmic stack (HDR, AgX, ColorGrading, SSAO, TAA+CAS, DistanceFog)"
    );
}

/// Drops the lock and swings the camera behind the player after a respawn or rematch.
fn reset_camera_on_world_reset(
    mut resets: MessageReader<WorldResetMessage>,
    mut cam_q: Query<&mut CameraRig>,
) {
    let (Some(reset), Ok(mut rig)) = (resets.read().last(), cam_q.single_mut()) else {
        return;
    };
    *rig = CameraRig {
        yaw: reset.yaw,
        floor_y: reset.feet.y,
        desired_distance: rig.desired_distance,
        ..default()
    };
}

/// Acquires or releases the nearest [`LockOnTarget`] within [`LOCK_ON_ACQUIRE_RANGE`],
/// automatically breaking lock beyond [`LOCK_ON_BREAK_RANGE`] or recentering if none is in range.
fn update_lock_on_target(
    cutscene: Option<Res<BossCutsceneState>>,
    mut input: ResMut<PlayerInputState>,
    player_q: Query<&Transform, With<Player>>,
    targets_q: Query<(Entity, &Transform, &LockOnTarget)>,
    mut cam_q: Query<&mut CameraRig>,
) {
    let (Ok(player_tf), Ok(mut rig)) = (player_q.single(), cam_q.single_mut()) else {
        return;
    };

    if cutscene.as_deref().is_some_and(|c| c.active) {
        rig.locked_target = None;
        rig.yaw = 0.0;
        rig.pitch = 0.24;
        input.lock_on_just_pressed = false;
        return;
    }

    if let Some(locked) = rig.locked_target {
        match targets_q.get(locked) {
            Ok((_, tf, _)) => {
                if tf.translation.distance(player_tf.translation) > LOCK_ON_BREAK_RANGE {
                    info!(target: "ashbound::camera", "Lock-on broken (target out of range)");
                    rig.locked_target = None;
                }
            }
            Err(_) => {
                rig.locked_target = None;
            }
        }
    }

    if !input.lock_on_just_pressed {
        return;
    }

    if rig.locked_target.is_some() {
        rig.locked_target = None;
        info!(target: "ashbound::camera", "Lock-on disengaged");
        return;
    }

    let mut best: Option<(Entity, f32)> = None;
    for (entity, tf, _) in &targets_q {
        let dist = tf.translation.distance(player_tf.translation);
        if dist <= LOCK_ON_ACQUIRE_RANGE && best.is_none_or(|(_, best_d)| dist < best_d) {
            best = Some((entity, dist));
        }
    }

    if let Some((entity, dist)) = best {
        rig.locked_target = Some(entity);
        info!(
            target: "ashbound::camera",
            target = ?entity,
            distance_m = format_args!("{dist:.2}"),
            "Lock-on acquired"
        );
    } else {
        let forward = player_tf.forward().as_vec3();
        rig.yaw = (-forward.x).atan2(-forward.z);
        rig.pitch = 0.24;
        info!(target: "ashbound::camera", "No lock-on target in range; recentered camera");
    }

    input.lock_on_just_pressed = false;
}

type CameraPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (&'static Transform, &'static GroundState),
    (With<Player>, Without<CameraRig>, Without<BossVaelor>),
>;
type CameraBossQuery<'w, 's> =
    Query<'w, 's, &'static Transform, (With<BossVaelor>, Without<CameraRig>, Without<Player>)>;
type CameraLockTargetsQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static LockOnTarget,
        Option<&'static GroundState>,
    ),
    (Without<CameraRig>, Without<Player>),
>;

/// Bundled read-only actor queries for [`update_camera_rig`].
#[derive(SystemParam)]
struct CameraTargetQueries<'w, 's> {
    player_q: CameraPlayerQuery<'w, 's>,
    boss_q: CameraBossQuery<'w, 's>,
    targets_q: CameraLockTargetsQuery<'w, 's>,
}

#[derive(SystemParam)]
struct CameraReadContext<'w> {
    time: Res<'w, Time>,
    config: Option<Res<'w, RunConfig>>,
    cutscene: Option<Res<'w, BossCutsceneState>>,
}

/// Updates orbit or lock-on framing, publishes [`CameraBasis`], casts an Avian3D sphere probe
/// against `GameLayer::World` for instant spring-arm pullback, and applies trauma shake decay.
fn update_camera_rig(
    ctx: CameraReadContext,
    mut input: ResMut<PlayerInputState>,
    spatial_query: SpatialQuery,
    actors: CameraTargetQueries,
    mut basis: ResMut<CameraBasis>,
    mut cam_q: Query<(&mut Transform, &mut CameraRig)>,
    mut cached_probe: Local<Option<Collider>>,
) {
    let time = &ctx.time;
    let config = ctx.config.as_deref();
    let cutscene = ctx.cutscene.as_deref();
    let (Ok((player_tf, ground)), Ok((mut cam_tf, mut rig))) =
        (actors.player_q.single(), cam_q.single_mut())
    else {
        return;
    };

    // Optional visual inspection camera presets enabled only when `--inspect-view <preset>` is passed.
    if let Some(view) = config.and_then(|c| c.inspect_view.as_deref()) {
        let p_pos = player_tf.translation;
        let b_pos = actors
            .boss_q
            .single()
            .map(|t| t.translation)
            .unwrap_or(Vec3::new(0.0, 1.38, -7.0));
        match view {
            "player" => {
                // Full-body front 3/4 portrait showing Paladin face, open helmet, 5-fingered hands, battleaxe, shield, boots grounded on flagstones
                let focus = Vec3::new(p_pos.x, 0.98, p_pos.z);
                cam_tf.translation = Vec3::new(p_pos.x + 1.15, 1.32, p_pos.z - 2.65);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "player_face" => {
                // Crisp close-up of Paladin's human face, eyes, open helmet, chestplate, and right hand gripping battleaxe
                let focus = Vec3::new(p_pos.x + 0.05, 1.38, p_pos.z - 0.04);
                cam_tf.translation = Vec3::new(p_pos.x + 0.45, 1.48, p_pos.z - 1.25);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "boss" => {
                // Dramatic low-angle full-body front 3/4 portrait of towering Vaelor in dark-iron armor with massive greatsword
                let focus = Vec3::new(b_pos.x, 1.48, b_pos.z);
                cam_tf.translation = Vec3::new(b_pos.x - 1.85, 1.65, b_pos.z + 4.35);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "feet" => {
                // Low side-profile close-up inspecting boot grounding on y = 0.0 flagstones
                let focus = Vec3::new(p_pos.x, 0.30, p_pos.z);
                cam_tf.translation = Vec3::new(p_pos.x + 1.45, 0.32, p_pos.z - 0.35);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "duel" => {
                // Over-the-shoulder arena framing showing both Paladin in foreground and towering Vaelor advancing across the sanctuary
                let dir = (b_pos - p_pos).normalize_or_zero();
                let side = Vec3::new(-dir.z, 0.0, dir.x);
                cam_tf.translation = Vec3::new(p_pos.x, 1.75, p_pos.z) - dir * 3.8 + side * 2.1;
                cam_tf.look_at(
                    Vec3::new(b_pos.x, 1.55, b_pos.z * 0.55 + p_pos.z * 0.45),
                    Vec3::Y,
                );
                return;
            }
            "arena_wide" => {
                // Wide sanctuary establishing view inside the south aisle showing Paladin, Vaelor, pillars, braziers, North Cathedral Apse, and dusk sky
                cam_tf.translation = Vec3::new(2.4, 3.8, 15.6);
                cam_tf.look_at(Vec3::new(0.0, 2.3, -6.5), Vec3::Y);
                return;
            }
            "player_closeup" => {
                // Close-up 3/4 view of Paladin armor, helmet, face, shield, battleaxe, and grazing lighting
                let focus = Vec3::new(p_pos.x, 1.08, p_pos.z);
                cam_tf.translation = Vec3::new(p_pos.x + 1.15, 1.38, p_pos.z - 2.35);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "boss_closeup" => {
                // Dramatic low-angle 3/4 portrait of Vaelor in dark gothic iron with greatsword and apse behind
                let focus = Vec3::new(b_pos.x, 1.55, b_pos.z);
                cam_tf.translation = Vec3::new(b_pos.x - 1.95, 1.62, b_pos.z + 4.10);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "boss_phase3" => {
                // Dramatic low-angle 3/4 portrait of bare-chested dark-skinned Phase 3 Vaelor holding flaming reverse-grip greatsword
                let focus = Vec3::new(b_pos.x, 1.68, b_pos.z);
                cam_tf.translation = Vec3::new(b_pos.x - 1.95, 1.72, b_pos.z + 4.45);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "boss_phase3_hand" => {
                // Close-up of Vaelor's right hand & forearm inspecting reverse-grip greatsword alignment and zero clipping
                let focus = Vec3::new(b_pos.x - 0.65, 1.62, b_pos.z + 0.15);
                cam_tf.translation = Vec3::new(b_pos.x - 1.75, 1.68, b_pos.z + 1.85);
                cam_tf.look_at(focus, Vec3::Y);
                return;
            }
            "brazier_floor" => {
                // Low raking shot across cobblestones, wrought-iron brazier flames, pillar base, and wet reflections
                let b0 = crate::arena::brazier_positions()
                    .into_iter()
                    .next()
                    .unwrap_or(Vec3::new(4.3, 0.0, 11.8));
                let inward = Vec3::new(-b0.x, 0.0, -b0.z).normalize_or_zero();
                let side = Vec3::new(-inward.z, 0.0, inward.x);
                cam_tf.translation = b0 + inward * 4.8 + side * 2.4 + Vec3::Y * 1.45;
                cam_tf.look_at(b0 + Vec3::Y * 1.05 - inward * 1.2, Vec3::Y);
                return;
            }
            "fog_gate" => {
                // View looking south toward the Gothic pointed archway portal and swirling spectral ash-fog gate
                cam_tf.translation = Vec3::new(2.2, 2.8, 12.5);
                cam_tf.look_at(Vec3::new(0.0, 3.2, 22.0), Vec3::Y);
                return;
            }
            _ => {}
        }
    }

    let dt = time.delta_secs().min(0.1);
    rig.floor_y = follow_floor(rig.floor_y, ground.floor_y, dt);
    let pivot = Vec3::new(
        player_tf.translation.x,
        rig.floor_y + rig.pivot_height,
        player_tf.translation.z,
    );

    let look_target = if let Some(target_entity) = rig.locked_target
        && let Ok((target_tf, lock_info, target_ground)) = actors.targets_q.get(target_entity)
    {
        let aim_point = Vec3::new(
            target_tf.translation.x,
            target_ground.map_or(0.0, |g| g.floor_y) + lock_info.lock_height,
            target_tf.translation.z,
        );
        let (target_yaw, target_pitch) = compute_lock_on_yaw_pitch(pivot, aim_point);
        let smooth = (9.5 * dt).min(1.0);
        rig.yaw = lerp_angle(rig.yaw, target_yaw, smooth);
        rig.pitch = rig.pitch + (target_pitch - rig.pitch) * smooth;
        pivot.lerp(aim_point, 0.42)
    } else {
        let sens = 0.0085;
        rig.yaw -= input.camera_delta.x * sens;
        rig.pitch = clamp_pitch(rig.pitch + input.camera_delta.y * sens);
        pivot
    };

    input.consume_camera_latches();

    let (forward_xz, right_xz) = compute_horizontal_basis(rig.yaw);
    basis.forward_xz = forward_xz;
    basis.right_xz = right_xz;
    basis.yaw = rig.yaw;
    basis.pitch = rig.pitch;
    basis.locked_target = rig.locked_target;

    let offset = compute_orbit_offset(rig.yaw, rig.pitch, rig.desired_distance)
        + right_xz * rig.shoulder_offset_x;
    let ray_len = offset.length().max(0.01);
    let Ok(ray_dir) = Dir3::new(offset / ray_len) else {
        return;
    };

    let probe = cached_probe.get_or_insert_with(|| Collider::sphere(0.22));
    let filter = SpatialQueryFilter::from_mask([GameLayer::World]);
    let hit = spatial_query.cast_shape(
        probe,
        pivot,
        Quat::IDENTITY,
        ray_dir,
        &ShapeCastConfig::from_max_distance(ray_len),
        &filter,
    );

    let target_dist = compute_spring_arm_distance(ray_len, hit.map(|h| h.distance), 0.15, 1.1);
    if target_dist < rig.current_distance {
        rig.current_distance = target_dist;
    } else {
        rig.current_distance += (target_dist - rig.current_distance) * (7.0 * dt).min(1.0);
    }

    rig.trauma = (rig.trauma - 2.4 * dt).max(0.0);
    let shake = rig.trauma * rig.trauma;
    let t = time.elapsed_secs() * 47.0;
    let shake_offset = Vec3::new(
        (t * 1.13).sin() * 0.24 * shake,
        (t * 1.71).cos() * 0.18 * shake,
        0.0,
    );

    let final_pos = pivot + *ray_dir * rig.current_distance + shake_offset;
    let final_look = look_target + shake_offset * 0.35;

    // Choreographed Extended 4-Beat Phase 3 Cutscene Camera (12.8s):
    //   Beat 1 (0.0..5.2s): Slow intimate dolly-in facing Vaelor kneeling at BOSS_SPAWN_POS.
    //   Beat 2 (5.2..8.4s): Deliberate tight orbit around shoulders & sternum during armor rip.
    //   Beat 3 (8.4..11.4s): Dramatic low-angle pullback revealing dark-skinned colossus & reverse-grip sword ignition.
    //   Beat 4 (11.4..12.8s): Smooth cubic blend directly back behind the Player at PLAYER_SPAWN_POS.
    //   NOTE: Vaelor faces +Z (toward the Player at z=+12m), so during Beats 1-3 the camera sits
    //   at z=-3.6..-0.8 looking -Z toward the North Cathedral Apse — placing the Player 13-16m
    //   BEHIND the camera (100% out of frame).
    if let Some(cs) = cutscene
        && cs.active
        && let Ok(boss_tf) = actors.boss_q.single()
    {
        basis.locked_target = None;
        let b_pos = boss_tf.translation;
        let b_fwd = Vec3::new(boss_tf.forward().x, 0.0, boss_tf.forward().z)
            .try_normalize()
            .unwrap_or(Vec3::Z);
        let b_right = Vec3::new(-b_fwd.z, 0.0, b_fwd.x);
        let e = cs.elapsed;

        let smooth = |x: f32| {
            let u = x.clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        };
        let ground = Vec3::new(b_pos.x, 0.0, b_pos.z);
        let (cine_pos, cine_look) = if e < PHASE3_CUTSCENE_BEAT1_END_S {
            // KneelDialogue: slow, brooding low-angle push-in as Vaelor collapses and speaks.
            let s = smooth(e / PHASE3_CUTSCENE_BEAT1_END_S);
            let dist = 3.70 - 0.65 * s;
            let side = 0.78 - 0.28 * s;
            let cam_p = ground + b_fwd * dist + b_right * side + Vec3::Y * (1.32 - 0.20 * s);
            let look_p = Vec3::new(b_pos.x, 1.48 - 0.26 * s, b_pos.z);
            (cam_p, look_p)
        } else if e < PHASE3_CUTSCENE_RIP_LEFT_S {
            // SwordPlant: crisp dynamic dip toward the flagstones as the blade slams down.
            let u = (e - PHASE3_CUTSCENE_SWORD_PLANT_S)
                / (PHASE3_CUTSCENE_RIP_LEFT_S - PHASE3_CUTSCENE_SWORD_PLANT_S);
            let impact_u = SWORD_PLANT_IMPACT_FRAC;
            let raise = smooth(u / impact_u);
            let dip = smooth((u - impact_u) / 0.18) * (1.0 - 0.45 * smooth((u - 0.65) / 0.35));
            let dist = 3.05 - 0.15 * raise - 0.30 * dip;
            let cam_p = ground
                + b_fwd * dist
                + b_right * 0.50
                + Vec3::Y * (1.12 + 0.12 * raise - 0.40 * dip);
            let look_p = Vec3::new(b_pos.x, 1.24 + 0.50 * raise - 0.78 * dip, b_pos.z)
                + b_fwd * (0.95 * dip);
            (cam_p, look_p)
        } else if e < PHASE3_CUTSCENE_ASCENSION_S {
            // Rip beats: tight, aggressive orbit around shoulders and chest; planted blade
            // silhouette stays in the lower foreground.
            let u = ((e - PHASE3_CUTSCENE_RIP_LEFT_S)
                / (PHASE3_CUTSCENE_ASCENSION_S - PHASE3_CUTSCENE_RIP_LEFT_S))
                .clamp(0.0, 1.0);
            let orbit = -0.52 + 1.12 * u;
            let rad = 2.55 + 0.25 * (u * std::f32::consts::PI).sin();
            let dir = (b_fwd * orbit.cos() + b_right * orbit.sin()).normalize_or_zero();
            let cam_p = ground + dir * rad + Vec3::Y * (1.38 + 0.22 * u);
            let look_p = Vec3::new(b_pos.x, 1.46 + 0.16 * u, b_pos.z);
            (cam_p, look_p)
        } else if e < PHASE3_CUTSCENE_SWORD_PULL_S {
            // MuscularAscension: dramatic low-angle crane-up and slight pullback on the colossus.
            let u = ((e - PHASE3_CUTSCENE_ASCENSION_S)
                / (PHASE3_CUTSCENE_SWORD_PULL_S - PHASE3_CUTSCENE_ASCENSION_S))
                .clamp(0.0, 1.0);
            let s = smooth(u);
            let orbit = 0.60 * (1.0 - s) + 0.10 * s;
            let rad = 3.00 + 1.30 * s;
            let dir = (b_fwd * orbit.cos() + b_right * orbit.sin()).normalize_or_zero();
            let cam_p = ground + dir * rad + Vec3::Y * (0.55 + 0.75 * s);
            let look_p = Vec3::new(b_pos.x, 1.70 + 0.70 * s, b_pos.z);
            (cam_p, look_p)
        } else {
            // SwordPullAndIgnite (and the held shot of CameraReturn): tight on the buried hilt and
            // gripping hand, then a sweeping heroic pullback as the blade is wrenched free.
            let u = ((e - PHASE3_CUTSCENE_SWORD_PULL_S)
                / (PHASE3_CUTSCENE_CAMERA_RETURN_S - PHASE3_CUTSCENE_SWORD_PULL_S))
                .clamp(0.0, 1.0);
            let extract_u = SWORD_PULL_EXTRACT_FRAC;
            let sweep = smooth((u - (extract_u - 0.10)) / 0.55);
            let tight = 1.0 - sweep;
            let orbit = 0.45 * tight - 0.30 * sweep;
            let rad = 2.45 * tight + 6.10 * sweep;
            let dir = (b_fwd * orbit.cos() + b_right * orbit.sin()).normalize_or_zero();
            let cam_p = ground + dir * rad + Vec3::Y * (1.30 * tight + 1.05 * sweep);
            let hilt = ground + b_fwd * 0.95 + Vec3::Y * 1.35;
            let colossus = Vec3::new(b_pos.x, 2.25, b_pos.z);
            let look_p = hilt.lerp(colossus, sweep);
            (cam_p, look_p)
        };

        // Clamp cinematic camera cleanly inside arena walls so pillars/walls never clip
        let mut clamped_pos = cine_pos;
        let horiz = Vec2::new(clamped_pos.x, clamped_pos.z);
        if horiz.length() > 19.5 {
            let c = horiz.normalize() * 19.5;
            clamped_pos.x = c.x;
            clamped_pos.z = c.y;
        }
        clamped_pos += shake_offset;

        let blend_back = if e >= PHASE3_CUTSCENE_CAMERA_RETURN_S {
            let u = ((e - PHASE3_CUTSCENE_CAMERA_RETURN_S)
                / (cs.duration - PHASE3_CUTSCENE_CAMERA_RETURN_S).max(0.01))
            .clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        } else {
            0.0
        };
        cam_tf.translation = clamped_pos.lerp(final_pos, blend_back);
        cam_tf.look_at(
            (cine_look + shake_offset * 0.35).lerp(final_look, blend_back),
            Vec3::Y,
        );
        return;
    }

    cam_tf.translation = final_pos;
    cam_tf.look_at(final_look, Vec3::Y);
}

/// Adds camera trauma shake in response to melee impacts, parries, ripostes, and Phase 3 cutscene beats.
fn apply_camera_combat_trauma(
    mut dmg_reader: MessageReader<DamageAppliedMessage>,
    mut parry_reader: MessageReader<ParrySuccessMessage>,
    mut riposte_reader: MessageReader<RiposteImpactMessage>,
    mut riposte_pullout_reader: MessageReader<RipostePulloutMessage>,
    mut cutscene_beat_reader: MessageReader<BossCutsceneBeatMessage>,
    mut cutscene_sword_reader: MessageReader<BossCutsceneSwordMessage>,
    mut cam_q: Query<&mut CameraRig>,
) {
    let Ok(mut rig) = cam_q.single_mut() else {
        return;
    };

    for msg in dmg_reader.read() {
        let bump = if msg.damage >= 300.0 { 0.58 } else { 0.32 };
        rig.trauma = (rig.trauma + bump).min(1.0);
    }
    for _ in parry_reader.read() {
        rig.trauma = (rig.trauma + 0.55).min(1.0);
    }
    for _ in riposte_reader.read() {
        rig.trauma = (rig.trauma + 0.72).min(1.0);
    }
    for _ in riposte_pullout_reader.read() {
        rig.trauma = (rig.trauma + 0.42).min(1.0);
    }
    for ev in cutscene_beat_reader.read() {
        let bump = match ev.beat {
            BossCutsceneBeat::RipLeftPauldron | BossCutsceneBeat::RipRightPauldron => 0.38,
            BossCutsceneBeat::RipCuirass => 0.58,
            BossCutsceneBeat::MuscularAscension => 0.78,
            _ => 0.0,
        };
        if bump > 0.0 {
            rig.trauma = (rig.trauma + bump).min(1.0);
        }
    }
    for ev in cutscene_sword_reader.read() {
        let bump = match ev.event {
            CutsceneSwordEvent::PlantImpact => 0.68,
            CutsceneSwordEvent::Extraction => 0.95,
        };
        rig.trauma = (rig.trauma + bump).min(1.0);
    }
}
