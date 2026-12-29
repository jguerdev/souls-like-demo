pub mod architecture;
pub mod batching;
pub mod foliage;
mod materials;
pub mod pbr_sets;
mod props;
pub mod scenery;
pub mod sky;
pub mod stone_material;
pub mod vfx_materials;
pub mod vista;

use std::f32::consts::TAU;

use avian3d::prelude::*;
use bevy::light::{DirectionalLightShadowMap, PointLightShadowMap};
use bevy::pbr::DefaultOpaqueRendererMethod;
use bevy::prelude::*;
use bevy::render::{Render, RenderApp, RenderSystems};
use tracing::info;

pub use crate::arena::architecture::build_beveled_stone_block_mesh;
pub use crate::arena::batching::{SECTOR_QUADRANT_NAMES, SpatialSectorBatcher, StaticMeshBatcher};
pub use crate::arena::foliage::{
    FoliageWindExtension, FoliageWindMaterial, FoliageWindUniform, SanctuaryFoliageBatch,
};
use crate::arena::materials::setup_arena_materials;
pub use crate::arena::materials::{
    TrackedAnisotropyImages, generate_rgba8_mipmaps, make_carved_basalt_ashlar_images,
    make_hammered_metal_normal_image, make_hammered_metal_orm_image,
    make_tileable_noise_atlas_image, make_worn_leather_normal_image, make_woven_cloth_normal_image,
};
pub use crate::arena::pbr_sets::PbrTextureSet;
use crate::arena::props::{animate_braziers, spawn_arena_visuals};
use crate::arena::scenery::SceneryMaterials;
use crate::arena::sky::{
    IblBakeTracker, setup_sanctuary_environment, sync_sanctuary_skybox_and_ibl,
    track_ibl_bake_completion,
};
pub use crate::arena::stone_material::{
    SanctuaryStoneExtension, SanctuaryStoneMaterial, SanctuaryStoneUniform,
};
pub use crate::arena::vfx_materials::{
    AmbientParticleMaterial, AmbientParticleUniform, BrazierFlameMaterial, BrazierFlameUniform,
    FogGateMaterial, FogGateUniform, SlashRibbonMaterial, SlashRibbonUniform, SoftParticleMaterial,
    SoftParticleUniform, SunbeamMaterial, SunbeamUniform, build_flame_ribbon_cluster_mesh,
    build_soft_card_mesh, build_sunbeam_shaft_mesh, build_tapered_spark_mesh,
};
use crate::combat::GameLayer;

/// Playable radius of the circular Ashbound Sanctuary arena (meters).
pub const ARENA_RADIUS: f32 = 22.0;

/// Radius of the 8 outer broken Gothic pillars.
pub const PILLAR_RING_RADIUS: f32 = 15.8;

/// Number of Gothic pillars circling the sanctuary.
pub const PILLAR_COUNT: usize = 8;

/// Collision & visual radius of each pillar shaft.
pub const PILLAR_RADIUS: f32 = 1.15;

/// Nominal height of each pillar collider.
pub const PILLAR_HEIGHT: f32 = 7.5;

/// Number of perimeter parapet segments approximating the circular wall.
pub(crate) const PARAPET_SEGMENTS: usize = 24;

/// Parapet segment replaced by the south entrance.
pub(crate) const SOUTH_GATE_SEGMENT: usize = 0;

/// Parapet segment replaced by the north exit under the apse.
pub(crate) const NORTH_GATE_SEGMENT: usize = PARAPET_SEGMENTS / 2;

/// Number of flickering perimeter iron braziers.
pub(crate) const BRAZIER_COUNT: usize = 6;

/// Marker for static arena physics geometry.
#[derive(Component)]
pub struct ArenaCollider;

/// Marker + phase seed for animated brazier flames and flickering warm point lights.
#[derive(Component)]
pub struct BrazierLight {
    pub phase: f32,
    pub base_intensity: f32,
}

/// Marker for the volumetric-style animated flame ribbon cluster atop each brazier.
#[derive(Component)]
pub struct BrazierFlame {
    pub phase: f32,
    pub base_scale: Vec3,
    pub speed_mult: f32,
}

/// Marker for the shimmering ash-fog veils filling the arena gates.
#[derive(Component)]
pub struct FogGateMesh;

/// Marker for sculpted diagonal volumetric dusk sunbeam shafts streaming through the North Apse
/// (scaled/hidden by `GraphicsQuality` so `Low` pays zero fill-rate cost).
#[derive(Component)]
pub struct SunbeamShaft {
    pub material: Handle<SunbeamMaterial>,
    pub base_intensity: f32,
}

/// Shared PBR material handles for arena stonework, foliage, banners, sunbeams, dark iron,
/// coals, flames, gothic props, and procedural micro-detail character maps.
#[derive(Resource, Clone)]
pub struct ArenaMaterials {
    pub floor: Handle<SanctuaryStoneMaterial>,
    pub pillar: Handle<SanctuaryStoneMaterial>,
    pub dark_stone: Handle<SanctuaryStoneMaterial>,
    pub foliage: Handle<FoliageWindMaterial>,
    pub banner: Handle<FoliageWindMaterial>,
    pub sunbeam_materials: Vec<Handle<SunbeamMaterial>>,
    pub metal: Handle<StandardMaterial>,
    pub coal_bed: Handle<StandardMaterial>,
    pub brazier_flames: Vec<Handle<BrazierFlameMaterial>>,
    pub fog_gate: Handle<FogGateMaterial>,
    pub noise_atlas: Handle<Image>,
    /// Scanned surfaces for characters and weapons; `None` keeps the maps embedded in the models.
    pub cloth_set: Option<PbrTextureSet>,
    pub leather_set: Option<PbrTextureSet>,
    pub wood_set: Option<PbrTextureSet>,
    /// Modeled scenery surfaces; `None` keeps the procedural masonry and skyline.
    pub scenery: Option<SceneryMaterials>,
    pub hammered_metal_normal: Handle<Image>,
    pub hammered_metal_orm: Handle<Image>,
    pub woven_cloth_normal: Handle<Image>,
    pub worn_leather_normal: Handle<Image>,
}

/// Headless-safe arena physics plugin — spawns all static Avian3D colliders for floor,
/// parapet walls, and Gothic pillars without touching GPU/mesh resources.
pub struct ArenaPhysicsPlugin;

impl Plugin for ArenaPhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_arena_colliders);
    }
}

/// Full visual arena plugin — renders the Dark Souls 3 gothic ruined sanctuary, fluted pillars,
/// pointed arches, north cathedral apse, ornate wrought-iron braziers, volumetric floor mist,
/// HDR skybox/IBL, and 4K cascaded moonlit shadows.
pub struct ArenaVisualPlugin;

impl Plugin for ArenaVisualPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            MaterialPlugin::<SanctuaryStoneMaterial>::default(),
            MaterialPlugin::<FoliageWindMaterial>::default(),
            MaterialPlugin::<BrazierFlameMaterial>::default(),
            MaterialPlugin::<FogGateMaterial>::default(),
            MaterialPlugin::<SunbeamMaterial>::default(),
        ))
        .init_resource::<TrackedAnisotropyImages>()
        .init_resource::<IblBakeTracker>()
        .insert_resource(DefaultOpaqueRendererMethod::deferred())
        .insert_resource(ClearColor(Color::srgb(0.035, 0.048, 0.085)))
        .insert_resource(DirectionalLightShadowMap { size: 2048 })
        .insert_resource(PointLightShadowMap { size: 512 })
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.38, 0.48, 0.72),
            brightness: 62.0,
            affects_lightmapped_meshes: true,
        })
        .add_systems(
            Startup,
            (
                setup_sanctuary_environment,
                setup_arena_materials,
                spawn_arena_visuals,
            )
                .chain(),
        )
        .add_systems(Update, (sync_sanctuary_skybox_and_ibl, animate_braziers));
    }

    fn finish(&self, app: &mut App) {
        let tracker = app.world().resource::<IblBakeTracker>().clone();
        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.insert_resource(tracker).add_systems(
                Render,
                track_ibl_bake_completion
                    .after(bevy::pbr::generate::filtering_system)
                    .before(RenderSystems::Render),
            );
        }
    }
}

/// Returns the world-space XZ centers of the 8 Gothic pillars, offset by a half-step so
/// the south fog-gate entrance and north altar remain unobstructed.
pub fn pillar_positions() -> Vec<Vec3> {
    (0..PILLAR_COUNT)
        .map(|i| {
            let angle = (i as f32 + 0.5) * (TAU / PILLAR_COUNT as f32);
            Vec3::new(
                angle.sin() * PILLAR_RING_RADIUS,
                0.0,
                angle.cos() * PILLAR_RING_RADIUS,
            )
        })
        .collect()
}

/// Returns the world-space XZ centers of the 6 ornate wrought-iron braziers.
pub fn brazier_positions() -> Vec<Vec3> {
    let brazier_radius = 12.6;
    (0..BRAZIER_COUNT)
        .map(|i| {
            let theta = (i as f32) * (TAU / BRAZIER_COUNT as f32) + 0.35;
            Vec3::new(
                theta.sin() * brazier_radius,
                0.0,
                theta.cos() * brazier_radius,
            )
        })
        .collect()
}

/// Spawns static Avian3D colliders for the flat floor (`y = 0`), 24-segment perimeter parapet
/// (minus the two gate openings),
/// and 8 outer Gothic pillars on `GameLayer::World`.
fn spawn_arena_colliders(mut commands: Commands) {
    let world_layers = CollisionLayers::new(
        GameLayer::World,
        [
            GameLayer::PlayerBody,
            GameLayer::EnemyBody,
            GameLayer::Default,
        ],
    );

    commands.spawn((
        Name::new("ArenaFloorCollider"),
        ArenaCollider,
        RigidBody::Static,
        Collider::cylinder(ARENA_RADIUS + 2.5, 1.0),
        world_layers,
        Transform::from_xyz(0.0, -0.5, 0.0),
    ));

    let seg_angle = TAU / PARAPET_SEGMENTS as f32;
    let seg_width = 2.0 * ARENA_RADIUS * (seg_angle * 0.5).tan() + 0.6;
    for i in 0..PARAPET_SEGMENTS {
        // The level's gates close these two openings.
        if i == SOUTH_GATE_SEGMENT || i == NORTH_GATE_SEGMENT {
            continue;
        }
        let theta = i as f32 * seg_angle;
        let pos = Vec3::new(
            theta.sin() * (ARENA_RADIUS + 0.55),
            2.5,
            theta.cos() * (ARENA_RADIUS + 0.55),
        );
        commands.spawn((
            Name::new(format!("ArenaParapetCollider_{i}")),
            ArenaCollider,
            RigidBody::Static,
            Collider::cuboid(seg_width, 5.0, 1.2),
            world_layers,
            Transform::from_translation(pos).with_rotation(Quat::from_rotation_y(theta)),
        ));
    }

    for (i, p) in pillar_positions().into_iter().enumerate() {
        commands.spawn((
            Name::new(format!("ArenaPillarCollider_{i}")),
            ArenaCollider,
            RigidBody::Static,
            Collider::cylinder(PILLAR_RADIUS, PILLAR_HEIGHT),
            world_layers,
            Transform::from_xyz(p.x, PILLAR_HEIGHT * 0.5, p.z),
        ));
    }

    info!(
        target: "ashbound::startup",
        radius_m = ARENA_RADIUS,
        pillars = PILLAR_COUNT,
        parapet_segments = PARAPET_SEGMENTS,
        "Spawned Ashbound Sanctuary Avian3D static colliders"
    );
}
