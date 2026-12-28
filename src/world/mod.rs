//! The walkable world: ground-following movement shared by every character.

pub mod ground;

use bevy::prelude::*;

use crate::telemetry::SimSet;
use crate::world::ground::fall_death_system;

/// Headless-safe plugin for world rules that apply to every character.
pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            fall_death_system
                .in_set(SimSet::Movement)
                .after(crate::player::player_move_and_slide_system)
                .after(crate::enemy::enemy_movement_system),
        );
    }
}
