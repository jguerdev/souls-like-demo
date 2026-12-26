use std::collections::HashMap;
use std::f32::consts::PI;

use bevy::prelude::Vec3;

use crate::combat::state::AttackId;

/// Deterministic lightweight PRNG (xorshift64) so boss AI decisions are reproducible
/// across headless tests and smoke runs.
pub fn next_rand_f32(state: &mut u64) -> f32 {
    let mut x = if *state == 0 {
        0x9E37_79B9_7F4A_7C15
    } else {
        *state
    };
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    ((x >> 40) as f32) / ((1_u32 << 24) as f32)
}

/// Result of Vaelor's distance/angle weighted AI move evaluation.
#[derive(Debug, Clone)]
pub struct BossMoveDecision {
    pub chosen: AttackId,
    pub weights_summary: String,
}

/// Deterministic kinematic velocity and vertical leap offset for a boss attack tick.
#[derive(Debug, Clone, Copy, Default)]
pub struct BossAttackMotion {
    pub velocity_xz: Vec3,
    pub vertical_offset: f32,
}

/// Normalized smooth bell curve `sin(pi * u)` over `[start, end]`, returning `0.0` outside.
fn window_bell(elapsed: f32, start: f32, end: f32) -> f32 {
    if elapsed < start || elapsed > end || end <= start {
        return 0.0;
    }
    let u = ((elapsed - start) / (end - start)).clamp(0.0, 1.0);
    (u * PI).sin()
}

/// Linearly decaying ramp from `1.0 -> 0.0` over `[start, end]`, returning `0.0` outside.
fn window_decay(elapsed: f32, start: f32, end: f32) -> f32 {
    if elapsed < start || elapsed > end || end <= start {
        return 0.0;
    }
    let u = ((elapsed - start) / (end - start)).clamp(0.0, 1.0);
    (1.0 - u) * (1.0 - u)
}

/// Evaluates multi-phase horizontal movement and vertical hop/leap arcs for all 14 of Vaelor's
/// attacks so every wind-up, feint, flank glide, flame charge, lunge, and plunge carries weight.
pub fn boss_attack_motion(
    move_id: AttackId,
    elapsed: f32,
    forward: Vec3,
    strafe_dir: f32,
) -> BossAttackMotion {
    let fwd = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    let sd = if strafe_dir < 0.0 { -1.0 } else { 1.0 };

    let (fwd_speed, right_speed, vertical_offset) = match move_id {
        AttackId::Cleave1 => {
            let coil = window_bell(elapsed, 0.06, 0.44);
            let surge = window_bell(elapsed, 0.72, 1.10);
            let slide = window_decay(elapsed, 1.10, 1.28);
            (
                -1.6 * coil + 4.4 * surge + 1.6 * slide,
                1.2 * coil - 0.8 * surge,
                0.0,
            )
        }
        AttackId::Cleave2 => {
            let coil = window_bell(elapsed, 0.04, 0.34);
            let surge = window_bell(elapsed, 0.56, 0.96);
            let slide = window_decay(elapsed, 0.96, 1.16);
            (
                -0.9 * coil + 4.8 * surge + 1.8 * slide,
                -1.1 * coil + 0.7 * surge,
                0.0,
            )
        }
        AttackId::OverheadSlam => {
            let coil = window_bell(elapsed, 0.08, 0.52);
            let surge = window_bell(elapsed, 0.92, 1.36);
            let hop = window_bell(elapsed, 0.94, 1.32) * 0.32;
            (-1.5 * coil + 5.2 * surge, 0.0, hop)
        }
        AttackId::LungingThrust => {
            let coil = window_bell(elapsed, 0.06, 0.48);
            let surge = window_bell(elapsed, 0.76, 1.25).powf(0.65);
            let brake = window_decay(elapsed, 1.25, 1.52);
            (-2.0 * coil + 13.8 * surge + 4.6 * brake, 0.0, 0.0)
        }
        AttackId::BackstepSweep => {
            let coil = window_bell(elapsed, 0.04, 0.42);
            let back = window_bell(elapsed, 0.74, 1.30).powf(0.7);
            let hop = window_bell(elapsed, 0.76, 1.28) * 0.68;
            (0.8 * coil - 7.2 * back, 0.0, hop)
        }
        AttackId::PommelBash => {
            let coil = window_bell(elapsed, 0.04, 0.36);
            let ram = window_bell(elapsed, 0.54, 0.88).powf(0.75);
            let settle = window_decay(elapsed, 0.88, 1.04);
            (-1.5 * coil + 7.2 * ram + 1.5 * settle, 0.0, 0.0)
        }
        AttackId::ExecutionerUppercut => {
            let stalk = if (0.18..0.94).contains(&elapsed) {
                let ramp = ((elapsed - 0.18) / 0.20).clamp(0.0, 1.0);
                2.5 * ramp
            } else {
                0.0
            };
            let launch = window_bell(elapsed, 0.94, 1.36).powf(0.7);
            let slide = window_decay(elapsed, 1.36, 1.60);
            let hop = window_bell(elapsed, 1.04, 1.48) * 0.52;
            (stalk + 7.8 * launch + 2.4 * slide, 0.0, hop)
        }
        AttackId::SidestepSlash => {
            let glide = window_bell(elapsed, 0.06, 0.64).powf(0.65);
            let cut_in = window_bell(elapsed, 0.66, 1.08).powf(0.75);
            let slide = window_decay(elapsed, 1.08, 1.28);
            let skim = window_bell(elapsed, 0.10, 0.54) * 0.24;
            (
                1.8 * glide + 7.2 * cut_in + 2.2 * slide,
                sd * (7.6 * glide - 2.2 * cut_in),
                skim,
            )
        }
        AttackId::WhirlwindTempest => {
            let coil = window_bell(elapsed, 0.08, 0.56);
            let spin_advance = if (0.88..=1.66).contains(&elapsed) {
                let u = ((elapsed - 0.88) / 0.78).clamp(0.0, 1.0);
                let ramp = (u / 0.15).min(1.0) * ((1.0 - u) / 0.15).min(1.0);
                5.8 * (0.45 + 0.55 * ramp)
            } else {
                0.0
            };
            let brake = window_decay(elapsed, 1.66, 1.98);
            let spin_hop = if (0.94..=1.64).contains(&elapsed) {
                let u = ((elapsed - 0.94) / 0.70).clamp(0.0, 1.0);
                (u * 2.0 * PI).sin().abs() * 0.16
            } else {
                0.0
            };
            (-1.4 * coil + spin_advance + 3.2 * brake, 0.0, spin_hop)
        }
        AttackId::FeintBackhopThrust => {
            let backhop = window_bell(elapsed, 0.06, 0.48).powf(0.75);
            let back_arc = window_bell(elapsed, 0.08, 0.46) * 0.52;
            let rebound = window_bell(elapsed, 0.86, 1.42).powf(0.62);
            let brake = window_decay(elapsed, 1.42, 1.70);
            (-6.8 * backhop + 14.4 * rebound + 4.2 * brake, 0.0, back_arc)
        }
        AttackId::EarthshakerSweep => {
            let plant_step = window_bell(elapsed, 0.06, 0.40);
            let rip_surge = window_bell(elapsed, 1.06, 1.44).powf(0.75);
            let heave = window_bell(elapsed, 1.06, 1.34) * 0.20;
            (2.8 * plant_step + 5.8 * rip_surge, 0.0, heave)
        }
        AttackId::AshJumpSlam => {
            let crouch = window_bell(elapsed, 0.04, 0.38);
            let soar = window_bell(elapsed, 0.40, 1.42).powf(0.55);
            let leap = window_bell(elapsed, 0.40, 1.44) * 3.85;
            (-1.2 * crouch + 10.2 * soar, 0.0, leap)
        }
        AttackId::CinderChargeSlash => {
            let brace = window_bell(elapsed, 0.06, 0.48);
            let surge = window_bell(elapsed, 1.12, 1.52).powf(0.68);
            let brake = window_decay(elapsed, 1.52, 1.84);
            (
                -1.4 * brace + 11.2 * surge + 3.4 * brake,
                0.8 * brace - 1.6 * surge,
                0.0,
            )
        }
        AttackId::InfernoExecutionSlam => {
            let brace = window_bell(elapsed, 0.08, 0.50);
            let surge = window_bell(elapsed, 1.14, 1.60).powf(0.72);
            let hop = window_bell(elapsed, 1.16, 1.56) * 0.58;
            let brake = window_decay(elapsed, 1.60, 1.82);
            (-1.3 * brace + 9.2 * surge + 2.2 * brake, 0.0, hop)
        }
        AttackId::CataclysmicFlameFissure => {
            // Heavy rear-step coil -> surging overhead earth-splitting slam forward
            let brace = window_bell(elapsed, 0.08, 0.56);
            let surge = window_bell(elapsed, 0.94, 1.40).powf(0.70);
            let hop = window_bell(elapsed, 0.98, 1.32) * 0.44;
            let settle = window_decay(elapsed, 1.40, 1.64);
            (-1.8 * brace + 6.8 * surge + 1.8 * settle, 0.0, hop)
        }
        AttackId::TectonicInfernoSlam => {
            // Deep crouch -> towering blazing arc leap -> meteoric earth-shattering plunge
            let crouch = window_bell(elapsed, 0.04, 0.34);
            let soar = window_bell(elapsed, 0.36, 1.34).powf(0.54);
            let leap = window_bell(elapsed, 0.36, 1.35) * 4.45;
            (-1.4 * crouch + 11.4 * soar, 0.0, leap)
        }
        AttackId::DemonicEmberRampage => {
            // Ferocious blazing rush cleave with sweeping lateral momentum
            let coil = window_bell(elapsed, 0.04, 0.38);
            let rush = window_bell(elapsed, 0.68, 1.14).powf(0.65);
            let slide = window_decay(elapsed, 1.14, 1.36);
            (
                -1.6 * coil + 11.0 * rush + 3.2 * slide,
                sd * (1.8 * coil - 2.4 * rush),
                0.0,
            )
        }
        AttackId::VolcanicUproot => {
            // Steps in to plunge sword into stone, braces while cracks spiderweb, then heaves skyward
            let plunge_step = window_bell(elapsed, 0.06, 0.42);
            let rip_surge = window_bell(elapsed, 0.92, 1.42).powf(0.72);
            let heave_hop = window_bell(elapsed, 1.12, 1.50) * 0.42;
            (3.4 * plunge_step + 5.6 * rip_surge, 0.0, heave_hop)
        }
        _ => (0.0, 0.0, 0.0),
    };

    BossAttackMotion {
        velocity_xz: fwd * fwd_speed + right * right_speed,
        vertical_offset,
    }
}

/// Evaluates candidate moves for *Vaelor, the Ashbound Warden* across his 14-move arsenal by range
/// band, facing angle (`0°` = in front, `180°` = behind), and phase. Filters cooling moves,
/// dampens immediate repeats to `0.18x`, and falls back to `Cleave1` if in melee reach.
pub fn select_boss_move(
    distance_m: f32,
    angle_deg: f32,
    phase: u8,
    cooldowns: &HashMap<AttackId, f32>,
    last_move: Option<AttackId>,
    rng_state: &mut u64,
) -> Option<BossMoveDecision> {
    let mut candidates: Vec<(AttackId, f32)> = Vec::with_capacity(14);
    let abs_angle = angle_deg.abs();

    if distance_m <= 3.8 && abs_angle >= 75.0 {
        candidates.push((AttackId::BackstepSweep, 4.5));
        if distance_m <= 3.6 {
            candidates.push((AttackId::WhirlwindTempest, 2.2));
        }
        if distance_m <= 3.0 {
            candidates.push((AttackId::PommelBash, 1.5));
        }
    } else if distance_m <= 3.2 {
        candidates.push((AttackId::BackstepSweep, 0.9));
    }

    if distance_m <= 4.6 {
        candidates.push((AttackId::Cleave1, 3.2));
    }

    if phase >= 2 && distance_m <= 4.4 {
        candidates.push((AttackId::Cleave2, 1.6));
    }

    if distance_m <= 3.2 {
        candidates.push((AttackId::PommelBash, 2.6));
    }

    if (1.4..=4.8).contains(&distance_m) {
        candidates.push((AttackId::ExecutionerUppercut, 2.5));
    }

    if (2.0..=6.2).contains(&distance_m) {
        candidates.push((AttackId::OverheadSlam, 2.2));
    }

    if (2.2..=6.6).contains(&distance_m) {
        candidates.push((AttackId::SidestepSlash, 2.7));
    }

    if (2.2..=6.4).contains(&distance_m) || (phase >= 2 && (6.4..=9.5).contains(&distance_m)) {
        candidates.push((AttackId::FeintBackhopThrust, 2.5));
    }

    if (2.5..=7.5).contains(&distance_m) {
        candidates.push((AttackId::WhirlwindTempest, 2.3));
    }

    if (2.4..=7.0).contains(&distance_m) {
        let w = if phase >= 2 { 2.8 } else { 2.1 };
        candidates.push((AttackId::EarthshakerSweep, w));
    }

    if (phase == 1 && (2.8..=7.8).contains(&distance_m))
        || (phase >= 2 && (2.4..=8.6).contains(&distance_m))
    {
        let w = if phase >= 2 { 3.2 } else { 2.2 };
        candidates.push((AttackId::CinderChargeSlash, w));
    }

    if (phase == 1 && (2.4..=6.8).contains(&distance_m))
        || (phase >= 2 && (2.0..=7.8).contains(&distance_m))
    {
        let w = if phase >= 2 { 3.0 } else { 2.0 };
        candidates.push((AttackId::InfernoExecutionSlam, w));
    }

    if (5.5..=12.5).contains(&distance_m) {
        candidates.push((AttackId::LungingThrust, 3.4));
    }

    if phase >= 2 && (4.0..=14.0).contains(&distance_m) {
        candidates.push((AttackId::AshJumpSlam, 3.6));
    }

    // Phase 3 signature fire & earth-shattering moveset (Ashbound Fury)
    if phase >= 3 {
        if (2.4..=10.5).contains(&distance_m) {
            candidates.push((AttackId::CataclysmicFlameFissure, 4.4));
        }
        if (3.8..=14.5).contains(&distance_m) {
            candidates.push((AttackId::TectonicInfernoSlam, 4.6));
        }
        if (1.4..=7.8).contains(&distance_m) {
            candidates.push((AttackId::DemonicEmberRampage, 4.5));
        }
        if distance_m <= 6.8 {
            candidates.push((AttackId::VolcanicUproot, 4.2));
        }
    }

    let mut weighted: Vec<(AttackId, f32)> = candidates
        .into_iter()
        .filter(|(id, _)| cooldowns.get(id).copied().unwrap_or(0.0) <= 0.0)
        .map(|(id, mut w)| {
            if last_move == Some(id) {
                w *= 0.18;
            }
            (id, w)
        })
        .collect();

    if weighted.is_empty() {
        if distance_m <= 4.8 {
            weighted.push((AttackId::Cleave1, 1.0));
        } else {
            return None;
        }
    }

    let mut summary = String::with_capacity(weighted.len() * 20);
    for (idx, (id, w)) in weighted.iter().enumerate() {
        if idx > 0 {
            summary.push(',');
        }
        use std::fmt::Write;
        let _ = write!(summary, "{}:{w:.1}", id.as_str());
    }

    let total_weight: f32 = weighted.iter().map(|(_, w)| *w).sum();
    let mut roll = next_rand_f32(rng_state) * total_weight;
    let mut chosen = weighted[0].0;
    for (id, w) in &weighted {
        roll -= *w;
        if roll <= 0.0 {
            chosen = *id;
            break;
        }
    }

    Some(BossMoveDecision {
        chosen,
        weights_summary: summary,
    })
}

/// Evaluates whether Vaelor chains out of `current_move` into a follow-up strike at the combo
/// window across his 4+ distinct multi-step combo routes:
/// 1. **Warden's Triple Cleave:** `Cleave1 -> Cleave2 -> ExecutionerUppercut | OverheadSlam`
/// 2. **Close-Quarters Crush Chain:** `PommelBash -> Cleave1 -> BackstepSweep | Cleave2`
/// 3. **Flank-Pursuit Chain:** `SidestepSlash -> LungingThrust (roll-catcher) | Cleave2 | BackstepSweep`
/// 4. **Relentless Tempest / Flame-Breaker Mix-up (Phase 2):** `Cleave2 / BackstepSweep -> WhirlwindTempest | CinderChargeSlash | InfernoExecutionSlam`
pub fn roll_boss_combo_followup(
    current_move: AttackId,
    distance_m: f32,
    phase: u8,
    rng_state: &mut u64,
) -> Option<AttackId> {
    let roll = next_rand_f32(rng_state);
    match current_move {
        AttackId::Cleave1 => {
            if distance_m < 3.0 && roll < 0.20 {
                Some(AttackId::PommelBash)
            } else if distance_m < 5.4 && roll < 0.72 {
                Some(AttackId::Cleave2)
            } else if distance_m < 3.8 && roll < 0.88 {
                Some(AttackId::BackstepSweep)
            } else {
                None
            }
        }
        AttackId::Cleave2 => {
            if phase >= 3 && distance_m < 7.2 {
                if roll < 0.30 {
                    Some(AttackId::CataclysmicFlameFissure)
                } else if roll < 0.54 {
                    Some(AttackId::VolcanicUproot)
                } else if roll < 0.72 {
                    Some(AttackId::DemonicEmberRampage)
                } else {
                    None
                }
            } else if phase >= 2 && distance_m < 6.4 {
                if roll < 0.22 {
                    Some(AttackId::WhirlwindTempest)
                } else if roll < 0.40 {
                    Some(AttackId::CinderChargeSlash)
                } else if roll < 0.54 {
                    Some(AttackId::InfernoExecutionSlam)
                } else if distance_m < 4.8 && roll < 0.72 {
                    Some(AttackId::ExecutionerUppercut)
                } else {
                    None
                }
            } else if distance_m < 5.2 {
                if roll < 0.28 {
                    Some(AttackId::ExecutionerUppercut)
                } else if roll < 0.48 {
                    Some(AttackId::OverheadSlam)
                } else {
                    None
                }
            } else {
                None
            }
        }
        AttackId::PommelBash => {
            if distance_m < 4.6 && roll < 0.58 {
                Some(AttackId::Cleave1)
            } else if phase >= 2 && distance_m < 5.2 && roll < 0.74 {
                Some(AttackId::InfernoExecutionSlam)
            } else {
                None
            }
        }
        AttackId::SidestepSlash => {
            if (3.8..=8.8).contains(&distance_m) && roll < 0.58 {
                Some(AttackId::LungingThrust)
            } else if distance_m < 4.6 && roll < 0.46 {
                Some(AttackId::Cleave2)
            } else if distance_m < 3.4 && roll < 0.68 {
                Some(AttackId::BackstepSweep)
            } else {
                None
            }
        }
        AttackId::BackstepSweep => {
            if phase >= 3 && (2.8..=9.2).contains(&distance_m) {
                if roll < 0.34 {
                    Some(AttackId::CataclysmicFlameFissure)
                } else if roll < 0.62 {
                    Some(AttackId::DemonicEmberRampage)
                } else {
                    None
                }
            } else if phase >= 2 && (3.2..=8.2).contains(&distance_m) {
                if roll < 0.30 {
                    Some(AttackId::CinderChargeSlash)
                } else if roll < 0.50 {
                    Some(AttackId::LungingThrust)
                } else {
                    None
                }
            } else {
                None
            }
        }
        AttackId::DemonicEmberRampage => {
            // Ferocious 2-3 step Phase 3 blazing rush combo:
            // DemonicEmberRampage -> EarthshakerSweep (flame drag) | Cleave2 -> CataclysmicFlameFissure
            if distance_m < 6.4 {
                if roll < 0.34 {
                    Some(AttackId::EarthshakerSweep)
                } else if roll < 0.64 {
                    Some(AttackId::CataclysmicFlameFissure)
                } else if distance_m < 4.8 && roll < 0.82 {
                    Some(AttackId::Cleave2)
                } else {
                    None
                }
            } else if distance_m < 9.5 && roll < 0.45 {
                Some(AttackId::CataclysmicFlameFissure)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Returns the post-move cooldown duration (seconds) so Vaelor cycles across his 14-move arsenal.
pub fn cooldown_for_boss_move(move_id: AttackId) -> f32 {
    match move_id {
        AttackId::Cleave1 => 2.2,
        AttackId::Cleave2 => 2.6,
        AttackId::OverheadSlam => 4.4,
        AttackId::LungingThrust => 4.8,
        AttackId::BackstepSweep => 4.0,
        AttackId::PommelBash => 3.4,
        AttackId::ExecutionerUppercut => 4.6,
        AttackId::SidestepSlash => 4.2,
        AttackId::WhirlwindTempest => 5.6,
        AttackId::FeintBackhopThrust => 5.2,
        AttackId::EarthshakerSweep => 5.8,
        AttackId::AshJumpSlam => 6.5,
        AttackId::CinderChargeSlash => 7.2,
        AttackId::InfernoExecutionSlam => 7.8,
        AttackId::CataclysmicFlameFissure => 6.4,
        AttackId::TectonicInfernoSlam => 7.2,
        AttackId::DemonicEmberRampage => 5.2,
        AttackId::VolcanicUproot => 6.6,
        _ => 2.0,
    }
}

/// Computes signed angle in degrees from `boss_forward` to `to_target` in the XZ plane.
pub fn signed_angle_deg_xz(
    boss_forward: bevy::prelude::Vec3,
    to_target: bevy::prelude::Vec3,
) -> f32 {
    let f = bevy::prelude::Vec2::new(boss_forward.x, boss_forward.z).normalize_or_zero();
    let t = bevy::prelude::Vec2::new(to_target.x, to_target.z).normalize_or_zero();
    if f.length_squared() < 1e-4 || t.length_squared() < 1e-4 {
        return 0.0;
    }
    let dot = f.dot(t).clamp(-1.0, 1.0);
    let cross = f.x * t.y - f.y * t.x;
    cross.atan2(dot).to_degrees()
}
