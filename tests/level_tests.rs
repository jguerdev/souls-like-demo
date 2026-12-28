//! Walks the shipped level from end to end.

use ashbound::boss::BossVaelor;
use ashbound::build_headless_test_app;
use ashbound::combat::state::ActionState;
use ashbound::combat::vitals::Health;
use ashbound::enemy::mob::{Mob, MobMode};
use ashbound::input::PlayerInputState;
use ashbound::player::Player;
use ashbound::telemetry::RunConfig;
use ashbound::world::encounter::BossEncounter;
use ashbound::world::ground::GroundState;
use ashbound::world::level::LevelDef;
use ashbound::world::respawn::RespawnPoint;
use bevy::prelude::*;

fn make_app(start: &str) -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        start: Some(start.to_string()),
        ..default()
    });
    app.update();
    app
}

fn player_z(app: &mut App) -> f32 {
    app.world_mut()
        .query_filtered::<&Transform, With<Player>>()
        .single(app.world())
        .unwrap()
        .translation
        .z
}

/// Kills every enemy matching `F`.
fn slay<F: Component>(app: &mut App) {
    let mut q = app
        .world_mut()
        .query_filtered::<(&mut ActionState, &mut Health), With<F>>();
    for (mut state, mut hp) in q.iter_mut(app.world_mut()) {
        hp.current = 0.0;
        *state = ActionState::Dead { elapsed: 0.0 };
    }
}

/// Holds "forward" (north) until the player passes `z`, failing after `max_ticks`.
fn walk_north_to(app: &mut App, z: f32, max_ticks: usize) {
    for _ in 0..max_ticks {
        if player_z(app) <= z {
            app.world_mut().resource_mut::<PlayerInputState>().move_axis = Vec2::ZERO;
            return;
        }
        app.world_mut().resource_mut::<PlayerInputState>().move_axis = Vec2::Y;
        app.update();
    }
    panic!("stuck at z = {} on the way to {z}", player_z(app));
}

fn checkpoint(app: &App) -> Option<String> {
    app.world().resource::<RespawnPoint>().checkpoint.clone()
}

#[test]
fn the_whole_path_is_walkable_from_ledge_to_overlook() {
    let mut app = make_app("approach");
    slay::<Mob>(&mut app);

    walk_north_to(&mut app, 26.0, 900);
    assert_eq!(checkpoint(&app).as_deref(), Some("threshold"));
    walk_north_to(&mut app, 18.0, 200);
    app.update();
    assert_eq!(
        *app.world().resource::<BossEncounter>(),
        BossEncounter::Active
    );

    slay::<BossVaelor>(&mut app);
    for _ in 0..3 {
        app.update();
    }
    walk_north_to(&mut app, -31.0, 900);
    assert_eq!(checkpoint(&app).as_deref(), Some("beyond"));
    walk_north_to(&mut app, -80.0, 900);
    assert_eq!(checkpoint(&app).as_deref(), Some("overlook"));

    let mut q = app
        .world_mut()
        .query_filtered::<(&ActionState, &GroundState), With<Player>>();
    let (state, ground) = q.single(app.world()).unwrap();
    assert!(!state.is_dead() && ground.grounded);
}

#[test]
fn every_checkpoint_and_enemy_stands_on_solid_floor() {
    let level = LevelDef::embedded();
    for c in &level.checkpoints {
        let mut app = make_app(&c.id);
        for _ in 0..30 {
            app.update();
        }
        let mut q = app
            .world_mut()
            .query_filtered::<(&GroundState, &Transform), With<Player>>();
        let (ground, tf) = q.single(app.world()).unwrap();
        assert!(ground.grounded, "{} spawns in the air", c.id);
        assert!((ground.floor_y - c.spawn[1]).abs() < 0.02, "{}", c.id);
        assert!((tf.translation.x - c.spawn[0]).abs() < 0.1, "{}", c.id);

        let mut mobs = app.world_mut().query::<(&Mob, &GroundState)>();
        assert_eq!(mobs.iter(app.world()).count(), level.enemies.len());
        for (mob, ground) in mobs.iter(app.world()) {
            assert!(ground.grounded, "mob at {} is in the air", mob.home);
            assert!((ground.floor_y - mob.home.y).abs() < 0.02, "{}", mob.home);
        }
    }
}

#[test]
fn checkpoints_are_safe_places_to_return_to() {
    for c in LevelDef::embedded().checkpoints {
        let mut app = make_app(&c.id);
        for _ in 0..180 {
            app.update();
        }
        let mut mobs = app.world_mut().query::<&Mob>();
        assert!(
            mobs.iter(app.world()).all(|m| m.mode == MobMode::Idle),
            "{} respawns the player into a fight",
            c.id
        );
    }
}
