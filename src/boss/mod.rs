//! *Vaelor, the Ashbound Warden*: spawn, AI memory, and system wiring.
//!
//! - [`ai`]: pure move selection, combo routes, and per-move motion curves
//! - `brain`: the 60 Hz decision loop
//! - `phases` / `cutscene`: HP-threshold phase changes and the Phase 3 transformation
//! - `reset`: instant rematch

pub mod ai;
mod brain;
mod cutscene;
mod phases;
mod reset;

use std::collections::HashMap;
use std::f32::consts::PI;

use avian3d::prelude::*;
use bevy::prelude::*;
use tracing::info;

use crate::boss::brain::{boss_ai_and_state_system, boss_leap_offset_system};
use crate::boss::reset::{check_rematch_input_system, handle_rematch_reset_system};
use crate::combat::combatant::{CombatTraits, Combatant, CombatantKind};
use crate::combat::hitbox::{ActiveSwingTracker, HurtboxOf};
use crate::combat::state::{
    ActionState, AttackId, BossCutsceneState, CombatConfig, DamageMultiplier, HitReaction,
};
pub use crate::combat::state::{
    BossCutsceneBeat as CutsceneBeat, BossCutsceneBeatMessage as CutsceneBeatMessage,
    BossCutsceneMessage as CutsceneMessage, BossCutsceneState as CutsceneState,
};
use crate::combat::vitals::{Health, Poise};
use crate::combat::{GameLayer, LockOnTarget, not_in_hitstop};
use crate::enemy::{EnemyBody, enemy_movement_system};
use crate::telemetry::SimSet;

/// Spawn position for *Vaelor, the Ashbound Warden* at the northern sanctuary altar.
pub const BOSS_SPAWN_POS: Vec3 = Vec3::new(0.0, 1.38, -7.0);

/// Initial spawn yaw for Vaelor facing `+Z` (directly south toward `PLAYER_SPAWN_POS` / arena front).
pub const BOSS_SPAWN_YAW: f32 = PI;

/// Rotational tracking locks this many seconds before `active_start` so timed side-rolls evade.
pub const BOSS_TRACKING_CUTOFF_S: f32 = 0.24;

/// Emitted when Vaelor transitions from Phase 1 to Phase 2 at <= 50% HP.
#[derive(Message, Debug, Clone)]
pub struct BossPhaseTransitionMessage {
    pub boss: Entity,
    pub from_phase: u8,
    pub to_phase: u8,
    pub position: Vec3,
}

/// Emitted whenever the player triggers an instant rematch reset (or by tests).
#[derive(Message, Debug, Clone, Default)]
pub struct RematchRequestMessage;

/// Core state & AI memory for *Vaelor, the Ashbound Warden*.
#[derive(Component, Debug, Clone)]
pub struct BossVaelor {
    pub phase: u8,
    pub walk_speed: f32,
    pub decision_cooldown: f32,
    pub move_cooldowns: HashMap<AttackId, f32>,
    pub last_move: Option<AttackId>,
    pub combo_depth: u8,
    pub flame_ignited: bool,
    pub strafe_dir: f32,
    pub attack_strafe_dir: f32,
    pub strafe_timer: f32,
    pub pending_phase2_jump: bool,
    pub rng_state: u64,
}

impl Default for BossVaelor {
    fn default() -> Self {
        Self {
            phase: 1,
            walk_speed: 3.4,
            decision_cooldown: 1.15,
            move_cooldowns: HashMap::new(),
            last_move: None,
            combo_depth: 0,
            flame_ignited: false,
            strafe_dir: 1.0,
            attack_strafe_dir: 1.0,
            strafe_timer: 2.0,
            pending_phase2_jump: false,
            rng_state: 0xA54B_00AD_C0DE_0001,
        }
    }
}

impl BossVaelor {
    /// Resets Vaelor to Phase 1 while advancing the RNG seed for rematch variety.
    pub fn reset(&mut self) {
        let seed = self.rng_state.wrapping_add(0x1337_BEEF);
        *self = Self {
            rng_state: seed,
            ..default()
        };
    }
}

/// Headless-safe plugin spawning *Vaelor, the Ashbound Warden* and running his deterministic
/// 60 Hz AI, phase changes, and zero-friction Rematch reset.
pub struct BossPlugin;

impl Plugin for BossPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<BossPhaseTransitionMessage>()
            .add_message::<RematchRequestMessage>()
            .add_systems(Startup, spawn_vaelor_entity)
            .add_systems(
                FixedUpdate,
                (check_rematch_input_system, handle_rematch_reset_system)
                    .chain()
                    .in_set(SimSet::TickAdvance)
                    .after(crate::telemetry::advance_fixed_tick),
            )
            .add_systems(
                FixedUpdate,
                boss_ai_and_state_system
                    .in_set(SimSet::BossAi)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                boss_leap_offset_system
                    .in_set(SimSet::Movement)
                    .before(enemy_movement_system)
                    .run_if(not_in_hitstop),
            );
    }
}

/// Spawns *Vaelor, the Ashbound Warden* with kinematic capsule, lock-on target, vitals,
/// and child `EnemyHurtbox` sensor.
fn spawn_vaelor_entity(
    mut commands: Commands,
    cfg: Res<CombatConfig>,
    run_cfg: Option<Res<crate::telemetry::RunConfig>>,
    mut cutscene: Option<ResMut<BossCutsceneState>>,
) {
    let mut boss = BossVaelor::default();
    let inspect_phase3 = run_cfg
        .as_deref()
        .and_then(|c| c.inspect_view.as_deref())
        .is_some_and(|v| v == "boss_phase3" || v == "boss_phase3_hand");
    if inspect_phase3 {
        boss.phase = 3;
        boss.flame_ignited = true;
        boss.decision_cooldown = 999.0;
        boss.walk_speed = 0.0;
        if let Some(ref mut cs) = cutscene {
            cs.left_pauldron_ripped = true;
            cs.right_pauldron_ripped = true;
            cs.cuirass_ripped = true;
            cs.phase3_form_active = true;
            cs.sword_ignited = true;
            cs.boss_scale_factor = 1.16;
        }
    }
    let body = EnemyBody::new(BOSS_SPAWN_POS.y, 0.68, BOSS_SPAWN_YAW);
    let body_layers = CollisionLayers::new(
        GameLayer::EnemyBody,
        [GameLayer::World, GameLayer::PlayerBody],
    );

    let entity = commands
        .spawn((
            Name::new("VaelorTheAshboundWarden"),
            boss,
            (
                Combatant::new(CombatantKind::Boss, "Vaelor"),
                CombatTraits::boss(&cfg),
            ),
            DamageMultiplier(1.0),
            LockOnTarget { lock_height: 1.75 },
            ActionState::Locomotion,
            Health::new(cfg.boss_max_hp),
            Poise::new(cfg.boss_max_poise, cfg.boss_poise_reset_s),
            ActiveSwingTracker::default(),
            HitReaction::default(),
            RigidBody::Kinematic,
            Collider::capsule(body.capsule_radius, 1.4),
            body_layers,
            body,
            Transform::from_translation(BOSS_SPAWN_POS)
                .with_rotation(Quat::from_rotation_y(BOSS_SPAWN_YAW)),
        ))
        .id();

    commands.entity(entity).with_children(|parent| {
        parent.spawn((
            Name::new("VaelorHurtbox"),
            HurtboxOf(entity),
            Collider::capsule(0.76, 1.65),
            Sensor,
            CollisionLayers::new(GameLayer::EnemyHurtbox, LayerMask::ALL),
            Transform::IDENTITY,
        ));
    });

    info!(
        target: "ashbound::startup",
        spawn = ?BOSS_SPAWN_POS,
        hp = cfg.boss_max_hp,
        poise = cfg.boss_max_poise,
        "Spawned Vaelor, the Ashbound Warden"
    );
}
