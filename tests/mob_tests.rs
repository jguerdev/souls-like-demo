use std::collections::HashSet;

use ashbound::build_headless_test_app;
use ashbound::combat::GameLayer;
use ashbound::combat::state::{ActionState, AttackId, MoveTable};
use ashbound::combat::vitals::Health;
use ashbound::enemy::archetype::EnemyTable;
use ashbound::enemy::mob::{Mob, MobMode, spawn_mob};
use ashbound::player::Player;
use ashbound::telemetry::RunConfig;
use ashbound::world::encounter::BossEncounter;
use ashbound::world::ground::GroundState;
use ashbound::world::level::LevelDef;
use ashbound::world::respawn::RespawnRequestMessage;
use avian3d::prelude::*;
use bevy::prelude::*;

/// Remote spot well outside the sanctuary, with its own 30 m floor.
const SITE: Vec3 = Vec3::new(200.0, 0.0, 0.0);

fn make_app() -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        start: Some("threshold".to_string()),
        ..default()
    });
    app.update();
    block(&mut app, SITE - Vec3::Y * 0.5, Vec3::new(30.0, 1.0, 60.0));
    app
}

fn block(app: &mut App, center: Vec3, size: Vec3) {
    app.world_mut().spawn((
        RigidBody::Static,
        Collider::cuboid(size.x, size.y, size.z),
        CollisionLayers::new(GameLayer::World, LayerMask::ALL),
        Transform::from_translation(center),
    ));
}

fn step(app: &mut App, ticks: usize) {
    for _ in 0..ticks {
        app.update();
    }
}

/// Spawns a Hollow at `SITE + offset`, facing `-Z` when `yaw` is zero.
fn hollow(app: &mut App, offset: Vec3, yaw: f32, seed: u64) -> Entity {
    let archetype = EnemyTable::embedded().archetypes["hollow_soldier"].clone();
    let world = app.world_mut();
    let entity = spawn_mob(&mut world.commands(), &archetype, SITE + offset, yaw, seed);
    world.flush();
    entity
}

fn place_player(app: &mut App, offset: Vec3) -> Entity {
    let e = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();
    let mut entity = app.world_mut().entity_mut(e);
    entity.get_mut::<Transform>().unwrap().translation = SITE + offset + Vec3::Y * 0.94;
    entity.get_mut::<GroundState>().unwrap().place_at(offset.y);
    e
}

fn mode(app: &App, e: Entity) -> MobMode {
    app.world().get::<Mob>(e).unwrap().mode
}

fn hp(app: &App, e: Entity) -> f32 {
    app.world().get::<Health>(e).unwrap().current
}

fn state(app: &App, e: Entity) -> ActionState {
    app.world().get::<ActionState>(e).unwrap().clone()
}

fn offset_of(app: &App, e: Entity) -> Vec3 {
    app.world().get::<Transform>(e).unwrap().translation - SITE
}

/// Makes the player swing a light attack toward `-Z`.
fn player_swings(app: &mut App, player: Entity) {
    *app.world_mut().get_mut::<ActionState>(player).unwrap() = ActionState::Attack {
        move_id: AttackId::Light1,
        elapsed: 0.18,
        lunge_dir: Vec3::NEG_Z,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    };
}

#[test]
fn shipped_enemies_and_level_agree() {
    let table = EnemyTable::embedded();
    let moves = MoveTable::load_or_default("assets/config/moves.ron");
    for (key, archetype) in &table.archetypes {
        assert!(!archetype.attacks.is_empty(), "{key} cannot attack");
        for (id, weight) in &archetype.attacks {
            let def = moves.get(*id);
            assert!(*weight > 0.0);
            assert!(
                def.active_start >= 0.5,
                "{key}: {id:?} needs a readable wind-up"
            );
        }
    }
    for spawn in LevelDef::embedded().enemies {
        assert!(table.archetypes.contains_key(&spawn.kind), "{}", spawn.kind);
    }
}

#[test]
fn hollow_notices_only_what_it_can_perceive() {
    // (player offset, wall between them, noticed)
    for (player_at, wall, noticed) in [
        (Vec3::new(0.0, 0.0, -8.0), false, true),
        (Vec3::new(0.0, 0.0, -8.0), true, false),
        (Vec3::new(0.0, 0.0, 8.0), false, false),
        (Vec3::new(0.0, 0.0, 2.8), false, true),
        (Vec3::new(0.0, 0.0, -14.0), false, false),
    ] {
        let mut app = make_app();
        if wall {
            block(
                &mut app,
                SITE + Vec3::new(0.0, 2.0, -4.0),
                Vec3::new(20.0, 4.0, 0.5),
            );
        }
        let mob = hollow(&mut app, Vec3::ZERO, 0.0, 1);
        place_player(&mut app, player_at);
        step(&mut app, 6);
        assert_eq!(
            mode(&app, mob) == MobMode::Chase,
            noticed,
            "player at {player_at}, wall: {wall}"
        );
    }
}

#[test]
fn hollow_chases_and_hurts_the_player() {
    let mut app = make_app();
    hollow(&mut app, Vec3::ZERO, 0.0, 1);
    let player = place_player(&mut app, Vec3::new(0.0, 0.0, -8.0));
    step(&mut app, 360);
    assert!(hp(&app, player) < 1000.0);
}

#[test]
fn hollow_goes_home_and_heals_when_the_player_escapes() {
    let mut app = make_app();
    let mob = hollow(&mut app, Vec3::new(0.0, 0.0, 20.0), 0.0, 1);
    place_player(&mut app, Vec3::new(0.0, 0.0, 13.0));
    step(&mut app, 60);
    assert_eq!(mode(&app, mob), MobMode::Chase);
    app.world_mut().get_mut::<Health>(mob).unwrap().current = 100.0;

    place_player(&mut app, Vec3::new(0.0, 0.0, -28.0));
    step(&mut app, 60 * 5);
    assert_eq!(mode(&app, mob), MobMode::Return);
    let before = offset_of(&app, mob);
    app.update();
    assert!(
        offset_of(&app, mob).distance(before) < 0.1,
        "it must walk home, not teleport"
    );
    step(&mut app, 60 * 14);
    assert_eq!(mode(&app, mob), MobMode::Idle);
    assert!((offset_of(&app, mob) - Vec3::new(0.0, 0.94, 20.0)).length() < 0.5);
    assert_eq!(hp(&app, mob), 260.0);
}

#[test]
fn hits_interrupt_and_alert_a_hollow() {
    let mut app = make_app();
    // Facing away and deaf, so only the hit itself can alert it.
    let mob = hollow(&mut app, Vec3::ZERO, 0.0, 1);
    let player = place_player(&mut app, Vec3::new(0.0, 0.0, 1.9));
    app.world_mut()
        .get_mut::<Mob>(mob)
        .unwrap()
        .archetype
        .hearing_range = 0.0;
    step(&mut app, 3);
    assert_eq!(mode(&app, mob), MobMode::Idle);

    player_swings(&mut app, player);
    let mut stunned = false;
    for _ in 0..20 {
        app.update();
        stunned |= matches!(state(&app, mob), ActionState::HitStun { .. });
    }
    assert!(stunned, "light hits must interrupt a Hollow");
    assert_eq!(hp(&app, mob), 150.0);
    assert_eq!(mode(&app, mob), MobMode::Chase);
}

#[test]
fn dead_hollows_stay_down_until_the_player_respawns() {
    let mut app = make_app();
    let mob = hollow(&mut app, Vec3::ZERO, 0.0, 1);
    let player = place_player(&mut app, Vec3::new(0.0, 0.0, 1.9));
    app.world_mut().get_mut::<Health>(mob).unwrap().current = 50.0;
    player_swings(&mut app, player);
    step(&mut app, 60);
    assert!(state(&app, mob).is_dead());
    assert!(
        app.world().get::<ColliderDisabled>(mob).is_some(),
        "corpses must not block the way"
    );
    step(&mut app, 300);
    assert!(state(&app, mob).is_dead());

    app.world_mut()
        .resource_mut::<Messages<RespawnRequestMessage>>()
        .write(RespawnRequestMessage);
    step(&mut app, 3);
    assert_eq!(state(&app, mob), ActionState::Locomotion);
    assert_eq!(hp(&app, mob), 260.0);
    assert_eq!(mode(&app, mob), MobMode::Idle);
    assert!(app.world().get::<ColliderDisabled>(mob).is_none());
}

#[test]
fn groups_attack_one_at_a_time_without_stacking() {
    let mut app = make_app();
    let mobs: Vec<Entity> = (0..3)
        .map(|i| {
            hollow(
                &mut app,
                Vec3::new(i as f32 * 0.8 - 0.8, 0.0, 0.0),
                0.0,
                i + 1,
            )
        })
        .collect();
    let player = place_player(&mut app, Vec3::new(0.0, 0.0, -6.0));
    let mut attacked = HashSet::new();
    for _ in 0..60 * 20 {
        app.world_mut().get_mut::<Health>(player).unwrap().current = 1000.0;
        app.update();
        let attacking: Vec<Entity> = mobs
            .iter()
            .copied()
            .filter(|&m| matches!(state(&app, m), ActionState::Attack { .. }))
            .collect();
        assert!(attacking.len() <= 1);
        attacked.extend(attacking);
    }
    assert!(attacked.len() >= 2, "everyone should get a turn");
    for (i, a) in mobs.iter().enumerate() {
        for b in &mobs[i + 1..] {
            assert!(offset_of(&app, *a).distance(offset_of(&app, *b)) > 0.7);
        }
    }
}

#[test]
fn hollow_stops_at_a_ledge() {
    let mut app = make_app();
    // The site floor ends at x = +15; the player floats beyond it on a separate platform.
    block(
        &mut app,
        SITE + Vec3::new(22.0, -0.5, 0.0),
        Vec3::new(6.0, 1.0, 6.0),
    );
    let mob = hollow(
        &mut app,
        Vec3::new(11.0, 0.0, 0.0),
        -std::f32::consts::FRAC_PI_2,
        1,
    );
    place_player(&mut app, Vec3::new(20.5, 0.0, 0.0));
    step(&mut app, 180);
    assert_eq!(mode(&app, mob), MobMode::Chase);
    assert!(offset_of(&app, mob).x < 15.0);
    assert!(app.world().get::<GroundState>(mob).unwrap().grounded);
}

#[test]
fn hollows_never_interrupt_the_boss_fight() {
    let mut app = make_app();
    let mob = hollow(&mut app, Vec3::ZERO, 0.0, 1);
    *app.world_mut().resource_mut::<BossEncounter>() = BossEncounter::Active;
    place_player(&mut app, Vec3::new(0.0, 0.0, -3.0));
    step(&mut app, 60);
    assert_eq!(mode(&app, mob), MobMode::Idle);
}
