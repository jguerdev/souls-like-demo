//! Zero-friction rematch: restores both combatants in a single tick.

use bevy::prelude::*;
use tracing::info;

use crate::boss::{BOSS_SPAWN_POS, BOSS_SPAWN_YAW, BossVaelor, RematchRequestMessage};
use crate::combat::CameraBasis;
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::input_buffer::InputBuffer;
use crate::combat::state::{
    ActionState, BossCutsceneState, DamageMultiplier, HitReaction, HitstopState, NearMissTracker,
};
use crate::combat::vitals::{HealingFlask, Health, Poise, Stamina};
use crate::enemy::EnemyBody;
use crate::input::PlayerInputState;
use crate::player::{PLAYER_SPAWN_POS, Player, PlayerLocomotion};
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter};
use crate::world::ground::GroundState;

/// Emits [`RematchRequestMessage`] when the player presses rematch while either combatant is dead.
pub(super) fn check_rematch_input_system(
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

pub(super) type PlayerResetQuery<'w, 's> = Query<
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
        &'static mut GroundState,
    ),
    With<Player>,
>;

pub(super) type BossResetQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut BossVaelor,
        &'static mut EnemyBody,
        &'static mut ActionState,
        &'static mut Health,
        &'static mut Poise,
        &'static mut DamageMultiplier,
        &'static mut ActiveSwingTracker,
        &'static mut HitReaction,
        &'static mut GroundState,
    ),
    (With<BossVaelor>, Without<Player>),
>;

/// Bundled resettable combat resources for [`handle_rematch_reset_system`].
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct RematchResetResources<'w> {
    tick: Res<'w, FixedTickCounter>,
    hitstop: ResMut<'w, HitstopState>,
    cutscene: ResMut<'w, BossCutsceneState>,
    basis: ResMut<'w, CameraBasis>,
    recorder: ResMut<'w, CombatFlightRecorder>,
}

/// Resets both combatants' transforms, vitals, states, cooldowns, lock-on, and hitstop in one tick.
pub(super) fn handle_rematch_reset_system(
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
        mut ground,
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
        ground.place_at(0.0);
    }

    if let Ok((
        mut tf,
        mut boss,
        mut body,
        mut state,
        mut hp,
        mut poise,
        mut mult,
        mut swing,
        mut hit_react,
        mut ground,
    )) = boss_q.single_mut()
    {
        boss.reset();
        body.halt();
        body.facing_yaw = BOSS_SPAWN_YAW;
        tf.translation = BOSS_SPAWN_POS;
        tf.rotation = Quat::from_rotation_y(body.facing_yaw);
        *state = ActionState::Locomotion;
        hp.reset();
        poise.reset();
        mult.0 = 1.0;
        swing.reset();
        hit_react.reset();
        ground.place_at(0.0);
    }

    info!(
        target: "ashbound::combat",
        tick = tick.tick,
        "Instant rematch reset completed — Sanctuary restored"
    );
    recorder.record_transition(
        tick,
        "Arena",
        "FightEnded".to_string(),
        "RematchReset".to_string(),
    );
}
