//! Puts Vaelor back at his altar whenever the world resets around him.

use bevy::prelude::*;

use crate::boss::{BOSS_SPAWN_POS, BOSS_SPAWN_YAW, BossVaelor};
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::state::{ActionState, BossCutsceneState, DamageMultiplier, HitReaction};
use crate::combat::vitals::{Health, Poise};
use crate::enemy::EnemyBody;
use crate::world::ground::GroundState;
use crate::world::respawn::WorldResetMessage;

pub(super) type BossResetQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut BossVaelor,
        &'static mut EnemyBody,
        &'static mut GroundState,
        &'static mut ActionState,
        &'static mut Health,
        &'static mut Poise,
        &'static mut DamageMultiplier,
        &'static mut ActiveSwingTracker,
        &'static mut HitReaction,
    ),
>;

/// Restores Vaelor to Phase 1 at full health, unless he has been defeated for good.
pub(super) fn reset_boss_system(
    mut resets: MessageReader<WorldResetMessage>,
    mut cutscene: ResMut<BossCutsceneState>,
    mut boss_q: BossResetQuery,
) {
    if !resets.read().any(|reset| reset.revive_boss) {
        return;
    }
    cutscene.reset();
    for (
        mut tf,
        mut boss,
        mut body,
        mut ground,
        mut state,
        mut hp,
        mut poise,
        mut mult,
        mut swing,
        mut hit_react,
    ) in &mut boss_q
    {
        boss.reset();
        body.halt();
        body.facing_yaw = BOSS_SPAWN_YAW;
        tf.translation = BOSS_SPAWN_POS;
        tf.rotation = Quat::from_rotation_y(body.facing_yaw);
        ground.place_at(BOSS_SPAWN_POS.y - body.center_y);
        *state = ActionState::Locomotion;
        hp.reset();
        poise.reset();
        mult.0 = 1.0;
        swing.reset();
        hit_react.reset();
    }
}
