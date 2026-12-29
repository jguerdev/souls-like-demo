//! Checks the optional, git-ignored character art: where it is looked up, that it can't be
//! committed by accident, and that its clips line up with combat. None of it needs the files.

use std::f32::consts::{PI, TAU};
use std::fs;

use ashbound::animation::clips::{Clip, ClipMix, attack_clip, clip_mix, remap};
use ashbound::animation::gltf_rig::{PLAYER_GLB_ASSET, preferred_model_path};
use ashbound::animation::locomotion::LocomotionAnimState;
use ashbound::combat::state::{ActionState, AttackId, CombatConfig, MoveTable};
use bevy::prelude::*;

const PLAYER_ATTACKS: [AttackId; 5] = [
    AttackId::Light1,
    AttackId::Light2,
    AttackId::Light3,
    AttackId::Heavy1,
    AttackId::RollAttack,
];

fn mix(state: &ActionState, loco: &LocomotionAnimState) -> ClipMix {
    clip_mix(
        12.3,
        state,
        loco,
        &CombatConfig::default(),
        &MoveTable::default(),
    )
}

fn attack(move_id: AttackId, elapsed: f32) -> ActionState {
    ActionState::Attack {
        move_id,
        elapsed,
        lunge_dir: Vec3::ZERO,
        hitbox_opened: false,
        hitbox_closed: false,
        combo_chained: false,
    }
}

#[test]
fn private_models_win_and_missing_ones_fall_back() {
    let root = std::env::temp_dir().join(format!("ashbound-art-{}", std::process::id()));
    let public = root.join("models");
    let private = root.join("private/models");
    fs::create_dir_all(&public).unwrap();
    fs::create_dir_all(&private).unwrap();

    assert_eq!(preferred_model_path(&root, PLAYER_GLB_ASSET), None);
    fs::write(public.join("player.glb"), b"x").unwrap();
    assert_eq!(
        preferred_model_path(&root, PLAYER_GLB_ASSET).as_deref(),
        Some("models/player.glb")
    );
    fs::write(private.join("player.glb"), b"x").unwrap();
    assert_eq!(
        preferred_model_path(&root, PLAYER_GLB_ASSET).as_deref(),
        Some("private/models/player.glb")
    );
    fs::remove_dir_all(&root).unwrap();
}

#[test]
fn private_art_is_git_ignored() {
    let ignore = fs::read_to_string(".gitignore").unwrap();
    assert!(ignore.lines().any(|l| l.trim() == "/assets/private/"));
}

/// The clip's strike must cover exactly the frames in which the hitbox is live.
#[test]
fn attack_clips_strike_during_the_active_window() {
    let moves = MoveTable::default();
    let loco = LocomotionAnimState::default();
    for id in PLAYER_ATTACKS {
        let (clip, [start, strike, strike_end, end]) = attack_clip(id).expect("player attack");
        assert!(start < strike && strike < strike_end && strike_end < end);
        let def = moves.get(id);
        for (elapsed, expected) in [
            (0.0, start),
            (def.active_start, strike),
            (def.active_end, strike_end),
            (def.total_duration, end),
            (def.total_duration + 1.0, end),
        ] {
            let shown = mix(&attack(id, elapsed), &loco);
            assert_eq!(shown.weight[clip as usize], 1.0);
            let time = shown.time[clip as usize];
            assert!(
                (time - expected).abs() < 1e-4,
                "{id:?} at {elapsed}: {time}"
            );
        }
    }
    assert!(attack_clip(AttackId::Cleave1).is_none());
}

#[test]
fn remap_is_monotonic_and_clamped() {
    let points = [(0.0, 0.5), (1.0, 2.0), (3.0, 2.5)];
    assert_eq!(remap(-1.0, &points), 0.5);
    assert_eq!(remap(0.5, &points), 1.25);
    assert_eq!(remap(9.0, &points), 2.5);
}

#[test]
fn locomotion_weights_always_add_up() {
    for (x, y) in [(0.0, 1.0), (0.0, 8.2), (0.0, -3.0), (3.0, 0.0), (-3.0, 3.0)] {
        for blend in [0.0, 0.4, 1.0] {
            let loco = LocomotionAnimState {
                smooth_local_vel: Vec2::new(x, y),
                smooth_speed: x.hypot(y),
                move_blend: blend,
                sprint_blend: 0.3,
                ..default()
            };
            let shown = mix(&ActionState::Locomotion, &loco);
            let sum: f32 = shown.weight.iter().sum();
            assert!((sum - 1.0).abs() < 1e-4, "({x}, {y}) x{blend}: {sum}");
            assert!((shown.weight[Clip::Idle as usize] - (1.0 - blend)).abs() < 1e-4);
        }
    }
}

/// Footstep sounds play at phase 0 and PI, so the run has to repeat after a full cycle and not
/// after half of one.
#[test]
fn strides_follow_the_gait_phase() {
    let at = |phase: f32| {
        let loco = LocomotionAnimState {
            smooth_local_vel: Vec2::new(0.0, 5.0),
            smooth_speed: 5.0,
            move_blend: 1.0,
            cycle_phase: phase,
            ..default()
        };
        mix(&ActionState::Locomotion, &loco).time[Clip::Run as usize]
    };
    assert!((at(0.3) - at(0.3 + TAU)).abs() < 1e-3);
    assert!((at(0.3) - at(0.3 + PI)).abs() > 0.3);
}
