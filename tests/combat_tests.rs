use ashbound::boss::BossVaelor;
use ashbound::build_headless_test_app;
use ashbound::combat::damage::{RiposteImpactMessage, RipostePulloutMessage};
use ashbound::combat::hitbox::{ActiveSwingTracker, HitAttemptMessage};
use ashbound::combat::state::{
    ActionState, AttackId, CombatConfig, HitReaction, HitstopState, MoveTable, can_riposte_target,
};
use ashbound::combat::vitals::{HealingFlask, Health, Poise, Stamina};
use ashbound::combat::{
    HealEmptyMessage, HealStartedMessage, RIPOSTE_STAND_DISTANCE, compute_riposte_chest_point,
};
use ashbound::input::PlayerInputState;
use ashbound::player::{Player, PlayerLocomotion};
use ashbound::telemetry::{CombatFlightRecorder, RunConfig};
use bevy::prelude::*;

/// Builds a headless combat test app, settles physics spatial trees over 3 updates, and pauses boss AI.
fn make_combat_test_app() -> App {
    let mut app = build_headless_test_app(RunConfig {
        headless: true,
        write_files: false,
        combat_trace: true,
        ..default()
    });
    app.update();
    app.update();
    app.update();
    let be = boss_entity(&mut app);
    if let Some(mut boss) = app.world_mut().get_mut::<BossVaelor>(be) {
        boss.decision_cooldown = 999.0;
        boss.walk_speed = 0.0;
    }
    app
}

/// Advances the headless app by `ticks` fixed-timestep updates.
fn step_ticks(app: &mut App, ticks: usize) {
    for _ in 0..ticks {
        app.update();
    }
}

/// Returns the single spawned [`Player`] entity in `app`.
fn player_entity(app: &mut App) -> Entity {
    let mut q = app.world_mut().query_filtered::<Entity, With<Player>>();
    q.single(app.world()).expect("player must exist")
}

/// Returns the single spawned [`BossVaelor`] entity in `app`.
fn boss_entity(app: &mut App) -> Entity {
    let mut q = app.world_mut().query_filtered::<Entity, With<BossVaelor>>();
    q.single(app.world()).expect("boss must exist")
}

/// Verifies `assets/config/combat.ron` and `moves.ron` deserialize cleanly with expected tuning values.
#[test]
fn ron_configs_load_cleanly_and_match_plan_values() {
    let cfg = CombatConfig::load_or_default("assets/config/combat.ron");
    assert_eq!(cfg.player_max_hp, 1000.0);
    assert_eq!(cfg.boss_max_hp, 2600.0);
    assert!((cfg.boss_phase2_hp_ratio - 0.50).abs() < 1e-4);
    assert!((cfg.boss_phase3_hp_ratio - 0.35).abs() < 1e-4);
    assert_eq!(cfg.flask_max_charges, 5);
    assert_eq!(cfg.flask_heal_amount, 450.0);
    assert!((0.42..=0.45).contains(&cfg.flask_trigger_s));
    assert!((0.90..=0.95).contains(&cfg.flask_total_s));
    assert!((cfg.flask_dodge_cancel_s - 0.74).abs() < 1e-4);
    assert!((cfg.flask_move_speed_mult - 0.40).abs() < 1e-4);
    assert!((cfg.parry_active_start_s - 0.07).abs() < 1e-4);
    assert!((cfg.parry_active_end_s - 0.28).abs() < 1e-4);
    assert!((cfg.dodge_iframe_start_s - 0.04).abs() < 1e-4);
    assert!((cfg.dodge_iframe_end_s - 0.36).abs() < 1e-4);
    assert!((cfg.input_buffer_ttl_s - 0.22).abs() < 1e-4);

    let moves = MoveTable::load_or_default("assets/config/moves.ron");
    assert_eq!(moves.get(AttackId::Light1).damage, 110.0);
    assert_eq!(moves.get(AttackId::Heavy1).poise_damage, 72.0);
    assert!(!moves.get(AttackId::OverheadSlam).parryable);
    assert!(moves.get(AttackId::LungingThrust).parryable);
    assert!(moves.get(AttackId::AshJumpSlam).shockwave_ring);
}

/// Verifies a buffered `LightAttack` within the `0.22s` TTL chains into `Light2`, while an older one expires.
#[test]
fn input_buffer_consumes_at_150ms_and_expires_past_220ms() {
    {
        let mut app = make_combat_test_app();
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .light_attack_just_pressed = true;
        step_ticks(&mut app, 1);

        let pe = player_entity(&mut app);
        assert!(matches!(
            app.world().get::<ActionState>(pe).unwrap(),
            ActionState::Attack {
                move_id: AttackId::Light1,
                ..
            }
        ));

        step_ticks(&mut app, 18);
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .light_attack_just_pressed = true;

        step_ticks(&mut app, 12);
        let st = app.world().get::<ActionState>(pe).unwrap();
        assert!(
            matches!(
                st,
                ActionState::Attack {
                    move_id: AttackId::Light2,
                    ..
                }
            ),
            "expected buffered LightAttack (age ~0.14s) to chain into Light2, got {st:?}"
        );
    }

    {
        let mut app = make_combat_test_app();
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .light_attack_just_pressed = true;
        step_ticks(&mut app, 1);

        step_ticks(&mut app, 9);
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .light_attack_just_pressed = true;

        step_ticks(&mut app, 22);
        let pe = player_entity(&mut app);
        let st = app.world().get::<ActionState>(pe).unwrap();
        assert!(
            !matches!(
                st,
                ActionState::Attack {
                    move_id: AttackId::Light2,
                    ..
                }
            ),
            "expired buffered input (>0.22s TTL) must NOT chain into Light2, got {st:?}"
        );
    }
}

/// Verifies low positive stamina permits one final action (triggering `1.10s` exhaustion), blocks follow-ups, then regenerates.
#[test]
fn stamina_exhaustion_blocks_actions_and_enforces_lockout_durations() {
    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);

    app.world_mut().get_mut::<Stamina>(pe).unwrap().current = 5.0;
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .dodge_just_pressed = true;
    step_ticks(&mut app, 1);

    let st = app.world().get::<ActionState>(pe).unwrap().clone();
    assert!(matches!(st, ActionState::DodgeRoll { .. }));
    let stam = app.world().get::<Stamina>(pe).unwrap();
    assert!(stam.current <= 0.0);
    assert!(stam.exhausted);
    assert!(
        stam.lockout_remaining > 1.0,
        "exhausted lockout should be ~1.10s, got {}",
        stam.lockout_remaining
    );

    step_ticks(&mut app, 38);
    assert!(matches!(
        app.world().get::<ActionState>(pe).unwrap(),
        ActionState::Locomotion
    ));

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .dodge_just_pressed = true;
    step_ticks(&mut app, 2);
    assert!(
        matches!(
            app.world().get::<ActionState>(pe).unwrap(),
            ActionState::Locomotion
        ),
        "exhausted stamina <= 0 must block starting a new DodgeRoll"
    );

    step_ticks(&mut app, 60);
    let stam_after = app.world().get::<Stamina>(pe).unwrap().current;
    assert!(
        stam_after > 0.0,
        "stamina should regenerate after exhausted lockout, got {stam_after}"
    );
}

/// Verifies hits during `0.04..0.36s` roll i-frames evade cleanly, while a hit just after deals full damage and logs a near miss.
#[test]
fn dodge_iframes_evade_inside_window_and_take_hit_after_window_with_near_miss() {
    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        let be = boss_entity(&mut app);

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .dodge_just_pressed = true;
        step_ticks(&mut app, 11);

        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: be,
                defender: pe,
                move_id: AttackId::Cleave1,
                damage: 210.0,
                poise_damage: 35.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::Z,
            });
        step_ticks(&mut app, 1);

        let hp = app.world().get::<Health>(pe).unwrap().current;
        assert_eq!(hp, 1000.0, "attack inside i-frames must deal 0 damage");
        let rec = app.world().resource::<CombatFlightRecorder>();
        assert!(
            rec.recent_entries().iter().any(|s| s.contains("EVADED")),
            "expected DodgeEvade event in flight recorder"
        );
    }

    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        let be = boss_entity(&mut app);

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .dodge_just_pressed = true;
        step_ticks(&mut app, 25);

        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: be,
                defender: pe,
                move_id: AttackId::Cleave1,
                damage: 210.0,
                poise_damage: 35.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::Z,
            });
        step_ticks(&mut app, 1);

        let hp = app.world().get::<Health>(pe).unwrap().current;
        assert!(
            (hp - 790.0).abs() < 1e-3,
            "attack after i-frames ended must deal 210 damage, got hp={hp}"
        );
        let rec = app.world().resource::<CombatFlightRecorder>();
        assert!(
            rec.recent_entries().iter().any(|s| s.contains("NEAR MISS")),
            "expected NearMissDiagnostic event right after roll i-frames ended"
        );
    }
}

/// Verifies active-window parries stagger and unlock a single `500`-damage frontal chest-stab riposte,
/// consuming the critical opening immediately, aligning in front of Vaelor's chest, ignoring extra
/// normal hits during the execution, and recovering cleanly to Locomotion; late/unparryable hits still connect.
#[test]
fn parry_deflects_inside_window_triggers_stagger_and_allows_riposte_execution() {
    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        let be = boss_entity(&mut app);

        app.world_mut()
            .get_mut::<Transform>(be)
            .unwrap()
            .translation = Vec3::new(0.0, 1.38, 0.0);
        app.world_mut().get_mut::<Transform>(be).unwrap().rotation =
            Quat::from_rotation_y(std::f32::consts::PI);
        app.world_mut()
            .get_mut::<Transform>(pe)
            .unwrap()
            .translation = Vec3::new(0.0, 0.94, 2.0);
        step_ticks(&mut app, 1);

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .parry_just_pressed = true;
        step_ticks(&mut app, 9);

        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: be,
                defender: pe,
                move_id: AttackId::LungingThrust,
                damage: 260.0,
                poise_damage: 45.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::new(0.0, 1.2, 1.0),
                attack_dir: Vec3::Z,
            });
        step_ticks(&mut app, 1);

        assert_eq!(app.world().get::<Health>(pe).unwrap().current, 1000.0);
        assert!(app.world().resource::<HitstopState>().remaining_s > 0.05);
        assert!(matches!(
            app.world().get::<ActionState>(be).unwrap(),
            ActionState::Staggered {
                riposte_vulnerable: true,
                ..
            }
        ));

        step_ticks(&mut app, 36);
        assert!(matches!(
            app.world().get::<ActionState>(pe).unwrap(),
            ActionState::Locomotion
        ));

        // Position player off-center (~2.0m away, ~22 deg off-axis) relative to staggered Vaelor's
        // chest to verify Riposte smoothly snaps/aligns squarely in front of Vaelor's cuirass.
        app.world_mut()
            .get_mut::<Transform>(pe)
            .unwrap()
            .translation = Vec3::new(0.75, 0.94, 1.85);

        let cfg = app.world().resource::<CombatConfig>().clone();
        let p_pos = app.world().get::<Transform>(pe).unwrap().translation;
        let b_tf = *app.world().get::<Transform>(be).unwrap();
        assert!(can_riposte_target(
            p_pos,
            b_tf.translation,
            b_tf.forward().as_vec3(),
            &cfg
        ));

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .light_attack_just_pressed = true;
        step_ticks(&mut app, 1);
        assert!(
            matches!(
                app.world().get::<ActionState>(pe).unwrap(),
                ActionState::Riposte { .. }
            ),
            "Light attack in front cone of riposte-vulnerable boss must trigger Riposte"
        );
        // Critical opening must be consumed immediately: boss enters locked ActionState::Riposted
        assert!(
            matches!(
                app.world().get::<ActionState>(be).unwrap(),
                ActionState::Riposted { .. }
            ),
            "Starting Riposte must immediately lock Vaelor into ActionState::Riposted (not riposte_vulnerable)"
        );

        // Extra normal swing during Riposte must be cleanly ignored (no damage stacking)
        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: pe,
                defender: be,
                move_id: AttackId::Light1,
                damage: 110.0,
                poise_damage: 28.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::new(0.0, 1.5, 0.5),
                attack_dir: Vec3::NEG_Z,
            });
        step_ticks(&mut app, 2);
        assert_eq!(
            app.world().get::<Health>(be).unwrap().current,
            2600.0,
            "Extra normal hits during Riposte must be ignored before impact"
        );

        // Step past chest-pierce impact (`0.40s` = 24 ticks + hitstop), capture RiposteImpactMessage
        let mut impact_hit_point: Option<Vec3> = None;
        let mut saw_pullout = false;
        let mut aligned_dist_at_impact: Option<f32> = None;
        for _ in 0..95 {
            step_ticks(&mut app, 1);
            if impact_hit_point.is_none() {
                let msgs = app.world().resource::<Messages<RiposteImpactMessage>>();
                let mut cursor = msgs.get_cursor();
                if let Some(ev) = cursor.read(msgs).next() {
                    impact_hit_point = Some(ev.hit_point);
                    let p_tf = app.world().get::<Transform>(pe).unwrap();
                    let b_tf_now = app.world().get::<Transform>(be).unwrap();
                    let b_fwd = Vec3::new(b_tf_now.forward().x, 0.0, b_tf_now.forward().z)
                        .normalize_or_zero();
                    let expected_pos = b_tf_now.translation + b_fwd * RIPOSTE_STAND_DISTANCE;
                    let align_err = Vec2::new(
                        p_tf.translation.x - expected_pos.x,
                        p_tf.translation.z - expected_pos.z,
                    )
                    .length();
                    let delta_xz = Vec2::new(
                        p_tf.translation.x - b_tf_now.translation.x,
                        p_tf.translation.z - b_tf_now.translation.z,
                    );
                    aligned_dist_at_impact = Some(delta_xz.length());
                    assert!(
                        align_err < 0.12,
                        "Player must align squarely in front of Vaelor's chest (err={align_err:.3}m, pos={:?}, expected={expected_pos:?})",
                        p_tf.translation
                    );
                    let p_fwd =
                        Vec3::new(p_tf.forward().x, 0.0, p_tf.forward().z).normalize_or_zero();
                    assert!(
                        p_fwd.dot(-b_fwd) > 0.98,
                        "Player must face directly into Vaelor's chest during Riposte (dot={:.3})",
                        p_fwd.dot(-b_fwd)
                    );
                }
            }
            if !app
                .world()
                .resource::<Messages<RipostePulloutMessage>>()
                .is_empty()
            {
                saw_pullout = true;
            }
        }

        let boss_hp = app.world().get::<Health>(be).unwrap().current;
        assert!(
            (boss_hp - (2600.0 - cfg.riposte_damage)).abs() < 1e-2,
            "Riposte must deal {} critical damage strictly once, got boss_hp={boss_hp}",
            cfg.riposte_damage
        );
        let hit_pt = impact_hit_point.expect("RiposteImpactMessage must fire on chest plunge");
        let b_tf_final = *app.world().get::<Transform>(be).unwrap();
        let expected_chest = compute_riposte_chest_point(&b_tf_final);
        assert!(
            (hit_pt - expected_chest).length() < 0.15 && hit_pt.y < b_tf_final.translation.y + 0.5,
            "RiposteImpactMessage::hit_point must land at Vaelor's chest ({expected_chest:?}), got {hit_pt:?}"
        );
        let aligned_d = aligned_dist_at_impact.expect("should record aligned distance at impact");
        assert!(
            (aligned_d - RIPOSTE_STAND_DISTANCE).abs() < 0.20,
            "Player should align within ~1.45..1.65m in front of Vaelor, got {aligned_d:.2}m"
        );
        assert!(
            saw_pullout,
            "RipostePulloutMessage must fire during wrench-out stage"
        );

        // After Riposte finishes, BOTH player and surviving boss must cleanly return to Locomotion
        assert!(
            matches!(
                app.world().get::<ActionState>(pe).unwrap(),
                ActionState::Locomotion
            ),
            "Player must return to Locomotion after Riposte finishes"
        );
        assert!(
            matches!(
                app.world().get::<ActionState>(be).unwrap(),
                ActionState::Locomotion
            ),
            "Surviving Vaelor must recover cleanly to Locomotion (not riposte_vulnerable)"
        );

        // Pressing LightAttack immediately after must start a normal Light1, NEVER a second Riposte
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .light_attack_just_pressed = true;
        step_ticks(&mut app, 1);
        assert!(
            matches!(
                app.world().get::<ActionState>(pe).unwrap(),
                ActionState::Attack {
                    move_id: AttackId::Light1,
                    ..
                }
            ),
            "Follow-up LightAttack after Riposte must be normal Light1, never a duplicate Riposte"
        );
    }

    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        let be = boss_entity(&mut app);

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .parry_just_pressed = true;
        step_ticks(&mut app, 20);

        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: be,
                defender: pe,
                move_id: AttackId::LungingThrust,
                damage: 260.0,
                poise_damage: 45.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::Z,
            });
        step_ticks(&mut app, 1);
        assert!((app.world().get::<Health>(pe).unwrap().current - 740.0).abs() < 1e-2);
    }

    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        let be = boss_entity(&mut app);

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .parry_just_pressed = true;
        step_ticks(&mut app, 9);

        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: be,
                defender: pe,
                move_id: AttackId::OverheadSlam,
                damage: 340.0,
                poise_damage: 65.0,
                parryable: false,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::Z,
            });
        step_ticks(&mut app, 1);
        assert!((app.world().get::<Health>(pe).unwrap().current - 660.0).abs() < 1e-2);
    }
}

/// Verifies a multi-tick active `Light1` hitbox query overlapping Vaelor's hurtbox deals damage strictly once.
#[test]
fn melee_swing_hits_overlapping_hurtbox_strictly_once_via_spatial_query() {
    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);
    let be = boss_entity(&mut app);

    app.world_mut()
        .get_mut::<Transform>(be)
        .unwrap()
        .translation = Vec3::new(0.0, 1.4, 0.0);
    app.world_mut()
        .get_mut::<Transform>(pe)
        .unwrap()
        .translation = Vec3::new(0.0, 0.94, 1.8);
    app.world_mut()
        .get_mut::<PlayerLocomotion>(pe)
        .unwrap()
        .facing_yaw = 0.0;
    step_ticks(&mut app, 2);

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .light_attack_just_pressed = true;
    step_ticks(&mut app, 52);

    let boss_hp = app.world().get::<Health>(be).unwrap().current;
    assert!(
        (boss_hp - (2600.0 - 110.0)).abs() < 1e-2,
        "Light1 overlapping boss hurtbox for 9 active ticks must hit STRICTLY ONCE (expected 2490, got {boss_hp})"
    );
    assert_eq!(
        app.world()
            .get::<ActiveSwingTracker>(pe)
            .unwrap()
            .cached_melee_move(),
        None,
        "finished swing must clear its cached melee collider"
    );
}

/// Verifies a combo chain discards the previous swing's cached collider and rebuilds it for the next move.
#[test]
fn combo_chain_resets_and_refreshes_cached_melee_collider() {
    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);
    let be = boss_entity(&mut app);

    app.world_mut()
        .get_mut::<Transform>(be)
        .unwrap()
        .translation = Vec3::new(0.0, 1.4, 0.0);
    app.world_mut()
        .get_mut::<Transform>(pe)
        .unwrap()
        .translation = Vec3::new(0.0, 0.94, 1.8);
    app.world_mut()
        .get_mut::<PlayerLocomotion>(pe)
        .unwrap()
        .facing_yaw = 0.0;
    step_ticks(&mut app, 2);

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .light_attack_just_pressed = true;
    step_ticks(&mut app, 1);
    let mut saw_light1 = false;
    for _ in 0..18 {
        step_ticks(&mut app, 1);
        if app
            .world()
            .get::<ActiveSwingTracker>(pe)
            .unwrap()
            .cached_melee_move()
            == Some(AttackId::Light1)
        {
            saw_light1 = true;
        }
    }
    assert!(
        saw_light1,
        "Light1 active frames must cache a melee collider keyed by Light1"
    );

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .light_attack_just_pressed = true;
    step_ticks(&mut app, 12);
    assert!(
        matches!(
            app.world().get::<ActionState>(pe).unwrap(),
            ActionState::Attack {
                move_id: AttackId::Light2,
                ..
            }
        ),
        "buffered LightAttack must chain into Light2"
    );
    assert_ne!(
        app.world()
            .get::<ActiveSwingTracker>(pe)
            .unwrap()
            .cached_melee_move(),
        Some(AttackId::Light1),
        "combo transition must not reuse the stale Light1 collider"
    );

    let mut saw_light2 = false;
    for _ in 0..20 {
        step_ticks(&mut app, 1);
        if app
            .world()
            .get::<ActiveSwingTracker>(pe)
            .unwrap()
            .cached_melee_move()
            == Some(AttackId::Light2)
        {
            saw_light2 = true;
            break;
        }
    }
    assert!(
        saw_light2,
        "Light2 active frames must cache a melee collider keyed by Light2"
    );
}

/// Verifies poise depletion triggers riposte-vulnerable stagger, flask drinking heals with slow-walk, and pre-trigger hits interrupt without spending a charge.
#[test]
fn poise_break_staggers_and_healing_flask_heals_or_interrupts() {
    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);
    let be = boss_entity(&mut app);

    for _ in 0..2 {
        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: pe,
                defender: be,
                move_id: AttackId::Heavy1,
                damage: 240.0,
                poise_damage: 72.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::NEG_Z,
            });
        step_ticks(&mut app, 5);
    }

    assert!(matches!(
        app.world().get::<ActionState>(be).unwrap(),
        ActionState::Staggered {
            riposte_vulnerable: true,
            ..
        }
    ));
    assert_eq!(app.world().get::<Poise>(be).unwrap().current, 120.0);

    app.world_mut().get_mut::<Health>(pe).unwrap().current = 400.0;
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .heal_just_pressed = true;
    step_ticks(&mut app, 2);
    assert!(
        (app.world()
            .get::<PlayerLocomotion>(pe)
            .unwrap()
            .speed_multiplier
            - 0.40)
            .abs()
            < 1e-3,
        "drinking flask must enforce 40% DS3 slow-walk speed"
    );

    // At 28 ticks (~0.47s > 0.43s trigger), heal must have applied and consumed 1 charge
    step_ticks(&mut app, 28);
    assert!((app.world().get::<Health>(pe).unwrap().current - 850.0).abs() < 1e-2);
    assert_eq!(app.world().get::<HealingFlask>(pe).unwrap().charges, 4);

    // Wait out the remaining recovery (total 0.92s)
    step_ticks(&mut app, 34);
    assert!(matches!(
        app.world().get::<ActionState>(pe).unwrap(),
        ActionState::Locomotion
    ));

    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .heal_just_pressed = true;
    step_ticks(&mut app, 8);
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: be,
            defender: pe,
            move_id: AttackId::Cleave1,
            damage: 100.0,
            poise_damage: 10.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::Z,
        });
    step_ticks(&mut app, 2);

    assert!(matches!(
        app.world().get::<ActionState>(pe).unwrap(),
        ActionState::Staggered { .. }
    ));
    assert_eq!(
        app.world().get::<HealingFlask>(pe).unwrap().charges,
        4,
        "interrupted flask drink before flask_trigger_s must not consume charge"
    );
    let rec = app.world().resource::<CombatFlightRecorder>();
    assert!(
        rec.recent_entries()
            .iter()
            .any(|s| s.contains("INTERRUPTED")),
        "expected HealInterrupted entry in flight recorder"
    );
}

/// Verifies DS3 Estus late-recovery dodge-roll cancel (blocked before trigger/cancel window,
/// fires cleanly once `applied && elapsed >= flask_dodge_cancel_s`), 0-charge rejection feedback,
/// and automatic full 5-charge refill upon player death.
#[test]
fn ds3_estus_late_roll_cancel_empty_rejection_and_death_refill() {
    // 1. Late-recovery dodge-roll cancel works after sip applies, never cancels the sip itself
    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        app.world_mut().get_mut::<Health>(pe).unwrap().current = 300.0;

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .heal_just_pressed = true;
        step_ticks(&mut app, 1);
        assert!(matches!(
            app.world().get::<ActionState>(pe).unwrap(),
            ActionState::Heal { applied: false, .. }
        ));
        assert_eq!(
            app.world().resource::<Messages<HealStartedMessage>>().len(),
            1
        );

        // Pressing dodge early (~0.18s) must NOT cancel heal before sip applies
        step_ticks(&mut app, 10);
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .dodge_just_pressed = true;
        step_ticks(&mut app, 16);
        assert!(
            matches!(
                app.world().get::<ActionState>(pe).unwrap(),
                ActionState::Heal { applied: true, .. }
            ),
            "early dodge must not cancel heal before sip applies; heal must apply at ~0.43s"
        );
        assert!((app.world().get::<Health>(pe).unwrap().current - 750.0).abs() < 1e-2);
        assert_eq!(app.world().get::<HealingFlask>(pe).unwrap().charges, 4);

        // Buffer dodge at ~0.68s -> should cancel cleanly into DodgeRoll right at ~0.74s (< 0.92s total)
        step_ticks(&mut app, 14);
        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .dodge_just_pressed = true;
        step_ticks(&mut app, 6);
        assert!(
            matches!(
                app.world().get::<ActionState>(pe).unwrap(),
                ActionState::DodgeRoll { .. }
            ),
            "buffered dodge in late recovery (>= 0.74s) must cancel into DodgeRoll"
        );
    }

    // 2. Pressing Heal with 0 charges emits HealEmptyMessage without locking player in Heal state
    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        app.world_mut().get_mut::<HealingFlask>(pe).unwrap().charges = 0;

        app.world_mut()
            .resource_mut::<PlayerInputState>()
            .heal_just_pressed = true;
        step_ticks(&mut app, 1);

        assert!(
            matches!(
                app.world().get::<ActionState>(pe).unwrap(),
                ActionState::Locomotion
            ),
            "0-charge heal press must not lock player in ActionState::Heal"
        );
        assert_eq!(
            app.world().resource::<Messages<HealEmptyMessage>>().len(),
            1,
            "0-charge heal press must emit HealEmptyMessage"
        );
        // Subsequent ticks must not spam duplicate HealEmptyMessage from stale buffer
        step_ticks(&mut app, 5);
        assert!(
            app.world()
                .resource::<CombatFlightRecorder>()
                .recent_entries()
                .iter()
                .any(|s| s.contains("empty flask")),
            "expected HealEmpty telemetry entry"
        );
    }

    // 3. Player death automatically resets HealingFlask back to full 5 charges
    {
        let mut app = make_combat_test_app();
        let pe = player_entity(&mut app);
        let be = boss_entity(&mut app);
        app.world_mut().get_mut::<HealingFlask>(pe).unwrap().charges = 1;
        app.world_mut().get_mut::<Health>(pe).unwrap().current = 50.0;

        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: be,
                defender: pe,
                move_id: AttackId::OverheadSlam,
                damage: 340.0,
                poise_damage: 65.0,
                parryable: false,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::Z,
            });
        step_ticks(&mut app, 1);

        assert!(app.world().get::<ActionState>(pe).unwrap().is_dead());
        assert_eq!(
            app.world().get::<HealingFlask>(pe).unwrap().charges,
            5,
            "player death must restore HealingFlask charges to full max_charges (5)"
        );
    }
}

/// Verifies true Dark Souls boss super-armor: player still takes `HitStun` with knockback, whereas
/// regular `Light1`/`Heavy1` hits deal HP & poise damage and trigger a subtle `HitReaction` flinch
/// (`0.28..=0.45`) on Vaelor without EVER placing him into `ActionState::HitStun` (neither in
/// `Locomotion` nor mid-swing).
#[test]
fn player_hitstun_persists_while_boss_never_enters_hitstun_from_regular_attacks() {
    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);
    let be = boss_entity(&mut app);

    let player_pos_before = app.world().get::<Transform>(pe).unwrap().translation;
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: be,
            defender: pe,
            move_id: AttackId::BackstepSweep,
            damage: 180.0,
            poise_damage: 30.0,
            parryable: true,
            unblockable: false,
            hit_point: player_pos_before,
            attack_dir: Vec3::Z,
        });
    step_ticks(&mut app, 1);

    assert!(
        matches!(
            app.world().get::<ActionState>(pe).unwrap(),
            ActionState::HitStun { .. }
        ),
        "non-poise-breaking hit must place player in ActionState::HitStun"
    );
    assert!(
        app.world().get::<HitReaction>(pe).unwrap().active_weight() > 0.0,
        "hit player must trigger HitReaction recoil"
    );

    step_ticks(&mut app, 8);
    let player_pos_after = app.world().get::<Transform>(pe).unwrap().translation;
    assert!(
        player_pos_after.z > player_pos_before.z + 0.05,
        "player hitstun must apply knockback along attack_dir (+Z)"
    );

    step_ticks(&mut app, 24);
    assert!(matches!(
        app.world().get::<ActionState>(pe).unwrap(),
        ActionState::Locomotion
    ));

    // Neutral boss struck by Light1: takes HP + poise damage and subtle visual flinch, NEVER HitStun!
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: pe,
            defender: be,
            move_id: AttackId::Light1,
            damage: 110.0,
            poise_damage: 28.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::NEG_Z,
        });
    step_ticks(&mut app, 1);

    assert!(
        matches!(
            app.world().get::<ActionState>(be).unwrap(),
            ActionState::Locomotion
        ),
        "neutral boss struck by Light1 must stay in Locomotion (NEVER HitStun)"
    );
    assert!((app.world().get::<Health>(be).unwrap().current - 2490.0).abs() < 1e-2);
    assert!((app.world().get::<Poise>(be).unwrap().current - 92.0).abs() < 1e-2);
    let boss_react_light = app.world().get::<HitReaction>(be).unwrap();
    assert!(
        (0.28..=0.45).contains(&boss_react_light.intensity)
            && boss_react_light.active_weight() > 0.0,
        "boss hit must trigger subtle directional flinch (0.28..=0.45), got {}",
        boss_react_light.intensity
    );

    // Wait out normal hitstop and strike Vaelor mid-swing on a NON-hyper-armor move (`Cleave1`) with Heavy1!
    step_ticks(&mut app, 6);
    *app.world_mut().get_mut::<ActionState>(be).unwrap() = ActionState::Attack {
        move_id: AttackId::Cleave1,
        elapsed: 0.40,
        lunge_dir: Vec3::Z,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    };
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: pe,
            defender: be,
            move_id: AttackId::Heavy1,
            damage: 240.0,
            poise_damage: 72.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::NEG_Z,
        });
    step_ticks(&mut app, 1);

    // Poise is now 92 - 72 = 20 (> 0), so Vaelor MUST continue his Cleave1 uninterrupted!
    assert!(
        matches!(
            app.world().get::<ActionState>(be).unwrap(),
            ActionState::Attack {
                move_id: AttackId::Cleave1,
                ..
            }
        ),
        "Vaelor mid-swing must NOT be interrupted by Heavy1 while poise > 0"
    );
    let boss_react_heavy = app.world().get::<HitReaction>(be).unwrap();
    assert!(
        (0.28..=0.45).contains(&boss_react_heavy.intensity)
            && boss_react_heavy.active_weight() > 0.0,
        "boss heavy hit flinch must remain subtle (0.28..=0.45), got {}",
        boss_react_heavy.intensity
    );
}

/// Verifies both flame-charged special attacks (`CinderChargeSlash`, `InfernoExecutionSlam`)
/// are marked `parryable: false` and `unblockable: true`, cannot be parried even inside the exact
/// `0.07..0.28s` parry window, and CAN be cleanly evaded via dodge-roll i-frames.
#[test]
fn flame_charged_specials_are_unblockable_and_unparryable_even_in_parry_window() {
    let ron_moves = MoveTable::load_or_default("assets/config/moves.ron");
    let def_moves = MoveTable::default();

    for special in [AttackId::CinderChargeSlash, AttackId::InfernoExecutionSlam] {
        for table in [&ron_moves, &def_moves] {
            let def = table.get(special);
            assert!(
                !def.parryable && def.unblockable && def.hyper_armor,
                "{} must be unblockable, unparryable, and hyper-armored",
                special.as_str()
            );
            assert!(
                def.total_duration - def.active_end >= 0.85,
                "{} must provide a rewarding punish recovery window (>= 0.85s)",
                special.as_str()
            );
        }

        // 1. Inside exact parry active window (`0.15s` in `0.07..0.28s`): must NOT parry!
        {
            let mut app = make_combat_test_app();
            let pe = player_entity(&mut app);
            let be = boss_entity(&mut app);
            let def = def_moves.get(special);

            app.world_mut()
                .resource_mut::<PlayerInputState>()
                .parry_just_pressed = true;
            step_ticks(&mut app, 9);

            app.world_mut()
                .resource_mut::<Messages<HitAttemptMessage>>()
                .write(HitAttemptMessage {
                    attacker: be,
                    defender: pe,
                    move_id: special,
                    damage: def.damage,
                    poise_damage: def.poise_damage,
                    parryable: def.parryable,
                    unblockable: def.unblockable,
                    hit_point: Vec3::ZERO,
                    attack_dir: Vec3::Z,
                });
            step_ticks(&mut app, 1);

            let hp_after = app.world().get::<Health>(pe).unwrap().current;
            assert!(
                (hp_after - (1000.0 - def.damage)).abs() < 1e-2,
                "{} must pierce right through active parry window (expected {}, got {hp_after})",
                special.as_str(),
                1000.0 - def.damage
            );
            assert!(
                !matches!(
                    app.world().get::<ActionState>(be).unwrap(),
                    ActionState::Staggered { .. }
                ),
                "{} must NEVER be parry-staggered",
                special.as_str()
            );
        }

        // 2. Inside dodge-roll i-frames (`0.04..0.36s`): cleanly evaded!
        {
            let mut app = make_combat_test_app();
            let pe = player_entity(&mut app);
            let be = boss_entity(&mut app);
            let def = def_moves.get(special);

            app.world_mut()
                .resource_mut::<PlayerInputState>()
                .dodge_just_pressed = true;
            step_ticks(&mut app, 11);

            app.world_mut()
                .resource_mut::<Messages<HitAttemptMessage>>()
                .write(HitAttemptMessage {
                    attacker: be,
                    defender: pe,
                    move_id: special,
                    damage: def.damage,
                    poise_damage: def.poise_damage,
                    parryable: def.parryable,
                    unblockable: def.unblockable,
                    hit_point: Vec3::ZERO,
                    attack_dir: Vec3::Z,
                });
            step_ticks(&mut app, 1);

            assert_eq!(
                app.world().get::<Health>(pe).unwrap().current,
                1000.0,
                "{} must be cleanly evadable via dodge-roll i-frames",
                special.as_str()
            );
        }
    }
}

/// Verifies a Poise Break stagger likewise allows strictly ONE Riposte execution and transitions
/// Vaelor cleanly back to Locomotion afterward (with no repeat riposte window).
#[test]
fn poise_break_allows_strictly_one_riposte_and_recovers_to_locomotion() {
    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);
    let be = boss_entity(&mut app);
    let cfg = app.world().resource::<CombatConfig>().clone();

    app.world_mut()
        .get_mut::<Transform>(be)
        .unwrap()
        .translation = Vec3::new(0.0, 1.38, 0.0);
    app.world_mut().get_mut::<Transform>(be).unwrap().rotation =
        Quat::from_rotation_y(std::f32::consts::PI);
    app.world_mut()
        .get_mut::<Transform>(pe)
        .unwrap()
        .translation = Vec3::new(0.0, 0.94, 1.9);
    step_ticks(&mut app, 1);

    // Break Vaelor's 120 poise with 2 Heavy1 hits
    for _ in 0..2 {
        app.world_mut()
            .resource_mut::<Messages<HitAttemptMessage>>()
            .write(HitAttemptMessage {
                attacker: pe,
                defender: be,
                move_id: AttackId::Heavy1,
                damage: 240.0,
                poise_damage: 72.0,
                parryable: true,
                unblockable: false,
                hit_point: Vec3::ZERO,
                attack_dir: Vec3::NEG_Z,
            });
        step_ticks(&mut app, 5);
    }

    assert!(matches!(
        app.world().get::<ActionState>(be).unwrap(),
        ActionState::Staggered {
            riposte_vulnerable: true,
            ..
        }
    ));
    let hp_before_riposte = app.world().get::<Health>(be).unwrap().current;

    // Trigger single Riposte
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .light_attack_just_pressed = true;
    step_ticks(&mut app, 1);
    assert!(matches!(
        app.world().get::<ActionState>(pe).unwrap(),
        ActionState::Riposte { .. }
    ));
    assert!(matches!(
        app.world().get::<ActionState>(be).unwrap(),
        ActionState::Riposted { .. }
    ));

    // Finish entire Riposte duration (including heavy hitstop)
    step_ticks(&mut app, 92);
    let hp_after = app.world().get::<Health>(be).unwrap().current;
    assert!(
        (hp_after - (hp_before_riposte - cfg.riposte_damage)).abs() < 1e-2,
        "Expected single riposte damage ({}), hp {} -> {}",
        cfg.riposte_damage,
        hp_before_riposte,
        hp_after
    );
    assert!(matches!(
        app.world().get::<ActionState>(be).unwrap(),
        ActionState::Locomotion
    ));

    // Confirm another LightAttack does NOT start a second Riposte
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .light_attack_just_pressed = true;
    step_ticks(&mut app, 1);
    assert!(matches!(
        app.world().get::<ActionState>(pe).unwrap(),
        ActionState::Attack {
            move_id: AttackId::Light1,
            ..
        }
    ));
}

/// Verifies both Player and Vaelor are 100% invulnerable to hits during the Phase 3 cutscene,
/// combat resumes cleanly afterward, and Phase 3 maintains true Dark Souls boss super-armor rules
/// (no regular `HitStun`; poise-break and parryable `DemonicEmberRampage` still stagger cleanly).
#[test]
fn phase3_cutscene_invulnerability_and_phase3_boss_super_armor_rules() {
    use ashbound::combat::state::BossCutsceneState;

    let mut app = make_combat_test_app();
    let pe = player_entity(&mut app);
    let be = boss_entity(&mut app);

    // Drop Vaelor to 34% HP to trigger the Phase 3 cutscene
    app.world_mut().get_mut::<Health>(be).unwrap().current = 2600.0 * 0.34;
    step_ticks(&mut app, 2);
    assert!(app.world().resource::<BossCutsceneState>().active);
    assert!(matches!(
        app.world().get::<ActionState>(be).unwrap(),
        ActionState::Phase3Cutscene { .. }
    ));

    let boss_hp_cutscene = app.world().get::<Health>(be).unwrap().current;
    let player_hp_cutscene = app.world().get::<Health>(pe).unwrap().current;

    // Hits against BOTH Vaelor and Player during cutscene must be ignored (0 damage)
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: pe,
            defender: be,
            move_id: AttackId::Heavy1,
            damage: 240.0,
            poise_damage: 72.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::NEG_Z,
        });
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: be,
            defender: pe,
            move_id: AttackId::Cleave1,
            damage: 210.0,
            poise_damage: 35.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::Z,
        });
    step_ticks(&mut app, 3);
    assert_eq!(
        app.world().get::<Health>(be).unwrap().current,
        boss_hp_cutscene,
        "Vaelor must be invulnerable during Phase 3 cutscene"
    );
    assert_eq!(
        app.world().get::<Health>(pe).unwrap().current,
        player_hp_cutscene,
        "Player must be invulnerable during Phase 3 cutscene"
    );

    // Advance past extended Phase 3 cutscene end (~12.8s)
    let cutscene_ticks =
        (ashbound::combat::state::PHASE3_CUTSCENE_DURATION_S * 60.0).ceil() as usize + 18;
    step_ticks(&mut app, cutscene_ticks);
    assert!(!app.world().resource::<BossCutsceneState>().active);
    assert_eq!(app.world().get::<BossVaelor>(be).unwrap().phase, 3);

    // Normal light hit in Phase 3 deals HP damage cleanly WITHOUT causing regular HitStun (super-armor!)
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: pe,
            defender: be,
            move_id: AttackId::Light1,
            damage: 110.0,
            poise_damage: 28.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::NEG_Z,
        });
    step_ticks(&mut app, 2);
    assert!(
        (app.world().get::<Health>(be).unwrap().current - (boss_hp_cutscene - 110.0)).abs() < 1e-2,
        "Damage must resume cleanly after Phase 3 cutscene ends"
    );
    assert!(
        !matches!(
            app.world().get::<ActionState>(be).unwrap(),
            ActionState::HitStun { .. }
        ),
        "Phase 3 Vaelor must maintain Dark Souls boss super-armor (no regular HitStun)"
    );

    // Parryable Phase 3 signature move (`DemonicEmberRampage`) must still stagger Vaelor on timed parry!
    app.world_mut()
        .resource_mut::<PlayerInputState>()
        .parry_just_pressed = true;
    step_ticks(&mut app, 9);
    app.world_mut()
        .resource_mut::<Messages<HitAttemptMessage>>()
        .write(HitAttemptMessage {
            attacker: be,
            defender: pe,
            move_id: AttackId::DemonicEmberRampage,
            damage: 325.0,
            poise_damage: 58.0,
            parryable: true,
            unblockable: false,
            hit_point: Vec3::ZERO,
            attack_dir: Vec3::Z,
        });
    step_ticks(&mut app, 1);
    assert!(
        matches!(
            app.world().get::<ActionState>(be).unwrap(),
            ActionState::Staggered {
                riposte_vulnerable: true,
                ..
            }
        ),
        "Parrying DemonicEmberRampage in Phase 3 must stagger Vaelor into riposte opening"
    );
}
