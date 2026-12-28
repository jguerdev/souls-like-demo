use bevy::prelude::*;

use crate::combat::SwingStartedMessage;
use crate::combat::combatant::Combatant;
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::state::{ActionState, AttackId};
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter};

/// Everything needed to commit an enemy to a new swing.
pub struct EnemyAttackStart<'a> {
    pub entity: Entity,
    pub combatant: &'a Combatant,
    pub position: Vec3,
    pub move_id: AttackId,
    pub lunge_dir: Vec3,
    /// Marks the combo window as already used, so this swing cannot chain further.
    pub combo_spent: bool,
}

/// Transitions an enemy into `ActionState::Attack`, clears per-swing hit deduplication, records
/// the transition, and emits [`SwingStartedMessage`].
pub fn begin_enemy_attack(
    start: EnemyAttackStart<'_>,
    state: &mut ActionState,
    swing_tracker: &mut ActiveSwingTracker,
    recorder: &mut CombatFlightRecorder,
    swing_writer: &mut MessageWriter<SwingStartedMessage>,
    tick: &FixedTickCounter,
) {
    let from = state.label();
    *state = ActionState::Attack {
        move_id: start.move_id,
        elapsed: 0.0,
        lunge_dir: start.lunge_dir,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: start.combo_spent,
    };
    swing_tracker.reset();
    recorder.record_transition(tick, &start.combatant.name, from, state.label());
    swing_writer.write(SwingStartedMessage {
        entity: start.entity,
        kind: start.combatant.kind,
        move_id: start.move_id,
        position: start.position,
    });
}
