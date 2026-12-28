pub mod ai;

use std::collections::HashMap;
use std::f32::consts::PI;
use std::time::Duration;

use avian3d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::{debug, info};

use crate::arena::ARENA_RADIUS;
use crate::boss::ai::{
    boss_attack_motion, cooldown_for_boss_move, next_rand_f32, roll_boss_combo_followup,
    select_boss_move, signed_angle_deg_xz,
};
use crate::combat::combatant::{CombatTraits, Combatant, CombatantKind};
use crate::combat::hitbox::{ActiveSwingTracker, HurtboxOf};
use crate::combat::input_buffer::InputBuffer;
use crate::combat::state::{
    ActionState, AttackId, BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneMessage,
    BossCutsceneState, BossCutsceneSwordMessage, CombatConfig, CutsceneSwordEvent,
    DamageMultiplier, HitReaction, HitstopState, MoveTable, NearMissTracker,
    PHASE3_CUTSCENE_ASCENSION_S, PHASE3_CUTSCENE_DURATION_S, PHASE3_CUTSCENE_RIP_CUIRASS_S,
    PHASE3_CUTSCENE_RIP_LEFT_S, PHASE3_CUTSCENE_RIP_RIGHT_S, PHASE3_SWORD_EXTRACT_S,
    PHASE3_SWORD_PLANT_IMPACT_S,
};
pub use crate::combat::state::{
    BossCutsceneBeat as CutsceneBeat, BossCutsceneBeatMessage as CutsceneBeatMessage,
    BossCutsceneMessage as CutsceneMessage, BossCutsceneState as CutsceneState,
};
use crate::combat::vitals::{HealingFlask, Health, Poise, Stamina};
use crate::combat::{
    CameraBasis, FlameIgnitionMessage, GameLayer, LockOnTarget, SwingStartedMessage, not_in_hitstop,
};
use crate::input::PlayerInputState;
use crate::player::{PLAYER_SPAWN_POS, Player, PlayerLocomotion, lerp_angle};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter, SimSet};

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
    pub facing_yaw: f32,
    pub center_y: f32,
    pub capsule_radius: f32,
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
    pub velocity: Vec3,
    pub desired_velocity: Vec3,
}

impl Default for BossVaelor {
    fn default() -> Self {
        Self {
            phase: 1,
            facing_yaw: PI,
            center_y: 1.38,
            capsule_radius: 0.68,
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
            velocity: Vec3::ZERO,
            desired_velocity: Vec3::ZERO,
        }
    }
}

impl BossVaelor {
    /// Resets Vaelor to Phase 1 facing `+Z` while advancing the RNG seed for rematch variety.
    pub fn reset(&mut self) {
        let seed = self.rng_state.wrapping_add(0x1337_BEEF);
        *self = Self {
            rng_state: seed,
            ..default()
        };
    }
}

/// Headless-safe plugin spawning *Vaelor, the Ashbound Warden* and running his deterministic
/// 60 Hz AI, Phase 2 shift, kinematic movement, and zero-friction Rematch reset.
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
                boss_movement_system
                    .in_set(SimSet::Movement)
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
    let body_layers = CollisionLayers::new(
        GameLayer::EnemyBody,
        [GameLayer::World, GameLayer::PlayerBody],
    );

    let entity = commands
        .spawn((
            Name::new("VaelorTheAshboundWarden"),
            boss.clone(),
            Combatant::new(CombatantKind::Boss, "Vaelor"),
            CombatTraits::boss(&cfg),
            DamageMultiplier(1.0),
            LockOnTarget { lock_height: 1.75 },
            ActionState::Locomotion,
            Health::new(cfg.boss_max_hp),
            Poise::new(cfg.boss_max_poise, cfg.boss_poise_reset_s),
            ActiveSwingTracker::default(),
            HitReaction::default(),
            RigidBody::Kinematic,
            Collider::capsule(boss.capsule_radius, 1.4),
            body_layers,
            Transform::from_translation(BOSS_SPAWN_POS)
                .with_rotation(Quat::from_rotation_y(boss.facing_yaw)),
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

/// Query tuple for Vaelor's AI and action state machine in [`boss_ai_and_state_system`].
type BossAiQuery<'a> = (
    Entity,
    &'a Combatant,
    &'a mut Transform,
    &'a mut BossVaelor,
    &'a mut ActionState,
    &'a Health,
    &'a mut Poise,
    &'a mut DamageMultiplier,
    &'a mut ActiveSwingTracker,
    &'a mut HitReaction,
);

/// Query tuple for player position/state updated when the Phase 3 cutscene teleports both actors.
type BossAiPlayerQuery<'a> = (
    &'a mut Transform,
    &'a mut PlayerLocomotion,
    &'a mut ActionState,
    &'a mut InputBuffer,
    &'a mut ActiveSwingTracker,
    &'a mut HitReaction,
);

/// Bundled read-only simulation timing and combat tables for [`boss_ai_and_state_system`].
#[derive(SystemParam)]
struct BossAiSimContext<'w> {
    time: Res<'w, Time<Fixed>>,
    tick: Res<'w, FixedTickCounter>,
    cfg: Res<'w, CombatConfig>,
    moves: Res<'w, MoveTable>,
}

/// Bundled message writers for [`boss_ai_and_state_system`].
#[derive(SystemParam)]
struct BossAiWriters<'w> {
    phase: MessageWriter<'w, BossPhaseTransitionMessage>,
    swing: MessageWriter<'w, SwingStartedMessage>,
    flame: MessageWriter<'w, FlameIgnitionMessage>,
    cutscene: MessageWriter<'w, BossCutsceneMessage>,
    cutscene_beat: MessageWriter<'w, BossCutsceneBeatMessage>,
    cutscene_sword: MessageWriter<'w, BossCutsceneSwordMessage>,
}

/// Deterministic 60 Hz boss brain (`SimSet::BossAi`): ticks cooldowns, triggers the 50% HP
/// Phase 2 roar (+15% dmg -> `AshJumpSlam`), enforces rotational tracking lock before
/// `active_start`, fires flame-ignition cues, rolls 2-to-3 hit combo routes, and steers stalking.
fn boss_ai_and_state_system(
    ctx: BossAiSimContext,
    mut cutscene: ResMut<BossCutsceneState>,
    mut basis: ResMut<CameraBasis>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut writers: BossAiWriters,
    mut player_q: Query<BossAiPlayerQuery, With<Player>>,
    mut boss_q: Query<BossAiQuery, Without<Player>>,
) {
    let time = &ctx.time;
    let tick = &ctx.tick;
    let cfg = &ctx.cfg;
    let moves = &ctx.moves;
    let phase_writer = &mut writers.phase;
    let swing_writer = &mut writers.swing;
    let flame_writer = &mut writers.flame;
    let cutscene_writer = &mut writers.cutscene;
    let cutscene_beat_writer = &mut writers.cutscene_beat;
    let cutscene_sword_writer = &mut writers.cutscene_sword;
    let Ok((
        mut player_tf,
        mut player_loco,
        mut player_state,
        mut player_buffer,
        mut player_swing,
        mut player_hit_react,
    )) = player_q.single_mut()
    else {
        return;
    };
    let Ok((
        boss_entity,
        combatant,
        mut boss_tf,
        mut boss,
        mut state,
        hp,
        mut poise,
        mut dmg_mult,
        mut swing_tracker,
        mut boss_hit_react,
    )) = boss_q.single_mut()
    else {
        return;
    };

    let dt = time.delta_secs();
    let actor: &str = &combatant.name;

    for cd in boss.move_cooldowns.values_mut() {
        *cd = (*cd - dt).max(0.0);
    }
    boss.decision_cooldown = (boss.decision_cooldown - dt).max(0.0);
    boss.strafe_timer -= dt;
    if boss.strafe_timer <= 0.0 {
        boss.strafe_dir = -boss.strafe_dir;
        boss.strafe_timer = 1.6 + next_rand_f32(&mut boss.rng_state) * 1.4;
    }

    let to_player = Vec3::new(
        player_tf.translation.x - boss_tf.translation.x,
        0.0,
        player_tf.translation.z - boss_tf.translation.z,
    );
    let distance_m = to_player.length();
    let dir_to_player = if distance_m > 1e-4 {
        to_player / distance_m
    } else {
        Vec3::Z
    };
    let target_yaw = (-dir_to_player.x).atan2(-dir_to_player.z);
    let boss_fwd = Vec3::new(-boss.facing_yaw.sin(), 0.0, -boss.facing_yaw.cos());
    let angle_deg = signed_angle_deg_xz(boss_fwd, to_player);

    // Phase 3 Transformation Cutscene trigger (<= 35% HP, checked BEFORE Phase 2 so a huge hit
    // dropping straight from Phase 1 to <= 35% transitions cleanly into Phase 3; waits for any
    // active Riposted animation to complete first so a critical stab never clips awkwardly).
    if boss.phase < 3
        && !state.is_dead()
        && hp.current <= hp.max * cfg.boss_phase3_hp_ratio
        && !matches!(*state, ActionState::Riposted { .. })
    {
        let from_phase = boss.phase;
        let prev = state.label();
        boss.phase = 3;
        dmg_mult.0 = 1.25;
        boss.pending_phase2_jump = false;
        boss.combo_depth = 0;
        boss.flame_ignited = false;
        poise.reset();
        swing_tracker.reset();
        *state = ActionState::Phase3Cutscene {
            elapsed: 0.0,
            duration: PHASE3_CUTSCENE_DURATION_S,
        };
        boss.desired_velocity = Vec3::ZERO;
        boss.velocity = Vec3::ZERO;
        boss.facing_yaw = BOSS_SPAWN_YAW;
        boss_tf.translation = BOSS_SPAWN_POS;
        boss_tf.rotation = Quat::from_rotation_y(BOSS_SPAWN_YAW);
        boss_hit_react.reset();

        // Teleport Player across the sanctuary to PLAYER_SPAWN_POS facing Vaelor so the
        // cutscene camera frames Vaelor cleanly with the Player completely out of shot (Beats 1-3).
        player_tf.translation = PLAYER_SPAWN_POS;
        player_tf.rotation = Quat::IDENTITY;
        player_loco.facing_yaw = 0.0;
        player_loco.velocity = Vec3::ZERO;
        player_loco.override_velocity = Some(Vec3::ZERO);
        player_loco.can_move_freely = false;
        player_loco.speed_multiplier = 1.0;
        player_loco.lock_facing_yaw = true;
        player_buffer.clear();
        player_swing.reset();
        player_hit_react.reset();
        if !player_state.is_dead() {
            *player_state = ActionState::Locomotion;
        }
        basis.locked_target = None;

        cutscene.active = true;
        cutscene.boss = Some(boss_entity);
        cutscene.elapsed = 0.0;
        cutscene.duration = PHASE3_CUTSCENE_DURATION_S;
        cutscene.current_beat = Some(BossCutsceneBeat::KneelDialogue);
        cutscene.left_pauldron_ripped = false;
        cutscene.right_pauldron_ripped = false;
        cutscene.cuirass_ripped = false;
        cutscene.phase3_form_active = false;
        cutscene.boss_scale_factor = 1.0;
        cutscene.sword_planted = false;
        cutscene.sword_ignited = false;

        let spawn_fwd = Vec3::Z;
        info!(
            target: "ashbound::boss_ai",
            tick = tick.tick,
            from_phase,
            hp = hp.current,
            boss_pos = ?BOSS_SPAWN_POS,
            player_pos = ?PLAYER_SPAWN_POS,
            "Vaelor entered PHASE 3 TRANSFORMATION CUTSCENE (<= 35% HP, +25% dmg; arena positions reset)"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::BossPhaseTransition {
                from_phase,
                to_phase: 3,
                hp: hp.current,
            },
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::BossCutsceneBeat {
                beat: BossCutsceneBeat::KneelDialogue.as_str().to_string(),
            },
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: actor.to_string(),
                from: prev,
                to: state.label(),
            },
        );
        phase_writer.write(BossPhaseTransitionMessage {
            boss: boss_entity,
            from_phase,
            to_phase: 3,
            position: BOSS_SPAWN_POS,
        });
        cutscene_writer.write(BossCutsceneMessage {
            boss: boss_entity,
            started: true,
            position: BOSS_SPAWN_POS,
        });
        cutscene_beat_writer.write(BossCutsceneBeatMessage {
            boss: boss_entity,
            beat: BossCutsceneBeat::KneelDialogue,
            position: BOSS_SPAWN_POS,
            forward: spawn_fwd,
        });
        return;
    }

    if boss.phase == 1
        && !state.is_dead()
        && hp.current <= hp.max * cfg.boss_phase2_hp_ratio
        && !matches!(
            *state,
            ActionState::Staggered { .. } | ActionState::Riposted { .. }
        )
    {
        let prev = state.label();
        boss.phase = 2;
        dmg_mult.0 = 1.15;
        boss.pending_phase2_jump = true;
        boss.combo_depth = 0;
        boss.flame_ignited = false;
        swing_tracker.reset();
        *state = ActionState::PhaseTransition {
            elapsed: 0.0,
            duration: 1.4,
        };
        boss.desired_velocity = Vec3::ZERO;
        info!(
            target: "ashbound::boss_ai",
            tick = tick.tick,
            hp = hp.current,
            "Vaelor entered PHASE 2 (Ember Awakened, +15% dmg)"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::BossPhaseTransition {
                from_phase: 1,
                to_phase: 2,
                hp: hp.current,
            },
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: actor.to_string(),
                from: prev,
                to: state.label(),
            },
        );
        phase_writer.write(BossPhaseTransitionMessage {
            boss: boss_entity,
            from_phase: 1,
            to_phase: 2,
            position: boss_tf.translation,
        });
        return;
    }

    let prev_state = state.clone();
    let mut ended_to_loco = false;
    let mut chained_followup: Option<AttackId> = None;
    let mut trigger_phase2_jump = false;

    match *state {
        ActionState::Dead { ref mut elapsed } => {
            *elapsed += dt;
            boss.desired_velocity = Vec3::ZERO;
            return;
        }
        ActionState::HitStun {
            ref mut remaining,
            total,
            knockback_dir,
            knockback_speed,
        } => {
            *remaining -= dt;
            let frac = (*remaining / total.max(0.01)).clamp(0.0, 1.0);
            boss.desired_velocity = knockback_dir * (knockback_speed * frac.powf(2.2));
            if *remaining <= 0.0 {
                *state = ActionState::Locomotion;
                boss.decision_cooldown = boss.decision_cooldown.max(0.24);
                ended_to_loco = true;
            }
        }
        ActionState::Staggered {
            ref mut remaining, ..
        } => {
            *remaining -= dt;
            boss.desired_velocity = Vec3::ZERO;
            boss.combo_depth = 0;
            boss.flame_ignited = false;
            if *remaining <= 0.0 {
                *state = ActionState::Locomotion;
                boss.decision_cooldown = 0.55;
                ended_to_loco = true;
            }
        }
        ActionState::Riposted {
            ref mut elapsed,
            duration,
            ..
        } => {
            *elapsed += dt;
            boss.desired_velocity = Vec3::ZERO;
            if *elapsed >= duration {
                *state = ActionState::Locomotion;
                boss.decision_cooldown = 0.75;
                ended_to_loco = true;
            }
        }
        ActionState::Phase3Cutscene {
            ref mut elapsed,
            duration,
        } => {
            *elapsed += dt;
            boss.facing_yaw = BOSS_SPAWN_YAW;
            boss.desired_velocity = Vec3::ZERO;
            boss.velocity = Vec3::ZERO;
            basis.locked_target = None;
            cutscene.active = true;
            cutscene.boss = Some(boss_entity);
            cutscene.elapsed = *elapsed;
            cutscene.duration = duration;

            let next_beat = BossCutsceneBeat::from_elapsed(*elapsed);
            if *elapsed >= PHASE3_CUTSCENE_RIP_LEFT_S {
                cutscene.left_pauldron_ripped = true;
            }
            if *elapsed >= PHASE3_CUTSCENE_RIP_RIGHT_S {
                cutscene.right_pauldron_ripped = true;
            }
            if *elapsed >= PHASE3_CUTSCENE_RIP_CUIRASS_S {
                cutscene.cuirass_ripped = true;
            }
            if *elapsed >= PHASE3_CUTSCENE_ASCENSION_S {
                cutscene.phase3_form_active = true;
                let swell_u = ((*elapsed - PHASE3_CUTSCENE_ASCENSION_S) / 2.0).clamp(0.0, 1.0);
                let eased = swell_u * swell_u * (3.0 - 2.0 * swell_u);
                cutscene.boss_scale_factor = 1.0 + 0.16 * eased;
            }

            let sword_fwd =
                Vec3::new(-boss.facing_yaw.sin(), 0.0, -boss.facing_yaw.cos()).normalize_or_zero();
            if *elapsed >= PHASE3_SWORD_PLANT_IMPACT_S
                && *elapsed < PHASE3_SWORD_EXTRACT_S
                && !cutscene.sword_planted
            {
                cutscene.sword_planted = true;
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::BossCutsceneBeat {
                        beat: "SwordPlantImpact".to_string(),
                    },
                );
                cutscene_sword_writer.write(BossCutsceneSwordMessage {
                    boss: boss_entity,
                    event: CutsceneSwordEvent::PlantImpact,
                    position: boss_tf.translation,
                    forward: sword_fwd,
                });
            }
            if *elapsed >= PHASE3_SWORD_EXTRACT_S && !cutscene.sword_ignited {
                cutscene.sword_planted = false;
                cutscene.sword_ignited = true;
                boss.flame_ignited = true;
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::BossCutsceneBeat {
                        beat: "SwordExtractionIgnite".to_string(),
                    },
                );
                cutscene_sword_writer.write(BossCutsceneSwordMessage {
                    boss: boss_entity,
                    event: CutsceneSwordEvent::Extraction,
                    position: boss_tf.translation,
                    forward: sword_fwd,
                });
            }

            if cutscene.current_beat != Some(next_beat) {
                cutscene.current_beat = Some(next_beat);
                let boss_fwd_now = Vec3::new(-boss.facing_yaw.sin(), 0.0, -boss.facing_yaw.cos())
                    .normalize_or_zero();
                info!(
                    target: "ashbound::boss_ai",
                    tick = tick.tick,
                    elapsed_s = format_args!("{:.2}", *elapsed),
                    beat = next_beat.as_str(),
                    "Vaelor Phase 3 cutscene beat"
                );
                recorder.record(
                    tick.tick,
                    tick.time_s,
                    CombatLogEvent::BossCutsceneBeat {
                        beat: next_beat.as_str().to_string(),
                    },
                );
                cutscene_beat_writer.write(BossCutsceneBeatMessage {
                    boss: boss_entity,
                    beat: next_beat,
                    position: boss_tf.translation,
                    forward: boss_fwd_now,
                });
            }

            if *elapsed >= duration {
                cutscene.active = false;
                cutscene.elapsed = duration;
                cutscene.boss_scale_factor = 1.16;
                cutscene.phase3_form_active = true;
                cutscene.sword_planted = false;
                cutscene.sword_ignited = true;
                boss.flame_ignited = true;
                if cutscene.current_beat != Some(BossCutsceneBeat::Finished) {
                    cutscene.current_beat = Some(BossCutsceneBeat::Finished);
                    cutscene_beat_writer.write(BossCutsceneBeatMessage {
                        boss: boss_entity,
                        beat: BossCutsceneBeat::Finished,
                        position: boss_tf.translation,
                        forward: dir_to_player,
                    });
                }
                cutscene_writer.write(BossCutsceneMessage {
                    boss: boss_entity,
                    started: false,
                    position: boss_tf.translation,
                });
                *state = ActionState::Locomotion;
                boss.decision_cooldown = 0.25;
                ended_to_loco = true;
            }
        }
        ActionState::PhaseTransition {
            ref mut elapsed,
            duration,
        } => {
            *elapsed += dt;
            boss.facing_yaw = lerp_angle(boss.facing_yaw, target_yaw, (6.0 * dt).min(1.0));
            boss.desired_velocity = Vec3::ZERO;
            if *elapsed >= duration {
                *state = ActionState::Locomotion;
                ended_to_loco = true;
                if boss.pending_phase2_jump {
                    boss.pending_phase2_jump = false;
                    trigger_phase2_jump = true;
                }
            }
        }
        ActionState::Attack {
            move_id,
            ref mut elapsed,
            ref mut lunge_dir,
            ref mut combo_chained,
            ..
        } => {
            *elapsed += dt;
            let def = moves.get(move_id);

            if !boss.flame_ignited
                && let Some(ignite_t) = move_id.flame_ignition_time(def)
                && *elapsed >= ignite_t
            {
                boss.flame_ignited = true;
                flame_writer.write(FlameIgnitionMessage {
                    entity: boss_entity,
                    kind: combatant.kind,
                    move_id,
                    position: boss_tf.translation,
                });
                debug!(
                    target: "ashbound::boss_ai",
                    tick = tick.tick,
                    move_id = move_id.as_str(),
                    elapsed_s = format_args!("{:.3}", *elapsed),
                    "Vaelor ignited greatsword for unblockable flame special"
                );
            }

            let cutoff_lead = match move_id {
                AttackId::TectonicInfernoSlam => 0.32,
                AttackId::CataclysmicFlameFissure => 0.30,
                AttackId::VolcanicUproot => 0.28,
                AttackId::DemonicEmberRampage => 0.26,
                _ if move_id.is_flame_special() => 0.30,
                _ => BOSS_TRACKING_CUTOFF_S,
            };
            let tracking_cutoff = (def.active_start - cutoff_lead).max(0.0);
            if *elapsed < tracking_cutoff {
                let track_rate = match move_id {
                    AttackId::SidestepSlash | AttackId::FeintBackhopThrust => 7.2,
                    _ => 5.5,
                };
                boss.facing_yaw =
                    lerp_angle(boss.facing_yaw, target_yaw, (track_rate * dt).min(1.0));
                *lunge_dir = Vec3::new(-boss.facing_yaw.sin(), 0.0, -boss.facing_yaw.cos())
                    .normalize_or_zero();
            }

            let motion = boss_attack_motion(move_id, *elapsed, *lunge_dir, boss.attack_strafe_dir);
            boss.desired_velocity = motion.velocity_xz;

            if !*combo_chained
                && boss.combo_depth < 2
                && *elapsed >= def.combo_window_start
                && !player_state.is_dead()
            {
                *combo_chained = true;
                chained_followup =
                    roll_boss_combo_followup(move_id, distance_m, boss.phase, &mut boss.rng_state);
            }

            if *elapsed >= def.total_duration {
                let heavy_or_chain_end = boss.combo_depth > 0
                    || move_id.is_flame_special()
                    || move_id.is_phase3_move()
                    || matches!(
                        move_id,
                        AttackId::OverheadSlam
                            | AttackId::AshJumpSlam
                            | AttackId::EarthshakerSweep
                            | AttackId::WhirlwindTempest
                            | AttackId::ExecutionerUppercut
                    );
                *state = ActionState::Locomotion;
                swing_tracker.reset();
                boss.combo_depth = 0;
                boss.flame_ignited = boss.phase >= 3;
                boss.decision_cooldown =
                    match (boss.phase >= 3, boss.phase >= 2, heavy_or_chain_end) {
                        (true, _, true) => 0.80,
                        (true, _, false) => 0.65,
                        (false, true, true) => 0.86,
                        (false, true, false) => 0.72,
                        (false, false, true) => 1.12,
                        (false, false, false) => 0.96,
                    };
                ended_to_loco = true;
            }
        }
        ActionState::Locomotion => {}
        _ => {
            boss.desired_velocity = Vec3::ZERO;
        }
    }

    if ended_to_loco {
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: actor.to_string(),
                from: prev_state.label(),
                to: state.label(),
            },
        );
    }

    if let Some(followup_move) = chained_followup {
        let from_label = state.label();
        boss.combo_depth = boss.combo_depth.saturating_add(1);
        boss.flame_ignited = false;
        boss.facing_yaw = lerp_angle(boss.facing_yaw, target_yaw, 0.72);
        boss.attack_strafe_dir = boss.strafe_dir;
        let lunge_dir =
            Vec3::new(-boss.facing_yaw.sin(), 0.0, -boss.facing_yaw.cos()).normalize_or_zero();
        *state = ActionState::Attack {
            move_id: followup_move,
            elapsed: 0.0,
            lunge_dir,
            hitbox_opened: false,
            hitbox_closed: false,
            combo_chained: boss.combo_depth >= 2,
        };
        swing_tracker.reset();
        boss.last_move = Some(followup_move);
        boss.move_cooldowns
            .insert(followup_move, cooldown_for_boss_move(followup_move));
        swing_writer.write(SwingStartedMessage {
            entity: boss_entity,
            kind: combatant.kind,
            move_id: followup_move,
            position: boss_tf.translation,
        });
        debug!(
            target: "ashbound::boss_ai",
            tick = tick.tick,
            distance_m = format_args!("{distance_m:.2}"),
            combo_depth = boss.combo_depth,
            followup = followup_move.as_str(),
            "Vaelor chained combo follow-up"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: actor.to_string(),
                from: from_label,
                to: state.label(),
            },
        );
        return;
    }

    if trigger_phase2_jump && !player_state.is_dead() {
        start_boss_attack(
            BossAttackStart {
                boss_entity,
                combatant,
                boss_pos: boss_tf.translation,
                move_id: AttackId::AshJumpSlam,
                dir_to_player,
                distance_m,
                angle_deg,
                weights_summary: "Phase2Signature",
            },
            &mut boss,
            &mut state,
            &mut swing_tracker,
            &mut recorder,
            swing_writer,
            tick,
        );
        return;
    }

    if !matches!(*state, ActionState::Locomotion) {
        return;
    }

    if player_state.is_dead() {
        boss.desired_velocity = Vec3::ZERO;
        return;
    }

    boss.facing_yaw = lerp_angle(boss.facing_yaw, target_yaw, (4.8 * dt).min(1.0));

    let decision_opt = if boss.decision_cooldown <= 0.0 {
        let b = &mut *boss;
        select_boss_move(
            distance_m,
            angle_deg,
            b.phase,
            &b.move_cooldowns,
            b.last_move,
            &mut b.rng_state,
        )
    } else {
        None
    };

    if let Some(decision) = decision_opt {
        start_boss_attack(
            BossAttackStart {
                boss_entity,
                combatant,
                boss_pos: boss_tf.translation,
                move_id: decision.chosen,
                dir_to_player,
                distance_m,
                angle_deg,
                weights_summary: &decision.weights_summary,
            },
            &mut boss,
            &mut state,
            &mut swing_tracker,
            &mut recorder,
            swing_writer,
            tick,
        );
        return;
    }

    let strafe_right = Vec3::new(-dir_to_player.z, 0.0, dir_to_player.x) * boss.strafe_dir;
    let speed = if boss.phase >= 3 {
        boss.walk_speed * 1.24
    } else if boss.phase >= 2 {
        boss.walk_speed * 1.15
    } else {
        boss.walk_speed
    };

    if distance_m > 4.2 {
        boss.desired_velocity =
            (dir_to_player * 0.85 + strafe_right * 0.25).normalize_or_zero() * speed;
    } else if distance_m < 2.3 {
        boss.desired_velocity =
            (strafe_right * 0.85 - dir_to_player * 0.25).normalize_or_zero() * (speed * 0.55);
    } else {
        boss.desired_velocity = strafe_right * (speed * 0.55);
    }
}

/// Snapshot of immutable parameters describing a newly chosen boss attack.
struct BossAttackStart<'a> {
    boss_entity: Entity,
    combatant: &'a Combatant,
    boss_pos: Vec3,
    move_id: AttackId,
    dir_to_player: Vec3,
    distance_m: f32,
    angle_deg: f32,
    weights_summary: &'a str,
}

/// Transitions Vaelor into `ActionState::Attack(move_id)`, sets its cooldown, resets swing
/// deduplication, logs the AI decision, and emits [`SwingStartedMessage`].
fn start_boss_attack(
    start: BossAttackStart<'_>,
    boss: &mut BossVaelor,
    state: &mut ActionState,
    swing_tracker: &mut ActiveSwingTracker,
    recorder: &mut CombatFlightRecorder,
    swing_writer: &mut MessageWriter<SwingStartedMessage>,
    tick: &FixedTickCounter,
) {
    let BossAttackStart {
        boss_entity,
        combatant,
        boss_pos,
        move_id,
        dir_to_player,
        distance_m,
        angle_deg,
        weights_summary,
    } = start;
    let from_label = state.label();
    boss.combo_depth = 0;
    boss.flame_ignited = false;
    boss.attack_strafe_dir = boss.strafe_dir;
    let lunge_dir = if move_id == AttackId::BackstepSweep {
        Vec3::new(-boss.facing_yaw.sin(), 0.0, -boss.facing_yaw.cos()).normalize_or_zero()
    } else {
        dir_to_player.normalize_or_zero()
    };

    *state = ActionState::Attack {
        move_id,
        elapsed: 0.0,
        lunge_dir,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    };
    swing_tracker.reset();
    boss.last_move = Some(move_id);
    boss.move_cooldowns
        .insert(move_id, cooldown_for_boss_move(move_id));

    debug!(
        target: "ashbound::boss_ai",
        tick = tick.tick,
        phase = boss.phase,
        distance_m = format_args!("{distance_m:.2}"),
        angle_deg = format_args!("{angle_deg:.1}"),
        chosen = move_id.as_str(),
        weights = weights_summary,
        "Vaelor selected move"
    );
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::BossAiDecision {
            distance_m: (distance_m * 100.0).round() / 100.0,
            angle_deg: (angle_deg * 10.0).round() / 10.0,
            phase: boss.phase,
            chosen_move: move_id.as_str().to_string(),
            weights_summary: weights_summary.to_string(),
        },
    );
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::StateTransition {
            actor: combatant.name.to_string(),
            from: from_label,
            to: state.label(),
        },
    );
    swing_writer.write(SwingStartedMessage {
        entity: boss_entity,
        kind: combatant.kind,
        move_id,
        position: boss_pos,
    });
}

/// Moves Vaelor via Avian3D `MoveAndSlide` against world and player colliders, applies the
/// vertical sine leap arc during `AshJumpSlam` (`0.40..=1.45s`), and clamps inside the arena.
fn boss_movement_system(
    time: Res<Time<Fixed>>,
    move_and_slide: MoveAndSlide,
    mut boss_q: Query<(
        Entity,
        &mut Transform,
        &mut BossVaelor,
        &ActionState,
        &Collider,
    )>,
) {
    let Ok((entity, mut transform, mut boss, state, collider)) = boss_q.single_mut() else {
        return;
    };

    let dt = time.delta_secs();
    let filter = SpatialQueryFilter::from_mask([GameLayer::World, GameLayer::PlayerBody])
        .with_excluded_entities([entity]);

    let config = MoveAndSlideConfig {
        skin_width: 0.02,
        ..default()
    };

    let output = move_and_slide.move_and_slide(
        collider,
        Vec3::new(
            transform.translation.x,
            boss.center_y,
            transform.translation.z,
        ),
        Quat::IDENTITY,
        boss.desired_velocity,
        Duration::from_secs_f32(dt),
        &config,
        &filter,
        |_| MoveAndSlideHitResponse::Accept,
    );

    let mut next_pos = output.position;

    let leap_y = if let ActionState::Attack {
        move_id,
        elapsed,
        lunge_dir,
        ..
    } = *state
    {
        boss_attack_motion(move_id, elapsed, lunge_dir, boss.attack_strafe_dir).vertical_offset
    } else {
        0.0
    };

    next_pos.y = boss.center_y + leap_y;

    let max_r = ARENA_RADIUS - boss.capsule_radius - 0.2;
    let xz = Vec2::new(next_pos.x, next_pos.z);
    if xz.length() > max_r {
        let clamped = xz.normalize() * max_r;
        next_pos.x = clamped.x;
        next_pos.z = clamped.y;
    }

    transform.translation = next_pos;
    transform.rotation = Quat::from_rotation_y(boss.facing_yaw);
    boss.velocity = Vec3::new(
        output.projected_velocity.x,
        0.0,
        output.projected_velocity.z,
    );
}

/// Emits [`RematchRequestMessage`] when the player presses rematch while either combatant is dead.
fn check_rematch_input_system(
    mut input: ResMut<PlayerInputState>,
    player_q: Query<&ActionState, With<Player>>,
    boss_q: Query<&ActionState, With<BossVaelor>>,
    mut rematch_writer: MessageWriter<RematchRequestMessage>,
) {
    let player_dead = player_q.single().is_ok_and(|s| s.is_dead());
    let boss_dead = boss_q.single().is_ok_and(|s| s.is_dead());
    if (player_dead || boss_dead) && input.rematch_just_pressed {
        input.rematch_just_pressed = false;
        rematch_writer.write(RematchRequestMessage);
    }
}

type PlayerResetQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut PlayerLocomotion,
        &'static mut ActionState,
        &'static mut InputBuffer,
        &'static mut Health,
        &'static mut Stamina,
        &'static mut Poise,
        &'static mut HealingFlask,
        &'static mut ActiveSwingTracker,
        &'static mut NearMissTracker,
        &'static mut HitReaction,
    ),
    With<Player>,
>;

type BossResetQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut BossVaelor,
        &'static mut ActionState,
        &'static mut Health,
        &'static mut Poise,
        &'static mut DamageMultiplier,
        &'static mut ActiveSwingTracker,
        &'static mut HitReaction,
    ),
    (With<BossVaelor>, Without<Player>),
>;

/// Bundled resettable combat resources for [`handle_rematch_reset_system`].
#[derive(bevy::ecs::system::SystemParam)]
struct RematchResetResources<'w> {
    tick: Res<'w, FixedTickCounter>,
    hitstop: ResMut<'w, HitstopState>,
    cutscene: ResMut<'w, BossCutsceneState>,
    basis: ResMut<'w, CameraBasis>,
    recorder: ResMut<'w, CombatFlightRecorder>,
}

/// Resets both combatants' transforms, vitals, states, cooldowns, lock-on, and hitstop in one tick.
fn handle_rematch_reset_system(
    mut reader: MessageReader<RematchRequestMessage>,
    mut res: RematchResetResources,
    mut player_q: PlayerResetQuery,
    mut boss_q: BossResetQuery,
) {
    if reader.read().count() == 0 {
        return;
    }

    let tick = &res.tick;
    let recorder = &mut res.recorder;
    res.hitstop.remaining_s = 0.0;
    res.cutscene.reset();
    res.basis.locked_target = None;

    if let Ok((
        mut tf,
        mut loco,
        mut state,
        mut buffer,
        mut hp,
        mut stam,
        mut poise,
        mut flask,
        mut swing,
        mut near_miss,
        mut hit_react,
    )) = player_q.single_mut()
    {
        tf.translation = PLAYER_SPAWN_POS;
        tf.rotation = Quat::IDENTITY;
        *loco = PlayerLocomotion::default();
        *state = ActionState::Locomotion;
        buffer.clear();
        hp.reset();
        stam.reset();
        poise.reset();
        flask.reset();
        swing.reset();
        *near_miss = NearMissTracker::default();
        hit_react.reset();
    }

    if let Ok((
        mut tf,
        mut boss,
        mut state,
        mut hp,
        mut poise,
        mut mult,
        mut swing,
        mut hit_react,
    )) = boss_q.single_mut()
    {
        boss.reset();
        tf.translation = BOSS_SPAWN_POS;
        tf.rotation = Quat::from_rotation_y(boss.facing_yaw);
        *state = ActionState::Locomotion;
        hp.reset();
        poise.reset();
        mult.0 = 1.0;
        swing.reset();
        hit_react.reset();
    }

    info!(
        target: "ashbound::combat",
        tick = tick.tick,
        "Instant rematch reset completed — Sanctuary restored"
    );
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::StateTransition {
            actor: "Arena".to_string(),
            from: "FightEnded".to_string(),
            to: "RematchReset".to_string(),
        },
    );
}
