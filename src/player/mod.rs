use avian3d::prelude::*;
use bevy::prelude::*;
use tracing::info;

use crate::combat::{CameraBasis, GameLayer, LockOnTarget, not_in_hitstop};
use crate::input::PlayerInputState;
use crate::telemetry::SimSet;
use crate::world::ground::{CharacterMover, GroundState, MoverBody};
use crate::world::respawn::RespawnPoint;

/// Where the player stands when the duel starts inside the sanctuary (capsule center).
pub const PLAYER_SPAWN_POS: Vec3 = Vec3::new(0.0, 0.94, 12.0);

/// Marker component for the player entity.
#[derive(Component, Debug, Clone, Copy)]
pub struct Player;

/// Kinematic locomotion parameters and state for the player capsule controller.
#[derive(Component, Debug, Clone)]
#[require(GroundState)]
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
fn spawn_player_entity(mut commands: Commands, respawn: Res<RespawnPoint>) {
    let loco = PlayerLocomotion {
        facing_yaw: respawn.yaw,
        ..default()
    };
    let spawn = respawn.feet + Vec3::Y * loco.center_y;
    let mut ground = GroundState::default();
    ground.place_at(respawn.feet.y);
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
        ground,
        Transform::from_translation(spawn).with_rotation(Quat::from_rotation_y(respawn.yaw)),
    ));

    info!(
        target: "ashbound::startup",
        spawn = ?spawn,
        "Spawned Player kinematic capsule controller"
    );
}

/// Advances the player against world and enemy colliders, following the ground, and updates facing yaw (strafing when locked on).
pub fn player_move_and_slide_system(
    time: Res<Time<Fixed>>,
    input: Res<PlayerInputState>,
    basis: Res<CameraBasis>,
    mover: CharacterMover,
    targets: Query<&Transform, (With<LockOnTarget>, Without<Player>)>,
    mut player_q: Query<
        (
            Entity,
            &mut Transform,
            &mut PlayerLocomotion,
            &mut GroundState,
            &Collider,
        ),
        With<Player>,
    >,
) {
    let Ok((entity, mut transform, mut loco, mut ground, collider)) = player_q.single_mut() else {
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

    let (position, velocity) = mover.step(
        &MoverBody {
            entity,
            collider,
            center_y: loco.center_y,
            blocked_by: GameLayer::EnemyBody,
        },
        &mut ground,
        transform.translation,
        desired_vel,
        dt,
    );
    transform.translation = position;
    loco.velocity = velocity;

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
