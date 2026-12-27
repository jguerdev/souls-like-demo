//! World-anchored planted greatsword prop used by Vaelor's Phase 3 transformation cutscene.
//!
//! The blade is driven point-down into the flagstones at the `SwordPlant` impact frame and stays
//! buried (both of Vaelor's hands empty) until the `SwordPullAndIgnite` extraction frame. Visibility
//! is derived purely from the deterministic [`BossCutsceneState`] flags, so an instant rematch
//! (`BossCutsceneState::reset`) automatically hides the prop and restores the hand socket.

use bevy::asset::LoadState;
use bevy::gltf::Gltf;
use bevy::prelude::*;
use bevy::world_serialization::WorldAssetRoot;
use tracing::info;

use crate::animation::gltf_rig::OptionalGltfModels;
use crate::boss::{BOSS_SPAWN_POS, BOSS_SPAWN_YAW, BossVaelor};
use crate::combat::state::{
    BossCutsceneState, PHASE3_CUTSCENE_SWORD_PULL_S, PHASE3_SWORD_EXTRACT_S,
    PHASE3_SWORD_PLANT_IMPACT_S,
};

/// Marker for the world-anchored buried greatsword shown between plant impact and extraction.
#[derive(Component, Debug, Clone, Copy)]
pub struct PlantedCutsceneGreatsword;

/// Distance in front of Vaelor (along his forward axis) where the blade enters the stone.
pub const PLANTED_SWORD_FORWARD_M: f32 = 0.95;
/// Depth the blade tip is embedded below the flagstone surface.
pub const PLANTED_SWORD_EMBED_M: f32 = 0.45;
/// Model-space distance from the greatsword origin to its tip (`vaelor_greatsword.glb`).
pub const GREATSWORD_TIP_LEN_M: f32 = 1.94;
/// Subtle dramatic forward lean (radians, hilt toward Vaelor).
const PLANTED_LEAN_FWD: f32 = 0.10;
/// Subtle dramatic sideways lean (radians).
const PLANTED_LEAN_SIDE: f32 = 0.07;

/// Whether the greatsword should currently be visible in Vaelor's hand sockets.
///
/// `false` only while the blade is buried in the floor during the cutscene.
pub fn sword_in_hand(cs: Option<&BossCutsceneState>) -> bool {
    !cs.is_some_and(|c| c.active && c.sword_planted)
}

/// Forward direction (XZ) of Vaelor at his spawn pose.
pub fn boss_spawn_forward() -> Vec3 {
    Vec3::new(-BOSS_SPAWN_YAW.sin(), 0.0, -BOSS_SPAWN_YAW.cos()).normalize_or_zero()
}

/// World position of the blade tip embedded in the flagstones.
pub fn planted_sword_tip_pos() -> Vec3 {
    let fwd = boss_spawn_forward();
    let floor_y = BOSS_SPAWN_POS.y - 1.38;
    Vec3::new(
        BOSS_SPAWN_POS.x + fwd.x * PLANTED_SWORD_FORWARD_M,
        floor_y - PLANTED_SWORD_EMBED_M,
        BOSS_SPAWN_POS.z + fwd.z * PLANTED_SWORD_FORWARD_M,
    )
}

/// Resting (un-shaken) orientation of the planted sword root (pivot at the blade tip).
pub fn planted_sword_rest_rotation() -> Quat {
    Quat::from_rotation_y(BOSS_SPAWN_YAW)
        * Quat::from_rotation_x(PLANTED_LEAN_FWD)
        * Quat::from_rotation_z(PLANTED_LEAN_SIDE)
}

/// Spawns the (initially hidden) planted greatsword prop once Vaelor exists. Uses
/// `vaelor_greatsword.glb` when it loaded, otherwise a procedural mesh fallback (`AGENTS.md` §1.3).
#[allow(clippy::too_many_arguments)]
pub fn spawn_planted_cutscene_greatsword(
    mut commands: Commands,
    mut done: Local<bool>,
    models: Res<OptionalGltfModels>,
    gltfs: Res<Assets<Gltf>>,
    asset_server: Res<AssetServer>,
    boss_q: Query<(), With<BossVaelor>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    if *done || boss_q.is_empty() {
        return;
    }

    let mut scene = None;
    if let Some(ref h) = models.vaelor_greatsword_gltf {
        if let Some(g) = gltfs.get(h) {
            scene = g
                .default_scene
                .clone()
                .or_else(|| g.scenes.first().cloned());
        } else if !matches!(asset_server.get_load_state(h), Some(LoadState::Failed(_))) {
            // Still loading: wait.
            return;
        }
    }

    let root = commands
        .spawn((
            Name::new("PlantedCutsceneGreatsword"),
            PlantedCutsceneGreatsword,
            Transform::from_translation(planted_sword_tip_pos())
                .with_rotation(planted_sword_rest_rotation()),
            Visibility::Hidden,
        ))
        .id();

    // Model-space +Y is the blade and ±Z is the crossguard/blade width; flip point-down and
    // rotate 90° around Y so the broad blade & crossguard silhouette face the camera.
    let model_tf = Transform::from_xyz(0.0, GREATSWORD_TIP_LEN_M, 0.0).with_rotation(
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2)
            * Quat::from_rotation_z(std::f32::consts::PI),
    );

    if let Some(scene) = scene {
        commands.entity(root).with_children(|p| {
            p.spawn((
                Name::new("PlantedGreatswordModel"),
                WorldAssetRoot(scene),
                model_tf,
                Visibility::default(),
            ));
        });
        info!(target: "ashbound::assets", "Planted cutscene greatsword using vaelor_greatsword.glb");
    } else {
        let iron = materials.add(StandardMaterial {
            base_color: Color::srgb(0.07, 0.07, 0.085),
            metallic: 0.92,
            perceptual_roughness: 0.42,
            emissive: LinearRgba::new(0.30, 0.09, 0.02, 1.0),
            ..default()
        });
        let leather = materials.add(StandardMaterial {
            base_color: Color::srgb(0.10, 0.06, 0.04),
            perceptual_roughness: 0.9,
            ..default()
        });
        let blade = meshes.add(Cuboid::new(0.06, 1.75, 0.24));
        let guard = meshes.add(Cuboid::new(0.07, 0.10, 0.70));
        let grip = meshes.add(Cylinder::new(0.03, 0.40));
        let pommel = meshes.add(Sphere::new(0.06));
        commands.entity(root).with_children(|p| {
            p.spawn((
                Name::new("PlantedGreatswordProcedural"),
                model_tf,
                Visibility::default(),
            ))
            .with_children(|m| {
                m.spawn((
                    Mesh3d(blade),
                    MeshMaterial3d(iron.clone()),
                    Transform::from_xyz(0.0, 1.065, 0.0),
                ));
                m.spawn((
                    Mesh3d(guard),
                    MeshMaterial3d(iron.clone()),
                    Transform::from_xyz(0.0, 0.14, 0.0),
                ));
                m.spawn((
                    Mesh3d(grip),
                    MeshMaterial3d(leather),
                    Transform::from_xyz(0.0, -0.25, 0.0),
                ));
                m.spawn((
                    Mesh3d(pommel),
                    MeshMaterial3d(iron),
                    Transform::from_xyz(0.0, -0.50, 0.0),
                ));
            });
        });
        info!(target: "ashbound::assets", "Planted cutscene greatsword using procedural fallback mesh");
    }
    *done = true;
}

/// Shows / hides the planted greatsword from [`BossCutsceneState::sword_planted`] and applies the
/// impact settling vibration and pre-extraction strain tremor.
pub fn sync_planted_cutscene_greatsword(
    cutscene: Option<Res<BossCutsceneState>>,
    mut sword_q: Query<(&mut Visibility, &mut Transform), With<PlantedCutsceneGreatsword>>,
) {
    let cs = cutscene.as_deref();
    let planted = cs.is_some_and(|c| c.active && c.sword_planted);
    for (mut vis, mut tf) in &mut sword_q {
        let want = if planted {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        if *vis != want {
            *vis = want;
        }
        let rest_pos = planted_sword_tip_pos();
        let rest_rot = planted_sword_rest_rotation();
        let Some(c) = cs.filter(|_| planted) else {
            tf.translation = rest_pos;
            tf.rotation = rest_rot;
            continue;
        };
        let since = (c.elapsed - PHASE3_SWORD_PLANT_IMPACT_S).max(0.0);
        let settle = (-since * 5.0).exp();
        let mut wobble = (since * 58.0).sin() * 0.05 * settle;
        // Strain tremor as Vaelor grips and wrenches the hilt before extraction.
        let strain_start = PHASE3_CUTSCENE_SWORD_PULL_S + 0.35;
        let mut lift = 0.12 * (-since * 14.0).exp();
        if c.elapsed > strain_start && c.elapsed < PHASE3_SWORD_EXTRACT_S {
            let k = ((c.elapsed - strain_start) / (PHASE3_SWORD_EXTRACT_S - strain_start))
                .clamp(0.0, 1.0);
            wobble += (c.elapsed * 63.0).sin() * 0.035 * k;
            lift += 0.10 * k * k;
        }
        tf.translation = rest_pos + Vec3::Y * lift;
        tf.rotation =
            rest_rot * Quat::from_rotation_z(wobble) * Quat::from_rotation_x(wobble * 0.6);
    }
}
