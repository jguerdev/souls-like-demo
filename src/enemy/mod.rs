//! Shared building blocks for every non-player combatant (bosses and mobs alike): the kinematic
//! body, hit-reaction timing, and committing to an attack. Enemy-specific modules only decide
//! *what* to do; this module owns *how* it is carried out.

pub mod archetype;
pub mod attack;
pub mod mob;
pub mod reaction;

use avian3d::prelude::*;
use bevy::prelude::*;

use crate::combat::state::ActionState;
use crate::combat::{GameLayer, not_in_hitstop};
use crate::enemy::archetype::{ENEMIES_PATH, EnemyTable};
use crate::enemy::mob::{
    mob_ai_system, recover_lost_mobs_system, reset_mobs_system, spawn_level_mobs,
};
use crate::player::lerp_angle;
use crate::telemetry::SimSet;
use crate::world::WorldResetSet;
use crate::world::ground::{CharacterMover, GroundState, MoverBody};

/// Kinematic body steered by an enemy brain. Brains write `desired_velocity`, `facing_yaw`, and
/// `vertical_offset`; [`enemy_movement_system`] turns them into collision-checked motion.
#[derive(Component, Debug, Clone)]
#[require(GroundState)]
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
        app.insert_resource(EnemyTable::load_or_embedded(ENEMIES_PATH))
            .add_systems(Startup, spawn_level_mobs)
            .add_systems(
                FixedUpdate,
                reset_mobs_system
                    .in_set(SimSet::TickAdvance)
                    .after(WorldResetSet),
            )
            .add_systems(
                FixedUpdate,
                (mob_ai_system, recover_lost_mobs_system)
                    .chain()
                    .in_set(SimSet::BossAi)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                enemy_movement_system
                    .in_set(SimSet::Movement)
                    .run_if(not_in_hitstop),
            )
            .add_systems(
                FixedUpdate,
                sync_corpse_collision_system.in_set(SimSet::Vitals),
            );
    }
}

/// Moves every enemy against world and player colliders, following the ground, then applies its
/// scripted vertical offset.
pub fn enemy_movement_system(
    time: Res<Time<Fixed>>,
    mover: CharacterMover,
    mut enemies: Query<(
        Entity,
        &mut Transform,
        &mut EnemyBody,
        &mut GroundState,
        &Collider,
    )>,
) {
    let dt = time.delta_secs();
    for (entity, mut transform, mut body, mut ground, collider) in &mut enemies {
        let (position, velocity) = mover.step(
            &MoverBody {
                entity,
                collider,
                center_y: body.center_y,
                blocked_by: GameLayer::PlayerBody,
            },
            &mut ground,
            transform.translation,
            body.desired_velocity,
            dt,
        );
        transform.translation = position + Vec3::Y * body.vertical_offset;
        transform.rotation = Quat::from_rotation_y(body.facing_yaw);
        body.velocity = velocity;
    }
}

/// Lets characters walk over corpses, and makes revived enemies solid again.
pub fn sync_corpse_collision_system(
    mut commands: Commands,
    enemies: Query<(Entity, &ActionState, Has<ColliderDisabled>), With<EnemyBody>>,
) {
    for (entity, state, disabled) in &enemies {
        if state.is_dead() && !disabled {
            commands.entity(entity).insert(ColliderDisabled);
        } else if !state.is_dead() && disabled {
            commands.entity(entity).remove::<ColliderDisabled>();
        }
    }
}
