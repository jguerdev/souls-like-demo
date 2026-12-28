//! The walkable world: level layout, ground-following movement, the boss encounter, and
//! checkpoints.

pub mod encounter;
pub mod ground;
pub mod level;
pub mod respawn;
pub mod visuals;

use bevy::prelude::*;

use crate::telemetry::{RunConfig, SimSet, advance_fixed_tick};
use crate::world::encounter::{
    BossEncounter, advance_encounter_system, spawn_gates, sync_gates_system,
};
use crate::world::ground::fall_death_system;
use crate::world::level::{LEVEL_PATH, LevelDef, spawn_level_colliders};
use crate::world::respawn::{
    CheckpointReachedMessage, RespawnPoint, RespawnRequestMessage, WorldResetMessage,
    check_reset_input_system, reset_player_system, touch_checkpoint_system,
};

/// Systems that rewind the world. Enemies react to [`WorldResetMessage`] right after this set.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorldResetSet;

/// Headless-safe plugin for the level, the boss encounter, and checkpoints.
pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        let level = LevelDef::load_or_embedded(LEVEL_PATH);
        let respawn = RespawnPoint::for_session(app.world().get_resource::<RunConfig>(), &level);
        app.insert_resource(BossEncounter::for_spawn(respawn.feet))
            .insert_resource(respawn)
            .insert_resource(level)
            .add_message::<RespawnRequestMessage>()
            .add_message::<WorldResetMessage>()
            .add_message::<CheckpointReachedMessage>()
            .add_systems(Startup, (spawn_level_colliders, spawn_gates))
            .add_systems(
                FixedUpdate,
                (
                    advance_encounter_system,
                    check_reset_input_system,
                    reset_player_system,
                    sync_gates_system,
                )
                    .chain()
                    .in_set(WorldResetSet)
                    .in_set(SimSet::TickAdvance)
                    .after(advance_fixed_tick),
            )
            .add_systems(
                FixedUpdate,
                fall_death_system
                    .in_set(SimSet::Movement)
                    .after(crate::player::player_move_and_slide_system)
                    .after(crate::enemy::enemy_movement_system),
            )
            .add_systems(FixedUpdate, touch_checkpoint_system.in_set(SimSet::Vitals));
    }
}
