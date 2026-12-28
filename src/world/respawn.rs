//! Checkpoints, death, and rematches.
//!
//! Dying returns the player to the last checkpoint and restores every undefeated enemy. A rematch
//! is the explicit alternative: it revives Vaelor and restarts the duel inside the sanctuary.

use bevy::prelude::*;
use tracing::{info, warn};

use crate::boss::RematchRequestMessage;
use crate::combat::CameraBasis;
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::input_buffer::InputBuffer;
use crate::combat::state::{ActionState, HitReaction, HitstopState, NearMissTracker};
use crate::combat::vitals::{HealingFlask, Health, Poise, Stamina};
use crate::input::PlayerInputState;
use crate::player::{PLAYER_SPAWN_POS, Player, PlayerLocomotion};
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter, RunConfig};
use crate::world::encounter::{BossEncounter, in_boss_arena};
use crate::world::ground::GroundState;
use crate::world::level::{CheckpointDef, LevelDef};

/// `--start` value that begins inside the sanctuary with the fight already on.
pub const SANCTUARY_START: &str = "sanctuary";

/// Horizontal reach (meters) within which a checkpoint is touched.
pub const CHECKPOINT_RADIUS: f32 = 2.2;

/// Vertical tolerance (meters) for touching a checkpoint.
const CHECKPOINT_HEIGHT: f32 = 1.5;

/// Where the player returns after dying.
#[derive(Resource, Debug, Clone, PartialEq)]
pub struct RespawnPoint {
    /// Checkpoint id, or `None` when the session began inside the sanctuary.
    pub checkpoint: Option<String>,
    pub feet: Vec3,
    pub yaw: f32,
}

impl RespawnPoint {
    /// The duel's own starting spot, also used by rematches.
    pub fn sanctuary() -> Self {
        let center_y = PlayerLocomotion::default().center_y;
        Self {
            checkpoint: None,
            feet: PLAYER_SPAWN_POS - Vec3::Y * center_y,
            yaw: 0.0,
        }
    }

    fn at_checkpoint(checkpoint: &CheckpointDef) -> Self {
        Self {
            checkpoint: Some(checkpoint.id.clone()),
            feet: Vec3::from(checkpoint.spawn),
            yaw: checkpoint.yaw_deg.to_radians(),
        }
    }

    /// Picks the session's starting point. Scripted runs (headless, smoke, screenshots, inspection)
    /// default to the sanctuary so they always exercise the duel.
    pub fn for_session(config: Option<&RunConfig>, level: &LevelDef) -> Self {
        let requested = config.and_then(|c| c.start.as_deref());
        let scripted = config.is_some_and(|c| {
            c.headless
                || c.smoke_ticks.is_some()
                || c.smoke_frames.is_some()
                || c.screenshot_frame.is_some()
                || c.inspect_view.is_some()
        });
        let id = requested.unwrap_or(if scripted {
            SANCTUARY_START
        } else {
            &level.start
        });
        if id == SANCTUARY_START {
            return Self::sanctuary();
        }
        level
            .checkpoint(id)
            .map(Self::at_checkpoint)
            .unwrap_or_else(|| {
                warn!(target: "ashbound::startup", id, "Unknown start; beginning in the sanctuary");
                Self::sanctuary()
            })
    }
}

/// Emitted when the dead player asks to rise again at the last checkpoint.
#[derive(Message, Debug, Clone, Default)]
pub struct RespawnRequestMessage;

/// Emitted once the player has been moved back; enemies, effects, and the camera reset on it.
#[derive(Message, Debug, Clone, Copy, PartialEq)]
pub struct WorldResetMessage {
    pub feet: Vec3,
    pub yaw: f32,
    /// Vaelor returns to life. `false` when he stays defeated.
    pub revive_boss: bool,
}

/// Emitted when a new checkpoint becomes the respawn point.
#[derive(Message, Debug, Clone)]
pub struct CheckpointReachedMessage {
    pub id: String,
    pub name: String,
}

/// Turns the confirm button into a respawn (when dead) or a rematch (when standing in the arena
/// after winning).
pub(super) fn check_reset_input_system(
    mut input: ResMut<PlayerInputState>,
    encounter: Res<BossEncounter>,
    player_q: Query<(&Transform, &ActionState), With<Player>>,
    mut respawns: MessageWriter<RespawnRequestMessage>,
    mut rematches: MessageWriter<RematchRequestMessage>,
) {
    let Ok((tf, state)) = player_q.single() else {
        return;
    };
    if state.is_dead() {
        if input.rematch_just_pressed {
            respawns.write(RespawnRequestMessage);
        }
    } else if *encounter == BossEncounter::Defeated
        && input.challenge_just_pressed
        && in_boss_arena(tf.translation)
    {
        rematches.write(RematchRequestMessage);
    }
    input.rematch_just_pressed = false;
    input.challenge_just_pressed = false;
}

type PlayerResetQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Transform,
        &'static mut GroundState,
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

/// Resources rewound by [`reset_player_system`].
#[derive(bevy::ecs::system::SystemParam)]
pub(super) struct ResetContext<'w> {
    tick: Res<'w, FixedTickCounter>,
    respawn: Res<'w, RespawnPoint>,
    encounter: ResMut<'w, BossEncounter>,
    hitstop: ResMut<'w, HitstopState>,
    basis: ResMut<'w, CameraBasis>,
    recorder: ResMut<'w, CombatFlightRecorder>,
}

/// Restores the player in one tick and announces the reset to everyone else.
pub(super) fn reset_player_system(
    mut respawns: MessageReader<RespawnRequestMessage>,
    mut rematches: MessageReader<RematchRequestMessage>,
    mut resets: MessageWriter<WorldResetMessage>,
    mut ctx: ResetContext,
    mut player_q: PlayerResetQuery,
) {
    let respawn = respawns.read().count() > 0;
    let rematch = rematches.read().count() > 0;
    if !respawn && !rematch {
        return;
    }

    let point = if rematch {
        RespawnPoint::sanctuary()
    } else {
        ctx.respawn.clone()
    };
    let revive_boss = rematch || *ctx.encounter != BossEncounter::Defeated;
    if revive_boss {
        *ctx.encounter = BossEncounter::for_spawn(point.feet);
    }
    ctx.hitstop.remaining_s = 0.0;
    ctx.basis.locked_target = None;

    if let Ok((
        mut tf,
        mut ground,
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
        *loco = PlayerLocomotion {
            facing_yaw: point.yaw,
            ..default()
        };
        tf.translation = point.feet + Vec3::Y * loco.center_y;
        tf.rotation = Quat::from_rotation_y(point.yaw);
        ground.place_at(point.feet.y);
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

    resets.write(WorldResetMessage {
        feet: point.feet,
        yaw: point.yaw,
        revive_boss,
    });
    let label = if rematch {
        "RematchReset"
    } else {
        "CheckpointRespawn"
    };
    info!(target: "ashbound::combat", tick = ctx.tick.tick, kind = label, "World reset");
    ctx.recorder.record_transition(
        &ctx.tick,
        "Arena",
        "FightEnded".to_string(),
        label.to_string(),
    );
}

/// Saves progress, heals, and refills flasks when the player walks up to a new checkpoint.
pub(super) fn touch_checkpoint_system(
    tick: Res<FixedTickCounter>,
    level: Res<LevelDef>,
    encounter: Res<BossEncounter>,
    mut respawn: ResMut<RespawnPoint>,
    mut reached: MessageWriter<CheckpointReachedMessage>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut player_q: Query<
        (
            &Transform,
            &GroundState,
            &ActionState,
            &mut Health,
            &mut HealingFlask,
        ),
        With<Player>,
    >,
) {
    let Ok((tf, ground, state, mut health, mut flask)) = player_q.single_mut() else {
        return;
    };
    if state.is_dead() || !ground.grounded || *encounter == BossEncounter::Active {
        return;
    }
    let Some(checkpoint) = level.checkpoints.iter().find(|c| {
        let offset = Vec3::from(c.at) - tf.translation;
        Vec2::new(offset.x, offset.z).length() <= CHECKPOINT_RADIUS
            && (c.at[1] - ground.floor_y).abs() <= CHECKPOINT_HEIGHT
    }) else {
        return;
    };
    if respawn.checkpoint.as_ref() == Some(&checkpoint.id) {
        return;
    }

    let previous = respawn.checkpoint.clone();
    *respawn = RespawnPoint::at_checkpoint(checkpoint);
    health.reset();
    flask.reset();
    info!(target: "ashbound::combat", tick = tick.tick, checkpoint = %checkpoint.id, "Checkpoint reached");
    recorder.record_transition(
        &tick,
        "Checkpoint",
        previous.unwrap_or_else(|| "None".to_string()),
        checkpoint.id.clone(),
    );
    reached.write(CheckpointReachedMessage {
        id: checkpoint.id.clone(),
        name: checkpoint.name.clone(),
    });
}
