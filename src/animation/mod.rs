pub mod boss_moves;
pub mod clips;
mod fallback_rig;
pub mod gltf_rig;
pub mod locomotion;
pub mod meshes;
pub mod planted_sword;
pub mod pose;

use bevy::prelude::*;

pub use crate::animation::fallback_rig::ArticulatedRig;
use crate::animation::fallback_rig::{animate_articulated_rigs, spawn_articulated_rigs};
pub use crate::animation::gltf_rig::{
    BOSS_PHASE3_GLB_ASSET, BoneRestPose, BossPhase3GltfRig, BossSwordEmberLight, FingerBoneControl,
    GltfHumanoidRig, HumanoidBones, LimbNeutralOffsets, OptionalGltfModels, build_humanoid_bones,
    compute_limb_neutral_offsets, compute_weapon_socket_rotation, polish_named_standard_material,
    resolve_bone_by_aliases, set_material_emissive_if_changed,
};
use crate::animation::gltf_rig::{
    animate_gltf_humanoid_rigs, attach_loaded_glbs, check_optional_glbs,
    finalize_spawned_gltf_rigs, harvest_weapon_materials, update_boss_sword_ember_light,
};
pub use crate::animation::locomotion::{
    BOSS_PHASE3_LEG_LENGTH_M, BOSS_PHASE12_LEG_LENGTH_M, EvaluatedLocomotionPose,
    LocomotionAnimState, PLAYER_LEG_LENGTH_M, blend_evaluated_poses, evaluate_locomotion_pose,
    locomotion_pose_distance, sample_periodic_curve,
};
pub use crate::animation::pose::{
    EvaluatedCombatPose, RIG_FLOOR_CLEARANCE, compute_grounded_root_y_offset,
    evaluate_combatant_pose, evaluate_combatant_pose_with_locomotion,
};
use crate::boss::BossVaelor;
use crate::combat::CameraBasis;
use crate::combat::state::ActionState;
use crate::enemy::EnemyBody;
use crate::enemy::mob::{Mob, MobMode};
use crate::player::{Player, PlayerLocomotion};

/// Dual Animation Plugin:
/// - Loads rigged humanoid `.glb` characters (`player.glb`, `boss.glb`) plus bone-socketed weapons
///   (`paladin_axe.glb`, `paladin_shield.glb`, `vaelor_greatsword.glb`), driving all 53 humanoid
///   bones + 5-finger grip curls directly from the deterministic combat pose evaluator (or embedded
///   glTF `AnimationGraph` clips when present).
/// - Maintains visual-only per-entity [`LocomotionAnimState`] for phase-integrated, 8-way
///   directional biomechanical human & boss walking/running animation.
/// - Keeps the procedural `ArticulatedRig` fallback intact only for environments where `.glb` files
///   are absent (`AGENTS.md` §1.3).
pub struct AnimationPlugin;

impl Plugin for AnimationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<OptionalGltfModels>()
            .add_systems(
                PostStartup,
                (
                    check_optional_glbs,
                    spawn_articulated_rigs,
                    attach_locomotion_anim_states,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    attach_loaded_glbs,
                    finalize_spawned_gltf_rigs,
                    harvest_weapon_materials,
                    sync_locomotion_anim_states,
                    clips::hold_inspected_pose,
                    clips::attach_clip_drivers,
                    clips::drive_clips,
                    animate_gltf_humanoid_rigs,
                    animate_articulated_rigs,
                    update_boss_sword_ember_light,
                )
                    .chain(),
            )
            .add_systems(
                Update,
                (
                    planted_sword::spawn_planted_cutscene_greatsword,
                    planted_sword::sync_planted_cutscene_greatsword,
                )
                    .chain(),
            );
    }
}

type MissingLocomotionQuery<'w, 's> = Query<
    'w,
    's,
    Entity,
    (
        Or<(With<Player>, With<EnemyBody>)>,
        Without<LocomotionAnimState>,
    ),
>;

type LocomotionUpdateQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut LocomotionAnimState,
        &'static Transform,
        &'static ActionState,
        Option<&'static PlayerLocomotion>,
        Option<&'static BossVaelor>,
        Option<&'static EnemyBody>,
        Option<&'static Mob>,
    ),
>;

/// Attaches [`LocomotionAnimState`] to Player & Boss entities right after startup spawning.
fn attach_locomotion_anim_states(mut commands: Commands, missing_q: MissingLocomotionQuery) {
    for entity in &missing_q {
        commands
            .entity(entity)
            .insert(LocomotionAnimState::default());
    }
}

/// Visual-only system attaching and stepping [`LocomotionAnimState`] for Player & Boss entities
/// inside `Update` (strictly outside `HeadlessSimPlugin` / `FixedUpdate`).
fn sync_locomotion_anim_states(
    mut commands: Commands,
    time: Res<Time>,
    basis: Option<Res<CameraBasis>>,
    missing_q: MissingLocomotionQuery,
    player_pos_q: Query<&Transform, (With<Player>, Without<BossVaelor>)>,
    enemy_pos_q: Query<&Transform, (With<EnemyBody>, Without<Player>)>,
    mut loco_q: LocomotionUpdateQuery,
) {
    for entity in &missing_q {
        commands
            .entity(entity)
            .insert(LocomotionAnimState::default());
    }

    let dt = time.delta_secs();
    let player_pos = player_pos_q.single().ok().map(|t| t.translation);
    let locked_pos = basis
        .and_then(|b| b.locked_target)
        .and_then(|e| enemy_pos_q.get(e).ok())
        .map(|t| t.translation);

    for (mut loco, tf, state, p_loco, b_loco, body, mob) in &mut loco_q {
        let is_boss = b_loco.is_some();
        let boss_phase = b_loco.map(|b| b.phase).unwrap_or(1);
        let (world_vel, facing_yaw) = if let Some(pl) = p_loco {
            (pl.velocity, pl.facing_yaw)
        } else if let Some(body) = body {
            (body.velocity, body.facing_yaw)
        } else {
            (Vec3::ZERO, 0.0)
        };

        let watching_player = is_boss || mob.is_some_and(|m| m.mode == MobMode::Chase);
        let look_target_pos = if watching_player {
            player_pos
        } else if p_loco.is_some() {
            locked_pos
        } else {
            None
        };

        let look_target_local_yaw = if let Some(target_pos) = look_target_pos {
            let mut to_target = target_pos - tf.translation;
            to_target.y = 0.0;
            if to_target.length_squared() > 0.04 {
                let fwd = Vec3::new(-facing_yaw.sin(), 0.0, -facing_yaw.cos());
                let right = Vec3::new(facing_yaw.cos(), 0.0, -facing_yaw.sin());
                // Character-space `+Y` rotation turns head left (`-X`), `-Y` turns right (`+X`).
                -to_target.dot(right).atan2(to_target.dot(fwd))
            } else {
                0.0
            }
        } else {
            (-loco.smooth_yaw_rate * 0.08).clamp(-0.32, 0.32)
        };

        let in_locomotion = matches!(state, ActionState::Locomotion);
        loco.step(
            dt,
            world_vel,
            facing_yaw,
            is_boss,
            boss_phase,
            in_locomotion,
            look_target_local_yaw,
        );
    }
}
