//! Collide-and-slide movement that follows slopes, climbs steps, and falls off ledges.
//!
//! Each step lifts the capsule by [`STEP_HEIGHT`], slides it horizontally, then drops it back onto
//! whatever floor lies underneath. That keeps flat-ground combat perfectly planar while ramps and
//! stairs need no special casing.

use std::time::Duration;

use avian3d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use tracing::info;

use crate::combat::GameLayer;
use crate::combat::combatant::Combatant;
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::state::ActionState;
use crate::combat::vitals::Health;
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter};

/// Tallest ledge (meters) a character walks up without being blocked.
pub const STEP_HEIGHT: f32 = 0.35;

/// Deepest drop (meters) a grounded character follows without starting to fall.
pub const SNAP_DOWN: f32 = 0.35;

/// Cosine of the steepest climbable slope (50 degrees).
pub const MIN_WALKABLE_NORMAL_Y: f32 = 0.642_787_6;

/// Downward acceleration while airborne (m/s^2).
pub const GRAVITY: f32 = 24.0;

/// Terminal fall speed (m/s).
pub const MAX_FALL_SPEED: f32 = 40.0;

/// Characters whose feet drop below this height die.
pub const KILL_FLOOR_Y: f32 = -30.0;

/// Extra ray length above the lifted feet so the probe never starts inside the floor.
const PROBE_MARGIN: f32 = 0.05;

/// Height changes smaller than this are treated as numerical noise.
const FLOOR_EPSILON: f32 = 1e-4;

/// Where a character's feet are, tracked separately from its transform so scripted leaps never
/// feed back into ground detection. Teleports must call [`GroundState::place_at`].
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct GroundState {
    /// World height of the character's feet.
    pub floor_y: f32,
    pub grounded: bool,
    /// Current downward speed while airborne (m/s).
    pub fall_speed: f32,
}

impl Default for GroundState {
    fn default() -> Self {
        Self {
            floor_y: 0.0,
            grounded: true,
            fall_speed: 0.0,
        }
    }
}

impl GroundState {
    /// Puts the feet at `floor_y` and cancels any fall.
    pub fn place_at(&mut self, floor_y: f32) {
        *self = Self {
            floor_y,
            ..default()
        };
    }
}

/// Physical shape and layers of a character being moved by [`CharacterMover`].
pub struct MoverBody<'a> {
    pub entity: Entity,
    pub collider: &'a Collider,
    /// Capsule-center height above the feet.
    pub center_y: f32,
    /// Opposing characters that block this one, in addition to world geometry.
    pub blocked_by: GameLayer,
}

/// Collide-and-slide plus ground probing for kinematic characters.
#[derive(SystemParam)]
pub struct CharacterMover<'w, 's> {
    move_and_slide: MoveAndSlide<'w, 's>,
}

impl CharacterMover<'_, '_> {
    /// Moves a character standing at `(position.x, ground.floor_y, position.z)` for `dt` seconds.
    /// Returns its new capsule center (without scripted leaps) and achieved horizontal velocity.
    pub fn step(
        &self,
        body: &MoverBody<'_>,
        ground: &mut GroundState,
        position: Vec3,
        velocity: Vec3,
        dt: f32,
    ) -> (Vec3, Vec3) {
        let lift = if ground.grounded { STEP_HEIGHT } else { 0.0 };
        let start = Vec3::new(
            position.x,
            ground.floor_y + body.center_y + lift,
            position.z,
        );
        let filter = SpatialQueryFilter::from_mask([GameLayer::World, body.blocked_by])
            .with_excluded_entities([body.entity]);
        let output = self.move_and_slide.move_and_slide(
            body.collider,
            start,
            Quat::IDENTITY,
            Vec3::new(velocity.x, 0.0, velocity.z),
            Duration::from_secs_f32(dt),
            &MoveAndSlideConfig {
                skin_width: 0.02,
                ..default()
            },
            &filter,
            |_| MoveAndSlideHitResponse::Accept,
        );

        let mut xz = Vec2::new(output.position.x, output.position.z);
        let mut achieved = Vec3::new(
            output.projected_velocity.x,
            0.0,
            output.projected_velocity.z,
        );
        if !self.settle(ground, xz, lift, dt) {
            // Too steep to climb: stay put, as if it were a wall.
            xz = Vec2::new(position.x, position.z);
            achieved = Vec3::ZERO;
        }
        (
            Vec3::new(xz.x, ground.floor_y + body.center_y, xz.y),
            achieved,
        )
    }

    /// Drops the feet onto the floor below `xz`, or advances the fall. Returns `false` (leaving
    /// `ground` untouched) when the floor ahead is an unclimbable slope.
    fn settle(&self, ground: &mut GroundState, xz: Vec2, lift: f32, dt: f32) -> bool {
        let fall_speed = if ground.grounded {
            0.0
        } else {
            (ground.fall_speed + GRAVITY * dt).min(MAX_FALL_SPEED)
        };
        let reach_down = if ground.grounded {
            SNAP_DOWN
        } else {
            fall_speed * dt
        };
        let origin = Vec3::new(xz.x, ground.floor_y + lift + PROBE_MARGIN, xz.y);
        let hit = self.move_and_slide.spatial_query.cast_ray(
            origin,
            Dir3::NEG_Y,
            lift + PROBE_MARGIN + reach_down,
            true,
            &SpatialQueryFilter::from_mask([GameLayer::World]),
        );

        match hit {
            Some(hit) => {
                let floor_y = origin.y - hit.distance;
                let climb = floor_y - ground.floor_y;
                if ground.grounded && climb > FLOOR_EPSILON && hit.normal.y < MIN_WALKABLE_NORMAL_Y
                {
                    return false;
                }
                if climb.abs() > FLOOR_EPSILON {
                    ground.floor_y = floor_y;
                }
                ground.grounded = true;
                ground.fall_speed = 0.0;
            }
            None if ground.grounded => {
                ground.grounded = false;
                ground.fall_speed = 0.0;
            }
            None if ground.floor_y <= KILL_FLOOR_Y => ground.fall_speed = 0.0,
            None => {
                ground.fall_speed = fall_speed;
                ground.floor_y -= fall_speed * dt;
            }
        }
        true
    }
}

/// Kills any character that falls out of the world.
pub fn fall_death_system(
    tick: Res<FixedTickCounter>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut fallers: Query<
        (
            &Combatant,
            &GroundState,
            &mut ActionState,
            &mut Health,
            &mut ActiveSwingTracker,
        ),
        Changed<GroundState>,
    >,
) {
    for (combatant, ground, mut state, mut health, mut swing) in &mut fallers {
        if ground.floor_y > KILL_FLOOR_Y || state.is_dead() {
            continue;
        }
        let from = state.label();
        health.current = 0.0;
        *state = ActionState::Dead { elapsed: 0.0 };
        swing.reset();
        info!(
            target: "ashbound::combat",
            tick = tick.tick,
            actor = %combatant.name,
            "Fell out of the world"
        );
        recorder.record_transition(&tick, &combatant.name, from, state.label());
    }
}
