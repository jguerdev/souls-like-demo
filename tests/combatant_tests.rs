use std::collections::HashMap;

use ashbound::boss::BossVaelor;
use ashbound::build_headless_test_app;
use ashbound::combat::GameLayer;
use ashbound::combat::combatant::{CombatTraits, Combatant, CombatantKind, Faction};
use ashbound::combat::hitbox::{ActiveSwingTracker, HitAttemptMessage, HurtboxOf};
use ashbound::combat::state::{ActionState, AttackId, CombatConfig, MoveTable};
use ashbound::combat::vitals::{Health, Poise};
use ashbound::input::PlayerInputState;
use ashbound::player::Player;
use ashbound::telemetry::RunConfig;
use avian3d::prelude::*;
use bevy::prelude::*;

/// Builds a settled headless app with Vaelor's AI paused.
fn make_app() -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        ..default()
    });
    for _ in 0..3 {
        app.update();
    }
    let boss = single::<BossVaelor>(&mut app);
    let mut boss = app.world_mut().get_mut::<BossVaelor>(boss).unwrap();
    boss.decision_cooldown = 999.0;
    boss.walk_speed = 0.0;
    app
}

/// Returns the only entity carrying `C`.
fn single<C: Component>(app: &mut App) -> Entity {
    let mut q = app.world_mut().query_filtered::<Entity, With<C>>();
    q.single(app.world()).expect("exactly one entity")
}

/// Spawns a stationary minion with a hurtbox at `pos`.
fn spawn_minion(app: &mut App, name: &'static str, pos: Vec3, state: ActionState) -> Entity {
    let cfg = CombatConfig::default();
    let world = app.world_mut();
    let minion = world
        .spawn((
            Combatant::new(CombatantKind::Minion, name),
            CombatTraits {
                super_armor: false,
                riposte_on_poise_break: true,
                ..CombatTraits::boss(&cfg)
            },
            state,
            Health::new(300.0),
            Poise::new(20.0, 3.0),
            ActiveSwingTracker::default(),
            Transform::from_translation(pos),
        ))
        .id();
    world.spawn((
        HurtboxOf(minion),
        ChildOf(minion),
        Collider::capsule(0.46, 1.05),
        Sensor,
        CollisionLayers::new(GameLayer::EnemyHurtbox, LayerMask::ALL),
        Transform::IDENTITY,
    ));
    minion
}

/// Builds a hit attempt with fixed damage values.
fn hit(attacker: Entity, defender: Entity, poise_damage: f32) -> HitAttemptMessage {
    HitAttemptMessage {
        attacker,
        defender,
        move_id: AttackId::Light1,
        damage: 50.0,
        poise_damage,
        parryable: true,
        unblockable: false,
        hit_point: Vec3::ZERO,
        attack_dir: Vec3::NEG_Z,
    }
}

const STAGGERED: ActionState = ActionState::Staggered {
    remaining: 5.0,
    total: 5.0,
    riposte_vulnerable: true,
};

#[test]
fn factions_target_only_the_opposing_hurtboxes() {
    assert_eq!(CombatantKind::Player.faction(), Faction::Player);
    assert_eq!(CombatantKind::Boss.faction(), Faction::Enemy);
    assert_eq!(CombatantKind::Minion.faction(), Faction::Enemy);
    assert_eq!(
        Faction::Player.target_hurtbox_layer(),
        GameLayer::EnemyHurtbox
    );
    assert_eq!(
        Faction::Enemy.target_hurtbox_layer(),
        GameLayer::PlayerHurtbox
    );
}

#[test]
fn unarmored_minion_flinches_while_boss_super_armor_holds() {
    let mut app = make_app();
    let player = single::<Player>(&mut app);
    let boss = single::<BossVaelor>(&mut app);
    let minion = spawn_minion(
        &mut app,
        "Hollow",
        Vec3::new(8.0, 0.94, 8.0),
        ActionState::Locomotion,
    );

    app.world_mut().write_message(hit(player, minion, 1.0));
    app.world_mut().write_message(hit(player, boss, 1.0));
    app.update();

    assert!(matches!(
        app.world().get::<ActionState>(minion).unwrap(),
        ActionState::HitStun { .. }
    ));
    assert!(matches!(
        app.world().get::<ActionState>(boss).unwrap(),
        ActionState::Locomotion
    ));
}

#[test]
fn minion_poise_break_uses_its_own_traits() {
    let mut app = make_app();
    let player = single::<Player>(&mut app);
    let minion = spawn_minion(
        &mut app,
        "Hollow",
        Vec3::new(8.0, 0.94, 8.0),
        ActionState::Locomotion,
    );
    app.world_mut()
        .get_mut::<CombatTraits>(minion)
        .unwrap()
        .poise_stagger_s = 1.23;

    app.world_mut().write_message(hit(player, minion, 999.0));
    app.update();

    match *app.world().get::<ActionState>(minion).unwrap() {
        ActionState::Staggered {
            total,
            riposte_vulnerable,
            ..
        } => {
            assert!((total - 1.23).abs() < 1e-5);
            assert!(riposte_vulnerable);
        }
        ref other => panic!("expected stagger, got {other:?}"),
    }
}

#[test]
fn riposte_picks_the_nearest_vulnerable_enemy() {
    let mut app = make_app();
    let player = single::<Player>(&mut app);
    let pos = app.world().get::<Transform>(player).unwrap().translation;
    // Spawned far-first so query order alone would pick the wrong one. Both face the player.
    let facing_player = Quat::from_rotation_y(std::f32::consts::PI);
    let far = spawn_minion(&mut app, "Far", pos + Vec3::new(0.4, 0.0, -2.4), STAGGERED);
    let near = spawn_minion(
        &mut app,
        "Near",
        pos + Vec3::new(-0.2, 0.0, -1.6),
        STAGGERED,
    );
    for e in [far, near] {
        app.world_mut().get_mut::<Transform>(e).unwrap().rotation = facing_player;
    }

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .light_attack_just_pressed = true;
    app.update();

    match *app.world().get::<ActionState>(player).unwrap() {
        ActionState::Riposte { target, .. } => assert_eq!(target, near),
        ref other => panic!("expected riposte, got {other:?}"),
    }
}

#[test]
fn move_table_overrides_keep_defaults_for_missing_moves() {
    let defaults = MoveTable::default();
    let mut light = defaults.get(AttackId::Light1).clone();
    light.damage = 999.0;
    let merged = MoveTable::default().with_overrides(MoveTable {
        moves: HashMap::from([(AttackId::Light1, light)]),
    });

    assert_eq!(merged.get(AttackId::Light1).damage, 999.0);
    assert_eq!(
        merged.get(AttackId::Cleave1).damage,
        defaults.get(AttackId::Cleave1).damage
    );
}
