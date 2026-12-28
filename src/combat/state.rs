use std::collections::HashMap;
use std::fs;
use std::path::Path;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

/// Global combat tuning parameters loaded from `assets/config/combat.ron`
/// (with compiled defaults matching PLAN.md §5).
#[derive(Resource, Debug, Clone, Serialize, Deserialize)]
pub struct CombatConfig {
    pub player_max_hp: f32,
    pub boss_max_hp: f32,
    pub boss_phase2_hp_ratio: f32,
    #[serde(default = "default_boss_phase3_hp_ratio")]
    pub boss_phase3_hp_ratio: f32,
    pub player_max_stamina: f32,
    pub stamina_regen_rate: f32,
    pub stamina_lockout_normal_s: f32,
    pub stamina_lockout_exhausted_s: f32,
    pub sprint_stamina_per_sec: f32,
    pub player_max_poise: f32,
    pub player_poise_reset_s: f32,
    pub boss_max_poise: f32,
    pub boss_poise_reset_s: f32,
    pub flask_max_charges: u32,
    pub flask_heal_amount: f32,
    pub flask_trigger_s: f32,
    pub flask_total_s: f32,
    #[serde(default = "default_flask_dodge_cancel_s")]
    pub flask_dodge_cancel_s: f32,
    pub flask_move_speed_mult: f32,
    pub dodge_total_s: f32,
    pub dodge_iframe_start_s: f32,
    pub dodge_iframe_end_s: f32,
    pub dodge_roll_attack_cancel_s: f32,
    pub dodge_stamina_cost: f32,
    pub dodge_speed_mps: f32,
    pub parry_total_s: f32,
    pub parry_active_start_s: f32,
    pub parry_active_end_s: f32,
    pub parry_stamina_cost: f32,
    pub parry_stagger_duration_s: f32,
    pub poise_stagger_boss_s: f32,
    pub poise_stagger_player_s: f32,
    pub hitstun_player_light_s: f32,
    pub hitstun_player_heavy_s: f32,
    pub hitstun_boss_light_s: f32,
    pub hitstun_boss_heavy_s: f32,
    pub riposte_total_s: f32,
    pub riposte_impact_s: f32,
    pub riposte_damage: f32,
    pub riposte_max_range_m: f32,
    pub riposte_max_angle_deg: f32,
    pub input_buffer_ttl_s: f32,
    pub hitstop_normal_s: f32,
    pub hitstop_heavy_s: f32,
    pub near_miss_window_s: f32,
}

impl Default for CombatConfig {
    fn default() -> Self {
        Self {
            player_max_hp: 1000.0,
            boss_max_hp: 2600.0,
            boss_phase2_hp_ratio: 0.5,
            boss_phase3_hp_ratio: default_boss_phase3_hp_ratio(),
            player_max_stamina: 120.0,
            stamina_regen_rate: 42.0,
            stamina_lockout_normal_s: 0.65,
            stamina_lockout_exhausted_s: 1.10,
            sprint_stamina_per_sec: 12.0,
            player_max_poise: 45.0,
            player_poise_reset_s: 4.0,
            boss_max_poise: 120.0,
            boss_poise_reset_s: 5.5,
            flask_max_charges: 5,
            flask_heal_amount: 450.0,
            flask_trigger_s: 0.43,
            flask_total_s: 0.92,
            flask_dodge_cancel_s: default_flask_dodge_cancel_s(),
            flask_move_speed_mult: 0.40,
            dodge_total_s: 0.62,
            dodge_iframe_start_s: 0.04,
            dodge_iframe_end_s: 0.36,
            dodge_roll_attack_cancel_s: 0.42,
            dodge_stamina_cost: 22.0,
            dodge_speed_mps: 10.6,
            parry_total_s: 0.55,
            parry_active_start_s: 0.07,
            parry_active_end_s: 0.28,
            parry_stamina_cost: 16.0,
            parry_stagger_duration_s: 3.0,
            poise_stagger_boss_s: 2.6,
            poise_stagger_player_s: 0.75,
            hitstun_player_light_s: 0.34,
            hitstun_player_heavy_s: 0.48,
            hitstun_boss_light_s: 0.24,
            hitstun_boss_heavy_s: 0.40,
            riposte_total_s: 1.25,
            riposte_impact_s: 0.40,
            riposte_damage: 500.0,
            riposte_max_range_m: 2.6,
            riposte_max_angle_deg: 55.0,
            input_buffer_ttl_s: 0.22,
            hitstop_normal_s: 0.045,
            hitstop_heavy_s: 0.085,
            near_miss_window_s: 0.150,
        }
    }
}

/// Default late-recovery dodge-roll cancel time for Dark Souls 3–paced Estus drinking.
fn default_flask_dodge_cancel_s() -> f32 {
    0.74
}

/// Default HP threshold ratio (`35%`) triggering Vaelor's Phase 3 transformation cutscene.
fn default_boss_phase3_hp_ratio() -> f32 {
    0.35
}

impl CombatConfig {
    /// Loads [`CombatConfig`] from a RON file, falling back to compiled defaults if absent or invalid.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        match fs::read_to_string(path) {
            Ok(raw) => match ron::from_str::<Self>(&raw) {
                Ok(cfg) => {
                    info!(
                        target: "ashbound::assets",
                        path = %path.display(),
                        "Loaded CombatConfig from RON"
                    );
                    cfg
                }
                Err(err) => {
                    warn!(
                        target: "ashbound::assets",
                        path = %path.display(),
                        error = %err,
                        "Failed parsing CombatConfig RON; using compiled defaults"
                    );
                    Self::default()
                }
            },
            Err(_) => {
                info!(
                    target: "ashbound::assets",
                    path = %path.display(),
                    "CombatConfig RON not found; using compiled defaults"
                );
                Self::default()
            }
        }
    }
}

/// Unique identifier for every player and boss melee move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AttackId {
    Light1,
    Light2,
    Light3,
    Heavy1,
    RollAttack,
    Cleave1,
    Cleave2,
    OverheadSlam,
    LungingThrust,
    BackstepSweep,
    PommelBash,
    ExecutionerUppercut,
    SidestepSlash,
    WhirlwindTempest,
    FeintBackhopThrust,
    EarthshakerSweep,
    AshJumpSlam,
    CinderChargeSlash,
    InfernoExecutionSlam,
    CataclysmicFlameFissure,
    TectonicInfernoSlam,
    DemonicEmberRampage,
    VolcanicUproot,
    // Hollow Soldier
    HollowSlash,
    HollowOverhead,
}

/// Geometric collision profile for an attack's active melee hitbox so thrusts, wide cleaves,
/// tight hilt bashes, narrow vertical slams, and 360° spins each demand authentic dodge answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum HitboxShape {
    /// Forward-pointing capsule (narrow, deep piercing thrusts & standard player swings).
    #[default]
    ForwardCapsule,
    /// Wide horizontal sweeping capsule oriented laterally across the front arc.
    WideArc,
    /// Compact close-range cuboid for blunt hilt/pommel guard-breaks.
    TightBox,
    /// Tall, narrow vertical cleave cuboid rewarding lateral dodge-rolls.
    VerticalCleave,
    /// Full 360° perimeter cylinder around the attacker for spinning sweeps.
    PerimeterSpin,
}

impl AttackId {
    /// Returns every move in Vaelor's 18-move boss arsenal (14 Phase 1/2 + 4 Phase 3 signature moves).
    pub const fn all_boss_moves() -> [Self; 18] {
        [
            Self::Cleave1,
            Self::Cleave2,
            Self::OverheadSlam,
            Self::LungingThrust,
            Self::BackstepSweep,
            Self::PommelBash,
            Self::ExecutionerUppercut,
            Self::SidestepSlash,
            Self::WhirlwindTempest,
            Self::FeintBackhopThrust,
            Self::EarthshakerSweep,
            Self::AshJumpSlam,
            Self::CinderChargeSlash,
            Self::InfernoExecutionSlam,
            Self::CataclysmicFlameFissure,
            Self::TectonicInfernoSlam,
            Self::DemonicEmberRampage,
            Self::VolcanicUproot,
        ]
    }

    /// Returns the 4 Phase 3 signature fire & earth-shattering boss moves.
    pub const fn phase3_boss_moves() -> [Self; 4] {
        [
            Self::CataclysmicFlameFissure,
            Self::TectonicInfernoSlam,
            Self::DemonicEmberRampage,
            Self::VolcanicUproot,
        ]
    }

    /// Returns the canonical string identifier used in telemetry and debug overlays.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light1 => "Light1",
            Self::Light2 => "Light2",
            Self::Light3 => "Light3",
            Self::Heavy1 => "Heavy1",
            Self::RollAttack => "RollAttack",
            Self::Cleave1 => "Cleave1",
            Self::Cleave2 => "Cleave2",
            Self::OverheadSlam => "OverheadSlam",
            Self::LungingThrust => "LungingThrust",
            Self::BackstepSweep => "BackstepSweep",
            Self::PommelBash => "PommelBash",
            Self::ExecutionerUppercut => "ExecutionerUppercut",
            Self::SidestepSlash => "SidestepSlash",
            Self::WhirlwindTempest => "WhirlwindTempest",
            Self::FeintBackhopThrust => "FeintBackhopThrust",
            Self::EarthshakerSweep => "EarthshakerSweep",
            Self::AshJumpSlam => "AshJumpSlam",
            Self::CinderChargeSlash => "CinderChargeSlash",
            Self::InfernoExecutionSlam => "InfernoExecutionSlam",
            Self::CataclysmicFlameFissure => "CataclysmicFlameFissure",
            Self::TectonicInfernoSlam => "TectonicInfernoSlam",
            Self::DemonicEmberRampage => "DemonicEmberRampage",
            Self::VolcanicUproot => "VolcanicUproot",
            Self::HollowSlash => "HollowSlash",
            Self::HollowOverhead => "HollowOverhead",
        }
    }

    /// Returns `true` if this attack belongs to Vaelor's boss moveset.
    pub fn is_boss_move(self) -> bool {
        matches!(
            self,
            Self::Cleave1
                | Self::Cleave2
                | Self::OverheadSlam
                | Self::LungingThrust
                | Self::BackstepSweep
                | Self::PommelBash
                | Self::ExecutionerUppercut
                | Self::SidestepSlash
                | Self::WhirlwindTempest
                | Self::FeintBackhopThrust
                | Self::EarthshakerSweep
                | Self::AshJumpSlam
                | Self::CinderChargeSlash
                | Self::InfernoExecutionSlam
                | Self::CataclysmicFlameFissure
                | Self::TectonicInfernoSlam
                | Self::DemonicEmberRampage
                | Self::VolcanicUproot
        )
    }

    /// Returns `true` for Vaelor's 4 Phase 3 fire & earth-shattering signature moves.
    pub fn is_phase3_move(self) -> bool {
        matches!(
            self,
            Self::CataclysmicFlameFissure
                | Self::TectonicInfernoSlam
                | Self::DemonicEmberRampage
                | Self::VolcanicUproot
        )
    }

    /// Returns `true` for Vaelor's unblockable flame-charged special attacks (Phase 1/2 & Phase 3).
    pub fn is_flame_special(self) -> bool {
        matches!(
            self,
            Self::CinderChargeSlash
                | Self::InfernoExecutionSlam
                | Self::CataclysmicFlameFissure
                | Self::TectonicInfernoSlam
                | Self::VolcanicUproot
        )
    }

    /// Returns the exact attack elapsed time (in seconds) when the greatsword bursts into
    /// bright flame (`~0.40–0.45s` right before `active_start`) for flame-charged specials.
    pub fn flame_ignition_time(self, def: &AttackDef) -> Option<f32> {
        match self {
            Self::CinderChargeSlash => Some((def.active_start - 0.40).max(0.10)),
            Self::InfernoExecutionSlam => Some((def.active_start - 0.42).max(0.10)),
            Self::CataclysmicFlameFissure => Some((def.active_start - 0.44).max(0.10)),
            Self::TectonicInfernoSlam => Some((def.active_start - 0.45).max(0.10)),
            Self::VolcanicUproot => Some((def.active_start - 0.42).max(0.10)),
            _ => None,
        }
    }

    /// Returns `(start_radius, end_radius)` in meters for expanding ground shockwave attacks.
    pub fn shockwave_radius_range(self) -> (f32, f32) {
        match self {
            Self::EarthshakerSweep => (1.2, 5.8),
            Self::AshJumpSlam => (1.5, 8.5),
            Self::TectonicInfernoSlam => (1.6, 9.2),
            Self::VolcanicUproot => (1.4, 6.8),
            _ => (1.5, 6.0),
        }
    }
}

/// Frame-data and hitbox definition for an attack move.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttackDef {
    pub total_duration: f32,
    pub active_start: f32,
    pub active_end: f32,
    pub combo_window_start: f32,
    pub dodge_cancel_start: f32,
    pub stamina_cost: f32,
    pub damage: f32,
    pub poise_damage: f32,
    pub lunge_speed: f32,
    pub lunge_start: f32,
    pub lunge_end: f32,
    pub parryable: bool,
    #[serde(default)]
    pub unblockable: bool,
    pub hyper_armor: bool,
    #[serde(default)]
    pub hitbox_shape: HitboxShape,
    pub hitbox_radius: f32,
    pub hitbox_half_length: f32,
    pub hitbox_forward_offset: f32,
    pub hitbox_height: f32,
    pub next_combo: Option<AttackId>,
    pub shockwave_ring: bool,
}

/// Data-driven move frame table loaded from `assets/config/moves.ron` (with compiled defaults).
#[derive(Resource, Debug, Clone, Serialize, Deserialize)]
pub struct MoveTable {
    pub moves: HashMap<AttackId, AttackDef>,
}

impl Default for MoveTable {
    fn default() -> Self {
        let mut moves = HashMap::new();
        moves.insert(
            AttackId::Light1,
            AttackDef {
                total_duration: 0.72,
                active_start: 0.22,
                active_end: 0.36,
                combo_window_start: 0.44,
                dodge_cancel_start: 0.48,
                stamina_cost: 18.0,
                damage: 110.0,
                poise_damage: 28.0,
                lunge_speed: 3.2,
                lunge_start: 0.12,
                lunge_end: 0.34,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.72,
                hitbox_half_length: 0.65,
                hitbox_forward_offset: 1.35,
                hitbox_height: 1.1,
                next_combo: Some(AttackId::Light2),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::Light2,
            AttackDef {
                total_duration: 0.74,
                active_start: 0.20,
                active_end: 0.35,
                combo_window_start: 0.45,
                dodge_cancel_start: 0.48,
                stamina_cost: 18.0,
                damage: 125.0,
                poise_damage: 30.0,
                lunge_speed: 3.0,
                lunge_start: 0.10,
                lunge_end: 0.33,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.75,
                hitbox_half_length: 0.65,
                hitbox_forward_offset: 1.38,
                hitbox_height: 1.1,
                next_combo: Some(AttackId::Light3),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::Light3,
            AttackDef {
                total_duration: 0.95,
                active_start: 0.28,
                active_end: 0.44,
                combo_window_start: 0.75,
                dodge_cancel_start: 0.68,
                stamina_cost: 24.0,
                damage: 165.0,
                poise_damage: 48.0,
                lunge_speed: 4.2,
                lunge_start: 0.16,
                lunge_end: 0.42,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.85,
                hitbox_half_length: 0.72,
                hitbox_forward_offset: 1.50,
                hitbox_height: 1.1,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::Heavy1,
            AttackDef {
                total_duration: 1.18,
                active_start: 0.48,
                active_end: 0.66,
                combo_window_start: 0.92,
                dodge_cancel_start: 0.85,
                stamina_cost: 34.0,
                damage: 240.0,
                poise_damage: 72.0,
                lunge_speed: 5.0,
                lunge_start: 0.34,
                lunge_end: 0.60,
                parryable: true,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.92,
                hitbox_half_length: 0.80,
                hitbox_forward_offset: 1.65,
                hitbox_height: 1.1,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::RollAttack,
            AttackDef {
                total_duration: 0.68,
                active_start: 0.18,
                active_end: 0.32,
                combo_window_start: 0.44,
                dodge_cancel_start: 0.46,
                stamina_cost: 16.0,
                damage: 105.0,
                poise_damage: 25.0,
                lunge_speed: 4.5,
                lunge_start: 0.08,
                lunge_end: 0.30,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.70,
                hitbox_half_length: 0.70,
                hitbox_forward_offset: 1.45,
                hitbox_height: 1.0,
                next_combo: Some(AttackId::Light2),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::Cleave1,
            AttackDef {
                total_duration: 1.78,
                active_start: 0.92,
                active_end: 1.12,
                combo_window_start: 1.24,
                dodge_cancel_start: 1.60,
                stamina_cost: 0.0,
                damage: 210.0,
                poise_damage: 35.0,
                lunge_speed: 3.0,
                lunge_start: 0.74,
                lunge_end: 1.08,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::WideArc,
                hitbox_radius: 1.05,
                hitbox_half_length: 1.85,
                hitbox_forward_offset: 2.35,
                hitbox_height: 1.35,
                next_combo: Some(AttackId::Cleave2),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::Cleave2,
            AttackDef {
                total_duration: 1.82,
                active_start: 0.78,
                active_end: 0.98,
                combo_window_start: 1.14,
                dodge_cancel_start: 1.70,
                stamina_cost: 0.0,
                damage: 230.0,
                poise_damage: 40.0,
                lunge_speed: 4.8,
                lunge_start: 0.56,
                lunge_end: 0.96,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::WideArc,
                hitbox_radius: 1.10,
                hitbox_half_length: 1.95,
                hitbox_forward_offset: 2.40,
                hitbox_height: 1.35,
                next_combo: Some(AttackId::ExecutionerUppercut),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::OverheadSlam,
            AttackDef {
                total_duration: 2.55,
                active_start: 1.25,
                active_end: 1.46,
                combo_window_start: 2.45,
                dodge_cancel_start: 2.45,
                stamina_cost: 0.0,
                damage: 340.0,
                poise_damage: 65.0,
                lunge_speed: 5.2,
                lunge_start: 0.92,
                lunge_end: 1.36,
                parryable: false,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::VerticalCleave,
                hitbox_radius: 0.85,
                hitbox_half_length: 1.75,
                hitbox_forward_offset: 2.65,
                hitbox_height: 1.25,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::LungingThrust,
            AttackDef {
                total_duration: 2.10,
                active_start: 1.05,
                active_end: 1.30,
                combo_window_start: 1.98,
                dodge_cancel_start: 1.98,
                stamina_cost: 0.0,
                damage: 260.0,
                poise_damage: 45.0,
                lunge_speed: 13.5,
                lunge_start: 0.78,
                lunge_end: 1.25,
                parryable: true,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.78,
                hitbox_half_length: 2.05,
                hitbox_forward_offset: 2.95,
                hitbox_height: 1.25,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::BackstepSweep,
            AttackDef {
                total_duration: 1.65,
                active_start: 0.72,
                active_end: 0.92,
                combo_window_start: 1.18,
                dodge_cancel_start: 1.54,
                stamina_cost: 0.0,
                damage: 180.0,
                poise_damage: 30.0,
                lunge_speed: -7.2,
                lunge_start: 0.78,
                lunge_end: 1.32,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::PerimeterSpin,
                hitbox_radius: 2.85,
                hitbox_half_length: 0.60,
                hitbox_forward_offset: 0.45,
                hitbox_height: 1.20,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::PommelBash,
            AttackDef {
                total_duration: 1.52,
                active_start: 0.72,
                active_end: 0.90,
                combo_window_start: 1.04,
                dodge_cancel_start: 1.42,
                stamina_cost: 0.0,
                damage: 165.0,
                poise_damage: 75.0,
                lunge_speed: 7.0,
                lunge_start: 0.56,
                lunge_end: 0.88,
                parryable: false,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::TightBox,
                hitbox_radius: 0.85,
                hitbox_half_length: 0.85,
                hitbox_forward_offset: 1.55,
                hitbox_height: 1.35,
                next_combo: Some(AttackId::Cleave1),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::ExecutionerUppercut,
            AttackDef {
                total_duration: 2.30,
                active_start: 1.15,
                active_end: 1.38,
                combo_window_start: 2.18,
                dodge_cancel_start: 2.20,
                stamina_cost: 0.0,
                damage: 295.0,
                poise_damage: 60.0,
                lunge_speed: 7.8,
                lunge_start: 0.95,
                lunge_end: 1.36,
                parryable: true,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::VerticalCleave,
                hitbox_radius: 0.82,
                hitbox_half_length: 1.65,
                hitbox_forward_offset: 2.50,
                hitbox_height: 1.45,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::SidestepSlash,
            AttackDef {
                total_duration: 1.76,
                active_start: 0.88,
                active_end: 1.08,
                combo_window_start: 1.20,
                dodge_cancel_start: 1.64,
                stamina_cost: 0.0,
                damage: 215.0,
                poise_damage: 36.0,
                lunge_speed: 7.0,
                lunge_start: 0.68,
                lunge_end: 1.08,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::WideArc,
                hitbox_radius: 1.00,
                hitbox_half_length: 1.80,
                hitbox_forward_offset: 2.25,
                hitbox_height: 1.25,
                next_combo: Some(AttackId::Cleave2),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::WhirlwindTempest,
            AttackDef {
                total_duration: 2.58,
                active_start: 1.02,
                active_end: 1.66,
                combo_window_start: 2.45,
                dodge_cancel_start: 2.48,
                stamina_cost: 0.0,
                damage: 275.0,
                poise_damage: 52.0,
                lunge_speed: 5.8,
                lunge_start: 0.90,
                lunge_end: 1.66,
                parryable: true,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::PerimeterSpin,
                hitbox_radius: 3.10,
                hitbox_half_length: 0.50,
                hitbox_forward_offset: 0.25,
                hitbox_height: 1.25,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::FeintBackhopThrust,
            AttackDef {
                total_duration: 2.34,
                active_start: 1.22,
                active_end: 1.46,
                combo_window_start: 2.22,
                dodge_cancel_start: 2.24,
                stamina_cost: 0.0,
                damage: 280.0,
                poise_damage: 48.0,
                lunge_speed: 14.2,
                lunge_start: 0.86,
                lunge_end: 1.42,
                parryable: true,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.76,
                hitbox_half_length: 2.15,
                hitbox_forward_offset: 3.05,
                hitbox_height: 1.28,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::EarthshakerSweep,
            AttackDef {
                total_duration: 2.54,
                active_start: 1.28,
                active_end: 1.56,
                combo_window_start: 2.42,
                dodge_cancel_start: 2.44,
                stamina_cost: 0.0,
                damage: 310.0,
                poise_damage: 72.0,
                lunge_speed: 5.6,
                lunge_start: 1.08,
                lunge_end: 1.42,
                parryable: false,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::PerimeterSpin,
                hitbox_radius: 1.20,
                hitbox_half_length: 0.50,
                hitbox_forward_offset: 0.50,
                hitbox_height: 0.70,
                next_combo: None,
                shockwave_ring: true,
            },
        );
        moves.insert(
            AttackId::AshJumpSlam,
            AttackDef {
                total_duration: 2.85,
                active_start: 1.45,
                active_end: 1.78,
                combo_window_start: 2.75,
                dodge_cancel_start: 2.75,
                stamina_cost: 0.0,
                damage: 380.0,
                poise_damage: 80.0,
                lunge_speed: 10.2,
                lunge_start: 0.42,
                lunge_end: 1.42,
                parryable: false,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::PerimeterSpin,
                hitbox_radius: 1.50,
                hitbox_half_length: 0.50,
                hitbox_forward_offset: 0.50,
                hitbox_height: 0.80,
                next_combo: None,
                shockwave_ring: true,
            },
        );
        moves.insert(
            AttackId::CinderChargeSlash,
            AttackDef {
                total_duration: 2.48,
                active_start: 1.28,
                active_end: 1.54,
                combo_window_start: 2.38,
                dodge_cancel_start: 2.40,
                stamina_cost: 0.0,
                damage: 345.0,
                poise_damage: 78.0,
                lunge_speed: 10.5,
                lunge_start: 1.12,
                lunge_end: 1.50,
                parryable: false,
                unblockable: true,
                hyper_armor: true,
                hitbox_shape: HitboxShape::WideArc,
                hitbox_radius: 1.35,
                hitbox_half_length: 2.35,
                hitbox_forward_offset: 2.65,
                hitbox_height: 1.30,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::InfernoExecutionSlam,
            AttackDef {
                total_duration: 2.62,
                active_start: 1.38,
                active_end: 1.64,
                combo_window_start: 2.52,
                dodge_cancel_start: 2.54,
                stamina_cost: 0.0,
                damage: 390.0,
                poise_damage: 88.0,
                lunge_speed: 8.8,
                lunge_start: 1.16,
                lunge_end: 1.58,
                parryable: false,
                unblockable: true,
                hyper_armor: true,
                hitbox_shape: HitboxShape::VerticalCleave,
                hitbox_radius: 1.05,
                hitbox_half_length: 1.95,
                hitbox_forward_offset: 2.90,
                hitbox_height: 1.25,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::CataclysmicFlameFissure,
            AttackDef {
                total_duration: 2.52,
                active_start: 1.25,
                active_end: 1.57,
                combo_window_start: 2.42,
                dodge_cancel_start: 2.44,
                stamina_cost: 0.0,
                damage: 370.0,
                poise_damage: 82.0,
                lunge_speed: 6.2,
                lunge_start: 0.96,
                lunge_end: 1.38,
                parryable: false,
                unblockable: true,
                hyper_armor: true,
                hitbox_shape: HitboxShape::VerticalCleave,
                hitbox_radius: 1.15,
                hitbox_half_length: 3.40,
                hitbox_forward_offset: 3.80,
                hitbox_height: 1.15,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::TectonicInfernoSlam,
            AttackDef {
                total_duration: 2.78,
                active_start: 1.35,
                active_end: 1.72,
                combo_window_start: 2.68,
                dodge_cancel_start: 2.70,
                stamina_cost: 0.0,
                damage: 395.0,
                poise_damage: 90.0,
                lunge_speed: 11.4,
                lunge_start: 0.36,
                lunge_end: 1.32,
                parryable: false,
                unblockable: true,
                hyper_armor: true,
                hitbox_shape: HitboxShape::PerimeterSpin,
                hitbox_radius: 1.60,
                hitbox_half_length: 0.50,
                hitbox_forward_offset: 0.50,
                hitbox_height: 0.85,
                next_combo: None,
                shockwave_ring: true,
            },
        );
        moves.insert(
            AttackId::DemonicEmberRampage,
            AttackDef {
                total_duration: 2.02,
                active_start: 0.92,
                active_end: 1.14,
                combo_window_start: 1.24,
                dodge_cancel_start: 1.92,
                stamina_cost: 0.0,
                damage: 325.0,
                poise_damage: 58.0,
                lunge_speed: 10.8,
                lunge_start: 0.72,
                lunge_end: 1.12,
                parryable: true,
                unblockable: false,
                hyper_armor: true,
                hitbox_shape: HitboxShape::WideArc,
                hitbox_radius: 1.32,
                hitbox_half_length: 2.30,
                hitbox_forward_offset: 2.60,
                hitbox_height: 1.30,
                next_combo: Some(AttackId::CataclysmicFlameFissure),
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::VolcanicUproot,
            AttackDef {
                total_duration: 2.48,
                active_start: 1.15,
                active_end: 1.50,
                combo_window_start: 2.38,
                dodge_cancel_start: 2.40,
                stamina_cost: 0.0,
                damage: 355.0,
                poise_damage: 78.0,
                lunge_speed: 4.8,
                lunge_start: 0.85,
                lunge_end: 1.25,
                parryable: false,
                unblockable: true,
                hyper_armor: true,
                hitbox_shape: HitboxShape::PerimeterSpin,
                hitbox_radius: 1.40,
                hitbox_half_length: 0.50,
                hitbox_forward_offset: 0.65,
                hitbox_height: 1.05,
                next_combo: None,
                shockwave_ring: true,
            },
        );

        moves.insert(
            AttackId::HollowSlash,
            AttackDef {
                total_duration: 1.45,
                active_start: 0.62,
                active_end: 0.78,
                combo_window_start: 1.45,
                dodge_cancel_start: 1.45,
                stamina_cost: 0.0,
                damage: 110.0,
                poise_damage: 24.0,
                lunge_speed: 2.8,
                lunge_start: 0.46,
                lunge_end: 0.74,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::ForwardCapsule,
                hitbox_radius: 0.58,
                hitbox_half_length: 0.55,
                hitbox_forward_offset: 1.2,
                hitbox_height: 1.1,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        moves.insert(
            AttackId::HollowOverhead,
            AttackDef {
                total_duration: 1.85,
                active_start: 0.86,
                active_end: 1.02,
                combo_window_start: 1.85,
                dodge_cancel_start: 1.85,
                stamina_cost: 0.0,
                damage: 190.0,
                poise_damage: 46.0,
                lunge_speed: 3.4,
                lunge_start: 0.66,
                lunge_end: 0.94,
                parryable: true,
                unblockable: false,
                hyper_armor: false,
                hitbox_shape: HitboxShape::VerticalCleave,
                hitbox_radius: 0.42,
                hitbox_half_length: 0.8,
                hitbox_forward_offset: 1.3,
                hitbox_height: 1.2,
                next_combo: None,
                shockwave_ring: false,
            },
        );
        Self { moves }
    }
}

impl MoveTable {
    /// Loads [`MoveTable`] from a RON file, falling back to compiled defaults if absent or invalid.
    pub fn load_or_default(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        match fs::read_to_string(path) {
            Ok(raw) => match ron::from_str::<Self>(&raw) {
                Ok(overrides) => {
                    info!(
                        target: "ashbound::assets",
                        path = %path.display(),
                        count = overrides.moves.len(),
                        "Loaded MoveTable from RON"
                    );
                    Self::default().with_overrides(overrides)
                }
                Err(err) => {
                    warn!(
                        target: "ashbound::assets",
                        path = %path.display(),
                        error = %err,
                        "Failed parsing MoveTable RON; using compiled defaults"
                    );
                    Self::default()
                }
            },
            Err(_) => {
                info!(
                    target: "ashbound::assets",
                    path = %path.display(),
                    "MoveTable RON not found; using compiled defaults"
                );
                Self::default()
            }
        }
    }

    /// Layers `overrides` on top of `self`, so a RON file that predates (or omits) a move keeps
    /// the compiled definition instead of panicking the first time that move is used.
    pub fn with_overrides(mut self, overrides: Self) -> Self {
        for id in self.moves.keys() {
            if !overrides.moves.contains_key(id) {
                warn!(
                    target: "ashbound::assets",
                    move_id = id.as_str(),
                    "MoveTable RON has no entry for move; using compiled default"
                );
            }
        }
        self.moves.extend(overrides.moves);
        self
    }

    /// Returns the frame-data definition for `id`; panics only if a variant is missing from the table.
    pub fn get(&self, id: AttackId) -> &AttackDef {
        self.moves
            .get(&id)
            .expect("MoveTable must contain every AttackId variant")
    }
}

/// Optional damage multiplier applied by Phase 2 boss empowerment (`1.15`).
#[derive(Component, Debug, Clone, Copy)]
pub struct DamageMultiplier(pub f32);

impl Default for DamageMultiplier {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Hierarchical Action State Machine (HSM) governing player and boss combat commitment.
#[derive(Component, Debug, Clone, PartialEq, Default)]
pub enum ActionState {
    #[default]
    Locomotion,
    Attack {
        move_id: AttackId,
        elapsed: f32,
        lunge_dir: Vec3,
        hitbox_opened: bool,
        hitbox_closed: bool,
        combo_chained: bool,
    },
    DodgeRoll {
        elapsed: f32,
        dir: Vec3,
    },
    Parry {
        elapsed: f32,
    },
    Riposte {
        elapsed: f32,
        target: Entity,
        impact_applied: bool,
        pullout_emitted: bool,
        align_target: Vec3,
    },
    Riposted {
        elapsed: f32,
        duration: f32,
        impact_received: bool,
    },
    Heal {
        elapsed: f32,
        applied: bool,
    },
    HitStun {
        remaining: f32,
        total: f32,
        knockback_dir: Vec3,
        knockback_speed: f32,
    },
    Staggered {
        remaining: f32,
        total: f32,
        riposte_vulnerable: bool,
    },
    PhaseTransition {
        elapsed: f32,
        duration: f32,
    },
    Phase3Cutscene {
        elapsed: f32,
        duration: f32,
    },
    Dead {
        elapsed: f32,
    },
}

/// Beat 1 end (`5.2s`): Kneel & slow spoken line (*"You made me do this. I need your foams."*).
pub const PHASE3_CUTSCENE_BEAT1_END_S: f32 = 5.2;

/// Sword-plant beat start (`5.2s`): blade driven point-down into the cobblestones.
pub const PHASE3_CUTSCENE_SWORD_PLANT_S: f32 = 5.2;

/// Left pauldron rip start (`7.4s`).
pub const PHASE3_CUTSCENE_RIP_LEFT_S: f32 = 7.4;

/// Right pauldron rip start (`8.8s`).
pub const PHASE3_CUTSCENE_RIP_RIGHT_S: f32 = 8.8;

/// Cuirass tear-off start (`10.2s`).
pub const PHASE3_CUTSCENE_RIP_CUIRASS_S: f32 = 10.2;

/// Colossus ascension start (`12.0s`).
pub const PHASE3_CUTSCENE_ASCENSION_S: f32 = 12.0;

/// Sword pull & ignite start (`14.0s`).
pub const PHASE3_CUTSCENE_SWORD_PULL_S: f32 = 14.0;

/// Camera return start (`16.8s`).
pub const PHASE3_CUTSCENE_CAMERA_RETURN_S: f32 = 16.8;

/// Total duration (seconds) of Vaelor's extended Phase 3 Transformation Cutscene.
pub const PHASE3_CUTSCENE_DURATION_S: f32 = 18.2;

/// Fraction into `SwordPlant` at which the blade tip hits stone and the prop handoff occurs.
pub const SWORD_PLANT_IMPACT_FRAC: f32 = 0.45;

/// Fraction into `SwordPullAndIgnite` at which the blade tears free and ignites.
pub const SWORD_PULL_EXTRACT_FRAC: f32 = 0.38;

/// Elapsed time (s) of the sword-plant impact frame.
pub const PHASE3_SWORD_PLANT_IMPACT_S: f32 = PHASE3_CUTSCENE_SWORD_PLANT_S
    + SWORD_PLANT_IMPACT_FRAC * (PHASE3_CUTSCENE_RIP_LEFT_S - PHASE3_CUTSCENE_SWORD_PLANT_S);

/// Elapsed time (s) of the sword extraction / ignition frame.
pub const PHASE3_SWORD_EXTRACT_S: f32 = PHASE3_CUTSCENE_SWORD_PULL_S
    + SWORD_PULL_EXTRACT_FRAC * (PHASE3_CUTSCENE_CAMERA_RETURN_S - PHASE3_CUTSCENE_SWORD_PULL_S);

/// Distinct choreographed beats within Vaelor's 35% HP Phase 3 Transformation Cutscene.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BossCutsceneBeat {
    /// `0.0s–5.2s`: Kneel heavily, bow head, deliver the spoken line.
    KneelDialogue,
    /// `5.2s–7.4s`: Drive the greatsword point-down into the cobblestones and release it.
    SwordPlant,
    /// `7.4s–8.8s`: Wrench off left iron pauldron.
    RipLeftPauldron,
    /// `8.8s–10.2s`: Wrench off right iron pauldron.
    RipRightPauldron,
    /// `10.2s–12.0s`: Two-handed cuirass tear-off.
    RipCuirass,
    /// `12.0s–14.0s`: Surge upright into the bare-chested Phase 3 form and roar.
    MuscularAscension,
    /// `14.0s–16.8s`: Rip the buried sword free; blade erupts in flames.
    SwordPullAndIgnite,
    /// `16.8s–18.2s`: Camera glides back behind the player.
    CameraReturn,
    /// Cutscene complete (`18.2s`): Resume Phase 3 combat immediately.
    Finished,
}

impl BossCutsceneBeat {
    /// Returns a concise telemetry label for this cutscene beat.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::KneelDialogue => "KneelDialogue",
            Self::SwordPlant => "SwordPlant",
            Self::RipLeftPauldron => "RipLeftPauldron",
            Self::RipRightPauldron => "RipRightPauldron",
            Self::RipCuirass => "RipCuirass",
            Self::MuscularAscension => "MuscularAscension",
            Self::SwordPullAndIgnite => "SwordPullAndIgnite",
            Self::CameraReturn => "CameraReturn",
            Self::Finished => "Finished",
        }
    }

    /// Evaluates the active beat for a given cutscene `elapsed` time in seconds.
    pub fn from_elapsed(elapsed: f32) -> Self {
        if elapsed < PHASE3_CUTSCENE_SWORD_PLANT_S {
            Self::KneelDialogue
        } else if elapsed < PHASE3_CUTSCENE_RIP_LEFT_S {
            Self::SwordPlant
        } else if elapsed < PHASE3_CUTSCENE_RIP_RIGHT_S {
            Self::RipLeftPauldron
        } else if elapsed < PHASE3_CUTSCENE_RIP_CUIRASS_S {
            Self::RipRightPauldron
        } else if elapsed < PHASE3_CUTSCENE_ASCENSION_S {
            Self::RipCuirass
        } else if elapsed < PHASE3_CUTSCENE_SWORD_PULL_S {
            Self::MuscularAscension
        } else if elapsed < PHASE3_CUTSCENE_CAMERA_RETURN_S {
            Self::SwordPullAndIgnite
        } else if elapsed < PHASE3_CUTSCENE_DURATION_S {
            Self::CameraReturn
        } else {
            Self::Finished
        }
    }
}

/// Deterministic `FixedUpdate` state resource tracking Vaelor's Phase 3 Transformation Cutscene
/// and persistent Phase 3 visual state (armor detachment, muscular form swap, scale swell).
#[derive(Resource, Debug, Clone)]
pub struct BossCutsceneState {
    pub active: bool,
    pub boss: Option<Entity>,
    pub elapsed: f32,
    pub duration: f32,
    pub current_beat: Option<BossCutsceneBeat>,
    pub left_pauldron_ripped: bool,
    pub right_pauldron_ripped: bool,
    pub cuirass_ripped: bool,
    pub phase3_form_active: bool,
    pub boss_scale_factor: f32,
    /// True from the `SwordPlant` impact until the `SwordPullAndIgnite` extraction.
    pub sword_planted: bool,
    /// True from the `SwordPullAndIgnite` extraction for the rest of Phase 3.
    pub sword_ignited: bool,
}

impl Default for BossCutsceneState {
    fn default() -> Self {
        Self {
            active: false,
            boss: None,
            elapsed: 0.0,
            duration: PHASE3_CUTSCENE_DURATION_S,
            current_beat: None,
            left_pauldron_ripped: false,
            right_pauldron_ripped: false,
            cuirass_ripped: false,
            phase3_form_active: false,
            boss_scale_factor: 1.0,
            sword_planted: false,
            sword_ignited: false,
        }
    }
}

impl BossCutsceneState {
    /// Resets cutscene & Phase 3 form visual flags back to Phase 1 defaults on instant rematch.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Emitted when Vaelor's Phase 3 Transformation Cutscene starts or completes.
#[derive(Message, Debug, Clone)]
pub struct BossCutsceneMessage {
    pub boss: Entity,
    pub started: bool,
    pub position: Vec3,
}

/// Emitted once on each choreographed beat transition during Vaelor's Phase 3 Transformation Cutscene.
#[derive(Message, Debug, Clone)]
pub struct BossCutsceneBeatMessage {
    pub boss: Entity,
    pub beat: BossCutsceneBeat,
    pub position: Vec3,
    pub forward: Vec3,
}

/// Key sword moments inside the Phase 3 cutscene that need frame-exact VFX / audio / camera sync.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CutsceneSwordEvent {
    /// Blade tip plunges into the flagstones (`SwordPlant` impact frame).
    PlantImpact,
    /// Blade tears free of the stone and erupts in flames (`SwordPullAndIgnite` extraction frame).
    Extraction,
}

/// Emitted once on each [`CutsceneSwordEvent`] during the Phase 3 cutscene.
#[derive(Message, Debug, Clone)]
pub struct BossCutsceneSwordMessage {
    pub boss: Entity,
    pub event: CutsceneSwordEvent,
    pub position: Vec3,
    pub forward: Vec3,
}

impl ActionState {
    /// Formats a concise state label for debug overlays and JSONL transition telemetry.
    pub fn label(&self) -> String {
        match self {
            Self::Locomotion => "Locomotion".to_string(),
            Self::Attack { move_id, .. } => format!("Attack({})", move_id.as_str()),
            Self::DodgeRoll { .. } => "DodgeRoll".to_string(),
            Self::Parry { .. } => "Parry".to_string(),
            Self::Riposte { .. } => "Riposte".to_string(),
            Self::Riposted { .. } => "Riposted".to_string(),
            Self::Heal { .. } => "Heal".to_string(),
            Self::HitStun { remaining, .. } => format!("HitStun({remaining:.2}s)"),
            Self::Staggered {
                remaining,
                riposte_vulnerable,
                ..
            } => format!("Staggered(riposte={riposte_vulnerable},{remaining:.1}s)"),
            Self::PhaseTransition { .. } => "PhaseTransition".to_string(),
            Self::Phase3Cutscene { .. } => "Phase3Cutscene".to_string(),
            Self::Dead { .. } => "Dead".to_string(),
        }
    }

    /// Returns `true` when the combatant is in [`ActionState::Dead`].
    pub fn is_dead(&self) -> bool {
        matches!(self, Self::Dead { .. })
    }

    /// Returns `true` during dodge-roll i-frames (`0.04..=0.36s`) or throughout a [`ActionState::Riposte`].
    pub fn is_in_iframes(&self, cfg: &CombatConfig) -> bool {
        match self {
            Self::DodgeRoll { elapsed, .. } => {
                *elapsed >= cfg.dodge_iframe_start_s && *elapsed <= cfg.dodge_iframe_end_s
            }
            Self::Riposte { .. } => true,
            _ => false,
        }
    }

    /// Returns remaining invulnerability time in milliseconds for evade telemetry.
    pub fn remaining_iframe_ms(&self, cfg: &CombatConfig) -> f32 {
        match self {
            Self::DodgeRoll { elapsed, .. } => {
                (cfg.dodge_iframe_end_s - *elapsed).max(0.0) * 1000.0
            }
            Self::Riposte { elapsed, .. } => (cfg.riposte_total_s - *elapsed).max(0.0) * 1000.0,
            _ => 0.0,
        }
    }

    /// Returns `true` during the active timed parry deflect window (`0.07..=0.28s`).
    pub fn is_in_parry_window(&self, cfg: &CombatConfig) -> bool {
        matches!(
            self,
            Self::Parry { elapsed }
                if *elapsed >= cfg.parry_active_start_s && *elapsed <= cfg.parry_active_end_s
        )
    }

    /// Returns `true` when poise-break staggers are suppressed (hyper-armor attacks, riposte, or roar).
    pub fn has_hyper_armor(&self, moves: &MoveTable) -> bool {
        match self {
            Self::Attack { move_id, .. } => moves.get(*move_id).hyper_armor,
            Self::PhaseTransition { .. }
            | Self::Phase3Cutscene { .. }
            | Self::Riposte { .. }
            | Self::Riposted { .. } => true,
            _ => false,
        }
    }
}

/// Global combat Hitstop timer freezing gameplay systems briefly on solid impacts / parries.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct HitstopState {
    pub remaining_s: f32,
}

impl HitstopState {
    /// Extends the active hitstop timer to at least `duration_s` seconds.
    pub fn trigger(&mut self, duration_s: f32) {
        self.remaining_s = self.remaining_s.max(duration_s);
    }

    /// Returns `true` while hitstop freeze is active.
    pub fn is_active(&self) -> bool {
        self.remaining_s > 0.0
    }
}

/// Directional hit-flinch overlay component updated on every landed hit (including hits
/// absorbed by hyper-armor) so both Player and Vaelor always visibly recoil on impact.
#[derive(Component, Debug, Default, Clone)]
pub struct HitReaction {
    pub elapsed: f32,
    pub duration: f32,
    pub local_hit_dir: Vec3,
    pub intensity: f32,
}

impl HitReaction {
    /// Records a new directional hit flinch by projecting `world_attack_dir` into the defender's
    /// local frame (`+Z` = pushed backward by a frontal hit, `±X` = pushed sideways).
    pub fn trigger(
        &mut self,
        world_attack_dir: Vec3,
        defender_rotation: Quat,
        duration: f32,
        intensity: f32,
    ) {
        let flat_world = Vec3::new(world_attack_dir.x, 0.0, world_attack_dir.z).normalize_or_zero();
        let local = if flat_world.length_squared() > 1e-4 {
            let v = defender_rotation.inverse() * flat_world;
            Vec3::new(v.x, 0.0, v.z).normalize_or_zero()
        } else {
            Vec3::Z
        };
        self.elapsed = 0.0;
        self.duration = duration.max(0.05);
        self.local_hit_dir = local;
        self.intensity = intensity.clamp(0.1, 1.5);
    }

    /// Advances the hit-reaction timer by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        if self.duration > 0.0 && self.elapsed < self.duration {
            self.elapsed = (self.elapsed + dt).min(self.duration);
        }
    }

    /// Returns a fast-attack, smooth-decay recoil weight in `[0.0, intensity]` for procedural posing.
    pub fn active_weight(&self) -> f32 {
        if self.duration <= 0.0 || self.elapsed >= self.duration {
            return 0.0;
        }
        let p = (self.elapsed / self.duration).clamp(0.0, 1.0);
        let curve = if p < 0.18 {
            let u = p / 0.18;
            0.35 + 0.65 * (1.0 - (1.0 - u) * (1.0 - u))
        } else {
            let u = (p - 0.18) / 0.82;
            (1.0 - u) * (1.0 - u)
        };
        curve * self.intensity
    }

    /// Clears any active hit-flinch state on rematch reset.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Tracks recent dodge/parry attempt timestamps so raw hits within 150ms emit exact
/// [`NearMissDiagnostic`](crate::telemetry::CombatLogEvent::NearMissDiagnostic) entries.
#[derive(Component, Debug, Default, Clone)]
pub struct NearMissTracker {
    pub last_dodge_press_s: Option<f64>,
    pub last_parry_press_s: Option<f64>,
    pub last_roll_iframe_end_s: Option<f64>,
    pub last_parry_window_end_s: Option<f64>,
}

/// Checks whether an attacker at `attacker_pos` facing `attacker_forward` is within valid
/// front-cone riposte position relative to a staggered defender at `defender_pos` facing `defender_forward`.
pub fn can_riposte_target(
    attacker_pos: Vec3,
    defender_pos: Vec3,
    defender_forward: Vec3,
    cfg: &CombatConfig,
) -> bool {
    let offset = Vec3::new(
        attacker_pos.x - defender_pos.x,
        0.0,
        attacker_pos.z - defender_pos.z,
    );
    let dist = offset.length();
    if dist > cfg.riposte_max_range_m || dist < 1e-4 {
        return false;
    }
    let dir_to_attacker = offset / dist;
    let def_fwd = Vec3::new(defender_forward.x, 0.0, defender_forward.z).normalize_or_zero();
    if def_fwd.length_squared() < 1e-4 {
        return true;
    }
    let cos_angle = def_fwd.dot(dir_to_attacker).clamp(-1.0, 1.0);
    let angle_deg = cos_angle.acos().to_degrees();
    angle_deg <= cfg.riposte_max_angle_deg
}
