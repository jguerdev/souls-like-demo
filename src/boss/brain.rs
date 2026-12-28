//! Vaelor's deterministic 60 Hz decision loop.

use bevy::ecs::query::QueryData;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::debug;

use crate::boss::ai::{
    boss_attack_motion, cooldown_for_boss_move, next_rand_f32, roll_boss_combo_followup,
    select_boss_move, signed_angle_deg_xz,
};
use crate::boss::cutscene::tick_phase3_cutscene;
use crate::boss::phases::{enter_phase2, enter_phase3, phase2_due, phase3_due};
use crate::boss::{BOSS_TRACKING_CUTOFF_S, BossPhaseTransitionMessage, BossVaelor};
use crate::combat::combatant::Combatant;
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::input_buffer::InputBuffer;
use crate::combat::state::{
    ActionState, AttackDef, AttackId, BossCutsceneBeatMessage, BossCutsceneMessage,
    BossCutsceneState, BossCutsceneSwordMessage, CombatConfig, DamageMultiplier, HitReaction,
    MoveTable,
};
use crate::combat::vitals::{Health, Poise};
use crate::combat::{CameraBasis, FlameIgnitionMessage, SwingStartedMessage};
use crate::enemy::EnemyBody;
use crate::enemy::attack::{EnemyAttackStart, begin_enemy_attack};
use crate::enemy::reaction::{ReactionKind, tick_reaction};
use crate::player::{Player, PlayerLocomotion};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};
use crate::world::encounter::BossEncounter;

/// Everything Vaelor's brain reads and writes about himself.
#[derive(QueryData)]
#[query_data(mutable)]
pub(super) struct BossActor {
    pub entity: Entity,
    pub combatant: &'static Combatant,
    pub tf: &'static mut Transform,
    pub brain: &'static mut BossVaelor,
    pub body: &'static mut EnemyBody,
    pub state: &'static mut ActionState,
    pub hp: &'static Health,
    pub poise: &'static mut Poise,
    pub dmg_mult: &'static mut DamageMultiplier,
    pub swing: &'static mut ActiveSwingTracker,
    pub hit_react: &'static mut HitReaction,
}

/// Player state that Vaelor observes, and resets when the Phase 3 cutscene repositions both actors.
#[derive(QueryData)]
#[query_data(mutable)]
pub(super) struct BossDuelist {
    pub tf: &'static mut Transform,
    pub loco: &'static mut PlayerLocomotion,
    pub state: &'static mut ActionState,
    pub buffer: &'static mut InputBuffer,
    pub swing: &'static mut ActiveSwingTracker,
    pub hit_react: &'static mut HitReaction,
}

/// Bundled read-only simulation timing and combat tables for [`boss_ai_and_state_system`].
#[derive(SystemParam)]
pub(super) struct BossAiSimContext<'w> {
    time: Res<'w, Time<Fixed>>,
    tick: Res<'w, FixedTickCounter>,
    cfg: Res<'w, CombatConfig>,
    moves: Res<'w, MoveTable>,
    encounter: Res<'w, BossEncounter>,
}

/// Bundled message writers for [`boss_ai_and_state_system`].
#[derive(SystemParam)]
pub(super) struct BossWriters<'w> {
    pub phase: MessageWriter<'w, BossPhaseTransitionMessage>,
    pub swing: MessageWriter<'w, SwingStartedMessage>,
    pub flame: MessageWriter<'w, FlameIgnitionMessage>,
    pub cutscene: MessageWriter<'w, BossCutsceneMessage>,
    pub cutscene_beat: MessageWriter<'w, BossCutsceneBeatMessage>,
    pub cutscene_sword: MessageWriter<'w, BossCutsceneSwordMessage>,
}

/// Where the player is relative to Vaelor this tick.
struct TargetView {
    distance_m: f32,
    dir: Vec3,
    yaw: f32,
    angle_deg: f32,
}

impl TargetView {
    /// Measures the horizontal offset from `boss_pos` to `player_pos`.
    fn new(boss_pos: Vec3, body: &EnemyBody, player_pos: Vec3) -> Self {
        let to_player = Vec3::new(player_pos.x - boss_pos.x, 0.0, player_pos.z - boss_pos.z);
        let distance_m = to_player.length();
        let dir = if distance_m > 1e-4 {
            to_player / distance_m
        } else {
            Vec3::Z
        };
        Self {
            distance_m,
            dir,
            yaw: (-dir.x).atan2(-dir.z),
            angle_deg: signed_angle_deg_xz(body.forward(), to_player),
        }
    }
}

/// Deterministic 60 Hz boss brain (`SimSet::BossAi`): ticks cooldowns, triggers phase changes,
/// enforces rotational tracking lock before `active_start`, fires flame-ignition cues, rolls
/// 2-to-3 hit combo routes, and steers stalking.
pub(super) fn boss_ai_and_state_system(
    ctx: BossAiSimContext,
    mut cutscene: ResMut<BossCutsceneState>,
    mut basis: ResMut<CameraBasis>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut writers: BossWriters,
    mut player_q: Query<BossDuelist, With<Player>>,
    mut boss_q: Query<BossActor, Without<Player>>,
) {
    let (tick, cfg) = (&*ctx.tick, &*ctx.cfg);
    let (Ok(mut player), Ok(mut boss)) = (player_q.single_mut(), boss_q.single_mut()) else {
        return;
    };
    if *ctx.encounter == BossEncounter::Dormant {
        boss.body.desired_velocity = Vec3::ZERO;
        return;
    }
    let dt = ctx.time.delta_secs();

    tick_boss_timers(&mut boss.brain, dt);
    let target = TargetView::new(boss.tf.translation, &boss.body, player.tf.translation);

    if phase3_due(&boss, cfg) {
        enter_phase3(
            &mut boss,
            &mut player,
            &mut cutscene,
            &mut basis,
            &mut recorder,
            &mut writers,
            tick,
        );
        return;
    }
    if phase2_due(&boss, cfg) {
        enter_phase2(&mut boss, &mut recorder, &mut writers, tick);
        return;
    }

    let prev_state = boss.state.clone();
    let player_dead = player.state.is_dead();
    let mut ended_to_loco = false;
    let mut chained_followup: Option<AttackId> = None;
    let mut trigger_phase2_jump = false;

    if let Some(reaction) = tick_reaction(&mut boss.state, dt) {
        boss.body.desired_velocity = reaction.velocity;
        if reaction.kind == ReactionKind::Staggered {
            boss.brain.combo_depth = 0;
            boss.brain.flame_ignited = false;
        }
        if reaction.ended {
            ended_to_loco = true;
            boss.brain.decision_cooldown = match reaction.kind {
                ReactionKind::HitStun => boss.brain.decision_cooldown.max(0.24),
                ReactionKind::Staggered => 0.55,
                ReactionKind::Riposted => 0.75,
            };
        }
    } else {
        match *boss.state {
            ActionState::Dead { ref mut elapsed } => {
                *elapsed += dt;
                boss.body.desired_velocity = Vec3::ZERO;
                return;
            }
            ActionState::Phase3Cutscene { .. } => {
                ended_to_loco = tick_phase3_cutscene(
                    &mut boss,
                    &mut cutscene,
                    &mut basis,
                    &mut recorder,
                    &mut writers,
                    tick,
                    target.dir,
                    dt,
                );
            }
            ActionState::PhaseTransition {
                ref mut elapsed,
                duration,
            } => {
                *elapsed += dt;
                let done = *elapsed >= duration;
                boss.body.turn_toward(target.yaw, (6.0 * dt).min(1.0));
                boss.body.desired_velocity = Vec3::ZERO;
                if done {
                    *boss.state = ActionState::Locomotion;
                    ended_to_loco = true;
                    trigger_phase2_jump = std::mem::take(&mut boss.brain.pending_phase2_jump);
                }
            }
            ActionState::Attack { move_id, .. } => {
                let def = ctx.moves.get(move_id);
                (ended_to_loco, chained_followup) = tick_boss_attack(
                    &mut boss,
                    move_id,
                    def,
                    &target,
                    player_dead,
                    &mut writers,
                    tick,
                    dt,
                );
            }
            ActionState::Locomotion => {}
            _ => boss.body.desired_velocity = Vec3::ZERO,
        }
    }

    if ended_to_loco {
        recorder.record_transition(
            tick,
            &boss.combatant.name,
            prev_state.label(),
            boss.state.label(),
        );
    }

    if let Some(followup) = chained_followup {
        chain_boss_followup(
            &mut boss,
            followup,
            &target,
            &mut recorder,
            &mut writers,
            tick,
        );
        return;
    }

    if trigger_phase2_jump && !player_dead {
        start_boss_attack(
            &mut boss,
            AttackId::AshJumpSlam,
            "Phase2Signature",
            &target,
            &mut recorder,
            &mut writers,
            tick,
        );
        return;
    }

    if !matches!(*boss.state, ActionState::Locomotion) {
        return;
    }

    if player_dead {
        boss.body.desired_velocity = Vec3::ZERO;
        return;
    }

    boss.body.turn_toward(target.yaw, (4.8 * dt).min(1.0));

    let decision = if boss.brain.decision_cooldown <= 0.0 {
        let b = &mut *boss.brain;
        select_boss_move(
            target.distance_m,
            target.angle_deg,
            b.phase,
            &b.move_cooldowns,
            b.last_move,
            &mut b.rng_state,
        )
    } else {
        None
    };

    if let Some(decision) = decision {
        start_boss_attack(
            &mut boss,
            decision.chosen,
            &decision.weights_summary,
            &target,
            &mut recorder,
            &mut writers,
            tick,
        );
        return;
    }

    boss.body.desired_velocity = stalk_velocity(&boss.brain, &target);
}

/// Applies the current move's scripted leap arc before [`crate::enemy::enemy_movement_system`].
pub(super) fn boss_leap_offset_system(
    mut boss_q: Query<(&BossVaelor, &mut EnemyBody, &ActionState)>,
) {
    for (boss, mut body, state) in &mut boss_q {
        body.vertical_offset = match *state {
            ActionState::Attack {
                move_id,
                elapsed,
                lunge_dir,
                ..
            } => {
                boss_attack_motion(move_id, elapsed, lunge_dir, boss.attack_strafe_dir)
                    .vertical_offset
            }
            _ => 0.0,
        };
    }
}

/// Counts down move/decision cooldowns and periodically flips the stalking direction.
fn tick_boss_timers(brain: &mut BossVaelor, dt: f32) {
    for cd in brain.move_cooldowns.values_mut() {
        *cd = (*cd - dt).max(0.0);
    }
    brain.decision_cooldown = (brain.decision_cooldown - dt).max(0.0);
    brain.strafe_timer -= dt;
    if brain.strafe_timer <= 0.0 {
        brain.strafe_dir = -brain.strafe_dir;
        brain.strafe_timer = 1.6 + next_rand_f32(&mut brain.rng_state) * 1.4;
    }
}

/// Advances the current swing. Returns `(ended_to_locomotion, chained_followup)`.
#[allow(clippy::too_many_arguments)]
fn tick_boss_attack(
    boss: &mut BossActorItem,
    move_id: AttackId,
    def: &AttackDef,
    target: &TargetView,
    player_dead: bool,
    writers: &mut BossWriters,
    tick: &FixedTickCounter,
    dt: f32,
) -> (bool, Option<AttackId>) {
    let ActionState::Attack {
        ref mut elapsed,
        ref mut lunge_dir,
        ref mut combo_chained,
        ..
    } = *boss.state
    else {
        return (false, None);
    };
    let (brain, body) = (&mut *boss.brain, &mut *boss.body);
    *elapsed += dt;

    if !brain.flame_ignited
        && let Some(ignite_t) = move_id.flame_ignition_time(def)
        && *elapsed >= ignite_t
    {
        brain.flame_ignited = true;
        writers.flame.write(FlameIgnitionMessage {
            entity: boss.entity,
            kind: boss.combatant.kind,
            move_id,
            position: boss.tf.translation,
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
    if *elapsed < (def.active_start - cutoff_lead).max(0.0) {
        let track_rate = match move_id {
            AttackId::SidestepSlash | AttackId::FeintBackhopThrust => 7.2,
            _ => 5.5,
        };
        body.turn_toward(target.yaw, (track_rate * dt).min(1.0));
        *lunge_dir = body.forward().normalize_or_zero();
    }

    let motion = boss_attack_motion(move_id, *elapsed, *lunge_dir, brain.attack_strafe_dir);
    body.desired_velocity = motion.velocity_xz;

    let mut followup = None;
    if !*combo_chained
        && brain.combo_depth < 2
        && *elapsed >= def.combo_window_start
        && !player_dead
    {
        *combo_chained = true;
        followup = roll_boss_combo_followup(
            move_id,
            target.distance_m,
            brain.phase,
            &mut brain.rng_state,
        );
    }

    let ended = *elapsed >= def.total_duration;
    if ended {
        let heavy_or_chain_end = brain.combo_depth > 0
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
        *boss.state = ActionState::Locomotion;
        boss.swing.reset();
        brain.combo_depth = 0;
        brain.flame_ignited = brain.phase >= 3;
        brain.decision_cooldown = match (brain.phase, heavy_or_chain_end) {
            (3.., true) => 0.80,
            (3.., false) => 0.65,
            (2, true) => 0.86,
            (2, false) => 0.72,
            (_, true) => 1.12,
            (_, false) => 0.96,
        };
    }
    (ended, followup)
}

/// Orbits the player at mid range, closing in when far and easing off when crowded.
fn stalk_velocity(brain: &BossVaelor, target: &TargetView) -> Vec3 {
    let strafe_right = Vec3::new(-target.dir.z, 0.0, target.dir.x) * brain.strafe_dir;
    let speed = match brain.phase {
        3.. => brain.walk_speed * 1.24,
        2 => brain.walk_speed * 1.15,
        _ => brain.walk_speed,
    };

    if target.distance_m > 4.2 {
        (target.dir * 0.85 + strafe_right * 0.25).normalize_or_zero() * speed
    } else if target.distance_m < 2.3 {
        (strafe_right * 0.85 - target.dir * 0.25).normalize_or_zero() * (speed * 0.55)
    } else {
        strafe_right * (speed * 0.55)
    }
}

/// Continues the current combo route into `followup`.
fn chain_boss_followup(
    boss: &mut BossActorItem,
    followup: AttackId,
    target: &TargetView,
    recorder: &mut CombatFlightRecorder,
    writers: &mut BossWriters,
    tick: &FixedTickCounter,
) {
    let brain = &mut *boss.brain;
    brain.combo_depth = brain.combo_depth.saturating_add(1);
    brain.flame_ignited = false;
    brain.attack_strafe_dir = brain.strafe_dir;
    brain.remember_move(followup);
    boss.body.turn_toward(target.yaw, 0.72);
    debug!(
        target: "ashbound::boss_ai",
        tick = tick.tick,
        distance_m = format_args!("{:.2}", target.distance_m),
        combo_depth = brain.combo_depth,
        followup = followup.as_str(),
        "Vaelor chained combo follow-up"
    );
    begin_enemy_attack(
        EnemyAttackStart {
            entity: boss.entity,
            combatant: boss.combatant,
            position: boss.tf.translation,
            move_id: followup,
            lunge_dir: boss.body.forward().normalize_or_zero(),
            combo_spent: brain.combo_depth >= 2,
        },
        &mut boss.state,
        &mut boss.swing,
        recorder,
        &mut writers.swing,
        tick,
    );
}

/// Commits Vaelor to a freshly selected `move_id` and logs the AI decision.
fn start_boss_attack(
    boss: &mut BossActorItem,
    move_id: AttackId,
    weights_summary: &str,
    target: &TargetView,
    recorder: &mut CombatFlightRecorder,
    writers: &mut BossWriters,
    tick: &FixedTickCounter,
) {
    let brain = &mut *boss.brain;
    brain.combo_depth = 0;
    brain.flame_ignited = false;
    brain.attack_strafe_dir = brain.strafe_dir;
    brain.remember_move(move_id);
    let lunge_dir = if move_id == AttackId::BackstepSweep {
        boss.body.forward()
    } else {
        target.dir
    };

    debug!(
        target: "ashbound::boss_ai",
        tick = tick.tick,
        phase = brain.phase,
        distance_m = format_args!("{:.2}", target.distance_m),
        angle_deg = format_args!("{:.1}", target.angle_deg),
        chosen = move_id.as_str(),
        weights = weights_summary,
        "Vaelor selected move"
    );
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::BossAiDecision {
            distance_m: (target.distance_m * 100.0).round() / 100.0,
            angle_deg: (target.angle_deg * 10.0).round() / 10.0,
            phase: brain.phase,
            chosen_move: move_id.as_str().to_string(),
            weights_summary: weights_summary.to_string(),
        },
    );
    begin_enemy_attack(
        EnemyAttackStart {
            entity: boss.entity,
            combatant: boss.combatant,
            position: boss.tf.translation,
            move_id,
            lunge_dir: lunge_dir.normalize_or_zero(),
            combo_spent: false,
        },
        &mut boss.state,
        &mut boss.swing,
        recorder,
        &mut writers.swing,
        tick,
    );
}

impl BossVaelor {
    /// Marks `move_id` as just used and starts its cooldown.
    fn remember_move(&mut self, move_id: AttackId) {
        self.last_move = Some(move_id);
        self.move_cooldowns
            .insert(move_id, cooldown_for_boss_move(move_id));
    }
}
