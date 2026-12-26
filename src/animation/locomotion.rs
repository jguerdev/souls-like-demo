use std::f32::consts::{PI, TAU};

use bevy::prelude::*;

use crate::animation::pose::{EvaluatedCombatPose, lerpf};

/// Leg length (hip-to-sole in meters) for the human Paladin rig.
pub const PLAYER_LEG_LENGTH_M: f32 = 0.90;

/// Leg length (hip-to-sole in meters) for Vaelor in Phase 1 & Phase 2 (`~2.86m` tall, `1.59×` scale).
pub const BOSS_PHASE12_LEG_LENGTH_M: f32 = 1.43;

/// Leg length (hip-to-sole in meters) for Vaelor in Phase 3 (`~3.32m` tall, `1.84×` scale).
pub const BOSS_PHASE3_LEG_LENGTH_M: f32 = 1.66;

/// Visual-only per-entity locomotion animation state tracked exclusively inside [`crate::animation::AnimationPlugin`]
/// (`Update` schedule — never touched by deterministic `HeadlessSimPlugin`).
///
/// Integrates continuous gait phase matched to ground velocity and leg length (preventing phase
/// snapping and foot skating), exponentially damps local-space velocity & turn rate for organic
/// starts/stops/strafing, and smoothly cross-fades across combat state transitions.
#[derive(Component, Debug, Clone)]
pub struct LocomotionAnimState {
    /// Continuously integrated gait cycle phase in `[0, TAU)`.
    /// `0.0` = left heel strike, `PI` = right heel strike.
    pub cycle_phase: f32,
    /// Smoothly damped character-local horizontal velocity (m/s):
    /// `x` = strafe right (`+X` right, `-X` left), `y` = forward (`+Y` forward, `-Y` backpedal).
    pub smooth_local_vel: Vec2,
    /// Smoothly damped horizontal ground speed scalar (m/s).
    pub smooth_speed: f32,
    /// Smoothly damped locomotion blend weight `0.0` (idle) .. `1.0` (full gait).
    pub move_blend: f32,
    /// Smoothly damped sprint blend weight `0.0` (walk/jog) .. `1.0` (sprint).
    pub sprint_blend: f32,
    /// Smoothly damped facing yaw angular velocity (rad/s) for natural turn banking.
    pub smooth_yaw_rate: f32,
    /// Previous frame's facing yaw (radians) for computing yaw rate.
    pub prev_yaw: Option<f32>,
    /// Smoothly damped local-space head look-at yaw (radians) for lock-on gaze stabilization.
    pub smooth_look_yaw: f32,
    /// Smoothed cross-fade alpha (`0..1`) when re-entering `Locomotion` from committed actions.
    pub state_blend: f32,
    /// Previous frame's evaluated pose for smooth state-entry cross-fading.
    pub prev_pose: Option<EvaluatedCombatPose>,
    /// Whether the previous frame was in `ActionState::Locomotion`.
    pub was_locomotion: bool,
}

impl Default for LocomotionAnimState {
    fn default() -> Self {
        Self {
            cycle_phase: 0.0,
            smooth_local_vel: Vec2::ZERO,
            smooth_speed: 0.0,
            move_blend: 0.0,
            sprint_blend: 0.0,
            smooth_yaw_rate: 0.0,
            prev_yaw: None,
            smooth_look_yaw: 0.0,
            state_blend: 1.0,
            prev_pose: None,
            was_locomotion: true,
        }
    }
}

impl LocomotionAnimState {
    /// Returns anatomical hip-to-sole leg length (m) for Player vs. Vaelor (Phase 1/2 vs. Phase 3).
    #[inline]
    pub const fn leg_length(is_boss: bool, boss_phase: u8) -> f32 {
        if !is_boss {
            PLAYER_LEG_LENGTH_M
        } else if boss_phase >= 3 {
            BOSS_PHASE3_LEG_LENGTH_M
        } else {
            BOSS_PHASE12_LEG_LENGTH_M
        }
    }

    /// Computes continuous gait angular frequency `omega` (rad/s) matched to ground speed and
    /// leg length so foot contact speed aligns with world displacement without frequency jumps.
    #[inline]
    pub fn stride_omega(ground_speed: f32, leg_length: f32) -> f32 {
        let speed = ground_speed.max(0.0);
        if speed < 1e-4 {
            return 0.0;
        }
        let leg = leg_length.max(0.45);
        // Full 2-step stride cycle lengthens naturally as speed rises from walk -> jog -> sprint.
        let stride_length = leg * (1.85 + 0.25 * speed);
        let cycles_per_sec = (speed / stride_length).clamp(0.0, 2.55);
        cycles_per_sec * TAU
    }

    /// Advances integrated gait phase, exponentially damped local velocity, idle/walk/sprint blend
    /// weights, turn banking rate, and lock-on head gaze stabilization by `dt` seconds.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt: f32,
        world_vel: Vec3,
        facing_yaw: f32,
        is_boss: bool,
        boss_phase: u8,
        in_locomotion: bool,
        look_target_local_yaw: f32,
    ) {
        let dt = dt.clamp(0.0, 0.10);
        if dt <= 1e-6 {
            return;
        }

        // Project world XZ velocity into character-local frame (`-Z` forward, `+X` right).
        let fwd = Vec3::new(-facing_yaw.sin(), 0.0, -facing_yaw.cos());
        let right = Vec3::new(facing_yaw.cos(), 0.0, -facing_yaw.sin());
        let raw_local_vel = Vec2::new(world_vel.dot(right), world_vel.dot(fwd));

        let vel_rate = if is_boss { 8.5 } else { 13.0 };
        let vel_alpha = 1.0 - (-vel_rate * dt).exp();
        self.smooth_local_vel = self.smooth_local_vel.lerp(raw_local_vel, vel_alpha);
        if self.smooth_local_vel.length_squared() < 1e-5 && raw_local_vel.length_squared() < 1e-5 {
            self.smooth_local_vel = Vec2::ZERO;
        }

        let target_speed = self.smooth_local_vel.length();
        let speed_alpha = 1.0 - (-11.0 * dt).exp();
        self.smooth_speed = lerpf(self.smooth_speed, target_speed, speed_alpha);

        // Continuous idle <-> walk blend without a hard threshold cliff
        let target_move_blend = ((self.smooth_speed - 0.06) / 1.15).clamp(0.0, 1.0);
        let move_rate = if target_move_blend > self.move_blend {
            10.5
        } else {
            8.5
        };
        let move_alpha = 1.0 - (-move_rate * dt).exp();
        self.move_blend = lerpf(self.move_blend, target_move_blend, move_alpha);
        if self.move_blend < 0.002 && target_move_blend <= 0.0 {
            self.move_blend = 0.0;
        }

        // Smooth walk/jog -> sprint transition (Player sprints > ~5.8 m/s; Boss has heavy stride)
        let sprint_start = if is_boss { 4.8 } else { 5.7 };
        let sprint_full = if is_boss { 7.4 } else { 8.0 };
        let target_sprint = if self.smooth_local_vel.y > 0.5 {
            ((self.smooth_speed - sprint_start) / (sprint_full - sprint_start)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let sprint_alpha = 1.0 - (-7.5 * dt).exp();
        self.sprint_blend = lerpf(self.sprint_blend, target_sprint, sprint_alpha);

        // Advance gait phase continuously based on actual ground speed & anatomical leg length
        let leg_len = Self::leg_length(is_boss, boss_phase);
        let omega = Self::stride_omega(self.smooth_speed, leg_len);
        self.cycle_phase = (self.cycle_phase + omega * dt).rem_euclid(TAU);

        // Track facing yaw angular velocity for natural turn banking
        let raw_yaw_rate = if let Some(prev) = self.prev_yaw {
            let mut dy = (facing_yaw - prev) % TAU;
            if dy > PI {
                dy -= TAU;
            } else if dy < -PI {
                dy += TAU;
            }
            (dy / dt).clamp(-8.0, 8.0)
        } else {
            0.0
        };
        self.prev_yaw = Some(facing_yaw);
        let yaw_alpha = 1.0 - (-9.0 * dt).exp();
        self.smooth_yaw_rate = lerpf(self.smooth_yaw_rate, raw_yaw_rate, yaw_alpha);

        // Smooth head look-at yaw toward lock-on target or turn direction
        let clamped_look = look_target_local_yaw.clamp(-0.68, 0.68);
        let look_alpha = 1.0 - (-8.0 * dt).exp();
        self.smooth_look_yaw = lerpf(self.smooth_look_yaw, clamped_look, look_alpha);

        // Manage smooth cross-fade when re-entering Locomotion after Attack / Roll / Parry / Heal
        if in_locomotion && !self.was_locomotion {
            self.state_blend = 0.0;
        } else if in_locomotion {
            self.state_blend = (self.state_blend + dt / 0.13).min(1.0);
        } else {
            self.state_blend = 1.0;
        }
        self.was_locomotion = in_locomotion;
    }

    /// Synthesizes a deterministic stateless [`LocomotionAnimState`] for pure-function callers
    /// (such as legacy unit tests calling `evaluate_combatant_pose` without a persistent state).
    pub fn synthetic_from_time(t: f32, speed: f32, is_boss: bool, boss_phase: u8) -> Self {
        let leg_len = Self::leg_length(is_boss, boss_phase);
        let omega = Self::stride_omega(speed, leg_len);
        let move_blend = ((speed - 0.06) / 1.15).clamp(0.0, 1.0);
        let sprint_start = if is_boss { 4.8 } else { 5.7 };
        let sprint_full = if is_boss { 7.4 } else { 8.0 };
        let sprint_blend = ((speed - sprint_start) / (sprint_full - sprint_start)).clamp(0.0, 1.0);
        Self {
            cycle_phase: (t * omega - std::f32::consts::FRAC_PI_2).rem_euclid(TAU),
            smooth_local_vel: Vec2::new(0.0, speed),
            smooth_speed: speed,
            move_blend,
            sprint_blend,
            smooth_yaw_rate: 0.0,
            prev_yaw: None,
            smooth_look_yaw: 0.0,
            state_blend: 1.0,
            prev_pose: None,
            was_locomotion: true,
        }
    }

    /// Smoothly cross-fades `next` with the previous frame's pose when returning to `Locomotion`
    /// so exiting attacks/rolls/heals never snaps rigidly.
    pub fn apply_transition_crossfade(
        &mut self,
        next: EvaluatedCombatPose,
        in_locomotion: bool,
    ) -> EvaluatedCombatPose {
        let out = if in_locomotion
            && self.state_blend < 0.995
            && let Some(prev) = self.prev_pose
        {
            let a = self.state_blend * self.state_blend * (3.0 - 2.0 * self.state_blend);
            blend_evaluated_poses(&prev, &next, a)
        } else {
            next
        };
        self.prev_pose = Some(out);
        out
    }
}

/// Evaluates a C¹-continuous periodic Catmull-Rom spline over 8 evenly-spaced gait keyframes
/// for normalized cycle fraction `u ∈ [0, 1)`.
#[inline]
pub fn sample_periodic_curve(u: f32, samples: &[f32; 8]) -> f32 {
    let wrapped = u.rem_euclid(1.0) * 8.0;
    let i1 = (wrapped.floor() as usize) & 7;
    let f = wrapped - wrapped.floor();
    let i0 = (i1 + 7) & 7;
    let i2 = (i1 + 1) & 7;
    let i3 = (i1 + 2) & 7;

    let p0 = samples[i0];
    let p1 = samples[i1];
    let p2 = samples[i2];
    let p3 = samples[i3];

    let f2 = f * f;
    let f3 = f2 * f;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * f
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * f2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * f3)
}

/// Biomechanical gait curves sampled across 8 canonical phases of a single leg's stride cycle:
/// `0.000` Heel Strike -> `0.125` Loading Response -> `0.250` Mid-Stance -> `0.375` Terminal Stance
/// -> `0.500` Toe-Off -> `0.625` Initial Swing -> `0.750` Mid-Swing -> `0.875` Terminal Swing.
const WALK_THIGH_X: [f32; 8] = [0.42, 0.27, 0.02, -0.22, -0.38, -0.16, 0.22, 0.46];
const SPRINT_THIGH_X: [f32; 8] = [0.68, 0.42, -0.02, -0.40, -0.60, -0.22, 0.38, 0.74];

const WALK_KNEE_X: [f32; 8] = [-0.09, -0.27, -0.11, -0.14, -0.34, -0.82, -1.04, -0.34];
const SPRINT_KNEE_X: [f32; 8] = [-0.15, -0.42, -0.20, -0.24, -0.48, -1.16, -1.52, -0.50];

const WALK_ANKLE_X: [f32; 8] = [0.18, -0.04, 0.04, 0.10, -0.24, -0.12, 0.10, 0.16];
const SPRINT_ANKLE_X: [f32; 8] = [0.12, -0.08, 0.08, 0.14, -0.36, -0.18, 0.12, 0.12];

/// Backpedal (retreating combat footwork): cautious backward reach, crisp pull-through swing.
const BACK_THIGH_X: [f32; 8] = [-0.30, -0.18, 0.02, 0.22, 0.34, 0.16, -0.14, -0.34];
const BACK_KNEE_X: [f32; 8] = [-0.14, -0.30, -0.18, -0.16, -0.40, -0.86, -0.92, -0.28];
const BACK_ANKLE_X: [f32; 8] = [-0.14, 0.02, 0.06, 0.10, 0.16, 0.06, -0.04, -0.10];

/// Lateral strafe gait (leading vs. trailing side-step hip abduction/flexion, zero leg crossing).
const STRAFE_ABDUCT_Z: [f32; 8] = [0.30, 0.22, 0.06, -0.06, -0.10, 0.02, 0.18, 0.32];
const STRAFE_KNEE_X: [f32; 8] = [-0.16, -0.32, -0.18, -0.18, -0.36, -0.74, -0.80, -0.28];
const STRAFE_THIGH_X: [f32; 8] = [0.12, 0.08, 0.04, 0.02, 0.06, 0.20, 0.24, 0.16];
const STRAFE_ANKLE_X: [f32; 8] = [0.06, -0.02, 0.02, 0.04, -0.10, -0.04, 0.08, 0.08];

/// Evaluated single-leg joint angles (in radians, character space).
#[derive(Debug, Clone, Copy)]
struct LegAngles {
    thigh_x: f32,
    thigh_y: f32,
    thigh_z: f32,
    knee_x: f32,
    ankle_x: f32,
    ankle_z: f32,
}

/// Evaluates directional leg kinematics for one leg (`side = -1.0` left, `+1.0` right) at cycle
/// fraction `u ∈ [0, 1)`, smoothly blending forward walk/sprint, backpedal, and lateral strafe.
fn sample_directional_leg(
    u: f32,
    side: f32,
    fwd_norm: f32,
    strafe_norm: f32,
    sprint_blend: f32,
    stride_scale: f32,
    heavy_boss: bool,
) -> LegAngles {
    let w_fwd = fwd_norm.max(0.0);
    let w_back = (-fwd_norm).max(0.0);
    let w_strafe = strafe_norm.abs();
    let w_sum = (w_fwd + w_back + w_strafe).max(1e-4);
    let wf = w_fwd / w_sum;
    let wb = w_back / w_sum;
    let ws = w_strafe / w_sum;

    // 1. Forward walk -> sprint
    let fwd_thigh = lerpf(
        sample_periodic_curve(u, &WALK_THIGH_X),
        sample_periodic_curve(u, &SPRINT_THIGH_X),
        sprint_blend,
    ) * stride_scale;
    let fwd_knee = lerpf(
        sample_periodic_curve(u, &WALK_KNEE_X),
        sample_periodic_curve(u, &SPRINT_KNEE_X),
        sprint_blend,
    ) * (0.85 + 0.15 * stride_scale);
    let fwd_ankle = lerpf(
        sample_periodic_curve(u, &WALK_ANKLE_X),
        sample_periodic_curve(u, &SPRINT_ANKLE_X),
        sprint_blend,
    );

    // 2. Backpedal
    let back_thigh = sample_periodic_curve(u, &BACK_THIGH_X) * stride_scale;
    let back_knee = sample_periodic_curve(u, &BACK_KNEE_X);
    let back_ankle = sample_periodic_curve(u, &BACK_ANKLE_X);

    // 3. Lateral strafe: leading leg reaches outward in `strafe_sign`, trailing leg follows
    // without thighs ever intersecting (`side * strafe_sign > 0` is the leading leg).
    let strafe_sign = if strafe_norm >= 0.0 { 1.0 } else { -1.0 };
    let is_leading = side * strafe_sign > 0.0;
    let abduct_raw = sample_periodic_curve(u, &STRAFE_ABDUCT_Z) * stride_scale;
    let strafe_thigh_z = if is_leading {
        strafe_sign * abduct_raw.max(-0.04)
    } else {
        // Trailing leg stays slightly outward/neutral to prevent inner-thigh clipping
        side * (0.08 + 0.14 * (1.0 - abduct_raw.clamp(-0.12, 0.34)))
    };
    let strafe_thigh_x = sample_periodic_curve(u, &STRAFE_THIGH_X) * stride_scale;
    let strafe_knee = sample_periodic_curve(u, &STRAFE_KNEE_X);
    let strafe_ankle = sample_periodic_curve(u, &STRAFE_ANKLE_X);
    let strafe_ankle_z = -strafe_thigh_z * 0.45;
    let strafe_turnout_y = -side * 0.14;

    // Heavier boss loading-response knee absorption & broader authoritative stance width
    let stance_width_z = side * if heavy_boss { 0.055 } else { 0.025 };
    let boss_knee_weight = if heavy_boss { 1.12 } else { 1.0 };

    let thigh_x = wf * fwd_thigh + wb * back_thigh + ws * strafe_thigh_x;
    let thigh_y = ws * strafe_turnout_y + (-side * 0.04);
    let thigh_z = stance_width_z + ws * strafe_thigh_z;
    let knee_x = ((wf * fwd_knee + wb * back_knee + ws * strafe_knee) * boss_knee_weight)
        .clamp(-1.68, -0.05);
    let ankle_x = (wf * fwd_ankle + wb * back_ankle + ws * strafe_ankle).clamp(-0.55, 0.45);
    let ankle_z = (ws * strafe_ankle_z).clamp(-0.28, 0.28);

    LegAngles {
        thigh_x,
        thigh_y,
        thigh_z,
        knee_x,
        ankle_x,
        ankle_z,
    }
}

/// Complete biomechanical locomotion output applied onto [`EvaluatedCombatPose`] during
/// `ActionState::Locomotion` (and its lower-body leg channels during `ActionState::Heal` slow-walk).
#[derive(Debug, Clone, Copy)]
pub struct EvaluatedLocomotionPose {
    pub root_offset: Vec3,
    pub pelvis_rot: Quat,
    pub torso_rot: Quat,
    pub spine_lower_rot: Quat,
    pub spine_mid_rot: Quat,
    pub spine_upper_rot: Quat,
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
    pub left_foot_rot: Quat,
    pub right_leg_rot: Quat,
    pub right_shin_rot: Quat,
    pub right_foot_rot: Quat,
}

/// Evaluates natural, full-skeleton 53-bone biomechanical idle/walk/jog/sprint/backpedal/strafe
/// kinematics for both the human Paladin (`is_boss = false`) and towering Vaelor (`is_boss = true`,
/// Phase 1/2 armored giant & Phase 3 colossal reverse-grip predator).
pub fn evaluate_locomotion_pose(
    t: f32,
    is_boss: bool,
    boss_phase: u8,
    loco: &LocomotionAnimState,
) -> EvaluatedLocomotionPose {
    let phase = loco.cycle_phase;
    let u_left = (phase / TAU).rem_euclid(1.0);
    let u_right = ((phase + PI) / TAU).rem_euclid(1.0);

    let mb = loco.move_blend.clamp(0.0, 1.0);
    let sb = loco.sprint_blend.clamp(0.0, 1.0) * mb;
    let speed = loco.smooth_speed.max(0.0);

    // Normalized local direction (`y` = forward, `x` = right)
    let (strafe_norm, fwd_norm) = if speed > 0.04 {
        let dir = loco.smooth_local_vel / speed;
        (dir.x.clamp(-1.0, 1.0), dir.y.clamp(-1.0, 1.0))
    } else {
        (0.0, 1.0)
    };

    // Scale stride amplitude gently from slow creep -> full walk -> sprint
    let stride_scale = if is_boss {
        (0.55 + 0.45 * (speed / 3.8).clamp(0.0, 1.15)).clamp(0.52, 1.10)
    } else {
        (0.55 + 0.45 * (speed / 5.4).clamp(0.0, 1.15)).clamp(0.52, 1.10)
    };

    let leg_l = sample_directional_leg(
        u_left,
        -1.0,
        fwd_norm,
        strafe_norm,
        sb,
        stride_scale,
        is_boss,
    );
    let leg_r = sample_directional_leg(
        u_right,
        1.0,
        fwd_norm,
        strafe_norm,
        sb,
        stride_scale,
        is_boss,
    );

    // Idle relaxed athletic stance (subtle asymmetric weight distribution & breathing)
    let breathe_freq = if is_boss && boss_phase >= 3 {
        2.4
    } else if is_boss {
        1.85
    } else {
        2.15
    };
    let breathe = (t * breathe_freq).sin();
    let breathe_slow = (t * (breathe_freq * 0.5)).cos();

    let idle_leg_l = Quat::from_euler(
        EulerRot::YXZ,
        0.05,
        0.05,
        if is_boss { -0.055 } else { -0.03 },
    );
    let idle_shin_l = Quat::from_rotation_x(-0.11);
    let idle_foot_l = Quat::from_rotation_x(0.05);

    let idle_leg_r = Quat::from_euler(
        EulerRot::YXZ,
        -0.05,
        -0.05,
        if is_boss { 0.055 } else { 0.03 },
    );
    let idle_shin_r = Quat::from_rotation_x(-0.09);
    let idle_foot_r = Quat::from_rotation_x(0.04);

    let move_leg_l = Quat::from_euler(EulerRot::YXZ, leg_l.thigh_y, leg_l.thigh_x, leg_l.thigh_z);
    let move_shin_l = Quat::from_rotation_x(leg_l.knee_x);
    let move_foot_l = Quat::from_euler(EulerRot::XYZ, leg_l.ankle_x, 0.0, leg_l.ankle_z);

    let move_leg_r = Quat::from_euler(EulerRot::YXZ, leg_r.thigh_y, leg_r.thigh_x, leg_r.thigh_z);
    let move_shin_r = Quat::from_rotation_x(leg_r.knee_x);
    let move_foot_r = Quat::from_euler(EulerRot::XYZ, leg_r.ankle_x, 0.0, leg_r.ankle_z);

    let left_leg_rot = idle_leg_l.slerp(move_leg_l, mb);
    let left_shin_rot = idle_shin_l.slerp(move_shin_l, mb);
    let left_foot_rot = idle_foot_l.slerp(move_foot_l, mb);

    let right_leg_rot = idle_leg_r.slerp(move_leg_r, mb);
    let right_shin_rot = idle_shin_r.slerp(move_shin_r, mb);
    let right_foot_rot = idle_foot_r.slerp(move_foot_r, mb);

    // ── Pelvis: Smooth Double-Harmonic Bob, Lateral Weight Shift, Contralateral Drop & Yaw ──
    let sin_p = phase.sin();
    let cos_p = phase.cos();
    let fwd_sign = if fwd_norm < -0.25 { -1.0 } else { 1.0 };

    // Lateral weight shift toward the loaded stance foot (`-X` on left stance, `+X` on right stance)
    let lateral_shift_amp = if is_boss { 0.038 } else { 0.024 };
    let lateral_shift = -sin_p * lateral_shift_amp * mb;

    // Smooth double-frequency vertical spring (dips on loading response, rises at mid-stance — zero cusps)
    let vertical_bob = -(2.0 * phase - 0.55).cos() * lerpf(0.016, 0.032, sb) * mb;

    // Contralateral pelvic drop (unsupported swing hip drops ~3.5-5 deg) + pelvic yaw twist
    let pelvic_drop_amp = if is_boss { 0.085 } else { 0.068 };
    let pelvic_roll = -sin_p * pelvic_drop_amp * mb + strafe_norm * 0.04 * mb;
    let pelvic_yaw_amp = lerpf(0.09, 0.16, sb) * (1.0 - 0.55 * strafe_norm.abs());
    let pelvic_yaw = -cos_p * pelvic_yaw_amp * fwd_sign * mb;
    let pelvic_pitch = (-0.03 - 0.06 * sb) * mb + (2.0 * phase).sin() * 0.018 * mb;

    let pelvis_rot = Quat::from_euler(EulerRot::YXZ, pelvic_yaw, pelvic_pitch, pelvic_roll);
    let root_offset = Vec3::new(lateral_shift, vertical_bob, 0.0);

    // ── Multi-Segment Spine (`spine_01..03`) Counter-Rotation, Forward Lean & Turn Banking ──
    let is_p3_boss = is_boss && boss_phase >= 3;

    // Base combat guard torso posture (idle) vs. speed-proportional forward lean
    let idle_torso_pitch = if is_p3_boss {
        -0.07 + breathe * 0.016
    } else if is_boss {
        -0.05 + breathe * 0.014
    } else {
        -0.04 + breathe * 0.013
    };
    let idle_torso_yaw = if is_p3_boss {
        0.18 + breathe_slow * 0.015
    } else if is_boss {
        0.14 + breathe_slow * 0.014
    } else {
        0.16 + breathe_slow * 0.012
    };

    // Forward lean increases cleanly from poised walk -> athletic jog -> aggressive sprint;
    // backpedaling stays defensively braced slightly forward instead of leaning clumsily backward.
    let fwd_lean = if fwd_norm >= 0.0 {
        let base_walk_lean = if is_p3_boss {
            -0.16
        } else if is_boss {
            -0.12
        } else {
            -0.11
        };
        let sprint_lean = if is_p3_boss { -0.28 } else { -0.30 };
        lerpf(base_walk_lean, sprint_lean, sb) * fwd_norm.max(0.35)
    } else {
        // Defensive forward brace while retreating
        -0.08 * (-fwd_norm)
    };
    let stride_pitch_bob = (2.0 * phase - 0.4).sin() * lerpf(0.018, 0.036, sb) * mb;
    let torso_pitch = lerpf(idle_torso_pitch, fwd_lean, mb) + stride_pitch_bob;

    // Upper chest counter-rotates against pelvic yaw + angles defensively during strafe
    let counter_yaw_amp = lerpf(0.14, 0.26, sb) * (1.0 - 0.45 * strafe_norm.abs());
    let strafe_guard_yaw = -strafe_norm * 0.22 * mb;
    let torso_yaw = lerpf(idle_torso_yaw, 0.06 * (1.0 - sb), mb)
        + cos_p * counter_yaw_amp * fwd_sign * mb
        + strafe_guard_yaw;

    // Subtle lateral banking into turns and strafes + counter-roll against pelvic drop
    let turn_bank = (loco.smooth_yaw_rate * 0.045 * (0.35 + 0.65 * sb)).clamp(-0.16, 0.16) * mb;
    let strafe_bank = -strafe_norm * 0.065 * mb;
    let torso_roll = -pelvic_roll * 0.65 + turn_bank + strafe_bank;

    let torso_rot = Quat::from_euler(EulerRot::YXZ, torso_yaw, torso_pitch, torso_roll);

    // Distribute lumbar (`spine_01`), lower thoracic (`spine_02`), and upper chest (`spine_03`)
    // organically so lower spine absorbs pelvic roll while upper chest leads counter-twist!
    let spine_lower_rot = Quat::from_euler(
        EulerRot::YXZ,
        torso_yaw * 0.22,
        torso_pitch * 0.26,
        -pelvic_roll * 0.45 + (turn_bank + strafe_bank) * 0.25,
    );
    let spine_mid_rot = Quat::from_euler(
        EulerRot::YXZ,
        torso_yaw * 0.40,
        torso_pitch * 0.38,
        -pelvic_roll * 0.20 + (turn_bank + strafe_bank) * 0.40,
    );
    let spine_upper_rot = Quat::from_euler(
        EulerRot::YXZ,
        torso_yaw * 0.38,
        torso_pitch * 0.36,
        (turn_bank + strafe_bank) * 0.35,
    );

    // ── Head & Neck Gaze Stabilization ───────────────────────────────────────────────────────
    let head_yaw =
        (-torso_yaw * 0.78 - pelvic_yaw * 0.45 + loco.smooth_look_yaw).clamp(-0.78, 0.78);
    let head_pitch = (-torso_pitch * 0.65 + (2.0 * phase).cos() * 0.015 * mb).clamp(-0.35, 0.45);
    let head_roll = (-torso_roll * 0.55).clamp(-0.22, 0.22);
    let head_rot = Quat::from_euler(EulerRot::YXZ, head_yaw, head_pitch, head_roll);

    // ── Clavicles: Rhythmic Shoulder Protraction & Elevation ─────────────────────────────────
    let arm_swing_wave = cos_p * fwd_sign * mb;
    let clav_lift_breathe = breathe * 0.018 * (1.0 - 0.5 * mb);
    let clav_l_rot = Quat::from_euler(
        EulerRot::YXZ,
        -arm_swing_wave * lerpf(0.04, 0.09, sb),
        0.0,
        clav_lift_breathe + sin_p * 0.028 * mb,
    );
    let clav_r_rot = Quat::from_euler(
        EulerRot::YXZ,
        arm_swing_wave * lerpf(0.04, 0.09, sb),
        0.0,
        -clav_lift_breathe + sin_p * 0.028 * mb,
    );

    // ── Weight-Bearing Arms & Weapons (Paladin vs. Vaelor P1/2 vs. Vaelor P3) ────────────────
    let arm_lag = (phase - 0.38).cos() * fwd_sign * mb;
    let (
        right_arm_rot,
        right_forearm_rot,
        weapon_rot,
        left_arm_rot,
        left_forearm_rot,
        left_hand_rot,
    ) = if is_p3_boss {
        // Vaelor Phase 3: Colossal bare-chested reverse-grip predator stalk.
        // Right shoulder stays cleanly abducted (+0.34 Z) so blazing reverse-grip blade clears
        // right forearm & torso at every stride phase with weighty trailing inertia.
        let r_x = lerpf(
            -0.18 + breathe * 0.020,
            -0.22 - arm_swing_wave * 0.24 - sb * 0.14,
            mb,
        );
        let r_y = lerpf(0.12, 0.16 - arm_swing_wave * 0.10, mb);
        let r_z = lerpf(0.34, 0.36 + 0.05 * sb, mb);
        let rf_x = lerpf(0.18 - breathe * 0.012, 0.22 + arm_lag * 0.14, mb);
        let wep = Quat::from_euler(
            EulerRot::XYZ,
            -0.34 + arm_lag * 0.08,
            -0.10,
            0.38 + sin_p * 0.04 * mb,
        );

        let l_x = lerpf(
            0.48 - breathe * 0.028,
            0.42 + arm_swing_wave * 0.36 + sb * 0.14,
            mb,
        );
        let l_y = lerpf(0.32, 0.26 - strafe_norm * 0.10 * mb, mb);
        let l_z = lerpf(0.22, 0.24 + 0.06 * sb, mb);
        let lf = Quat::from_euler(
            EulerRot::XYZ,
            lerpf(0.84, 0.90 + arm_lag * 0.18, mb),
            -0.38,
            0.0,
        );
        (
            Quat::from_euler(EulerRot::XYZ, r_x, r_y, r_z),
            Quat::from_rotation_x(rf_x),
            wep,
            Quat::from_euler(EulerRot::XYZ, l_x, l_y, l_z),
            lf,
            Quat::IDENTITY,
        )
    } else if is_boss {
        // Vaelor Phase 1 & 2: Heavy armored giant carrying a 2.4m blackened greatsword.
        // Deliberate heavy low-diagonal carry with delayed pendulum inertia synced to stride.
        let r_x = lerpf(
            0.20 + breathe * 0.018,
            0.12 - arm_swing_wave * 0.22 - sb * 0.16,
            mb,
        );
        let r_y = lerpf(-0.14, -0.18 + strafe_norm * 0.12 * mb, mb);
        let r_z = lerpf(-0.22, -0.26 - 0.06 * sb, mb);
        let rf_x = lerpf(0.46, 0.42 + arm_lag * 0.14, mb);
        let wep = Quat::from_euler(
            EulerRot::XYZ,
            lerpf(0.0, -0.12 - 0.10 * sb, mb) + arm_lag * 0.10,
            strafe_norm * 0.08 * mb,
            -0.06 * mb,
        );

        let l_x = lerpf(0.36 - breathe * 0.022, 0.32 + arm_swing_wave * 0.32, mb);
        let l_y = lerpf(0.22, 0.18 - strafe_norm * 0.10 * mb, mb);
        let l_z = lerpf(0.20, 0.22 + 0.06 * sb, mb);
        let lf = Quat::from_euler(
            EulerRot::XYZ,
            lerpf(0.66, 0.72 + arm_lag * 0.18, mb),
            -0.30,
            0.0,
        );
        (
            Quat::from_euler(EulerRot::XYZ, r_x, r_y, r_z),
            Quat::from_rotation_x(rf_x),
            wep,
            Quat::from_euler(EulerRot::XYZ, l_x, l_y, l_z),
            lf,
            Quat::IDENTITY,
        )
    } else {
        // Player (Paladin): Poised combat walk (shield ready across chest, battleaxe poised low-right)
        // smoothly transitioning into athletic sprinting (shield tucked tight, axe swept back dynamically).
        let walk_r_x = 0.18 - arm_swing_wave * 0.34;
        let sprint_r_x = -0.34 - arm_swing_wave * 0.44;
        let r_x = lerpf(0.24 + breathe * 0.022, lerpf(walk_r_x, sprint_r_x, sb), mb);
        let r_y = lerpf(-0.10, lerpf(-0.12, -0.24, sb), mb);
        let r_z = lerpf(-0.18, lerpf(-0.20, -0.32, sb), mb);
        let rf_x = lerpf(
            0.50,
            lerpf(0.56 + arm_lag * 0.18, 0.74 + arm_lag * 0.24, sb),
            mb,
        );
        let wep = Quat::from_euler(
            EulerRot::XYZ,
            lerpf(0.0, lerpf(-0.08, -0.32, sb) + arm_lag * 0.12, mb),
            0.0,
            lerpf(0.0, -0.08 * sb, mb),
        );

        // Shield arm: steady defensive guard while walking/strafing/backpedaling; tucked tight while sprinting
        let shield_guard_boost = if fwd_norm < -0.15 || strafe_norm.abs() > 0.35 {
            0.12 * (1.0 - sb)
        } else {
            0.0
        };
        let walk_l_x = 0.42 + shield_guard_boost + arm_swing_wave * 0.20;
        let sprint_l_x = 0.58 + arm_swing_wave * 0.46;
        let l_x = lerpf(0.44 - breathe * 0.022, lerpf(walk_l_x, sprint_l_x, sb), mb);
        let l_y = lerpf(0.28, lerpf(0.32, 0.44, sb), mb);
        let l_z = lerpf(0.16, lerpf(0.18, 0.10, sb), mb);
        let lf = Quat::from_euler(
            EulerRot::XYZ,
            lerpf(
                0.74,
                lerpf(0.80 + arm_lag * 0.12, 1.12 + arm_lag * 0.20, sb),
                mb,
            ),
            lerpf(-0.38, lerpf(-0.36, -0.52, sb), mb),
            0.0,
        );
        (
            Quat::from_euler(EulerRot::XYZ, r_x, r_y, r_z),
            Quat::from_rotation_x(rf_x),
            wep,
            Quat::from_euler(EulerRot::XYZ, l_x, l_y, l_z),
            lf,
            Quat::IDENTITY,
        )
    };

    // ── Flowing Cape / Mantle Dynamics ───────────────────────────────────────────────────────
    let cape_x = lerpf(
        0.08 + (t * 2.1).sin() * 0.025,
        0.22 + 0.34 * stride_scale + 0.30 * sb + cos_p * 0.07 * mb,
        mb,
    );
    let cape_y = (-torso_yaw * 0.35 - loco.smooth_yaw_rate * 0.08).clamp(-0.45, 0.45);
    let cape_rot = Quat::from_euler(EulerRot::XYZ, cape_x, cape_y, 0.0);

    EvaluatedLocomotionPose {
        root_offset,
        pelvis_rot,
        torso_rot,
        spine_lower_rot,
        spine_mid_rot,
        spine_upper_rot,
        head_rot,
        cape_rot,
        clavicle_l_rot: clav_l_rot,
        clavicle_r_rot: clav_r_rot,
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
    }
}

/// Smoothly blends two optional quaternions (falling back cleanly to identity when `None`).
#[inline]
fn blend_opt_quat(a: Option<Quat>, b: Option<Quat>, alpha: f32) -> Option<Quat> {
    match (a, b) {
        (Some(qa), Some(qb)) => Some(qa.slerp(qb, alpha)),
        (None, Some(qb)) => Some(Quat::IDENTITY.slerp(qb, alpha)),
        (Some(qa), None) => Some(qa.slerp(Quat::IDENTITY, alpha)),
        (None, None) => None,
    }
}

/// Smoothly interpolates all skeletal joint rotations and offsets between two [`EvaluatedCombatPose`]s.
pub fn blend_evaluated_poses(
    a: &EvaluatedCombatPose,
    b: &EvaluatedCombatPose,
    alpha: f32,
) -> EvaluatedCombatPose {
    let t = alpha.clamp(0.0, 1.0);
    EvaluatedCombatPose {
        root_offset: a.root_offset.lerp(b.root_offset, t),
        root_rot: a.root_rot.slerp(b.root_rot, t),
        pelvis_rot: a.pelvis_rot.slerp(b.pelvis_rot, t),
        torso_rot: a.torso_rot.slerp(b.torso_rot, t),
        spine_lower_rot: blend_opt_quat(a.spine_lower_rot, b.spine_lower_rot, t),
        spine_mid_rot: blend_opt_quat(a.spine_mid_rot, b.spine_mid_rot, t),
        spine_upper_rot: blend_opt_quat(a.spine_upper_rot, b.spine_upper_rot, t),
        head_rot: a.head_rot.slerp(b.head_rot, t),
        cape_rot: a.cape_rot.slerp(b.cape_rot, t),
        clavicle_l_rot: a.clavicle_l_rot.slerp(b.clavicle_l_rot, t),
        clavicle_r_rot: a.clavicle_r_rot.slerp(b.clavicle_r_rot, t),
        right_arm_rot: a.right_arm_rot.slerp(b.right_arm_rot, t),
        right_forearm_rot: a.right_forearm_rot.slerp(b.right_forearm_rot, t),
        weapon_rot: a.weapon_rot.slerp(b.weapon_rot, t),
        left_arm_rot: a.left_arm_rot.slerp(b.left_arm_rot, t),
        left_forearm_rot: a.left_forearm_rot.slerp(b.left_forearm_rot, t),
        left_hand_rot: a.left_hand_rot.slerp(b.left_hand_rot, t),
        left_leg_rot: a.left_leg_rot.slerp(b.left_leg_rot, t),
        left_shin_rot: a.left_shin_rot.slerp(b.left_shin_rot, t),
        left_foot_rot: blend_opt_quat(a.left_foot_rot, b.left_foot_rot, t),
        right_leg_rot: a.right_leg_rot.slerp(b.right_leg_rot, t),
        right_shin_rot: a.right_shin_rot.slerp(b.right_shin_rot, t),
        right_foot_rot: blend_opt_quat(a.right_foot_rot, b.right_foot_rot, t),
        eye_boost: lerpf(a.eye_boost, b.eye_boost, t),
        armor_emissive: b.armor_emissive,
        weapon_emissive: b.weapon_emissive,
        ember_core_emissive: b.ember_core_emissive,
        shield_emissive: b.shield_emissive,
    }
}

/// Computes a scalar angular/positional distance between two [`EvaluatedCombatPose`]s for
/// deterministic testing of distinct directional gait cycles.
pub fn locomotion_pose_distance(a: &EvaluatedCombatPose, b: &EvaluatedCombatPose) -> f32 {
    a.pelvis_rot.angle_between(b.pelvis_rot)
        + a.torso_rot.angle_between(b.torso_rot)
        + a.left_leg_rot.angle_between(b.left_leg_rot)
        + a.left_shin_rot.angle_between(b.left_shin_rot)
        + a.right_leg_rot.angle_between(b.right_leg_rot)
        + a.right_shin_rot.angle_between(b.right_shin_rot)
        + a.left_foot_rot
            .unwrap_or(Quat::IDENTITY)
            .angle_between(b.left_foot_rot.unwrap_or(Quat::IDENTITY))
        + a.right_foot_rot
            .unwrap_or(Quat::IDENTITY)
            .angle_between(b.right_foot_rot.unwrap_or(Quat::IDENTITY))
        + a.root_offset.distance(b.root_offset)
}
