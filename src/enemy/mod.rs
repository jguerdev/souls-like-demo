//! Shared building blocks for every non-player combatant (bosses and mobs alike): the kinematic
//! body, hit-reaction timing, and committing to an attack. Enemy-specific modules only decide
//! *what* to do; this module owns *how* it is carried out.

pub mod attack;
pub mod reaction;

use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;

use crate::arena::ARENA_RADIUS;
use crate::combat::{GameLayer, not_in_hitstop};
use crate::player::lerp_angle;
use crate::telemetry::SimSet;

/// Kinematic body steered by an enemy brain. Brains write `desired_velocity`, `facing_yaw`, and
/// `vertical_offset`; [`enemy_movement_system`] turns them into collision-checked motion.
#[derive(Component, Debug, Clone)]
pub struct EnemyBody {
    pub facing_yaw: f32,
    /// Capsule-center height above the floor when standing.
    pub center_y: f32,
    pub capsule_radius: f32,
    /// Horizontal velocity requested by the brain this tick.
    pub desired_velocity: Vec3,
    /// Horizontal velocity actually achieved after collisions.
    pub velocity: Vec3,
    /// Scripted height above the floor (leaps and hops).
    pub vertical_offset: f32,
}

impl EnemyBody {
    /// Creates a resting body with the given capsule-center height, radius, and facing.
    pub fn new(center_y: f32, capsule_radius: f32, facing_yaw: f32) -> Self {
        Self {
            facing_yaw,
            center_y,
            capsule_radius,
            desired_velocity: Vec3::ZERO,
            velocity: Vec3::ZERO,
            vertical_offset: 0.0,
        }
    }

    /// Unit horizontal forward vector for the current facing.
    pub fn forward(&self) -> Vec3 {
        Vec3::new(-self.facing_yaw.sin(), 0.0, -self.facing_yaw.cos())
    }

    /// Smoothly turns toward `target_yaw` by the blend fraction `t`.
    pub fn turn_toward(&mut self, target_yaw: f32, t: f32) {
        self.facing_yaw = lerp_angle(self.facing_yaw, target_yaw, t);
    }

    /// Cancels all motion immediately.
    pub fn halt(&mut self) {
        self.desired_velocity = Vec3::ZERO;
        self.velocity = Vec3::ZERO;
        self.vertical_offset = 0.0;
    }
}

/// Headless-safe plugin running the systems shared by every enemy.
pub struct EnemyPlugin;

impl Plugin for EnemyPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            FixedUpdate,
            enemy_movement_system
                .in_set(SimSet::Movement)
                .run_if(not_in_hitstop),
        );
    }
}

/// Moves every enemy via Avian3D `MoveAndSlide` against world and player colliders, applies its
/// scripted vertical offset, and clamps it inside the arena.
pub fn enemy_movement_system(
    time: Res<Time<Fixed>>,
    move_and_slide: MoveAndSlide,
    mut enemies: Query<(Entity, &mut Transform, &mut EnemyBody, &Collider)>,
) {
    let dt = time.delta_secs();
    let config = MoveAndSlideConfig {
        skin_width: 0.02,
        ..default()
    };

    for (entity, mut transform, mut body, collider) in &mut enemies {
        let filter = SpatialQueryFilter::from_mask([GameLayer::World, GameLayer::PlayerBody])
            .with_excluded_entities([entity]);

        let output = move_and_slide.move_and_slide(
            collider,
            Vec3::new(
                transform.translation.x,
                body.center_y,
                transform.translation.z,
            ),
            Quat::IDENTITY,
            body.desired_velocity,
            Duration::from_secs_f32(dt),
            &config,
            &filter,
            |_| MoveAndSlideHitResponse::Accept,
        );

        let mut next_pos = output.position;
        next_pos.y = body.center_y + body.vertical_offset;

        let max_r = ARENA_RADIUS - body.capsule_radius - 0.2;
        let xz = Vec2::new(next_pos.x, next_pos.z);
        if xz.length() > max_r {
            let clamped = xz.normalize() * max_r;
            next_pos.x = clamped.x;
            next_pos.z = clamped.y;
        }

        transform.translation = next_pos;
        transform.rotation = Quat::from_rotation_y(body.facing_yaw);
        body.velocity = Vec3::new(
            output.projected_velocity.x,
            0.0,
            output.projected_velocity.z,
        );
    }
}
