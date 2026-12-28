//! Data-driven layout of the areas around the sanctuary (`assets/levels/ashbound.ron`).

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use avian3d::prelude::*;
use bevy::prelude::*;
use serde::Deserialize;
use tracing::{info, warn};

use crate::combat::GameLayer;

/// Runtime path of the level file, relative to the working directory.
pub const LEVEL_PATH: &str = "assets/levels/ashbound.ron";

/// Copy compiled into the binary, so the game and tests never depend on the filesystem.
const EMBEDDED_LEVEL: &str = include_str!("../../assets/levels/ashbound.ron");

/// Thickness (meters) of ramp slabs, measured below the walkable surface.
const RAMP_THICKNESS: f32 = 0.8;

/// Everything that makes up the world outside the hand-built sanctuary.
#[derive(Resource, Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct LevelDef {
    /// Checkpoint id where a new session begins.
    pub start: String,
    /// Optional `.glb` under `assets/` drawn instead of the graybox. Collision still comes from
    /// `blocks` and `ramps`.
    pub scene: Option<String>,
    pub blocks: Vec<BlockDef>,
    pub ramps: Vec<RampDef>,
    pub gates: Vec<GateDef>,
    pub checkpoints: Vec<CheckpointDef>,
    pub enemies: Vec<EnemySpawnDef>,
}

/// Look of a block. `Hidden` blocks only collide, because other art already covers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
pub enum StoneKind {
    #[default]
    Floor,
    Wall,
    Hidden,
}

/// Axis-aligned (optionally yawed) box positioned by the center of its top face.
#[derive(Debug, Clone, Deserialize)]
pub struct BlockDef {
    pub top: [f32; 3],
    pub size: [f32; 3],
    #[serde(default)]
    pub yaw_deg: f32,
    #[serde(default)]
    pub stone: StoneKind,
}

/// Sloped slab whose walkable surface runs from `from` to `to`.
#[derive(Debug, Clone, Deserialize)]
pub struct RampDef {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub width: f32,
}

/// Which side of the boss arena a gate guards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum GateRole {
    /// Open until the fight starts, and again once it is won.
    Entrance,
    /// Closed until the fight is won.
    Exit,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GateDef {
    pub id: String,
    pub role: GateRole,
    pub at: [f32; 3],
    pub size: [f32; 3],
    /// Width and height of the fog veil filling the gate.
    pub fog: [f32; 2],
}

#[derive(Debug, Clone, Deserialize)]
pub struct CheckpointDef {
    pub id: String,
    pub name: String,
    pub at: [f32; 3],
    pub spawn: [f32; 3],
    #[serde(default)]
    pub yaw_deg: f32,
}

/// A regular enemy guarding a spot. `kind` is a key in `assets/config/enemies.ron`.
#[derive(Debug, Clone, Deserialize)]
pub struct EnemySpawnDef {
    pub kind: String,
    pub at: [f32; 3],
    #[serde(default)]
    pub yaw_deg: f32,
}

/// Resolved oriented box, used for both the collider and its visual.
#[derive(Debug, Clone, Copy)]
pub struct SolidBox {
    pub transform: Transform,
    pub size: Vec3,
    pub stone: StoneKind,
}

impl BlockDef {
    pub fn solid(&self) -> SolidBox {
        let size = Vec3::from(self.size);
        SolidBox {
            transform: Transform::from_translation(Vec3::from(self.top) - Vec3::Y * size.y * 0.5)
                .with_rotation(Quat::from_rotation_y(self.yaw_deg.to_radians())),
            size,
            stone: self.stone,
        }
    }
}

impl RampDef {
    pub fn solid(&self) -> SolidBox {
        let (from, to) = (Vec3::from(self.from), Vec3::from(self.to));
        let along = to - from;
        let rotation = Transform::IDENTITY.looking_to(along, Vec3::Y).rotation;
        SolidBox {
            transform: Transform::from_translation(
                (from + to) * 0.5 - rotation * Vec3::Y * RAMP_THICKNESS * 0.5,
            )
            .with_rotation(rotation),
            size: Vec3::new(self.width, RAMP_THICKNESS, along.length()),
            stone: StoneKind::Floor,
        }
    }
}

impl LevelDef {
    /// Parses the level compiled into the binary.
    pub fn embedded() -> Self {
        ron::from_str(EMBEDDED_LEVEL).unwrap_or_else(|err| {
            warn!(target: "ashbound::assets", error = %err, "Embedded level is invalid");
            Self::default()
        })
    }

    /// Loads the level from `path`, falling back to [`LevelDef::embedded`] when it is missing or
    /// invalid.
    pub fn load_or_embedded(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        let Ok(raw) = fs::read_to_string(path) else {
            info!(target: "ashbound::assets", path = %path.display(), "No level file; using the embedded level");
            return Self::embedded();
        };
        let level = match ron::from_str::<Self>(&raw) {
            Ok(level) => level,
            Err(err) => {
                warn!(target: "ashbound::assets", path = %path.display(), error = %err, "Failed parsing level; using the embedded level");
                return Self::embedded();
            }
        };
        let problems = level.problems();
        if problems.is_empty() {
            info!(target: "ashbound::assets", path = %path.display(), blocks = level.blocks.len(), "Loaded level");
            level
        } else {
            for problem in &problems {
                warn!(target: "ashbound::assets", path = %path.display(), %problem, "Invalid level; using the embedded level");
            }
            Self::embedded()
        }
    }

    /// Lists authoring mistakes that would make the level unplayable.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let mut ids = HashSet::new();
        let all_ids = self
            .gates
            .iter()
            .map(|g| &g.id)
            .chain(self.checkpoints.iter().map(|c| &c.id));
        for id in all_ids {
            if !ids.insert(id) {
                problems.push(format!("duplicate id \"{id}\""));
            }
        }
        if self.checkpoint(&self.start).is_none() {
            problems.push(format!(
                "start checkpoint \"{}\" does not exist",
                self.start
            ));
        }
        for role in [GateRole::Entrance, GateRole::Exit] {
            if !self.gates.iter().any(|g| g.role == role) {
                problems.push(format!("the boss arena has no {role:?} gate"));
            }
        }
        let sizes = self.blocks.iter().map(|b| b.size);
        if sizes
            .chain(self.gates.iter().map(|g| g.size))
            .flatten()
            .any(|side| side.is_nan() || side <= 0.0)
        {
            problems.push("block and gate sizes must be positive".to_string());
        }
        if self.ramps.iter().any(|r| {
            r.width.is_nan() || r.width <= 0.0 || (r.from[0], r.from[2]) == (r.to[0], r.to[2])
        }) {
            problems.push("ramps need a width and a horizontal run".to_string());
        }
        problems
    }

    pub fn checkpoint(&self, id: &str) -> Option<&CheckpointDef> {
        self.checkpoints.iter().find(|c| c.id == id)
    }

    /// Every collidable box in the level.
    pub fn solids(&self) -> impl Iterator<Item = SolidBox> + '_ {
        self.blocks
            .iter()
            .map(BlockDef::solid)
            .chain(self.ramps.iter().map(RampDef::solid))
    }
}

/// Spawns one static collider per level box.
pub(super) fn spawn_level_colliders(mut commands: Commands, level: Res<LevelDef>) {
    for (i, solid) in level.solids().enumerate() {
        commands.spawn((
            Name::new(format!("LevelCollider_{i}")),
            RigidBody::Static,
            Collider::cuboid(solid.size.x, solid.size.y, solid.size.z),
            world_layers(),
            solid.transform,
        ));
    }
}

/// Collision layers of static world geometry.
pub(super) fn world_layers() -> CollisionLayers {
    CollisionLayers::new(
        GameLayer::World,
        [
            GameLayer::PlayerBody,
            GameLayer::EnemyBody,
            GameLayer::Default,
        ],
    )
}
