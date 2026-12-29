use std::f32::consts::{FRAC_PI_2, TAU};
use std::time::Instant;

use bevy::light::{CascadeShadowConfigBuilder, FogVolume, NotShadowCaster, VolumetricLight};
use bevy::prelude::*;
use tracing::info;

use crate::animation::meshes::{
    build_heater_shield_mesh, build_sword_blade_mesh, build_sword_crossguard_mesh,
};
use crate::arena::architecture::{
    WORLD_STONE_TILE_M, build_beveled_stone_block_mesh, build_brazier_basin_mesh,
    build_broken_pillar_crown_mesh, build_fluted_gothic_pillar_mesh,
    build_gothic_pointed_arch_mesh, build_gothic_sarcophagus_mesh, build_inlaid_stone_ring_mesh,
    build_pillar_capital_collar_mesh, build_rubble_cluster_mesh, build_ruined_parapet_wall_mesh,
    build_sanctuary_floor_disc_mesh, build_weathered_gothic_statue_mesh, with_tangents,
};
use crate::arena::batching::{SpatialSectorBatcher, StaticMeshBatcher};
use crate::arena::foliage::{
    SanctuaryFoliageBatch, populate_sanctuary_foliage_and_banners, procedural_wall_ivy,
};
use crate::arena::scenery::{spawn_scenery, wall_ivy_anchors};
use crate::arena::vista::populate_distant_vista_batch;
use crate::arena::{
    ARENA_RADIUS, ArenaMaterials, BRAZIER_COUNT, BrazierFlame, BrazierLight, NORTH_GATE_SEGMENT,
    PARAPET_SEGMENTS, PILLAR_HEIGHT, PILLAR_RADIUS, SOUTH_GATE_SEGMENT, SunbeamShaft,
    brazier_positions, build_flame_ribbon_cluster_mesh, build_sunbeam_shaft_mesh, pillar_positions,
};

/// Spawns the Dark Souls 3 Gothic sanctuary with static same-material geometry merged into
/// batched meshes (slashing ~360 static mesh entities/draw calls down to ~10 while preserving
/// exact world-space UVs, normals, MikkTSpace tangents, and shadow casting).
pub(crate) fn spawn_arena_visuals(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    arena_mats: Res<ArenaMaterials>,
    asset_server: Res<AssetServer>,
) {
    let started = Instant::now();
    // 1. High-segment tangented flagstone floor disc (kept as named entity for diagnostics)
    let floor_mesh = meshes.add(build_sanctuary_floor_disc_mesh(ARENA_RADIUS + 0.9, 0.4, 64));
    commands.spawn((
        Name::new("ArenaFloorVisual"),
        Mesh3d(floor_mesh),
        MeshMaterial3d(arena_mats.floor.clone()),
        Transform::from_xyz(0.0, -0.2, 0.0),
    ));

    // Static same-material mesh batchers organized by 4 spatial XZ quadrants for frustum & shadow culling
    let mut parapet_pillar_batch = SpatialSectorBatcher::new();
    let mut parapet_basalt_batch = SpatialSectorBatcher::new();
    let mut pillars_pillar_batch = SpatialSectorBatcher::new();
    let mut pillars_basalt_batch = SpatialSectorBatcher::new();
    let mut floor_rings_batch = StaticMeshBatcher::new();
    let mut ironwork_batch = SpatialSectorBatcher::new();
    let mut banner_rods_batch = StaticMeshBatcher::new();
    let mut braziers_metal_batch = SpatialSectorBatcher::new();
    let mut braziers_coal_batch = StaticMeshBatcher::new();
    let mut grave_swords_batch = StaticMeshBatcher::new();
    let mut distant_skyline_batch = StaticMeshBatcher::new();
    let mut foliage_primary_batch = StaticMeshBatcher::new();
    let mut foliage_dense_batch = StaticMeshBatcher::new();
    let mut banners_batch = StaticMeshBatcher::new();

    // Flush chiseled dark-basalt inlaid sanctuary floor rings (kept unshadowed in their own batch)
    let inner_ring_mesh = build_inlaid_stone_ring_mesh(6.02, 6.46, 0.022, 48, WORLD_STONE_TILE_M);
    let outer_ring_mesh = build_inlaid_stone_ring_mesh(11.18, 11.68, 0.024, 64, WORLD_STONE_TILE_M);
    let dais_curb_mesh = build_inlaid_stone_ring_mesh(15.48, 16.12, 0.042, 64, WORLD_STONE_TILE_M);
    floor_rings_batch.push_mesh(&inner_ring_mesh, Transform::IDENTITY);
    floor_rings_batch.push_mesh(&outer_ring_mesh, Transform::IDENTITY);
    floor_rings_batch.push_mesh(&dais_curb_mesh, Transform::IDENTITY);

    let scenery_pieces = if let Some(scenery) = &arena_mats.scenery {
        let plinth =
            build_beveled_stone_block_mesh(Vec3::new(2.7, 9.0, 2.7), 0.09, WORLD_STONE_TILE_M);
        for side in [-1.0_f32, 1.0] {
            // The statues stand behind the low walls, outside the arena.
            pillars_basalt_batch.push_mesh(
                &plinth,
                Transform::from_xyz(side * 6.15, 2.4 - 4.5, -(ARENA_RADIUS + 2.45)),
            );
        }
        spawn_scenery(
            &mut commands,
            &asset_server,
            scenery,
            &arena_mats.dark_stone,
        )
    } else {
        push_procedural_masonry(
            &mut parapet_pillar_batch,
            &mut parapet_basalt_batch,
            &mut pillars_pillar_batch,
            &mut pillars_basalt_batch,
            &mut ironwork_batch,
        );
        populate_distant_vista_batch(&mut distant_skyline_batch);
        0
    };

    // 5. Six Ornate Wrought-Iron Censer Braziers (static tripod/collar/basin/coals batched;
    //    animated volumetric flame ribbons and flickering point lights remain individual entities)
    let brazier_basin = build_brazier_basin_mesh();
    let brazier_leg = with_tangents(Cylinder::new(0.068, 1.38).into());
    let brazier_collar = with_tangents(Torus::new(0.36, 0.48).into());
    let coal_mesh = with_tangents(Sphere::new(0.46).into());
    let flame_cluster_mesh = meshes.add(build_flame_ribbon_cluster_mesh(0.56, 1.38));

    for (i, pos) in brazier_positions().into_iter().enumerate() {
        let phase = i as f32 * 1.73;

        for leg in 0..3 {
            let a = (leg as f32 / 3.0) * TAU + phase * 0.2;
            let lx = a.cos() * 0.34;
            let lz = a.sin() * 0.34;
            braziers_metal_batch.push_mesh(
                &brazier_leg,
                Transform::from_xyz(pos.x + lx, 0.64, pos.z + lz)
                    .with_rotation(Quat::from_rotation_y(-a) * Quat::from_rotation_z(0.18)),
            );
        }
        braziers_metal_batch.push_mesh(&brazier_collar, Transform::from_xyz(pos.x, 0.65, pos.z));
        braziers_metal_batch.push_mesh(&brazier_basin, Transform::from_xyz(pos.x, 1.05, pos.z));
        braziers_coal_batch.push_mesh(
            &coal_mesh,
            Transform::from_xyz(pos.x, 1.56, pos.z).with_scale(Vec3::new(1.12, 0.36, 1.12)),
        );

        if let Some(flame_mat) = arena_mats.brazier_flames.get(i).cloned() {
            commands.spawn((
                Name::new(format!("BrazierFlameVolumetric_{i}")),
                BrazierFlame {
                    phase,
                    base_scale: Vec3::ONE,
                    speed_mult: 1.0,
                },
                NotShadowCaster,
                Mesh3d(flame_cluster_mesh.clone()),
                MeshMaterial3d(flame_mat),
                Transform::from_xyz(pos.x, 1.50, pos.z).with_rotation(Quat::from_rotation_y(phase)),
            ));
        }

        let base_intensity = 380_000.0;
        commands.spawn((
            Name::new(format!("BrazierLight_{i}")),
            BrazierLight {
                phase,
                base_intensity,
            },
            PointLight {
                color: Color::srgb(1.0, 0.46, 0.12),
                intensity: base_intensity,
                range: 16.0,
                radius: 0.42,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::from_xyz(pos.x, 2.38, pos.z),
        ));
    }

    // 6. Ancient planted grave swords & fallen knight shields along outer rubble rim (1 batch)
    let grave_blade = with_tangents(build_sword_blade_mesh(1.32, 0.095, 0.032));
    let grave_guard = with_tangents(build_sword_crossguard_mesh(0.38, 0.036, 0.055));
    let fallen_shield = with_tangents(build_heater_shield_mesh(0.62, 0.78, 0.06));
    for i in 0..12 {
        let angle = (i as f32 + 0.25) * (TAU / 12.0);
        if angle.cos() > 0.92 {
            continue;
        }
        let r = ARENA_RADIUS - 1.35 - ((i * 7) % 3) as f32 * 0.45;
        let px = angle.sin() * r;
        let pz = angle.cos() * r;
        let tilt_x = 0.14 * ((i as f32 * 2.1).sin());
        let tilt_z = 0.18 * ((i as f32 * 1.7).cos());
        let root_rot = Quat::from_euler(EulerRot::YXZ, angle + 0.6, -FRAC_PI_2 + tilt_x, tilt_z);
        let root_tf = Transform::from_xyz(px, 1.15, pz).with_rotation(root_rot);
        let guard_tf = root_tf * Transform::from_xyz(0.0, 0.0, 0.02);
        grave_swords_batch.push_mesh(&grave_blade, root_tf);
        grave_swords_batch.push_mesh(&grave_guard, guard_tf);

        if i % 2 == 0 {
            let sh_tf = Transform::from_xyz(px + angle.cos() * 0.55, 0.34, pz - angle.sin() * 0.55)
                .with_rotation(Quat::from_euler(
                    EulerRot::YXZ,
                    angle + 2.5,
                    -0.48,
                    0.22 * ((i as f32).sin()),
                ));
            grave_swords_batch.push_mesh(&fallen_shield, sh_tf);
        }
    }

    // 8. GPU-animated crevice grass, withered ferns, hanging ivy vines & tattered banners (3 batches)
    let wall_ivy = if arena_mats.scenery.is_some() {
        wall_ivy_anchors()
    } else {
        procedural_wall_ivy()
    };
    populate_sanctuary_foliage_and_banners(
        &wall_ivy,
        &mut foliage_primary_batch,
        &mut foliage_dense_batch,
        &mut banners_batch,
        &mut banner_rods_batch,
    );

    let merged_instances = parapet_pillar_batch.instance_count()
        + parapet_basalt_batch.instance_count()
        + pillars_pillar_batch.instance_count()
        + pillars_basalt_batch.instance_count()
        + floor_rings_batch.instance_count()
        + ironwork_batch.instance_count()
        + banner_rods_batch.instance_count()
        + braziers_metal_batch.instance_count()
        + braziers_coal_batch.instance_count()
        + grave_swords_batch.instance_count()
        + distant_skyline_batch.instance_count()
        + foliage_primary_batch.instance_count()
        + foliage_dense_batch.instance_count()
        + banners_batch.instance_count();

    let mut static_batches = 0_usize;

    // Emit 4-quadrant static stone mesh sectors first, then single-batch stone meshes
    {
        let mut spawn_stone_sectors = |prefix: &'static str,
                                       batch: SpatialSectorBatcher,
                                       mat: Handle<crate::arena::SanctuaryStoneMaterial>,
                                       cast_shadows: bool| {
            for (quad, sector_mesh) in batch.build_sectors() {
                static_batches += 1;
                let mesh = meshes.add(sector_mesh);
                let mut ec = commands.spawn((
                    Name::new(format!("{prefix}_{quad}")),
                    Mesh3d(mesh),
                    MeshMaterial3d(mat.clone()),
                    Transform::IDENTITY,
                ));
                if !cast_shadows {
                    ec.insert(NotShadowCaster);
                }
            }
        };

        spawn_stone_sectors(
            "ArenaParapetWallsBatch",
            parapet_pillar_batch,
            arena_mats.pillar.clone(),
            true,
        );
        spawn_stone_sectors(
            "ArenaParapetTrimBatch",
            parapet_basalt_batch,
            arena_mats.dark_stone.clone(),
            true,
        );
        spawn_stone_sectors(
            "ArenaPillarsStoneBatch",
            pillars_pillar_batch,
            arena_mats.pillar.clone(),
            true,
        );
        spawn_stone_sectors(
            "ArenaPillarsBasaltBatch",
            pillars_basalt_batch,
            arena_mats.dark_stone.clone(),
            true,
        );
    }

    {
        let mut spawn_stone_batch = |name: &'static str,
                                     batch: StaticMeshBatcher,
                                     mat: Handle<crate::arena::SanctuaryStoneMaterial>,
                                     cast_shadows: bool| {
            if batch.is_empty() {
                return;
            }
            static_batches += 1;
            let mesh = meshes.add(batch.build());
            let mut ec = commands.spawn((
                Name::new(name),
                Mesh3d(mesh),
                MeshMaterial3d(mat),
                Transform::IDENTITY,
            ));
            if !cast_shadows {
                ec.insert(NotShadowCaster);
            }
        };

        spawn_stone_batch(
            "ArenaFloorRingsBatch",
            floor_rings_batch,
            arena_mats.dark_stone.clone(),
            false,
        );
        spawn_stone_batch(
            "ArenaDistantVistaBatch",
            distant_skyline_batch,
            arena_mats.dark_stone.clone(),
            false,
        );
    }

    {
        let mut spawn_std_sectors = |prefix: &'static str,
                                     batch: SpatialSectorBatcher,
                                     mat: Handle<StandardMaterial>,
                                     cast_shadows: bool| {
            for (quad, sector_mesh) in batch.build_sectors() {
                static_batches += 1;
                let mesh = meshes.add(sector_mesh);
                let mut ec = commands.spawn((
                    Name::new(format!("{prefix}_{quad}")),
                    Mesh3d(mesh),
                    MeshMaterial3d(mat.clone()),
                    Transform::IDENTITY,
                ));
                if !cast_shadows {
                    ec.insert(NotShadowCaster);
                }
            }
        };

        // Thin parapet spears & pillar bands stay crisp in main pass without paying shadow-pass vertex cost.
        spawn_std_sectors(
            "ArenaIronworkBatch",
            ironwork_batch,
            arena_mats.metal.clone(),
            false,
        );
        spawn_std_sectors(
            "ArenaBraziersMetalBatch",
            braziers_metal_batch,
            arena_mats.metal.clone(),
            true,
        );
    }

    {
        let mut spawn_std_batch = |name: &'static str,
                                   batch: StaticMeshBatcher,
                                   mat: Handle<StandardMaterial>,
                                   cast_shadows: bool| {
            if batch.is_empty() {
                return;
            }
            static_batches += 1;
            let mesh = meshes.add(batch.build());
            let mut ec = commands.spawn((
                Name::new(name),
                Mesh3d(mesh),
                MeshMaterial3d(mat),
                Transform::IDENTITY,
            ));
            if !cast_shadows {
                ec.insert(NotShadowCaster);
            }
        };

        spawn_std_batch(
            "ArenaBannerRodsBatch",
            banner_rods_batch,
            arena_mats.metal.clone(),
            false,
        );
        spawn_std_batch(
            "ArenaBrazierCoalsBatch",
            braziers_coal_batch,
            arena_mats.coal_bed.clone(),
            false,
        );
        spawn_std_batch(
            "ArenaGraveSwordsBatch",
            grave_swords_batch,
            arena_mats.metal.clone(),
            false,
        );
    }

    let mut spawn_foliage_batch = |name: &'static str,
                                   batch: StaticMeshBatcher,
                                   mat: Handle<crate::arena::FoliageWindMaterial>,
                                   detail_tier: u8,
                                   cast_shadows: bool| {
        if batch.is_empty() {
            return;
        }
        static_batches += 1;
        let mesh = meshes.add(batch.build());
        let mut ec = commands.spawn((
            Name::new(name),
            SanctuaryFoliageBatch { detail_tier },
            Mesh3d(mesh),
            MeshMaterial3d(mat),
            Transform::IDENTITY,
        ));
        if !cast_shadows {
            ec.insert(NotShadowCaster);
        }
    };

    spawn_foliage_batch(
        "ArenaFoliagePrimaryBatch",
        foliage_primary_batch,
        arena_mats.foliage.clone(),
        0,
        false,
    );
    spawn_foliage_batch(
        "ArenaFoliageDenseBatch",
        foliage_dense_batch,
        arena_mats.foliage.clone(),
        1,
        false,
    );
    // Keep alpha-masked FoliageWindMaterial banners out of directional/point shadow passes.
    spawn_foliage_batch(
        "ArenaTatteredBannersBatch",
        banners_batch,
        arena_mats.banner.clone(),
        0,
        false,
    );

    // 9. Sculpted diagonal volumetric dusk sunbeams streaming through the North Apse arches
    //    (leaner bounding widths trim transparent overdraw while preserving dramatic god-rays)
    let sun_dir = crate::arena::sky::DUSK_SUN_DIRECTION.normalize();
    let shaft_rot = Quat::from_rotation_arc(Vec3::Y, sun_dir);
    let beam_mesh_wide = meshes.add(build_sunbeam_shaft_mesh(1.30, 3.05, 21.0));
    let beam_mesh_slim = meshes.add(build_sunbeam_shaft_mesh(0.90, 2.15, 18.5));
    let beam_targets: [(Vec3, bool); 4] = [
        (Vec3::new(-4.5, 0.2, -13.2), false),
        (Vec3::new(-1.4, 0.2, -11.6), true),
        (Vec3::new(1.4, 0.2, -10.8), true),
        (Vec3::new(4.8, 0.2, -13.2), false),
    ];
    for (idx, (ground_pt, is_wide)) in beam_targets.into_iter().enumerate() {
        if let Some(mat) = arena_mats.sunbeam_materials.get(idx).cloned() {
            let base_intensity = if idx == 2 { 0.082 } else { 0.056 };
            commands.spawn((
                Name::new(format!("ApseSunbeamShaft_{idx}")),
                SunbeamShaft {
                    material: mat.clone(),
                    base_intensity,
                },
                NotShadowCaster,
                Mesh3d(if is_wide {
                    beam_mesh_wide.clone()
                } else {
                    beam_mesh_slim.clone()
                }),
                MeshMaterial3d(mat),
                Transform::from_translation(ground_pt).with_rotation(shaft_rot),
            ));
        }
    }

    // 10. Layered volumetric mist spanning the North Apse & sanctuary for raking dusk god-rays
    commands.spawn((
        Name::new("SanctuaryGroundMist"),
        FogVolume {
            fog_color: Color::srgb(0.66, 0.58, 0.48),
            density_factor: 0.0090,
            absorption: 0.06,
            scattering: 0.72,
            scattering_asymmetry: 0.80,
            ..default()
        },
        Transform::from_xyz(0.0, 6.8, -5.0).with_scale(Vec3::new(62.0, 15.0, 58.0)),
    ));

    // 11. Low golden light from the break in the clouds, cutting diagonally through the apse
    let sun_pos = sun_dir * 48.0;
    commands.spawn((
        Name::new("SunDirectionalLight"),
        DirectionalLight {
            color: Color::srgb(1.0, 0.86, 0.68),
            illuminance: 8_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        VolumetricLight,
        CascadeShadowConfigBuilder {
            num_cascades: 3,
            minimum_distance: 0.2,
            maximum_distance: 36.0,
            first_cascade_far_bound: 7.5,
            ..default()
        }
        .build(),
        Transform::from_translation(sun_pos).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    info!(
        target: "ashbound::startup",
        elapsed_ms = format_args!("{:.2}", started.elapsed().as_secs_f64() * 1000.0),
        braziers = BRAZIER_COUNT,
        merged_static_props = merged_instances,
        static_batches,
        scenery_pieces,
        "Spawned AAA Dark-Fantasy Gothic Ashbound Sanctuary visual scene (batched static meshes)"
    );
}

/// Fallback for the modeled kit in [`crate::arena::scenery`]: perimeter walls, the apse, and the
/// pillars, built from generated geometry.
fn push_procedural_masonry(
    parapet_pillar_batch: &mut SpatialSectorBatcher,
    parapet_basalt_batch: &mut SpatialSectorBatcher,
    pillars_pillar_batch: &mut SpatialSectorBatcher,
    pillars_basalt_batch: &mut SpatialSectorBatcher,
    ironwork_batch: &mut SpatialSectorBatcher,
) {
    // Buttressed Gothic perimeter curtain wall, iron spears & South Fog-Gate Portal
    let seg_angle = TAU / PARAPET_SEGMENTS as f32;
    let seg_width = 2.0 * ARENA_RADIUS * (seg_angle * 0.5).tan() + 0.55;
    let wall_tall =
        build_beveled_stone_block_mesh(Vec3::new(seg_width, 2.35, 1.05), 0.075, WORLD_STONE_TILE_M);
    let wall_ruined_variants: Vec<Mesh> = (0..3_u32)
        .map(|seed| build_ruined_parapet_wall_mesh(seg_width, 1.68, 1.05, seed, WORLD_STONE_TILE_M))
        .collect();
    let coping_mesh = build_beveled_stone_block_mesh(
        Vec3::new(seg_width + 0.14, 0.26, 1.28),
        0.055,
        WORLD_STONE_TILE_M,
    );
    let buttress_mesh =
        build_beveled_stone_block_mesh(Vec3::new(0.95, 3.6, 1.75), 0.085, WORLD_STONE_TILE_M);
    let buttress_cap =
        build_beveled_stone_block_mesh(Vec3::new(1.16, 0.36, 1.96), 0.065, WORLD_STONE_TILE_M);
    let spear_mesh = with_tangents(Cylinder::new(0.032, 1.15).into());
    let spear_tip = with_tangents(Cone::new(0.065, 0.24).into());

    for i in 0..PARAPET_SEGMENTS {
        let theta = i as f32 * seg_angle;
        if i == NORTH_GATE_SEGMENT {
            // The apse's central lancet arch frames the exit.
            continue;
        }
        let is_south_gate = i == SOUTH_GATE_SEGMENT;
        if is_south_gate {
            let portal_pier = build_fluted_gothic_pillar_mesh(0.72, 5.2);
            let portal_plinth = build_beveled_stone_block_mesh(
                Vec3::new(1.80, 0.78, 1.80),
                0.08,
                WORLD_STONE_TILE_M,
            );
            for side in [-1.0_f32, 1.0_f32] {
                parapet_basalt_batch.push_mesh(
                    &portal_plinth,
                    Transform::from_xyz(side * 2.55, 0.39, ARENA_RADIUS + 0.1),
                );
                pillars_pillar_batch.push_mesh(
                    &portal_pier,
                    Transform::from_xyz(side * 2.55, 0.72, ARENA_RADIUS + 0.1),
                );
            }
            let portal_arch = build_gothic_pointed_arch_mesh(2.35, 3.2, 0.85, 1.35);
            parapet_basalt_batch.push_mesh(
                &portal_arch,
                Transform::from_xyz(0.0, 5.2, ARENA_RADIUS + 0.1),
            );
            for k in -3_i32..=3 {
                let x = k as f32 * 0.62;
                let t_arch = (1.0 - (x.abs() / 2.35).clamp(0.0, 1.0)).powf(0.72);
                let soffit_y = 5.2 + 3.1 * t_arch;
                ironwork_batch.push_mesh(
                    &spear_mesh,
                    Transform::from_xyz(x, soffit_y - 0.52, ARENA_RADIUS + 0.05),
                );
            }
            continue;
        }

        let is_ruined = i % 3 == 0;
        let (wall_ref, h) = if is_ruined {
            (
                &wall_ruined_variants[(i / 3) % wall_ruined_variants.len()],
                1.68,
            )
        } else {
            (&wall_tall, 2.35)
        };
        let wall_r = ARENA_RADIUS + 0.45;
        let pos = Vec3::new(theta.sin() * wall_r, h * 0.5, theta.cos() * wall_r);
        let rot = Quat::from_rotation_y(theta);
        parapet_pillar_batch.push_mesh(
            wall_ref,
            Transform::from_translation(pos).with_rotation(rot),
        );

        if !is_ruined {
            parapet_basalt_batch.push_mesh(
                &coping_mesh,
                Transform::from_xyz(theta.sin() * wall_r, h + 0.12, theta.cos() * wall_r)
                    .with_rotation(rot),
            );
            let base_xz = Vec3::new(theta.sin() * wall_r, 0.0, theta.cos() * wall_r);
            for s in -2..=2 {
                let local_x = s as f32 * 1.05;
                let world_off = rot * Vec3::new(local_x, h + 0.78, 0.0);
                let tip_off = rot * Vec3::new(local_x, h + 1.44, 0.0);
                ironwork_batch.push_mesh(
                    &spear_mesh,
                    Transform::from_translation(base_xz + world_off),
                );
                ironwork_batch
                    .push_mesh(&spear_tip, Transform::from_translation(base_xz + tip_off));
            }
        }

        if i % 2 == 0 {
            let b_r = ARENA_RADIUS + 0.88;
            parapet_basalt_batch.push_mesh(
                &buttress_mesh,
                Transform::from_xyz(theta.sin() * b_r, 1.8, theta.cos() * b_r).with_rotation(rot),
            );
            parapet_pillar_batch.push_mesh(
                &buttress_cap,
                Transform::from_xyz(theta.sin() * b_r, 3.72, theta.cos() * b_r).with_rotation(rot),
            );
        }
    }

    // Towering North Ruined Cathedral Apse
    let apse_z = -(ARENA_RADIUS + 0.65);
    let apse_pier_mesh = build_fluted_gothic_pillar_mesh(0.86, 10.5);
    let apse_arch_center = build_gothic_pointed_arch_mesh(3.1, 4.4, 0.95, 1.55);
    let apse_arch_side = build_gothic_pointed_arch_mesh(2.1, 3.1, 0.78, 1.35);
    for x in [-7.6_f32, -3.2, 3.2, 7.6] {
        pillars_pillar_batch.push_mesh(&apse_pier_mesh, Transform::from_xyz(x, 0.0, apse_z));
    }
    pillars_pillar_batch.push_mesh(&apse_arch_center, Transform::from_xyz(0.0, 9.2, apse_z));
    for side in [-1.0_f32, 1.0_f32] {
        pillars_basalt_batch.push_mesh(
            &apse_arch_side,
            Transform::from_xyz(side * 5.4, 8.2, apse_z),
        );
    }
    let rose_ring = with_tangents(Torus::new(1.81, 2.29).into());
    pillars_basalt_batch.push_mesh(
        &rose_ring,
        Transform::from_xyz(0.0, 11.4, apse_z).with_rotation(Quat::from_rotation_x(FRAC_PI_2)),
    );

    // Towering weathered hooded Gothic guardian statues flanking the North Cathedral Apse
    let guardian_statue = build_weathered_gothic_statue_mesh(WORLD_STONE_TILE_M);
    for &side in &[-1.0_f32, 1.0_f32] {
        pillars_basalt_batch.push_mesh(
            &guardian_statue,
            Transform::from_xyz(side * 5.2, 0.0, apse_z + 2.35)
                .with_rotation(Quat::from_rotation_y(-side * 0.24)),
        );
    }

    // Weathered Gothic stone sarcophagi tucked into 4 outer parapet alcoves (well outside combat floor)
    let sarcophagus_mesh = build_gothic_sarcophagus_mesh(WORLD_STONE_TILE_M);
    for &alcove_deg in &[58.0_f32, 122.0, 238.0, 302.0] {
        let theta = alcove_deg.to_radians();
        let r = ARENA_RADIUS - 2.05;
        let sx = theta.sin() * r;
        let sz = theta.cos() * r;
        pillars_basalt_batch.push_mesh(
            &sarcophagus_mesh,
            Transform::from_xyz(sx, 0.0, sz)
                .with_rotation(Quat::from_rotation_y(theta + FRAC_PI_2)),
        );
    }

    // Eight Sculpted Fluted Gothic Compound Pillars, plinths, capitals, iron bands, crowns & rubble
    let plinth_lower = build_beveled_stone_block_mesh(
        Vec3::new(PILLAR_RADIUS * 2.58, 0.54, PILLAR_RADIUS * 2.58),
        0.08,
        WORLD_STONE_TILE_M,
    );
    let plinth_upper = build_beveled_stone_block_mesh(
        Vec3::new(PILLAR_RADIUS * 2.18, 0.44, PILLAR_RADIUS * 2.18),
        0.07,
        WORLD_STONE_TILE_M,
    );
    let capital_collar = build_pillar_capital_collar_mesh(PILLAR_RADIUS, WORLD_STONE_TILE_M);
    let iron_band =
        with_tangents(Torus::new(PILLAR_RADIUS * 1.04 - 0.08, PILLAR_RADIUS * 1.04 + 0.08).into());
    let fallen_drum = build_fluted_gothic_pillar_mesh(PILLAR_RADIUS * 0.82, 1.65);
    let rubble_meshes: Vec<Mesh> = (0..4_u32)
        .map(|seed| build_rubble_cluster_mesh(seed, WORLD_STONE_TILE_M))
        .collect();

    for (i, p) in pillar_positions().into_iter().enumerate() {
        let broken_h = PILLAR_HEIGHT + 1.4 - ((i * 3) % 4) as f32 * 0.95;
        let shaft_mesh = build_fluted_gothic_pillar_mesh(PILLAR_RADIUS, broken_h);
        let crown_mesh = build_broken_pillar_crown_mesh(PILLAR_RADIUS * 1.02, i as u32);

        pillars_basalt_batch.push_mesh(&plinth_lower, Transform::from_xyz(p.x, 0.27, p.z));
        pillars_basalt_batch.push_mesh(&plinth_upper, Transform::from_xyz(p.x, 0.72, p.z));
        pillars_pillar_batch.push_mesh(&shaft_mesh, Transform::from_xyz(p.x, 0.88, p.z));
        pillars_basalt_batch.push_mesh(
            &capital_collar,
            Transform::from_xyz(p.x, broken_h + 0.44, p.z),
        );
        ironwork_batch.push_mesh(&iron_band, Transform::from_xyz(p.x, 2.85, p.z));
        ironwork_batch.push_mesh(&iron_band, Transform::from_xyz(p.x, 5.25, p.z));
        pillars_basalt_batch.push_mesh(
            &crown_mesh,
            Transform::from_xyz(p.x, broken_h + 0.88, p.z)
                .with_rotation(Quat::from_rotation_y(i as f32 * 0.9)),
        );

        let out_dir = Vec3::new(p.x, 0.0, p.z).normalize_or_zero();
        let tangent = Vec3::new(-out_dir.z, 0.0, out_dir.x);
        if i % 2 == 1 {
            let rubble_pos = p + out_dir * 3.1;
            pillars_pillar_batch.push_mesh(
                &fallen_drum,
                Transform::from_xyz(rubble_pos.x, 0.58, rubble_pos.z).with_rotation(
                    Quat::from_euler(EulerRot::XYZ, FRAC_PI_2 - 0.14, i as f32 * 1.1, 0.22),
                ),
            );
        }
        let cluster_pos = p + out_dir * 2.55 + tangent * (if i % 2 == 0 { 1.8 } else { -1.9 });
        pillars_basalt_batch.push_mesh(
            &rubble_meshes[i % rubble_meshes.len()],
            Transform::from_xyz(cluster_pos.x, 0.0, cluster_pos.z)
                .with_rotation(Quat::from_rotation_y(i as f32 * 1.37)),
        );
    }
}

/// Animates warm brazier point-light flicker (throttled to ~20 Hz to avoid per-frame light
/// re-extraction churn) and subtle vertical flame breathing. Flame brightness flicker is driven
/// directly inside `brazier_flame.wesl` from `globals.time`, so `BrazierFlameMaterial` stays
/// 100% static after startup!
pub(crate) fn animate_braziers(
    time: Res<Time>,
    mut accum_s: Local<f32>,
    mut lights: Query<(&mut PointLight, &BrazierLight)>,
    mut flames: Query<(&mut Transform, &BrazierFlame)>,
) {
    // Skip redundant light/transform mutations while virtual time is paused (e.g. Settings open).
    let dt = time.delta_secs();
    if dt == 0.0 {
        return;
    }

    *accum_s += dt;
    // Update light intensity & subtle flame height stretch at ~30 Hz (imperceptible vs 144 Hz,
    // eliminates redundant change-detection churn on high-FPS frames).
    if *accum_s < 0.033 {
        return;
    }
    *accum_s = 0.0;

    let t = time.elapsed_secs();
    let flicker_wave = |phase: f32| -> f32 {
        (t * 7.3 + phase).sin() * 0.12
            + (t * 13.7 + phase * 1.7).sin() * 0.07
            + (t * 3.4 + phase * 0.5).cos() * 0.04
    };

    for (mut light, cfg) in &mut lights {
        let next_intensity = cfg.base_intensity * (1.0 + flicker_wave(cfg.phase));
        if (light.intensity - next_intensity).abs() > 1_200.0 {
            light.intensity = next_intensity;
        }
    }
    for (mut tf, flame) in &mut flames {
        let wave = flicker_wave(flame.phase);
        let s = flame.speed_mult;
        let stretch = 1.0 + wave * 0.35 + (t * 5.2 * s + flame.phase).sin() * 0.05;
        let next_scale = Vec3::new(
            flame.base_scale.x,
            flame.base_scale.y * stretch,
            flame.base_scale.z,
        );
        if tf.scale.distance_squared(next_scale) > 1e-4 {
            tf.scale = next_scale;
        }
    }
}
