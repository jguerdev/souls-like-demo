use std::f32::consts::{FRAC_PI_2, PI};

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::animation::gltf_rig::{
    BossSwordEmberLight, OptionalGltfModels, set_material_emissive_if_changed,
};
use crate::animation::locomotion::LocomotionAnimState;
use crate::animation::meshes::{
    build_axe_haft_mesh, build_axe_head_mesh, build_boss_pauldron_mesh, build_cape_mesh,
    build_cuirass_mesh, build_heater_shield_mesh, build_joint_guard_mesh, build_knight_helm_mesh,
    build_pauldron_mesh, build_sabaton_boot_mesh, build_sword_blade_mesh,
    build_sword_crossguard_mesh, build_sword_ember_core_mesh, build_sword_pommel_mesh,
    build_tapered_limb_mesh, build_tasset_skirt_mesh,
};
use crate::animation::pose::{evaluate_combatant_pose, evaluate_combatant_pose_with_locomotion};
use crate::arena::{ArenaMaterials, make_hammered_metal_orm_image};
use crate::boss::BossVaelor;
use crate::combat::state::{ActionState, BossCutsceneState, CombatConfig, HitReaction, MoveTable};
use crate::enemy::EnemyBody;
use crate::enemy::mob::Mob;
use crate::player::{Player, PlayerLocomotion};

/// Human-proportioned articulated medieval knight rig with elbow, knee, and cape joints
/// plus reactive weapon/shield/visor emissive materials for Souls-like telegraphs and parries.
#[derive(Component, Debug, Clone)]
pub struct ArticulatedRig {
    pub root_visual: Entity,
    pub torso: Entity,
    pub head: Entity,
    pub cape: Entity,
    pub right_arm: Entity,
    pub right_forearm: Entity,
    pub weapon: Entity,
    pub left_arm: Entity,
    pub left_forearm: Entity,
    pub left_leg: Entity,
    pub left_shin: Entity,
    pub right_leg: Entity,
    pub right_shin: Entity,
    pub armor_material: Handle<StandardMaterial>,
    pub weapon_material: Handle<StandardMaterial>,
    pub ember_core_material: Option<Handle<StandardMaterial>>,
    pub shield_material: Option<Handle<StandardMaterial>>,
    pub eye_material: Option<Handle<StandardMaterial>>,
    pub cuirass_entity: Option<Entity>,
    pub left_pauldron_entities: Vec<Entity>,
    pub right_pauldron_entities: Vec<Entity>,
    pub muscular_torso_entity: Option<Entity>,
    pub is_boss: bool,
}

/// Bundled asset registries for spawning procedural fallback knight rigs.
#[derive(SystemParam)]
pub(crate) struct FallbackRigAssets<'w> {
    arena_mats: Option<Res<'w, ArenaMaterials>>,
    images: ResMut<'w, Assets<Image>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
}

/// Spawns articulated gothic knight PBR rigs for any combatant without an external `.glb` override.
pub(crate) fn spawn_articulated_rigs(
    mut commands: Commands,
    models: Res<OptionalGltfModels>,
    mut assets: FallbackRigAssets,
    player_q: Query<Entity, (With<Player>, Without<ArticulatedRig>)>,
    boss_q: Query<Entity, (With<BossVaelor>, Without<ArticulatedRig>)>,
    mob_q: Query<Entity, (With<Mob>, Without<ArticulatedRig>)>,
) {
    let metal_diff = assets
        .arena_mats
        .as_ref()
        .and_then(|m| m.metal_diffuse_tex.clone());
    let metal_norm = assets.arena_mats.as_ref().and_then(|m| {
        m.metal_normal_tex
            .clone()
            .or_else(|| Some(m.hammered_metal_normal.clone()))
    });
    let cloth_norm = assets
        .arena_mats
        .as_ref()
        .map(|m| m.woven_cloth_normal.clone());
    let leather_norm = assets
        .arena_mats
        .as_ref()
        .map(|m| m.worn_leather_normal.clone());

    if models.player_gltf.is_none()
        && let Ok(player_e) = player_q.single()
    {
        let rig = build_knight_rig(
            &mut commands,
            &mut assets,
            metal_diff.clone(),
            metal_norm.clone(),
            cloth_norm.clone(),
            leather_norm.clone(),
            player_e,
            RigStyle::Paladin,
        );
        commands
            .entity(player_e)
            .insert((Visibility::default(), rig));
    }

    if models.boss_gltf.is_none()
        && let Ok(boss_e) = boss_q.single()
    {
        let rig = build_knight_rig(
            &mut commands,
            &mut assets,
            metal_diff.clone(),
            metal_norm.clone(),
            cloth_norm.clone(),
            leather_norm.clone(),
            boss_e,
            RigStyle::Vaelor,
        );
        commands.entity(boss_e).insert((Visibility::default(), rig));
    }

    for mob_e in &mob_q {
        let rig = build_knight_rig(
            &mut commands,
            &mut assets,
            metal_diff.clone(),
            metal_norm.clone(),
            cloth_norm.clone(),
            leather_norm.clone(),
            mob_e,
            RigStyle::Hollow,
        );
        commands.entity(mob_e).insert((Visibility::default(), rig));
    }
}

/// Who a procedural knight rig dresses up as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RigStyle {
    Paladin,
    Vaelor,
    /// Rusted plate, rotten cloth, and a plain longsword.
    Hollow,
}

/// Visual height/mass scale of Vaelor relative to the human-proportioned Paladin player.
const BOSS_RIG_SCALE: f32 = 1.66;

/// Constructs a light-armored Paladin knight with battleaxe (player) or a towering, ominous
/// blackened-iron warden with massive greatsword (Vaelor) using smooth tangented armor meshes.
#[allow(clippy::too_many_arguments)]
fn build_knight_rig(
    commands: &mut Commands,
    assets: &mut FallbackRigAssets,
    metal_diff: Option<Handle<Image>>,
    metal_norm: Option<Handle<Image>>,
    cloth_norm: Option<Handle<Image>>,
    leather_norm: Option<Handle<Image>>,
    owner: Entity,
    style: RigStyle,
) -> ArticulatedRig {
    let is_boss = style == RigStyle::Vaelor;
    let is_hollow = style == RigStyle::Hollow;
    let images = &mut assets.images;
    let meshes = &mut assets.meshes;
    let materials = &mut assets.materials;
    let scale = if is_boss { BOSS_RIG_SCALE } else { 1.0 };
    let foot_offset_y = if is_boss { -1.38 } else { -0.94 };

    let armor_orm = images.add(make_hammered_metal_orm_image(
        if is_boss { 104 } else { 96 },
        if is_boss { 32 } else { 22 },
    ));
    let blade_orm = images.add(make_hammered_metal_orm_image(88, 16));

    // Boss: dark forged gothic iron matching gltf_rig.rs reflectance & satin hammered sheen;
    // Player: burnished silver-steel Paladin plate with natural sky/sun reflections.
    let armor_mat = materials.add(StandardMaterial {
        base_color: if is_boss {
            Color::srgb(0.28, 0.30, 0.35)
        } else if is_hollow {
            Color::srgb(0.34, 0.25, 0.19)
        } else {
            Color::srgb(0.72, 0.75, 0.80)
        },
        base_color_texture: metal_diff.clone(),
        normal_map_texture: metal_norm.clone(),
        metallic_roughness_texture: Some(armor_orm.clone()),
        occlusion_texture: Some(armor_orm.clone()),
        metallic: if is_boss { 0.88 } else { 0.90 },
        perceptual_roughness: if is_boss { 0.70 } else { 0.62 },
        reflectance: if is_boss { 0.62 } else { 0.58 },
        clearcoat: if is_boss { 0.28 } else { 0.24 },
        clearcoat_perceptual_roughness: if is_boss { 0.24 } else { 0.22 },
        ..default()
    });
    let under_mat = materials.add(StandardMaterial {
        base_color: if is_boss {
            Color::srgb(0.14, 0.15, 0.18)
        } else if is_hollow {
            Color::srgb(0.20, 0.16, 0.13)
        } else {
            Color::srgb(0.46, 0.48, 0.53)
        },
        normal_map_texture: metal_norm.clone(),
        metallic: if is_boss { 0.68 } else { 0.52 },
        perceptual_roughness: if is_boss { 0.60 } else { 0.58 },
        ..default()
    });
    // Boss: weathered gunmetal forged iron trim; Player: antique brushed Paladin gold filigree.
    let trim_mat = materials.add(StandardMaterial {
        base_color: if is_boss {
            Color::srgb(0.36, 0.36, 0.40)
        } else if is_hollow {
            Color::srgb(0.27, 0.20, 0.15)
        } else {
            Color::srgb(0.86, 0.71, 0.34)
        },
        base_color_texture: metal_diff.clone(),
        normal_map_texture: metal_norm.clone(),
        metallic_roughness_texture: Some(armor_orm.clone()),
        metallic: 0.94,
        perceptual_roughness: if is_boss { 0.60 } else { 0.56 },
        reflectance: 0.60,
        clearcoat: if is_boss { 0.26 } else { 0.22 },
        clearcoat_perceptual_roughness: 0.20,
        ..default()
    });
    let leather_mat = materials.add(StandardMaterial {
        base_color: if is_boss {
            Color::srgb(0.14, 0.11, 0.10)
        } else {
            Color::srgb(0.36, 0.22, 0.12)
        },
        normal_map_texture: leather_norm,
        metallic: 0.0,
        perceptual_roughness: 0.74,
        reflectance: 0.36,
        clearcoat: 0.0,
        ..default()
    });
    let haft_wood_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.28, 0.17, 0.10),
        metallic: 0.0,
        perceptual_roughness: 0.80,
        reflectance: 0.34,
        ..default()
    });
    // Boss: deep obsidian-charcoal tattered shroud; Player: matte woven ivory-cream Paladin mantle.
    let cloak_mat = materials.add(StandardMaterial {
        base_color: if is_boss {
            Color::srgb(0.10, 0.095, 0.12)
        } else if is_hollow {
            Color::srgb(0.17, 0.13, 0.10)
        } else {
            Color::srgb(0.84, 0.81, 0.75)
        },
        normal_map_texture: cloth_norm,
        metallic: 0.0,
        perceptual_roughness: 0.95,
        reflectance: 0.18,
        clearcoat: 0.0,
        double_sided: true,
        cull_mode: None,
        ..default()
    });
    let visor_slit_mat = materials.add(StandardMaterial {
        base_color: Color::srgb(0.03, 0.03, 0.04),
        metallic: 0.10,
        perceptual_roughness: 0.85,
        ..default()
    });
    let weapon_mat = materials.add(StandardMaterial {
        base_color: if is_boss {
            Color::srgb(0.34, 0.36, 0.42)
        } else if is_hollow {
            Color::srgb(0.42, 0.36, 0.31)
        } else {
            Color::srgb(0.76, 0.79, 0.84)
        },
        base_color_texture: metal_diff.clone(),
        normal_map_texture: metal_norm.clone(),
        metallic_roughness_texture: Some(blade_orm),
        emissive: LinearRgba::BLACK,
        metallic: 0.96,
        perceptual_roughness: if is_boss { 0.60 } else { 0.58 },
        reflectance: 0.60,
        clearcoat: 0.24,
        clearcoat_perceptual_roughness: 0.20,
        ..default()
    });
    let ember_core_mat = if is_boss {
        Some(materials.add(StandardMaterial {
            base_color: Color::srgb(0.22, 0.06, 0.04),
            emissive: LinearRgba::new(2.2, 0.32, 0.05, 1.0),
            metallic: 0.65,
            perceptual_roughness: 0.28,
            ..default()
        }))
    } else {
        None
    };
    let shield_mat = if style == RigStyle::Paladin {
        Some(materials.add(StandardMaterial {
            base_color: Color::srgb(0.72, 0.75, 0.80),
            base_color_texture: metal_diff,
            normal_map_texture: metal_norm,
            metallic_roughness_texture: Some(armor_orm),
            emissive: LinearRgba::BLACK,
            metallic: 0.90,
            perceptual_roughness: 0.62,
            reflectance: 0.58,
            clearcoat: 0.24,
            clearcoat_perceptual_roughness: 0.22,
            ..default()
        }))
    } else {
        None
    };
    let eye_mat = if is_boss {
        Some(materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.26, 0.08),
            emissive: LinearRgba::new(11.5, 1.8, 0.25, 1.0),
            ..default()
        }))
    } else {
        None
    };

    let root_visual = commands
        .spawn((
            Name::new(if is_boss {
                "VaelorRigRoot"
            } else if is_hollow {
                "HollowRigRoot"
            } else {
                "PlayerRigRoot"
            }),
            Transform::from_xyz(0.0, foot_offset_y, 0.0).with_scale(Vec3::splat(scale)),
            Visibility::default(),
        ))
        .id();
    commands.entity(owner).add_child(root_visual);

    let thigh_mesh = meshes.add(build_tapered_limb_mesh(0.088, 0.094, 0.068, 0.072, 0.44));
    let shin_mesh = meshes.add(build_tapered_limb_mesh(0.066, 0.070, 0.052, 0.056, 0.38));
    let knee_mesh = meshes.add(build_joint_guard_mesh(0.072));
    let boot_mesh = meshes.add(build_sabaton_boot_mesh());

    let mut spawn_leg =
        |name: &'static str, shin_name: &'static str, x_pos: f32| -> (Entity, Entity) {
            let shin = commands
                .spawn((
                    Name::new(shin_name),
                    Transform::from_xyz(0.0, -0.44, 0.0),
                    Visibility::default(),
                ))
                .with_children(|p| {
                    p.spawn((
                        Mesh3d(knee_mesh.clone()),
                        MeshMaterial3d(trim_mat.clone()),
                        Transform::from_xyz(0.0, 0.0, -0.025),
                    ));
                    p.spawn((
                        Mesh3d(shin_mesh.clone()),
                        MeshMaterial3d(armor_mat.clone()),
                        Transform::IDENTITY,
                    ));
                    p.spawn((
                        Mesh3d(boot_mesh.clone()),
                        MeshMaterial3d(armor_mat.clone()),
                        Transform::from_xyz(0.0, -0.46, 0.0),
                    ));
                })
                .id();

            let leg = commands
                .spawn((
                    Name::new(name),
                    Transform::from_xyz(x_pos, 0.90, 0.0),
                    Visibility::default(),
                ))
                .with_children(|p| {
                    p.spawn((
                        Mesh3d(thigh_mesh.clone()),
                        MeshMaterial3d(under_mat.clone()),
                        Transform::IDENTITY,
                    ));
                    p.spawn((
                        Mesh3d(thigh_mesh.clone()),
                        MeshMaterial3d(armor_mat.clone()),
                        Transform::from_xyz(0.0, -0.04, -0.008)
                            .with_scale(Vec3::new(0.98, 0.78, 1.04)),
                    ));
                })
                .add_child(shin)
                .id();
            (leg, shin)
        };

    let (left_leg, left_shin) = spawn_leg("LeftLegPivot", "LeftShinPivot", -0.125);
    let (right_leg, right_shin) = spawn_leg("RightLegPivot", "RightShinPivot", 0.125);

    let cuirass_mesh = meshes.add(build_cuirass_mesh(is_boss));
    let tasset_mesh = meshes.add(build_tasset_skirt_mesh(is_boss));
    let belt_mesh = meshes.add(Cuboid::new(if is_boss { 0.40 } else { 0.34 }, 0.065, 0.27));
    let buckle_mesh = meshes.add(Cuboid::new(0.08, 0.075, 0.035));
    let left_pauldron_mesh = meshes.add(if is_boss {
        build_boss_pauldron_mesh(-1.0)
    } else {
        build_pauldron_mesh(-1.0)
    });
    let right_pauldron_mesh = meshes.add(if is_boss {
        build_boss_pauldron_mesh(1.0)
    } else {
        build_pauldron_mesh(1.0)
    });
    let shoulder_spike_mesh = meshes.add(Cone::new(0.038, 0.30));
    let cape_mesh = meshes.add(build_cape_mesh(
        if is_boss { 0.58 } else { 0.42 },
        if is_boss { 0.88 } else { 0.58 },
        if is_boss { 1.30 } else { 1.00 },
    ));

    let cape = commands
        .spawn((
            Name::new("CapePivot"),
            Transform::from_xyz(0.0, 0.56, 0.13),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(cape_mesh),
                MeshMaterial3d(cloak_mat.clone()),
                Transform::IDENTITY,
            ));
        })
        .id();

    let mut cuirass_entity = None;
    let mut left_pauldron_entities = Vec::new();
    let mut right_pauldron_entities = Vec::new();
    let mut muscular_torso_entity = None;
    let muscular_skin_mat = if is_boss {
        Some(materials.add(StandardMaterial {
            base_color: Color::srgb(0.34, 0.205, 0.135),
            emissive: LinearRgba::new(0.42, 0.12, 0.02, 1.0),
            metallic: 0.0,
            perceptual_roughness: 0.64,
            reflectance: 0.34,
            clearcoat: 0.0,
            ..default()
        }))
    } else {
        None
    };
    let muscular_mesh = if is_boss {
        Some(meshes.add(build_cuirass_mesh(true)))
    } else {
        None
    };

    let torso = commands
        .spawn((
            Name::new("TorsoPivot"),
            Transform::from_xyz(0.0, 0.90, 0.0),
            Visibility::default(),
        ))
        .with_children(|p| {
            cuirass_entity = Some(
                p.spawn((
                    Mesh3d(cuirass_mesh),
                    MeshMaterial3d(armor_mat.clone()),
                    Transform::IDENTITY,
                ))
                .id(),
            );
            if let (Some(m_mesh), Some(m_mat)) = (muscular_mesh, muscular_skin_mat) {
                muscular_torso_entity = Some(
                    p.spawn((
                        Name::new("VaelorFallbackMuscularTorso"),
                        Mesh3d(m_mesh),
                        MeshMaterial3d(m_mat),
                        Transform::from_scale(Vec3::new(1.16, 1.04, 1.14)),
                        Visibility::Hidden,
                    ))
                    .id(),
                );
            }
            p.spawn((
                Mesh3d(tasset_mesh),
                MeshMaterial3d(under_mat.clone()),
                Transform::IDENTITY,
            ));
            p.spawn((
                Mesh3d(belt_mesh),
                MeshMaterial3d(leather_mat.clone()),
                Transform::from_xyz(0.0, 0.04, 0.0),
            ));
            p.spawn((
                Mesh3d(buckle_mesh),
                MeshMaterial3d(trim_mat.clone()),
                Transform::from_xyz(0.0, 0.04, -0.145),
            ));
            let pauldron_x = if is_boss { 0.27 } else { 0.24 };
            left_pauldron_entities.push(
                p.spawn((
                    Mesh3d(left_pauldron_mesh),
                    MeshMaterial3d(if is_boss {
                        armor_mat.clone()
                    } else {
                        trim_mat.clone()
                    }),
                    Transform::from_xyz(-pauldron_x, 0.55, 0.0),
                ))
                .id(),
            );
            right_pauldron_entities.push(
                p.spawn((
                    Mesh3d(right_pauldron_mesh),
                    MeshMaterial3d(if is_boss {
                        armor_mat.clone()
                    } else {
                        trim_mat.clone()
                    }),
                    Transform::from_xyz(pauldron_x, 0.55, 0.0),
                ))
                .id(),
            );
            if is_boss {
                // Ominous swept iron shoulder spikes crowning Vaelor's blackened pauldrons
                for &side in &[-1.0_f32, 1.0_f32] {
                    let s1 = p
                        .spawn((
                            Mesh3d(shoulder_spike_mesh.clone()),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(side * 0.34, 0.72, -0.02)
                                .with_rotation(Quat::from_euler(
                                    EulerRot::XYZ,
                                    -0.14,
                                    0.0,
                                    -side * 0.42,
                                ))
                                .with_scale(Vec3::new(0.85, 1.25, 0.85)),
                        ))
                        .id();
                    let s2 = p
                        .spawn((
                            Mesh3d(shoulder_spike_mesh.clone()),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(side * 0.39, 0.63, 0.06)
                                .with_rotation(Quat::from_euler(
                                    EulerRot::XYZ,
                                    0.16,
                                    0.0,
                                    -side * 0.68,
                                ))
                                .with_scale(Vec3::new(0.68, 0.95, 0.68)),
                        ))
                        .id();
                    if side < 0.0 {
                        left_pauldron_entities.push(s1);
                        left_pauldron_entities.push(s2);
                    } else {
                        right_pauldron_entities.push(s1);
                        right_pauldron_entities.push(s2);
                    }
                }
            }
        })
        .add_child(cape)
        .id();

    let helm_mesh = meshes.add(build_knight_helm_mesh(is_boss));
    let crest_mesh = meshes.add(Cuboid::new(0.022, 0.11, 0.24));
    let crown_horn = meshes.add(Cone::new(0.042, 0.28));
    let visor_mesh = meshes.add(Cuboid::new(0.155, 0.024, 0.055));
    let head = commands
        .spawn((
            Name::new("HeadPivot"),
            Transform::from_xyz(0.0, 0.64, 0.0),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(helm_mesh),
                MeshMaterial3d(armor_mat.clone()),
                Transform::IDENTITY,
            ));
            p.spawn((
                Mesh3d(crest_mesh),
                MeshMaterial3d(trim_mat.clone()),
                Transform::from_xyz(0.0, if is_boss { 0.30 } else { 0.26 }, 0.015),
            ));
            if let Some(ref em) = eye_mat {
                p.spawn((
                    Mesh3d(visor_mesh),
                    MeshMaterial3d(em.clone()),
                    Transform::from_xyz(0.0, 0.165, -0.145),
                ));
                // Five-tine swept charred iron crown (ominous Dark Souls dread-lord silhouette)
                for &(x, y, z, rx, rz, scale_y) in &[
                    (0.0_f32, 0.39_f32, -0.075_f32, -0.22_f32, 0.0_f32, 1.42_f32),
                    (-0.09, 0.37, -0.04, -0.14, 0.38, 1.24),
                    (0.09, 0.37, -0.04, -0.14, -0.38, 1.24),
                    (-0.125, 0.33, 0.03, 0.12, 0.62, 1.08),
                    (0.125, 0.33, 0.03, 0.12, -0.62, 1.08),
                ] {
                    p.spawn((
                        Mesh3d(crown_horn.clone()),
                        MeshMaterial3d(trim_mat.clone()),
                        Transform::from_xyz(x, y, z)
                            .with_rotation(Quat::from_euler(EulerRot::XYZ, rx, 0.0, rz))
                            .with_scale(Vec3::new(0.78, scale_y, 0.78)),
                    ));
                }
            } else {
                p.spawn((
                    Mesh3d(visor_mesh),
                    MeshMaterial3d(visor_slit_mat),
                    Transform::from_xyz(0.0, 0.14, -0.128),
                ));
            }
        })
        .id();
    commands.entity(torso).add_child(head);

    let upper_arm_mesh = meshes.add(build_tapered_limb_mesh(0.062, 0.064, 0.052, 0.054, 0.30));
    let forearm_mesh = meshes.add(build_tapered_limb_mesh(0.054, 0.056, 0.044, 0.046, 0.28));
    let elbow_mesh = meshes.add(build_joint_guard_mesh(0.056));
    let gauntlet_mesh = meshes.add(Cuboid::new(0.082, 0.095, 0.092));
    let shield_mesh = meshes.add(build_heater_shield_mesh(0.46, 0.56, 0.045));
    let shield_boss_mesh = meshes.add(build_joint_guard_mesh(0.065));
    let shield_cross_v_mesh = meshes.add(Cuboid::new(0.058, 0.42, 0.024));
    let shield_cross_h_mesh = meshes.add(Cuboid::new(0.28, 0.058, 0.024));

    let left_forearm = commands
        .spawn((
            Name::new("LeftForearmPivot"),
            Transform::from_xyz(0.0, -0.30, 0.0),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(elbow_mesh.clone()),
                MeshMaterial3d(trim_mat.clone()),
                Transform::from_xyz(0.0, 0.0, 0.015),
            ));
            p.spawn((
                Mesh3d(forearm_mesh.clone()),
                MeshMaterial3d(armor_mat.clone()),
                Transform::IDENTITY,
            ));
            p.spawn((
                Mesh3d(gauntlet_mesh.clone()),
                MeshMaterial3d(trim_mat.clone()),
                Transform::from_xyz(0.0, -0.29, 0.0),
            ));
            if let Some(ref sm) = shield_mat {
                p.spawn((
                    Name::new("PaladinHeaterShield"),
                    Mesh3d(shield_mesh),
                    MeshMaterial3d(sm.clone()),
                    Transform::from_xyz(-0.07, -0.18, -0.08).with_rotation(Quat::from_euler(
                        EulerRot::XYZ,
                        0.08,
                        0.42,
                        0.06,
                    )),
                ))
                .with_children(|shield| {
                    shield.spawn((
                        Mesh3d(shield_boss_mesh),
                        MeshMaterial3d(trim_mat.clone()),
                        Transform::from_xyz(0.0, 0.05, -0.056),
                    ));
                    // Raised golden Paladin cross emblem across the bright silver shield face
                    shield.spawn((
                        Mesh3d(shield_cross_v_mesh),
                        MeshMaterial3d(trim_mat.clone()),
                        Transform::from_xyz(0.0, 0.0, -0.042),
                    ));
                    shield.spawn((
                        Mesh3d(shield_cross_h_mesh),
                        MeshMaterial3d(trim_mat.clone()),
                        Transform::from_xyz(0.0, 0.06, -0.042),
                    ));
                });
            }
        })
        .id();

    let left_arm = commands
        .spawn((
            Name::new("LeftArmPivot"),
            Transform::from_xyz(-0.26, 0.54, 0.0),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(upper_arm_mesh.clone()),
                MeshMaterial3d(armor_mat.clone()),
                Transform::IDENTITY,
            ));
        })
        .add_child(left_forearm)
        .id();
    commands.entity(torso).add_child(left_arm);

    let mut weapon_entity = Entity::PLACEHOLDER;
    let right_forearm = commands
        .spawn((
            Name::new("RightForearmPivot"),
            Transform::from_xyz(0.0, -0.30, 0.0),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(elbow_mesh),
                MeshMaterial3d(trim_mat.clone()),
                Transform::from_xyz(0.0, 0.0, 0.015),
            ));
            p.spawn((
                Mesh3d(forearm_mesh),
                MeshMaterial3d(armor_mat.clone()),
                Transform::IDENTITY,
            ));
            p.spawn((
                Mesh3d(gauntlet_mesh),
                MeshMaterial3d(trim_mat.clone()),
                Transform::from_xyz(0.0, -0.29, 0.0),
            ));
            if is_boss {
                // Massive dark-iron greatsword for Vaelor
                let blade_len = 2.46;
                let blade_w = 0.215;
                let blade_thick = 0.052;
                let grip_len = 0.40;
                let guard_span = 0.72;

                let blade_mesh =
                    meshes.add(build_sword_blade_mesh(blade_len, blade_w, blade_thick));
                let guard_mesh = meshes.add(build_sword_crossguard_mesh(guard_span, 0.068, 0.14));
                let grip_mesh = meshes.add(Cylinder::new(0.030, grip_len));
                let pommel_mesh = meshes.add(build_sword_pommel_mesh(0.062));
                let ember_mesh =
                    meshes.add(build_sword_ember_core_mesh(blade_len, blade_w, blade_thick));

                weapon_entity = p
                    .spawn((
                        Name::new("VaelorGreatsword"),
                        Transform::from_xyz(0.0, -0.31, -0.02),
                        Visibility::default(),
                    ))
                    .with_children(|sword| {
                        sword.spawn((
                            Mesh3d(grip_mesh),
                            MeshMaterial3d(leather_mat),
                            Transform::from_xyz(0.0, 0.0, 0.02)
                                .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                        ));
                        sword.spawn((
                            Mesh3d(pommel_mesh),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, 0.02 + grip_len * 0.5 + 0.03),
                        ));
                        sword.spawn((
                            Mesh3d(guard_mesh),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, -grip_len * 0.5),
                        ));
                        sword.spawn((
                            Mesh3d(blade_mesh),
                            MeshMaterial3d(weapon_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, -grip_len * 0.5 - 0.01),
                        ));
                        sword.spawn((
                            Name::new("VaelorFallbackPhase2SwordLight"),
                            BossSwordEmberLight {
                                owner,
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
                            Transform::from_xyz(0.0, 0.0, -grip_len * 0.5 - 1.05)
                                .with_rotation(Quat::from_rotation_x(-FRAC_PI_2)),
                        ));
                        if let Some(em_mat) = ember_core_mat.clone() {
                            sword.spawn((
                                Mesh3d(ember_mesh),
                                MeshMaterial3d(em_mat),
                                Transform::from_xyz(0.0, 0.0, -grip_len * 0.5 - 0.01),
                            ));
                        }
                    })
                    .id();
            } else if is_hollow {
                let (blade_len, grip_len) = (0.92, 0.20);
                let blade_mesh = meshes.add(build_sword_blade_mesh(blade_len, 0.070, 0.020));
                let guard_mesh = meshes.add(build_sword_crossguard_mesh(0.24, 0.030, 0.045));
                let grip_mesh = meshes.add(Cylinder::new(0.017, grip_len));
                let pommel_mesh = meshes.add(build_sword_pommel_mesh(0.030));
                weapon_entity = p
                    .spawn((
                        Name::new("HollowLongsword"),
                        Transform::from_xyz(0.0, -0.31, -0.02),
                        Visibility::default(),
                    ))
                    .with_children(|sword| {
                        sword.spawn((
                            Mesh3d(grip_mesh),
                            MeshMaterial3d(leather_mat),
                            Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                        ));
                        sword.spawn((
                            Mesh3d(pommel_mesh),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, grip_len * 0.5 + 0.02),
                        ));
                        sword.spawn((
                            Mesh3d(guard_mesh),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, -grip_len * 0.5),
                        ));
                        sword.spawn((
                            Mesh3d(blade_mesh),
                            MeshMaterial3d(weapon_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, -grip_len * 0.5 - 0.01),
                        ));
                    })
                    .id();
            } else {
                // Sculpted Paladin Battleaxe: hardwood haft, gold collar/pommel, broad bearded
                // crescent steel blade along -Y, and armor-piercing back-spike along +Y.
                let haft_len = 0.98;
                let haft_mesh = meshes.add(build_axe_haft_mesh(haft_len, 0.020));
                let grip_wrap_mesh = meshes.add(Cylinder::new(0.024, 0.28));
                let pommel_mesh = meshes.add(build_sword_pommel_mesh(0.034));
                let collar_mesh = meshes.add(Cylinder::new(0.031, 0.055));
                let axe_head_mesh = meshes.add(build_axe_head_mesh(0.32, 0.44, 0.046));

                weapon_entity = p
                    .spawn((
                        Name::new("PaladinBattleaxe"),
                        Transform::from_xyz(0.0, -0.31, -0.02),
                        Visibility::default(),
                    ))
                    .with_children(|axe| {
                        axe.spawn((
                            Mesh3d(haft_mesh),
                            MeshMaterial3d(haft_wood_mat),
                            Transform::IDENTITY,
                        ));
                        axe.spawn((
                            Mesh3d(grip_wrap_mesh),
                            MeshMaterial3d(leather_mat),
                            Transform::from_xyz(0.0, 0.0, 0.04)
                                .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                        ));
                        axe.spawn((
                            Mesh3d(pommel_mesh),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, 0.28),
                        ));
                        axe.spawn((
                            Mesh3d(collar_mesh),
                            MeshMaterial3d(trim_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, -0.68)
                                .with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
                        ));
                        axe.spawn((
                            Mesh3d(axe_head_mesh),
                            MeshMaterial3d(weapon_mat.clone()),
                            Transform::from_xyz(0.0, 0.0, -0.84),
                        ));
                    })
                    .id();
            }
        })
        .id();

    let right_arm = commands
        .spawn((
            Name::new("RightArmPivot"),
            Transform::from_xyz(0.26, 0.54, 0.0),
            Visibility::default(),
        ))
        .with_children(|p| {
            p.spawn((
                Mesh3d(upper_arm_mesh),
                MeshMaterial3d(armor_mat.clone()),
                Transform::IDENTITY,
            ));
        })
        .add_child(right_forearm)
        .id();
    commands.entity(torso).add_child(right_arm);

    commands
        .entity(root_visual)
        .add_children(&[left_leg, right_leg, torso]);

    ArticulatedRig {
        root_visual,
        torso,
        head,
        cape,
        right_arm,
        right_forearm,
        weapon: weapon_entity,
        left_arm,
        left_forearm,
        left_leg,
        left_shin,
        right_leg,
        right_shin,
        armor_material: armor_mat,
        weapon_material: weapon_mat,
        ember_core_material: ember_core_mat,
        shield_material: shield_mat,
        eye_material: eye_mat,
        cuirass_entity,
        left_pauldron_entities,
        right_pauldron_entities,
        muscular_torso_entity,
        is_boss,
    }
}

type FallbackRigAnimQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ArticulatedRig,
        Option<&'static mut LocomotionAnimState>,
        &'static ActionState,
        Option<&'static HitReaction>,
        Option<&'static PlayerLocomotion>,
        Option<&'static BossVaelor>,
        Option<&'static EnemyBody>,
    ),
>;

/// Bundled read-only resources for [`animate_articulated_rigs`].
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct FallbackRigAnimCtx<'w> {
    time: Res<'w, Time>,
    cfg: Res<'w, CombatConfig>,
    moves: Res<'w, MoveTable>,
    cutscene: Option<Res<'w, BossCutsceneState>>,
}

/// Procedurally poses fallback articulated knight rigs when external `.glb` models are absent.
pub(crate) fn animate_articulated_rigs(
    ctx: FallbackRigAnimCtx,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut rigs_q: FallbackRigAnimQuery,
    mut transforms: Query<&mut Transform>,
    mut visibilities: Query<&mut Visibility>,
) {
    let t = ctx.time.elapsed_secs();
    let cfg = &ctx.cfg;
    let moves = &ctx.moves;
    let cs = ctx.cutscene.as_deref();

    for (rig, mut loco_opt, state, hit_react_opt, p_loco, b_loco, body) in &mut rigs_q {
        let speed = p_loco
            .map(|l| l.velocity.length())
            .or_else(|| body.map(|b| b.velocity.length()))
            .unwrap_or(0.0);
        let boss_phase = b_loco.map(|b| b.phase).unwrap_or(1);
        let attack_strafe = b_loco.map(|b| b.attack_strafe_dir).unwrap_or(1.0);
        let base_foot_y = if rig.is_boss { -1.38 } else { -0.94 };
        let phase3_scale_mult = if rig.is_boss && boss_phase >= 3 {
            cs.map(|c| c.boss_scale_factor).unwrap_or(1.16)
        } else {
            1.0
        };
        let scale = if rig.is_boss {
            BOSS_RIG_SCALE * phase3_scale_mult
        } else {
            1.0
        };
        let in_locomotion = matches!(state, ActionState::Locomotion);

        let raw_eval = if let Some(ref loco) = loco_opt {
            evaluate_combatant_pose_with_locomotion(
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
            evaluate_combatant_pose(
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

        if let Ok(mut tf) = transforms.get_mut(rig.root_visual) {
            tf.translation = Vec3::new(
                eval.root_offset.x * scale,
                base_foot_y + eval.root_offset.y * scale,
                eval.root_offset.z * scale,
            );
            tf.rotation = eval.root_rot;
            tf.scale = Vec3::splat(scale);
        }

        let phase3_bare =
            rig.is_boss && boss_phase >= 3 && cs.is_none_or(|c| c.phase3_form_active || !c.active);
        if rig.is_boss {
            let hand_vis = if crate::animation::planted_sword::sword_in_hand(cs) {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            };
            if let Ok(mut vis) = visibilities.get_mut(rig.weapon)
                && *vis != hand_vis
            {
                *vis = hand_vis;
            }
            let hide_left = cs.is_some_and(|c| c.left_pauldron_ripped) || phase3_bare;
            let hide_right = cs.is_some_and(|c| c.right_pauldron_ripped) || phase3_bare;
            let hide_cuirass = cs.is_some_and(|c| c.cuirass_ripped) || phase3_bare;

            for &e in &rig.left_pauldron_entities {
                if let Ok(mut vis) = visibilities.get_mut(e) {
                    *vis = if hide_left {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                }
            }
            for &e in &rig.right_pauldron_entities {
                if let Ok(mut vis) = visibilities.get_mut(e) {
                    *vis = if hide_right {
                        Visibility::Hidden
                    } else {
                        Visibility::Inherited
                    };
                }
            }
            if let Some(ce) = rig.cuirass_entity
                && let Ok(mut vis) = visibilities.get_mut(ce)
            {
                *vis = if hide_cuirass {
                    Visibility::Hidden
                } else {
                    Visibility::Inherited
                };
            }
            if let Some(me) = rig.muscular_torso_entity
                && let Ok(mut vis) = visibilities.get_mut(me)
            {
                *vis = if hide_cuirass {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                };
            }
            if let Ok(mut vis) = visibilities.get_mut(rig.cape) {
                *vis = if phase3_bare {
                    Visibility::Hidden
                } else {
                    Visibility::Inherited
                };
            }
        }
        if let Ok(mut tf) = transforms.get_mut(rig.torso) {
            tf.rotation = (eval.pelvis_rot * eval.torso_rot).normalize();
        }
        if let Ok(mut tf) = transforms.get_mut(rig.head) {
            tf.rotation = eval.head_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.cape) {
            tf.rotation = eval.cape_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.right_arm) {
            tf.rotation = eval.right_arm_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.right_forearm) {
            tf.rotation = eval.right_forearm_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.weapon) {
            if phase3_bare {
                // Reverse (icepick / backhand) grip on procedural fallback rig (`AGENTS.md` §1.3)
                tf.translation = Vec3::new(0.024, -0.31, 0.02);
                tf.rotation = eval.weapon_rot * Quat::from_euler(EulerRot::YXZ, 0.22, PI, -0.18);
            } else {
                tf.translation = Vec3::new(0.0, -0.31, -0.02);
                tf.rotation = eval.weapon_rot;
            }
        }
        if let Ok(mut tf) = transforms.get_mut(rig.left_arm) {
            tf.rotation = eval.left_arm_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.left_forearm) {
            tf.rotation = eval.left_forearm_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.left_leg) {
            tf.rotation = eval.left_leg_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.left_shin) {
            tf.rotation = eval.left_shin_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.right_leg) {
            tf.rotation = eval.right_leg_rot;
        }
        if let Ok(mut tf) = transforms.get_mut(rig.right_shin) {
            tf.rotation = eval.right_shin_rot;
        }
        set_material_emissive_if_changed(&mut materials, &rig.armor_material, eval.armor_emissive);
        set_material_emissive_if_changed(
            &mut materials,
            &rig.weapon_material,
            eval.weapon_emissive,
        );
        if let Some(ref em_handle) = rig.ember_core_material {
            set_material_emissive_if_changed(&mut materials, em_handle, eval.ember_core_emissive);
        }
        if let Some(ref sh_handle) = rig.shield_material {
            set_material_emissive_if_changed(&mut materials, sh_handle, eval.shield_emissive);
        }
        if let Some(ref eye_handle) = rig.eye_material {
            let target_eye = if state.is_dead() {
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
            set_material_emissive_if_changed(&mut materials, eye_handle, target_eye);
        }
    }
}
