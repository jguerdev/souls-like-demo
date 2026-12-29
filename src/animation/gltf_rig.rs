use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI};
use std::path::Path;
use std::time::{Duration, Instant};

use bevy::ecs::system::SystemParam;
use bevy::gltf::{Gltf, GltfMaterialName};
use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use bevy::world_serialization::WorldAssetRoot;
use tracing::{debug, info, warn};

use crate::animation::EvaluatedCombatPose;
use crate::animation::locomotion::LocomotionAnimState;
use crate::arena::{ArenaMaterials, generate_rgba8_mipmaps};
use crate::boss::BossVaelor;
use crate::combat::state::{
    ActionState, BossCutsceneState, CombatConfig, HitReaction, MoveTable, PHASE3_SWORD_EXTRACT_S,
};
use crate::enemy::EnemyBody;
use crate::player::{Player, PlayerLocomotion};

/// Paths for optional external rigged humanoid & weapon glTF assets relative to `assets/`.
pub const PLAYER_GLB_ASSET: &str = "models/player.glb";
pub const BOSS_GLB_ASSET: &str = "models/boss.glb";
pub const BOSS_PHASE3_GLB_ASSET: &str = "models/boss_phase3.glb";
pub const PALADIN_AXE_GLB_ASSET: &str = "models/paladin_axe.glb";
pub const PALADIN_SHIELD_GLB_ASSET: &str = "models/paladin_shield.glb";
pub const VAELOR_GREATSWORD_GLB_ASSET: &str = "models/vaelor_greatsword.glb";

/// Tracks optional external `.glb` glTF handles for characters and bone-socketed weapons.
#[derive(Resource, Default)]
pub struct OptionalGltfModels {
    pub player_gltf: Option<Handle<Gltf>>,
    pub boss_gltf: Option<Handle<Gltf>>,
    pub boss_phase3_gltf: Option<Handle<Gltf>>,
    pub paladin_axe_gltf: Option<Handle<Gltf>>,
    pub paladin_shield_gltf: Option<Handle<Gltf>>,
    pub vaelor_greatsword_gltf: Option<Handle<Gltf>>,
    pub player_spawned: bool,
    pub boss_spawned: bool,
    pub boss_phase3_spawned: bool,
}

/// Rest-pose calibration for a single humanoid bone inside a spawned glTF scene.
#[derive(Debug, Clone, Copy)]
pub struct BoneRestPose {
    pub entity: Entity,
    /// Original local transform relative to parent bone at bind/rest pose.
    pub rest_local_rot: Quat,
    /// Accumulated model-space rotation of this bone's *parent* at bind/rest pose.
    pub parent_rest_model_rot: Quat,
    /// Accumulated model-space rotation of this bone itself at bind/rest pose.
    pub rest_model_rot: Quat,
    /// Rest local translation (used for pelvis/root offsets).
    pub rest_local_pos: Vec3,
}

impl BoneRestPose {
    /// Applies a character-space delta rotation (`delta_char`, in character frame `+Y up, -Z forward, +X right`)
    /// cleanly to this bone regardless of its Blender export bone roll or parent hierarchy roll.
    ///
    /// Proof: `world_rot(B) = world_rot(P) * local_rot(B)`.
    /// With `local_rot = P_rest^-1 * delta_char * P_rest * B_rest_local`,
    /// `world_rot(B) = delta_P * P_rest * P_rest^-1 * delta_char * P_rest * B_rest_local = delta_P * delta_char * B_rest_model`.
    #[inline]
    pub fn apply_char_delta(&self, delta_char: Quat) -> Quat {
        (self.parent_rest_model_rot.inverse()
            * delta_char
            * self.parent_rest_model_rot
            * self.rest_local_rot)
            .normalize()
    }
}

/// Finger phalanx bone + geometric curl axis so all 5 articulated fingers wrap naturally around grips.
#[derive(Debug, Clone, Copy)]
pub struct FingerBoneControl {
    pub rest: BoneRestPose,
    /// Unit axis in character space around which a positive rotation curls this finger inward toward the palm.
    pub char_curl_axis: Vec3,
    /// Target curl angle (radians) for a firm weapon/shield grip.
    pub grip_curl_rad: f32,
}

/// Canonical humanoid bone handles resolved from a spawned glTF character hierarchy.
#[derive(Debug, Clone, Default)]
pub struct HumanoidBones {
    pub root: Option<BoneRestPose>,
    pub pelvis: Option<BoneRestPose>,
    pub spine_01: Option<BoneRestPose>,
    pub spine_02: Option<BoneRestPose>,
    pub spine_03: Option<BoneRestPose>,
    pub neck: Option<BoneRestPose>,
    pub head: Option<BoneRestPose>,
    pub clavicle_l: Option<BoneRestPose>,
    pub upperarm_l: Option<BoneRestPose>,
    pub lowerarm_l: Option<BoneRestPose>,
    pub hand_l: Option<BoneRestPose>,
    pub clavicle_r: Option<BoneRestPose>,
    pub upperarm_r: Option<BoneRestPose>,
    pub lowerarm_r: Option<BoneRestPose>,
    pub hand_r: Option<BoneRestPose>,
    pub thigh_l: Option<BoneRestPose>,
    pub calf_l: Option<BoneRestPose>,
    pub foot_l: Option<BoneRestPose>,
    pub thigh_r: Option<BoneRestPose>,
    pub calf_r: Option<BoneRestPose>,
    pub foot_r: Option<BoneRestPose>,
    pub right_fingers: Vec<FingerBoneControl>,
    pub left_fingers: Vec<FingerBoneControl>,
}

/// Calibration rotations mapping a character's rest A-pose/T-pose limbs into the canonical
/// vertical-limb frame expected by [`evaluate_combatant_pose`].
#[derive(Debug, Clone, Copy)]
pub struct LimbNeutralOffsets {
    pub upperarm_r_to_down: Quat,
    pub lowerarm_r_to_straight: Quat,
    pub upperarm_l_to_down: Quat,
    pub lowerarm_l_to_straight: Quat,
    pub thigh_r_to_down: Quat,
    pub thigh_l_to_down: Quat,
}

impl Default for LimbNeutralOffsets {
    fn default() -> Self {
        Self {
            upperarm_r_to_down: Quat::IDENTITY,
            lowerarm_r_to_straight: Quat::IDENTITY,
            upperarm_l_to_down: Quat::IDENTITY,
            lowerarm_l_to_straight: Quat::IDENTITY,
            thigh_r_to_down: Quat::IDENTITY,
            thigh_l_to_down: Quat::IDENTITY,
        }
    }
}

/// Marker attached to a spawned glTF scene root while waiting for its descendant bone/mesh entities to instantiate.
#[derive(Component)]
pub struct GltfRigPending {
    pub owner: Entity,
    pub is_boss: bool,
    pub is_phase3_boss: bool,
    pub has_embedded_clips: bool,
    pub base_foot_y: f32,
}

/// Pending weapon/shield glTF scene whose descendant materials need harvesting for combat emissives.
#[derive(Component)]
pub struct PendingWeaponMaterials {
    pub owner: Entity,
    pub role: WeaponMaterialRole,
    pub is_phase3_boss: bool,
}

/// Classifies an attached glTF weapon/shield for dynamic emissive feedback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponMaterialRole {
    PrimaryWeapon,
    PaladinShield,
}

/// Marker component for the dynamic flickering orange-red `PointLight` attached to Vaelor's
/// greatsword ember core, illuminating rain-slicked cobblestones and the Paladin's shield in Phase 2.
#[derive(Component, Debug, Clone, Copy)]
pub struct BossSwordEmberLight {
    pub owner: Entity,
    pub base_phase2_intensity: f32,
}

/// Active bone-driven skeletal rig bound to a spawned `player.glb` or `boss.glb`.
#[derive(Component, Debug, Clone)]
pub struct GltfHumanoidRig {
    pub scene_root: Entity,
    pub is_boss: bool,
    pub base_foot_y: f32,
    pub rig_height_scale: f32,
    pub bones: HumanoidBones,
    pub neutral: LimbNeutralOffsets,
    pub weapon_socket_entity: Option<Entity>,
    pub shield_socket_entity: Option<Entity>,
    pub sword_light_entity: Option<Entity>,
    pub armor_materials: Vec<Handle<StandardMaterial>>,
    pub weapon_materials: Vec<Handle<StandardMaterial>>,
    pub ember_core_materials: Vec<Handle<StandardMaterial>>,
    pub shield_materials: Vec<Handle<StandardMaterial>>,
    pub eye_materials: Vec<Handle<StandardMaterial>>,
    pub left_pauldron_nodes: Vec<Entity>,
    pub right_pauldron_nodes: Vec<Entity>,
    pub cuirass_nodes: Vec<Entity>,
    pub uses_clip_player: bool,
    pub last_right_grip: f32,
    pub last_left_grip: f32,
    pub last_armor_emissive: Option<LinearRgba>,
    pub last_weapon_emissive: Option<LinearRgba>,
    pub last_ember_core_emissive: Option<LinearRgba>,
    pub last_shield_emissive: Option<LinearRgba>,
    pub last_eye_emissive: Option<LinearRgba>,
}

/// Pre-spawned hidden Phase 3 bare-chested muscular glTF skeletal rig bound on Vaelor at startup
/// for zero-hitch seamless visual swapping during Beat 3 of the 35% HP transformation cutscene.
#[derive(Component, Debug, Clone)]
pub struct BossPhase3GltfRig(pub GltfHumanoidRig);

/// Optional clip-based `AnimationGraph` controller used when an external `.glb` provides embedded animations.
#[derive(Component)]
pub struct GltfAnimController {
    pub owner: Entity,
    pub idle_node: AnimationNodeIndex,
    pub run_node: AnimationNodeIndex,
    pub attack_node: AnimationNodeIndex,
    pub death_node: AnimationNodeIndex,
    pub current_node: Option<AnimationNodeIndex>,
}

/// Canonical bone-name resolver supporting MakeHuman `game_engine`, Mixamo, and standard humanoid rigs.
pub fn resolve_bone_by_aliases(
    by_lower_name: &HashMap<String, BoneRestPose>,
    aliases: &[&str],
) -> Option<BoneRestPose> {
    for alias in aliases {
        let key = alias.to_lowercase();
        if let Some(b) = by_lower_name.get(&key) {
            return Some(*b);
        }
    }
    // Secondary suffix match (e.g. "mixamorig:RightHand" matching "righthand")
    for alias in aliases {
        let key = alias.to_lowercase();
        for (name, pose) in by_lower_name {
            if name.ends_with(&key) {
                return Some(*pose);
            }
        }
    }
    None
}

/// Resolves all canonical humanoid bones and computes geometric 5-finger grip curl axes from a map of bones.
pub fn build_humanoid_bones(
    by_lower_name: &HashMap<String, BoneRestPose>,
    world_positions: &HashMap<Entity, Vec3>,
) -> HumanoidBones {
    let mut hb = HumanoidBones {
        root: resolve_bone_by_aliases(by_lower_name, &["root", "hips_root"]),
        pelvis: resolve_bone_by_aliases(by_lower_name, &["pelvis", "hips", "mixamorig:hips"]),
        spine_01: resolve_bone_by_aliases(by_lower_name, &["spine_01", "spine", "mixamorig:spine"]),
        spine_02: resolve_bone_by_aliases(
            by_lower_name,
            &["spine_02", "spine1", "mixamorig:spine1"],
        ),
        spine_03: resolve_bone_by_aliases(
            by_lower_name,
            &["spine_03", "spine2", "chest", "mixamorig:spine2"],
        ),
        neck: resolve_bone_by_aliases(by_lower_name, &["neck_01", "neck", "mixamorig:neck"]),
        head: resolve_bone_by_aliases(by_lower_name, &["head", "mixamorig:head"]),
        clavicle_l: resolve_bone_by_aliases(
            by_lower_name,
            &["clavicle_l", "leftshoulder", "shoulder_l"],
        ),
        upperarm_l: resolve_bone_by_aliases(
            by_lower_name,
            &["upperarm_l", "leftarm", "upper_arm_l"],
        ),
        lowerarm_l: resolve_bone_by_aliases(
            by_lower_name,
            &["lowerarm_l", "leftforearm", "forearm_l"],
        ),
        hand_l: resolve_bone_by_aliases(by_lower_name, &["hand_l", "lefthand"]),
        clavicle_r: resolve_bone_by_aliases(
            by_lower_name,
            &["clavicle_r", "rightshoulder", "shoulder_r"],
        ),
        upperarm_r: resolve_bone_by_aliases(
            by_lower_name,
            &["upperarm_r", "rightarm", "upper_arm_r"],
        ),
        lowerarm_r: resolve_bone_by_aliases(
            by_lower_name,
            &["lowerarm_r", "rightforearm", "forearm_r"],
        ),
        hand_r: resolve_bone_by_aliases(by_lower_name, &["hand_r", "righthand"]),
        thigh_l: resolve_bone_by_aliases(by_lower_name, &["thigh_l", "leftupleg", "upperleg_l"]),
        calf_l: resolve_bone_by_aliases(by_lower_name, &["calf_l", "leftleg", "shin_l"]),
        foot_l: resolve_bone_by_aliases(by_lower_name, &["foot_l", "leftfoot"]),
        thigh_r: resolve_bone_by_aliases(by_lower_name, &["thigh_r", "rightupleg", "upperleg_r"]),
        calf_r: resolve_bone_by_aliases(by_lower_name, &["calf_r", "rightleg", "shin_r"]),
        foot_r: resolve_bone_by_aliases(by_lower_name, &["foot_r", "rightfoot"]),
        ..default()
    };

    // Build geometric inward-curl controls for all 15 finger bones on each hand!
    for (is_right, suffix, hand_opt) in [(true, "_r", hb.hand_r), (false, "_l", hb.hand_l)] {
        let Some(hand) = hand_opt else {
            continue;
        };
        let hand_pos = world_positions
            .get(&hand.entity)
            .copied()
            .unwrap_or(Vec3::ZERO);
        // Inward palm direction in MakeHuman rest pose: toward body center (-X for right hand, +X for left hand)
        // and slightly downward (-Y) toward the inner cupped palm.
        let palm_inward = Vec3::new(if is_right { -0.88 } else { 0.88 }, -0.45, 0.14).normalize();

        let finger_specs: &[(&str, f32, f32, f32)] = &[
            ("index", 1.05, 1.15, 0.72),
            ("middle", 1.10, 1.20, 0.78),
            ("ring", 1.12, 1.22, 0.80),
            ("pinky", 1.08, 1.18, 0.76),
            ("thumb", 0.52, 0.58, 0.45),
        ];

        for &(fname, c1, c2, c3) in finger_specs {
            let is_thumb = fname == "thumb";
            for (seg_idx, curl_rad) in [(1, c1), (2, c2), (3, c3)] {
                let bname = format!("{fname}_0{seg_idx}{suffix}");
                let Some(rest) = by_lower_name.get(&bname).copied() else {
                    continue;
                };
                // Finger bone's +Y axis points distally toward the fingertip in Blender glTF exports.
                let finger_dir = (rest.rest_model_rot * Vec3::Y).normalize_or_zero();
                let target_inward = if is_thumb {
                    // Thumb opposes the fingers across the palm (inward + slightly downward/forward)
                    let idx_pos = by_lower_name
                        .get(&format!("index_01{suffix}"))
                        .and_then(|b| world_positions.get(&b.entity).copied())
                        .unwrap_or(hand_pos + Vec3::NEG_Z * 0.08);
                    let to_idx = (idx_pos - hand_pos).normalize_or_zero();
                    (to_idx * 0.6 + palm_inward * 0.6 + Vec3::NEG_Y * 0.3).normalize_or_zero()
                } else {
                    palm_inward
                };
                // Right-hand rule: rotating `finger_dir` by +angle around `finger_dir.cross(target_inward)`
                // moves `finger_dir` directly toward `target_inward`!
                let axis = finger_dir.cross(target_inward).normalize_or_zero();
                if axis.length_squared() > 1e-4 {
                    let ctrl = FingerBoneControl {
                        rest,
                        char_curl_axis: axis,
                        grip_curl_rad: curl_rad,
                    };
                    if is_right {
                        hb.right_fingers.push(ctrl);
                    } else {
                        hb.left_fingers.push(ctrl);
                    }
                }
            }
        }
    }

    hb
}

/// Computes exact A-pose-to-vertical-limb calibration quaternions from actual spawned bone rest vectors.
pub fn compute_limb_neutral_offsets(bones: &HumanoidBones) -> LimbNeutralOffsets {
    let dir_of = |b: Option<BoneRestPose>| -> Vec3 {
        b.map(|br| (br.rest_model_rot * Vec3::Y).normalize_or_zero())
            .unwrap_or(Vec3::NEG_Y)
    };

    let up_r = dir_of(bones.upperarm_r);
    let lo_r = dir_of(bones.lowerarm_r);
    let up_l = dir_of(bones.upperarm_l);
    let lo_l = dir_of(bones.lowerarm_l);
    let th_r = dir_of(bones.thigh_r);
    let th_l = dir_of(bones.thigh_l);

    LimbNeutralOffsets {
        upperarm_r_to_down: Quat::from_rotation_arc(up_r, Vec3::NEG_Y),
        lowerarm_r_to_straight: Quat::from_rotation_arc(lo_r, up_r),
        upperarm_l_to_down: Quat::from_rotation_arc(up_l, Vec3::NEG_Y),
        lowerarm_l_to_straight: Quat::from_rotation_arc(lo_l, up_l),
        thigh_r_to_down: Quat::from_rotation_arc(th_r, Vec3::NEG_Y),
        thigh_l_to_down: Quat::from_rotation_arc(th_l, Vec3::NEG_Y),
    }
}

/// Probes `assets/models/*.glb` on disk and queues loads only for present files.
pub fn check_optional_glbs(asset_server: Res<AssetServer>, mut models: ResMut<OptionalGltfModels>) {
    if Path::new("assets").join(PLAYER_GLB_ASSET).exists() {
        info!(
            target: "ashbound::assets",
            model = PLAYER_GLB_ASSET,
            "Found rigged Paladin player GLB; loading skeletal humanoid rig"
        );
        models.player_gltf = Some(asset_server.load(PLAYER_GLB_ASSET));
    } else {
        info!(
            target: "ashbound::assets",
            model = "player",
            "External player.glb absent; using procedural knight rig fallback"
        );
    }

    if Path::new("assets").join(BOSS_GLB_ASSET).exists() {
        info!(
            target: "ashbound::assets",
            model = BOSS_GLB_ASSET,
            "Found rigged Vaelor boss GLB; loading skeletal humanoid rig"
        );
        models.boss_gltf = Some(asset_server.load(BOSS_GLB_ASSET));
    } else {
        info!(
            target: "ashbound::assets",
            model = "boss",
            "External boss.glb absent; using procedural Vaelor rig fallback"
        );
    }

    if Path::new("assets").join(BOSS_PHASE3_GLB_ASSET).exists() {
        info!(
            target: "ashbound::assets",
            model = BOSS_PHASE3_GLB_ASSET,
            "Found rigged Vaelor Phase 3 muscular GLB; preloading for zero-hitch transformation swap"
        );
        models.boss_phase3_gltf = Some(asset_server.load(BOSS_PHASE3_GLB_ASSET));
    }

    if Path::new("assets").join(PALADIN_AXE_GLB_ASSET).exists() {
        models.paladin_axe_gltf = Some(asset_server.load(PALADIN_AXE_GLB_ASSET));
    }
    if Path::new("assets").join(PALADIN_SHIELD_GLB_ASSET).exists() {
        models.paladin_shield_gltf = Some(asset_server.load(PALADIN_SHIELD_GLB_ASSET));
    }
    if Path::new("assets")
        .join(VAELOR_GREATSWORD_GLB_ASSET)
        .exists()
    {
        models.vaelor_greatsword_gltf = Some(asset_server.load(VAELOR_GREATSWORD_GLB_ASSET));
    }
}

/// Refines PBR roughness, metallic, clearcoat, anisotropy, and reflectance curves on a named glTF
/// character or weapon `StandardMaterial` so hammered steel plate, gold filigree, worn leather,
/// and woven cloth maintain rich physical contrast and silhouette readability under dusk lighting.
pub fn polish_named_standard_material(name: &str, mat: &mut StandardMaterial) -> bool {
    match name {
        // `perceptual_roughness` multiplies the embedded roughness map (~0.5 on plate), so values
        // well below 1.0 turn metal into chrome. Bare metal gets no clearcoat.
        "PaladinArmorPlate" => {
            mat.base_color = Color::srgb(0.96, 0.98, 1.0);
            mat.metallic = 1.0;
            mat.perceptual_roughness = 0.85;
            mat.reflectance = 0.58;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinArmorGold" | "PaladinWeaponGold" | "PaladinShieldGold" => {
            mat.base_color = Color::srgb(0.98, 0.95, 0.88);
            mat.metallic = 1.0;
            mat.perceptual_roughness = 0.85;
            mat.reflectance = 0.60;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinWeaponSteel" => {
            mat.base_color = Color::srgb(0.98, 0.99, 1.0);
            mat.metallic = 1.0;
            mat.perceptual_roughness = 1.0;
            mat.reflectance = 0.60;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinShieldPlate" => {
            mat.base_color = Color::srgb(0.96, 0.98, 1.0);
            mat.metallic = 1.0;
            mat.perceptual_roughness = 0.85;
            mat.reflectance = 0.58;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinChainmail" => {
            mat.base_color = Color::WHITE;
            mat.metallic = 1.0;
            mat.perceptual_roughness = 0.66;
            mat.reflectance = 0.52;
            true
        }
        "PaladinLeather" | "PaladinGripLeather" | "PaladinShieldLeather" => {
            mat.base_color = Color::WHITE;
            mat.metallic = 0.0;
            mat.perceptual_roughness = 0.96;
            mat.reflectance = 0.36;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinHaftWood" => {
            mat.base_color = Color::WHITE;
            mat.metallic = 0.0;
            mat.perceptual_roughness = 1.0;
            mat.reflectance = 0.34;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinClothIvory" => {
            mat.base_color = Color::srgb(0.92, 0.89, 0.83);
            mat.metallic = 0.0;
            mat.perceptual_roughness = 1.0;
            mat.reflectance = 0.20;
            mat.clearcoat = 0.0;
            true
        }
        "PaladinSkin" => {
            mat.base_color = Color::srgb(0.94, 0.91, 0.89);
            mat.metallic = 0.0;
            mat.perceptual_roughness = 0.96;
            mat.reflectance = 0.32;
            mat.clearcoat = 0.0;
            true
        }
        // The embedded iron albedo is ~0.04 linear, far below real iron, so the base colour is
        // lifted above 1.0 to keep Vaelor readable rather than a black silhouette.
        "VaelorArmorIron" => {
            mat.base_color = Color::linear_rgb(1.85, 1.95, 2.20);
            mat.metallic = 0.96;
            mat.perceptual_roughness = 0.75;
            mat.reflectance = 0.62;
            mat.clearcoat = 0.0;
            true
        }
        "VaelorArmorTrim" | "VaelorWeaponTrim" => {
            mat.base_color = Color::linear_rgb(2.55, 2.48, 2.60);
            mat.metallic = 0.98;
            mat.perceptual_roughness = 0.68;
            mat.reflectance = 0.64;
            mat.clearcoat = 0.0;
            true
        }
        "VaelorWeaponIron" => {
            mat.base_color = Color::linear_rgb(2.25, 2.35, 2.62);
            mat.metallic = 0.98;
            mat.perceptual_roughness = 0.68;
            mat.reflectance = 0.64;
            mat.clearcoat = 0.0;
            true
        }
        "VaelorChainmail" => {
            mat.base_color = Color::linear_rgb(1.65, 1.72, 1.90);
            mat.metallic = 0.92;
            mat.perceptual_roughness = 0.62;
            mat.reflectance = 0.52;
            true
        }
        "VaelorTatteredCloak" => {
            mat.base_color = Color::linear_rgb(1.45, 1.40, 1.58);
            mat.metallic = 0.0;
            mat.perceptual_roughness = 1.0;
            mat.reflectance = 0.18;
            mat.clearcoat = 0.0;
            true
        }
        "VaelorLeather" | "VaelorWeaponGrip" => {
            mat.base_color = Color::linear_rgb(1.40, 1.25, 1.18);
            mat.metallic = 0.0;
            mat.perceptual_roughness = 0.90;
            mat.reflectance = 0.34;
            mat.clearcoat = 0.0;
            true
        }
        "VaelorPhase3Skin" => {
            // Preserve the rich dark brown / Black skin albedo with velvety natural human skin
            // shading (zero oily clearcoat glare) and crisp incandescent molten ember cracks.
            mat.base_color = Color::WHITE;
            mat.metallic = 0.0;
            mat.perceptual_roughness = 0.68;
            mat.reflectance = 0.34;
            mat.clearcoat = 0.0;
            mat.emissive = LinearRgba::new(3.6, 1.15, 0.20, 1.0);
            true
        }
        _ => false,
    }
}

/// Replaces the painted cloth, leather, and wood maps embedded in the `.glb` files with scans,
/// keeping the UVs. Repeats per UV unit were measured from the models so that the weave, grain,
/// and pores keep a believable size. Returns `false` when the embedded maps should stay.
fn apply_scanned_character_surface(
    mat_name: &str,
    mat: &mut StandardMaterial,
    arena_mats: &ArenaMaterials,
) -> bool {
    let cloth = &arena_mats.cloth_set;
    let leather = &arena_mats.leather_set;
    // The cloth scan is neutral grey and the leather scan is brown; tints set the final color.
    let (set, tiles, tint) = match mat_name {
        "PaladinClothIvory" => (cloth, 1.3, LinearRgba::rgb(0.92, 0.84, 0.70)),
        "VaelorTatteredCloak" => (cloth, 1.4, LinearRgba::rgb(0.052, 0.048, 0.058)),
        "PaladinLeather" => (leather, 1.6, LinearRgba::rgb(0.95, 0.90, 0.86)),
        "PaladinGripLeather" | "PaladinShieldLeather" => {
            (leather, 0.7, LinearRgba::rgb(0.95, 0.90, 0.86))
        }
        "VaelorLeather" => (leather, 1.2, LinearRgba::rgb(0.22, 0.34, 0.60)),
        "VaelorWeaponGrip" => (leather, 0.7, LinearRgba::rgb(0.22, 0.34, 0.60)),
        "PaladinHaftWood" => (&arena_mats.wood_set, 0.5, LinearRgba::rgb(1.5, 1.25, 1.05)),
        _ => return false,
    };
    let Some(set) = set else {
        return false;
    };
    set.apply_to(mat, tiles);
    mat.base_color = tint.into();
    true
}

/// Attaches procedural pre-mipped micro-detail normal/ORM maps from [`ArenaMaterials`] onto
/// character/weapon materials that do not already embed one in the `.glb`, enriching close-up
/// hammered steel, woven cloth, and worn leather tactility.
fn attach_procedural_character_detail_maps(
    mat_name: &str,
    mat: &mut StandardMaterial,
    arena_mats: &ArenaMaterials,
) {
    let lower = mat_name.to_lowercase();
    if lower.contains("skin") || lower.contains("eye") || lower.contains("hair") {
        return;
    }
    if apply_scanned_character_surface(mat_name, mat, arena_mats) {
        return;
    }
    if mat.normal_map_texture.is_none() {
        if lower.contains("cloth") || lower.contains("cloak") {
            mat.normal_map_texture = Some(arena_mats.woven_cloth_normal.clone());
        } else if lower.contains("leather") || lower.contains("grip") {
            mat.normal_map_texture = Some(arena_mats.worn_leather_normal.clone());
        } else if lower.contains("armor")
            || lower.contains("weapon")
            || lower.contains("shield")
            || lower.contains("iron")
            || lower.contains("steel")
            || lower.contains("gold")
            || lower.contains("chainmail")
        {
            mat.normal_map_texture = Some(arena_mats.hammered_metal_normal.clone());
        }
    }
    if mat.metallic_roughness_texture.is_none()
        && (lower.contains("armor")
            || lower.contains("weapon")
            || lower.contains("iron")
            || lower.contains("steel")
            || lower.contains("shieldplate"))
    {
        mat.metallic_roughness_texture = Some(arena_mats.hammered_metal_orm.clone());
    }
}

/// Attaches loaded external `.glb` character scenes to Player and Vaelor once ready.
pub fn attach_loaded_glbs(
    mut commands: Commands,
    gltfs: Res<Assets<Gltf>>,
    mut graphs: ResMut<Assets<AnimationGraph>>,
    mut models: ResMut<OptionalGltfModels>,
    player_q: Query<Entity, With<Player>>,
    boss_q: Query<Entity, With<BossVaelor>>,
) {
    if !models.player_spawned
        && let Some(handle) = models.player_gltf.clone()
        && let Some(gltf) = gltfs.get(&handle)
        && let Ok(player_e) = player_q.single()
    {
        spawn_gltf_character(
            &mut commands,
            &mut graphs,
            player_e,
            gltf,
            -0.94,
            false,
            false,
        );
        models.player_spawned = true;
        // Stagger second character scene instantiation by 1 frame to smooth GPU upload pacing.
        return;
    }

    if !models.boss_spawned
        && let Some(handle) = models.boss_gltf.clone()
        && let Some(gltf) = gltfs.get(&handle)
        && let Ok(boss_e) = boss_q.single()
    {
        spawn_gltf_character(&mut commands, &mut graphs, boss_e, gltf, -1.38, true, false);
        models.boss_spawned = true;
        return;
    }

    if !models.boss_phase3_spawned
        && let Some(handle) = models.boss_phase3_gltf.clone()
        && let Some(gltf) = gltfs.get(&handle)
        && let Ok(boss_e) = boss_q.single()
    {
        spawn_gltf_character(&mut commands, &mut graphs, boss_e, gltf, -1.38, true, true);
        models.boss_phase3_spawned = true;
    }
}

/// Spawns a glTF `WorldAssetRoot` child for Player or Vaelor and queues bone-hierarchy binding.
fn spawn_gltf_character(
    commands: &mut Commands,
    graphs: &mut Assets<AnimationGraph>,
    owner: Entity,
    gltf: &Gltf,
    base_foot_y: f32,
    is_boss: bool,
    is_phase3_boss: bool,
) {
    let Some(scene) = gltf
        .default_scene
        .clone()
        .or_else(|| gltf.scenes.first().cloned())
    else {
        warn!(
            target: "ashbound::assets",
            is_boss,
            is_phase3_boss,
            "Loaded GLB contains no default scene"
        );
        return;
    };

    let has_clips = !gltf.animations.is_empty();
    let scene_name = if is_phase3_boss {
        "VaelorPhase3GltfScene"
    } else if is_boss {
        "VaelorGltfScene"
    } else {
        "PaladinGltfScene"
    };
    let initial_vis = if is_phase3_boss {
        Visibility::Hidden
    } else {
        Visibility::default()
    };

    let mut scene_entity = Entity::PLACEHOLDER;
    commands
        .entity(owner)
        .insert(Visibility::default())
        .with_children(|parent| {
            let mut ec = parent.spawn((
                Name::new(scene_name),
                WorldAssetRoot(scene),
                GltfRigPending {
                    owner,
                    is_boss,
                    is_phase3_boss,
                    has_embedded_clips: has_clips,
                    base_foot_y,
                },
                Transform::from_xyz(0.0, base_foot_y, 0.0),
                initial_vis,
            ));

            if has_clips {
                let mut graph = AnimationGraph::new();
                let pick_clip = |keywords: &[&str]| -> Option<Handle<AnimationClip>> {
                    for kw in keywords {
                        for (name, clip) in &gltf.named_animations {
                            if name.to_lowercase().contains(kw) {
                                return Some(clip.clone());
                            }
                        }
                    }
                    gltf.animations.first().cloned()
                };

                let idle_node = pick_clip(&["idle", "stand"])
                    .map(|c| graph.add_clip(c, 1.0, graph.root))
                    .unwrap_or(graph.root);
                let run_node = pick_clip(&["run", "walk"])
                    .map(|c| graph.add_clip(c, 1.0, graph.root))
                    .unwrap_or(idle_node);
                let attack_node = pick_clip(&["attack", "slash", "punch", "swing"])
                    .map(|c| graph.add_clip(c, 1.0, graph.root))
                    .unwrap_or(run_node);
                let death_node = pick_clip(&["death", "die"])
                    .map(|c| graph.add_clip(c, 1.0, graph.root))
                    .unwrap_or(idle_node);

                let graph_handle = graphs.add(graph);
                ec.insert((
                    AnimationGraphHandle(graph_handle),
                    AnimationTransitions::new(),
                    GltfAnimController {
                        owner,
                        idle_node,
                        run_node,
                        attack_node,
                        death_node,
                        current_node: None,
                    },
                ));
            }
            scene_entity = ec.id();
        });

    info!(
        target: "ashbound::assets",
        role = if is_phase3_boss {
            "VaelorPhase3"
        } else if is_boss {
            "Vaelor"
        } else {
            "Paladin"
        },
        meshes = gltf.meshes.len(),
        skins = gltf.skins.len(),
        clips = gltf.animations.len(),
        scene_entity = ?scene_entity,
        "Spawned rigged glTF humanoid scene"
    );
}

/// Query tuple for inspecting glTF scene node names, rest transforms, material handles, and glTF material names.
type GltfNodeInspectQuery<'a> = (
    Option<&'a Name>,
    &'a Transform,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a GltfMaterialName>,
);

/// Generates full mipmap chains in-place for any un-mipped embedded glTF textures on `mat`
/// (`base_color`, `normal_map`, `metallic_roughness`, `occlusion`, `emissive`), eliminating
/// GPU texture-cache thrashing and shimmering on characters and weapons at 4K.
fn ensure_material_texture_mipmaps(mat: &StandardMaterial, images: &mut Assets<Image>) {
    let maybe_gen = |handle: &Option<Handle<Image>>, is_normal: bool, imgs: &mut Assets<Image>| {
        if let Some(h) = handle {
            let needs_mips = imgs
                .get(h)
                .is_some_and(|img| img.texture_descriptor.mip_level_count <= 1);
            if needs_mips && let Some(mut img) = imgs.get_mut(h) {
                generate_rgba8_mipmaps(&mut img, is_normal);
            }
        }
    };
    maybe_gen(&mat.base_color_texture, false, images);
    maybe_gen(&mat.normal_map_texture, true, images);
    maybe_gen(&mat.metallic_roughness_texture, false, images);
    maybe_gen(&mat.occlusion_texture, false, images);
    maybe_gen(&mat.emissive_texture, false, images);
}

/// Returns `true` if a character sub-mesh is a tiny/interior decorative detail (eyes, eyebrows,
/// lashes, teeth, hair strands) that never contributes meaningfully to cast shadows.
fn is_non_shadow_casting_character_detail(name_lower: &str, mat_lower: Option<&str>) -> bool {
    let check = |s: &str| {
        s.contains("eye")
            || s.contains("brow")
            || s.contains("lash")
            || s.contains("teeth")
            || s.contains("tongue")
            || s.contains("cornea")
            || s.contains("sclera")
            || s.contains("pupil")
    };
    check(name_lower) || mat_lower.is_some_and(check)
}

/// Bundled asset registries used when finalizing a spawned glTF character hierarchy.
#[derive(SystemParam)]
pub struct GltfFinalizeAssets<'w> {
    models: Res<'w, OptionalGltfModels>,
    arena_mats: Option<Res<'w, ArenaMaterials>>,
    gltfs: Res<'w, Assets<Gltf>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    images: ResMut<'w, Assets<Image>>,
}

/// Recursively inspects a newly instantiated glTF scene root, resolves all 53 humanoid bones,
/// enhances metallic PBR materials, and parents weapon & shield `.glb` sockets directly to hand/forearm bones!
pub fn finalize_spawned_gltf_rigs(
    mut commands: Commands,
    mut assets: GltfFinalizeAssets,
    pending_q: Query<(Entity, &GltfRigPending)>,
    children_q: Query<&Children>,
    node_q: Query<GltfNodeInspectQuery>,
) {
    let started = Instant::now();
    let models = &assets.models;
    let gltfs = &assets.gltfs;
    let materials = &mut assets.materials;
    let images = &mut assets.images;
    for (scene_root, pending) in &pending_q {
        // Wait until the WorldAssetRoot has spawned its descendant hierarchy
        let Ok(root_children) = children_q.get(scene_root) else {
            continue;
        };
        if root_children.is_empty() {
            continue;
        }

        // Wait until required weapon/shield GLBs (if present on disk) have finished loading too
        if !pending.is_boss {
            if let Some(ref h) = models.paladin_axe_gltf
                && gltfs.get(h).is_none()
            {
                continue;
            }
            if let Some(ref h) = models.paladin_shield_gltf
                && gltfs.get(h).is_none()
            {
                continue;
            }
        } else if let Some(ref h) = models.vaelor_greatsword_gltf
            && gltfs.get(h).is_none()
        {
            continue;
        }

        let mut by_lower_name: HashMap<String, BoneRestPose> = HashMap::new();
        let mut world_positions: HashMap<Entity, Vec3> = HashMap::new();
        let mut armor_materials: Vec<Handle<StandardMaterial>> = Vec::new();
        let mut eye_materials: Vec<Handle<StandardMaterial>> = Vec::new();
        let mut left_pauldron_nodes: Vec<Entity> = Vec::new();
        let mut right_pauldron_nodes: Vec<Entity> = Vec::new();
        let mut cuirass_nodes: Vec<Entity> = Vec::new();

        // Depth-first walk accumulating exact bind/rest model-space transforms relative to `scene_root`
        let mut stack: Vec<(Entity, Quat, Vec3)> = Vec::new();
        for child in root_children.iter() {
            stack.push((child, Quat::IDENTITY, Vec3::ZERO));
        }

        let mut polished_mats = 0usize;
        while let Some((ent, parent_rot, parent_pos)) = stack.pop() {
            let Ok((name_opt, tf, mat_opt, mat_name_opt)) = node_q.get(ent) else {
                continue;
            };
            let model_pos = parent_pos + parent_rot * tf.translation;
            let model_rot = (parent_rot * tf.rotation).normalize();
            world_positions.insert(ent, model_pos);

            if let (Some(mat_h), Some(mat_name)) = (mat_opt, mat_name_opt)
                && let Some(mut mat) = materials.get_mut(&mat_h.0)
            {
                if polish_named_standard_material(&mat_name.0, &mut mat) {
                    polished_mats += 1;
                }
                if let Some(ref am) = assets.arena_mats {
                    attach_procedural_character_detail_maps(&mat_name.0, &mut mat, am);
                }
                ensure_material_texture_mipmaps(&mat, images);
            } else if let Some(mat_h) = mat_opt
                && let Some(mat) = materials.get(&mat_h.0)
            {
                ensure_material_texture_mipmaps(mat, images);
            }

            if mat_opt.is_some() {
                let node_lower = name_opt
                    .map(|n| n.as_str().to_lowercase())
                    .unwrap_or_default();
                let mat_lower = mat_name_opt.map(|mn| mn.0.to_lowercase());
                if is_non_shadow_casting_character_detail(&node_lower, mat_lower.as_deref()) {
                    commands.entity(ent).insert(NotShadowCaster);
                }
            }

            if let Some(name) = name_opt {
                let lower = name.as_str().to_lowercase();
                if pending.is_boss && !pending.is_phase3_boss {
                    if lower.contains("pauldron_left") {
                        left_pauldron_nodes.push(ent);
                    } else if lower.contains("pauldron_right") {
                        right_pauldron_nodes.push(ent);
                    } else if lower.contains("cuirass") {
                        cuirass_nodes.push(ent);
                    }
                }
                by_lower_name.insert(
                    lower.clone(),
                    BoneRestPose {
                        entity: ent,
                        rest_local_rot: tf.rotation,
                        parent_rest_model_rot: parent_rot,
                        rest_model_rot: model_rot,
                        rest_local_pos: tf.translation,
                    },
                );

                if let Some(mat_h) = mat_opt {
                    let is_eye = lower.contains("eye") && pending.is_boss;
                    let is_skin_or_hair = lower.contains("humanbody")
                        || lower.contains("hair")
                        || lower.contains("eye")
                        || mat_name_opt.is_some_and(|mn| mn.0.to_lowercase().contains("skin"));
                    if is_eye {
                        if !eye_materials.contains(&mat_h.0) {
                            eye_materials.push(mat_h.0.clone());
                        }
                    } else if !is_skin_or_hair && !armor_materials.contains(&mat_h.0) {
                        armor_materials.push(mat_h.0.clone());
                    }
                }
            } else if let Some(mat_h) = mat_opt {
                // Primitives under named mesh nodes may be unnamed; inspect material emissive for boss eyes
                let is_skin = mat_name_opt.is_some_and(|mn| mn.0.to_lowercase().contains("skin"));
                if !is_skin && let Some(mat) = materials.get(&mat_h.0) {
                    let is_glowing_eye =
                        pending.is_boss && (mat.emissive.red > 2.0 || mat.emissive.green > 0.5);
                    if is_glowing_eye {
                        if !eye_materials.contains(&mat_h.0) {
                            eye_materials.push(mat_h.0.clone());
                        }
                    } else if !armor_materials.contains(&mat_h.0) {
                        armor_materials.push(mat_h.0.clone());
                    }
                }
            }

            if let Ok(children) = children_q.get(ent) {
                for ch in children.iter() {
                    stack.push((ch, model_rot, model_pos));
                }
            }
        }

        let bones = build_humanoid_bones(&by_lower_name, &world_positions);
        let neutral = compute_limb_neutral_offsets(&bones);

        // Attach bone-socketed weapons & shield directly to real hand / forearm bone entities!
        let mut weapon_socket_entity = None;
        let mut shield_socket_entity = None;
        let mut sword_light_entity = None;

        if !pending.is_boss {
            if let Some(hand_r) = bones.hand_r
                && let Some(ref axe_h) = models.paladin_axe_gltf
                && let Some(axe_gltf) = gltfs.get(axe_h)
                && let Some(axe_scene) = axe_gltf
                    .default_scene
                    .clone()
                    .or_else(|| axe_gltf.scenes.first().cloned())
            {
                // Position axe leather grip cleanly inside the right palm; orient haft perpendicular
                // to the curled fingers (+Z_hand = upward through thumb) with bearded blade facing forward (+Y_hand)!
                let grip_rot = compute_weapon_socket_rotation(hand_r, false, false);
                let socket_e = commands
                    .spawn((
                        Name::new("PaladinBattleaxeSocket"),
                        Transform::from_xyz(0.012, 0.068, -0.016).with_rotation(grip_rot),
                        Visibility::default(),
                    ))
                    .with_children(|p| {
                        p.spawn((
                            Name::new("PaladinBattleaxeModel"),
                            WorldAssetRoot(axe_scene),
                            PendingWeaponMaterials {
                                owner: pending.owner,
                                role: WeaponMaterialRole::PrimaryWeapon,
                                is_phase3_boss: false,
                            },
                            Transform::IDENTITY,
                            Visibility::default(),
                        ));
                    })
                    .id();
                commands.entity(hand_r.entity).add_child(socket_e);
                weapon_socket_entity = Some(socket_e);
            }

            if let Some(forearm_l) = bones.lowerarm_l
                && let Some(ref sh_h) = models.paladin_shield_gltf
                && let Some(sh_gltf) = gltfs.get(sh_h)
                && let Some(sh_scene) = sh_gltf
                    .default_scene
                    .clone()
                    .or_else(|| sh_gltf.scenes.first().cloned())
            {
                // Mount curved Paladin heater shield cleanly on the outer left forearm facing outward/forward!
                let shield_rot = compute_shield_socket_rotation(forearm_l);
                let shield_e = commands
                    .spawn((
                        Name::new("PaladinHeaterShieldSocket"),
                        Transform::from_xyz(-0.115, 0.145, 0.045).with_rotation(shield_rot),
                        Visibility::default(),
                    ))
                    .with_children(|p| {
                        p.spawn((
                            Name::new("PaladinHeaterShieldModel"),
                            WorldAssetRoot(sh_scene),
                            PendingWeaponMaterials {
                                owner: pending.owner,
                                role: WeaponMaterialRole::PaladinShield,
                                is_phase3_boss: false,
                            },
                            Transform::IDENTITY,
                            Visibility::default(),
                        ));
                    })
                    .id();
                commands.entity(forearm_l.entity).add_child(shield_e);
                shield_socket_entity = Some(shield_e);
            }
        } else if let Some(hand_r) = bones.hand_r
            && let Some(ref sw_h) = models.vaelor_greatsword_gltf
            && let Some(sw_gltf) = gltfs.get(sw_h)
            && let Some(sw_scene) = sw_gltf
                .default_scene
                .clone()
                .or_else(|| sw_gltf.scenes.first().cloned())
        {
            // Mount Vaelor's massive 2.38 m blackened greatsword cleanly inside his gauntleted right hand,
            // switching to a true anatomical reverse (icepick / backhand) grip on `boss_phase3.glb`,
            // plus a dynamic flickering ember PointLight anchored along the actual blade core!
            let reverse_grip = pending.is_phase3_boss;
            let grip_rot = compute_weapon_socket_rotation(hand_r, true, reverse_grip);
            let mut spawned_light = None;
            let weapon_scale = if pending.is_phase3_boss {
                Vec3::splat(1.16)
            } else {
                Vec3::ONE
            };
            // For Phase 3 reverse grip, seat the leather hilt squarely inside the cupped palm and
            // wrapped 5-finger curl so the crossguard rests cleanly just past the pinky edge of his
            // gauntlet and the pommel protrudes out the thumb/index side without wrist clipping.
            let socket_offset = if pending.is_phase3_boss {
                let blade_dir_hand = grip_rot * Vec3::Y;
                Vec3::new(0.008, 0.168, -0.046) - blade_dir_hand * 0.085
            } else {
                Vec3::new(0.018, 0.112, -0.024)
            };
            let socket_e = commands
                .spawn((
                    Name::new(if pending.is_phase3_boss {
                        "VaelorPhase3GreatswordSocket"
                    } else {
                        "VaelorGreatswordSocket"
                    }),
                    Transform::from_translation(socket_offset)
                        .with_rotation(grip_rot)
                        .with_scale(weapon_scale),
                    Visibility::default(),
                ))
                .with_children(|p| {
                    p.spawn((
                        Name::new("VaelorGreatswordModel"),
                        WorldAssetRoot(sw_scene),
                        PendingWeaponMaterials {
                            owner: pending.owner,
                            role: WeaponMaterialRole::PrimaryWeapon,
                            is_phase3_boss: pending.is_phase3_boss,
                        },
                        Transform::IDENTITY,
                        Visibility::default(),
                    ));
                    spawned_light = Some(
                        p.spawn((
                            Name::new(if pending.is_phase3_boss {
                                "VaelorPhase3SwordLight"
                            } else {
                                "VaelorPhase2SwordLight"
                            }),
                            BossSwordEmberLight {
                                owner: pending.owner,
                                base_phase2_intensity: 165_000.0,
                            },
                            PointLight {
                                color: Color::srgb(1.0, 0.34, 0.08),
                                intensity: 0.0,
                                range: 14.5,
                                radius: 0.24,
                                shadow_maps_enabled: false,
                                ..default()
                            },
                            Transform::from_xyz(0.0, 1.05, 0.0),
                        ))
                        .id(),
                    );
                })
                .id();
            commands.entity(hand_r.entity).add_child(socket_e);
            weapon_socket_entity = Some(socket_e);
            sword_light_entity = spawned_light;
        }

        let rig_height_scale = if pending.is_phase3_boss {
            1.59 * 1.16
        } else if pending.is_boss {
            1.59
        } else {
            1.0
        };

        info!(
            target: "ashbound::assets",
            elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
            role = if pending.is_phase3_boss {
                "VaelorPhase3"
            } else if pending.is_boss {
                "Vaelor"
            } else {
                "Paladin"
            },
            bones_found = by_lower_name.len(),
            right_fingers = bones.right_fingers.len(),
            left_fingers = bones.left_fingers.len(),
            armor_mats = armor_materials.len(),
            eye_mats = eye_materials.len(),
            polished_mats,
            weapon_attached = weapon_socket_entity.is_some(),
            shield_attached = shield_socket_entity.is_some(),
            sword_light = sword_light_entity.is_some(),
            "Bound glTF humanoid skeleton, 5-finger grip controls, and weapon bone sockets"
        );

        commands.entity(scene_root).remove::<GltfRigPending>();
        let rig_data = GltfHumanoidRig {
            scene_root,
            is_boss: pending.is_boss,
            base_foot_y: pending.base_foot_y,
            rig_height_scale,
            bones,
            neutral,
            weapon_socket_entity,
            shield_socket_entity,
            sword_light_entity,
            armor_materials,
            weapon_materials: Vec::new(),
            ember_core_materials: Vec::new(),
            shield_materials: Vec::new(),
            eye_materials,
            left_pauldron_nodes,
            right_pauldron_nodes,
            cuirass_nodes,
            uses_clip_player: pending.has_embedded_clips,
            last_right_grip: -1.0,
            last_left_grip: -1.0,
            last_armor_emissive: None,
            last_weapon_emissive: None,
            last_ember_core_emissive: None,
            last_shield_emissive: None,
            last_eye_emissive: None,
        };
        if pending.is_phase3_boss {
            commands
                .entity(pending.owner)
                .insert(BossPhase3GltfRig(rig_data));
        } else {
            commands.entity(pending.owner).insert(rig_data);
        }
        // Bind at most one full skeletal character rig per frame to smooth startup frame pacing.
        break;
    }
}

/// Computes the bone-local orientation placing a weapon (`+Y` = shaft/blade, `-Z` = cutting edge)
/// naturally inside the right hand's curled 5-finger grip in rest space.
///
/// When `reverse_grip` is `true` (Vaelor Phase 3), flips the greatsword into an anatomical
/// reverse (icepick / backhand) grip so the pommel protrudes from the thumb/index side of his fist
/// and the crossguard + blazing blade extend cleanly out the pinky side angled slightly outward to
/// clear his forearm, elbow, and torso without clipping.
pub fn compute_weapon_socket_rotation(
    hand_r: BoneRestPose,
    is_boss: bool,
    reverse_grip: bool,
) -> Quat {
    let (target_shaft_char, target_edge_char) = if is_boss && reverse_grip {
        // Exits cleanly out the pinky edge of the clenched fist angled outward (+X) and slightly
        // backward (+Z) relative to the forearm so the pommel protrudes cleanly forward-upward
        // clear of the forearm/wrist while the massive blade sweeps outward-downward-backward.
        (
            Vec3::new(0.28, -0.94, 0.12).normalize(),
            Vec3::new(0.18, 0.14, 0.97).normalize(),
        )
    } else if is_boss {
        // At rest, hand_r points down-forward-right. Orienting weapon +Y steeply upward-and-back
        // in rest space makes the massive ember greatsword angle forward-upward at a commanding
        // ~35° diagonal once the arm enters combat guard.
        (
            Vec3::new(0.28, 0.72, 0.63).normalize(),
            Vec3::new(0.0, 0.62, -0.78).normalize(),
        )
    } else {
        (
            Vec3::new(0.26, 0.74, 0.62).normalize(),
            Vec3::new(0.0, 0.62, -0.78).normalize(),
        )
    };
    let z_axis = (-target_edge_char
        - target_shaft_char * (-target_edge_char).dot(target_shaft_char))
    .normalize_or_zero();
    let x_axis = target_shaft_char.cross(z_axis).normalize_or_zero();
    let char_weapon_rot = Quat::from_mat3(&Mat3::from_cols(x_axis, target_shaft_char, z_axis));
    (hand_r.rest_model_rot.inverse() * char_weapon_rot).normalize()
}

/// Computes the bone-local orientation mounting the curved Paladin heater shield cleanly
/// on the outer side of the left forearm (`lowerarm_l`), upright with the golden cross facing outward/forward.
fn compute_shield_socket_rotation(forearm_l: BoneRestPose) -> Quat {
    // In paladin_shield.glb: +Y is shield top (vertical), -Z is the convex silver+gold-cross OUTER face, +X is right.
    // Position shield cleanly outside the left forearm standing upright with its golden-cross face
    // angled outward-forward toward Vaelor during combat guard and Parry.
    let shield_front_char = Vec3::new(-0.92, 0.05, -0.38).normalize();
    let shield_up_hint = Vec3::new(0.05, 0.96, 0.26).normalize();
    let z_axis = -shield_front_char;
    let x_axis = shield_up_hint.cross(z_axis).normalize_or_zero();
    let y_axis = z_axis.cross(x_axis).normalize_or_zero();
    let char_shield_rot = Quat::from_mat3(&Mat3::from_cols(x_axis, y_axis, z_axis));
    (forearm_l.rest_model_rot.inverse() * char_shield_rot).normalize()
}

/// Query tuple for harvesting weapon/shield material handles and glTF material names.
type WeaponMaterialQuery<'a> = (
    Option<&'a Name>,
    Option<&'a MeshMaterial3d<StandardMaterial>>,
    Option<&'a GltfMaterialName>,
);

/// Bundled asset registries used when harvesting weapon/shield materials.
#[derive(SystemParam)]
pub struct WeaponHarvestAssets<'w> {
    arena_mats: Option<Res<'w, ArenaMaterials>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    images: ResMut<'w, Assets<Image>>,
}

/// Harvests material handles from spawned weapon/shield `.glb` scenes once instantiated,
/// polishes their PBR roughness/clearcoat curves, and binds reactive combat emissive handles.
pub fn harvest_weapon_materials(
    mut commands: Commands,
    mut assets: WeaponHarvestAssets,
    pending_q: Query<(Entity, &PendingWeaponMaterials)>,
    children_q: Query<&Children>,
    mat_q: Query<WeaponMaterialQuery>,
    mut rig_q: Query<(&mut GltfHumanoidRig, Option<&mut BossPhase3GltfRig>)>,
) {
    let arena_mats = &assets.arena_mats;
    let materials = &mut assets.materials;
    let images = &mut assets.images;
    for (root_e, pending) in &pending_q {
        let Ok(children) = children_q.get(root_e) else {
            continue;
        };
        if children.is_empty() {
            continue;
        }
        let Ok((mut base_rig, mut p3_rig_opt)) = rig_q.get_mut(pending.owner) else {
            continue;
        };
        let rig: &mut GltfHumanoidRig = if pending.is_phase3_boss {
            let Some(ref mut p3) = p3_rig_opt else {
                continue;
            };
            &mut p3.0
        } else {
            &mut base_rig
        };

        let mut stack: Vec<Entity> = children.iter().collect();
        let mut collected = 0usize;
        while let Some(ent) = stack.pop() {
            if let Ok((name_opt, Some(mat_h), mat_name_opt)) = mat_q.get(ent) {
                collected += 1;
                let lower = name_opt
                    .map(|n| n.as_str().to_lowercase())
                    .unwrap_or_default();
                if let Some(mut mat) = materials.get_mut(&mat_h.0) {
                    if let Some(mat_name) = mat_name_opt {
                        polish_named_standard_material(&mat_name.0, &mut mat);
                        if let Some(am) = arena_mats {
                            attach_procedural_character_detail_maps(&mat_name.0, &mut mat, am);
                        }
                    }
                    ensure_material_texture_mipmaps(&mat, images);
                    let is_ember = lower.contains("ember")
                        || mat_name_opt.is_some_and(|mn| mn.0.to_lowercase().contains("ember"))
                        || mat.emissive.red > 0.8;
                    let is_leather_grip = lower.contains("grip")
                        || mat_name_opt.is_some_and(|mn| {
                            let m = mn.0.to_lowercase();
                            m.contains("grip") || m.contains("leather") || m.contains("haft")
                        });
                    match pending.role {
                        WeaponMaterialRole::PrimaryWeapon => {
                            if is_ember {
                                if !rig.ember_core_materials.contains(&mat_h.0) {
                                    rig.ember_core_materials.push(mat_h.0.clone());
                                }
                            } else if !is_leather_grip && !rig.weapon_materials.contains(&mat_h.0) {
                                // Telegraph glows follow the metal's grain and wear.
                                mat.emissive_texture = mat.base_color_texture.clone();
                                rig.weapon_materials.push(mat_h.0.clone());
                            }
                        }
                        WeaponMaterialRole::PaladinShield => {
                            if !rig.shield_materials.contains(&mat_h.0) {
                                rig.shield_materials.push(mat_h.0.clone());
                            }
                        }
                    }
                }
            }
            if let Ok(ch) = children_q.get(ent) {
                stack.extend(ch.iter());
            }
        }

        if collected > 0 {
            debug!(
                target: "ashbound::assets",
                role = ?pending.role,
                collected,
                ember_mats = rig.ember_core_materials.len(),
                "Harvested bone-socketed weapon/shield PBR materials"
            );
            commands.entity(root_e).remove::<PendingWeaponMaterials>();
        }
    }
}

/// Maps combatant [`ActionState`] to glTF `AnimationTransitions` when an external `.glb` provides clips.
pub fn drive_gltf_animations(
    states: Query<(&ActionState, Option<&PlayerLocomotion>, Option<&EnemyBody>)>,
    mut anim_q: Query<(
        &mut GltfAnimController,
        &mut AnimationPlayer,
        &mut AnimationTransitions,
    )>,
) {
    for (mut ctrl, mut player, mut transitions) in &mut anim_q {
        let Ok((state, p_loco, body)) = states.get(ctrl.owner) else {
            continue;
        };
        let speed = p_loco
            .map(|l| l.velocity.length())
            .or_else(|| body.map(|b| b.velocity.length()))
            .unwrap_or(0.0);

        let desired = match state {
            ActionState::Dead { .. } => ctrl.death_node,
            ActionState::Attack { .. } | ActionState::Riposte { .. } => ctrl.attack_node,
            ActionState::Locomotion if speed > 0.35 => ctrl.run_node,
            _ => ctrl.idle_node,
        };

        if ctrl.current_node != Some(desired) {
            ctrl.current_node = Some(desired);
            let active = transitions.play(&mut player, desired, Duration::from_millis(140));
            if matches!(state, ActionState::Locomotion) {
                active.repeat();
            }
        }
    }
}

/// Brightest a glowing blade gets, in linear emissive units.
pub const WEAPON_GLOW_CEILING: f32 = 2.6;
/// Armor only smolders, so the plates and their damage stay readable.
pub const ARMOR_GLOW_CEILING: f32 = 0.022;

/// Compresses a glow that covers a whole surface so the metal under it stays visible: bright
/// values approach `ceiling` instead of clipping to a flat pale shape. Order is kept, so a
/// stronger telegraph still reads as stronger. Eyes and the ember core skip this and stay hot.
pub fn tempered_glow(glow: LinearRgba, ceiling: f32) -> LinearRgba {
    let peak = glow.red.max(glow.green).max(glow.blue);
    let scale = ceiling / (ceiling + peak.max(0.0));
    // Less green and blue at high intensity keeps the color a forge orange.
    let warmth = 0.45 + 0.55 * scale;
    LinearRgba::new(
        glow.red * scale,
        glow.green * scale * warmth,
        glow.blue * scale * warmth,
        glow.alpha,
    )
}

/// Updates a `StandardMaterial`'s emissive color only when it actually changed, avoiding
/// spurious `AssetEvent::Modified` uniform re-uploads every frame.
#[inline]
pub fn set_material_emissive_if_changed(
    materials: &mut Assets<StandardMaterial>,
    handle: &Handle<StandardMaterial>,
    target: LinearRgba,
) -> bool {
    let changed = materials
        .get(handle)
        .is_some_and(|mat| mat.emissive != target);
    if changed && let Some(mut mat) = materials.get_mut(handle) {
        mat.emissive = target;
        return true;
    }
    false
}

type GltfRigAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut GltfHumanoidRig,
        Option<&'static mut BossPhase3GltfRig>,
        Option<&'static mut LocomotionAnimState>,
        &'static ActionState,
        Option<&'static HitReaction>,
        Option<&'static PlayerLocomotion>,
        Option<&'static BossVaelor>,
        Option<&'static EnemyBody>,
    ),
>;

/// Writes `next_rot` to `entity`'s [`Transform`] only when it differs beyond epsilon, avoiding
/// redundant change-detection dirty flags and hierarchy propagation on stationary bones.
#[inline]
fn set_bone_rot_if_changed(transforms: &mut Query<&mut Transform>, entity: Entity, next_rot: Quat) {
    if let Ok(mut tf) = transforms.get_mut(entity)
        && tf.rotation.dot(next_rot).abs() < 0.999_999
    {
        tf.rotation = next_rot;
    }
}

/// Applies an [`EvaluatedCombatPose`] to a single [`GltfHumanoidRig`] hierarchy (bones, 5-finger
/// grip curls, and reactive PBR emissives).
#[allow(clippy::too_many_arguments)]
fn apply_eval_to_gltf_rig(
    rig: &mut GltfHumanoidRig,
    eval: &EvaluatedCombatPose,
    state: &ActionState,
    boss_phase: u8,
    root_scale_override: Vec3,
    materials: &mut Assets<StandardMaterial>,
    transforms: &mut Query<&mut Transform>,
) {
    if !rig.uses_clip_player {
        let s = rig.rig_height_scale * root_scale_override.y;
        if let Ok(mut tf) = transforms.get_mut(rig.scene_root) {
            let next_pos = Vec3::new(
                eval.root_offset.x * s,
                rig.base_foot_y + eval.root_offset.y * s,
                eval.root_offset.z * s,
            );
            if tf.translation.distance_squared(next_pos) > 1e-8 {
                tf.translation = next_pos;
            }
            if tf.rotation.dot(eval.root_rot).abs() < 0.999_999 {
                tf.rotation = eval.root_rot;
            }
            if tf.scale.distance_squared(root_scale_override) > 1e-8 {
                tf.scale = root_scale_override;
            }
        }

        if let Some(b) = rig.bones.pelvis {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(eval.pelvis_rot));
        }

        let s1 = eval
            .spine_lower_rot
            .unwrap_or_else(|| Quat::IDENTITY.slerp(eval.torso_rot, 0.28));
        let s2 = eval
            .spine_mid_rot
            .unwrap_or_else(|| Quat::IDENTITY.slerp(eval.torso_rot, 0.36));
        let s3 = eval
            .spine_upper_rot
            .unwrap_or_else(|| Quat::IDENTITY.slerp(eval.torso_rot, 0.36));

        if let Some(b) = rig.bones.spine_01 {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(s1));
        }
        if let Some(b) = rig.bones.spine_02 {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(s2));
        }
        if let Some(b) = rig.bones.spine_03 {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(s3));
        }

        if let Some(b) = rig.bones.clavicle_l {
            set_bone_rot_if_changed(
                transforms,
                b.entity,
                b.apply_char_delta(eval.clavicle_l_rot),
            );
        }
        if let Some(b) = rig.bones.clavicle_r {
            set_bone_rot_if_changed(
                transforms,
                b.entity,
                b.apply_char_delta(eval.clavicle_r_rot),
            );
        }

        let neck_q = Quat::IDENTITY.slerp(eval.head_rot, 0.35);
        let head_q = Quat::IDENTITY.slerp(eval.head_rot, 0.65);
        if let Some(b) = rig.bones.neck {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(neck_q));
        }
        if let Some(b) = rig.bones.head {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(head_q));
        }

        let r_upper_delta = (eval.right_arm_rot * rig.neutral.upperarm_r_to_down).normalize();
        let r_lower_delta =
            (eval.right_forearm_rot * rig.neutral.lowerarm_r_to_straight).normalize();
        if let Some(b) = rig.bones.upperarm_r {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(r_upper_delta));
        }
        if let Some(b) = rig.bones.lowerarm_r {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(r_lower_delta));
        }
        if let Some(b) = rig.bones.hand_r {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(eval.weapon_rot));
        }

        let l_upper_delta = (eval.left_arm_rot * rig.neutral.upperarm_l_to_down).normalize();
        let l_lower_delta =
            (eval.left_forearm_rot * rig.neutral.lowerarm_l_to_straight).normalize();
        if let Some(b) = rig.bones.upperarm_l {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(l_upper_delta));
        }
        if let Some(b) = rig.bones.lowerarm_l {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(l_lower_delta));
        }
        if let Some(b) = rig.bones.hand_l {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(eval.left_hand_rot));
        }

        let grip_strength = if state.is_dead() { 0.35 } else { 1.0 };
        if (rig.last_right_grip - grip_strength).abs() > 1e-4 {
            rig.last_right_grip = grip_strength;
            for f in &rig.bones.right_fingers {
                let delta =
                    Quat::from_axis_angle(f.char_curl_axis, f.grip_curl_rad * grip_strength);
                set_bone_rot_if_changed(transforms, f.rest.entity, f.rest.apply_char_delta(delta));
            }
        }
        let left_grip = if state.is_dead() {
            0.35
        } else if rig.is_boss {
            0.65
        } else {
            0.92
        };
        if (rig.last_left_grip - left_grip).abs() > 1e-4 {
            rig.last_left_grip = left_grip;
            for f in &rig.bones.left_fingers {
                let delta = Quat::from_axis_angle(f.char_curl_axis, f.grip_curl_rad * left_grip);
                set_bone_rot_if_changed(transforms, f.rest.entity, f.rest.apply_char_delta(delta));
            }
        }

        let l_thigh = (eval.left_leg_rot * rig.neutral.thigh_l_to_down).normalize();
        let r_thigh = (eval.right_leg_rot * rig.neutral.thigh_r_to_down).normalize();
        if let Some(b) = rig.bones.thigh_l {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(l_thigh));
        }
        if let Some(b) = rig.bones.calf_l {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(eval.left_shin_rot));
        }
        if let Some(b) = rig.bones.foot_l {
            let foot_delta = eval.left_foot_rot.unwrap_or_else(|| {
                let (lx, _, _) = eval.left_leg_rot.to_euler(EulerRot::XYZ);
                let (sx, _, _) = eval.left_shin_rot.to_euler(EulerRot::XYZ);
                Quat::from_rotation_x((-(lx + sx) * 0.55).clamp(-0.55, 0.55))
            });
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(foot_delta));
        }
        if let Some(b) = rig.bones.thigh_r {
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(r_thigh));
        }
        if let Some(b) = rig.bones.calf_r {
            set_bone_rot_if_changed(
                transforms,
                b.entity,
                b.apply_char_delta(eval.right_shin_rot),
            );
        }
        if let Some(b) = rig.bones.foot_r {
            let foot_delta = eval.right_foot_rot.unwrap_or_else(|| {
                let (rx, _, _) = eval.right_leg_rot.to_euler(EulerRot::XYZ);
                let (sx, _, _) = eval.right_shin_rot.to_euler(EulerRot::XYZ);
                Quat::from_rotation_x((-(rx + sx) * 0.55).clamp(-0.55, 0.55))
            });
            set_bone_rot_if_changed(transforms, b.entity, b.apply_char_delta(foot_delta));
        }
    }

    // Escalating Phase 2 -> Phase 3 smoldering ember armor filigree + crisp wind-up blade glint
    let phase_armor_smolder = if rig.is_boss && !state.is_dead() {
        if boss_phase >= 3 {
            LinearRgba::new(0.42, 0.085, 0.014, 0.0)
        } else if boss_phase >= 2 {
            LinearRgba::new(0.18, 0.032, 0.005, 0.0)
        } else {
            LinearRgba::new(0.0, 0.0, 0.0, 0.0)
        }
    } else {
        LinearRgba::new(0.0, 0.0, 0.0, 0.0)
    };
    let target_armor_emissive = tempered_glow(
        LinearRgba::new(
            eval.armor_emissive.red + phase_armor_smolder.red,
            eval.armor_emissive.green + phase_armor_smolder.green,
            eval.armor_emissive.blue + phase_armor_smolder.blue,
            1.0,
        ),
        ARMOR_GLOW_CEILING,
    );
    let windup_weapon_glint = if rig.is_boss
        && matches!(state, ActionState::Attack { elapsed, .. } if *elapsed > 0.14 && *elapsed < 0.72)
    {
        LinearRgba::new(0.55, 0.24, 0.08, 0.0)
    } else {
        LinearRgba::new(0.0, 0.0, 0.0, 0.0)
    };
    let target_weapon_emissive = tempered_glow(
        LinearRgba::new(
            eval.weapon_emissive.red + windup_weapon_glint.red,
            eval.weapon_emissive.green + windup_weapon_glint.green,
            eval.weapon_emissive.blue + windup_weapon_glint.blue,
            1.0,
        ),
        WEAPON_GLOW_CEILING,
    );

    // Cache last-applied emissives on `GltfHumanoidRig` so steady frames never poll 20+ asset handles.
    if rig.last_armor_emissive != Some(target_armor_emissive) {
        rig.last_armor_emissive = Some(target_armor_emissive);
        for h in &rig.armor_materials {
            set_material_emissive_if_changed(materials, h, target_armor_emissive);
        }
    }
    if !rig.weapon_materials.is_empty() && rig.last_weapon_emissive != Some(target_weapon_emissive)
    {
        rig.last_weapon_emissive = Some(target_weapon_emissive);
        for h in &rig.weapon_materials {
            set_material_emissive_if_changed(materials, h, target_weapon_emissive);
        }
    }
    if !rig.ember_core_materials.is_empty()
        && rig.last_ember_core_emissive != Some(eval.ember_core_emissive)
    {
        rig.last_ember_core_emissive = Some(eval.ember_core_emissive);
        for h in &rig.ember_core_materials {
            set_material_emissive_if_changed(materials, h, eval.ember_core_emissive);
        }
    }
    if !rig.shield_materials.is_empty() && rig.last_shield_emissive != Some(eval.shield_emissive) {
        rig.last_shield_emissive = Some(eval.shield_emissive);
        for h in &rig.shield_materials {
            set_material_emissive_if_changed(materials, h, eval.shield_emissive);
        }
    }
    let target_eye_emissive = if state.is_dead() {
        LinearRgba::BLACK
    } else if boss_phase >= 3 {
        LinearRgba::new(
            32.0 * eval.eye_boost,
            6.4 * eval.eye_boost,
            0.95 * eval.eye_boost,
            1.0,
        )
    } else if boss_phase >= 2 {
        LinearRgba::new(
            20.0 * eval.eye_boost,
            2.8 * eval.eye_boost,
            0.35 * eval.eye_boost,
            1.0,
        )
    } else {
        LinearRgba::new(
            11.5 * eval.eye_boost,
            1.8 * eval.eye_boost,
            0.25 * eval.eye_boost,
            1.0,
        )
    };
    if !rig.eye_materials.is_empty() && rig.last_eye_emissive != Some(target_eye_emissive) {
        rig.last_eye_emissive = Some(target_eye_emissive);
        for h in &rig.eye_materials {
            set_material_emissive_if_changed(materials, h, target_eye_emissive);
        }
    }
}

/// Bundled read-only resources for [`animate_gltf_humanoid_rigs`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct GltfRigAnimCtx<'w> {
    time: Res<'w, Time>,
    cfg: Res<'w, CombatConfig>,
    moves: Res<'w, MoveTable>,
    cutscene: Option<Res<'w, BossCutsceneState>>,
}

/// Evaluates the full Souls-like combat choreography (`Locomotion`, combos, DodgeRoll, Parry,
/// Riposte, Heal, HitStun, Staggered, PhaseTransition, Phase3Cutscene, Dead, and all 18 of
/// Vaelor's boss moves), manages Beat 2 armor-piece detachment & Beat 3 zero-hitch muscular GLB
/// swap, and drives all 53 humanoid bones + 5-finger grip curls + reactive PBR emissives.
pub fn animate_gltf_humanoid_rigs(
    ctx: GltfRigAnimCtx,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut rigs_q: GltfRigAnimQuery,
    mut transforms: Query<&mut Transform>,
    mut visibilities: Query<&mut Visibility>,
) {
    let t = ctx.time.elapsed_secs();
    let cfg = &ctx.cfg;
    let moves = &ctx.moves;
    let cs = ctx.cutscene.as_deref();

    for (mut rig, mut p3_rig_opt, mut loco_opt, state, hit_react_opt, p_loco, b_loco, body) in
        &mut rigs_q
    {
        let speed = p_loco
            .map(|l| l.velocity.length())
            .or_else(|| body.map(|b| b.velocity.length()))
            .unwrap_or(0.0);
        let boss_phase = b_loco.map(|b| b.phase).unwrap_or(1);
        let attack_strafe = b_loco.map(|b| b.attack_strafe_dir).unwrap_or(1.0);
        let in_locomotion = matches!(state, ActionState::Locomotion);

        let raw_eval: EvaluatedCombatPose = if let Some(ref loco) = loco_opt {
            crate::animation::evaluate_combatant_pose_with_locomotion(
                t,
                rig.is_boss,
                boss_phase,
                attack_strafe,
                loco,
                state,
                hit_react_opt,
                cfg,
                moves,
            )
        } else {
            crate::animation::evaluate_combatant_pose(
                t,
                rig.is_boss,
                boss_phase,
                attack_strafe,
                speed,
                state,
                hit_react_opt,
                cfg,
                moves,
            )
        };
        let eval = if let Some(ref mut loco) = loco_opt {
            loco.apply_transition_crossfade(raw_eval, in_locomotion)
        } else {
            raw_eval
        };

        let use_phase3_model = rig.is_boss
            && p3_rig_opt.is_some()
            && (boss_phase >= 3 && cs.is_none_or(|c| c.phase3_form_active || !c.active));

        if rig.is_boss {
            // Greatsword hand sockets are hidden while the blade stands buried in the flagstones.
            let hand_vis = if crate::animation::planted_sword::sword_in_hand(cs) {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            let p3_socket = p3_rig_opt.as_deref().and_then(|p| p.0.weapon_socket_entity);
            for e in [rig.weapon_socket_entity, p3_socket].into_iter().flatten() {
                if let Ok(mut vis) = visibilities.get_mut(e)
                    && *vis != hand_vis
                {
                    *vis = hand_vis;
                }
            }

            // Piece-by-piece chest armor visibility during Beat 2 (and clean restoration on rematch!)
            let hide_left_p = cs.is_some_and(|c| c.left_pauldron_ripped) || use_phase3_model;
            let hide_right_p = cs.is_some_and(|c| c.right_pauldron_ripped) || use_phase3_model;
            let hide_cuirass = cs.is_some_and(|c| c.cuirass_ripped) || use_phase3_model;

            for &e in &rig.left_pauldron_nodes {
                if let Ok(mut vis) = visibilities.get_mut(e) {
                    let want = if hide_left_p {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                    if *vis != want {
                        *vis = want;
                    }
                }
            }
            for &e in &rig.right_pauldron_nodes {
                if let Ok(mut vis) = visibilities.get_mut(e) {
                    let want = if hide_right_p {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                    if *vis != want {
                        *vis = want;
                    }
                }
            }
            for &e in &rig.cuirass_nodes {
                if let Ok(mut vis) = visibilities.get_mut(e) {
                    let want = if hide_cuirass {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                    if *vis != want {
                        *vis = want;
                    }
                }
            }

            // Toggle visibility between armored boss.glb and pre-spawned bare-chested boss_phase3.glb
            if let Some(ref mut p3_rig) = p3_rig_opt {
                if let Ok(mut vis) = visibilities.get_mut(rig.scene_root) {
                    let want = if use_phase3_model {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                    if *vis != want {
                        *vis = want;
                    }
                }
                if let Ok(mut vis) = visibilities.get_mut(p3_rig.0.scene_root) {
                    let want = if use_phase3_model {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    };
                    if *vis != want {
                        *vis = want;
                    }
                }

                if use_phase3_model {
                    // boss_phase3.glb is natively 1.16x taller; smoothly swell from 1.0/1.16 -> 1.0
                    // during Beat 3 (5.2..6.6s) so his body physically expands seamlessly!
                    let target_factor = cs.map(|c| c.boss_scale_factor).unwrap_or(1.16);
                    let rel_scale = (target_factor / 1.16).clamp(0.86, 1.06);
                    apply_eval_to_gltf_rig(
                        &mut p3_rig.0,
                        &eval,
                        state,
                        boss_phase,
                        Vec3::splat(rel_scale),
                        &mut materials,
                        &mut transforms,
                    );
                    continue;
                }
            }
        }

        let base_scale = if rig.is_boss && boss_phase >= 3 && p3_rig_opt.is_none() {
            Vec3::splat(cs.map(|c| c.boss_scale_factor).unwrap_or(1.16))
        } else {
            Vec3::ONE
        };
        apply_eval_to_gltf_rig(
            &mut rig,
            &eval,
            state,
            boss_phase,
            base_scale,
            &mut materials,
            &mut transforms,
        );
    }
}

/// Updates the dynamic flickering orange-red [`BossSwordEmberLight`] attached to Vaelor's
/// greatsword ember core so his ignited Phase 2 blade and flame-charged special attacks
/// dramatically illuminate wet cobblestones and armor right before impact.
pub fn update_boss_sword_ember_light(
    time: Res<Time>,
    moves: Res<MoveTable>,
    boss_q: Query<(&BossVaelor, &ActionState)>,
    mut lights_q: Query<(&mut PointLight, &BossSwordEmberLight, &InheritedVisibility)>,
) {
    let t = time.elapsed_secs();
    let base_color = Color::srgb(1.0, 0.34, 0.08);
    let flame_burst_color = Color::srgb(1.0, 0.56, 0.16);
    for (mut light, cfg, inherited_vis) in &mut lights_q {
        // Skip hidden rig lights (e.g., pre-spawned hidden Phase 3 sword light during Phases 1-2).
        if !inherited_vis.get() {
            continue;
        }
        let (target_intensity, target_range, target_color) = match boss_q.get(cfg.owner) {
            Ok((boss, state)) if !state.is_dead() => {
                let flicker = 1.0
                    + (t * 11.4).sin() * 0.14
                    + (t * 21.3 + 0.7).sin() * 0.08
                    + (t * 5.1).cos() * 0.05;
                // Full Phase 3 sword fire only ignites at the SwordPullAndIgnite extraction frame.
                let pre_extraction_cutscene = matches!(
                    state,
                    ActionState::Phase3Cutscene { elapsed, .. }
                        if *elapsed < PHASE3_SWORD_EXTRACT_S
                );
                let phase3_flame_active = boss.phase >= 3 && !pre_extraction_cutscene;
                let phase2_intensity = if pre_extraction_cutscene {
                    cfg.base_phase2_intensity * 0.04
                } else if phase3_flame_active {
                    cfg.base_phase2_intensity * 2.45 * flicker
                } else if boss.phase >= 2 {
                    cfg.base_phase2_intensity * flicker
                } else {
                    0.0
                };

                if let ActionState::Attack {
                    move_id, elapsed, ..
                } = *state
                    && let Some(ignite_t) = move_id.flame_ignition_time(moves.get(move_id))
                {
                    let def = moves.get(move_id);
                    if elapsed >= ignite_t && elapsed <= def.active_end {
                        // Incandescent flame-ignition burst right before unblockable strike!
                        let since = (elapsed - ignite_t).max(0.0);
                        let flare = 1.0 + 0.40 * (-since * 6.0).exp();
                        let p3_boost = if boss.phase >= 3 { 1.25 } else { 1.0 };
                        (
                            cfg.base_phase2_intensity * 2.95 * p3_boost * flicker * flare,
                            24.0,
                            flame_burst_color,
                        )
                    } else if elapsed < ignite_t {
                        let charge_u = (elapsed / ignite_t.max(0.01)).clamp(0.0, 1.0);
                        let simmer = cfg.base_phase2_intensity * (0.28 + 0.38 * charge_u) * flicker;
                        (
                            phase2_intensity.max(simmer),
                            if phase3_flame_active { 22.0 } else { 16.0 },
                            if phase3_flame_active {
                                flame_burst_color
                            } else {
                                base_color
                            },
                        )
                    } else {
                        let rec_u = ((elapsed - def.active_end)
                            / (def.total_duration - def.active_end).max(0.01))
                        .clamp(0.0, 1.0);
                        let fade = (1.0 - rec_u * 1.6).max(0.0);
                        (
                            phase2_intensity.max(cfg.base_phase2_intensity * 1.2 * fade),
                            if phase3_flame_active {
                                22.0
                            } else {
                                14.5 + 5.5 * fade
                            },
                            if phase3_flame_active {
                                flame_burst_color
                            } else {
                                base_color
                            },
                        )
                    }
                } else if phase3_flame_active {
                    let swing_boost = if matches!(state, ActionState::Attack { .. }) {
                        1.32
                    } else {
                        1.0
                    };
                    (phase2_intensity * swing_boost, 22.5, flame_burst_color)
                } else if boss.phase >= 2 {
                    let swing_boost = if matches!(state, ActionState::Attack { .. }) {
                        1.24
                    } else {
                        1.0
                    };
                    (phase2_intensity * swing_boost, 14.5, base_color)
                } else if matches!(
                    state,
                    ActionState::PhaseTransition { .. }
                        | ActionState::Attack {
                            move_id: crate::combat::state::AttackId::OverheadSlam
                                | crate::combat::state::AttackId::AshJumpSlam,
                            ..
                        }
                ) {
                    let pulse = 0.85 + 0.15 * (t * 14.0).sin();
                    (cfg.base_phase2_intensity * 0.30 * pulse, 14.5, base_color)
                } else {
                    (0.0, 14.5, base_color)
                }
            }
            _ => (0.0, 14.5, base_color),
        };
        if (light.intensity - target_intensity).abs() > 1e-3 {
            light.intensity = target_intensity;
        }
        if (light.range - target_range).abs() > 1e-2 {
            light.range = target_range;
        }
        if light.color != target_color {
            light.color = target_color;
        }
    }
}

/// Helper constant re-exported for tests validating weapon socket orientation math.
pub const GLTF_WEAPON_PI: f32 = PI;
pub const GLTF_WEAPON_HALF_PI: f32 = FRAC_PI_2;
