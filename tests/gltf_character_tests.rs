use std::collections::HashMap;
use std::fs;
use std::path::Path;

use ashbound::animation::{
    BOSS_PHASE3_LEG_LENGTH_M, BOSS_PHASE12_LEG_LENGTH_M, BoneRestPose, LocomotionAnimState,
    PLAYER_LEG_LENGTH_M, RIG_FLOOR_CLEARANCE, build_humanoid_bones, compute_limb_neutral_offsets,
    compute_weapon_socket_rotation, evaluate_combatant_pose,
    evaluate_combatant_pose_with_locomotion, locomotion_pose_distance, resolve_bone_by_aliases,
};
use ashbound::combat::state::{ActionState, AttackId, CombatConfig, MoveTable};
use ashbound::telemetry::RunConfig;
use bevy::prelude::*;
use serde_json::Value;

/// Parses the JSON header chunk of a binary glTF 2.0 (`.glb`) file on disk.
fn parse_glb_json(path: &Path) -> Value {
    let bytes = fs::read(path).expect("GLB file must exist on disk");
    assert!(bytes.len() > 28, "GLB file too small: {}", path.display());
    assert_eq!(&bytes[0..4], b"glTF", "Invalid glTF magic header");
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(version, 2, "Expected glTF 2.0");
    let chunk_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let chunk_type = u32::from_le_bytes(bytes[16..20].try_into().unwrap());
    assert_eq!(chunk_type, 0x4E4F_534A, "Expected JSON chunk");
    serde_json::from_slice(&bytes[20..20 + chunk_len]).expect("Valid glTF JSON chunk")
}

/// Verifies all rigged character & weapon `.glb` assets and license documentation exist on disk,
/// carry valid glTF 2.0 headers, skinned 53-bone humanoid armatures (including 5 articulated fingers
/// per hand), and embedded PBR images.
#[test]
fn character_and_weapon_glbs_are_valid_skinned_pbr_assets() {
    assert!(
        Path::new("assets/models/LICENSES.md").exists(),
        "assets/models/LICENSES.md must document CC0 upstream sources"
    );

    for (rel_path, expect_skin, min_images) in [
        ("assets/models/player.glb", true, 8usize),
        ("assets/models/boss.glb", true, 6usize),
        ("assets/models/boss_phase3.glb", true, 12usize),
        ("assets/models/paladin_axe.glb", false, 4usize),
        ("assets/models/paladin_shield.glb", false, 3usize),
        ("assets/models/vaelor_greatsword.glb", false, 3usize),
    ] {
        let g = parse_glb_json(Path::new(rel_path));
        let images = g["images"].as_array().expect("GLB must embed PBR images");
        assert!(
            images.len() >= min_images,
            "{rel_path} should embed >= {min_images} PBR images, found {}",
            images.len()
        );
        let meshes = g["meshes"].as_array().expect("GLB must contain meshes");
        assert!(!meshes.is_empty(), "{rel_path} must contain meshes");

        if expect_skin {
            let skins = g["skins"]
                .as_array()
                .expect("Character GLB must be skinned");
            assert_eq!(skins.len(), 1, "{rel_path} must have humanoid skin");
            let joints = skins[0]["joints"].as_array().expect("Skin joints");
            assert_eq!(
                joints.len(),
                53,
                "{rel_path} must have 53 humanoid game_engine bones (incl. 5 fingers/hand)"
            );
            let nodes = g["nodes"].as_array().expect("GLB nodes");
            let joint_names: Vec<&str> = joints
                .iter()
                .filter_map(|j| nodes[j.as_u64()? as usize]["name"].as_str())
                .collect();
            for required in [
                "Root",
                "pelvis",
                "spine_01",
                "spine_03",
                "neck_01",
                "head",
                "upperarm_l",
                "lowerarm_l",
                "hand_l",
                "upperarm_r",
                "lowerarm_r",
                "hand_r",
                "thumb_01_r",
                "index_01_r",
                "middle_01_r",
                "ring_01_r",
                "pinky_01_r",
                "thigh_l",
                "calf_l",
                "foot_l",
                "thigh_r",
                "calf_r",
                "foot_r",
            ] {
                assert!(
                    joint_names.contains(&required),
                    "{rel_path} missing required humanoid bone '{required}'"
                );
            }
        }
    }
}

/// Verifies `BoneRestPose::apply_char_delta` preserves identity rest pose and applies arbitrary
/// character-space rotations accurately regardless of parent Blender bone roll.
#[test]
fn bone_rest_pose_conjugate_transform_is_exact_under_arbitrary_roll() {
    let parent_roll = Quat::from_euler(EulerRot::YXZ, 0.73, -0.41, 1.28);
    let rest_local = Quat::from_euler(EulerRot::XYZ, 0.32, -0.85, 0.44);
    let rest_model = (parent_roll * rest_local).normalize();
    let bone = BoneRestPose {
        entity: Entity::from_raw_u32(1).unwrap(),
        rest_local_rot: rest_local,
        parent_rest_model_rot: parent_roll,
        rest_model_rot: rest_model,
        rest_local_pos: Vec3::ZERO,
    };

    // Positive path 1: identity delta preserves exact rest local rotation
    let id_rot = bone.apply_char_delta(Quat::IDENTITY);
    assert!(
        id_rot.angle_between(rest_local) < 1e-5,
        "Identity delta must preserve rest_local_rot"
    );

    // Positive path 2: character-space rotation around X yields exact `delta * rest_model` in model space
    let delta_char = Quat::from_rotation_x(0.85);
    let new_local = bone.apply_char_delta(delta_char);
    let achieved_model = (parent_roll * new_local).normalize();
    let expected_model = (delta_char * rest_model).normalize();
    assert!(
        achieved_model.angle_between(expected_model) < 1e-4,
        "Expected model rot {expected_model:?}, got {achieved_model:?}"
    );
}

/// Verifies canonical humanoid bone lookup (including Mixamo aliases & negative missing-bone path),
/// A-pose neutral limb calibration, and geometric 5-finger grip curl axes.
#[test]
fn humanoid_bone_resolver_and_five_finger_curl_axes_are_valid() {
    let mut by_name: HashMap<String, BoneRestPose> = HashMap::new();
    let mut positions: HashMap<Entity, Vec3> = HashMap::new();
    let mut next_id = 10u32;

    let mut add_bone = |name: &str, pos: Vec3, model_rot: Quat| {
        let e = Entity::from_raw_u32(next_id).unwrap();
        next_id += 1;
        by_name.insert(
            name.to_lowercase(),
            BoneRestPose {
                entity: e,
                rest_local_rot: model_rot,
                parent_rest_model_rot: Quat::IDENTITY,
                rest_model_rot: model_rot,
                rest_local_pos: pos,
            },
        );
        positions.insert(e, pos);
    };

    // Right arm in MakeHuman A-pose (+42 deg out from -Y)
    let a_pose_r = Quat::from_rotation_arc(Vec3::Y, Vec3::new(0.67, -0.74, 0.0).normalize());
    let a_pose_l = Quat::from_rotation_arc(Vec3::Y, Vec3::new(-0.67, -0.74, 0.0).normalize());
    add_bone("pelvis", Vec3::new(0.0, 0.98, 0.0), Quat::IDENTITY);
    add_bone("head", Vec3::new(0.0, 1.65, 0.0), Quat::IDENTITY);
    add_bone("upperarm_r", Vec3::new(0.21, 1.44, 0.0), a_pose_r);
    add_bone("lowerarm_r", Vec3::new(0.39, 1.25, 0.0), a_pose_r);
    add_bone("hand_r", Vec3::new(0.53, 1.12, -0.22), a_pose_r);
    add_bone("upperarm_l", Vec3::new(-0.21, 1.44, 0.0), a_pose_l);
    add_bone("lowerarm_l", Vec3::new(-0.39, 1.25, 0.0), a_pose_l);
    add_bone("hand_l", Vec3::new(-0.53, 1.12, -0.22), a_pose_l);

    let finger_rot = Quat::from_rotation_arc(Vec3::Y, Vec3::new(0.1, -0.5, -0.85).normalize());
    for side in ["_r", "_l"] {
        for f in ["thumb", "index", "middle", "ring", "pinky"] {
            for seg in 1..=3 {
                add_bone(
                    &format!("{f}_0{seg}{side}"),
                    Vec3::new(if side == "_r" { 0.56 } else { -0.56 }, 1.07, -0.32),
                    finger_rot,
                );
            }
        }
    }

    let hb = build_humanoid_bones(&by_name, &positions);
    assert!(hb.pelvis.is_some());
    assert!(hb.head.is_some());
    assert!(hb.hand_r.is_some());
    assert!(hb.hand_l.is_some());
    assert_eq!(
        hb.right_fingers.len(),
        15,
        "All 15 right finger bones mapped"
    );
    assert_eq!(hb.left_fingers.len(), 15, "All 15 left finger bones mapped");

    for fc in hb.right_fingers.iter().chain(hb.left_fingers.iter()) {
        assert!(
            (fc.char_curl_axis.length() - 1.0).abs() < 1e-4,
            "Finger curl axis must be unit length"
        );
        assert!(fc.grip_curl_rad > 0.2, "Grip curl angle must be positive");
    }

    // Negative path: unknown alias resolves to None
    assert!(resolve_bone_by_aliases(&by_name, &["nonexistent_bone_xyz"]).is_none());

    // A-pose neutral calibration maps upperarm_r cleanly onto straight down (Vec3::NEG_Y)
    let neutral = compute_limb_neutral_offsets(&hb);
    let rest_dir = (a_pose_r * Vec3::Y).normalize();
    let calibrated_dir = (neutral.upperarm_r_to_down * rest_dir).normalize();
    assert!(
        calibrated_dir.dot(Vec3::NEG_Y) > 0.999,
        "A-pose upperarm_r must calibrate cleanly to -Y, got {calibrated_dir:?}"
    );
}

/// Verifies shared `evaluate_combatant_pose` emits valid finite poses and reactive emissives
/// for both Paladin (Parry window glow) and Vaelor (Phase 2 ember core + Death eye extinguish).
#[test]
fn combatant_pose_evaluator_drives_parry_and_phase2_emissives() {
    let cfg = CombatConfig::default();
    let moves = MoveTable::default();

    let parry_pose = evaluate_combatant_pose(
        1.0,
        false,
        1,
        1.0,
        0.0,
        &ActionState::Parry { elapsed: 0.14 },
        None,
        &cfg,
        &moves,
    );
    assert!(
        parry_pose.shield_emissive.blue > 5.0,
        "Active parry window must illuminate Paladin heater shield"
    );
    assert!(parry_pose.root_offset.is_finite());

    let p1_boss = evaluate_combatant_pose(
        1.0,
        true,
        1,
        1.0,
        0.0,
        &ActionState::Locomotion,
        None,
        &cfg,
        &moves,
    );
    let p2_boss = evaluate_combatant_pose(
        1.0,
        true,
        2,
        1.0,
        0.0,
        &ActionState::Locomotion,
        None,
        &cfg,
        &moves,
    );
    assert!(
        p2_boss.ember_core_emissive.red > p1_boss.ember_core_emissive.red * 3.0,
        "Vaelor Phase 2 must intensify greatsword ember fuller glow"
    );

    let attack_pose = evaluate_combatant_pose(
        2.0,
        true,
        2,
        1.0,
        0.0,
        &ActionState::Attack {
            move_id: AttackId::OverheadSlam,
            elapsed: 0.90,
            lunge_dir: Vec3::Z,
            hitbox_opened: true,
            hitbox_closed: false,
            combo_chained: false,
        },
        None,
        &cfg,
        &moves,
    );
    assert!(attack_pose.right_arm_rot.is_normalized());
    assert!(attack_pose.torso_rot.is_normalized());
}

/// Verifies screenshot & inspection camera CLI flags parse cleanly alongside existing flags.
#[test]
fn run_config_parses_screenshot_and_inspect_view_flags() {
    let cfg = RunConfig::parse_from_args([
        "--smoke-frames",
        "120",
        "--screenshot-frame",
        "60",
        "--screenshot-out",
        "logs/test_shot.png",
        "--inspect-view=player",
        "--combat-trace",
    ]);
    assert_eq!(cfg.smoke_frames, Some(120));
    assert_eq!(cfg.screenshot_frame, Some(60));
    assert_eq!(cfg.screenshot_out.to_str(), Some("logs/test_shot.png"));
    assert_eq!(cfg.inspect_view.as_deref(), Some("player"));
    assert!(cfg.combat_trace);
    assert!(!cfg.headless);
}

/// Verifies `assets/models/boss_phase3.glb` uses the exact 53-bone `game_engine` skeleton as
/// `boss.glb`, resolves all canonical humanoid bones + 30 finger bones, embeds `VaelorPhase3Skin`
/// with ember emissive texture, omits ripped upper armor, and stands noticeably taller (~3.32m).
#[test]
fn boss_phase3_glb_is_muscular_larger_and_shares_canonical_53_bone_rig() {
    let p1 = parse_glb_json(Path::new("assets/models/boss.glb"));
    let p3 = parse_glb_json(Path::new("assets/models/boss_phase3.glb"));

    let p1_nodes = p1["nodes"].as_array().unwrap();
    let p3_nodes = p3["nodes"].as_array().unwrap();
    let p1_joints: Vec<&str> = p1["skins"][0]["joints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| {
            p1_nodes[j.as_u64().unwrap() as usize]["name"]
                .as_str()
                .unwrap()
        })
        .collect();
    let p3_joints: Vec<&str> = p3["skins"][0]["joints"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| {
            p3_nodes[j.as_u64().unwrap() as usize]["name"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(
        p1_joints, p3_joints,
        "boss_phase3.glb must share the exact 53-bone game_engine skeleton order with boss.glb"
    );

    // Verify canonical bone resolver + 15+15 finger grip controls resolve identically
    let mut by_name: HashMap<String, BoneRestPose> = HashMap::new();
    let mut positions: HashMap<Entity, Vec3> = HashMap::new();
    for (idx, jname) in p3_joints.iter().enumerate() {
        let e = Entity::from_raw_u32((idx + 1) as u32).unwrap();
        let rot = Quat::from_rotation_arc(Vec3::Y, Vec3::new(0.2, -0.9, -0.3).normalize());
        by_name.insert(
            jname.to_lowercase(),
            BoneRestPose {
                entity: e,
                rest_local_rot: rot,
                parent_rest_model_rot: Quat::IDENTITY,
                rest_model_rot: rot,
                rest_local_pos: Vec3::ZERO,
            },
        );
        positions.insert(e, Vec3::ZERO);
    }
    let hb = build_humanoid_bones(&by_name, &positions);
    assert!(hb.pelvis.is_some() && hb.head.is_some() && hb.hand_r.is_some() && hb.hand_l.is_some());
    assert_eq!(hb.right_fingers.len(), 15);
    assert_eq!(hb.left_fingers.len(), 15);

    // Verify bare-chested muscular material with emissive ember veins & omitted upper armor
    let mats = p3["materials"].as_array().unwrap();
    let skin_mat = mats
        .iter()
        .find(|m| m["name"].as_str() == Some("VaelorPhase3Skin"))
        .expect("boss_phase3.glb must define VaelorPhase3Skin material");
    assert!(
        skin_mat.get("emissiveTexture").is_some(),
        "VaelorPhase3Skin must embed a glowing molten ember-vein emissive texture"
    );

    let root_idx = p3["scenes"][0]["nodes"][0].as_u64().unwrap() as usize;
    let active_mesh_names: Vec<&str> = p3_nodes[root_idx]["children"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|ci| p3_nodes[ci.as_u64()? as usize]["name"].as_str())
        .collect();
    assert!(active_mesh_names.contains(&"HumanBody"));
    assert!(!active_mesh_names.contains(&"Vaelor_Cuirass"));
    assert!(!active_mesh_names.contains(&"Vaelor_Pauldron_Left_Plates"));
    assert!(!active_mesh_names.contains(&"Vaelor_Pauldron_Right_Plates"));

    // Verify Phase 3 colossus stands noticeably taller (> 3.15m vs boss.glb's 2.86m)
    let p1_pos_acc = p1["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
        .as_u64()
        .unwrap() as usize;
    let p3_pos_acc = p3["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
        .as_u64()
        .unwrap() as usize;
    let p1_max_y = p1["accessors"][p1_pos_acc]["max"][1].as_f64().unwrap();
    let p3_max_y = p3["accessors"][p3_pos_acc]["max"][1].as_f64().unwrap();
    assert!(
        p3_max_y > p1_max_y * 1.12,
        "boss_phase3.glb must stand noticeably taller than boss.glb ({p1_max_y:.2}m -> {p3_max_y:.2}m)"
    );

    // Verify VaelorPhase3Skin embedded albedo has authentic dark-brown skin luminance (warm R > G > B)
    let p3_bytes = fs::read("assets/models/boss_phase3.glb").unwrap();
    let p3_json_len = u32::from_le_bytes(p3_bytes[12..16].try_into().unwrap()) as usize;
    let bin_off = 20 + p3_json_len + 8;
    let bin_slice = &p3_bytes[bin_off..];
    let decode_tex = |tex_idx: usize| -> bevy::image::Image {
        let img_idx = p3["textures"][tex_idx]["source"].as_u64().unwrap() as usize;
        let bv_idx = p3["images"][img_idx]["bufferView"].as_u64().unwrap() as usize;
        let bv = &p3["bufferViews"][bv_idx];
        let off = bv["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = bv["byteLength"].as_u64().unwrap() as usize;
        bevy::image::Image::from_buffer(
            &bin_slice[off..off + len],
            bevy::image::ImageType::Extension("png"),
            bevy::image::CompressedImageFormats::NONE,
            true,
            bevy::image::ImageSampler::Default,
            bevy::asset::RenderAssetUsages::MAIN_WORLD,
        )
        .expect("Embedded PNG texture must decode cleanly")
    };

    let alb_tex_idx = skin_mat["pbrMetallicRoughness"]["baseColorTexture"]["index"]
        .as_u64()
        .unwrap() as usize;
    let emi_tex_idx = skin_mat["emissiveTexture"]["index"].as_u64().unwrap() as usize;
    let alb_img = decode_tex(alb_tex_idx);
    let emi_img = decode_tex(emi_tex_idx);
    let alb_data = alb_img.data.as_ref().expect("albedo pixel data");
    let emi_data = emi_img.data.as_ref().expect("emissive pixel data");
    let mut r_sum = 0.0_f64;
    let mut g_sum = 0.0_f64;
    let mut b_sum = 0.0_f64;
    let mut count = 0_u64;
    for (ap, ep) in alb_data
        .as_chunks::<4>()
        .0
        .iter()
        .zip(emi_data.as_chunks::<4>().0.iter())
    {
        // Sample non-ember skin pixels only
        if ep[0] < 20 && ep[1] < 20 && ep[2] < 20 {
            r_sum += ap[0] as f64 / 255.0;
            g_sum += ap[1] as f64 / 255.0;
            b_sum += ap[2] as f64 / 255.0;
            count += 1;
        }
    }
    assert!(
        count > 10_000,
        "Expected extensive non-ember dark skin area"
    );
    let r_avg = r_sum / count as f64;
    let g_avg = g_sum / count as f64;
    let b_avg = b_sum / count as f64;
    let srgb_luma = 0.2126 * r_avg + 0.7152 * g_avg + 0.0722 * b_avg;
    assert!(
        (0.08..=0.32).contains(&srgb_luma),
        "VaelorPhase3Skin non-ember sRGB luminance must sit in authentic dark-skin range (0.08..=0.32), got {srgb_luma:.3} (rgb=[{r_avg:.3}, {g_avg:.3}, {b_avg:.3}])"
    );
    assert!(
        r_avg > g_avg && g_avg > b_avg,
        "VaelorPhase3Skin must have warm natural dark-brown undertones (R > G > B), got rgb=[{r_avg:.3}, {g_avg:.3}, {b_avg:.3}]"
    );

    // Verify Phase 3 reverse-grip weapon socket orientation flips the blade opposite to Phase 1/2 forward grip
    let hand_r = hb.hand_r.expect("hand_r bone");
    let fwd_rot = compute_weapon_socket_rotation(hand_r, true, false);
    let rev_rot = compute_weapon_socket_rotation(hand_r, true, true);
    let fwd_blade = (fwd_rot * Vec3::Y).normalize();
    let rev_blade = (rev_rot * Vec3::Y).normalize();
    let grip_dot = fwd_blade.dot(rev_blade);
    assert!(
        grip_dot < -0.45,
        "Phase 3 reverse-grip blade axis must point opposite to Phase 1/2 forward grip (dot < -0.45), got {grip_dot:.3}"
    );
}

/// Verifies continuous phase integration without discontinuities across an idle -> walk -> jog -> sprint
/// speed ramp, distinct 8-way directional footwork (forward, backpedal, left/right strafe), distinct
/// Player vs. Vaelor cadence proportions, full-skeleton articulation, finite transforms, and floor clearance.
#[test]
fn biomechanical_locomotion_gait_is_continuous_directional_and_grounded() {
    let cfg = CombatConfig::default();
    let moves = MoveTable::default();
    let dt = 1.0 / 60.0;

    // 1. Continuous phase integration across idle -> walk -> jog -> sprint speed ramp
    let mut player_loco = LocomotionAnimState::default();
    let mut prev_phase = player_loco.cycle_phase;
    let mut prev_pose_opt = None;
    let mut max_frame_jump = 0.0_f32;

    for step in 0..240 {
        let t = step as f32 * dt;
        // Ramp speed smoothly 0 -> 2.0 (walk) -> 5.4 (jog) -> 8.2 (sprint)
        let speed = if step < 30 {
            0.0
        } else if step < 120 {
            5.4 * ((step - 30) as f32 / 90.0)
        } else {
            5.4 + 2.8 * ((step - 120) as f32 / 120.0)
        };
        player_loco.step(dt, Vec3::new(0.0, 0.0, -speed), 0.0, false, 1, true, 0.0);

        // Wrapped phase delta must always be small and non-negative (zero phase snaps)
        let mut dphase = player_loco.cycle_phase - prev_phase;
        if dphase < -std::f32::consts::PI {
            dphase += std::f32::consts::TAU;
        }
        assert!(
            (-1e-4..0.38).contains(&dphase),
            "Gait phase must advance continuously without popping (step={step}, dphase={dphase})"
        );
        prev_phase = player_loco.cycle_phase;

        let pose = evaluate_combatant_pose_with_locomotion(
            t,
            false,
            1,
            1.0,
            &player_loco,
            &ActionState::Locomotion,
            None,
            &cfg,
            &moves,
        );
        assert!(pose.root_offset.is_finite());
        assert!(pose.pelvis_rot.is_normalized() && pose.pelvis_rot.is_finite());
        assert!(pose.torso_rot.is_normalized() && pose.torso_rot.is_finite());
        assert!(pose.spine_lower_rot.unwrap().is_normalized());
        assert!(pose.spine_mid_rot.unwrap().is_normalized());
        assert!(pose.spine_upper_rot.unwrap().is_normalized());
        assert!(pose.clavicle_l_rot.is_normalized());
        assert!(pose.clavicle_r_rot.is_normalized());
        assert!(pose.left_foot_rot.unwrap().is_normalized());
        assert!(pose.right_foot_rot.unwrap().is_normalized());

        // Knees must stay strictly in anatomical flexion (negative X rotation, never hyperextended!)
        let (lk_x, _, _) = pose.left_shin_rot.to_euler(EulerRot::XYZ);
        let (rk_x, _, _) = pose.right_shin_rot.to_euler(EulerRot::XYZ);
        assert!(
            lk_x <= -0.02 && rk_x <= -0.02,
            "Knees must never hyperextend forward (lk={lk_x}, rk={rk_x})"
        );

        // Grounding invariant: lowest boot sole stays cleanly at floor clearance (no sinking or hovering!)
        let eff_root = (pose.root_rot * pose.pelvis_rot).normalize();
        let mut min_sole_y = f32::INFINITY;
        for (hip, leg_r, shin_r) in [
            (
                Vec3::new(-0.125, 0.90, 0.0),
                pose.left_leg_rot,
                pose.left_shin_rot,
            ),
            (
                Vec3::new(0.125, 0.90, 0.0),
                pose.right_leg_rot,
                pose.right_shin_rot,
            ),
        ] {
            for boot in [
                Vec3::new(0.0, -0.46, 0.08),
                Vec3::new(0.0, -0.46, -0.05),
                Vec3::new(0.0, -0.46, -0.21),
            ] {
                let p = pose.root_offset
                    + eff_root * (hip + leg_r * (Vec3::new(0.0, -0.44, 0.0) + shin_r * boot));
                min_sole_y = min_sole_y.min(p.y);
            }
        }
        assert!(
            (min_sole_y - RIG_FLOOR_CLEARANCE).abs() < 0.03,
            "Stance boot must stay grounded at RIG_FLOOR_CLEARANCE ({RIG_FLOOR_CLEARANCE}), got {min_sole_y}"
        );

        if let Some(prev_pose) = prev_pose_opt {
            max_frame_jump = max_frame_jump.max(locomotion_pose_distance(&prev_pose, &pose));
        }
        prev_pose_opt = Some(pose);
    }
    assert!(
        player_loco.move_blend > 0.95 && player_loco.sprint_blend > 0.90,
        "Speed ramp must smoothly reach full move_blend ({}) and sprint_blend ({})",
        player_loco.move_blend,
        player_loco.sprint_blend
    );
    assert!(
        max_frame_jump < 1.1,
        "Per-frame pose delta across speed transitions must stay smooth (max={max_frame_jump:.3})"
    );

    // 2. Forward, backward, left strafe, and right strafe produce distinct directional poses
    let eval_dir = |world_vel: Vec3| {
        let mut st = LocomotionAnimState {
            cycle_phase: 0.45,
            ..default()
        };
        for _ in 0..45 {
            st.step(dt, world_vel, 0.0, false, 1, true, 0.0);
        }
        st.cycle_phase = 0.85;
        evaluate_combatant_pose_with_locomotion(
            1.0,
            false,
            1,
            1.0,
            &st,
            &ActionState::Locomotion,
            None,
            &cfg,
            &moves,
        )
    };
    let pose_fwd = eval_dir(Vec3::new(0.0, 0.0, -5.0));
    let pose_back = eval_dir(Vec3::new(0.0, 0.0, 4.2));
    let pose_left = eval_dir(Vec3::new(-4.5, 0.0, 0.0));
    let pose_right = eval_dir(Vec3::new(4.5, 0.0, 0.0));

    assert!(
        locomotion_pose_distance(&pose_fwd, &pose_back) > 0.45,
        "Forward walk and backpedal must produce distinct leg/hip poses"
    );
    assert!(
        locomotion_pose_distance(&pose_fwd, &pose_left) > 0.45,
        "Forward walk and left strafe must produce distinct leg/hip poses"
    );
    assert!(
        locomotion_pose_distance(&pose_left, &pose_right) > 0.45,
        "Left strafe and right strafe must produce distinct directional poses"
    );

    // 3. Player vs. Vaelor (Phase 1/2 & Phase 3) have distinct cadence & stride proportions
    let omega_player = LocomotionAnimState::stride_omega(4.0, PLAYER_LEG_LENGTH_M);
    let omega_boss_p12 = LocomotionAnimState::stride_omega(4.0, BOSS_PHASE12_LEG_LENGTH_M);
    let omega_boss_p3 = LocomotionAnimState::stride_omega(4.0, BOSS_PHASE3_LEG_LENGTH_M);
    assert!(
        omega_player > omega_boss_p12 * 1.4,
        "Paladin stride frequency ({omega_player:.2}) must be faster than towering Vaelor P1/2 ({omega_boss_p12:.2})"
    );
    assert!(
        omega_boss_p12 > omega_boss_p3 * 1.1,
        "Vaelor P3 colossus ({omega_boss_p3:.2}) must have slower, heavier cadence than P1/2 ({omega_boss_p12:.2})"
    );

    // Verify boss P1/2 and P3 evaluate distinct weapon/arm silhouettes during stalking locomotion
    let mut boss_loco = LocomotionAnimState::default();
    for _ in 0..45 {
        boss_loco.step(
            dt,
            Vec3::new(0.0, 0.0, 3.4),
            std::f32::consts::PI,
            true,
            1,
            true,
            0.0,
        );
    }
    let boss_p1 = evaluate_combatant_pose_with_locomotion(
        1.0,
        true,
        1,
        1.0,
        &boss_loco,
        &ActionState::Locomotion,
        None,
        &cfg,
        &moves,
    );
    let boss_p3 = evaluate_combatant_pose_with_locomotion(
        1.0,
        true,
        3,
        1.0,
        &boss_loco,
        &ActionState::Locomotion,
        None,
        &cfg,
        &moves,
    );
    assert!(
        boss_p1.right_arm_rot.angle_between(boss_p3.right_arm_rot) > 0.35,
        "Vaelor Phase 3 reverse-grip stalk must differ cleanly from Phase 1/2 heavy carry"
    );
    assert!(
        boss_p1.pelvis_rot.angle_between(Quat::IDENTITY) > 0.01,
        "Vaelor heavy stride must articulate pelvic weight shift & counter-rotation"
    );
}

#[test]
fn surface_glow_keeps_its_ranking_without_clipping() {
    use ashbound::animation::gltf_rig::{WEAPON_GLOW_CEILING, tempered_glow};
    let mut last = -1.0;
    for strength in [0.0, 1.0, 6.0, 18.0, 40.0] {
        let glow = tempered_glow(
            LinearRgba::new(strength, strength * 0.4, strength * 0.1, 1.0),
            WEAPON_GLOW_CEILING,
        );
        assert!(glow.red > last, "a stronger telegraph must look stronger");
        assert!(glow.red < WEAPON_GLOW_CEILING);
        assert!(
            glow.green <= glow.red * 0.4 + 1e-5,
            "the color must stay a forge orange"
        );
        last = glow.red;
    }
}
