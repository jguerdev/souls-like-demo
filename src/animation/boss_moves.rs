use std::f32::consts::{PI, TAU};

use bevy::prelude::*;

use crate::animation::pose::{heavy_recovery_curve, smoothstep, strike_whip_curve};
use crate::combat::state::{AttackDef, AttackId};

/// Complete joint pose for an [`ArticulatedRig`](super::ArticulatedRig), interpolated cleanly
/// with quaternion slerp across multi-stage Souls-like wind-ups, whip releases, and recoveries.
#[derive(Debug, Clone, Copy)]
pub struct RigPose {
    pub root_offset: Vec3,
    pub root_rot: Quat,
    pub torso_rot: Quat,
    pub head_rot: Quat,
    pub cape_rot: Quat,
    pub right_arm_rot: Quat,
    pub right_forearm_rot: Quat,
    pub weapon_rot: Quat,
    pub left_arm_rot: Quat,
    pub left_forearm_rot: Quat,
    pub left_leg_rot: Quat,
    pub left_shin_rot: Quat,
    pub right_leg_rot: Quat,
    pub right_shin_rot: Quat,
}

impl RigPose {
    /// Vaelor's commanding neutral combat guard stance.
    pub fn vaelor_guard() -> Self {
        Self {
            root_offset: Vec3::ZERO,
            root_rot: Quat::IDENTITY,
            torso_rot: Quat::from_euler(EulerRot::YXZ, 0.16, -0.05, 0.0),
            head_rot: Quat::from_rotation_y(-0.16),
            cape_rot: Quat::from_rotation_x(0.10),
            right_arm_rot: Quat::from_euler(EulerRot::YXZ, -0.12, 0.24, -0.18),
            right_forearm_rot: Quat::from_rotation_x(0.50),
            weapon_rot: Quat::IDENTITY,
            left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.44, 0.28, 0.16),
            left_forearm_rot: Quat::from_euler(EulerRot::XYZ, 0.74, -0.38, 0.0),
            left_leg_rot: Quat::from_rotation_x(0.08),
            left_shin_rot: Quat::from_rotation_x(-0.14),
            right_leg_rot: Quat::from_rotation_x(-0.08),
            right_shin_rot: Quat::from_rotation_x(-0.12),
        }
    }

    /// Vaelor's commanding Phase 3 reverse-grip stalking guard (abducted right shoulder & pronated
    /// wrist trailing the flaming greatsword cleanly backward-downward outside his right flank).
    pub fn vaelor_phase3_guard() -> Self {
        Self {
            root_offset: Vec3::ZERO,
            root_rot: Quat::IDENTITY,
            torso_rot: Quat::from_euler(EulerRot::XYZ, -0.07, 0.18, 0.0),
            head_rot: Quat::from_euler(EulerRot::XYZ, 0.05, -0.18, 0.0),
            cape_rot: Quat::from_rotation_x(0.10),
            right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.12, 0.58, 0.34),
            right_forearm_rot: Quat::from_rotation_x(0.45),
            weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.66, -0.74, 0.50),
            left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.48, 0.32, 0.22),
            left_forearm_rot: Quat::from_euler(EulerRot::XYZ, 0.84, -0.40, 0.0),
            left_leg_rot: Quat::from_rotation_x(0.08),
            left_shin_rot: Quat::from_rotation_x(-0.14),
            right_leg_rot: Quat::from_rotation_x(-0.08),
            right_shin_rot: Quat::from_rotation_x(-0.12),
        }
    }

    /// Smoothly blends between `self` and `other` by clamped weight `t` using `slerp` on every joint.
    pub fn lerp(&self, other: &Self, t: f32) -> Self {
        let u = t.clamp(0.0, 1.0);
        Self {
            root_offset: self.root_offset.lerp(other.root_offset, u),
            root_rot: self.root_rot.slerp(other.root_rot, u),
            torso_rot: self.torso_rot.slerp(other.torso_rot, u),
            head_rot: self.head_rot.slerp(other.head_rot, u),
            cape_rot: self.cape_rot.slerp(other.cape_rot, u),
            right_arm_rot: self.right_arm_rot.slerp(other.right_arm_rot, u),
            right_forearm_rot: self.right_forearm_rot.slerp(other.right_forearm_rot, u),
            weapon_rot: self.weapon_rot.slerp(other.weapon_rot, u),
            left_arm_rot: self.left_arm_rot.slerp(other.left_arm_rot, u),
            left_forearm_rot: self.left_forearm_rot.slerp(other.left_forearm_rot, u),
            left_leg_rot: self.left_leg_rot.slerp(other.left_leg_rot, u),
            left_shin_rot: self.left_shin_rot.slerp(other.left_shin_rot, u),
            right_leg_rot: self.right_leg_rot.slerp(other.right_leg_rot, u),
            right_shin_rot: self.right_shin_rot.slerp(other.right_shin_rot, u),
        }
    }

    /// Returns a scalar signature distance against another pose (used by tests to verify
    /// every boss move has a visually distinct wind-up and strike silhouette).
    pub fn pose_distance(&self, other: &Self) -> f32 {
        let qdist = |a: Quat, b: Quat| a.angle_between(b);
        (self.root_offset - other.root_offset).length() * 2.0
            + qdist(self.root_rot, other.root_rot)
            + qdist(self.torso_rot, other.torso_rot)
            + qdist(self.right_arm_rot, other.right_arm_rot)
            + qdist(self.right_forearm_rot, other.right_forearm_rot)
            + qdist(self.weapon_rot, other.weapon_rot)
            + qdist(self.left_arm_rot, other.left_arm_rot)
            + qdist(self.left_leg_rot, other.left_leg_rot)
    }
}

/// Output of Vaelor's procedural attack choreographer for a single rendered frame.
#[derive(Debug, Clone, Copy)]
pub struct BossAttackPoseSample {
    pub pose: RigPose,
    pub ember_emissive: LinearRgba,
    pub weapon_emissive: LinearRgba,
    pub eye_boost: f32,
}

/// Souls-like delayed anticipation curve: reaches 92% coil by 64% of wind-up, then holds taut.
fn souls_windup_curve(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    if u < 0.64 {
        let p = u / 0.64;
        0.92 * (1.0 - (1.0 - p) * (1.0 - p))
    } else {
        let p = (u - 0.64) / 0.36;
        0.92 + 0.08 * p
    }
}

/// Normalizes `(elapsed - start) / (end - start)` into `[0, 1]`.
fn phase_t(elapsed: f32, start: f32, end: f32) -> f32 {
    ((elapsed - start) / (end - start).max(0.001)).clamp(0.0, 1.0)
}

/// Evaluates the bespoke full-body animation, wrist blade angle, and emissive telegraph glow
/// for each of Vaelor's 14 unique boss moves (including the 2 flame-charged unblockable specials).
pub fn evaluate_boss_attack_pose(
    move_id: AttackId,
    elapsed: f32,
    def: &AttackDef,
    boss_phase: u8,
    strafe_dir: f32,
) -> BossAttackPoseSample {
    let windup_raw = phase_t(elapsed, 0.0, def.active_start);
    let active_raw = phase_t(elapsed, def.active_start, def.active_end);
    let recovery_raw = phase_t(elapsed, def.active_end, def.total_duration);
    let in_windup = elapsed < def.active_start;
    let in_active = elapsed >= def.active_start && elapsed <= def.active_end;

    let tremor = if in_windup && windup_raw > 0.62 {
        let amp = ((windup_raw - 0.62) / 0.38).clamp(0.0, 1.0);
        (elapsed * 48.0).sin() * 0.032 * amp
    } else {
        0.0
    };

    let mut pose = match move_id {
        AttackId::Cleave1 => {
            anim_cleave1(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::Cleave2 => {
            anim_cleave2(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::OverheadSlam => {
            anim_overhead_slam(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::LungingThrust => {
            anim_lunging_thrust(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::BackstepSweep => {
            anim_backstep_sweep(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::PommelBash => {
            anim_pommel_bash(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::ExecutionerUppercut => {
            anim_executioner_uppercut(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::SidestepSlash => anim_sidestep_slash(
            in_windup,
            in_active,
            windup_raw,
            active_raw,
            recovery_raw,
            strafe_dir,
        ),
        AttackId::WhirlwindTempest => {
            anim_whirlwind_tempest(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::FeintBackhopThrust => {
            anim_feint_backhop_thrust(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::EarthshakerSweep => {
            anim_earthshaker_sweep(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::AshJumpSlam => {
            anim_ash_jump_slam(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::CinderChargeSlash => {
            anim_cinder_charge_slash(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::InfernoExecutionSlam => {
            anim_inferno_execution_slam(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::CataclysmicFlameFissure => anim_cataclysmic_flame_fissure(
            in_windup,
            in_active,
            windup_raw,
            active_raw,
            recovery_raw,
        ),
        AttackId::TectonicInfernoSlam => {
            anim_tectonic_inferno_slam(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        AttackId::DemonicEmberRampage => anim_demonic_ember_rampage(
            in_windup,
            in_active,
            windup_raw,
            active_raw,
            recovery_raw,
            strafe_dir,
        ),
        AttackId::VolcanicUproot => {
            anim_volcanic_uproot(in_windup, in_active, windup_raw, active_raw, recovery_raw)
        }
        _ => RigPose::vaelor_guard(),
    };

    // When Vaelor uses legacy Phase 1/2 moves during Phase 3 with his reverse-held greatsword,
    // adjust wrist pronation/clearance slightly so the blazing blade sweeps naturally clear of
    // his forearm and elbow throughout the swing.
    if boss_phase >= 3 && !move_id.is_phase3_move() {
        pose.weapon_rot =
            (pose.weapon_rot * Quat::from_euler(EulerRot::XYZ, -0.24, -0.45, 0.34)).normalize();
    }

    if tremor.abs() > 1e-5 {
        pose.torso_rot = Quat::from_rotation_y(tremor) * pose.torso_rot;
        pose.right_arm_rot = Quat::from_rotation_z(tremor * 1.4) * pose.right_arm_rot;
    }

    let phase3_flicker = 0.90 + 0.14 * (elapsed * 29.0).sin().abs();
    let base_ember = if boss_phase >= 3 {
        LinearRgba::new(
            28.0 * phase3_flicker,
            11.5 * phase3_flicker,
            2.4 * phase3_flicker,
            1.0,
        )
    } else if boss_phase >= 2 {
        LinearRgba::new(11.0, 3.2, 0.45, 1.0)
    } else {
        LinearRgba::BLACK
    };
    let base_weapon = if boss_phase >= 3 {
        LinearRgba::new(
            8.5 * phase3_flicker,
            3.1 * phase3_flicker,
            0.55 * phase3_flicker,
            1.0,
        )
    } else if boss_phase >= 2 {
        LinearRgba::new(2.2, 0.65, 0.12, 1.0)
    } else {
        LinearRgba::BLACK
    };

    let (ember_emissive, weapon_emissive, eye_boost) =
        if let Some(ignite_t) = move_id.flame_ignition_time(def) {
            if elapsed < ignite_t {
                // Subtle heat building along the greatsword fuller during early stance charge
                let charge_u = (elapsed / ignite_t.max(0.01)).clamp(0.0, 1.0);
                let pulse = 0.90 + 0.10 * (elapsed * 18.0).sin().abs();
                let simmer_ember = LinearRgba::new(
                    (2.8 + 5.2 * charge_u) * pulse,
                    (0.45 + 1.15 * charge_u) * pulse,
                    0.08 + 0.16 * charge_u,
                    1.0,
                );
                let simmer_weap = LinearRgba::new(
                    (0.25 + 0.95 * charge_u) * pulse,
                    (0.06 + 0.24 * charge_u) * pulse,
                    0.02 + 0.05 * charge_u,
                    1.0,
                );
                (
                    LinearRgba::new(
                        base_ember.red.max(simmer_ember.red),
                        base_ember.green.max(simmer_ember.green),
                        base_ember.blue.max(simmer_ember.blue),
                        1.0,
                    ),
                    LinearRgba::new(
                        base_weapon.red.max(simmer_weap.red),
                        base_weapon.green.max(simmer_weap.green),
                        base_weapon.blue.max(simmer_weap.blue),
                        1.0,
                    ),
                    1.12 + 0.32 * charge_u,
                )
            } else if elapsed <= def.active_end {
                // Moment-before-strike sword ignition: entire blade bursts into incandescent fire!
                let since_ignite = (elapsed - ignite_t).max(0.0);
                let flare_burst = 1.0 + 0.45 * (-since_ignite * 6.5).exp();
                let flicker = 0.92 + 0.14 * (elapsed * 38.0).sin().abs();
                let gain = flare_burst * flicker;
                (
                    LinearRgba::new(40.0 * gain, 17.5 * gain, 4.4 * flicker, 1.0),
                    LinearRgba::new(15.5 * gain, 6.2 * gain, 1.35 * flicker, 1.0),
                    2.35 * flicker,
                )
            } else {
                let fade = (1.0 - recovery_raw * 1.65).max(0.0);
                let ember = LinearRgba::new(
                    base_ember.red.max(18.0 * fade),
                    base_ember.green.max(6.2 * fade),
                    base_ember.blue.max(1.2 * fade),
                    1.0,
                );
                let weap = LinearRgba::new(
                    base_weapon.red.max(6.5 * fade),
                    base_weapon.green.max(2.1 * fade),
                    base_weapon.blue.max(0.38 * fade),
                    1.0,
                );
                (ember, weap, 1.0 + 0.45 * fade)
            }
        } else if elapsed < def.active_end {
            let intensity = if in_active {
                1.15
            } else {
                windup_raw.powf(0.70)
            };
            let telegraph = if !def.parryable {
                // Unparryable heavy/shockwave: blazing molten crimson-orange warning
                LinearRgba::new(18.0 * intensity, 2.4 * intensity, 0.25, 1.0)
            } else if matches!(
                move_id,
                AttackId::FeintBackhopThrust | AttackId::SidestepSlash
            ) {
                // Trickster/flank moves: bright amber-white glint at peak tension
                LinearRgba::new(13.5 * intensity, 8.8 * intensity, 2.6 * intensity, 1.0)
            } else {
                // Parryable greatsword strikes: warm golden-amber telegraph
                LinearRgba::new(11.5 * intensity, 6.2 * intensity, 1.2 * intensity, 1.0)
            };
            let ember = LinearRgba::new(
                base_ember.red.max(telegraph.red),
                base_ember.green.max(telegraph.green),
                base_ember.blue.max(telegraph.blue),
                1.0,
            );
            let weap = LinearRgba::new(
                base_weapon.red.max(telegraph.red * 0.26),
                base_weapon.green.max(telegraph.green * 0.26),
                base_weapon.blue.max(telegraph.blue * 0.26),
                1.0,
            );
            (ember, weap, 1.0 + intensity * 0.85)
        } else {
            let fade = (1.0 - recovery_raw * 2.0).max(0.0);
            let ember = LinearRgba::new(
                base_ember.red.max(5.5 * fade),
                base_ember.green.max(1.8 * fade),
                base_ember.blue.max(0.35 * fade),
                1.0,
            );
            let weap = LinearRgba::new(
                base_weapon.red.max(1.4 * fade),
                base_weapon.green.max(0.45 * fade),
                base_weapon.blue.max(0.10 * fade),
                1.0,
            );
            (ember, weap, 1.0)
        };

    BossAttackPoseSample {
        pose,
        ember_emissive,
        weapon_emissive,
        eye_boost,
    }
}

/// Move 1 — `Cleave1` (Ashen Greatsword Hew): deep right-hip coil pulling the blade low and wide
/// behind the right flank, then unleashing a sweeping diagonal low-right to high-left cleave.
fn anim_cleave1(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let wind_coil = RigPose {
        root_offset: Vec3::new(0.06, -0.15, 0.14),
        root_rot: Quat::from_rotation_y(-0.28),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -1.08, 0.16, -0.18),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.18, -0.12, 0.08),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.28, 0.42, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -1.05, 0.88, -1.15),
        right_forearm_rot: Quat::from_rotation_x(0.76),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.58, -0.22, -0.42),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.56, 0.88, 0.24),
        left_forearm_rot: Quat::from_rotation_x(0.95),
        left_leg_rot: Quat::from_rotation_x(0.42),
        left_shin_rot: Quat::from_rotation_x(-0.68),
        right_leg_rot: Quat::from_rotation_x(-0.48),
        right_shin_rot: Quat::from_rotation_x(-0.46),
    };
    let strike_mid = RigPose {
        root_offset: Vec3::new(-0.04, -0.22, -0.18),
        root_rot: Quat::from_rotation_y(0.18),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.25, -0.28, 0.08),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.32, 0.20, 0.0),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.72, -0.20, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 0.12, 1.32, -0.96),
        right_forearm_rot: Quat::from_rotation_x(0.16),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.05, 0.12, -0.22),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.22, 0.15, 0.65),
        left_forearm_rot: Quat::from_rotation_x(0.45),
        left_leg_rot: Quat::from_rotation_x(0.62),
        left_shin_rot: Quat::from_rotation_x(-0.92),
        right_leg_rot: Quat::from_rotation_x(-0.56),
        right_shin_rot: Quat::from_rotation_x(-0.42),
    };
    let follow = RigPose {
        root_offset: Vec3::new(-0.08, -0.14, -0.24),
        root_rot: Quat::from_rotation_y(0.42),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.98, -0.16, 0.22),
        head_rot: Quat::from_euler(EulerRot::YXZ, -1.16, 0.12, -0.10),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.64, -0.58, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 1.08, 1.46, -0.78),
        right_forearm_rot: Quat::from_rotation_x(0.14),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.82, 0.35, 0.25),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.18, -0.35, 0.82),
        left_forearm_rot: Quat::from_rotation_x(0.32),
        left_leg_rot: Quat::from_rotation_x(0.56),
        left_shin_rot: Quat::from_rotation_x(-0.78),
        right_leg_rot: Quat::from_rotation_x(-0.52),
        right_shin_rot: Quat::from_rotation_x(-0.36),
    };

    if in_windup {
        guard.lerp(&wind_coil, souls_windup_curve(windup_raw))
    } else if in_active {
        let w = strike_whip_curve(active_raw);
        if w < 0.45 {
            wind_coil.lerp(&strike_mid, w / 0.45)
        } else {
            strike_mid.lerp(&follow, (w - 0.45) / 0.55)
        }
    } else {
        follow.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.16))
    }
}

/// Move 2 — `Cleave2` (Backhand Sever): inverted two-handed tuck over left shoulder with deep knee dip,
/// exploding into a ferocious reverse horizontal sweep left-to-right.
fn anim_cleave2(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let wind_left = RigPose {
        root_offset: Vec3::new(-0.08, -0.22, 0.12),
        root_rot: Quat::from_rotation_y(0.38),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 1.06, -0.22, 0.20),
        head_rot: Quat::from_euler(EulerRot::YXZ, -1.24, 0.16, -0.10),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.36, -0.48, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 1.12, 1.38, 0.82),
        right_forearm_rot: Quat::from_rotation_x(1.02),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.45, 0.55, 0.95),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.05, -0.35, 0.15),
        left_forearm_rot: Quat::from_rotation_x(1.15),
        left_leg_rot: Quat::from_rotation_x(-0.42),
        left_shin_rot: Quat::from_rotation_x(-0.56),
        right_leg_rot: Quat::from_rotation_x(0.58),
        right_shin_rot: Quat::from_rotation_x(-0.92),
    };
    let sever_mid = RigPose {
        root_offset: Vec3::new(0.02, -0.16, -0.20),
        root_rot: Quat::from_rotation_y(-0.14),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.22, -0.12, -0.10),
        head_rot: Quat::from_euler(EulerRot::YXZ, 0.28, 0.08, 0.0),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.74, 0.22, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -0.16, 1.48, 0.98),
        right_forearm_rot: Quat::from_rotation_x(0.14),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.18, -0.10, 0.65),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.72, 0.42, 0.45),
        left_forearm_rot: Quat::from_rotation_x(0.55),
        left_leg_rot: Quat::from_rotation_x(-0.52),
        left_shin_rot: Quat::from_rotation_x(-0.46),
        right_leg_rot: Quat::from_rotation_x(0.60),
        right_shin_rot: Quat::from_rotation_x(-0.84),
    };
    let follow_right = RigPose {
        root_offset: Vec3::new(0.10, -0.08, -0.24),
        root_rot: Quat::from_rotation_y(-0.48),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -1.04, 0.14, -0.24),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.28, -0.10, 0.12),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.68, 0.62, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -1.14, 1.18, 1.18),
        right_forearm_rot: Quat::from_rotation_x(0.12),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.96, -0.35, 0.45),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.28, 0.58, 0.72),
        left_forearm_rot: Quat::from_rotation_x(0.62),
        left_leg_rot: Quat::from_rotation_x(-0.46),
        left_shin_rot: Quat::from_rotation_x(-0.40),
        right_leg_rot: Quat::from_rotation_x(0.54),
        right_shin_rot: Quat::from_rotation_x(-0.74),
    };

    if in_windup {
        guard.lerp(&wind_left, souls_windup_curve(windup_raw))
    } else if in_active {
        let w = strike_whip_curve(active_raw);
        if w < 0.48 {
            wind_left.lerp(&sever_mid, w / 0.48)
        } else {
            sever_mid.lerp(&follow_right, (w - 0.48) / 0.52)
        }
    } else {
        follow_right.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.18))
    }
}

/// Move 3 — `OverheadSlam` (Warden's Judgment): steps wide, hefts greatsword vertically overhead with
/// both hands arched skyward, then crashes blade straight into the flagstones with heavy blade-pull.
fn anim_overhead_slam(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let heft_mid = RigPose {
        root_offset: Vec3::new(0.0, -0.18, 0.12),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.08, 0.16, 0.0),
        head_rot: Quat::from_rotation_x(0.12),
        cape_rot: Quat::from_rotation_x(0.24),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.85, -0.22, -0.18),
        right_forearm_rot: Quat::from_rotation_x(0.95),
        weapon_rot: Quat::from_rotation_x(-0.45),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.72, 0.36, 0.24),
        left_forearm_rot: Quat::from_rotation_x(1.05),
        left_leg_rot: Quat::from_rotation_x(0.32),
        left_shin_rot: Quat::from_rotation_x(-0.56),
        right_leg_rot: Quat::from_rotation_x(-0.34),
        right_shin_rot: Quat::from_rotation_x(-0.48),
    };
    let zenith_hold = RigPose {
        root_offset: Vec3::new(0.0, -0.10, 0.20),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.04, 0.44, 0.0),
        head_rot: Quat::from_rotation_x(0.26),
        cape_rot: Quat::from_rotation_x(0.42),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.86, -0.20, -0.12),
        right_forearm_rot: Quat::from_rotation_x(0.72),
        weapon_rot: Quat::from_rotation_x(-0.78),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.68, 0.42, 0.28),
        left_forearm_rot: Quat::from_rotation_x(0.84),
        left_leg_rot: Quat::from_rotation_x(0.42),
        left_shin_rot: Quat::from_rotation_x(-0.62),
        right_leg_rot: Quat::from_rotation_x(-0.44),
        right_shin_rot: Quat::from_rotation_x(-0.52),
    };
    let slam_embed = RigPose {
        root_offset: Vec3::new(0.0, -0.34, -0.30),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.06, -0.78, 0.0),
        head_rot: Quat::from_rotation_x(0.46),
        cape_rot: Quat::from_rotation_x(0.95),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.62, -0.18, -0.08),
        right_forearm_rot: Quat::from_rotation_x(0.10),
        weapon_rot: Quat::from_rotation_x(-1.12),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.56, 0.34, 0.24),
        left_forearm_rot: Quat::from_rotation_x(0.18),
        left_leg_rot: Quat::from_rotation_x(0.78),
        left_shin_rot: Quat::from_rotation_x(-1.32),
        right_leg_rot: Quat::from_rotation_x(-0.64),
        right_shin_rot: Quat::from_rotation_x(-0.88),
    };

    if in_windup {
        let w = souls_windup_curve(windup_raw);
        if w < 0.42 {
            guard.lerp(&heft_mid, w / 0.42)
        } else {
            heft_mid.lerp(&zenith_hold, (w - 0.42) / 0.58)
        }
    } else if in_active {
        zenith_hold.lerp(&slam_embed, strike_whip_curve(active_raw))
    } else {
        slam_embed.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.30))
    }
}

/// Move 4 — `LungingThrust` (Cinder Skewering Charge): predatory low sprinter's crouch with greatsword
/// cocked horizontally along right hip like a jousting lance, blasting forward in full extension.
fn anim_lunging_thrust(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let lance_coil = RigPose {
        root_offset: Vec3::new(0.04, -0.34, 0.24),
        root_rot: Quat::from_rotation_y(-0.36),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.82, -0.42, -0.12),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.06, 0.36, 0.06),
        cape_rot: Quat::from_rotation_x(0.54),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.58, -0.22, -0.14),
        right_forearm_rot: Quat::from_rotation_x(1.62),
        weapon_rot: Quat::from_rotation_x(-0.78),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.38, 0.24, 0.12),
        left_forearm_rot: Quat::from_rotation_x(0.22),
        left_leg_rot: Quat::from_rotation_x(0.84),
        left_shin_rot: Quat::from_rotation_x(-1.46),
        right_leg_rot: Quat::from_rotation_x(-0.72),
        right_shin_rot: Quat::from_rotation_x(-0.78),
    };
    let skewer_extend = RigPose {
        root_offset: Vec3::new(0.0, -0.26, -0.38),
        root_rot: Quat::from_rotation_y(0.18),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.34, -0.64, 0.06),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.46, 0.56, 0.0),
        cape_rot: Quat::from_rotation_x(1.18),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.62, -0.06, -0.04),
        right_forearm_rot: Quat::from_rotation_x(0.06),
        weapon_rot: Quat::from_rotation_x(-1.38),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.68, 0.42, 0.72),
        left_forearm_rot: Quat::from_rotation_x(0.32),
        left_leg_rot: Quat::from_rotation_x(0.88),
        left_shin_rot: Quat::from_rotation_x(-1.24),
        right_leg_rot: Quat::from_rotation_x(-0.88),
        right_shin_rot: Quat::from_rotation_x(-0.46),
    };

    if in_windup {
        guard.lerp(&lance_coil, souls_windup_curve(windup_raw))
    } else if in_active {
        lance_coil.lerp(&skewer_extend, strike_whip_curve(active_raw))
    } else {
        skewer_extend.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.22))
    }
}

/// Move 5 — `BackstepSweep` (Disengaging Crescent): coils tight inward, then unleashes a sweeping 360°
/// spin while vaulting backward off the ground with legs tucked and cape flaring.
fn anim_backstep_sweep(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let coil = RigPose {
        root_offset: Vec3::new(0.0, -0.24, -0.08),
        root_rot: Quat::from_rotation_y(-0.88),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.52, -0.32, -0.14),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.12, 0.22, 0.0),
        cape_rot: Quat::from_rotation_x(0.44),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.05, -0.55, -1.08),
        right_forearm_rot: Quat::from_rotation_x(0.92),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.95, 0.0, -0.35),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.42, 0.64, 0.62),
        left_forearm_rot: Quat::from_rotation_x(0.68),
        left_leg_rot: Quat::from_rotation_x(0.58),
        left_shin_rot: Quat::from_rotation_x(-0.98),
        right_leg_rot: Quat::from_rotation_x(-0.46),
        right_shin_rot: Quat::from_rotation_x(-0.62),
    };

    if in_windup {
        return guard.lerp(&coil, souls_windup_curve(windup_raw));
    }

    if in_active {
        let w = strike_whip_curve(active_raw);
        let spin = -0.88 + w * (TAU + 0.55);
        return RigPose {
            root_offset: Vec3::new(0.0, -0.16, 0.14 * w),
            root_rot: Quat::from_rotation_y(spin),
            torso_rot: Quat::from_euler(EulerRot::YXZ, 0.35, -0.38, -0.22),
            head_rot: Quat::from_rotation_y(-0.25),
            cape_rot: Quat::from_euler(EulerRot::XYZ, 0.96, -0.52, 0.0),
            right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.38, 0.12, -1.28),
            right_forearm_rot: Quat::from_rotation_x(0.08),
            weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.35, 0.0, -0.25),
            left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.20, 0.48, 0.92),
            left_forearm_rot: Quat::from_rotation_x(0.35),
            left_leg_rot: Quat::from_rotation_x(0.68),
            left_shin_rot: Quat::from_rotation_x(-1.18),
            right_leg_rot: Quat::from_rotation_x(-0.42),
            right_shin_rot: Quat::from_rotation_x(-0.92),
        };
    }

    let land_brace = RigPose {
        root_offset: Vec3::new(0.0, -0.22, 0.16),
        root_rot: Quat::from_rotation_y(-0.33),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.32, -0.24, 0.0),
        head_rot: Quat::from_rotation_y(-0.22),
        cape_rot: Quat::from_rotation_x(0.68),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.78, 0.35, -0.65),
        right_forearm_rot: Quat::from_rotation_x(0.45),
        weapon_rot: Quat::from_rotation_x(-0.62),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.55, 0.35, 0.48),
        left_forearm_rot: Quat::from_rotation_x(0.75),
        left_leg_rot: Quat::from_rotation_x(0.64),
        left_shin_rot: Quat::from_rotation_x(-1.10),
        right_leg_rot: Quat::from_rotation_x(-0.56),
        right_shin_rot: Quat::from_rotation_x(-0.72),
    };
    land_brace.lerp(&guard, smoothstep(recovery_raw))
}

/// Move 6 — `PommelBash` (Iron Hilt Breaker): flips blade backward along the forearm so the heavy
/// crossguard/pommel and armored left shoulder drive straight forward in a vicious guard-break.
fn anim_pommel_bash(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let hilt_brace = RigPose {
        root_offset: Vec3::new(0.0, -0.22, 0.16),
        root_rot: Quat::from_rotation_y(-0.42),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.58, -0.26, -0.18),
        head_rot: Quat::from_euler(EulerRot::YXZ, 0.88, 0.20, 0.10),
        cape_rot: Quat::from_rotation_x(0.32),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.72, -0.45, -0.42),
        right_forearm_rot: Quat::from_rotation_x(1.58),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 2.32, 0.15, 0.25),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.96, -0.42, -0.22),
        left_forearm_rot: Quat::from_rotation_x(1.42),
        left_leg_rot: Quat::from_rotation_x(0.56),
        left_shin_rot: Quat::from_rotation_x(-0.94),
        right_leg_rot: Quat::from_rotation_x(-0.54),
        right_shin_rot: Quat::from_rotation_x(-0.62),
    };
    let bash_impact = RigPose {
        root_offset: Vec3::new(0.0, -0.18, -0.32),
        root_rot: Quat::from_rotation_y(0.32),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.56, -0.44, 0.16),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.78, 0.36, -0.08),
        cape_rot: Quat::from_rotation_x(0.86),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.54, 0.28, 0.12),
        right_forearm_rot: Quat::from_rotation_x(0.68),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 2.48, 0.0, 0.10),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.48, -0.28, -0.14),
        left_forearm_rot: Quat::from_rotation_x(0.84),
        left_leg_rot: Quat::from_rotation_x(0.68),
        left_shin_rot: Quat::from_rotation_x(-1.05),
        right_leg_rot: Quat::from_rotation_x(-0.74),
        right_shin_rot: Quat::from_rotation_x(-0.48),
    };

    if in_windup {
        guard.lerp(&hilt_brace, souls_windup_curve(windup_raw))
    } else if in_active {
        hilt_brace.lerp(&bash_impact, strike_whip_curve(active_raw))
    } else {
        bash_impact.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.20))
    }
}

/// Move 7 — `ExecutionerUppercut` (Gravelord Drag & Launch): drops the greatsword tip all the way to
/// the stone floor while stalking low, then rips the blade vertically skyward in a leaping launch.
fn anim_executioner_uppercut(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let ground_drag = RigPose {
        root_offset: Vec3::new(0.08, -0.34, 0.08),
        root_rot: Quat::from_rotation_y(-0.34),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.74, -0.62, -0.24),
        head_rot: Quat::from_euler(EulerRot::YXZ, 0.94, 0.56, 0.14),
        cape_rot: Quat::from_rotation_x(0.58),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.62, -0.24, 0.32),
        right_forearm_rot: Quat::from_rotation_x(0.18),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.18, 0.0, 0.12),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.88, -0.18, -0.18),
        left_forearm_rot: Quat::from_rotation_x(0.82),
        left_leg_rot: Quat::from_rotation_x(0.76),
        left_shin_rot: Quat::from_rotation_x(-1.38),
        right_leg_rot: Quat::from_rotation_x(-0.68),
        right_shin_rot: Quat::from_rotation_x(-0.74),
    };
    let rip_mid = RigPose {
        root_offset: Vec3::new(0.0, -0.12, -0.22),
        root_rot: Quat::from_rotation_y(0.06),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.12, -0.04, -0.06),
        head_rot: Quat::from_rotation_x(0.12),
        cape_rot: Quat::from_rotation_x(0.88),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.35, -0.14, -0.06),
        right_forearm_rot: Quat::from_rotation_x(0.12),
        weapon_rot: Quat::from_rotation_x(-1.34),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.15, 0.34, 0.24),
        left_forearm_rot: Quat::from_rotation_x(0.32),
        left_leg_rot: Quat::from_rotation_x(0.52),
        left_shin_rot: Quat::from_rotation_x(-0.78),
        right_leg_rot: Quat::from_rotation_x(-0.56),
        right_shin_rot: Quat::from_rotation_x(-0.42),
    };
    let sky_launch = RigPose {
        root_offset: Vec3::new(-0.04, 0.06, -0.28),
        root_rot: Quat::from_rotation_y(0.28),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.42, 0.56, 0.14),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.58, -0.32, 0.0),
        cape_rot: Quat::from_rotation_x(0.92),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.92, 0.16, -0.10),
        right_forearm_rot: Quat::from_rotation_x(0.14),
        weapon_rot: Quat::from_rotation_x(-1.32),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.48, 0.44, 0.32),
        left_forearm_rot: Quat::from_rotation_x(0.38),
        left_leg_rot: Quat::from_rotation_x(0.32),
        left_shin_rot: Quat::from_rotation_x(-0.52),
        right_leg_rot: Quat::from_rotation_x(-0.44),
        right_shin_rot: Quat::from_rotation_x(-0.58),
    };

    if in_windup {
        guard.lerp(&ground_drag, souls_windup_curve(windup_raw))
    } else if in_active {
        let w = strike_whip_curve(active_raw);
        if w < 0.45 {
            ground_drag.lerp(&rip_mid, w / 0.45)
        } else {
            rip_mid.lerp(&sky_launch, (w - 0.45) / 0.55)
        }
    } else {
        sky_launch.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.22))
    }
}

/// Move 8 — `SidestepSlash` (Phantom Strafe Cut): leans sharply into a low lateral dash-glide with
/// blade swept horizontally behind the trailing hip, then snaps inward with a blindside cut.
fn anim_sidestep_slash(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
    strafe_dir: f32,
) -> RigPose {
    let s = if strafe_dir < 0.0 { -1.0 } else { 1.0 };
    let guard = RigPose::vaelor_guard();
    let glide_lean = RigPose {
        root_offset: Vec3::new(0.12 * s, -0.28, 0.06),
        root_rot: Quat::from_euler(EulerRot::YXZ, -0.52 * s, -0.10, -0.26 * s),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.78 * s, -0.36, -0.24 * s),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.18 * s, 0.28, 0.22 * s),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.78, -0.68 * s, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -0.92 * s, 0.76, -1.24 * s),
        right_forearm_rot: Quat::from_rotation_x(0.42),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.24, -0.18 * s, -0.35 * s),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.62, 0.54 * s, 0.62),
        left_forearm_rot: Quat::from_rotation_x(0.88),
        left_leg_rot: Quat::from_rotation_x(0.68),
        left_shin_rot: Quat::from_rotation_x(-1.18),
        right_leg_rot: Quat::from_rotation_x(-0.56),
        right_shin_rot: Quat::from_rotation_x(-0.88),
    };
    let blindside_cut = RigPose {
        root_offset: Vec3::new(-0.08 * s, -0.20, -0.28),
        root_rot: Quat::from_euler(EulerRot::YXZ, 0.44 * s, 0.0, 0.16 * s),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.96 * s, -0.34, 0.20 * s),
        head_rot: Quat::from_euler(EulerRot::YXZ, -1.22 * s, 0.26, -0.16 * s),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.88, 0.64 * s, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 1.08 * s, 1.42, -0.88 * s),
        right_forearm_rot: Quat::from_rotation_x(0.10),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.32, 0.22 * s, 0.25 * s),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.28, -0.35 * s, 0.85),
        left_forearm_rot: Quat::from_rotation_x(0.28),
        left_leg_rot: Quat::from_rotation_x(0.74),
        left_shin_rot: Quat::from_rotation_x(-1.02),
        right_leg_rot: Quat::from_rotation_x(-0.68),
        right_shin_rot: Quat::from_rotation_x(-0.52),
    };

    if in_windup {
        guard.lerp(&glide_lean, souls_windup_curve(windup_raw))
    } else if in_active {
        glide_lean.lerp(&blindside_cut, strike_whip_curve(active_raw))
    } else {
        blindside_cut.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.18))
    }
}

/// Move 9 — `WhirlwindTempest` (Ashstorm Cyclone): plants wide with counterweight coil, then erupts
/// into an advancing 720° double-rotation spinning cyclone with blade extended straight outward.
fn anim_whirlwind_tempest(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let cyclone_coil = RigPose {
        root_offset: Vec3::new(0.0, -0.30, 0.12),
        root_rot: Quat::from_rotation_y(-1.32),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.68, -0.36, -0.24),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.45, 0.26, 0.12),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.42, 0.65, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.18, -0.45, -1.35),
        right_forearm_rot: Quat::from_rotation_x(0.55),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.42, 0.0, -0.15),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.12, 0.68, 0.92),
        left_forearm_rot: Quat::from_rotation_x(0.35),
        left_leg_rot: Quat::from_rotation_x(0.72),
        left_shin_rot: Quat::from_rotation_x(-1.28),
        right_leg_rot: Quat::from_rotation_x(-0.62),
        right_shin_rot: Quat::from_rotation_x(-0.82),
    };

    if in_windup {
        return guard.lerp(&cyclone_coil, souls_windup_curve(windup_raw));
    }

    if in_active {
        // Two full 360-degree revolutions (720 degrees) while advancing
        let spin_prog = 0.25 * active_raw + 0.75 * smoothstep(active_raw);
        let spin_angle = -1.32 + spin_prog * (2.0 * TAU + 1.02);
        let wobble = (active_raw * 2.0 * TAU).sin() * 0.14;
        return RigPose {
            root_offset: Vec3::new(0.0, -0.22 + wobble * 0.2, -0.10),
            root_rot: Quat::from_rotation_y(spin_angle),
            torso_rot: Quat::from_euler(EulerRot::YXZ, 0.42, -0.40, -0.26),
            head_rot: Quat::from_rotation_x(0.24),
            cape_rot: Quat::from_euler(EulerRot::XYZ, 1.24, -0.78, 0.0),
            right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.48, 0.08, -1.44),
            right_forearm_rot: Quat::from_rotation_x(0.05),
            weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.52, 0.0, 0.0),
            left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.85, 0.42, 1.18),
            left_forearm_rot: Quat::from_rotation_x(0.18),
            left_leg_rot: Quat::from_rotation_x(0.62 + wobble),
            left_shin_rot: Quat::from_rotation_x(-1.05),
            right_leg_rot: Quat::from_rotation_x(-0.56 - wobble),
            right_shin_rot: Quat::from_rotation_x(-0.88),
        };
    }

    let spin_finish = RigPose {
        root_offset: Vec3::new(0.0, -0.24, -0.14),
        root_rot: Quat::from_rotation_y(-0.30),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.65, -0.28, -0.12),
        head_rot: Quat::from_rotation_y(-0.55),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.92, -0.45, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.12, 0.48, -0.96),
        right_forearm_rot: Quat::from_rotation_x(0.28),
        weapon_rot: Quat::from_rotation_x(-1.10),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.42, 0.45, 0.78),
        left_forearm_rot: Quat::from_rotation_x(0.55),
        left_leg_rot: Quat::from_rotation_x(0.64),
        left_shin_rot: Quat::from_rotation_x(-1.06),
        right_leg_rot: Quat::from_rotation_x(-0.58),
        right_shin_rot: Quat::from_rotation_x(-0.62),
    };
    spin_finish.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.24))
}

/// Move 10 — `FeintBackhopThrust` (Warden's Feint & Rebound): hops backward raising the sword in a
/// deceptive high-guard bait, snaps into a taut crouched two-handed impale stance, then rockets forward.
fn anim_feint_backhop_thrust(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let bait_high = RigPose {
        root_offset: Vec3::new(0.0, -0.06, 0.18),
        root_rot: Quat::from_rotation_y(0.18),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.24, 0.34, 0.08),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.26, -0.18, 0.0),
        cape_rot: Quat::from_rotation_x(0.76),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.38, -0.32, -0.35),
        right_forearm_rot: Quat::from_rotation_x(0.84),
        weapon_rot: Quat::from_rotation_x(-0.55),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.56, 0.45, 0.28),
        left_forearm_rot: Quat::from_rotation_x(0.92),
        left_leg_rot: Quat::from_rotation_x(0.62),
        left_shin_rot: Quat::from_rotation_x(-1.18),
        right_leg_rot: Quat::from_rotation_x(-0.34),
        right_shin_rot: Quat::from_rotation_x(-0.88),
    };
    let coiled_crouch = RigPose {
        root_offset: Vec3::new(0.0, -0.38, 0.26),
        root_rot: Quat::from_rotation_y(-0.22),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.46, -0.54, -0.08),
        head_rot: Quat::from_euler(EulerRot::YXZ, 0.62, 0.48, 0.0),
        cape_rot: Quat::from_rotation_x(0.46),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.22, -0.16, -0.06),
        right_forearm_rot: Quat::from_rotation_x(1.72),
        weapon_rot: Quat::from_rotation_x(-1.05),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.28, -0.24, -0.18),
        left_forearm_rot: Quat::from_rotation_x(1.64),
        left_leg_rot: Quat::from_rotation_x(0.96),
        left_shin_rot: Quat::from_rotation_x(-1.68),
        right_leg_rot: Quat::from_rotation_x(-0.76),
        right_shin_rot: Quat::from_rotation_x(-0.96),
    };
    let two_hand_impale = RigPose {
        root_offset: Vec3::new(0.0, -0.22, -0.42),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.14, -0.72, 0.0),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.16, 0.62, 0.0),
        cape_rot: Quat::from_rotation_x(1.26),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.66, -0.14, -0.06),
        right_forearm_rot: Quat::from_rotation_x(0.06),
        weapon_rot: Quat::from_rotation_x(-1.46),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.54, 0.34, 0.18),
        left_forearm_rot: Quat::from_rotation_x(0.24),
        left_leg_rot: Quat::from_rotation_x(0.92),
        left_shin_rot: Quat::from_rotation_x(-1.26),
        right_leg_rot: Quat::from_rotation_x(-0.92),
        right_shin_rot: Quat::from_rotation_x(-0.42),
    };

    if in_windup {
        if windup_raw < 0.36 {
            guard.lerp(&bait_high, smoothstep(windup_raw / 0.36))
        } else if windup_raw < 0.72 {
            bait_high.lerp(&coiled_crouch, smoothstep((windup_raw - 0.36) / 0.36))
        } else {
            // Taut pause coiled low before bursting into the thrust
            coiled_crouch
        }
    } else if in_active {
        coiled_crouch.lerp(&two_hand_impale, strike_whip_curve(active_raw))
    } else {
        two_hand_impale.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.24))
    }
}

/// Move 11 — `EarthshakerSweep` (Shattering Ground Rend): plunges the greatsword tip straight down into
/// the stone floor during early wind-up, leans behind the hilt to crack the stone, then rips it
/// out in a blistering low 270° earth-shattering shockwave sweep.
fn anim_earthshaker_sweep(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let plunge_stone = RigPose {
        root_offset: Vec3::new(0.0, -0.34, -0.10),
        root_rot: Quat::from_rotation_y(-0.22),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.36, -0.68, -0.10),
        head_rot: Quat::from_euler(EulerRot::YXZ, 0.48, 0.54, 0.0),
        cape_rot: Quat::from_rotation_x(0.42),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.68, -0.24, -0.06),
        right_forearm_rot: Quat::from_rotation_x(0.24),
        weapon_rot: Quat::from_rotation_x(-1.18),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.72, 0.36, 0.16),
        left_forearm_rot: Quat::from_rotation_x(0.32),
        left_leg_rot: Quat::from_rotation_x(0.76),
        left_shin_rot: Quat::from_rotation_x(-1.36),
        right_leg_rot: Quat::from_rotation_x(-0.62),
        right_shin_rot: Quat::from_rotation_x(-0.86),
    };
    let heave_back = RigPose {
        root_offset: Vec3::new(0.08, -0.28, 0.14),
        root_rot: Quat::from_rotation_y(-0.68),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.84, -0.46, -0.24),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.32, 0.38, 0.12),
        cape_rot: Quat::from_rotation_x(0.56),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -0.78, 0.42, -0.85),
        right_forearm_rot: Quat::from_rotation_x(0.54),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.28, -0.20, -0.45),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.52, 0.68, 0.25),
        left_forearm_rot: Quat::from_rotation_x(0.78),
        left_leg_rot: Quat::from_rotation_x(0.68),
        left_shin_rot: Quat::from_rotation_x(-1.16),
        right_leg_rot: Quat::from_rotation_x(-0.64),
        right_shin_rot: Quat::from_rotation_x(-0.74),
    };
    let rend_sweep = RigPose {
        root_offset: Vec3::new(-0.08, -0.26, -0.26),
        root_rot: Quat::from_rotation_y(1.38),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.92, -0.48, 0.28),
        head_rot: Quat::from_euler(EulerRot::YXZ, -1.24, 0.36, -0.14),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 1.05, -0.75, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 0.96, 1.12, -1.16),
        right_forearm_rot: Quat::from_rotation_x(0.08),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.42, 0.32, 0.38),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.16, -0.42, 0.96),
        left_forearm_rot: Quat::from_rotation_x(0.24),
        left_leg_rot: Quat::from_rotation_x(0.74),
        left_shin_rot: Quat::from_rotation_x(-1.22),
        right_leg_rot: Quat::from_rotation_x(-0.68),
        right_shin_rot: Quat::from_rotation_x(-0.72),
    };

    if in_windup {
        if windup_raw < 0.38 {
            guard.lerp(&plunge_stone, smoothstep(windup_raw / 0.38))
        } else {
            plunge_stone.lerp(&heave_back, souls_windup_curve((windup_raw - 0.38) / 0.62))
        }
    } else if in_active {
        heave_back.lerp(&rend_sweep, strike_whip_curve(active_raw))
    } else {
        rend_sweep.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.28))
    }
}

/// Move 12 — `AshJumpSlam` (Cataclysmic Ash Leap): deep predatory launch crouch -> soaring aerial
/// cruciform zenith hold with legs drawn and cape streaming -> meteoric crater plunge impact.
fn anim_ash_jump_slam(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let launch_crouch = RigPose {
        root_offset: Vec3::new(0.0, -0.38, 0.12),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.08, -0.58, 0.0),
        head_rot: Quat::from_rotation_x(0.52),
        cape_rot: Quat::from_rotation_x(0.55),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.36, -0.25, -0.38),
        right_forearm_rot: Quat::from_rotation_x(0.92),
        weapon_rot: Quat::from_rotation_x(-0.42),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.42, 0.38, 0.56),
        left_forearm_rot: Quat::from_rotation_x(0.88),
        left_leg_rot: Quat::from_rotation_x(0.96),
        left_shin_rot: Quat::from_rotation_x(-1.74),
        right_leg_rot: Quat::from_rotation_x(0.76),
        right_shin_rot: Quat::from_rotation_x(-1.58),
    };
    let airborne_zenith = RigPose {
        root_offset: Vec3::new(0.0, 0.10, -0.06),
        root_rot: Quat::from_rotation_x(-0.22),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.0, 0.54, 0.0),
        head_rot: Quat::from_rotation_x(-0.34),
        cape_rot: Quat::from_rotation_x(1.38),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 3.02, -0.14, -0.18),
        right_forearm_rot: Quat::from_rotation_x(0.32),
        weapon_rot: Quat::from_rotation_x(-1.12),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.86, 0.28, 0.32),
        left_forearm_rot: Quat::from_rotation_x(0.44),
        left_leg_rot: Quat::from_rotation_x(0.88),
        left_shin_rot: Quat::from_rotation_x(-1.56),
        right_leg_rot: Quat::from_rotation_x(-0.36),
        right_shin_rot: Quat::from_rotation_x(-1.12),
    };
    let meteor_crater = RigPose {
        root_offset: Vec3::new(0.0, -0.42, -0.28),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.04, -0.88, 0.0),
        head_rot: Quat::from_rotation_x(0.56),
        cape_rot: Quat::from_rotation_x(1.18),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.42, -0.12, -0.08),
        right_forearm_rot: Quat::from_rotation_x(0.08),
        weapon_rot: Quat::from_rotation_x(-1.26),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.38, 0.28, 0.26),
        left_forearm_rot: Quat::from_rotation_x(0.14),
        left_leg_rot: Quat::from_rotation_x(1.04),
        left_shin_rot: Quat::from_rotation_x(-1.76),
        right_leg_rot: Quat::from_rotation_x(-0.68),
        right_shin_rot: Quat::from_rotation_x(-1.08),
    };

    if in_windup {
        if windup_raw < 0.28 {
            guard.lerp(&launch_crouch, smoothstep(windup_raw / 0.28))
        } else if windup_raw < 0.84 {
            let u = smoothstep((windup_raw - 0.28) / 0.56);
            launch_crouch.lerp(&airborne_zenith, u)
        } else {
            // Descending meteor plunge right into active_start impact
            let u = ((windup_raw - 0.84) / 0.16).clamp(0.0, 1.0);
            airborne_zenith.lerp(&meteor_crater, u * u)
        }
    } else if in_active {
        // Planted crater shockwave impact with heavy tremor
        let settle = (active_raw * PI).sin() * 0.04;
        let mut p = meteor_crater;
        p.root_offset.y -= settle;
        p
    } else {
        meteor_crater.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.34))
    }
}

/// Move 13 — `CinderChargeSlash` (Unblockable Blazing Draw Cleave): plants deeply beside the right
/// hip in a coiled low greatsword draw stance, ignites the entire blade in bright fire right before
/// release, then rockets across in a massive lunging horizontal flame wave.
fn anim_cinder_charge_slash(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let flame_coil = RigPose {
        root_offset: Vec3::new(0.14, -0.34, 0.22),
        root_rot: Quat::from_rotation_y(-0.56),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -1.42, -0.24, -0.30),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.68, 0.18, 0.14),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.42, 0.72, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -1.38, -0.32, -1.42),
        right_forearm_rot: Quat::from_rotation_x(0.42),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.36, -0.46, -0.82),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 1.32, 0.92, -0.22),
        left_forearm_rot: Quat::from_rotation_x(1.38),
        left_leg_rot: Quat::from_rotation_x(0.84),
        left_shin_rot: Quat::from_rotation_x(-1.44),
        right_leg_rot: Quat::from_rotation_x(-0.74),
        right_shin_rot: Quat::from_rotation_x(-0.82),
    };
    let blaze_mid = RigPose {
        root_offset: Vec3::new(-0.04, -0.26, -0.28),
        root_rot: Quat::from_rotation_y(0.24),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.36, -0.44, 0.14),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.46, 0.32, 0.0),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 1.12, -0.35, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 0.28, 1.54, -1.24),
        right_forearm_rot: Quat::from_rotation_x(0.06),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.46, 0.18, -0.18),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.12, -0.28, 0.96),
        left_forearm_rot: Quat::from_rotation_x(0.24),
        left_leg_rot: Quat::from_rotation_x(0.86),
        left_shin_rot: Quat::from_rotation_x(-1.20),
        right_leg_rot: Quat::from_rotation_x(-0.82),
        right_shin_rot: Quat::from_rotation_x(-0.56),
    };
    let blaze_follow = RigPose {
        root_offset: Vec3::new(-0.14, -0.18, -0.36),
        root_rot: Quat::from_rotation_y(0.78),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 1.34, -0.28, 0.30),
        head_rot: Quat::from_euler(EulerRot::YXZ, -1.58, 0.20, -0.16),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 1.06, -0.82, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 1.42, 1.58, -1.26),
        right_forearm_rot: Quat::from_rotation_x(0.08),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.32, 0.56, 0.42),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.42, -0.62, 1.08),
        left_forearm_rot: Quat::from_rotation_x(0.22),
        left_leg_rot: Quat::from_rotation_x(0.76),
        left_shin_rot: Quat::from_rotation_x(-1.04),
        right_leg_rot: Quat::from_rotation_x(-0.74),
        right_shin_rot: Quat::from_rotation_x(-0.48),
    };

    if in_windup {
        guard.lerp(&flame_coil, souls_windup_curve(windup_raw))
    } else if in_active {
        let w = strike_whip_curve(active_raw);
        if w < 0.46 {
            flame_coil.lerp(&blaze_mid, w / 0.46)
        } else {
            blaze_mid.lerp(&blaze_follow, (w - 0.46) / 0.54)
        }
    } else {
        blaze_follow.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.30))
    }
}

/// Move 14 — `InfernoExecutionSlam` (Unblockable Overhead Flame Sundering): hoists the greatsword
/// straight skyward above his crown like a pillar of fire with both arms locked high, ignites the
/// blade into incandescent flame right before impact, then cleaves straight down into the stone.
fn anim_inferno_execution_slam(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_guard();
    let pyre_pillar = RigPose {
        root_offset: Vec3::new(0.0, 0.06, 0.28),
        root_rot: Quat::from_rotation_y(-0.14),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.14, 0.62, 0.0),
        head_rot: Quat::from_rotation_x(0.44),
        cape_rot: Quat::from_rotation_x(0.58),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 3.10, 0.18, 0.24),
        right_forearm_rot: Quat::from_rotation_x(0.18),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.18, 0.0, 0.0),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 3.02, -0.24, -0.22),
        left_forearm_rot: Quat::from_rotation_x(0.24),
        left_leg_rot: Quat::from_rotation_x(0.52),
        left_shin_rot: Quat::from_rotation_x(-0.78),
        right_leg_rot: Quat::from_rotation_x(-0.56),
        right_shin_rot: Quat::from_rotation_x(-0.62),
    };
    let sunder_plunge = RigPose {
        root_offset: Vec3::new(0.0, -0.40, -0.42),
        root_rot: Quat::from_rotation_y(0.10),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.12, -0.94, 0.0),
        head_rot: Quat::from_rotation_x(0.64),
        cape_rot: Quat::from_rotation_x(1.32),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.28, 0.10, 0.04),
        right_forearm_rot: Quat::from_rotation_x(0.04),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -1.44, 0.0, 0.0),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.24, -0.12, -0.06),
        left_forearm_rot: Quat::from_rotation_x(0.10),
        left_leg_rot: Quat::from_rotation_x(0.98),
        left_shin_rot: Quat::from_rotation_x(-1.66),
        right_leg_rot: Quat::from_rotation_x(-0.76),
        right_shin_rot: Quat::from_rotation_x(-1.04),
    };

    if in_windup {
        guard.lerp(&pyre_pillar, souls_windup_curve(windup_raw))
    } else if in_active {
        pyre_pillar.lerp(&sunder_plunge, strike_whip_curve(active_raw))
    } else {
        sunder_plunge.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.36))
    }
}

/// Move 15 — `CataclysmicFlameFissure` (Reverse-Grip Ground-Splitting Flame Wave): hoists his
/// reverse-gripped blazing greatsword high over his right shoulder with pronated forearm, then
/// drives an icepick earth-splitting plunge forward into the flagstones to rip magma fissures.
fn anim_cataclysmic_flame_fissure(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_phase3_guard();
    let fissure_heft = RigPose {
        root_offset: Vec3::new(0.10, -0.14, 0.26),
        root_rot: Quat::from_rotation_y(-0.46),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.54, 0.52, -0.22),
        head_rot: Quat::from_euler(EulerRot::YXZ, 0.68, 0.28, 0.12),
        cape_rot: Quat::from_rotation_x(0.68),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -0.28, 2.38, 0.56),
        right_forearm_rot: Quat::from_rotation_x(0.92),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 0.42, -0.48, 0.36),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.15, -0.48, 0.38),
        left_forearm_rot: Quat::from_rotation_x(1.08),
        left_leg_rot: Quat::from_rotation_x(0.58),
        left_shin_rot: Quat::from_rotation_x(-0.88),
        right_leg_rot: Quat::from_rotation_x(-0.62),
        right_shin_rot: Quat::from_rotation_x(-0.74),
    };
    let fissure_cleave = RigPose {
        root_offset: Vec3::new(-0.06, -0.44, -0.38),
        root_rot: Quat::from_rotation_y(0.32),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.42, -0.96, 0.16),
        head_rot: Quat::from_euler(EulerRot::YXZ, -0.48, 0.66, 0.0),
        cape_rot: Quat::from_rotation_x(1.36),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 0.24, 0.58, 0.22),
        right_forearm_rot: Quat::from_rotation_x(0.24),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 0.52, -0.28, 0.16),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.42, 0.38, 0.32),
        left_forearm_rot: Quat::from_rotation_x(0.18),
        left_leg_rot: Quat::from_rotation_x(1.08),
        left_shin_rot: Quat::from_rotation_x(-1.74),
        right_leg_rot: Quat::from_rotation_x(-0.78),
        right_shin_rot: Quat::from_rotation_x(-0.96),
    };

    if in_windup {
        guard.lerp(&fissure_heft, souls_windup_curve(windup_raw))
    } else if in_active {
        fissure_heft.lerp(&fissure_cleave, strike_whip_curve(active_raw))
    } else {
        fissure_cleave.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.34))
    }
}

/// Move 16 — `TectonicInfernoSlam` (Reverse-Grip Leaping Crater Plunge): vaults skyward with his
/// reverse-gripped greatsword cocked straight downward like an executioner's burning stake, then
/// drives the tip vertically through the flagstones in an earth-splitting shockwave crater.
fn anim_tectonic_inferno_slam(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_phase3_guard();
    let feral_coil = RigPose {
        root_offset: Vec3::new(0.0, -0.44, 0.16),
        root_rot: Quat::from_rotation_y(-0.34),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.42, -0.74, -0.14),
        head_rot: Quat::from_rotation_x(0.62),
        cape_rot: Quat::from_rotation_x(0.72),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.42, 0.48, 0.48),
        right_forearm_rot: Quat::from_rotation_x(1.02),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.48, -0.62, 0.42),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.78, 0.56, 0.72),
        left_forearm_rot: Quat::from_rotation_x(1.05),
        left_leg_rot: Quat::from_rotation_x(1.12),
        left_shin_rot: Quat::from_rotation_x(-1.86),
        right_leg_rot: Quat::from_rotation_x(0.88),
        right_shin_rot: Quat::from_rotation_x(-1.72),
    };
    let blazing_apex = RigPose {
        root_offset: Vec3::new(0.0, 0.16, -0.12),
        root_rot: Quat::from_euler(EulerRot::YXZ, 0.56, -0.34, 0.18),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -0.44, 0.64, -0.20),
        head_rot: Quat::from_rotation_x(-0.42),
        cape_rot: Quat::from_rotation_x(1.48),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.68, 0.24, 0.46),
        right_forearm_rot: Quat::from_rotation_x(0.58),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 0.58, -0.32, 0.22),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.52, -0.44, 0.62),
        left_forearm_rot: Quat::from_rotation_x(0.72),
        left_leg_rot: Quat::from_rotation_x(1.06),
        left_shin_rot: Quat::from_rotation_x(-1.72),
        right_leg_rot: Quat::from_rotation_x(-0.56),
        right_shin_rot: Quat::from_rotation_x(-1.28),
    };
    let tectonic_crater = RigPose {
        root_offset: Vec3::new(0.0, -0.48, -0.34),
        root_rot: Quat::from_rotation_y(-0.18),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.22, -0.94, 0.10),
        head_rot: Quat::from_rotation_x(0.68),
        cape_rot: Quat::from_rotation_x(1.28),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.64, 0.28, 0.20),
        right_forearm_rot: Quat::from_rotation_x(0.28),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 0.56, -0.20, 0.12),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.22, -0.26, 0.34),
        left_forearm_rot: Quat::from_rotation_x(0.24),
        left_leg_rot: Quat::from_rotation_x(1.16),
        left_shin_rot: Quat::from_rotation_x(-1.86),
        right_leg_rot: Quat::from_rotation_x(-0.78),
        right_shin_rot: Quat::from_rotation_x(-1.18),
    };

    if in_windup {
        if windup_raw < 0.24 {
            guard.lerp(&feral_coil, smoothstep(windup_raw / 0.24))
        } else if windup_raw < 0.80 {
            feral_coil.lerp(&blazing_apex, smoothstep((windup_raw - 0.24) / 0.56))
        } else {
            let u = ((windup_raw - 0.80) / 0.20).clamp(0.0, 1.0);
            blazing_apex.lerp(&tectonic_crater, u * u)
        }
    } else if in_active {
        let tremor = (active_raw * 3.0 * PI).sin() * 0.045;
        let mut p = tectonic_crater;
        p.root_offset.y -= tremor.abs();
        p.torso_rot = Quat::from_rotation_z(tremor) * p.torso_rot;
        p
    } else {
        tectonic_crater.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.36))
    }
}

/// Move 17 — `DemonicEmberRampage` (Reverse-Grip Backhand Flame Cleave): crouched predator rush
/// coiling the reverse-held blade low across his left flank, then whipping his pronated right arm
/// outward in a ferocious wide backhand cleave tearing across the front arc.
fn anim_demonic_ember_rampage(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
    strafe_dir: f32,
) -> RigPose {
    let s = if strafe_dir < 0.0 { -1.0 } else { 1.0 };
    let guard = RigPose::vaelor_phase3_guard();
    let rampage_coil = RigPose {
        root_offset: Vec3::new(-0.14 * s, -0.32, 0.16),
        root_rot: Quat::from_euler(EulerRot::YXZ, 0.68 * s, -0.14, 0.22 * s),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 1.24 * s, -0.46, 0.28 * s),
        head_rot: Quat::from_euler(EulerRot::YXZ, -1.48 * s, 0.38, -0.16 * s),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 0.68, -0.74 * s, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, 1.12 * s, 0.62, 0.72 * s),
        right_forearm_rot: Quat::from_rotation_x(0.84),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.42, -0.78 * s, 0.56 * s),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, -0.35, -0.68 * s, 0.94),
        left_forearm_rot: Quat::from_rotation_x(0.42),
        left_leg_rot: Quat::from_rotation_x(0.82),
        left_shin_rot: Quat::from_rotation_x(-1.42),
        right_leg_rot: Quat::from_rotation_x(-0.68),
        right_shin_rot: Quat::from_rotation_x(-0.88),
    };
    let rampage_cleave = RigPose {
        root_offset: Vec3::new(0.14 * s, -0.16, -0.34),
        root_rot: Quat::from_euler(EulerRot::YXZ, -0.72 * s, 0.06, -0.20 * s),
        torso_rot: Quat::from_euler(EulerRot::YXZ, -1.18 * s, 0.26, -0.26 * s),
        head_rot: Quat::from_euler(EulerRot::YXZ, 1.42 * s, -0.18, 0.14 * s),
        cape_rot: Quat::from_euler(EulerRot::XYZ, 1.08, 0.82 * s, 0.0),
        right_arm_rot: Quat::from_euler(EulerRot::YXZ, -1.06 * s, 1.64, 0.96 * s),
        right_forearm_rot: Quat::from_rotation_x(0.14),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.56, -0.82 * s, 0.62 * s),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.88, 0.58 * s, 0.86),
        left_forearm_rot: Quat::from_rotation_x(0.35),
        left_leg_rot: Quat::from_rotation_x(-0.74),
        left_shin_rot: Quat::from_rotation_x(-0.56),
        right_leg_rot: Quat::from_rotation_x(0.84),
        right_shin_rot: Quat::from_rotation_x(-1.12),
    };

    if in_windup {
        guard.lerp(&rampage_coil, souls_windup_curve(windup_raw))
    } else if in_active {
        rampage_coil.lerp(&rampage_cleave, strike_whip_curve(active_raw))
    } else {
        rampage_cleave.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.24))
    }
}

/// Move 18 — `VolcanicUproot` (Reverse-Grip Icepick Earth Plunge & Rend): naturally drives his
/// reverse-gripped blazing greatsword straight down hilt-deep into the stone floor right in front
/// of his knees while magma cracks spiderweb outward, then wrenches it skyward erupting rock slabs.
fn anim_volcanic_uproot(
    in_windup: bool,
    in_active: bool,
    windup_raw: f32,
    active_raw: f32,
    recovery_raw: f32,
) -> RigPose {
    let guard = RigPose::vaelor_phase3_guard();
    let bury_blade = RigPose {
        root_offset: Vec3::new(0.0, -0.46, -0.06),
        root_rot: Quat::IDENTITY,
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.0, -0.80, 0.0),
        head_rot: Quat::from_rotation_x(0.46),
        cape_rot: Quat::from_rotation_x(0.56),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.82, 0.22, 0.14),
        right_forearm_rot: Quat::from_rotation_x(0.38),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, 0.58, -0.18, 0.10),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 0.62, 0.34, -0.18),
        left_forearm_rot: Quat::from_rotation_x(0.42),
        left_leg_rot: Quat::from_rotation_x(1.06),
        left_shin_rot: Quat::from_rotation_x(-1.82),
        right_leg_rot: Quat::from_rotation_x(0.92),
        right_shin_rot: Quat::from_rotation_x(-1.68),
    };
    let uproot_erupt = RigPose {
        root_offset: Vec3::new(0.0, 0.12, -0.14),
        root_rot: Quat::from_rotation_y(0.12),
        torso_rot: Quat::from_euler(EulerRot::YXZ, 0.08, 0.64, 0.0),
        head_rot: Quat::from_rotation_x(0.48),
        cape_rot: Quat::from_rotation_x(1.24),
        right_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.54, 0.32, 0.72),
        right_forearm_rot: Quat::from_rotation_x(0.22),
        weapon_rot: Quat::from_euler(EulerRot::XYZ, -0.42, -0.62, 0.44),
        left_arm_rot: Quat::from_euler(EulerRot::XYZ, 2.15, 0.26, 1.12),
        left_forearm_rot: Quat::from_rotation_x(0.24),
        left_leg_rot: Quat::from_rotation_x(0.32),
        left_shin_rot: Quat::from_rotation_x(-0.46),
        right_leg_rot: Quat::from_rotation_x(-0.38),
        right_shin_rot: Quat::from_rotation_x(-0.42),
    };

    if in_windup {
        if windup_raw < 0.38 {
            guard.lerp(&bury_blade, smoothstep(windup_raw / 0.38))
        } else {
            // Trembling earth-cracking charge with reverse-held blade buried in stone
            let charge = (windup_raw - 0.38) / 0.62;
            let shake = (charge * 24.0).sin() * 0.04 * charge;
            let mut p = bury_blade;
            p.torso_rot = Quat::from_rotation_z(shake) * p.torso_rot;
            p
        }
    } else if in_active {
        bury_blade.lerp(&uproot_erupt, strike_whip_curve(active_raw))
    } else {
        uproot_erupt.lerp(&guard, heavy_recovery_curve(recovery_raw, 0.32))
    }
}
