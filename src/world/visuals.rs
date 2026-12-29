//! Graybox visuals for the level: stone blocks, gate fog, and checkpoint swords.

use std::collections::HashMap;
use std::path::Path;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use tracing::warn;

use crate::arena::scenery::LEVEL_TILE_M;
use crate::arena::{
    ArenaMaterials, FogGateMesh, StaticMeshBatcher, build_beveled_stone_block_mesh,
    build_soft_card_mesh,
};
use crate::world::encounter::BossEncounter;
use crate::world::level::{LevelDef, StoneKind};
use crate::world::respawn::RespawnPoint;

/// Ember light of the checkpoint with this id; lit while it is the respawn point.
#[derive(Component)]
pub(super) struct CheckpointEmber(String);

/// Renders level boxes, gate veils, and checkpoints.
pub struct WorldVisualPlugin;

impl Plugin for WorldVisualPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostStartup, spawn_level_visuals)
            .add_systems(Update, (sync_gate_fog, sync_checkpoint_embers));
    }
}

/// Merges level boxes into one mesh per stone kind, and spawns gate fog and checkpoints.
fn spawn_level_visuals(
    mut commands: Commands,
    level: Res<LevelDef>,
    asset_server: Res<AssetServer>,
    arena_mats: Res<ArenaMaterials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut standard_mats: ResMut<Assets<StandardMaterial>>,
) {
    let scene = level.scene.as_deref().filter(|path| {
        let found = Path::new("assets").join(path).exists();
        if !found {
            warn!(target: "ashbound::assets", path, "Level scene not found; drawing the graybox");
        }
        found
    });
    if let Some(path) = scene {
        commands.spawn((
            Name::new("LevelScene"),
            WorldAssetRoot(
                asset_server.load(GltfAssetLabel::Scene(0).from_asset(path.to_string())),
            ),
        ));
    }

    let mut batches: HashMap<StoneKind, StaticMeshBatcher> = HashMap::new();
    for solid in level.solids() {
        if scene.is_none() && solid.stone != StoneKind::Hidden {
            batches.entry(solid.stone).or_default().push_mesh(
                &build_beveled_stone_block_mesh(solid.size, 0.04, LEVEL_TILE_M),
                solid.transform,
            );
        }
    }
    for (stone, batch) in batches {
        let mut entity = commands.spawn((
            Name::new(format!("Level{stone:?}Batch")),
            Mesh3d(meshes.add(batch.build())),
            Transform::IDENTITY,
        ));
        match (&arena_mats.scenery, stone) {
            (Some(mats), StoneKind::Wall) => {
                entity.insert(MeshMaterial3d(mats.level_wall.clone()));
            }
            (Some(mats), _) => {
                entity.insert(MeshMaterial3d(mats.level_floor.clone()));
            }
            (None, StoneKind::Wall) => {
                entity.insert(MeshMaterial3d(arena_mats.pillar.clone()));
            }
            (None, _) => {
                entity.insert(MeshMaterial3d(arena_mats.dark_stone.clone()));
            }
        }
    }

    for gate in &level.gates {
        let [width, height] = gate.fog;
        commands.spawn((
            Name::new(format!("GateFog_{}", gate.id)),
            FogGateMesh,
            NotShadowCaster,
            Mesh3d(meshes.add(build_soft_card_mesh(width * 0.5, height * 0.5))),
            MeshMaterial3d(arena_mats.fog_gate.clone()),
            Transform::from_xyz(gate.at[0], height * 0.5, gate.at[2]),
        ));
    }

    let mound = meshes.add(Cone::new(0.55, 0.28));
    let blade = meshes.add(Cuboid::new(0.07, 1.15, 0.022));
    let guard = meshes.add(Cuboid::new(0.36, 0.05, 0.05));
    let ember_mat = standard_mats.add(StandardMaterial {
        base_color: Color::srgb(0.12, 0.07, 0.05),
        emissive: LinearRgba::new(0.05, 0.011, 0.002, 1.0),
        perceptual_roughness: 0.95,
        ..default()
    });
    for checkpoint in &level.checkpoints {
        commands
            .spawn((
                Name::new(format!("Checkpoint_{}", checkpoint.id)),
                Transform::from_translation(Vec3::from(checkpoint.at)),
                Visibility::default(),
            ))
            .with_children(|parent| {
                parent.spawn((
                    Mesh3d(mound.clone()),
                    MeshMaterial3d(ember_mat.clone()),
                    Transform::from_xyz(0.0, 0.14, 0.0),
                ));
                parent.spawn((
                    Mesh3d(blade.clone()),
                    MeshMaterial3d(arena_mats.metal.clone()),
                    Transform::from_xyz(0.0, 0.75, 0.0),
                ));
                parent.spawn((
                    Mesh3d(guard.clone()),
                    MeshMaterial3d(arena_mats.metal.clone()),
                    Transform::from_xyz(0.0, 1.08, 0.0),
                ));
                parent.spawn((
                    CheckpointEmber(checkpoint.id.clone()),
                    PointLight {
                        color: Color::srgb(1.0, 0.55, 0.22),
                        intensity: 14_000.0,
                        range: 9.0,
                        shadow_maps_enabled: false,
                        ..default()
                    },
                    Transform::from_xyz(0.0, 0.9, 0.0),
                    Visibility::Hidden,
                ));
            });
    }
}

/// Clears the fog from every gate once Vaelor is defeated.
fn sync_gate_fog(
    encounter: Res<BossEncounter>,
    mut veils: Query<&mut Visibility, With<FogGateMesh>>,
) {
    if !encounter.is_changed() {
        return;
    }
    let target = if *encounter == BossEncounter::Defeated {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for mut visibility in &mut veils {
        *visibility = target;
    }
}

/// Lights the ember of the current checkpoint only.
fn sync_checkpoint_embers(
    respawn: Res<RespawnPoint>,
    mut embers: Query<(&CheckpointEmber, &mut Visibility)>,
) {
    if !respawn.is_changed() {
        return;
    }
    for (ember, mut visibility) in &mut embers {
        *visibility = if respawn.checkpoint.as_ref() == Some(&ember.0) {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
}
