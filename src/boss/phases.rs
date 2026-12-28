//! Vaelor's HP-threshold phase changes: the Phase 2 roar and the Phase 3 cutscene entry.

use bevy::prelude::*;
use tracing::info;

use crate::boss::brain::{BossActorItem, BossDuelistItem, BossWriters};
use crate::boss::{BOSS_SPAWN_POS, BOSS_SPAWN_YAW, BossPhaseTransitionMessage};
use crate::combat::CameraBasis;
use crate::combat::state::{
    ActionState, BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneMessage, BossCutsceneState,
    CombatConfig, PHASE3_CUTSCENE_DURATION_S,
};
use crate::player::PLAYER_SPAWN_POS;
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};

/// Returns `true` once Vaelor is hurt enough for Phase 3. Checked BEFORE Phase 2 so a huge hit
/// dropping straight from Phase 1 transitions cleanly; waits for any active `Riposted` animation
/// to complete first so a critical stab never clips awkwardly.
pub(super) fn phase3_due(boss: &BossActorItem, cfg: &CombatConfig) -> bool {
    boss.brain.phase < 3
        && !boss.state.is_dead()
        && boss.hp.current <= boss.hp.max * cfg.boss_phase3_hp_ratio
        && !matches!(*boss.state, ActionState::Riposted { .. })
}

/// Returns `true` once Vaelor is hurt enough for Phase 2 and not mid-stagger.
pub(super) fn phase2_due(boss: &BossActorItem, cfg: &CombatConfig) -> bool {
    boss.brain.phase == 1
        && !boss.state.is_dead()
        && boss.hp.current <= boss.hp.max * cfg.boss_phase2_hp_ratio
        && !matches!(
            *boss.state,
            ActionState::Staggered { .. } | ActionState::Riposted { .. }
        )
}

/// Resets both duelists to their marks and starts the Phase 3 transformation cutscene.
pub(super) fn enter_phase3(
    boss: &mut BossActorItem,
    player: &mut BossDuelistItem,
    cutscene: &mut BossCutsceneState,
    basis: &mut CameraBasis,
    recorder: &mut CombatFlightRecorder,
    writers: &mut BossWriters,
    tick: &FixedTickCounter,
) {
    let from_phase = boss.brain.phase;
    let prev = boss.state.label();
    boss.brain.phase = 3;
    boss.dmg_mult.0 = 1.25;
    boss.brain.pending_phase2_jump = false;
    boss.brain.combo_depth = 0;
    boss.brain.flame_ignited = false;
    boss.poise.reset();
    boss.swing.reset();
    *boss.state = ActionState::Phase3Cutscene {
        elapsed: 0.0,
        duration: PHASE3_CUTSCENE_DURATION_S,
    };
    boss.body.desired_velocity = Vec3::ZERO;
    boss.body.velocity = Vec3::ZERO;
    boss.body.facing_yaw = BOSS_SPAWN_YAW;
    boss.tf.translation = BOSS_SPAWN_POS;
    boss.tf.rotation = Quat::from_rotation_y(BOSS_SPAWN_YAW);
    boss.hit_react.reset();

    // Teleport Player across the sanctuary to PLAYER_SPAWN_POS facing Vaelor so the
    // cutscene camera frames Vaelor cleanly with the Player completely out of shot (Beats 1-3).
    player.tf.translation = PLAYER_SPAWN_POS;
    player.tf.rotation = Quat::IDENTITY;
    player.loco.facing_yaw = 0.0;
    player.loco.velocity = Vec3::ZERO;
    player.loco.override_velocity = Some(Vec3::ZERO);
    player.loco.can_move_freely = false;
    player.loco.speed_multiplier = 1.0;
    player.loco.lock_facing_yaw = true;
    player.buffer.clear();
    player.swing.reset();
    player.hit_react.reset();
    if !player.state.is_dead() {
        *player.state = ActionState::Locomotion;
    }
    basis.locked_target = None;

    cutscene.active = true;
    cutscene.boss = Some(boss.entity);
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
        hp = boss.hp.current,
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
            hp: boss.hp.current,
        },
    );
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::BossCutsceneBeat {
            beat: BossCutsceneBeat::KneelDialogue.as_str().to_string(),
        },
    );
    recorder.record_transition(tick, &boss.combatant.name, prev, boss.state.label());
    writers.phase.write(BossPhaseTransitionMessage {
        boss: boss.entity,
        from_phase,
        to_phase: 3,
        position: BOSS_SPAWN_POS,
    });
    writers.cutscene.write(BossCutsceneMessage {
        boss: boss.entity,
        started: true,
        position: BOSS_SPAWN_POS,
    });
    writers.cutscene_beat.write(BossCutsceneBeatMessage {
        boss: boss.entity,
        beat: BossCutsceneBeat::KneelDialogue,
        position: BOSS_SPAWN_POS,
        forward: spawn_fwd,
    });
}

/// Starts the Phase 2 roar, queueing the signature `AshJumpSlam`.
pub(super) fn enter_phase2(
    boss: &mut BossActorItem,
    recorder: &mut CombatFlightRecorder,
    writers: &mut BossWriters,
    tick: &FixedTickCounter,
) {
    let prev = boss.state.label();
    boss.brain.phase = 2;
    boss.dmg_mult.0 = 1.15;
    boss.brain.pending_phase2_jump = true;
    boss.brain.combo_depth = 0;
    boss.brain.flame_ignited = false;
    boss.swing.reset();
    *boss.state = ActionState::PhaseTransition {
        elapsed: 0.0,
        duration: 1.4,
    };
    boss.body.desired_velocity = Vec3::ZERO;
    info!(
        target: "ashbound::boss_ai",
        tick = tick.tick,
        hp = boss.hp.current,
        "Vaelor entered PHASE 2 (Ember Awakened, +15% dmg)"
    );
    recorder.record(
        tick.tick,
        tick.time_s,
        CombatLogEvent::BossPhaseTransition {
            from_phase: 1,
            to_phase: 2,
            hp: boss.hp.current,
        },
    );
    recorder.record_transition(tick, &boss.combatant.name, prev, boss.state.label());
    writers.phase.write(BossPhaseTransitionMessage {
        boss: boss.entity,
        from_phase: 1,
        to_phase: 2,
        position: boss.tf.translation,
    });
}
