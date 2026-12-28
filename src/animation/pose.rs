use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::prelude::*;

use crate::animation::boss_moves::evaluate_boss_attack_pose;
use crate::animation::locomotion::{LocomotionAnimState, evaluate_locomotion_pose};
use crate::combat::state::{
    ActionState, AttackId, CombatConfig, HitReaction, MoveTable, PHASE3_CUTSCENE_ASCENSION_S,
    PHASE3_CUTSCENE_BEAT1_END_S, PHASE3_CUTSCENE_CAMERA_RETURN_S, PHASE3_CUTSCENE_RIP_CUIRASS_S,
    PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_RIP_RIGHT_S, PHASE3_CUTSCENE_SWORD_PLANT_S,
    PHASE3_CUTSCENE_SWORD_PULL_S, PHASE3_SWORD_EXTRACT_S, PHASE3_SWORD_PLANT_IMPACT_S,
};

/// Full evaluated combat pose and reactive PBR emissive state shared 1:1 between
/// the rigged glTF humanoid characters (`GltfHumanoidRig`) and the procedural fallback rig.
#[derive(Debug, Clone, Copy)]
pub struct EvaluatedCombatPose {
    pub root_offset: Vec3,
    pub root_rot: Quat,
    pub pelvis_rot: Quat,
    pub torso_rot: Quat,
    pub spine_lower_rot: Option<Quat>,
    pub spine_mid_rot: Option<Quat>,
    pub spine_upper_rot: Option<Quat>,
    pub head_rot: Quat,
    pub cape_rot: Quat,
    pub clavicle_l_rot: Quat,
    pub clavicle_r_rot: Quat,
    pub right_arm_rot: Quat,
    pub right_forearm_rot: Quat,
    pub weapon_rot: Quat,
    pub left_arm_rot: Quat,
    pub left_forearm_rot: Quat,
    pub left_hand_rot: Quat,
    pub left_leg_rot: Quat,
    pub left_shin_rot: Quat,
    pub left_foot_rot: Option<Quat>,
    pub right_leg_rot: Quat,
    pub right_shin_rot: Quat,
    pub right_foot_rot: Option<Quat>,
    pub eye_boost: f32,
    pub armor_emissive: LinearRgba,
    pub weapon_emissive: LinearRgba,
    pub ember_core_emissive: LinearRgba,
    pub shield_emissive: LinearRgba,
}

/// Smoothstep ease curve for crisp weapon release arcs and deliberate recovery returns.
pub(crate) fn smoothstep(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Explosive whip-release curve accelerating rapidly through the strike arc for heavy blade momentum.
pub(crate) fn strike_whip_curve(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    1.0 - (1.0 - u).powi(3)
}

/// Delayed heavy impact recovery holding the planted follow-through pose for `hold_frac`
/// of recovery before smoothly rising back into guard stance.
pub(crate) fn heavy_recovery_curve(t: f32, hold_frac: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    if u < hold_frac {
        0.0
    } else {
        smoothstep((u - hold_frac) / (1.0 - hold_frac).max(0.01))
    }
}

/// Analytical ground-clearance height (in rig-local units) keeping boot soles cleanly on top of
/// the sanctuary flagstones without clipping through `y = 0.0` or flush floor inlays.
pub const RIG_FLOOR_CLEARANCE: f32 = 0.016;

/// Computes the exact rig-local `root_offset.y` so neither feet, knees, torso, nor helm ever
/// penetrate below the floor (`y = 0.0`).
///
/// When `snap_to_floor` is `true` (idle/walk/run/parry/heal), plants the lowest boot contact point
/// directly at [`RIG_FLOOR_CLEARANCE`] so feet neither clip nor hover. Otherwise clamps upward only
/// when any foot/knee/body point would cross beneath the floor, preserving intentional jumps/hops.
#[allow(clippy::too_many_arguments)]
pub fn compute_grounded_root_y_offset(
    requested_y: f32,
    root_rot: Quat,
    torso_rot: Quat,
    left_leg_rot: Quat,
    left_shin_rot: Quat,
    right_leg_rot: Quat,
    right_shin_rot: Quat,
    snap_to_floor: bool,
) -> f32 {
    let hip_l = Vec3::new(-0.125, 0.90, 0.0);
    let hip_r = Vec3::new(0.125, 0.90, 0.0);
    let knee_local = Vec3::new(0.0, -0.44, 0.0);
    let boot_samples = [
        Vec3::new(0.0, -0.46, 0.08),  // heel
        Vec3::new(0.0, -0.46, -0.05), // mid-sole
        Vec3::new(0.0, -0.46, -0.21), // pointed sabaton toe
    ];

    let mut min_foot_y = f32::INFINITY;
    for (hip, leg_r, shin_r) in [
        (hip_l, left_leg_rot, left_shin_rot),
        (hip_r, right_leg_rot, right_shin_rot),
    ] {
        for boot_pt in boot_samples {
            let p = root_rot * (hip + leg_r * (knee_local + shin_r * boot_pt));
            min_foot_y = min_foot_y.min(p.y);
        }
    }

    let mut min_body_y = min_foot_y;
    for (hip, leg_r) in [(hip_l, left_leg_rot), (hip_r, right_leg_rot)] {
        let knee_guard = root_rot * (hip + leg_r * Vec3::new(0.0, -0.515, -0.05));
        min_body_y = min_body_y.min(knee_guard.y);
    }

    let torso_pivot = Vec3::new(0.0, 0.90, 0.0);
    for local_pt in [
        Vec3::new(0.0, 0.02, 0.14),
        Vec3::new(0.0, 0.02, -0.14),
        Vec3::new(-0.24, 0.54, 0.15),
        Vec3::new(0.24, 0.54, 0.15),
        Vec3::new(0.0, 0.50, -0.17),
        Vec3::new(0.0, 0.96, 0.0),
    ] {
        let p = root_rot * (torso_pivot + torso_rot * local_pt);
        min_body_y = min_body_y.min(p.y);
    }

    if snap_to_floor {
        let target = RIG_FLOOR_CLEARANCE - min_foot_y;
        target.max(RIG_FLOOR_CLEARANCE - min_body_y)
    } else {
        requested_y.max(RIG_FLOOR_CLEARANCE - min_body_y)
    }
}

/// Linearly interpolates between `a` and `b` by clamped factor `t`.
pub(crate) fn lerpf(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

/// Evaluates the complete Souls-like combat pose, grounding offset, directional hit-flinch,
/// and reactive PBR emissive state for any combatant (`GltfHumanoidRig` or fallback `ArticulatedRig`)
/// using a stateless synthetic locomotion state derived from `(t, speed)`.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_combatant_pose(
    t: f32,
    is_boss: bool,
    boss_phase: u8,
    attack_strafe: f32,
    speed: f32,
    state: &ActionState,
    hit_react_opt: Option<&HitReaction>,
    cfg: &CombatConfig,
    moves: &MoveTable,
) -> EvaluatedCombatPose {
    let synthetic = LocomotionAnimState::synthetic_from_time(t, speed, is_boss, boss_phase);
    evaluate_combatant_pose_with_locomotion(
        t,
        is_boss,
        boss_phase,
        attack_strafe,
        &synthetic,
        state,
        hit_react_opt,
        cfg,
        moves,
    )
}

/// Evaluates the complete Souls-like combat pose using a persistent per-entity
/// [`LocomotionAnimState`] for continuous phase-integrated, 8-way directional, full-skeleton
/// biomechanical walking & running kinematics.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_combatant_pose_with_locomotion(
    t: f32,
    is_boss: bool,
    boss_phase: u8,
    attack_strafe: f32,
    loco: &LocomotionAnimState,
    state: &ActionState,
    hit_react_opt: Option<&HitReaction>,
    cfg: &CombatConfig,
    moves: &MoveTable,
) -> EvaluatedCombatPose {
    let mut root_rot = Quat::IDENTITY;
    let mut root_offset = Vec3::ZERO;
    let mut pelvis_rot = Quat::IDENTITY;
    let mut torso_rot = Quat::from_euler(EulerRot::XYZ, -0.05, 0.14, 0.0);
    let mut spine_lower_rot: Option<Quat> = None;
    let mut spine_mid_rot: Option<Quat> = None;
    let mut spine_upper_rot: Option<Quat> = None;
    let mut head_rot = Quat::from_rotation_y(-0.14);
    let mut cape_rot = Quat::from_rotation_x(0.08 + (t * 2.1).sin() * 0.03);
    let mut clavicle_l_rot = Quat::IDENTITY;
    let mut clavicle_r_rot = Quat::IDENTITY;
    let right_arm_rot;
    let mut right_forearm_rot = Quat::from_euler(EulerRot::XYZ, 0.48, 0.0, 0.0);
    let mut weapon_rot = Quat::IDENTITY;
    let left_arm_rot;
    let mut left_forearm_rot = Quat::from_euler(EulerRot::XYZ, 0.72, -0.35, 0.0);
    let mut left_hand_rot = Quat::IDENTITY;
    let mut left_leg_rot = Quat::from_rotation_x(0.06);
    let mut left_shin_rot = Quat::from_rotation_x(-0.12);
    let mut left_foot_rot: Option<Quat> = None;
    let mut right_leg_rot = Quat::from_rotation_x(-0.06);
    let mut right_shin_rot = Quat::from_rotation_x(-0.10);
    let mut right_foot_rot: Option<Quat> = None;
    let mut eye_boost = 1.0_f32;

    let p3_flicker = 0.88 + 0.16 * (t * 27.0).sin().abs() + 0.08 * (t * 43.0 + 0.5).cos().abs();
    let mut weapon_emissive = if is_boss && boss_phase >= 3 {
        LinearRgba::new(3.4 * p3_flicker, 1.05 * p3_flicker, 0.16 * p3_flicker, 1.0)
    } else if is_boss && boss_phase >= 2 {
        LinearRgba::new(2.2, 0.65, 0.12, 1.0)
    } else {
        LinearRgba::BLACK
    };
    let mut ember_core_emissive = if is_boss && boss_phase >= 3 {
        LinearRgba::new(22.0 * p3_flicker, 8.8 * p3_flicker, 1.6 * p3_flicker, 1.0)
    } else if is_boss && boss_phase >= 2 {
        LinearRgba::new(11.0, 3.2, 0.45, 1.0)
    } else if is_boss {
        // Subtle ominous smoldering blood-ember vein along Vaelor's blackened greatsword even in Phase 1
        LinearRgba::new(2.2, 0.32, 0.05, 1.0)
    } else {
        LinearRgba::BLACK
    };
    let mut shield_emissive = LinearRgba::BLACK;
    let mut armor_emissive = LinearRgba::BLACK;

    match *state {
        ActionState::Locomotion => {
            let gait = evaluate_locomotion_pose(t, is_boss, boss_phase, loco);
            root_offset = gait.root_offset;
            pelvis_rot = gait.pelvis_rot;
            torso_rot = gait.torso_rot;
            spine_lower_rot = Some(gait.spine_lower_rot);
            spine_mid_rot = Some(gait.spine_mid_rot);
            spine_upper_rot = Some(gait.spine_upper_rot);
            head_rot = gait.head_rot;
            cape_rot = gait.cape_rot;
            clavicle_l_rot = gait.clavicle_l_rot;
            clavicle_r_rot = gait.clavicle_r_rot;
            right_arm_rot = gait.right_arm_rot;
            right_forearm_rot = gait.right_forearm_rot;
            weapon_rot = gait.weapon_rot;
            left_arm_rot = gait.left_arm_rot;
            left_forearm_rot = gait.left_forearm_rot;
            left_hand_rot = gait.left_hand_rot;
            left_leg_rot = gait.left_leg_rot;
            left_shin_rot = gait.left_shin_rot;
            left_foot_rot = Some(gait.left_foot_rot);
            right_leg_rot = gait.right_leg_rot;
            right_shin_rot = gait.right_shin_rot;
            right_foot_rot = Some(gait.right_foot_rot);
        }
        ActionState::Attack {
            move_id, elapsed, ..
        } => {
            let def = moves.get(move_id);
            if is_boss && move_id.is_boss_move() {
                let sample =
                    evaluate_boss_attack_pose(move_id, elapsed, def, boss_phase, attack_strafe);
                root_offset = sample.pose.root_offset;
                root_rot = sample.pose.root_rot;
                torso_rot = sample.pose.torso_rot;
                head_rot = sample.pose.head_rot;
                cape_rot = sample.pose.cape_rot;
                right_arm_rot = sample.pose.right_arm_rot;
                right_forearm_rot = sample.pose.right_forearm_rot;
                weapon_rot = sample.pose.weapon_rot;
                left_arm_rot = sample.pose.left_arm_rot;
                left_forearm_rot = sample.pose.left_forearm_rot;
                left_leg_rot = sample.pose.left_leg_rot;
                left_shin_rot = sample.pose.left_shin_rot;
                right_leg_rot = sample.pose.right_leg_rot;
                right_shin_rot = sample.pose.right_shin_rot;
                ember_core_emissive = sample.ember_emissive;
                weapon_emissive = sample.weapon_emissive;
                eye_boost = sample.eye_boost;
            } else {
                let windup_raw = (elapsed / def.active_start.max(0.01)).clamp(0.0, 1.0);
                let windup = smoothstep(windup_raw);
                let active_raw = ((elapsed - def.active_start)
                    / (def.active_end - def.active_start).max(0.01))
                .clamp(0.0, 1.0);
                let active = strike_whip_curve(active_raw);
                let recovery_raw = ((elapsed - def.active_end)
                    / (def.total_duration - def.active_end).max(0.01))
                .clamp(0.0, 1.0);
                let recovery = smoothstep(recovery_raw);

                // Mob moves reuse the human swings, retimed by their own frame data.
                match move_id {
                    AttackId::Light1 | AttackId::HollowSlash => {
                        let (
                            torso_yaw,
                            torso_pitch,
                            torso_roll,
                            arm_x,
                            arm_y,
                            arm_z,
                            elbow,
                            step_z,
                            dip,
                        ) = if elapsed < def.active_start {
                            (
                                lerpf(0.14, -1.05, windup),
                                lerpf(-0.04, 0.14, windup),
                                lerpf(0.0, -0.16, windup),
                                lerpf(0.24, 1.28, windup),
                                lerpf(-0.10, -0.82, windup),
                                lerpf(-0.18, -1.18, windup),
                                lerpf(0.50, 0.88, windup),
                                lerpf(0.0, 0.12, windup),
                                lerpf(0.0, -0.10, windup),
                            )
                        } else if elapsed <= def.active_end {
                            (
                                lerpf(-1.05, 1.12, active),
                                lerpf(0.14, -0.34, active),
                                lerpf(-0.16, 0.20, active),
                                lerpf(1.28, 0.84, active),
                                lerpf(-0.82, 0.96, active),
                                lerpf(-1.18, -0.92, active),
                                lerpf(0.88, 0.10, active),
                                lerpf(0.12, -0.22, active),
                                lerpf(-0.10, -0.16, active),
                            )
                        } else {
                            (
                                lerpf(1.12, 0.14, recovery),
                                lerpf(-0.34, -0.04, recovery),
                                lerpf(0.20, 0.0, recovery),
                                lerpf(0.84, 0.24, recovery),
                                lerpf(0.96, -0.10, recovery),
                                lerpf(-0.92, -0.18, recovery),
                                lerpf(0.10, 0.50, recovery),
                                lerpf(-0.22, 0.0, recovery),
                                lerpf(-0.16, 0.0, recovery),
                            )
                        };

                        root_offset = Vec3::new(0.0, dip, step_z);
                        torso_rot =
                            Quat::from_euler(EulerRot::YXZ, torso_yaw, torso_pitch, torso_roll);
                        head_rot = Quat::from_euler(
                            EulerRot::YXZ,
                            -torso_yaw * 0.72,
                            -torso_pitch * 0.55,
                            0.0,
                        );
                        right_arm_rot = Quat::from_euler(EulerRot::YXZ, arm_y, arm_x, arm_z);
                        right_forearm_rot = Quat::from_rotation_x(elbow);
                        left_arm_rot = Quat::from_euler(
                            EulerRot::XYZ,
                            0.38 - torso_yaw * 0.18,
                            0.42 - torso_yaw * 0.45,
                            0.35 + active * 0.35 * (1.0 - recovery),
                        );
                        left_forearm_rot = Quat::from_rotation_x(0.82 - active * 0.28);
                        left_leg_rot = Quat::from_rotation_x(0.45 - step_z * 1.4);
                        left_shin_rot = Quat::from_rotation_x(-0.58 + dip * 1.8);
                        right_leg_rot = Quat::from_rotation_x(-0.42 + step_z * 1.4);
                        right_shin_rot = Quat::from_rotation_x(-0.36 + dip * 1.4);
                        cape_rot = Quat::from_euler(
                            EulerRot::XYZ,
                            0.28 + active * 0.55 * (1.0 - recovery),
                            -torso_yaw * 0.32,
                            0.0,
                        );
                    }
                    AttackId::Light2 => {
                        let (
                            torso_yaw,
                            torso_pitch,
                            torso_roll,
                            arm_x,
                            arm_y,
                            arm_z,
                            elbow,
                            step_z,
                            dip,
                        ) = if elapsed < def.active_start {
                            (
                                lerpf(0.14, 1.10, windup),
                                lerpf(-0.04, -0.20, windup),
                                lerpf(0.0, 0.18, windup),
                                lerpf(0.24, 0.65, windup),
                                lerpf(-0.10, 0.98, windup),
                                lerpf(-0.18, 0.86, windup),
                                lerpf(0.50, 0.92, windup),
                                lerpf(0.0, 0.10, windup),
                                lerpf(0.0, -0.15, windup),
                            )
                        } else if elapsed <= def.active_end {
                            (
                                lerpf(1.10, -1.08, active),
                                lerpf(-0.20, 0.12, active),
                                lerpf(0.18, -0.22, active),
                                lerpf(0.65, 1.24, active),
                                lerpf(0.98, -0.96, active),
                                lerpf(0.86, 1.05, active),
                                lerpf(0.92, 0.10, active),
                                lerpf(0.10, -0.22, active),
                                lerpf(-0.15, -0.05, active),
                            )
                        } else {
                            (
                                lerpf(-1.08, 0.14, recovery),
                                lerpf(0.12, -0.04, recovery),
                                lerpf(-0.22, 0.0, recovery),
                                lerpf(1.24, 0.24, recovery),
                                lerpf(-0.96, -0.10, recovery),
                                lerpf(1.05, -0.18, recovery),
                                lerpf(0.10, 0.50, recovery),
                                lerpf(-0.22, 0.0, recovery),
                                lerpf(-0.05, 0.0, recovery),
                            )
                        };

                        root_offset = Vec3::new(0.0, dip, step_z);
                        torso_rot =
                            Quat::from_euler(EulerRot::YXZ, torso_yaw, torso_pitch, torso_roll);
                        head_rot = Quat::from_euler(
                            EulerRot::YXZ,
                            -torso_yaw * 0.72,
                            -torso_pitch * 0.55,
                            0.0,
                        );
                        right_arm_rot = Quat::from_euler(EulerRot::YXZ, arm_y, arm_x, arm_z);
                        right_forearm_rot = Quat::from_rotation_x(elbow);
                        left_arm_rot = Quat::from_euler(
                            EulerRot::XYZ,
                            0.35 + active * 0.25 * (1.0 - recovery),
                            0.25 - torso_yaw * 0.35,
                            0.42,
                        );
                        left_forearm_rot = Quat::from_rotation_x(0.75);
                        right_leg_rot = Quat::from_rotation_x(0.45 - step_z * 1.3);
                        right_shin_rot = Quat::from_rotation_x(-0.55 + dip * 1.6);
                        left_leg_rot = Quat::from_rotation_x(-0.40 + step_z * 1.3);
                        left_shin_rot = Quat::from_rotation_x(-0.34 + dip * 1.4);
                        cape_rot = Quat::from_euler(
                            EulerRot::XYZ,
                            0.26 + active * 0.52 * (1.0 - recovery),
                            -torso_yaw * 0.30,
                            0.0,
                        );
                    }
                    AttackId::Light3 => {
                        let (spin_root, torso_pitch, arm_x, arm_z, elbow, dip) =
                            if elapsed < def.active_start {
                                (
                                    lerpf(0.0, -1.25, windup),
                                    lerpf(-0.05, -0.26, windup),
                                    lerpf(0.24, 1.08, windup),
                                    lerpf(-0.18, -1.22, windup),
                                    lerpf(0.50, 0.95, windup),
                                    lerpf(0.0, -0.22, windup),
                                )
                            } else if elapsed <= def.active_end {
                                (
                                    lerpf(-1.25, 4.95, active),
                                    lerpf(-0.26, -0.36, active),
                                    lerpf(1.08, 1.18, active),
                                    lerpf(-1.22, -1.30, active),
                                    lerpf(0.95, 0.08, active),
                                    lerpf(-0.22, -0.14, active),
                                )
                            } else {
                                (
                                    lerpf(4.95, TAU, recovery),
                                    lerpf(-0.36, -0.05, recovery),
                                    lerpf(1.18, 0.24, recovery),
                                    lerpf(-1.30, -0.18, recovery),
                                    lerpf(0.08, 0.50, recovery),
                                    lerpf(-0.14, 0.0, recovery),
                                )
                            };

                        root_rot = Quat::from_rotation_y(spin_root * 0.62);
                        root_offset = Vec3::new(0.0, dip, -0.14 * active * (1.0 - recovery));
                        torso_rot = Quat::from_euler(
                            EulerRot::YXZ,
                            spin_root * 0.38,
                            torso_pitch,
                            -0.18 * (1.0 - recovery),
                        );
                        head_rot = Quat::from_rotation_y(-spin_root * 0.28);
                        right_arm_rot = Quat::from_euler(EulerRot::XYZ, arm_x, 0.32, arm_z);
                        right_forearm_rot = Quat::from_rotation_x(elbow);
                        left_arm_rot = Quat::from_euler(EulerRot::XYZ, 0.25, 0.55, 0.78);
                        left_forearm_rot = Quat::from_rotation_x(0.45);
                        left_leg_rot = Quat::from_rotation_x(0.55);
                        left_shin_rot = Quat::from_rotation_x(-0.85);
                        right_leg_rot = Quat::from_rotation_x(-0.48);
                        right_shin_rot = Quat::from_rotation_x(-0.55);
                        cape_rot = Quat::from_euler(
                            EulerRot::XYZ,
                            0.55 + 0.35 * active * (1.0 - recovery),
                            -0.45 * (1.0 - recovery),
                            0.0,
                        );
                    }
                    AttackId::Heavy1 | AttackId::HollowOverhead => {
                        let slam_rec = heavy_recovery_curve(recovery_raw, 0.26);
                        let (arm_pitch, torso_pitch, elbow, dip, step_z, leg_spread) =
                            if elapsed < def.active_start {
                                (
                                    lerpf(0.24, 2.74, windup),
                                    lerpf(-0.04, 0.38, windup),
                                    lerpf(0.50, 0.78, windup),
                                    -0.14 * windup,
                                    lerpf(0.0, 0.16, windup),
                                    lerpf(0.10, 0.36, windup),
                                )
                            } else if elapsed <= def.active_end {
                                (
                                    lerpf(2.74, -0.88, active),
                                    lerpf(0.38, -0.66, active),
                                    lerpf(0.78, 0.08, active),
                                    lerpf(-0.08, -0.26, active),
                                    lerpf(0.16, -0.26, active),
                                    lerpf(0.36, 0.68, active),
                                )
                            } else {
                                (
                                    lerpf(-0.88, 0.24, slam_rec),
                                    lerpf(-0.66, -0.04, slam_rec),
                                    lerpf(0.08, 0.50, slam_rec),
                                    lerpf(-0.26, 0.0, slam_rec),
                                    lerpf(-0.26, 0.0, slam_rec),
                                    lerpf(0.68, 0.06, slam_rec),
                                )
                            };

                        root_offset = Vec3::new(0.0, dip, step_z);
                        torso_rot = Quat::from_euler(EulerRot::XYZ, torso_pitch, 0.08, 0.0);
                        head_rot = Quat::from_rotation_x(-torso_pitch * 0.55);
                        right_arm_rot = Quat::from_euler(EulerRot::XYZ, arm_pitch, -0.18, -0.10);
                        right_forearm_rot = Quat::from_rotation_x(elbow);
                        left_arm_rot =
                            Quat::from_euler(EulerRot::XYZ, arm_pitch * 0.92, 0.38, 0.34);
                        left_forearm_rot = Quat::from_rotation_x(elbow + 0.14);
                        left_leg_rot = Quat::from_rotation_x(leg_spread);
                        left_shin_rot = Quat::from_rotation_x(-leg_spread * 1.45 - 0.12);
                        right_leg_rot = Quat::from_rotation_x(-leg_spread * 0.85);
                        right_shin_rot = Quat::from_rotation_x(-leg_spread * 0.95 - 0.10);
                        cape_rot = Quat::from_rotation_x(0.25 + (1.0 - slam_rec) * 0.62);
                    }
                    _ => {
                        // RollAttack (and fallback)
                        let (torso_yaw, torso_pitch, arm_x, elbow, dip, step_z) =
                            if elapsed < def.active_start {
                                (
                                    lerpf(0.14, -0.92, windup),
                                    lerpf(-0.04, -0.34, windup),
                                    lerpf(0.24, 0.92, windup),
                                    lerpf(0.50, 1.38, windup),
                                    lerpf(0.0, -0.26, windup),
                                    lerpf(0.0, 0.20, windup),
                                )
                            } else if elapsed <= def.active_end {
                                (
                                    lerpf(-0.92, 0.36, active),
                                    lerpf(-0.34, -0.52, active),
                                    lerpf(0.92, 1.56, active),
                                    lerpf(1.38, 0.04, active),
                                    lerpf(-0.26, -0.22, active),
                                    lerpf(0.20, -0.34, active),
                                )
                            } else {
                                (
                                    lerpf(0.36, 0.14, recovery),
                                    lerpf(-0.52, -0.04, recovery),
                                    lerpf(1.56, 0.24, recovery),
                                    lerpf(0.04, 0.50, recovery),
                                    lerpf(-0.22, 0.0, recovery),
                                    lerpf(-0.34, 0.0, recovery),
                                )
                            };

                        root_offset = Vec3::new(0.0, dip, step_z);
                        torso_rot = Quat::from_euler(EulerRot::YXZ, torso_yaw, torso_pitch, 0.0);
                        head_rot = Quat::from_euler(
                            EulerRot::YXZ,
                            -torso_yaw * 0.85,
                            -torso_pitch * 0.65,
                            0.0,
                        );
                        right_arm_rot = Quat::from_euler(EulerRot::XYZ, arm_x, -0.08, -0.04);
                        right_forearm_rot = Quat::from_rotation_x(elbow);
                        left_arm_rot = Quat::from_euler(
                            EulerRot::XYZ,
                            -0.25 * active * (1.0 - recovery) + 0.35 * recovery,
                            0.65,
                            0.62,
                        );
                        left_forearm_rot = Quat::from_rotation_x(0.45);
                        left_leg_rot = Quat::from_rotation_x(0.68 * (1.0 - recovery) + 0.06);
                        left_shin_rot = Quat::from_rotation_x(-0.98 * (1.0 - recovery) - 0.12);
                        right_leg_rot = Quat::from_rotation_x(-0.62 * (1.0 - recovery) - 0.06);
                        right_shin_rot = Quat::from_rotation_x(-0.52 * (1.0 - recovery) - 0.10);
                        cape_rot = Quat::from_rotation_x(0.45 + 0.50 * active * (1.0 - recovery));
                    }
                }
            }
        }
        ActionState::DodgeRoll { elapsed, .. } => {
            let p = (elapsed / cfg.dodge_total_s.max(0.01)).clamp(0.0, 1.0);
            let pivot_local = Vec3::new(0.0, 0.56, 0.0);

            if p < 0.18 {
                let u = smoothstep(p / 0.18);
                root_offset = Vec3::new(0.0, -0.22 * u, -0.06 * u);
                torso_rot = Quat::from_euler(
                    EulerRot::YXZ,
                    lerpf(0.14, 0.38, u),
                    lerpf(-0.05, -0.92, u),
                    0.18 * u,
                );
                head_rot = Quat::from_rotation_x(-0.48 * u);
                left_leg_rot = Quat::from_rotation_x(lerpf(0.06, 1.05, u));
                left_shin_rot = Quat::from_rotation_x(lerpf(-0.12, -1.78, u));
                right_leg_rot = Quat::from_rotation_x(lerpf(-0.06, 0.92, u));
                right_shin_rot = Quat::from_rotation_x(lerpf(-0.10, -1.62, u));
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    0.95 * u + 0.42 * (1.0 - u),
                    0.72 * u,
                    0.35 * u,
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(0.72, 1.48, u));
                right_arm_rot =
                    Quat::from_euler(EulerRot::XYZ, lerpf(0.24, -0.35, u), -0.25 * u, -0.45 * u);
                right_forearm_rot = Quat::from_rotation_x(lerpf(0.48, 0.95, u));
                cape_rot = Quat::from_rotation_x(0.55 * u + 0.10);
            } else if p < 0.66 {
                let u = (p - 0.18) / 0.48;
                let roll_prog = 0.35 * u + 0.65 * smoothstep(u);
                let roll_angle = -roll_prog * TAU;
                let cant_z = (u * PI).sin() * 0.28;
                let cant_y = (u * PI).sin() * 0.22;
                root_rot = Quat::from_euler(EulerRot::YXZ, cant_y, roll_angle, cant_z);

                let target_com = Vec3::new(0.0, 0.50 + (u * PI).sin() * 0.22, -0.06 * (1.0 - u));
                root_offset = target_com - root_rot * pivot_local;

                torso_rot = Quat::from_euler(EulerRot::YXZ, 0.32, -0.98, 0.14);
                head_rot = Quat::from_rotation_x(-0.58);
                left_leg_rot = Quat::from_rotation_x(1.28);
                left_shin_rot = Quat::from_rotation_x(-2.08);
                right_leg_rot = Quat::from_rotation_x(1.18);
                right_shin_rot = Quat::from_rotation_x(-1.98);
                left_arm_rot = Quat::from_euler(EulerRot::XYZ, 1.02, 0.78, 0.38);
                left_forearm_rot = Quat::from_rotation_x(1.62);
                right_arm_rot = Quat::from_euler(EulerRot::XYZ, -0.32, -0.35, -0.48);
                right_forearm_rot = Quat::from_rotation_x(1.15);
                cape_rot = Quat::from_rotation_x(0.85);
            } else if p < 0.84 {
                let u = smoothstep((p - 0.66) / 0.18);
                root_offset = Vec3::new(0.0, lerpf(-0.22, -0.14, u), lerpf(0.0, 0.04, u));
                torso_rot = Quat::from_euler(
                    EulerRot::YXZ,
                    lerpf(0.32, 0.20, u),
                    lerpf(-0.98, -0.36, u),
                    lerpf(0.14, 0.0, u),
                );
                head_rot = Quat::from_rotation_x(lerpf(-0.58, 0.18, u));
                left_leg_rot = Quat::from_rotation_x(lerpf(1.28, 0.56, u));
                left_shin_rot = Quat::from_rotation_x(lerpf(-2.08, -0.92, u));
                right_leg_rot = Quat::from_rotation_x(lerpf(1.18, -0.44, u));
                right_shin_rot = Quat::from_rotation_x(lerpf(-1.98, -0.48, u));
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(1.02, 0.58, u),
                    lerpf(0.78, 0.36, u),
                    0.25,
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(1.62, 0.85, u));
                right_arm_rot =
                    Quat::from_euler(EulerRot::XYZ, lerpf(-0.32, 0.18, u), -0.18, -0.24);
                right_forearm_rot = Quat::from_rotation_x(lerpf(1.15, 0.58, u));
                cape_rot = Quat::from_rotation_x(lerpf(0.85, 0.38, u));
            } else {
                let u = smoothstep((p - 0.84) / 0.16);
                root_offset = Vec3::new(0.0, lerpf(-0.14, 0.0, u), lerpf(0.04, 0.0, u));
                torso_rot = Quat::from_euler(
                    EulerRot::YXZ,
                    lerpf(0.20, 0.14, u),
                    lerpf(-0.36, -0.05, u),
                    0.0,
                );
                head_rot = Quat::from_euler(EulerRot::YXZ, -0.14 * u, lerpf(0.18, 0.0, u), 0.0);
                left_leg_rot = Quat::from_rotation_x(lerpf(0.56, 0.06, u));
                left_shin_rot = Quat::from_rotation_x(lerpf(-0.92, -0.12, u));
                right_leg_rot = Quat::from_rotation_x(lerpf(-0.44, -0.06, u));
                right_shin_rot = Quat::from_rotation_x(lerpf(-0.48, -0.10, u));
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.58, 0.42, u),
                    lerpf(0.36, 0.26, u),
                    0.18,
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(0.85, 0.72, u));
                right_arm_rot = Quat::from_euler(EulerRot::XYZ, lerpf(0.18, 0.24, u), -0.10, -0.16);
                right_forearm_rot = Quat::from_rotation_x(lerpf(0.58, 0.48, u));
                cape_rot = Quat::from_rotation_x(lerpf(0.38, 0.10, u));
            }
        }
        ActionState::Parry { elapsed } => {
            let active_start = cfg.parry_active_start_s.max(0.01);
            let active_end = cfg.parry_active_end_s.max(active_start + 0.01);
            let total = cfg.parry_total_s.max(active_end + 0.01);

            let (sweep_yaw, lift_x, forearm_open, torso_twist) = if elapsed < active_start {
                let u = smoothstep(elapsed / active_start);
                (-0.85 * u, 1.05 * u, 1.15 * u, -0.42 * u)
            } else if elapsed <= active_end {
                let u = smoothstep((elapsed - active_start) / (active_end - active_start));
                (
                    -0.85 + 2.05 * u,
                    1.05 + 0.45 * (u * PI).sin(),
                    1.15 - 0.85 * u,
                    -0.42 + 1.02 * u,
                )
            } else {
                let u = smoothstep((elapsed - active_end) / (total - active_end));
                (
                    1.20 * (1.0 - u),
                    1.05 * (1.0 - u) + 0.42 * u,
                    0.30 + 0.44 * u,
                    0.60 * (1.0 - u) + 0.14 * u,
                )
            };

            torso_rot = Quat::from_euler(EulerRot::XYZ, -0.18, torso_twist, 0.06);
            head_rot = Quat::from_rotation_y(-torso_twist * 0.85);
            left_arm_rot = Quat::from_euler(EulerRot::XYZ, lift_x, sweep_yaw, 0.65);
            left_forearm_rot =
                Quat::from_euler(EulerRot::XYZ, forearm_open, -0.45 + sweep_yaw * 0.35, 0.25);
            right_arm_rot = Quat::from_euler(EulerRot::XYZ, -0.25, -0.35, -0.42);
            right_forearm_rot = Quat::from_rotation_x(0.35);
            left_leg_rot = Quat::from_rotation_x(0.32);
            left_shin_rot = Quat::from_rotation_x(-0.42);
            right_leg_rot = Quat::from_rotation_x(-0.30);
            right_shin_rot = Quat::from_rotation_x(-0.22);
            cape_rot = Quat::from_rotation_x(0.45);

            if state.is_in_parry_window(cfg) {
                shield_emissive = LinearRgba::new(5.5, 7.2, 10.5, 1.0);
                weapon_emissive = LinearRgba::new(1.2, 1.8, 2.8, 1.0);
            }
        }
        ActionState::Riposte { elapsed, .. } => {
            let p = (elapsed / cfg.riposte_total_s.max(0.01)).clamp(0.0, 1.0);

            // Authentic 3-stage Dark Souls / Elden Ring chest-stab & wrench-out choreography:
            //   1. Step-In & Chamber (0.00..0.28): plant front foot, chamber right arm level at
            //      chest height, twist torso back with shield arm braced for leverage.
            //   2. Deep Chest Plunge & Hold (0.28..0.62): drive weapon horizontally straight into
            //      Vaelor's cuirass and hold buried with heavy torso torsion through hitstop.
            //   3. Violent Wrench-Out & Push-Back (0.62..1.00): rip weapon sharply back out with
            //      recoil and settle cleanly into ready Paladin guard stance.
            let (
                step_z,
                dip_y,
                torso_yaw,
                torso_pitch,
                torso_roll,
                r_arm_x,
                r_arm_y,
                r_arm_z,
                r_fore_x,
                wep_pitch,
                l_arm_x,
                l_arm_y,
                l_arm_z,
                l_fore_x,
                l_leg_x,
                l_shin_x,
                r_leg_x,
                r_shin_x,
                cape_x,
            ) = if p < 0.28 {
                let u = smoothstep(p / 0.28);
                (
                    lerpf(0.0, 0.14, u),
                    lerpf(0.0, -0.12, u),
                    lerpf(0.16, -0.74, u),
                    lerpf(-0.04, 0.10, u),
                    lerpf(0.0, -0.10, u),
                    lerpf(0.24, 0.46, u),
                    lerpf(-0.10, -0.44, u),
                    lerpf(-0.18, -0.26, u),
                    lerpf(0.50, 1.32, u),
                    lerpf(0.0, -0.48, u),
                    lerpf(0.44, 0.56, u),
                    lerpf(0.28, 0.62, u),
                    lerpf(0.16, 0.58, u),
                    lerpf(0.74, 0.92, u),
                    lerpf(0.06, 0.54, u),
                    lerpf(-0.12, -0.78, u),
                    lerpf(-0.06, -0.46, u),
                    lerpf(-0.10, -0.34, u),
                    lerpf(0.10, 0.30, u),
                )
            } else if p < 0.62 {
                // Fast forward drive (`0.28..0.40`) into buried chest impale hold with subtle wrenching torsion
                let drive = strike_whip_curve(((p - 0.28) / 0.12).clamp(0.0, 1.0));
                let hold_u = ((p - 0.40) / 0.22).clamp(0.0, 1.0);
                let torsion = (hold_u * PI).sin() * 0.16;
                (
                    lerpf(0.14, -0.36, drive),
                    lerpf(-0.12, -0.20, drive),
                    lerpf(-0.74, 0.40, drive) + torsion * 0.65,
                    lerpf(0.10, -0.32, drive) - torsion * 0.18,
                    lerpf(-0.10, 0.14, drive) + torsion * 0.25,
                    lerpf(0.46, 1.56, drive),
                    lerpf(-0.44, 0.08, drive),
                    lerpf(-0.26, -0.06, drive) - torsion * 0.75,
                    lerpf(1.32, 0.06, drive),
                    lerpf(-0.48, -0.82, drive),
                    lerpf(0.56, 0.18, drive),
                    lerpf(0.62, -0.32, drive),
                    lerpf(0.58, 0.84, drive),
                    lerpf(0.92, 0.42, drive),
                    lerpf(0.54, 0.72, drive),
                    lerpf(-0.78, -1.04, drive),
                    lerpf(-0.46, -0.68, drive),
                    lerpf(-0.34, -0.42, drive),
                    lerpf(0.30, 0.72, drive),
                )
            } else if p < 0.78 {
                // Violent wrench-out & sharp shoulder recoil (`0.62..0.78`)
                let rip = strike_whip_curve((p - 0.62) / 0.16);
                (
                    lerpf(-0.36, 0.18, rip),
                    lerpf(-0.20, -0.10, rip),
                    lerpf(0.40, -0.68, rip),
                    lerpf(-0.32, 0.24, rip),
                    lerpf(0.14, -0.16, rip),
                    lerpf(1.56, 0.14, rip),
                    lerpf(0.08, -0.58, rip),
                    lerpf(-0.06, -0.46, rip),
                    lerpf(0.06, 1.18, rip),
                    lerpf(-0.82, -0.18, rip),
                    lerpf(0.18, 0.54, rip),
                    lerpf(-0.32, 0.48, rip),
                    lerpf(0.84, 0.42, rip),
                    lerpf(0.42, 0.84, rip),
                    lerpf(0.72, 0.34, rip),
                    lerpf(-1.04, -0.52, rip),
                    lerpf(-0.68, -0.34, rip),
                    lerpf(-0.42, -0.26, rip),
                    lerpf(0.72, 0.44, rip),
                )
            } else {
                // Step back smoothly into ready combat guard (`0.78..1.00`)
                let rec = smoothstep((p - 0.78) / 0.22);
                (
                    lerpf(0.18, 0.0, rec),
                    lerpf(-0.10, 0.0, rec),
                    lerpf(-0.68, 0.16, rec),
                    lerpf(0.24, -0.04, rec),
                    lerpf(-0.16, 0.0, rec),
                    lerpf(0.14, 0.24, rec),
                    lerpf(-0.58, -0.10, rec),
                    lerpf(-0.46, -0.18, rec),
                    lerpf(1.18, 0.50, rec),
                    lerpf(-0.18, 0.0, rec),
                    lerpf(0.54, 0.44, rec),
                    lerpf(0.48, 0.28, rec),
                    lerpf(0.42, 0.16, rec),
                    lerpf(0.84, 0.74, rec),
                    lerpf(0.34, 0.06, rec),
                    lerpf(-0.52, -0.12, rec),
                    lerpf(-0.34, -0.06, rec),
                    lerpf(-0.26, -0.10, rec),
                    lerpf(0.44, 0.10, rec),
                )
            };

            root_offset = Vec3::new(0.0, dip_y, step_z);
            torso_rot = Quat::from_euler(EulerRot::YXZ, torso_yaw, torso_pitch, torso_roll);
            head_rot = Quat::from_euler(EulerRot::YXZ, -torso_yaw * 0.82, -torso_pitch * 0.55, 0.0);
            right_arm_rot = Quat::from_euler(EulerRot::YXZ, r_arm_y, r_arm_x, r_arm_z);
            right_forearm_rot = Quat::from_rotation_x(r_fore_x);
            weapon_rot = Quat::from_rotation_x(wep_pitch);
            left_arm_rot = Quat::from_euler(EulerRot::XYZ, l_arm_x, l_arm_y, l_arm_z);
            left_forearm_rot = Quat::from_rotation_x(l_fore_x);
            left_leg_rot = Quat::from_rotation_x(l_leg_x);
            left_shin_rot = Quat::from_rotation_x(l_shin_x);
            right_leg_rot = Quat::from_rotation_x(r_leg_x);
            right_shin_rot = Quat::from_rotation_x(r_shin_x);
            cape_rot = Quat::from_rotation_x(cape_x);

            // Subtle steel glint during the plunge (no blinding bomb glow)
            let steel_glint = if (0.28..0.64).contains(&p) {
                ((p - 0.28) / 0.36 * PI).sin()
            } else {
                0.0
            };
            weapon_emissive = LinearRgba::new(
                1.8 * steel_glint,
                1.3 * steel_glint,
                0.75 * steel_glint,
                1.0,
            );
        }
        ActionState::Riposted {
            elapsed, duration, ..
        } => {
            // Synchronized Boss Chest-Impaled Reaction:
            //   1. Vulnerable Kneel (0.00..0.30): exposed cuirass awaiting the plunge.
            //   2. Chest Pierce Arch & Impale Slump (0.30..0.64): torso whips backward sharply
            //      on chest penetration, then slumps forward onto the buried weapon with tremor.
            //   3. Wrench-Out Stagger & Recovery (0.64..1.00): thrown backward as weapon rips
            //      free, then heavily recovers back toward guard stance.
            let p = (elapsed / duration.max(0.01)).clamp(0.0, 1.0);
            let (
                off_y,
                off_z,
                torso_x,
                torso_y,
                head_x,
                arm_x,
                arm_z,
                l_leg_x,
                l_shin_x,
                r_leg_x,
                r_shin_x,
                cape_x,
            ) = if p < 0.30 {
                (
                    -0.36, -0.02, -0.48, 0.0, -0.32, -0.28, 0.84, 0.92, -1.60, -0.44, -0.92, 0.26,
                )
            } else if p < 0.44 {
                // Violent backward chest-impale arch
                let u = strike_whip_curve((p - 0.30) / 0.14);
                (
                    lerpf(-0.36, -0.14, u),
                    lerpf(-0.02, 0.18, u),
                    lerpf(-0.48, 0.62, u),
                    lerpf(0.0, -0.18, u),
                    lerpf(-0.32, 0.56, u),
                    lerpf(-0.28, 0.22, u),
                    lerpf(0.84, 1.28, u),
                    lerpf(0.92, 0.56, u),
                    lerpf(-1.60, -1.04, u),
                    lerpf(-0.44, -0.58, u),
                    lerpf(-0.92, -0.68, u),
                    lerpf(0.26, 0.92, u),
                )
            } else if p < 0.64 {
                // Slump forward while impaled with subtle agony tremor
                let u = smoothstep((p - 0.44) / 0.20);
                let tremor = (t * 28.0).sin() * 0.04;
                (
                    lerpf(-0.14, -0.28, u),
                    lerpf(0.18, 0.10, u),
                    lerpf(0.62, -0.30, u) + tremor,
                    lerpf(-0.18, 0.08, u) + tremor,
                    lerpf(0.56, -0.42, u),
                    lerpf(0.22, -0.22, u),
                    lerpf(1.28, 0.94, u),
                    lerpf(0.56, 0.78, u),
                    lerpf(-1.04, -1.32, u),
                    lerpf(-0.58, -0.42, u),
                    lerpf(-0.68, -0.80, u),
                    lerpf(0.92, 0.45, u),
                )
            } else if p < 0.82 {
                // Violently thrown backward as weapon rips free from chest
                let u = strike_whip_curve((p - 0.64) / 0.18);
                (
                    lerpf(-0.28, -0.16, u),
                    lerpf(0.10, 0.34, u),
                    lerpf(-0.30, 0.44, u),
                    lerpf(0.08, 0.22, u),
                    lerpf(-0.42, 0.36, u),
                    lerpf(-0.22, 0.18, u),
                    lerpf(0.94, 1.18, u),
                    lerpf(0.78, 0.48, u),
                    lerpf(-1.32, -0.84, u),
                    lerpf(-0.42, -0.54, u),
                    lerpf(-0.80, -0.56, u),
                    lerpf(0.45, 0.88, u),
                )
            } else {
                // Heavy recovery rising back to stance
                let u = smoothstep((p - 0.82) / 0.18);
                (
                    lerpf(-0.16, 0.0, u),
                    lerpf(0.34, 0.0, u),
                    lerpf(0.44, -0.05, u),
                    lerpf(0.22, 0.14, u),
                    lerpf(0.36, 0.0, u),
                    lerpf(0.18, 0.24, u),
                    lerpf(1.18, 0.18, u),
                    lerpf(0.48, 0.06, u),
                    lerpf(-0.84, -0.12, u),
                    lerpf(-0.54, -0.06, u),
                    lerpf(-0.56, -0.10, u),
                    lerpf(0.88, 0.12, u),
                )
            };

            root_offset = Vec3::new(0.0, off_y, off_z);
            torso_rot = Quat::from_euler(EulerRot::YXZ, torso_y, torso_x, 0.0);
            head_rot = Quat::from_rotation_x(head_x);
            right_arm_rot = Quat::from_euler(EulerRot::XYZ, arm_x, -0.32, -arm_z);
            right_forearm_rot = Quat::from_rotation_x(0.38);
            left_arm_rot = Quat::from_euler(EulerRot::XYZ, arm_x, 0.32, arm_z);
            left_forearm_rot = Quat::from_rotation_x(0.42);
            left_leg_rot = Quat::from_rotation_x(l_leg_x);
            left_shin_rot = Quat::from_rotation_x(l_shin_x);
            right_leg_rot = Quat::from_rotation_x(r_leg_x);
            right_shin_rot = Quat::from_rotation_x(r_shin_x);
            cape_rot = Quat::from_rotation_x(cape_x);

            // Brief arterial crimson impact pulse on chest pierce and wrench-out
            let impale_flash = if (0.30..0.46).contains(&p) {
                1.0 - (p - 0.30) / 0.16
            } else if (0.64..0.76).contains(&p) {
                (1.0 - (p - 0.64) / 0.12) * 0.72
            } else {
                0.0
            };
            armor_emissive = LinearRgba::new(
                2.0 * impale_flash,
                0.18 * impale_flash,
                0.14 * impale_flash,
                1.0,
            );
        }
        ActionState::Heal { elapsed, .. } => {
            let p = (elapsed / cfg.flask_total_s.max(0.01)).clamp(0.0, 1.0);
            let trigger_p = (cfg.flask_trigger_s / cfg.flask_total_s.max(0.01)).clamp(0.32, 0.58);

            // Solemn 3-phase Paladin Head-Bowed Prayer choreography (identical combat timing):
            //   1. Gather & Bow (0.00..0.28): smoothly bring both hands together in front of the
            //      sternum in clasped prayer posture (angling battleaxe cleanly outward/downward
            //      so it clears chest and helm) while bowing head and upper neck forward.
            //   2. Bowed Prayer & Blessing (0.28..0.64, peaking at trigger_p): hold bowed head
            //      and clasped hands steady with subtle solemn breathing/chest cadence as the
            //      warm golden sanctuary blessing restores vitality.
            //   3. Rise & Guard Recovery (0.64..1.00): smoothly lift head upright and return
            //      arms, weapon, shield, and torso cleanly back into combat ready stance.
            let (
                l_arm_x,
                l_arm_y,
                l_arm_z,
                l_fore_x,
                l_fore_y,
                l_fore_z,
                l_hand_x,
                l_hand_z,
                r_arm_x,
                r_arm_y,
                r_arm_z,
                r_fore_x,
                r_fore_y,
                r_fore_z,
                wep_x,
                wep_y,
                wep_z,
                torso_x,
                torso_y,
                head_x,
                head_y,
            ) = if p < 0.28 {
                let u = smoothstep(p / 0.28);
                (
                    lerpf(0.44, 0.78, u),
                    lerpf(0.28, -0.52, u),
                    lerpf(0.16, -0.22, u),
                    lerpf(0.74, 1.44, u),
                    lerpf(-0.38, -0.34, u),
                    lerpf(0.0, 0.18, u),
                    lerpf(0.0, 0.24, u),
                    lerpf(0.0, -0.18, u),
                    lerpf(0.24, 0.76, u),
                    lerpf(-0.10, 0.50, u),
                    lerpf(-0.18, 0.22, u),
                    lerpf(0.50, 1.42, u),
                    lerpf(0.0, 0.32, u),
                    lerpf(0.0, -0.18, u),
                    lerpf(0.0, -0.62, u),
                    lerpf(0.0, 0.36, u),
                    lerpf(0.0, -0.48, u),
                    lerpf(-0.04, -0.14, u),
                    lerpf(0.16, 0.0, u),
                    lerpf(0.0, -0.44, u),
                    lerpf(-0.16, 0.0, u),
                )
            } else if p < 0.64 {
                let u = (p - 0.28) / 0.36;
                let cadence = (u * PI).sin();
                (
                    0.78 + 0.05 * cadence,
                    -0.52 - 0.03 * cadence,
                    -0.22,
                    1.44 + 0.06 * cadence,
                    -0.34,
                    0.18,
                    0.24 + 0.06 * cadence,
                    -0.18,
                    0.76 + 0.05 * cadence,
                    0.50 + 0.03 * cadence,
                    0.22,
                    1.42 + 0.06 * cadence,
                    0.32,
                    -0.18,
                    -0.62 - 0.04 * cadence,
                    0.36,
                    -0.48,
                    -0.14 - 0.04 * cadence,
                    0.0,
                    -0.44 - 0.08 * cadence,
                    0.0,
                )
            } else {
                let u = smoothstep((p - 0.64) / 0.36);
                (
                    lerpf(0.78, 0.44, u),
                    lerpf(-0.52, 0.28, u),
                    lerpf(-0.22, 0.16, u),
                    lerpf(1.44, 0.74, u),
                    lerpf(-0.34, -0.38, u),
                    lerpf(0.18, 0.0, u),
                    lerpf(0.24, 0.0, u),
                    lerpf(-0.18, 0.0, u),
                    lerpf(0.76, 0.24, u),
                    lerpf(0.50, -0.10, u),
                    lerpf(0.22, -0.18, u),
                    lerpf(1.42, 0.50, u),
                    lerpf(0.32, 0.0, u),
                    lerpf(-0.18, 0.0, u),
                    lerpf(-0.62, 0.0, u),
                    lerpf(0.36, 0.0, u),
                    lerpf(-0.48, 0.0, u),
                    lerpf(-0.14, -0.04, u),
                    lerpf(0.0, 0.16, u),
                    lerpf(-0.44, 0.0, u),
                    lerpf(0.0, -0.16, u),
                )
            };

            left_arm_rot = Quat::from_euler(EulerRot::XYZ, l_arm_x, l_arm_y, l_arm_z);
            left_forearm_rot = Quat::from_euler(EulerRot::XYZ, l_fore_x, l_fore_y, l_fore_z);
            left_hand_rot = Quat::from_euler(EulerRot::XYZ, l_hand_x, 0.0, l_hand_z);
            right_arm_rot = Quat::from_euler(EulerRot::XYZ, r_arm_x, r_arm_y, r_arm_z);
            right_forearm_rot = Quat::from_euler(EulerRot::XYZ, r_fore_x, r_fore_y, r_fore_z);
            weapon_rot = Quat::from_euler(EulerRot::XYZ, wep_x, wep_y, wep_z);
            torso_rot = Quat::from_euler(EulerRot::XYZ, torso_x, torso_y, 0.0);
            head_rot = Quat::from_euler(EulerRot::XYZ, head_x, head_y, 0.0);

            // Blend natural biomechanical slow-walk lower-body gait when moving while praying
            // so the Paladin never skates during a Prayer.
            if loco.move_blend > 0.01 {
                let gait = evaluate_locomotion_pose(t, is_boss, boss_phase, loco);
                let leg_w = (loco.move_blend * 0.85).clamp(0.0, 1.0);
                pelvis_rot = Quat::IDENTITY.slerp(gait.pelvis_rot, leg_w * 0.55);
                left_leg_rot = left_leg_rot.slerp(gait.left_leg_rot, leg_w);
                left_shin_rot = left_shin_rot.slerp(gait.left_shin_rot, leg_w);
                left_foot_rot = Some(gait.left_foot_rot);
                right_leg_rot = right_leg_rot.slerp(gait.right_leg_rot, leg_w);
                right_shin_rot = right_shin_rot.slerp(gait.right_shin_rot, leg_w);
                right_foot_rot = Some(gait.right_foot_rot);
                cape_rot = cape_rot.slerp(gait.cape_rot, leg_w * 0.6);
                root_offset.x = gait.root_offset.x * 0.65;
                root_offset.y = gait.root_offset.y * 0.65;
            }

            // Warm golden sanctuary blessing glow kissing the Paladin's armor right as the heal takes effect
            let glow_dist = ((p - trigger_p) / 0.18).abs();
            if glow_dist < 1.0 {
                let glow = smoothstep(1.0 - glow_dist);
                armor_emissive = LinearRgba::new(1.35 * glow, 0.96 * glow, 0.30 * glow, 1.0);
            }
        }
        ActionState::HitStun {
            remaining, total, ..
        } => {
            let p = 1.0 - (remaining / total.max(0.01)).clamp(0.0, 1.0);
            let recoil = if p < 0.18 {
                let u = p / 0.18;
                0.35 + 0.65 * (1.0 - (1.0 - u) * (1.0 - u))
            } else {
                let u = (p - 0.18) / 0.82;
                1.0 - smoothstep(u)
            };
            let hit_dir = hit_react_opt.map(|r| r.local_hit_dir).unwrap_or(Vec3::Z);
            let front_push = hit_dir.z.clamp(-1.0, 1.0);
            let side_push = hit_dir.x.clamp(-1.0, 1.0);
            let back_pitch = if front_push >= -0.2 { 0.56 } else { -0.44 };

            root_offset = Vec3::new(
                side_push * 0.08 * recoil,
                -0.18 * recoil,
                front_push * 0.14 * recoil,
            );
            torso_rot = Quat::from_euler(
                EulerRot::YXZ,
                side_push * 0.72 * recoil,
                back_pitch * recoil,
                -side_push * 0.28 * recoil,
            );
            head_rot = Quat::from_euler(
                EulerRot::YXZ,
                side_push * 0.36 * recoil,
                back_pitch * 0.78 * recoil,
                0.0,
            );
            right_arm_rot = Quat::from_euler(
                EulerRot::XYZ,
                0.24 - 0.42 * recoil,
                -0.45 * recoil,
                -0.18 - 0.78 * recoil,
            );
            right_forearm_rot = Quat::from_rotation_x(0.45 + 0.35 * recoil);
            left_arm_rot = Quat::from_euler(
                EulerRot::XYZ,
                0.42 + 0.38 * recoil,
                0.55 * recoil,
                0.18 + 0.82 * recoil,
            );
            left_forearm_rot = Quat::from_rotation_x(0.55 - 0.28 * recoil);
            left_leg_rot = Quat::from_rotation_x(0.44 * recoil);
            left_shin_rot = Quat::from_rotation_x(-0.82 * recoil - 0.12);
            right_leg_rot = Quat::from_rotation_x(-0.36 * recoil);
            right_shin_rot = Quat::from_rotation_x(-0.62 * recoil - 0.10);
            cape_rot = Quat::from_rotation_x(0.68 * recoil + 0.10);

            let flash = (1.0 - p * 3.5).max(0.0);
            armor_emissive = LinearRgba::new(2.2 * flash, 0.55 * flash, 0.35 * flash, 1.0);
        }
        ActionState::Staggered {
            remaining, total, ..
        } => {
            let p = 1.0 - (remaining / total.max(0.01)).clamp(0.0, 1.0);
            let kneel = (1.0 - p * 0.18).clamp(0.45, 1.0);
            root_offset.y = -0.38 * kneel;
            torso_rot = Quat::from_euler(
                EulerRot::XYZ,
                -0.52 * kneel,
                0.18 * (t * 7.0).sin() * 0.18,
                0.0,
            );
            head_rot = Quat::from_rotation_x(-0.35 * kneel);
            right_arm_rot = Quat::from_euler(EulerRot::XYZ, -0.30, -0.35, -0.82);
            right_forearm_rot = Quat::from_rotation_x(0.35);
            left_arm_rot = Quat::from_euler(EulerRot::XYZ, -0.25, 0.35, 0.82);
            left_forearm_rot = Quat::from_rotation_x(0.35);
            left_leg_rot = Quat::from_rotation_x(0.95 * kneel);
            left_shin_rot = Quat::from_rotation_x(-1.65 * kneel);
            right_leg_rot = Quat::from_rotation_x(-0.45 * kneel);
            right_shin_rot = Quat::from_rotation_x(-0.95 * kneel);
        }
        ActionState::PhaseTransition { elapsed, duration } => {
            let p = (elapsed / duration.max(0.01)).clamp(0.0, 1.0);
            let roar = (p * PI).sin();
            torso_rot = Quat::from_rotation_x(0.34 * roar);
            head_rot = Quat::from_rotation_x(0.35 * roar);
            right_arm_rot = Quat::from_euler(EulerRot::XYZ, 2.35 * roar, 0.0, -0.60 * roar);
            right_forearm_rot = Quat::from_rotation_x(0.20);
            left_arm_rot = Quat::from_euler(EulerRot::XYZ, 1.55 * roar, 0.0, 0.90 * roar);
            cape_rot = Quat::from_rotation_x(0.65 * roar);
            ember_core_emissive = LinearRgba::new(22.0 * roar + 6.0, 6.2 * roar + 1.4, 0.9, 1.0);
            weapon_emissive = LinearRgba::new(5.0 * roar + 1.5, 1.4 * roar + 0.3, 0.2, 1.0);
        }
        ActionState::Phase3Cutscene { elapsed, duration } => {
            // Choreographed Extended 8-Beat Phase 3 Transformation Cutscene (18.2s):
            //   0.0..5.2s  KneelDialogue: Drop heavily onto both knees, bow head, deliver line.
            //   5.2..7.4s  SwordPlant: Raise greatsword two-handed, drive point-down into stone, release.
            //   7.4..8.8s  RipLeftPauldron: Wrench off left iron pauldron (both hands empty).
            //   8.8..10.2s RipRightPauldron: Wrench off right iron pauldron (both hands empty).
            //   10.2..12.0s RipCuirass: Clamp sternum with strain tremor & tear cuirass open.
            //   12.0..14.0s MuscularAscension: Surge upright into bare-chested Phase 3 form & roar
            //               (buried sword stays dark/smoldering).
            //   14.0..16.8s SwordPullAndIgnite: Lean forward, grip buried hilt, rip blade free into
            //               permanent reverse grip as it erupts into roaring flames.
            //   16.8..18.2s CameraReturn: Settle into Phase 3 stalking guard as camera glides back.
            if elapsed < PHASE3_CUTSCENE_BEAT1_END_S {
                let drop = smoothstep((elapsed / 0.95).clamp(0.0, 1.0));
                let breathe = (elapsed * 2.6).sin() * 0.035 * drop;
                // Deliberate head-lift on second clause ("I need your foams.") around 2.8..4.8s
                let head_cadence = if (0.95..2.60).contains(&elapsed) {
                    ((elapsed - 0.95) * 2.8).sin() * 0.045
                } else if (2.80..4.90).contains(&elapsed) {
                    let lift = smoothstep(((elapsed - 2.80) / 0.65).clamp(0.0, 1.0));
                    0.18 * lift + ((elapsed - 2.80) * 2.4).sin() * 0.04
                } else {
                    0.0
                };
                root_offset = Vec3::new(0.0, lerpf(0.0, -0.44, drop), lerpf(0.0, 0.08, drop));
                torso_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(-0.05, -0.46, drop) + breathe,
                    lerpf(0.14, 0.06, drop),
                    0.0,
                );
                head_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.0, -0.42, drop) + head_cadence,
                    0.0,
                    0.0,
                );
                // Right hand drives greatsword point into flagstones in front of knee
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.24, 0.76, drop),
                    lerpf(-0.10, -0.22, drop),
                    lerpf(-0.18, 0.14, drop),
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(0.50, 0.34, drop));
                weapon_rot = Quat::from_rotation_x(lerpf(0.0, -1.62, drop));
                // Left hand braces on thigh / grips hilt
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.44, 0.62, drop),
                    lerpf(0.28, 0.24, drop),
                    lerpf(0.16, -0.18, drop),
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(0.74, 0.56, drop));
                left_leg_rot = Quat::from_rotation_x(lerpf(0.06, 1.12, drop));
                left_shin_rot = Quat::from_rotation_x(lerpf(-0.12, -1.96, drop));
                right_leg_rot = Quat::from_rotation_x(lerpf(-0.06, 1.06, drop));
                right_shin_rot = Quat::from_rotation_x(lerpf(-0.10, -1.92, drop));
                cape_rot = Quat::from_rotation_x(lerpf(0.10, 0.36, drop));
                // Embers dim briefly while kneeling before erupting later
                ember_core_emissive = LinearRgba::new(3.5, 0.9, 0.12, 1.0);
                weapon_emissive = LinearRgba::new(0.35, 0.10, 0.02, 1.0);
                eye_boost = 1.25 + 0.22 * (elapsed * 4.5).sin().abs();
            } else if elapsed < PHASE3_CUTSCENE_RIP_LEFT_S {
                // SwordPlant (5.2..7.4s): raise greatsword two-handed overhead (anticipation),
                // then drive it point-down into the flagstones (impact at ~45%) and release.
                let u = ((elapsed - PHASE3_CUTSCENE_SWORD_PLANT_S)
                    / (PHASE3_CUTSCENE_RIP_LEFT_S - PHASE3_CUTSCENE_SWORD_PLANT_S))
                    .clamp(0.0, 1.0);
                let raise = smoothstep((u / 0.22).min(1.0));
                let slam = strike_whip_curve(((u - 0.22) / 0.23).clamp(0.0, 1.0));
                let release = smoothstep(((u - 0.45) / 0.30).clamp(0.0, 1.0));
                let since_impact = (elapsed - PHASE3_SWORD_PLANT_IMPACT_S).max(0.0);
                let settle_shake = if elapsed >= PHASE3_SWORD_PLANT_IMPACT_S {
                    (since_impact * 55.0).sin() * 0.04 * (-since_impact * 5.0).exp()
                } else {
                    0.0
                };
                root_offset = Vec3::new(
                    0.0,
                    lerpf(-0.44, -0.40, raise) - 0.10 * slam + 0.08 * release,
                    lerpf(0.08, 0.02, raise) + 0.10 * slam - 0.06 * release,
                );
                torso_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(-0.46, 0.18, raise) + 0.44 * slam - 0.30 * release + settle_shake,
                    0.06,
                    0.0,
                );
                head_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(-0.42, 0.34, raise) - 0.58 * slam + 0.20 * release,
                    0.0,
                    0.0,
                );
                // Both hands clamp the hilt: raised overhead, then thrust downward.
                let arm_x = lerpf(0.76, 2.55, raise) - 1.62 * slam + 0.10 * release;
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    arm_x,
                    lerpf(-0.22, -0.10, raise),
                    lerpf(0.14, -0.08, raise),
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(0.34, 0.60, raise) - 0.46 * slam);
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    arm_x * 0.98,
                    lerpf(0.24, 0.10, raise),
                    lerpf(-0.18, 0.08, raise),
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(0.56, 0.62, raise) - 0.48 * slam);
                // Sword socket is still in hand until the impact frame; blade points up when raised,
                // then down (-1.62) into the stone.
                weapon_rot = Quat::from_rotation_x(lerpf(-1.62, 0.0, raise) - 1.62 * slam);
                left_leg_rot = Quat::from_rotation_x(1.12);
                left_shin_rot = Quat::from_rotation_x(-1.96);
                right_leg_rot = Quat::from_rotation_x(1.06);
                right_shin_rot = Quat::from_rotation_x(-1.92);
                cape_rot = Quat::from_rotation_x(0.36 + 0.40 * slam);
                let flash = if elapsed >= PHASE3_SWORD_PLANT_IMPACT_S {
                    (-since_impact * 6.0).exp()
                } else {
                    0.0
                };
                ember_core_emissive =
                    LinearRgba::new(3.5 + 4.0 * flash, 0.9 + 1.2 * flash, 0.12, 1.0);
                weapon_emissive =
                    LinearRgba::new(0.35 + 1.4 * flash, 0.10 + 0.5 * flash, 0.02, 1.0);
                eye_boost = 1.4 + 0.5 * flash;
            } else if elapsed < PHASE3_CUTSCENE_RIP_RIGHT_S {
                // RipLeftPauldron (7.4..8.8s): Deliberate heave & wrench off LEFT pauldron (hands empty)
                let u = ((elapsed - PHASE3_CUTSCENE_RIP_LEFT_S)
                    / (PHASE3_CUTSCENE_RIP_RIGHT_S - PHASE3_CUTSCENE_RIP_LEFT_S))
                    .clamp(0.0, 1.0);
                let grab = smoothstep((u / 0.40).min(1.0));
                let rip = strike_whip_curve(((u - 0.40) / 0.60).clamp(0.0, 1.0));
                let strain = (u * 30.0).sin() * 0.03 * (1.0 - rip);
                root_offset = Vec3::new(0.0, lerpf(-0.44, -0.34, grab), 0.06);
                torso_rot = Quat::from_euler(
                    EulerRot::YXZ,
                    lerpf(0.06, 0.44, grab) - 0.74 * rip + strain,
                    lerpf(-0.46, 0.14, rip),
                    lerpf(0.0, 0.22, rip),
                );
                head_rot =
                    Quat::from_euler(EulerRot::XYZ, lerpf(-0.42, 0.28, rip), -0.22 * rip, 0.0);
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.62, 1.65, grab) - 0.85 * rip,
                    lerpf(0.24, -0.45, grab) + 0.95 * rip,
                    lerpf(-0.18, -0.25, grab) + 1.48 * rip,
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(1.45, 0.22, rip));
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.76, 1.42, grab) - 0.45 * rip,
                    lerpf(-0.22, 0.72, grab) - 1.10 * rip,
                    lerpf(0.14, 0.42, grab) - 0.95 * rip,
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(1.32, 0.38, rip));
                weapon_rot = Quat::from_rotation_x(-1.10);
                left_leg_rot = Quat::from_rotation_x(lerpf(1.12, 0.92, grab));
                left_shin_rot = Quat::from_rotation_x(lerpf(-1.96, -1.72, grab));
                right_leg_rot = Quat::from_rotation_x(lerpf(1.06, 0.88, grab));
                right_shin_rot = Quat::from_rotation_x(lerpf(-1.92, -1.68, grab));
                cape_rot = Quat::from_rotation_x(0.42 + 0.35 * rip);
                ember_core_emissive = LinearRgba::new(5.0, 1.4, 0.2, 1.0);
                weapon_emissive = LinearRgba::new(0.30, 0.09, 0.02, 1.0);
                eye_boost = 1.6 + 0.4 * rip;
            } else if elapsed < PHASE3_CUTSCENE_RIP_CUIRASS_S {
                // RipRightPauldron (8.8..10.2s): Deliberate heave & wrench off RIGHT pauldron (hands empty)
                let u = ((elapsed - PHASE3_CUTSCENE_RIP_RIGHT_S)
                    / (PHASE3_CUTSCENE_RIP_CUIRASS_S - PHASE3_CUTSCENE_RIP_RIGHT_S))
                    .clamp(0.0, 1.0);
                let grab = smoothstep((u / 0.40).min(1.0));
                let rip = strike_whip_curve(((u - 0.40) / 0.60).clamp(0.0, 1.0));
                let strain = (u * 30.0).sin() * 0.03 * (1.0 - rip);
                root_offset = Vec3::new(0.0, -0.32, 0.04);
                torso_rot = Quat::from_euler(
                    EulerRot::YXZ,
                    lerpf(-0.30, -0.44, grab) + 0.82 * rip + strain,
                    lerpf(0.10, 0.24, rip),
                    lerpf(0.12, -0.24, rip),
                );
                head_rot = Quat::from_euler(EulerRot::XYZ, lerpf(0.18, 0.34, rip), 0.26 * rip, 0.0);
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.95, 1.68, grab) - 0.80 * rip,
                    lerpf(-0.38, 0.38, grab) - 0.98 * rip,
                    lerpf(-0.52, 0.22, grab) - 1.52 * rip,
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(1.48, 0.20, rip));
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.80, 1.48, grab) - 0.50 * rip,
                    lerpf(0.50, -0.68, grab) + 1.05 * rip,
                    lerpf(1.10, -0.35, grab) + 1.25 * rip,
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(1.36, 0.32, rip));
                weapon_rot = Quat::from_rotation_x(-0.85);
                left_leg_rot = Quat::from_rotation_x(0.88);
                left_shin_rot = Quat::from_rotation_x(-1.66);
                right_leg_rot = Quat::from_rotation_x(0.84);
                right_shin_rot = Quat::from_rotation_x(-1.62);
                cape_rot = Quat::from_rotation_x(0.55 + 0.40 * rip);
                ember_core_emissive = LinearRgba::new(6.5, 2.0, 0.3, 1.0);
                weapon_emissive = LinearRgba::new(0.30, 0.09, 0.02, 1.0);
                eye_boost = 1.9 + 0.45 * rip;
            } else if elapsed < PHASE3_CUTSCENE_ASCENSION_S {
                // RipCuirass (10.2..12.0s): Both arms clamp onto sternum cuirass with strain & tear open!
                let u = ((elapsed - PHASE3_CUTSCENE_RIP_CUIRASS_S)
                    / (PHASE3_CUTSCENE_ASCENSION_S - PHASE3_CUTSCENE_RIP_CUIRASS_S))
                    .clamp(0.0, 1.0);
                let clamp_u = smoothstep((u / 0.44).min(1.0));
                let tear_u = strike_whip_curve(((u - 0.44) / 0.56).clamp(0.0, 1.0));
                let strain = (u * 38.0).sin() * 0.055 * (1.0 - tear_u);
                root_offset = Vec3::new(0.0, lerpf(-0.32, -0.22, tear_u), 0.02);
                torso_rot =
                    Quat::from_euler(EulerRot::XYZ, lerpf(-0.18, 0.44, tear_u), strain, 0.0);
                head_rot =
                    Quat::from_euler(EulerRot::XYZ, lerpf(-0.24, 0.56, tear_u), strain * 1.5, 0.0);
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.90, 1.24, clamp_u) - 0.35 * tear_u,
                    lerpf(-0.20, 0.82, clamp_u) - 1.58 * tear_u,
                    lerpf(-0.60, 0.52, clamp_u) - 1.72 * tear_u,
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(1.52, 0.14, tear_u));
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.90, 1.24, clamp_u) - 0.35 * tear_u,
                    lerpf(0.20, -0.82, clamp_u) + 1.58 * tear_u,
                    lerpf(0.60, -0.52, clamp_u) + 1.72 * tear_u,
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(1.52, 0.14, tear_u));
                weapon_rot = Quat::from_rotation_x(-0.62);
                left_leg_rot = Quat::from_rotation_x(lerpf(0.88, 0.58, tear_u));
                left_shin_rot = Quat::from_rotation_x(lerpf(-1.66, -1.10, tear_u));
                right_leg_rot = Quat::from_rotation_x(lerpf(0.84, 0.52, tear_u));
                right_shin_rot = Quat::from_rotation_x(lerpf(-1.62, -1.04, tear_u));
                cape_rot = Quat::from_rotation_x(0.88 + 0.42 * tear_u);
                ember_core_emissive = LinearRgba::new(8.0, 2.6, 0.4, 1.0);
                weapon_emissive = LinearRgba::new(0.30, 0.09, 0.02, 1.0);
                eye_boost = 2.2 + 0.5 * tear_u;
            } else if elapsed < PHASE3_CUTSCENE_SWORD_PULL_S {
                // MuscularAscension (12.0..14.0s): surge upright into the towering bare-chested
                // form and roar skyward. Both hands are empty; the sword stays buried and dark.
                let u = ((elapsed - PHASE3_CUTSCENE_ASCENSION_S)
                    / (PHASE3_CUTSCENE_SWORD_PULL_S - PHASE3_CUTSCENE_ASCENSION_S))
                    .clamp(0.0, 1.0);
                let rise = smoothstep((u / 0.34).min(1.0));
                let roar_peak = (u * PI).sin().powf(0.70);
                let lower = smoothstep(((u - 0.72) / 0.28).clamp(0.0, 1.0));
                let tremor = (elapsed * 42.0).sin() * 0.032 * roar_peak;
                root_offset = Vec3::new(0.0, lerpf(-0.22, 0.04, rise), lerpf(0.02, -0.04, rise));
                torso_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.46 * roar_peak, -0.08, lower),
                    tremor,
                    0.0,
                );
                head_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.56 * roar_peak, 0.10, lower),
                    tremor * 1.4,
                    0.0,
                );
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(
                        lerpf(0.75, 1.15, rise) * (0.72 + 0.28 * roar_peak),
                        0.30,
                        lower,
                    ),
                    lerpf(0.30, 0.10, lower),
                    lerpf(0.68 * roar_peak + 0.36, 0.22, lower),
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(0.28, 0.40, lower));
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(
                        lerpf(0.88, 1.42, rise) * (0.65 + 0.35 * roar_peak),
                        0.30,
                        lower,
                    ),
                    lerpf(-0.35 * roar_peak, -0.10, lower),
                    lerpf(-(1.12 * roar_peak + 0.22), -0.22, lower),
                );
                left_forearm_rot = Quat::from_rotation_x(lerpf(0.45, 0.40, lower));
                left_leg_rot = Quat::from_rotation_x(lerpf(0.58, 0.14, rise));
                left_shin_rot = Quat::from_rotation_x(lerpf(-1.10, -0.22, rise));
                right_leg_rot = Quat::from_rotation_x(lerpf(0.52, -0.12, rise));
                right_shin_rot = Quat::from_rotation_x(lerpf(-1.04, -0.18, rise));
                cape_rot = Quat::from_rotation_x(1.10 * roar_peak);
                // Ember cracks flare across the torso; the buried blade stays dark and smoldering.
                let crack = 0.5 + 0.5 * roar_peak;
                ember_core_emissive = LinearRgba::new(
                    10.0 + 14.0 * crack,
                    3.2 + 5.0 * crack,
                    0.5 + 0.8 * crack,
                    1.0,
                );
                weapon_emissive = LinearRgba::new(0.30, 0.09, 0.02, 1.0);
                eye_boost = 2.4 + 0.9 * roar_peak;
            } else if elapsed < PHASE3_CUTSCENE_CAMERA_RETURN_S {
                // SwordPullAndIgnite (14.0..16.8s): step & lean forward, grip the buried hilt, strain
                // while the flagstones crack, then rip the blade free into the permanent reverse grip.
                let u = ((elapsed - PHASE3_CUTSCENE_SWORD_PULL_S)
                    / (PHASE3_CUTSCENE_CAMERA_RETURN_S - PHASE3_CUTSCENE_SWORD_PULL_S))
                    .clamp(0.0, 1.0);
                let extract_u = (PHASE3_SWORD_EXTRACT_S - PHASE3_CUTSCENE_SWORD_PULL_S)
                    / (PHASE3_CUTSCENE_CAMERA_RETURN_S - PHASE3_CUTSCENE_SWORD_PULL_S);
                let reach = smoothstep((u / (extract_u * 0.55)).min(1.0));
                let strain_u = ((u - extract_u * 0.55) / (extract_u * 0.45)).clamp(0.0, 1.0);
                let whip = strike_whip_curve(((u - extract_u) / 0.16).clamp(0.0, 1.0));
                let settle = smoothstep(((u - extract_u - 0.16) / 0.50).clamp(0.0, 1.0));
                let tremor = (elapsed * 47.0).sin() * 0.045 * strain_u * (1.0 - whip);
                root_offset = Vec3::new(
                    0.0,
                    lerpf(0.04, -0.10, reach) + 0.14 * whip - 0.14 * settle,
                    lerpf(-0.04, -0.20, reach) + 0.10 * whip - 0.10 * settle,
                );
                torso_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(-0.08, 0.62, reach) + 0.10 * strain_u - 1.05 * whip + 0.46 * settle,
                    lerpf(0.0, 0.14, whip) + tremor,
                    0.0,
                );
                head_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.10, -0.10, reach) - 0.30 * whip + 0.40 * settle,
                    lerpf(0.0, -0.16, settle) + tremor,
                    0.0,
                );
                // Right hand reaches down to the buried hilt, wrenches up and out, then settles
                // into the permanent reverse grip.
                let pre = lerpf(0.30, 1.52, reach);
                right_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(pre - 0.55 * whip, 0.12, settle),
                    lerpf(0.10, 0.58, settle) + 0.30 * whip * (1.0 - settle),
                    lerpf(0.22 + 0.80 * whip, 0.34, settle),
                );
                right_forearm_rot = Quat::from_rotation_x(lerpf(
                    lerpf(0.40, 0.25, reach) + 0.9 * whip,
                    0.45,
                    settle,
                ));
                weapon_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(-0.20, -0.66, settle),
                    lerpf(-0.30, -0.74, settle),
                    lerpf(0.20, 0.50, settle),
                );
                left_arm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.30, -0.35, reach) + 0.9 * whip - 0.7 * settle + 0.88 * settle,
                    lerpf(-0.10, -0.55, reach) + 0.20 * settle,
                    lerpf(-0.22, -0.60, reach) - 0.30 * whip + 0.82 * settle,
                );
                left_forearm_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.40, 0.30, reach) + 0.54 * settle,
                    lerpf(0.0, -0.40, settle),
                    0.0,
                );
                left_leg_rot = Quat::from_rotation_x(lerpf(0.14, -0.30, reach) + 0.44 * settle);
                left_shin_rot = Quat::from_rotation_x(lerpf(-0.22, -0.12, reach));
                right_leg_rot = Quat::from_rotation_x(lerpf(-0.12, 0.52, reach) - 0.64 * settle);
                right_shin_rot = Quat::from_rotation_x(lerpf(-0.18, -0.70, reach) + 0.50 * settle);
                cape_rot = Quat::from_rotation_x(0.30 + 1.0 * whip * (1.0 - settle));
                // Smoldering until extraction, then surge into blazing Phase 3 inferno values.
                let ignite =
                    smoothstep(((elapsed - PHASE3_SWORD_EXTRACT_S) / 0.30).clamp(0.0, 1.0));
                let overshoot = 1.0 + 0.6 * (1.0 - settle) * ignite;
                ember_core_emissive = LinearRgba::new(
                    lerpf(14.0, 38.0 * overshoot * p3_flicker, ignite),
                    lerpf(4.6, 16.5 * overshoot * p3_flicker, ignite),
                    lerpf(0.7, 3.8 * overshoot, ignite),
                    1.0,
                );
                weapon_emissive = LinearRgba::new(
                    lerpf(0.30, 13.5 * overshoot * p3_flicker, ignite),
                    lerpf(0.09, 5.2 * overshoot * p3_flicker, ignite),
                    lerpf(0.02, 1.1 * overshoot, ignite),
                    1.0,
                );
                eye_boost = 2.6 + 0.9 * (1.0 - settle);
            } else {
                // CameraReturn (16.8..18.2s): Settle smoothly into Phase 3 reverse-grip stalking guard
                let u = smoothstep(
                    ((elapsed - PHASE3_CUTSCENE_CAMERA_RETURN_S)
                        / (duration - PHASE3_CUTSCENE_CAMERA_RETURN_S).max(0.01))
                    .clamp(0.0, 1.0),
                );
                root_offset = Vec3::new(0.0, lerpf(0.03, 0.0, u), 0.0);
                torso_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(-0.05, -0.07, u),
                    lerpf(0.16, 0.18, u),
                    0.0,
                );
                head_rot = Quat::from_euler(
                    EulerRot::XYZ,
                    lerpf(0.04, 0.05, u),
                    lerpf(-0.16, -0.18, u),
                    0.0,
                );
                right_arm_rot = Quat::from_euler(EulerRot::XYZ, lerpf(0.12, 0.12, u), 0.58, 0.34);
                right_forearm_rot = Quat::from_rotation_x(0.45);
                weapon_rot = Quat::from_euler(EulerRot::XYZ, -0.66, -0.74, 0.50);
                left_arm_rot = Quat::from_euler(EulerRot::XYZ, 0.48, 0.32, 0.22);
                left_forearm_rot = Quat::from_euler(EulerRot::XYZ, 0.84, -0.40, 0.0);
                left_leg_rot = Quat::from_rotation_x(lerpf(0.14, 0.06, u));
                left_shin_rot = Quat::from_rotation_x(lerpf(-0.22, -0.12, u));
                right_leg_rot = Quat::from_rotation_x(lerpf(-0.12, -0.06, u));
                right_shin_rot = Quat::from_rotation_x(lerpf(-0.18, -0.10, u));
                ember_core_emissive = LinearRgba::new(
                    lerpf(38.0, 22.0, u) * p3_flicker,
                    lerpf(16.5, 8.8, u) * p3_flicker,
                    lerpf(3.8, 1.6, u) * p3_flicker,
                    1.0,
                );
                weapon_emissive = LinearRgba::new(
                    lerpf(13.5, 3.4, u) * p3_flicker,
                    lerpf(5.2, 1.05, u) * p3_flicker,
                    lerpf(1.1, 0.16, u) * p3_flicker,
                    1.0,
                );
                eye_boost = lerpf(2.4, 1.8, u);
            }
        }
        ActionState::Dead { elapsed } => {
            let fall = smoothstep((elapsed / 0.82).clamp(0.0, 1.0));
            root_rot = Quat::from_rotation_x(fall * FRAC_PI_2);
            root_offset.y = 0.14 * fall;
            right_arm_rot = Quat::from_rotation_z(-0.85 * fall);
            left_arm_rot = Quat::from_rotation_z(0.85 * fall);
            weapon_emissive = LinearRgba::BLACK;
            ember_core_emissive = LinearRgba::BLACK;
        }
    }

    if let Some(react) = hit_react_opt
        && !matches!(
            *state,
            ActionState::HitStun { .. } | ActionState::Riposted { .. } | ActionState::Dead { .. }
        )
    {
        let w = react.active_weight();
        if w > 0.005 {
            let side = react.local_hit_dir.x.clamp(-1.0, 1.0);
            let front = if react.local_hit_dir.z >= -0.2 {
                1.0
            } else {
                -0.8
            };
            let jolt_torso = Quat::from_euler(
                EulerRot::YXZ,
                side * 0.34 * w,
                front * 0.28 * w,
                -side * 0.16 * w,
            );
            let jolt_head = Quat::from_euler(EulerRot::YXZ, side * 0.22 * w, front * 0.32 * w, 0.0);
            torso_rot = jolt_torso * torso_rot;
            head_rot = jolt_head * head_rot;
            cape_rot = Quat::from_rotation_x(0.32 * w) * cape_rot;
            let flash = (w * 0.85).min(1.0);
            armor_emissive = LinearRgba::new(1.8 * flash, 0.48 * flash, 0.30 * flash, 1.0);
        }
    }

    let snap_to_floor = matches!(
        *state,
        ActionState::Locomotion | ActionState::Parry { .. } | ActionState::Heal { .. }
    );
    let effective_ground_rot = (root_rot * pelvis_rot).normalize();
    root_offset.y = compute_grounded_root_y_offset(
        root_offset.y,
        effective_ground_rot,
        torso_rot,
        left_leg_rot,
        left_shin_rot,
        right_leg_rot,
        right_shin_rot,
        snap_to_floor,
    );

    EvaluatedCombatPose {
        root_offset,
        root_rot,
        pelvis_rot,
        torso_rot,
        spine_lower_rot,
        spine_mid_rot,
        spine_upper_rot,
        head_rot,
        cape_rot,
        clavicle_l_rot,
        clavicle_r_rot,
        right_arm_rot,
        right_forearm_rot,
        weapon_rot,
        left_arm_rot,
        left_forearm_rot,
        left_hand_rot,
        left_leg_rot,
        left_shin_rot,
        left_foot_rot,
        right_leg_rot,
        right_shin_rot,
        right_foot_rot,
        eye_boost,
        armor_emissive,
        weapon_emissive,
        ember_core_emissive,
        shield_emissive,
    }
}
