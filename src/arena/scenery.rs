//! Places the modeled masonry, rubble, and distant scenery from `assets/models/environment/`.
//!
//! The kit is used only when every file is present; otherwise the arena keeps its procedural
//! geometry. Pieces are sized to the colliders spawned in [`crate::arena`] and positioned from the
//! same constants. `scripts/build_environment_models.py` builds the files.

use std::f32::consts::{PI, TAU};
use std::path::Path;

use bevy::light::NotShadowCaster;
use bevy::prelude::*;
use tracing::warn;

use crate::arena::foliage::SanctuaryFoliageBatch;
use crate::arena::{
    ARENA_RADIUS, NORTH_GATE_SEGMENT, PARAPET_SEGMENTS, PILLAR_RADIUS, SOUTH_GATE_SEGMENT,
    SanctuaryStoneMaterial, pillar_positions,
};

/// Every file of the kit, without the `.glb` extension.
pub const SCENERY_MODELS: [&str; 22] = [
    "pillar_a",
    "pillar_b",
    "pillar_c",
    "apse_pier",
    "portal_pier",
    "arch_center",
    "arch_side",
    "arch_portal",
    "rose_tracery",
    "fallen_drum",
    "wall_crenel",
    "wall_flat",
    "wall_ruined_a",
    "wall_ruined_b",
    "rock_1",
    "rock_2",
    "rock_3",
    "rock_4",
    "rock_5",
    "rock_6",
    "statue",
    "vista",
];

/// Radius of the inner face of the perimeter colliders, where the walls meet the floor.
pub const WALL_FACE_RADIUS: f32 = ARENA_RADIUS - 0.05;

/// Tallest loose rubble in reach of the player. It has no collider, so it stays below the knee.
pub const MAX_LOOSE_RUBBLE_HEIGHT: f32 = 0.42;

/// Materials of the kit, one per scanned surface.
#[derive(Clone, Debug)]
pub struct SceneryMaterials {
    pub fort_wall: Handle<SanctuaryStoneMaterial>,
    pub fort_trim: Handle<SanctuaryStoneMaterial>,
    pub rock: Handle<SanctuaryStoneMaterial>,
    pub statue: Handle<StandardMaterial>,
    /// Slots of `vista.glb`: terrain, fort wall, fort trim, cliff, and bark.
    pub vista: [Handle<StandardMaterial>; 5],
    /// Masonry and paving of the walkways outside the arena. Their UVs repeat every
    /// [`LEVEL_TILE_M`] meters.
    pub level_wall: Handle<StandardMaterial>,
    pub level_floor: Handle<StandardMaterial>,
}

/// Meters of stone per UV unit on level blocks, matching the sanctuary masonry.
pub const LEVEL_TILE_M: f32 = 2.4;
/// Meters the fort wall scan covers.
const FORT_TILE_M: f32 = 9.0;
/// UV scale that keeps fort masonry at its real size on level blocks.
pub(crate) const LEVEL_WALL_TILES: f32 = LEVEL_TILE_M / FORT_TILE_M;

/// Whether every model of the kit is on disk.
pub(crate) fn scenery_models_present() -> bool {
    let missing: Vec<_> = SCENERY_MODELS
        .iter()
        .filter(|name| !Path::new("assets").join(model_path(name)).exists())
        .collect();
    if !missing.is_empty() {
        warn!(target: "ashbound::assets", ?missing, "Environment models missing; using procedural masonry");
    }
    missing.is_empty()
}

fn model_path(name: &str) -> String {
    format!("models/environment/{name}.glb")
}

/// One placed model. Loose pieces are optional detail that low quality tiers hide.
#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub model: &'static str,
    pub transform: Transform,
    pub loose: bool,
}

impl Placement {
    fn fixed(model: &'static str, transform: Transform) -> Self {
        Self {
            model,
            transform,
            loose: false,
        }
    }
}

/// Repeatable pseudo-random value in `0..1`.
fn scatter(seed: usize, channel: usize) -> f32 {
    let x = (seed as f32 * 12.9898 + channel as f32 * 78.233).sin() * 43_758.547;
    x - x.floor()
}

/// The perimeter walls, standing on the inner faces of their colliders.
pub fn wall_placements() -> Vec<Placement> {
    let segment_angle = TAU / PARAPET_SEGMENTS as f32;
    (0..PARAPET_SEGMENTS)
        .filter(|&i| i != SOUTH_GATE_SEGMENT && i != NORTH_GATE_SEGMENT)
        .map(|i| {
            let theta = i as f32 * segment_angle;
            // The walls beside the apse stay low, so the light and the statues behind them show.
            let beside_apse = i.abs_diff(NORTH_GATE_SEGMENT) <= 2;
            let model = match i % 6 {
                _ if beside_apse => "wall_ruined_b",
                1 | 4 => "wall_crenel",
                2 => "wall_ruined_a",
                5 => "wall_ruined_b",
                _ => "wall_flat",
            };
            let outward = Vec3::new(theta.sin(), 0.0, theta.cos());
            Placement::fixed(
                model,
                Transform::from_translation(outward * WALL_FACE_RADIUS)
                    .with_rotation(Quat::from_rotation_y(theta))
                    .with_scale(Vec3::new(1.0, 0.94 + scatter(i, 0) * 0.14, 1.0)),
            )
        })
        .collect()
}

/// Anchors of the vines hanging from the coping of the intact walls.
pub fn wall_ivy_anchors() -> Vec<Transform> {
    const COPING_HEIGHT: f32 = 3.45;
    wall_placements()
        .into_iter()
        .filter(|wall| matches!(wall.model, "wall_crenel" | "wall_flat"))
        .enumerate()
        .flat_map(|(i, wall)| {
            let vines = 1 + i % 2;
            (0..vines).map(move |k| {
                let seed = 300 + i * 3 + k;
                let along = (scatter(seed, 9) - 0.5) * 4.4;
                let height = COPING_HEIGHT * (0.94 + scatter(seed, 10) * 0.06);
                wall.transform
                    * Transform::from_xyz(along, height, -0.04)
                        .with_rotation(Quat::from_rotation_y(PI))
                        .with_scale(Vec3::new(1.3, 0.75 + scatter(seed, 11) * 0.7, 1.0))
            })
        })
        .collect()
}

/// The eight pillars. Variants, turns, and heights differ so no two neighbors match.
pub fn pillar_placements() -> Vec<Placement> {
    const VARIANTS: [&str; 8] = [
        "pillar_b", "pillar_a", "pillar_c", "pillar_a", "pillar_b", "pillar_c", "pillar_a",
        "pillar_c",
    ];
    pillar_positions()
        .into_iter()
        .zip(VARIANTS)
        .enumerate()
        .map(|(i, (at, model))| {
            Placement::fixed(
                model,
                Transform::from_translation(at)
                    .with_rotation(Quat::from_rotation_y(i as f32 * 1.9))
                    .with_scale(Vec3::new(1.0, 0.97 + scatter(i, 1) * 0.10, 1.0)),
            )
        })
        .collect()
}

/// The apse on the north side, the south portal, and the statues behind the apse.
fn gate_placements() -> Vec<Placement> {
    let apse_z = -(ARENA_RADIUS + 0.65);
    let portal_z = ARENA_RADIUS + 0.1;
    let mut placed = Vec::new();
    for (i, x) in [-7.6_f32, -3.2, 3.2, 7.6].into_iter().enumerate() {
        placed.push(Placement::fixed(
            "apse_pier",
            Transform::from_xyz(x, 0.0, apse_z)
                .with_rotation(Quat::from_rotation_y(i as f32 * 1.57)),
        ));
    }
    placed.push(Placement::fixed(
        "arch_center",
        Transform::from_xyz(0.0, 9.5, apse_z),
    ));
    placed.push(Placement::fixed(
        "rose_tracery",
        Transform::from_xyz(0.0, 11.25, apse_z),
    ));
    for side in [-1.0_f32, 1.0] {
        placed.push(Placement::fixed(
            "arch_side",
            Transform::from_xyz(side * 5.4, 9.5, apse_z)
                .with_rotation(Quat::from_rotation_y(if side > 0.0 { PI } else { 0.0 })),
        ));
        placed.push(Placement::fixed(
            "statue",
            Transform::from_xyz(side * 6.0, 2.35, apse_z - 1.75)
                .with_rotation(Quat::from_rotation_y(-side * 0.22)),
        ));
        placed.push(Placement::fixed(
            "portal_pier",
            Transform::from_xyz(side * 2.55, 0.0, portal_z)
                .with_rotation(Quat::from_rotation_y(side)),
        ));
    }
    placed.push(Placement::fixed(
        "arch_portal",
        Transform::from_xyz(0.0, 5.4, portal_z),
    ));
    placed
}

/// Rubble at the feet of the walls and pillars. Rocks larger than
/// [`MAX_LOOSE_RUBBLE_HEIGHT`] sit inside the wall colliders with only their faces showing.
pub fn rubble_placements() -> Vec<Placement> {
    const ROCKS: [(&str, f32); 6] = [
        ("rock_1", 0.44),
        ("rock_2", 0.38),
        ("rock_3", 0.52),
        ("rock_4", 0.82),
        ("rock_5", 0.41),
        ("rock_6", 0.45),
    ];
    let mut placed = Vec::new();
    let mut put = |seed: usize, at: Vec3, size: f32, loose: bool| {
        let (model, height) = ROCKS[seed * 5 % ROCKS.len()];
        let sink = height * size * 0.22;
        // Flatten rocks that would otherwise stand above the knee.
        let flatten = if loose {
            (MAX_LOOSE_RUBBLE_HEIGHT / (height * size - sink)).min(1.0)
        } else {
            1.0
        };
        placed.push(Placement {
            model,
            transform: Transform::from_translation(at - Vec3::Y * sink * flatten)
                .with_rotation(Quat::from_rotation_y(scatter(seed, 2) * TAU))
                .with_scale(Vec3::new(size, size * flatten, size)),
            loose,
        });
    };

    // Collapsed stone banked against the walls, thicker below the broken segments.
    for i in 0..64 {
        let theta = (i as f32 + scatter(i, 3) * 0.8) / 64.0 * TAU;
        // Both gateways stay clear.
        if theta.cos().abs() > 0.972 {
            continue;
        }
        let bank = i % 4 == 0;
        let (radius, size) = if bank {
            (
                WALL_FACE_RADIUS + 0.35 + scatter(i, 4) * 0.2,
                1.3 + scatter(i, 5) * 0.7,
            )
        } else {
            (
                WALL_FACE_RADIUS - 0.15 - scatter(i, 4) * 0.75,
                0.22 + scatter(i, 5).powi(2) * 0.55,
            )
        };
        let at = Vec3::new(theta.sin(), 0.0, theta.cos()) * radius;
        put(i, at, size, !bank);
    }
    // Chips around the pillar plinths, on the side away from the fight.
    for (p, center) in pillar_positions().into_iter().enumerate() {
        let outward = center.x.atan2(center.z);
        for k in 0..5 {
            let seed = 100 + p * 7 + k;
            let theta = outward + (scatter(seed, 6) - 0.5) * 3.4;
            let radius = PILLAR_RADIUS + 0.42 + scatter(seed, 7) * 0.7;
            let at = center + Vec3::new(theta.sin(), 0.0, theta.cos()) * radius;
            put(seed, at, 0.16 + scatter(seed, 8).powi(2) * 0.42, true);
        }
    }
    placed
}

/// Fallen column pieces, half buried where the wall colliders already stop the player.
fn drum_placements() -> Vec<Placement> {
    [0.92_f32, 2.35, 4.05, 5.25]
        .into_iter()
        .enumerate()
        .map(|(i, theta)| {
            let at = Vec3::new(theta.sin(), 0.0, theta.cos()) * (WALL_FACE_RADIUS + 0.25);
            Placement::fixed(
                "fallen_drum",
                Transform::from_translation(at - Vec3::Y * 0.42).with_rotation(
                    Quat::from_rotation_y(theta + 0.18 * (i as f32 - 1.5))
                        * Quat::from_rotation_z(0.10 - i as f32 * 0.07),
                ),
            )
        })
        .collect()
}

/// Everything the kit adds to the arena itself.
pub fn arena_placements() -> Vec<Placement> {
    let mut placed = wall_placements();
    placed.extend(pillar_placements());
    placed.extend(gate_placements());
    placed.extend(drum_placements());
    placed.extend(rubble_placements());
    placed
}

/// Spawns the arena kit and the distant vista. Meshes load in the background and repeated models
/// share them, so the renderer draws the copies as instances.
pub(crate) fn spawn_scenery(
    commands: &mut Commands,
    asset_server: &AssetServer,
    mats: &SceneryMaterials,
    stone: &Handle<SanctuaryStoneMaterial>,
) -> usize {
    let mesh = |model: &str, primitive: usize| -> Handle<Mesh> {
        asset_server
            .load(GltfAssetLabel::Primitive { mesh: 0, primitive }.from_asset(model_path(model)))
    };
    let placed = arena_placements();
    for (i, piece) in placed.iter().enumerate() {
        let name = Name::new(format!("Scenery_{}_{i}", piece.model));
        let body = (name, piece.transform, Mesh3d(mesh(piece.model, 0)));
        let mut entity = match piece.model {
            "statue" => commands.spawn((body, MeshMaterial3d(mats.statue.clone()))),
            model => {
                let material = match model {
                    m if m.starts_with("wall") => &mats.fort_wall,
                    m if m.starts_with("rock") => &mats.rock,
                    _ => stone,
                };
                commands.spawn((body, MeshMaterial3d(material.clone())))
            }
        };
        // Six braziers render shadow cubes every frame, so only large pieces cast.
        if piece.model.starts_with("rock") {
            entity.insert(NotShadowCaster);
        }
        if piece.loose {
            entity.insert(SanctuaryFoliageBatch { detail_tier: 1 });
        }
        // Intact walls carry a second primitive for their dressed coping.
        if matches!(piece.model, "wall_crenel" | "wall_flat") {
            commands.spawn((
                Name::new(format!("Scenery_{}_trim_{i}", piece.model)),
                NotShadowCaster,
                piece.transform,
                Mesh3d(mesh(piece.model, 1)),
                MeshMaterial3d(mats.fort_trim.clone()),
            ));
        }
    }
    for (primitive, material) in mats.vista.iter().enumerate() {
        commands.spawn((
            Name::new(format!("Vista_{primitive}")),
            NotShadowCaster,
            Mesh3d(mesh("vista", primitive)),
            MeshMaterial3d(material.clone()),
            Transform::IDENTITY,
        ));
    }
    placed.len() + mats.vista.len()
}
