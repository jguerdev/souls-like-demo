use ashbound::boss::{BOSS_SPAWN_POS, BossVaelor};
use ashbound::build_headless_test_app;
use ashbound::combat::state::ActionState;
use ashbound::combat::vitals::{HealingFlask, Health};
use ashbound::input::PlayerInputState;
use ashbound::player::{PLAYER_SPAWN_POS, Player};
use ashbound::telemetry::RunConfig;
use ashbound::ui::notice::notice_alpha;
use ashbound::world::encounter::BossEncounter;
use ashbound::world::ground::GroundState;
use ashbound::world::level::{GateRole, LevelDef, StoneKind};
use ashbound::world::respawn::{RespawnPoint, SANCTUARY_START};
use bevy::prelude::*;

/// Headless app starting at checkpoint `start`.
fn make_app(start: &str) -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        start: Some(start.to_string()),
        ..default()
    });
    step(&mut app, 3);
    app
}

fn step(app: &mut App, ticks: usize) {
    for _ in 0..ticks {
        app.update();
    }
}

fn player(app: &mut App) -> Entity {
    app.world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap()
}

fn boss(app: &mut App) -> Entity {
    app.world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap()
}

fn pos(app: &App, e: Entity) -> Vec3 {
    app.world().get::<Transform>(e).unwrap().translation
}

fn encounter(app: &App) -> BossEncounter {
    *app.world().resource::<BossEncounter>()
}

/// Moves the player's feet to `feet` without walking there.
fn teleport(app: &mut App, feet: Vec3) {
    let e = player(app);
    let mut e = app.world_mut().entity_mut(e);
    e.get_mut::<Transform>().unwrap().translation = feet + Vec3::Y * 0.94;
    e.get_mut::<GroundState>().unwrap().place_at(feet.y);
}

/// Walks north (`dir = 1`) or south (`dir = -1`) for `ticks`.
fn walk(app: &mut App, dir: f32, ticks: usize) {
    for _ in 0..ticks {
        app.world_mut().resource_mut::<PlayerInputState>().move_axis = Vec2::new(0.0, dir);
        app.update();
    }
    app.world_mut().resource_mut::<PlayerInputState>().move_axis = Vec2::ZERO;
}

fn kill(app: &mut App, e: Entity) {
    app.world_mut().get_mut::<Health>(e).unwrap().current = 0.0;
    *app.world_mut().get_mut::<ActionState>(e).unwrap() = ActionState::Dead { elapsed: 0.0 };
}

/// Keeps Vaelor from interfering with movement tests.
fn pacify_boss(app: &mut App) {
    let e = boss(app);
    let mut brain = app.world_mut().get_mut::<BossVaelor>(e).unwrap();
    brain.decision_cooldown = 9999.0;
    brain.walk_speed = 0.0;
}

#[test]
fn fight_waits_for_the_player_then_seals_the_arena() {
    let mut app = make_app("threshold");
    let (player, boss) = (player(&mut app), boss(&mut app));
    assert_eq!(encounter(&app), BossEncounter::Dormant);
    step(&mut app, 180);
    assert!((pos(&app, boss) - BOSS_SPAWN_POS).length() < 0.05);

    pacify_boss(&mut app);
    walk(&mut app, 1.0, 110);
    assert!(pos(&app, player).z < 20.0, "south gate must be open");
    assert_eq!(encounter(&app), BossEncounter::Active);

    walk(&mut app, -1.0, 150);
    let z = pos(&app, player).z;
    assert!((19.0..22.0).contains(&z), "south gate must be sealed: {z}");
}

#[test]
fn north_gate_opens_only_after_victory() {
    let mut app = make_app(SANCTUARY_START);
    pacify_boss(&mut app);
    let (player, boss) = (player(&mut app), boss(&mut app));
    teleport(&mut app, Vec3::new(0.0, 0.0, -18.0));
    walk(&mut app, 1.0, 90);
    assert!(pos(&app, player).z > -22.0, "exit must start sealed");

    kill(&mut app, boss);
    step(&mut app, 3);
    assert_eq!(encounter(&app), BossEncounter::Defeated);
    walk(&mut app, 1.0, 90);
    assert!(pos(&app, player).z < -24.0, "exit must open on victory");
}

#[test]
fn dying_returns_to_the_checkpoint_and_restores_vaelor() {
    let mut app = make_app("threshold");
    let (player, boss) = (player(&mut app), boss(&mut app));
    teleport(&mut app, Vec3::new(0.0, 0.0, 12.0));
    step(&mut app, 60);
    app.world_mut().get_mut::<Health>(boss).unwrap().current = 500.0;
    kill(&mut app, player);
    step(&mut app, 30);
    assert!(
        app.world().get::<ActionState>(player).unwrap().is_dead(),
        "death must wait for input"
    );

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .rematch_just_pressed = true;
    step(&mut app, 2);
    let spawn = app.world().resource::<RespawnPoint>().clone();
    assert_eq!(spawn.checkpoint.as_deref(), Some("threshold"));
    assert!((pos(&app, player) - spawn.feet - Vec3::Y * 0.94).length() < 0.05);
    assert_eq!(app.world().get::<Health>(player).unwrap().current, 1000.0);
    assert_eq!(encounter(&app), BossEncounter::Dormant);
    assert_eq!(app.world().get::<Health>(boss).unwrap().current, 2600.0);
    assert!((pos(&app, boss) - BOSS_SPAWN_POS).length() < 0.05);
}

#[test]
fn vaelor_stays_dead_until_an_explicit_rematch() {
    let mut app = make_app("threshold");
    let (player, boss) = (player(&mut app), boss(&mut app));
    teleport(&mut app, Vec3::new(0.0, 0.0, 12.0));
    step(&mut app, 2);
    kill(&mut app, boss);
    step(&mut app, 2);
    kill(&mut app, player);
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .rematch_just_pressed = true;
    step(&mut app, 2);
    assert_eq!(encounter(&app), BossEncounter::Defeated);
    assert!(app.world().get::<ActionState>(boss).unwrap().is_dead());

    let challenge = |app: &mut App| {
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .challenge_just_pressed = true;
        step(app, 2);
    };
    challenge(&mut app);
    assert_eq!(
        encounter(&app),
        BossEncounter::Defeated,
        "a rematch needs the player inside the arena"
    );

    teleport(&mut app, Vec3::ZERO);
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .rematch_just_pressed = true;
    step(&mut app, 2);
    assert_eq!(
        encounter(&app),
        BossEncounter::Defeated,
        "the dodge key must not restart the fight"
    );

    challenge(&mut app);
    assert_eq!(encounter(&app), BossEncounter::Active);
    assert_eq!(app.world().get::<Health>(boss).unwrap().current, 2600.0);
    assert!((pos(&app, player) - PLAYER_SPAWN_POS).length() < 0.1);
}

#[test]
fn checkpoints_heal_and_move_the_respawn_point() {
    let mut app = make_app("threshold");
    let (player, boss) = (player(&mut app), boss(&mut app));
    teleport(&mut app, Vec3::ZERO);
    step(&mut app, 2);
    kill(&mut app, boss);
    step(&mut app, 2);
    app.world_mut().get_mut::<Health>(player).unwrap().current = 100.0;
    app.world_mut()
        .get_mut::<HealingFlask>(player)
        .unwrap()
        .charges = 0;
    step(&mut app, 2);
    assert_eq!(app.world().get::<Health>(player).unwrap().current, 100.0);

    let ember = Vec3::from(LevelDef::embedded().checkpoint("beyond").unwrap().at);
    teleport(&mut app, ember + Vec3::Z);
    step(&mut app, 2);
    let respawn = app.world().resource::<RespawnPoint>();
    assert_eq!(respawn.checkpoint.as_deref(), Some("beyond"));
    assert_eq!(app.world().get::<Health>(player).unwrap().current, 1000.0);
    assert_eq!(app.world().get::<HealingFlask>(player).unwrap().charges, 5);
}

#[test]
fn sessions_start_where_requested() {
    let level = LevelDef::embedded();
    let start = |cfg: RunConfig| RespawnPoint::for_session(Some(&cfg), &level).checkpoint;
    assert_eq!(start(RunConfig::default()), Some(level.start.clone()));
    let scripted = RunConfig {
        smoke_frames: Some(10),
        ..default()
    };
    assert_eq!(start(scripted), None);
    assert_eq!(
        start(RunConfig::parse_from_args([
            "--headless",
            "--start",
            "beyond"
        ])),
        Some("beyond".to_string())
    );
    assert_eq!(start(RunConfig::parse_from_args(["--start=nowhere"])), None);
}

#[test]
fn embedded_level_is_valid_and_mistakes_are_reported() {
    let level = LevelDef::embedded();
    assert_eq!(level.problems(), Vec::<String>::new());
    assert!(level.solids().any(|s| s.stone == StoneKind::Floor));

    let mut broken = level.clone();
    broken.start = "nowhere".to_string();
    broken.gates.retain(|g| g.role != GateRole::Exit);
    broken.blocks[0].size[1] = 0.0;
    broken.checkpoints.push(level.checkpoints[0].clone());
    assert_eq!(broken.problems().len(), 4);
}

#[test]
fn ramps_put_their_surface_between_both_ends() {
    let level: LevelDef =
        ron::from_str("(ramps: [(from: (0.0, 0.0, 10.0), to: (0.0, 3.0, 4.0), width: 4.0)])")
            .unwrap();
    let solid = level.solids().next().unwrap();
    let half = solid.size * 0.5;
    let near = solid
        .transform
        .transform_point(Vec3::new(0.0, half.y, half.z));
    let far = solid
        .transform
        .transform_point(Vec3::new(0.0, half.y, -half.z));
    assert!((near - Vec3::new(0.0, 0.0, 10.0)).length() < 1e-3);
    assert!((far - Vec3::new(0.0, 3.0, 4.0)).length() < 1e-3);
}

#[test]
fn checkpoint_notice_fades_in_and_out() {
    assert_eq!(notice_alpha(0.0), 0.0);
    assert_eq!(notice_alpha(1.5), 1.0);
    assert_eq!(notice_alpha(10.0), 0.0);
}
