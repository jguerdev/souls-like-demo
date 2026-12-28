use std::time::Duration;

use avian3d::prelude::*;
use bevy::prelude::*;
use tracing::info;

use crate::arena::ARENA_RADIUS;
use crate::combat::{CameraBasis, GameLayer, LockOnTarget, not_in_hitstop};
use crate::input::PlayerInputState;
use crate::telemetry::SimSet;

/// Spawn origin for the player at the southern sanctuary approach.
pub const PLAYER_SPAWN_POS: Vec3 = Vec3::new(0.0, 0.94, 12.0);

/// Marker component for the player entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct Player;

/// Kinematic locomotion parameters and state for the player capsule controller.
#[derive(Component, Debug, Clone)]
pub struct PlayerLocomotion {
    pub facing_yaw: f32,
    pub velocity: Vec3,
    pub walk_speed: f32,
    pub sprint_speed: f32,
    pub capsule_radius: f32,
    pub capsule_length: f32,
    pub center_y: f32,
    /// When false (e.g. during committed attack/parry/stagger states in Milestone 3+),
    /// free locomotion input is suppressed so attacks never skate.
    pub can_move_freely: bool,
    /// External displacement velocity injected by committed moves (dodge roll, attack lunge).
    pub override_velocity: Option<Vec3>,
    /// Multiplier applied to free walk speed (e.g. 0.35 while drinking Healing Flask).
    pub speed_multiplier: f32,
    /// When true (e.g. during Riposte chest alignment), facing yaw stays locked onto `facing_yaw`
    /// rather than rotating toward the alignment displacement vector.
    pub lock_facing_yaw: bool,
}

impl Default for PlayerLocomotion {
    fn default() -> Self {
        Self {
            facing_yaw: 0.0,
            velocity: Vec3::ZERO,
            walk_speed: 5.4,
            sprint_speed: 8.2,
            capsule_radius: 0.42,
            capsule_length: 1.04,
            center_y: 0.94,
            can_move_freely: true,
            override_velocity: None,
            speed_multiplier: 1.0,
            lock_facing_yaw: false,
        }
    }
}

/// Computes camera-relative XZ movement direction from raw 2D stick/WASD axes and [`CameraBasis`].
pub fn compute_camera_relative_move(move_axis: Vec2, basis: &CameraBasis) -> Vec3 {
    let forward = Vec3::new(basis.forward_xz.x, 0.0, basis.forward_xz.z).normalize_or_zero();
    let right = Vec3::new(basis.right_xz.x, 0.0, basis.right_xz.z).normalize_or_zero();
    let dir = forward * move_axis.y + right * move_axis.x;
    if dir.length_squared() > 1.0 {
        dir.normalize()
    } else {
        dir
    }
}

/// Shortest angular interpolation between two yaw angles (radians).
pub fn lerp_angle(current: f32, target: f32, t: f32) -> f32 {
    let mut diff = (target - current) % std::f32::consts::TAU;
    if diff > std::f32::consts::PI {
        diff -= std::f32::consts::TAU;
    } else if diff < -std::f32::consts::PI {
        diff += std::f32::consts::TAU;
    }
    current + diff * t.clamp(0.0, 1.0)
}

/// Headless-safe player controller plugin (capsule physics + deterministic Move-and-Slide).
pub struct PlayerPhysicsPlugin;

impl Plugin for PlayerPhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CameraBasis>()
            .add_systems(Startup, spawn_player_entity)
            .add_systems(
                FixedUpdate,
                player_move_and_slide_system
                    .in_set(SimSet::Movement)
                    .run_if(not_in_hitstop),
            );
    }
}

/// Spawns the player entity with a kinematic Avian3D capsule on `GameLayer::PlayerBody`.
fn spawn_player_entity(mut commands: Commands) {
    let loco = PlayerLocomotion::default();
    let body_layers = CollisionLayers::new(
        GameLayer::PlayerBody,
        [GameLayer::World, GameLayer::EnemyBody],
    );

    commands.spawn((
        Name::new("Player"),
        Player,
        loco.clone(),
        RigidBody::Kinematic,
        Collider::capsule(loco.capsule_radius, loco.capsule_length),
        body_layers,
        Transform::from_translation(PLAYER_SPAWN_POS),
    ));

    info!(
        target: "ashbound::startup",
        spawn = ?PLAYER_SPAWN_POS,
        "Spawned Player kinematic capsule controller"
    );
}

/// Advances player position via Avian3D `MoveAndSlide` against world and boss colliders,
/// clamps to the circular sanctuary bounds, and updates facing yaw (strafing when locked on).
fn player_move_and_slide_system(
    time: Res<Time<Fixed>>,
    input: Res<PlayerInputState>,
    basis: Res<CameraBasis>,
    move_and_slide: MoveAndSlide,
    targets: Query<&Transform, (With<LockOnTarget>, Without<Player>)>,
    mut player_q: Query<(Entity, &mut Transform, &mut PlayerLocomotion, &Collider), With<Player>>,
) {
    let Ok((entity, mut transform, mut loco, collider)) = player_q.single_mut() else {
        return;
    };

    let dt = time.delta_secs();

    let desired_vel = if let Some(override_vel) = loco.override_velocity {
        override_vel
    } else if loco.can_move_freely {
        let move_dir = compute_camera_relative_move(input.move_axis, &basis);
        let base_speed = if input.sprinting {
            loco.sprint_speed
        } else {
            loco.walk_speed
        };
        move_dir * (base_speed * loco.speed_multiplier)
    } else {
        Vec3::ZERO
    };

    let filter = SpatialQueryFilter::from_mask([GameLayer::World, GameLayer::EnemyBody])
        .with_excluded_entities([entity]);

    let config = MoveAndSlideConfig {
        skin_width: 0.02,
        ..default()
    };

    let output = move_and_slide.move_and_slide(
        collider,
        transform.translation,
        Quat::IDENTITY,
        desired_vel,
        Duration::from_secs_f32(dt),
        &config,
        &filter,
        |_| MoveAndSlideHitResponse::Accept,
    );

    let mut next_pos = output.position;
    next_pos.y = loco.center_y;

    let max_r = ARENA_RADIUS - loco.capsule_radius - 0.15;
    let xz = Vec2::new(next_pos.x, next_pos.z);
    if xz.length() > max_r {
        let clamped = xz.normalize() * max_r;
        next_pos.x = clamped.x;
        next_pos.z = clamped.y;
    }

    transform.translation = next_pos;
    loco.velocity = Vec3::new(
        output.projected_velocity.x,
        0.0,
        output.projected_velocity.z,
    );

    let mut target_yaw = loco.facing_yaw;
    if !loco.lock_facing_yaw {
        if let Some(target_entity) = basis.locked_target
            && !input.sprinting
            && loco.override_velocity.is_none()
            && let Ok(target_tf) = targets.get(target_entity)
        {
            let to_target = target_tf.translation - transform.translation;
            if to_target.x * to_target.x + to_target.z * to_target.z > 1e-4 {
                target_yaw = (-to_target.x).atan2(-to_target.z);
            }
        } else {
            let horiz = Vec2::new(desired_vel.x, desired_vel.z);
            if horiz.length_squared() > 0.05 {
                target_yaw = (-horiz.x).atan2(-horiz.y);
            }
        }
    }

    let turn_rate = if loco.lock_facing_yaw { 24.0 } else { 14.0 };
    loco.facing_yaw = lerp_angle(loco.facing_yaw, target_yaw, (turn_rate * dt).min(1.0));
    transform.rotation = Quat::from_rotation_y(loco.facing_yaw);
}
