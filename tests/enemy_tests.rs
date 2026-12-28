use ashbound::boss::BossVaelor;
use ashbound::build_headless_test_app;
use ashbound::combat::state::ActionState;
use ashbound::enemy::EnemyBody;
use ashbound::enemy::reaction::{ReactionKind, tick_reaction};
use ashbound::telemetry::RunConfig;
use avian3d::prelude::*;
use bevy::prelude::*;

const DT: f32 = 1.0 / 60.0;

#[test]
fn hitstun_knocks_back_then_returns_to_locomotion() {
    let mut state = ActionState::HitStun {
        remaining: 2.5 * DT,
        total: 2.5 * DT,
        knockback_dir: Vec3::X,
        knockback_speed: 4.0,
    };

    let first = tick_reaction(&mut state, DT).unwrap();
    assert_eq!(first.kind, ReactionKind::HitStun);
    assert!(first.velocity.x > 0.0 && !first.ended);

    let second = tick_reaction(&mut state, DT).unwrap();
    assert!(second.velocity.x < first.velocity.x, "knockback must decay");

    assert!(tick_reaction(&mut state, DT).unwrap().ended);
    assert_eq!(state, ActionState::Locomotion);
}

#[test]
fn voluntary_states_are_not_reactions() {
    for original in [
        ActionState::Locomotion,
        ActionState::Dead { elapsed: 1.0 },
        ActionState::Parry { elapsed: 0.1 },
    ] {
        let mut state = original.clone();
        assert!(tick_reaction(&mut state, DT).is_none());
        assert_eq!(state, original);
    }
}

#[test]
fn every_enemy_body_moves_independently() {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        ..default()
    });
    app.update();
    app.update();

    let spawn = |app: &mut App, x: f32, velocity: Vec3| {
        let mut body = EnemyBody::new(0.94, 0.42, 0.0);
        body.desired_velocity = velocity;
        app.world_mut()
            .spawn((
                body,
                ActionState::Locomotion,
                Collider::capsule(0.42, 1.04),
                Transform::from_xyz(x, 0.94, 6.0),
            ))
            .id()
    };
    let walker = spawn(&mut app, 6.0, Vec3::X * 3.0);
    let idler = spawn(&mut app, -6.0, Vec3::ZERO);
    for _ in 0..30 {
        app.update();
    }

    let x = |app: &App, e: Entity| app.world().get::<Transform>(e).unwrap().translation.x;
    assert!((x(&app, walker) - 7.5).abs() < 0.1);
    assert!((x(&app, idler) + 6.0).abs() < 0.05);
    let mut bosses = app.world_mut().query::<(&BossVaelor, &EnemyBody)>();
    assert_eq!(bosses.iter(app.world()).count(), 1);
}
