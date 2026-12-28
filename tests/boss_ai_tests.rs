use std::collections::{HashMap, HashSet};
use std::f32::consts::PI;

use ashbound::animation::boss_moves::{RigPose, evaluate_boss_attack_pose};
use ashbound::boss::ai::{
    boss_attack_motion, cooldown_for_boss_move, roll_boss_combo_followup, select_boss_move,
    signed_angle_deg_xz,
};
use ashbound::boss::{BOSS_SPAWN_POS, BOSS_SPAWN_YAW, BossVaelor, RematchRequestMessage};
use ashbound::build_headless_test_app;
use ashbound::combat::state::{
    ActionState, AttackId, BossCutsceneBeat, BossCutsceneBeatMessage, BossCutsceneState,
    CombatConfig, DamageMultiplier, HitboxShape, MoveTable, PHASE3_CUTSCENE_DURATION_S,
};
use ashbound::combat::vitals::{HealingFlask, Health};
use ashbound::combat::{
    CameraBasis, FlameIgnitionMessage, ParryStartedMessage, SwingReleaseMessage,
};
use ashbound::enemy::EnemyBody;
use ashbound::input::PlayerInputState;
use ashbound::player::{PLAYER_SPAWN_POS, Player, PlayerLocomotion};
use ashbound::telemetry::RunConfig;
use bevy::prelude::*;

/// Builds a headless test app and runs two warm-up updates so boss/player entities and colliders settle.
fn make_boss_test_app() -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        combat_trace: true,
        ..default()
    });
    app.update();
    app.update();
    app
}

/// Advances the headless app by `n` fixed-timestep update ticks.
fn step_ticks(app: &mut App, n: usize) {
    for _ in 0..n {
        app.update();
    }
}

/// Verifies Vaelor's utility selector across distance bands, flank angles, Phase 2 unlocks, and cooldowns.
#[test]
fn boss_ai_selects_appropriate_moves_by_distance_angle_phase_and_cooldowns() {
    let mut rng = 0x1234_5678_9ABC_DEF0_u64;
    let empty_cds = HashMap::new();

    let far_dec =
        select_boss_move(9.0, 0.0, 1, &empty_cds, None, &mut rng).expect("should pick gap closer");
    assert_eq!(far_dec.chosen, AttackId::LungingThrust);

    let mut cds = HashMap::new();
    for id in AttackId::all_boss_moves() {
        if id != AttackId::BackstepSweep {
            cds.insert(id, 2.0);
        }
    }
    let flank_dec =
        select_boss_move(2.5, 120.0, 1, &cds, None, &mut rng).expect("should punish rear hug");
    assert_eq!(flank_dec.chosen, AttackId::BackstepSweep);

    let p1_far = select_boss_move(13.2, 0.0, 1, &empty_cds, None, &mut rng);
    assert!(p1_far.is_none(), "Phase 1 has no move at 13.2m");

    let p2_far = select_boss_move(13.2, 0.0, 2, &empty_cds, None, &mut rng)
        .expect("Phase 2 unlocks AshJumpSlam up to 14m");
    assert_eq!(p2_far.chosen, AttackId::AshJumpSlam);

    assert!(cooldown_for_boss_move(AttackId::AshJumpSlam) > 5.0);
    assert!(signed_angle_deg_xz(Vec3::NEG_Z, Vec3::X).abs() > 80.0);
}

/// Verifies Vaelor stops rotating toward the player once `OverheadSlam` passes its `1.01s` tracking cutoff.
#[test]
fn boss_tracking_locks_before_active_frames_so_side_rolls_are_fair() {
    let mut app = make_boss_test_app();
    let boss_e = app
        .world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap();
    let player_e = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();

    app.world_mut()
        .get_mut::<Transform>(boss_e)
        .unwrap()
        .translation = Vec3::new(0.0, 1.38, 0.0);
    app.world_mut()
        .get_mut::<EnemyBody>(boss_e)
        .unwrap()
        .facing_yaw = PI;
    app.world_mut()
        .get_mut::<Transform>(player_e)
        .unwrap()
        .translation = Vec3::new(0.0, 0.94, 3.0);

    *app.world_mut().get_mut::<ActionState>(boss_e).unwrap() = ActionState::Attack {
        move_id: AttackId::OverheadSlam,
        elapsed: 1.05,
        lunge_dir: Vec3::Z,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    };

    app.world_mut()
        .get_mut::<Transform>(player_e)
        .unwrap()
        .translation = Vec3::new(4.0, 0.94, 0.0);
    let yaw_before = app.world().get::<EnemyBody>(boss_e).unwrap().facing_yaw;

    step_ticks(&mut app, 6);
    let yaw_after = app.world().get::<EnemyBody>(boss_e).unwrap().facing_yaw;
    assert!(
        (yaw_after - yaw_before).abs() < 1e-4,
        "boss yaw must remain locked after tracking cutoff (before={yaw_before}, after={yaw_after})"
    );
}

/// Verifies dropping Vaelor to <= 50% HP triggers Phase 2 (`1.15x` damage, armored roar) and chains into `AshJumpSlam`.
#[test]
fn boss_phase2_triggers_at_50_percent_hp_and_chains_into_ash_jump_slam() {
    let mut app = make_boss_test_app();
    let boss_e = app
        .world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap();

    app.world_mut().get_mut::<Health>(boss_e).unwrap().current = 1250.0;
    step_ticks(&mut app, 2);

    assert_eq!(app.world().get::<BossVaelor>(boss_e).unwrap().phase, 2);
    assert!((app.world().get::<DamageMultiplier>(boss_e).unwrap().0 - 1.15).abs() < 1e-4);
    assert!(matches!(
        app.world().get::<ActionState>(boss_e).unwrap(),
        ActionState::PhaseTransition { .. }
    ));

    step_ticks(&mut app, 88);
    let st = app.world().get::<ActionState>(boss_e).unwrap();
    assert!(
        matches!(
            st,
            ActionState::Attack {
                move_id: AttackId::AshJumpSlam,
                ..
            }
        ),
        "expected immediate AshJumpSlam after Phase 2 roar, got {st:?}"
    );
}

/// Verifies [`RematchRequestMessage`] resets both combatants' HP, flasks, phase, multiplier, state, and spawn transforms.
#[test]
fn rematch_reset_restores_player_and_vaelor_cleanly() {
    let mut app = make_boss_test_app();
    let boss_e = app
        .world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap();
    let player_e = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();

    app.world_mut().get_mut::<Health>(player_e).unwrap().current = 0.0;
    app.world_mut()
        .get_mut::<HealingFlask>(player_e)
        .unwrap()
        .charges = 1;
    *app.world_mut().get_mut::<ActionState>(player_e).unwrap() = ActionState::Dead { elapsed: 2.0 };

    app.world_mut()
        .get_mut::<Transform>(boss_e)
        .unwrap()
        .translation = Vec3::new(10.0, 1.38, 8.0);
    app.world_mut().get_mut::<Health>(boss_e).unwrap().current = 400.0;
    app.world_mut().get_mut::<BossVaelor>(boss_e).unwrap().phase = 2;
    app.world_mut()
        .get_mut::<DamageMultiplier>(boss_e)
        .unwrap()
        .0 = 1.15;

    app.world_mut()
        .resource_mut::<Messages<RematchRequestMessage>>()
        .write(RematchRequestMessage);
    step_ticks(&mut app, 1);

    assert_eq!(app.world().get::<Health>(player_e).unwrap().current, 1000.0);
    assert_eq!(
        app.world().get::<HealingFlask>(player_e).unwrap().charges,
        5
    );
    assert_eq!(
        app.world()
            .get::<HealingFlask>(player_e)
            .unwrap()
            .max_charges,
        5
    );

    // Also verify rematch after depleting ALL 5 flasks (0 charges) while boss died still refills to 5
    app.world_mut()
        .get_mut::<HealingFlask>(player_e)
        .unwrap()
        .charges = 0;
    *app.world_mut().get_mut::<ActionState>(boss_e).unwrap() = ActionState::Dead { elapsed: 1.0 };
    app.world_mut()
        .resource_mut::<Messages<RematchRequestMessage>>()
        .write(RematchRequestMessage);
    step_ticks(&mut app, 1);
    assert_eq!(
        app.world().get::<HealingFlask>(player_e).unwrap().charges,
        5,
        "rematch after 0 charges must always start fresh attempt with 5 charges"
    );
    assert!(matches!(
        app.world().get::<ActionState>(player_e).unwrap(),
        ActionState::Locomotion
    ));
    assert!(
        (app.world().get::<Transform>(player_e).unwrap().translation - PLAYER_SPAWN_POS).length()
            < 0.15
    );

    assert_eq!(app.world().get::<Health>(boss_e).unwrap().current, 2600.0);
    assert_eq!(app.world().get::<BossVaelor>(boss_e).unwrap().phase, 1);
    assert!((app.world().get::<DamageMultiplier>(boss_e).unwrap().0 - 1.0).abs() < 1e-4);
    assert!(
        (app.world().get::<Transform>(boss_e).unwrap().translation - BOSS_SPAWN_POS).length()
            < 0.15
    );
}

/// Verifies all boss moves have readable Souls-like wind-ups (`>= 0.70s`) and that `ParryStartedMessage`
/// fires immediately on parry start while `SwingReleaseMessage` waits for active frames.
#[test]
fn boss_moves_have_readable_windups_and_parry_release_cues_align() {
    let moves = MoveTable::load_or_default("assets/config/moves.ron");
    let default_moves = MoveTable::default();
    assert_eq!(AttackId::all_boss_moves().len(), 18);
    for id in AttackId::all_boss_moves() {
        assert!(id.is_boss_move(), "{} must be a boss move", id.as_str());
        let def = moves.get(id);
        let ddef = default_moves.get(id);
        assert!(
            def.active_start >= 0.70,
            "{} active_start should be >= 0.70s for Souls reactivity, got {}",
            id.as_str(),
            def.active_start
        );
        assert!(
            def.active_end > def.active_start && def.total_duration > def.active_end,
            "{} frame windows must be strictly ordered",
            id.as_str()
        );
        assert!(
            (def.total_duration - ddef.total_duration).abs() < 1e-4
                && def.unblockable == ddef.unblockable
                && def.hitbox_shape == ddef.hitbox_shape,
            "{} RON and default frame/hitbox/unblockable definitions must stay synchronized",
            id.as_str()
        );
    }

    let mut app = make_boss_test_app();
    let boss_e = app
        .world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap();
    app.world_mut()
        .get_mut::<BossVaelor>(boss_e)
        .unwrap()
        .decision_cooldown = 999.0;

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .parry_just_pressed = true;
    step_ticks(&mut app, 1);
    let parry_msgs = app
        .world()
        .resource::<Messages<ParryStartedMessage>>()
        .len();
    assert_eq!(
        parry_msgs, 1,
        "starting a parry must emit ParryStartedMessage"
    );

    step_ticks(&mut app, 40);
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .heavy_attack_just_pressed = true;
    step_ticks(&mut app, 2);
    let early_releases = app
        .world()
        .resource::<Messages<SwingReleaseMessage>>()
        .len();
    assert_eq!(
        early_releases, 0,
        "SwingReleaseMessage must not fire during early Heavy1 wind-up"
    );

    let mut saw_release = false;
    for _ in 0..35 {
        step_ticks(&mut app, 1);
        if !app
            .world()
            .resource::<Messages<SwingReleaseMessage>>()
            .is_empty()
        {
            saw_release = true;
            break;
        }
    }
    assert!(
        saw_release,
        "SwingReleaseMessage must fire when Heavy1 enters its active window"
    );
}

/// Verifies every single one of Vaelor's 14 boss moves (including the 2 flame-charged specials)
/// is reachable by AI selection / combo chains.
#[test]
fn all_fourteen_boss_moves_are_reachable_by_ai_and_chains() {
    let mut rng = 0x5EED_CAFE_BABE_1234_u64;
    let empty_cds = HashMap::new();
    let mut seen: HashSet<AttackId> = HashSet::new();

    for phase in [1_u8, 2_u8, 3_u8] {
        for dist in [1.8_f32, 2.6, 3.6, 4.4, 5.8, 6.8, 9.0, 12.2] {
            for angle in [0.0_f32, 115.0] {
                for _ in 0..80 {
                    if let Some(dec) =
                        select_boss_move(dist, angle, phase, &empty_cds, None, &mut rng)
                    {
                        seen.insert(dec.chosen);
                        if let Some(chain) =
                            roll_boss_combo_followup(dec.chosen, dist, phase, &mut rng)
                        {
                            seen.insert(chain);
                        }
                    }
                }
            }
        }
    }

    for id in AttackId::all_boss_moves() {
        assert!(
            seen.contains(&id),
            "Boss move {} was never chosen or chained across AI sampling",
            id.as_str()
        );
    }
}

/// Verifies Vaelor's expanded 4+ distinct multi-step combo routes and differentiated hitbox shapes
/// across thrust, wide-arc cleave, tight pommel bash, narrow vertical slam, and 360° spin families.
#[test]
fn expanded_boss_combo_routes_and_unique_hitbox_shapes_are_wired() {
    let moves = MoveTable::default();
    assert_eq!(
        moves.get(AttackId::LungingThrust).hitbox_shape,
        HitboxShape::ForwardCapsule
    );
    assert_eq!(
        moves.get(AttackId::Cleave1).hitbox_shape,
        HitboxShape::WideArc
    );
    assert_eq!(
        moves.get(AttackId::CinderChargeSlash).hitbox_shape,
        HitboxShape::WideArc
    );
    assert_eq!(
        moves.get(AttackId::PommelBash).hitbox_shape,
        HitboxShape::TightBox
    );
    assert_eq!(
        moves.get(AttackId::OverheadSlam).hitbox_shape,
        HitboxShape::VerticalCleave
    );
    assert_eq!(
        moves.get(AttackId::InfernoExecutionSlam).hitbox_shape,
        HitboxShape::VerticalCleave
    );
    assert_eq!(
        moves.get(AttackId::BackstepSweep).hitbox_shape,
        HitboxShape::PerimeterSpin
    );
    assert_eq!(
        moves.get(AttackId::WhirlwindTempest).hitbox_shape,
        HitboxShape::PerimeterSpin
    );

    let mut rng = 0xC0AB_0001_CAFE_5555_u64;
    let sample_followups =
        |start: AttackId, dist: f32, phase: u8, rng: &mut u64| -> HashSet<AttackId> {
            let mut out = HashSet::new();
            for _ in 0..150 {
                if let Some(next) = roll_boss_combo_followup(start, dist, phase, rng) {
                    out.insert(next);
                }
            }
            out
        };

    // Route 1: Warden's Triple Cleave (`Cleave1 -> Cleave2 -> ExecutionerUppercut | OverheadSlam`)
    let from_c1 = sample_followups(AttackId::Cleave1, 3.2, 1, &mut rng);
    assert!(from_c1.contains(&AttackId::Cleave2));
    assert!(from_c1.contains(&AttackId::BackstepSweep));
    let from_c2_p1 = sample_followups(AttackId::Cleave2, 3.5, 1, &mut rng);
    assert!(from_c2_p1.contains(&AttackId::ExecutionerUppercut));
    assert!(from_c2_p1.contains(&AttackId::OverheadSlam));

    // Route 2: Close-Quarters Crush (`PommelBash -> Cleave1 -> BackstepSweep`)
    let from_pommel = sample_followups(AttackId::PommelBash, 2.8, 1, &mut rng);
    assert!(from_pommel.contains(&AttackId::Cleave1));

    // Route 3: Flank-Pursuit (`SidestepSlash -> LungingThrust` at roll-away range & `Cleave2` close)
    let from_side_far = sample_followups(AttackId::SidestepSlash, 5.8, 1, &mut rng);
    assert!(from_side_far.contains(&AttackId::LungingThrust));
    let from_side_close = sample_followups(AttackId::SidestepSlash, 3.0, 1, &mut rng);
    assert!(from_side_close.contains(&AttackId::Cleave2));

    // Route 4: Phase 2 Relentless Tempest / Flame-Breaker Mix-up
    let from_c2_p2 = sample_followups(AttackId::Cleave2, 4.0, 2, &mut rng);
    assert!(from_c2_p2.contains(&AttackId::WhirlwindTempest));
    assert!(from_c2_p2.contains(&AttackId::CinderChargeSlash));
    assert!(from_c2_p2.contains(&AttackId::InfernoExecutionSlam));
}

/// Verifies both flame-charged special attacks spike blade & ember emissives right before
/// `active_start` and emit `FlameIgnitionMessage` in FixedUpdate prior to `SwingReleaseMessage`.
#[test]
fn flame_specials_ignite_blade_emissive_and_emit_ignition_message_before_strike() {
    let moves = MoveTable::default();
    for special in [AttackId::CinderChargeSlash, AttackId::InfernoExecutionSlam] {
        let def = moves.get(special);
        let ignite_t = special
            .flame_ignition_time(def)
            .expect("flame special must define an ignition time");
        assert!(
            ignite_t < def.active_start && (def.active_start - ignite_t) >= 0.35,
            "{} must ignite ~0.35..0.45s before active_start",
            special.as_str()
        );

        let pre_ignite = evaluate_boss_attack_pose(special, ignite_t * 0.45, def, 1, 1.0);
        let post_ignite = evaluate_boss_attack_pose(special, ignite_t + 0.08, def, 1, 1.0);
        assert!(
            post_ignite.ember_emissive.red > pre_ignite.ember_emissive.red * 3.5,
            "{} ember emissive must burst dramatically on ignition ({} -> {})",
            special.as_str(),
            pre_ignite.ember_emissive.red,
            post_ignite.ember_emissive.red
        );
        assert!(
            post_ignite.weapon_emissive.red > pre_ignite.weapon_emissive.red * 5.0
                && post_ignite.weapon_emissive.red > 10.0,
            "{} whole greatsword blade must burst into bright fire on ignition ({} -> {})",
            special.as_str(),
            pre_ignite.weapon_emissive.red,
            post_ignite.weapon_emissive.red
        );

        let mut app = make_boss_test_app();
        let boss_e = app
            .world_mut()
            .query_filtered::<Entity, With<BossVaelor>>()
            .single(app.world())
            .unwrap();
        *app.world_mut().get_mut::<ActionState>(boss_e).unwrap() = ActionState::Attack {
            move_id: special,
            elapsed: 0.0,
            lunge_dir: Vec3::Z,
            hitbox_opened: false,
            hitbox_closed: false,
            combo_chained: false,
        };
        app.world_mut()
            .get_mut::<BossVaelor>(boss_e)
            .unwrap()
            .flame_ignited = false;

        let mut ignite_tick: Option<usize> = None;
        let mut release_tick: Option<usize> = None;
        for step in 1..=105 {
            step_ticks(&mut app, 1);
            if ignite_tick.is_none()
                && !app
                    .world()
                    .resource::<Messages<FlameIgnitionMessage>>()
                    .is_empty()
            {
                ignite_tick = Some(step);
            }
            if release_tick.is_none()
                && !app
                    .world()
                    .resource::<Messages<SwingReleaseMessage>>()
                    .is_empty()
            {
                release_tick = Some(step);
            }
        }
        let it = ignite_tick.expect("FlameIgnitionMessage must fire during flame special wind-up");
        let rt = release_tick.expect("SwingReleaseMessage must fire when flame special strikes");
        assert!(
            it + 18 < rt,
            "{} ignition (tick {it}) must warn clearly before strike release (tick {rt})",
            special.as_str()
        );
    }
}

/// Verifies all 14 boss moves have distinct wind-up and strike animation poses that meaningfully
/// depart from neutral guard stance (including unique wrist/weapon orientation and full-body motion).
#[test]
fn all_fourteen_boss_moves_have_distinct_windup_and_strike_animations() {
    let moves = MoveTable::default();
    let guard = RigPose::vaelor_guard();
    let all = AttackId::all_boss_moves();
    let mut signatures: Vec<(AttackId, RigPose, RigPose)> = Vec::with_capacity(all.len());

    for id in all {
        let def = moves.get(id);
        let windup_t = def.active_start * 0.85;
        let active_t = (def.active_start + def.active_end) * 0.5;
        let windup_pose = evaluate_boss_attack_pose(id, windup_t, def, 1, 1.0).pose;
        let active_pose = evaluate_boss_attack_pose(id, active_t, def, 1, 1.0).pose;

        assert!(
            windup_pose.pose_distance(&guard) >= 1.2,
            "{} wind-up pose must clearly depart from guard stance",
            id.as_str()
        );
        assert!(
            active_pose.pose_distance(&guard) >= 1.8,
            "{} active pose must clearly depart from guard stance",
            id.as_str()
        );
        signatures.push((id, windup_pose, active_pose));
    }

    for i in 0..signatures.len() {
        for j in (i + 1)..signatures.len() {
            let (id_a, w_a, s_a) = signatures[i];
            let (id_b, w_b, s_b) = signatures[j];
            let diff = w_a.pose_distance(&w_b) + s_a.pose_distance(&s_b);
            assert!(
                diff >= 0.85,
                "Moves {} and {} animations are too similar (diff={diff:.2})",
                id_a.as_str(),
                id_b.as_str()
            );
        }
    }
}

/// Verifies Vaelor's multi-phase attack movement produces genuine lateral glides, backward feints
/// into forward rocket lunges, launching hops, and non-trivial body motion on every boss move.
#[test]
fn boss_moves_produce_authentic_multiphase_windup_and_strike_movement() {
    let moves = MoveTable::default();
    let fwd = Vec3::Z;

    // Every boss move must actually move Vaelor meaningfully during execution.
    for id in AttackId::all_boss_moves() {
        let def = moves.get(id);
        let mut peak_speed = 0.0_f32;
        let steps = (def.total_duration * 60.0) as usize;
        for step in 0..=steps {
            let t = step as f32 / 60.0;
            let m = boss_attack_motion(id, t, fwd, 1.0);
            peak_speed = peak_speed.max(m.velocity_xz.length());
        }
        assert!(
            peak_speed >= 3.5,
            "{} should move the boss noticeably (peak_speed={peak_speed:.2})",
            id.as_str()
        );
    }

    // SidestepSlash must glide laterally during wind-up and cut forward during strike.
    let side_wind = boss_attack_motion(AttackId::SidestepSlash, 0.35, fwd, 1.0);
    assert!(
        side_wind.velocity_xz.x.abs() > 5.0,
        "SidestepSlash must glide sideways during wind-up, got {:?}",
        side_wind.velocity_xz
    );
    assert!(side_wind.vertical_offset > 0.10);

    // FeintBackhopThrust must hop backward/upward first, pause, then surge forward hard.
    let feint_hop = boss_attack_motion(AttackId::FeintBackhopThrust, 0.27, fwd, 1.0);
    let feint_pause = boss_attack_motion(AttackId::FeintBackhopThrust, 0.65, fwd, 1.0);
    let feint_lunge = boss_attack_motion(AttackId::FeintBackhopThrust, 1.14, fwd, 1.0);
    assert!(
        feint_hop.velocity_xz.z < -4.0 && feint_hop.vertical_offset > 0.35,
        "FeintBackhopThrust must hop backward and upward first"
    );
    assert!(
        feint_pause.velocity_xz.length() < 0.05,
        "FeintBackhopThrust must pause taut before rebounding"
    );
    assert!(
        feint_lunge.velocity_xz.z > 10.0,
        "FeintBackhopThrust must blast forward on rebound lunge"
    );

    // Headless ECS verification: SidestepSlash physically displaces Vaelor sideways in the world.
    let mut app = make_boss_test_app();
    let boss_e = app
        .world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap();
    let player_e = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();
    app.world_mut()
        .get_mut::<Transform>(boss_e)
        .unwrap()
        .translation = Vec3::new(0.0, 1.38, 0.0);
    app.world_mut()
        .get_mut::<EnemyBody>(boss_e)
        .unwrap()
        .facing_yaw = PI;
    app.world_mut()
        .get_mut::<BossVaelor>(boss_e)
        .unwrap()
        .attack_strafe_dir = 1.0;
    app.world_mut()
        .get_mut::<Transform>(player_e)
        .unwrap()
        .translation = Vec3::new(0.0, 0.94, 5.5);
    *app.world_mut().get_mut::<ActionState>(boss_e).unwrap() = ActionState::Attack {
        move_id: AttackId::SidestepSlash,
        elapsed: 0.0,
        lunge_dir: Vec3::Z,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    };

    step_ticks(&mut app, 36); // 0.60s into lateral glide
    let pos_after = app.world().get::<Transform>(boss_e).unwrap().translation;
    assert!(
        pos_after.x.abs() > 1.8,
        "SidestepSlash must physically move Vaelor sideways in FixedUpdate (x={:.2})",
        pos_after.x
    );
}

/// Verifies `EarthshakerSweep` uses its `1.2..5.8m` ground shockwave ring: hits inside `4.8m`
/// and cleanly misses targets outside `7.2m`.
#[test]
fn earthshaker_sweep_shockwave_hits_within_ring_and_misses_outside() {
    for (dist_z, expect_hit) in [(4.5_f32, true), (7.5_f32, false)] {
        let mut app = make_boss_test_app();
        let boss_e = app
            .world_mut()
            .query_filtered::<Entity, With<BossVaelor>>()
            .single(app.world())
            .unwrap();
        let player_e = app
            .world_mut()
            .query_filtered::<Entity, With<Player>>()
            .single(app.world())
            .unwrap();

        app.world_mut()
            .get_mut::<Transform>(boss_e)
            .unwrap()
            .translation = Vec3::new(0.0, 1.38, 0.0);
        app.world_mut()
            .get_mut::<EnemyBody>(boss_e)
            .unwrap()
            .facing_yaw = PI;
        app.world_mut()
            .get_mut::<Transform>(player_e)
            .unwrap()
            .translation = Vec3::new(0.0, 0.94, dist_z);
        *app.world_mut().get_mut::<ActionState>(boss_e).unwrap() = ActionState::Attack {
            move_id: AttackId::EarthshakerSweep,
            elapsed: 1.26,
            lunge_dir: Vec3::Z,
            hitbox_opened: false,
            hitbox_closed: false,
            combo_chained: false,
        };

        let hp_before = app.world().get::<Health>(player_e).unwrap().current;
        step_ticks(&mut app, 22);
        let hp_after = app.world().get::<Health>(player_e).unwrap().current;

        if expect_hit {
            assert!(
                hp_after < hp_before,
                "EarthshakerSweep must hit player at {dist_z}m (hp {hp_before} -> {hp_after})"
            );
        } else {
            assert_eq!(
                hp_after, hp_before,
                "EarthshakerSweep must not hit player outside its 5.8m ring at {dist_z}m"
            );
        }
    }
}

/// Verifies the 3-stage player chest-stab Riposte animation and synchronized boss `Riposted`
/// chest-impale arch/slump/recoil reaction evaluate cleanly with distinct non-degenerate poses.
#[test]
fn riposte_chest_stab_and_boss_impaled_poses_progress_cleanly() {
    use ashbound::animation::evaluate_combatant_pose;
    use ashbound::combat::state::CombatConfig;

    let cfg = CombatConfig::default();
    let moves = MoveTable::default();
    let dummy_target = Entity::from_bits(1);

    // Player 3 stages: Chamber (0.15) -> Deep Chest Plunge (0.45) -> Wrench-Out (0.72)
    let p_chamber = evaluate_combatant_pose(
        0.0,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Riposte {
            elapsed: cfg.riposte_total_s * 0.16,
            target: dummy_target,
            impact_applied: false,
            pullout_emitted: false,
            align_target: Vec3::ZERO,
        },
        None,
        &cfg,
        &moves,
    );
    let p_plunge = evaluate_combatant_pose(
        0.0,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Riposte {
            elapsed: cfg.riposte_total_s * 0.44,
            target: dummy_target,
            impact_applied: true,
            pullout_emitted: false,
            align_target: Vec3::ZERO,
        },
        None,
        &cfg,
        &moves,
    );
    let p_pullout = evaluate_combatant_pose(
        0.0,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Riposte {
            elapsed: cfg.riposte_total_s * 0.74,
            target: dummy_target,
            impact_applied: true,
            pullout_emitted: true,
            align_target: Vec3::ZERO,
        },
        None,
        &cfg,
        &moves,
    );
    assert!(
        p_plunge.root_offset.z < p_chamber.root_offset.z - 0.25,
        "Plunge must drive forward (-Z) relative to chamber"
    );
    assert!(
        p_pullout.root_offset.z > p_plunge.root_offset.z + 0.25,
        "Wrench-out must recoil backward (+Z) relative to deep plunge"
    );
    assert!(
        p_plunge
            .right_arm_rot
            .angle_between(p_chamber.right_arm_rot)
            > 0.6
    );

    // Boss synchronized chest-impale reaction: Kneel (0.15) -> Arch back (0.42) -> Slump (0.58)
    let b_kneel = evaluate_combatant_pose(
        0.0,
        true,
        1,
        1.0,
        0.0,
        &ActionState::Riposted {
            elapsed: cfg.riposte_total_s * 0.15,
            duration: cfg.riposte_total_s,
            impact_received: false,
        },
        None,
        &cfg,
        &moves,
    );
    let b_arch = evaluate_combatant_pose(
        0.0,
        true,
        1,
        1.0,
        0.0,
        &ActionState::Riposted {
            elapsed: cfg.riposte_total_s * 0.42,
            duration: cfg.riposte_total_s,
            impact_received: true,
        },
        None,
        &cfg,
        &moves,
    );
    let b_slump = evaluate_combatant_pose(
        0.0,
        true,
        1,
        1.0,
        0.0,
        &ActionState::Riposted {
            elapsed: cfg.riposte_total_s * 0.60,
            duration: cfg.riposte_total_s,
            impact_received: true,
        },
        None,
        &cfg,
        &moves,
    );
    assert!(
        b_arch.torso_rot.angle_between(b_kneel.torso_rot) > 0.7,
        "Boss torso must violently arch backward upon chest impale"
    );
    assert!(
        b_slump.torso_rot.angle_between(b_arch.torso_rot) > 0.5,
        "Boss torso must slump forward while impaled after initial arch"
    );
}

/// Verifies Phase 3 Transformation Cutscene triggers cleanly at <= 35% HP, waits for any active
/// `Riposted` animation, resets Vaelor & Player to their initial arena positions while clearing
/// lock-on, progresses through all extended 18.2s beats into `phase == 3` (`1.25x` damage), and
/// resets cleanly back to Phase 1 on rematch.
#[test]
fn boss_phase3_cutscene_triggers_at_35_percent_completes_all_beats_and_resets_on_rematch() {
    const {
        assert!(PHASE3_CUTSCENE_DURATION_S >= 17.0);
    }

    // 1. Direct Phase 1 -> Phase 3 transition at <= 35% HP (waits for Riposted first!)
    let mut app = make_boss_test_app();
    let boss_e = app
        .world_mut()
        .query_filtered::<Entity, With<BossVaelor>>()
        .single(app.world())
        .unwrap();
    let player_e = app
        .world_mut()
        .query_filtered::<Entity, With<Player>>()
        .single(app.world())
        .unwrap();

    // Displace both Vaelor and Player far from spawn + engage lock-on to verify exact arena-reset
    app.world_mut()
        .get_mut::<Transform>(boss_e)
        .unwrap()
        .translation = Vec3::new(7.5, 1.38, 3.2);
    app.world_mut()
        .get_mut::<EnemyBody>(boss_e)
        .unwrap()
        .facing_yaw = 0.85;
    app.world_mut()
        .get_mut::<Transform>(player_e)
        .unwrap()
        .translation = Vec3::new(-6.4, 0.94, -1.5);
    app.world_mut()
        .get_mut::<PlayerLocomotion>(player_e)
        .unwrap()
        .facing_yaw = 1.4;
    app.world_mut().resource_mut::<CameraBasis>().locked_target = Some(boss_e);

    // Put Vaelor in Riposted at 30% HP -> must NOT clip out of Riposted into cutscene early
    app.world_mut().get_mut::<Health>(boss_e).unwrap().current = 2600.0 * 0.30;
    *app.world_mut().get_mut::<ActionState>(boss_e).unwrap() = ActionState::Riposted {
        elapsed: 0.2,
        duration: 0.6,
        impact_received: true,
    };
    step_ticks(&mut app, 4);
    assert!(
        matches!(
            app.world().get::<ActionState>(boss_e).unwrap(),
            ActionState::Riposted { .. }
        ),
        "Phase 3 cutscene must wait for active Riposted animation to finish first"
    );
    assert_eq!(app.world().get::<BossVaelor>(boss_e).unwrap().phase, 1);

    // Finish remaining Riposted duration -> Phase 3 cutscene triggers immediately!
    step_ticks(&mut app, 30);
    assert_eq!(app.world().get::<BossVaelor>(boss_e).unwrap().phase, 3);
    assert!((app.world().get::<DamageMultiplier>(boss_e).unwrap().0 - 1.25).abs() < 1e-4);
    assert!(
        matches!(
            app.world().get::<ActionState>(boss_e).unwrap(),
            ActionState::Phase3Cutscene { .. }
        ),
        "Vaelor must enter ActionState::Phase3Cutscene at <= 35% HP"
    );
    assert!(app.world().resource::<BossCutsceneState>().active);

    // Verify exact arena-reset teleport + yaw alignment + lock-on clear on cutscene start
    let boss_pos = app.world().get::<Transform>(boss_e).unwrap().translation;
    let boss_yaw = app.world().get::<EnemyBody>(boss_e).unwrap().facing_yaw;
    let player_pos = app.world().get::<Transform>(player_e).unwrap().translation;
    let player_yaw = app
        .world()
        .get::<PlayerLocomotion>(player_e)
        .unwrap()
        .facing_yaw;
    assert!(
        (boss_pos - BOSS_SPAWN_POS).length() < 0.05,
        "Vaelor must reset to BOSS_SPAWN_POS on Phase 3 cutscene start, got {boss_pos:?}"
    );
    assert!(
        (boss_yaw - BOSS_SPAWN_YAW).abs() < 1e-3,
        "Vaelor must face straight toward the player/arena front (BOSS_SPAWN_YAW={BOSS_SPAWN_YAW:.3}), got {boss_yaw:.3}"
    );
    assert!(
        (player_pos - PLAYER_SPAWN_POS).length() < 0.05,
        "Player must teleport to PLAYER_SPAWN_POS on Phase 3 cutscene start, got {player_pos:?}"
    );
    assert!(
        player_yaw.abs() < 1e-3,
        "Player must face Vaelor (yaw=0.0) at PLAYER_SPAWN_POS, got {player_yaw:.3}"
    );
    assert!(
        app.world()
            .resource::<CameraBasis>()
            .locked_target
            .is_none(),
        "CameraBasis.locked_target must be cleared when Phase 3 cutscene begins"
    );

    // Step through the entire extended ~12.8s cutscene and verify every beat fires
    let total_ticks = (PHASE3_CUTSCENE_DURATION_S * 60.0).ceil() as usize + 24;
    let mut order: Vec<BossCutsceneBeat> = vec![BossCutsceneBeat::KneelDialogue];
    let mut seen_planted_true = false;
    let mut planted_false_after_true = false;
    let mut ignited_before_pull = false;
    let mut ignited_during_pull = false;
    for _ in 0..total_ticks {
        step_ticks(&mut app, 1);
        let msgs = app.world().resource::<Messages<BossCutsceneBeatMessage>>();
        let mut cursor = msgs.get_cursor();
        for ev in cursor.read(msgs) {
            if !order.contains(&ev.beat) {
                order.push(ev.beat);
            }
        }
        let cs = app.world().resource::<BossCutsceneState>();
        if cs.sword_planted {
            seen_planted_true = true;
        } else if seen_planted_true {
            planted_false_after_true = true;
        }
        let beat = cs.current_beat;
        if cs.sword_ignited {
            if !order.contains(&BossCutsceneBeat::SwordPullAndIgnite) {
                ignited_before_pull = true;
            }
            if beat == Some(BossCutsceneBeat::SwordPullAndIgnite) {
                ignited_during_pull = true;
            }
        }
        if cs.sword_planted {
            assert!(
                !cs.sword_ignited,
                "sword cannot be both planted and ignited"
            );
        }
    }

    assert_eq!(
        order,
        vec![
            BossCutsceneBeat::KneelDialogue,
            BossCutsceneBeat::SwordPlant,
            BossCutsceneBeat::RipLeftPauldron,
            BossCutsceneBeat::RipRightPauldron,
            BossCutsceneBeat::RipCuirass,
            BossCutsceneBeat::MuscularAscension,
            BossCutsceneBeat::SwordPullAndIgnite,
            BossCutsceneBeat::CameraReturn,
            BossCutsceneBeat::Finished,
        ],
        "all 9 cutscene beats must fire in order"
    );
    assert!(
        seen_planted_true,
        "sword_planted must flip true after SwordPlant impact"
    );
    assert!(
        planted_false_after_true,
        "sword_planted must flip back to false at the SwordPullAndIgnite extraction"
    );
    assert!(
        !ignited_before_pull,
        "sword must not ignite before SwordPullAndIgnite"
    );
    assert!(
        ignited_during_pull,
        "sword_ignited must flip true during SwordPullAndIgnite"
    );

    let cs = app.world().resource::<BossCutsceneState>();
    assert!(!cs.active, "Cutscene must deactivate once finished");
    assert!(cs.left_pauldron_ripped && cs.right_pauldron_ripped && cs.cuirass_ripped);
    assert!(cs.phase3_form_active);
    assert!(
        cs.sword_ignited && !cs.sword_planted,
        "sword stays ignited for all of Phase 3"
    );
    assert!((cs.boss_scale_factor - 1.16).abs() < 1e-3);
    assert_eq!(app.world().get::<BossVaelor>(boss_e).unwrap().phase, 3);

    // Rematch must cleanly restore Vaelor to Phase 1, normal scale, intact armor & inactive cutscene
    app.world_mut()
        .resource_mut::<Messages<RematchRequestMessage>>()
        .write(RematchRequestMessage);
    step_ticks(&mut app, 2);
    let cs_after = app.world().resource::<BossCutsceneState>();
    assert!(!cs_after.active);
    assert!(!cs_after.left_pauldron_ripped);
    assert!(!cs_after.right_pauldron_ripped);
    assert!(!cs_after.cuirass_ripped);
    assert!(!cs_after.phase3_form_active);
    assert!(!cs_after.sword_planted && !cs_after.sword_ignited);
    assert!((cs_after.boss_scale_factor - 1.0).abs() < 1e-4);
    assert_eq!(app.world().get::<BossVaelor>(boss_e).unwrap().phase, 1);
    assert!((app.world().get::<DamageMultiplier>(boss_e).unwrap().0 - 1.0).abs() < 1e-4);
}

/// Verifies all 4 Phase 3 signature fire & earth-shattering moves satisfy fairness invariants
/// (wind-up >= 0.85s, punish recovery >= 0.85s, balanced damage 320..=420, RON sync, Phase 3 AI
/// reachability, and distinct non-degenerate cutscene + attack poses).
#[test]
fn phase3_signature_moves_are_fair_balanced_synchronized_and_animated() {
    use ashbound::animation::evaluate_combatant_pose;

    let ron_moves = MoveTable::load_or_default("assets/config/moves.ron");
    let def_moves = MoveTable::default();
    let cfg = CombatConfig::default();

    for id in AttackId::phase3_boss_moves() {
        assert!(id.is_boss_move() && id.is_phase3_move());
        let r = ron_moves.get(id);
        let d = def_moves.get(id);
        assert!(
            (r.total_duration - d.total_duration).abs() < 1e-4
                && (r.active_start - d.active_start).abs() < 1e-4
                && (r.active_end - d.active_end).abs() < 1e-4
                && (r.damage - d.damage).abs() < 1e-4
                && r.parryable == d.parryable
                && r.unblockable == d.unblockable
                && r.hitbox_shape == d.hitbox_shape
                && r.shockwave_ring == d.shockwave_ring,
            "Phase 3 move {} RON and Default must stay 100% synchronized",
            id.as_str()
        );
        assert!(
            r.active_start >= 0.85,
            "{} wind-up must be >= 0.85s for fair Souls telegraphing, got {}",
            id.as_str(),
            r.active_start
        );
        let punish_recovery = r.total_duration - r.active_end;
        assert!(
            punish_recovery >= 0.85,
            "{} punish recovery must be >= 0.85s, got {punish_recovery:.2}s",
            id.as_str()
        );
        assert!(
            (320.0..=420.0).contains(&r.damage),
            "{} damage must be balanced in 320..=420, got {}",
            id.as_str(),
            r.damage
        );
    }

    // Verify extended cutscene animation poses progress cleanly across Beats 1 -> 2 -> 3
    let beat1 = evaluate_combatant_pose(
        2.5,
        true,
        3,
        1.0,
        0.0,
        &ActionState::Phase3Cutscene {
            elapsed: 2.5,
            duration: PHASE3_CUTSCENE_DURATION_S,
        },
        None,
        &cfg,
        &def_moves,
    );
    let beat2 = evaluate_combatant_pose(
        8.2,
        true,
        3,
        1.0,
        0.0,
        &ActionState::Phase3Cutscene {
            elapsed: 8.2,
            duration: PHASE3_CUTSCENE_DURATION_S,
        },
        None,
        &cfg,
        &def_moves,
    );
    let pre_extract = evaluate_combatant_pose(
        14.6,
        true,
        3,
        1.0,
        0.0,
        &ActionState::Phase3Cutscene {
            elapsed: 14.6,
            duration: PHASE3_CUTSCENE_DURATION_S,
        },
        None,
        &cfg,
        &def_moves,
    );
    let beat3 = evaluate_combatant_pose(
        15.6,
        true,
        3,
        1.0,
        0.0,
        &ActionState::Phase3Cutscene {
            elapsed: 15.6,
            duration: PHASE3_CUTSCENE_DURATION_S,
        },
        None,
        &cfg,
        &def_moves,
    );
    assert!(beat1.torso_rot.angle_between(beat2.torso_rot) > 0.4);
    assert!(
        beat3.ember_core_emissive.red > beat1.ember_core_emissive.red * 3.0
            && beat3.weapon_emissive.red > pre_extract.weapon_emissive.red * 10.0,
        "Extraction must ignite Vaelor's greatsword into blazing Phase 3 flames"
    );
}

/// Verifies 100% of gameplay HUD roots become `Visibility::Hidden` while `BossCutsceneState.active`
/// is `true` and cleanly restore to `Visibility::Inherited` when the cutscene ends.
#[test]
fn phase3_cutscene_hides_all_hud_roots_and_restores_on_exit() {
    use ashbound::ui::{GameplayHudRoot, sync_cutscene_hud_visibility};

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<BossCutsceneState>()
        .add_systems(Update, sync_cutscene_hud_visibility);

    let roots = [
        app.world_mut()
            .spawn((
                Name::new("PlayerVitalsHud"),
                GameplayHudRoot,
                Visibility::Inherited,
            ))
            .id(),
        app.world_mut()
            .spawn((
                Name::new("BossHealthHud"),
                GameplayHudRoot,
                Visibility::Inherited,
            ))
            .id(),
        app.world_mut()
            .spawn((
                Name::new("EquipmentHudCluster"),
                GameplayHudRoot,
                Visibility::Inherited,
            ))
            .id(),
        app.world_mut()
            .spawn((
                Name::new("ControlsLegend"),
                GameplayHudRoot,
                Visibility::Inherited,
            ))
            .id(),
    ];

    // Inactive cutscene -> all gameplay HUD roots remain visible
    app.update();
    for e in roots {
        assert_eq!(
            *app.world().get::<Visibility>(e).unwrap(),
            Visibility::Inherited,
            "HUD root must be visible before Phase 3 cutscene"
        );
    }

    // Active cutscene -> 100% of gameplay HUD roots must hide
    app.world_mut().resource_mut::<BossCutsceneState>().active = true;
    app.update();
    for e in roots {
        assert_eq!(
            *app.world().get::<Visibility>(e).unwrap(),
            Visibility::Hidden,
            "HUD root must be Visibility::Hidden while BossCutsceneState.active == true"
        );
    }

    // Cutscene ends -> all gameplay HUD roots restore cleanly
    app.world_mut().resource_mut::<BossCutsceneState>().active = false;
    app.update();
    for e in roots {
        assert_eq!(
            *app.world().get::<Visibility>(e).unwrap(),
            Visibility::Inherited,
            "HUD root must restore to Visibility::Inherited once Phase 3 cutscene finishes"
        );
    }
}

/// UI regression: while `boss.phase == 3 && cutscene.active`, EVERY HUD node (including the
/// `PHASE III · ASHBOUND FURY` badge, which previously used `Visibility::Visible` and leaked past
/// its hidden parent) must have `InheritedVisibility::HIDDEN`; the badge must become visible once
/// the cutscene finishes.
#[test]
fn phase3_cutscene_hides_every_hud_node_including_phase_badge_then_restores() {
    use ashbound::combat::vitals::Poise;
    use ashbound::ui::{
        BossPhaseBadge, BossPhaseBadgeText, spawn_souls_hud, sync_cutscene_hud_visibility,
        update_boss_hud_bars,
    };
    use bevy::camera::visibility::VisibilityPlugin;
    use bevy::mesh::skinning::SkinnedMeshInverseBindposes;

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        AssetPlugin::default(),
        TransformPlugin,
        VisibilityPlugin,
    ))
    .init_asset::<Image>()
    .init_asset::<Mesh>()
    .init_asset::<SkinnedMeshInverseBindposes>()
    .init_resource::<BossCutsceneState>()
    .add_systems(Startup, spawn_souls_hud)
    .add_systems(
        Update,
        (update_boss_hud_bars, sync_cutscene_hud_visibility).chain(),
    );

    let boss = BossVaelor {
        phase: 3,
        ..Default::default()
    };
    app.world_mut()
        .spawn((boss, Health::new(2600.0), Poise::new(300.0, 3.0)));
    app.world_mut().resource_mut::<BossCutsceneState>().active = true;

    // Run a few frames; EVERY HUD node including BossPhaseBadge must be InheritedVisibility::HIDDEN.
    for _ in 0..3 {
        app.update();
        let world = app.world_mut();
        let mut q = world.query::<(Entity, &Node, &InheritedVisibility)>();
        let nodes: Vec<(Entity, InheritedVisibility)> =
            q.iter(world).map(|(e, _, iv)| (e, *iv)).collect();
        let total = nodes.len();
        assert!(total > 10, "HUD tree must be spawned, found {total} nodes");
        for (e, iv) in nodes {
            assert_eq!(
                iv,
                InheritedVisibility::HIDDEN,
                "HUD node {e:?} must have InheritedVisibility::HIDDEN while the Phase 3 cutscene is active"
            );
        }
    }

    // Cutscene finishes -> PHASE III badge (and gameplay HUD) become visible.
    app.world_mut().resource_mut::<BossCutsceneState>().active = false;
    for _ in 0..3 {
        app.update();
    }
    let world = app.world_mut();
    let mut badge_q =
        world.query_filtered::<(&InheritedVisibility, &Visibility), With<BossPhaseBadge>>();
    let (iv, vis) = badge_q.single(world).expect("badge exists");
    assert_eq!(
        *iv,
        InheritedVisibility::VISIBLE,
        "PHASE III badge must appear once the cutscene ends"
    );
    assert_eq!(
        *vis,
        Visibility::Inherited,
        "badge must never use Visibility::Visible"
    );
    let mut text_q = world.query_filtered::<&Text, With<BossPhaseBadgeText>>();
    assert_eq!(
        text_q.single(world).expect("badge text exists").0,
        "PHASE III · ASHBOUND FURY"
    );
}

/// Timeline boundaries for the 9-beat, 18.2 s cutscene.
#[test]
fn phase3_cutscene_timeline_boundaries_are_ordered() {
    use BossCutsceneBeat::*;
    let cases = [
        (0.0, KneelDialogue),
        (5.19, KneelDialogue),
        (5.2, SwordPlant),
        (7.39, SwordPlant),
        (7.4, RipLeftPauldron),
        (8.8, RipRightPauldron),
        (10.2, RipCuirass),
        (12.0, MuscularAscension),
        (14.0, SwordPullAndIgnite),
        (16.8, CameraReturn),
        (18.2, Finished),
    ];
    for (t, beat) in cases {
        assert_eq!(BossCutsceneBeat::from_elapsed(t), beat, "elapsed {t}");
    }
    assert!((PHASE3_CUTSCENE_DURATION_S - 18.2).abs() < 1e-4);
}

/// Verifies the planted world greatsword visibility handoff and hand-socket hiding across
/// SwordPlant -> armor rips -> MuscularAscension -> SwordPullAndIgnite -> rematch reset.
#[test]
fn planted_cutscene_greatsword_handoff_and_reset_visibility() {
    use ashbound::animation::planted_sword::{
        PlantedCutsceneGreatsword, sword_in_hand, sync_planted_cutscene_greatsword,
    };
    use ashbound::combat::state::{PHASE3_SWORD_EXTRACT_S, PHASE3_SWORD_PLANT_IMPACT_S};

    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .init_resource::<BossCutsceneState>()
        .add_systems(Update, sync_planted_cutscene_greatsword);

    let prop = app
        .world_mut()
        .spawn((
            PlantedCutsceneGreatsword,
            Transform::IDENTITY,
            Visibility::Hidden,
        ))
        .id();

    // Before cutscene: in hand, planted prop hidden.
    app.update();
    assert!(sword_in_hand(Some(
        app.world().resource::<BossCutsceneState>()
    )));
    assert_eq!(
        *app.world().get::<Visibility>(prop).unwrap(),
        Visibility::Hidden
    );

    // At SwordPlant impact: hidden in hand, planted prop visible.
    {
        let mut cs = app.world_mut().resource_mut::<BossCutsceneState>();
        cs.active = true;
        cs.elapsed = PHASE3_SWORD_PLANT_IMPACT_S + 0.05;
        cs.sword_planted = true;
    }
    app.update();
    assert!(!sword_in_hand(Some(
        app.world().resource::<BossCutsceneState>()
    )));
    assert_eq!(
        *app.world().get::<Visibility>(prop).unwrap(),
        Visibility::Inherited
    );

    // At SwordPullAndIgnite extraction: back in hand, planted prop hidden.
    {
        let mut cs = app.world_mut().resource_mut::<BossCutsceneState>();
        cs.elapsed = PHASE3_SWORD_EXTRACT_S + 0.05;
        cs.sword_planted = false;
        cs.sword_ignited = true;
    }
    app.update();
    assert!(sword_in_hand(Some(
        app.world().resource::<BossCutsceneState>()
    )));
    assert_eq!(
        *app.world().get::<Visibility>(prop).unwrap(),
        Visibility::Hidden
    );

    // Rematch reset restores defaults cleanly.
    app.world_mut().resource_mut::<BossCutsceneState>().reset();
    app.update();
    assert!(sword_in_hand(Some(
        app.world().resource::<BossCutsceneState>()
    )));
    assert_eq!(
        *app.world().get::<Visibility>(prop).unwrap(),
        Visibility::Hidden
    );
}
