use ashbound::boss::{BossVaelor, RematchRequestMessage};
use ashbound::build_headless_test_app;
use ashbound::camera::follow_floor;
use ashbound::combat::GameLayer;
use ashbound::combat::state::{ActionState, AttackId};
use ashbound::combat::vitals::Health;
use ashbound::enemy::EnemyBody;
use ashbound::input::PlayerInputState;
use ashbound::player::{PLAYER_SPAWN_POS, Player};
use ashbound::telemetry::RunConfig;
use ashbound::world::ground::{GroundState, KILL_FLOOR_Y, STEP_HEIGHT};
use avian3d::prelude::*;
use bevy::prelude::*;

/// Remote spot well outside the sanctuary, where each test builds its own terrain.
const SITE: Vec3 = Vec3::new(200.0, 0.0, 0.0);

/// Builds a headless app with Vaelor out of the way and a 40 m test floor at [`SITE`].
fn make_app() -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        ..default()
    });
    app.update();
    let mut q = app.world_mut().query::<&mut BossVaelor>();
    let mut boss = q.single_mut(app.world_mut()).unwrap();
    boss.decision_cooldown = 9999.0;
    boss.walk_speed = 0.0;
    block(
        &mut app,
        SITE + Vec3::new(0.0, -0.5, 0.0),
        Vec3::new(40.0, 1.0, 40.0),
        Quat::IDENTITY,
    );
    app
}

/// Spawns a static world cuboid centered at `pos`.
fn block(app: &mut App, pos: Vec3, size: Vec3, rot: Quat) {
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(size.x, size.y, size.z),
        CollisionLayers::new(GameLayer::World, LayerMask::ALL),
        Transform::from_translation(pos).with_rotation(rot),
    ));
}

/// Stands the player at `feet` and returns its entity.
fn place_player(app: &mut App, feet: Vec3) -> Entity {
    let mut q = app.world_mut().query_filtered::<Entity, With<Player>>();
    let player = q.single(app.world()).unwrap();
    let mut e = app.world_mut().entity_mut(player);
    e.get_mut::<Transform>().unwrap().translation = feet + Vec3::Y * 0.94;
    e.get_mut::<GroundState>().unwrap().place_at(feet.y);
    // Let freshly spawned colliders enter the spatial query tree.
    app.update();
    app.update();
    player
}

/// Walks the player along `axis` (`+Y` is `-Z`, `+X` is `+X`) for `ticks`.
fn walk(app: &mut App, axis: Vec2, ticks: usize) {
    for _ in 0..ticks {
        app.world_mut().resource_mut::<PlayerInputState>().move_axis = axis;
        app.update();
    }
}

fn pos(app: &App, e: Entity) -> Vec3 {
    app.world().get::<Transform>(e).unwrap().translation
}

fn ground(app: &App, e: Entity) -> GroundState {
    *app.world().get::<GroundState>(e).unwrap()
}

/// Adds a ramp rising toward `+X` from `SITE.x + 2`, inclined by `degrees`.
fn ramp(app: &mut App, degrees: f32) {
    let angle = degrees.to_radians();
    let (length, thickness) = (12.0, 1.0);
    let along = Vec3::new(angle.cos(), angle.sin(), 0.0);
    let up = Vec3::new(-angle.sin(), angle.cos(), 0.0);
    let foot = SITE + Vec3::X * 2.0;
    block(
        app,
        foot + along * (length * 0.5) - up * (thickness * 0.5),
        Vec3::new(length, thickness, 10.0),
        Quat::from_rotation_z(angle),
    );
}

#[test]
fn player_climbs_and_descends_a_walkable_ramp() {
    let mut app = make_app();
    ramp(&mut app, 30.0);
    let player = place_player(&mut app, SITE);

    walk(&mut app, Vec2::X, 75);
    let up = pos(&app, player);
    let travelled = up.x - SITE.x;
    let expected = (travelled - 2.0) * 30f32.to_radians().tan();
    assert!(travelled > 5.0, "ramp must not block movement: {travelled}");
    assert!((ground(&app, player).floor_y - expected).abs() < 0.02);
    assert!((up.y - expected - 0.94).abs() < 0.02);

    walk(&mut app, Vec2::NEG_X, 75);
    assert!(ground(&app, player).grounded);
    assert!(ground(&app, player).floor_y.abs() < 0.02);
}

#[test]
fn steep_slopes_act_like_walls() {
    let mut app = make_app();
    ramp(&mut app, 65.0);
    let player = place_player(&mut app, SITE);
    walk(&mut app, Vec2::X, 120);
    assert!(pos(&app, player).x < SITE.x + 2.3);
    assert!(ground(&app, player).floor_y < 0.3);
}

#[test]
fn steps_are_climbed_but_taller_ledges_block() {
    for (height, climbs) in [(STEP_HEIGHT - 0.07, true), (STEP_HEIGHT + 0.35, false)] {
        let mut app = make_app();
        block(
            &mut app,
            SITE + Vec3::new(6.0, height * 0.5, 0.0),
            Vec3::new(8.0, height, 8.0),
            Quat::IDENTITY,
        );
        let player = place_player(&mut app, SITE);
        walk(&mut app, Vec2::X, 60);
        let floor = ground(&app, player).floor_y;
        if climbs {
            assert!((floor - height).abs() < 1e-3, "step {height}: at {floor}");
        } else {
            assert_eq!(floor, 0.0, "ledge {height} must block");
            assert!(pos(&app, player).x < SITE.x + 2.0);
        }
    }
}

#[test]
fn walking_off_a_ledge_falls_and_lands() {
    let mut app = make_app();
    block(
        &mut app,
        SITE + Vec3::new(0.0, 1.5, 0.0),
        Vec3::new(4.0, 3.0, 4.0),
        Quat::IDENTITY,
    );
    let player = place_player(&mut app, SITE + Vec3::Y * 3.0);
    assert!((ground(&app, player).floor_y - 3.0).abs() < 1e-3);

    walk(&mut app, Vec2::X, 30);
    let falling = ground(&app, player);
    assert!(!falling.grounded && falling.fall_speed > 0.0);

    walk(&mut app, Vec2::ZERO, 60);
    let landed = ground(&app, player);
    assert!(landed.grounded && landed.floor_y.abs() < 1e-3);
    assert!(!app.world().get::<ActionState>(player).unwrap().is_dead());
}

#[test]
fn falling_out_of_the_world_kills() {
    let mut app = make_app();
    let player = place_player(&mut app, SITE + Vec3::X * 100.0);
    walk(&mut app, Vec2::ZERO, 200);
    assert!(app.world().get::<ActionState>(player).unwrap().is_dead());
    assert_eq!(app.world().get::<Health>(player).unwrap().current, 0.0);
    assert!(ground(&app, player).floor_y > KILL_FLOOR_Y - 2.0);

    app.world_mut()
        .resource_mut::<Messages<RematchRequestMessage>>()
        .write(RematchRequestMessage);
    walk(&mut app, Vec2::ZERO, 3);
    assert_eq!(ground(&app, player), GroundState::default());
    assert!((pos(&app, player) - PLAYER_SPAWN_POS).length() < 1e-3);
}

#[test]
fn enemies_follow_ramps_and_leaps_do_not_move_their_floor() {
    let mut app = make_app();
    ramp(&mut app, 25.0);
    let mut body = EnemyBody::new(0.94, 0.42, 0.0);
    body.desired_velocity = Vec3::X * 4.0;
    let enemy = app
        .world_mut()
        .spawn((
            body,
            Collider::capsule(0.42, 1.04),
            Transform::from_translation(SITE + Vec3::Y * 0.94),
        ))
        .id();
    for _ in 0..90 {
        app.update();
    }
    let expected = (pos(&app, enemy).x - SITE.x - 2.0) * 25f32.to_radians().tan();
    assert!(expected > 1.0);
    assert!((ground(&app, enemy).floor_y - expected).abs() < 0.03);

    {
        let mut body = app.world_mut().get_mut::<EnemyBody>(enemy).unwrap();
        body.desired_velocity = Vec3::ZERO;
        body.vertical_offset = 3.0;
    }
    app.update();
    let floor = ground(&app, enemy).floor_y;
    app.update();
    assert_eq!(ground(&app, enemy).floor_y, floor);
    assert!((pos(&app, enemy).y - floor - 0.94 - 3.0).abs() < 1e-3);
}

#[test]
fn melee_reaches_targets_standing_on_the_same_raised_floor() {
    let mut app = make_app();
    let height = 6.0;
    block(
        &mut app,
        SITE + Vec3::new(0.0, height * 0.5, 0.0),
        Vec3::new(20.0, height, 20.0),
        Quat::IDENTITY,
    );
    let player = place_player(&mut app, SITE + Vec3::Y * height);
    let mut q = app.world_mut().query_filtered::<Entity, With<BossVaelor>>();
    let boss = q.single(app.world()).unwrap();
    {
        let mut e = app.world_mut().entity_mut(boss);
        e.get_mut::<Transform>().unwrap().translation = SITE + Vec3::new(0.0, height + 1.38, -1.9);
        e.get_mut::<GroundState>().unwrap().place_at(height);
    }
    app.update();
    *app.world_mut().get_mut::<ActionState>(player).unwrap() = ActionState::Attack {
        move_id: AttackId::Light1,
        elapsed: 0.18,
        lunge_dir: Vec3::NEG_Z,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    };
    for _ in 0..12 {
        app.update();
    }
    let hp = app.world().get::<Health>(boss).unwrap();
    assert!((hp.max - hp.current - 110.0).abs() < 1e-3);
}

#[test]
fn camera_floor_eases_over_steps_and_snaps_on_teleports() {
    let eased = follow_floor(0.0, 0.3, 1.0 / 60.0);
    assert!(eased > 0.0 && eased < 0.3);
    assert_eq!(follow_floor(0.0, -20.0, 1.0 / 60.0), -20.0);
}
