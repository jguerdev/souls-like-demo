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

/// Placeholder boss anchor used in Milestone 2 for Lock-On framing & actor separation
/// before full Vaelor spawns in Milestone 4.
#[derive(Component, Debug, Clone, Copy)]
pub struct DummyBossAnchor;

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
#[derive(Default)]
pub struct PlayerPhysicsPlugin {
    pub spawn_dummy_boss_anchor: bool,
}

impl Plugin for PlayerPhysicsPlugin {
    fn build(&self, app: &mut App) {
        let spawn_dummy = self.spawn_dummy_boss_anchor;
        app.init_resource::<CameraBasis>()
            .add_systems(Startup, spawn_player_entity)
            .add_systems(
                FixedUpdate,
                player_move_and_slide_system
                    .in_set(SimSet::Movement)
                    .run_if(not_in_hitstop),
            );

        if spawn_dummy {
            app.add_systems(Startup, spawn_dummy_boss_anchor_entity);
        }
    }
}

/// Visual attachment plugin for player & dummy anchor in windowed mode.
pub struct PlayerVisualPlugin;

impl Plugin for PlayerVisualPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostStartup,
            (attach_player_placeholder_visuals, attach_dummy_boss_visuals),
        );
    }
}

/// Spawns the player entity with a kinematic Avian3D capsule on `GameLayer::PlayerBody`.
fn spawn_player_entity(mut commands: Commands) {
    let loco = PlayerLocomotion::default();
    let body_layers = CollisionLayers::new(
        GameLayer::PlayerBody,
        [GameLayer::World, GameLayer::BossBody],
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

/// Spawns a stationary lock-on target anchor when `PlayerPhysicsPlugin::spawn_dummy_boss_anchor`
/// is enabled for isolated Milestone 2 camera/locomotion harnesses.
fn spawn_dummy_boss_anchor_entity(mut commands: Commands) {
    let boss_layers = CollisionLayers::new(
        GameLayer::BossBody,
        [GameLayer::World, GameLayer::PlayerBody],
    );

    commands.spawn((
        Name::new("DummyBossAnchor"),
        DummyBossAnchor,
        LockOnTarget { lock_height: 1.65 },
        RigidBody::Kinematic,
        Collider::capsule(0.65, 1.5),
        boss_layers,
        Transform::from_xyz(0.0, 1.4, -6.0),
    ));
}

/// Attaches simple armored placeholder geometry to the player when `PlayerVisualPlugin` is used.
fn attach_player_placeholder_visuals(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    player_q: Query<Entity, With<Player>>,
) {
    let Ok(player_entity) = player_q.single() else {
        return;
    };

    let armor_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.24, 0.27, 0.33),
        metallic: 0.84,
        perceptual_roughness: 0.36,
        ..default()
    });
    let cloak_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.18, 0.08, 0.09),
        perceptual_roughness: 0.92,
        ..default()
    });
    let blade_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.76, 0.80, 0.86),
        metallic: 0.94,
        perceptual_roughness: 0.22,
        ..default()
    });

    let body = meshes.add(Capsule3d::new(0.32, 0.86));
    let helm = meshes.add(Sphere::new(0.22));
    let cloak = meshes.add(Cuboid::new(0.56, 0.95, 0.08));
    let sword = meshes.add(Cuboid::new(0.06, 0.04, 1.25));

    commands
        .entity(player_entity)
        .insert(Visibility::default())
        .with_children(|parent| {
            parent.spawn((
                Name::new("PlayerArmorTorso"),
                Mesh3d(body),
                MeshMaterial3d(armor_mat.clone()),
                Transform::from_xyz(0.0, -0.05, 0.0),
            ));
            parent.spawn((
                Name::new("PlayerHelm"),
                Mesh3d(helm),
                MeshMaterial3d(armor_mat),
                Transform::from_xyz(0.0, 0.68, 0.0),
            ));
            parent.spawn((
                Name::new("PlayerCloak"),
                Mesh3d(cloak),
                MeshMaterial3d(cloak_mat),
                Transform::from_xyz(0.0, 0.02, 0.28).with_rotation(Quat::from_rotation_x(0.12)),
            ));
            parent.spawn((
                Name::new("PlayerLongsword"),
                Mesh3d(sword),
                MeshMaterial3d(blade_mat),
                Transform::from_xyz(0.42, 0.12, -0.45),
            ));
        });
}

/// Attaches placeholder geometry to [`DummyBossAnchor`] when `PlayerVisualPlugin` is used.
fn attach_dummy_boss_visuals(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    boss_q: Query<Entity, With<DummyBossAnchor>>,
) {
    let Ok(boss_entity) = boss_q.single() else {
        return;
    };

    let warden_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.14, 0.15, 0.18),
        metallic: 0.88,
        perceptual_roughness: 0.34,
        ..default()
    });
    let ember_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(1.0, 0.42, 0.12),
        emissive: LinearRgba::new(8.0, 2.2, 0.4, 1.0),
        ..default()
    });

    let body = meshes.add(Capsule3d::new(0.56, 1.45));
    let visor = meshes.add(Cuboid::new(0.36, 0.08, 0.12));

    commands
        .entity(boss_entity)
        .insert(Visibility::default())
        .with_children(|parent| {
            parent.spawn((
                Name::new("DummyWardenBody"),
                Mesh3d(body),
                MeshMaterial3d(warden_mat),
                Transform::IDENTITY,
            ));
            parent.spawn((
                Name::new("DummyWardenVisor"),
                Mesh3d(visor),
                MeshMaterial3d(ember_mat),
                Transform::from_xyz(0.0, 0.92, 0.46),
            ));
        });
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

    let filter = SpatialQueryFilter::from_mask([GameLayer::World, GameLayer::BossBody])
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
