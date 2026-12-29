use ashbound::animation::{polish_named_standard_material, set_material_emissive_if_changed};
use ashbound::arena::architecture::{
    WORLD_STONE_TILE_M, build_beveled_stone_block_mesh, build_fluted_gothic_pillar_mesh,
    build_gothic_cathedral_spire_mesh, build_gothic_pointed_arch_mesh,
    build_gothic_sarcophagus_mesh, build_inlaid_stone_ring_mesh, build_pillar_capital_collar_mesh,
    build_rubble_cluster_mesh, build_ruined_parapet_wall_mesh, build_weathered_gothic_statue_mesh,
};
use ashbound::arena::batching::{SpatialSectorBatcher, StaticMeshBatcher};
use ashbound::arena::foliage::{
    FoliageWindUniform, build_grass_tuft_mesh, build_hanging_ivy_vine_mesh,
    build_tattered_banner_mesh, build_withered_fern_mesh, make_foliage_card_images,
    make_tattered_banner_images, populate_sanctuary_foliage_and_banners,
};
use ashbound::arena::sky::{
    DUSK_SUN_DIRECTION, HDRI_CUBEMAP_FACE_SIZE, build_cubemap_from_hdri_bytes,
};
use ashbound::arena::vista::{
    build_broken_aqueduct_mesh, build_dead_tree_silhouette_mesh, build_distant_mountain_ring_mesh,
    populate_distant_vista_batch,
};
use ashbound::arena::{
    AmbientParticleUniform, BrazierFlameUniform, FogGateUniform, SanctuaryStoneUniform,
    SlashRibbonUniform, SoftParticleUniform, SunbeamUniform, build_flame_ribbon_cluster_mesh,
    build_soft_card_mesh, build_sunbeam_shaft_mesh, build_tapered_spark_mesh,
    make_carved_basalt_ashlar_images, make_hammered_metal_normal_image,
    make_tileable_noise_atlas_image, make_worn_leather_normal_image, make_woven_cloth_normal_image,
};
use ashbound::ui::{
    EquipmentHudCluster, FlaskCountText, FlaskEmblemBadge, GraphicsQuality, HUD_ICON_SIZE,
    LeftHandSlot, RightHandSlot, build_battleaxe_icon, build_heater_shield_icon, build_prayer_icon,
    compute_boss_hud_layout, spawn_souls_hud,
};
use ashbound::vfx::{
    AMBIENT_ASH_COUNT, BATTLE_DECAL_POOL_CAPACITY, BRAZIER_EMBERS_PER_FIRE, BattleDecalKind,
    BattleDecalUniform, DRIZZLE_STREAK_COUNT, EntityRingPool, GROUND_MIST_CARD_COUNT,
    IMPACT_PUFF_POOL_CAPACITY, build_batched_ambient_ash_mesh, build_batched_brazier_embers_mesh,
    build_batched_drizzle_mesh, build_batched_ground_mist_mesh,
};
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;
use bevy::render::render_resource::{TextureFormat, TextureViewDimension};

fn extract_positions(mesh: &Mesh) -> &[[f32; 3]] {
    match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(v)) => v,
        other => panic!("Expected Float32x3 positions, got {other:?}"),
    }
}

fn extract_uvs(mesh: &Mesh) -> &[[f32; 2]] {
    match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(VertexAttributeValues::Float32x2(v)) => v,
        other => panic!("Expected Float32x2 UVs, got {other:?}"),
    }
}

#[test]
fn dusk_sun_angle_and_hdri_cubemap_resolution_match_spec() {
    let dir = DUSK_SUN_DIRECTION.normalize();
    let elev_deg = dir.y.asin().to_degrees();
    assert!(
        (34.0..=42.0).contains(&elev_deg),
        "Expected the sun at the sky's bright break, 34..42 deg up, got {elev_deg:.2}"
    );
    assert!(
        dir.z < -0.5,
        "Dusk sun must sit behind the North Cathedral Apse (-Z), got z={}",
        dir.z
    );
    assert!(
        HDRI_CUBEMAP_FACE_SIZE >= 512 && HDRI_CUBEMAP_FACE_SIZE.is_power_of_two(),
        "HDRI cubemap face size must be power-of-two >= 512, got {HDRI_CUBEMAP_FACE_SIZE}"
    );
}

#[test]
fn beveled_stone_block_maintains_world_space_uv_density_and_tangents() {
    let size = Vec3::new(5.0, 2.5, 1.25);
    let mesh = build_beveled_stone_block_mesh(size, 0.08, WORLD_STONE_TILE_M);
    let positions = extract_positions(&mesh);
    let uvs = extract_uvs(&mesh);

    assert!(
        positions.len() >= 100,
        "Beveled block should have chamfered faces"
    );
    assert_eq!(positions.len(), uvs.len());
    assert!(
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some(),
        "Beveled block must have normals"
    );
    assert!(
        mesh.attribute(Mesh::ATTRIBUTE_TANGENT).is_some(),
        "Beveled block must have generated MikkTSpace tangents"
    );

    // Check UV span along the 5.0m X axis matches ~5.0 / 2.5 = 2.0 tiles (zero aspect stretching)
    let (mut min_u, mut max_u) = (f32::MAX, f32::MIN);
    for uv in uvs {
        min_u = min_u.min(uv[0]);
        max_u = max_u.max(uv[0]);
    }
    let u_span = max_u - min_u;
    let expected_u_span = size.x / WORLD_STONE_TILE_M;
    assert!(
        (u_span - expected_u_span).abs() < 0.15,
        "Expected world-scale U span ~{expected_u_span:.2}, got {u_span:.2}"
    );
}

#[test]
fn gothic_architecture_builders_produce_grounded_tangented_geometry() {
    let spire = build_gothic_cathedral_spire_mesh(5.2, 24.0, 15.0, WORLD_STONE_TILE_M);
    let spire_pos = extract_positions(&spire);
    let min_y = spire_pos.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_y = spire_pos
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        min_y <= -15.0,
        "Distant cathedral spire must extend deep underground to avoid floating, min_y={min_y}"
    );
    assert!(
        max_y >= 35.0,
        "Distant cathedral spire should rise high into dusk horizon, max_y={max_y}"
    );
    assert!(spire.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());

    let ruined = build_ruined_parapet_wall_mesh(5.8, 1.68, 1.05, 1, WORLD_STONE_TILE_M);
    assert!(extract_positions(&ruined).len() > 200);
    assert!(ruined.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());

    let rubble = build_rubble_cluster_mesh(2, WORLD_STONE_TILE_M);
    assert!(extract_positions(&rubble).len() > 200);
    assert!(rubble.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());

    let pillar = build_fluted_gothic_pillar_mesh(1.15, 7.5);
    let p_uvs = extract_uvs(&pillar);
    let max_v = p_uvs.iter().map(|uv| uv[1]).fold(0.0_f32, f32::max);
    assert!(
        (max_v - (7.5 / WORLD_STONE_TILE_M)).abs() < 0.05,
        "Pillar V coordinate should match height / WORLD_STONE_TILE_M, got {max_v}"
    );

    let arch = build_gothic_pointed_arch_mesh(2.35, 3.2, 0.85, 1.35);
    assert!(arch.attribute(Mesh::ATTRIBUTE_TANGENT).is_some());
}

#[test]
fn custom_vfx_meshes_and_shader_uniform_defaults_are_valid() {
    let flame_mesh = build_flame_ribbon_cluster_mesh(0.56, 1.38);
    assert_eq!(extract_positions(&flame_mesh).len(), 12); // 3 crossed quads
    let spark_mesh = build_tapered_spark_mesh(0.026, 0.28);
    assert_eq!(extract_positions(&spark_mesh).len(), 6); // tapered diamond streak
    let card_mesh = build_soft_card_mesh(1.0, 1.0);
    assert_eq!(extract_positions(&card_mesh).len(), 4);

    let floor_u = SanctuaryStoneUniform::floor_default();
    assert!(floor_u.flags_and_macro.x > 0.2, "Macro anti-tiling active");
    assert!(floor_u.flags_and_macro.y > 0.5, "Floor puddles active");
    assert!(floor_u.puddle_params.y <= 0.25, "Wet puddle roughness");

    let pillar_u = SanctuaryStoneUniform::pillar_default();
    assert_eq!(
        pillar_u.flags_and_macro.y, 0.0,
        "No puddles on vertical pillars"
    );
    assert!(
        pillar_u.flags_and_macro.z >= 1.2,
        "Base grime height active"
    );

    let flame_u = BrazierFlameUniform::for_phase(1.5);
    assert!(flame_u.color_core.x > flame_u.color_mid.x);
    assert!(flame_u.color_mid.x > flame_u.color_tip.x);

    let gate_u = FogGateUniform::default();
    assert!(gate_u.base_color.w > 0.5 && gate_u.params.z >= 1.5);

    let p1 = SlashRibbonUniform::boss_phase1();
    let p2 = SlashRibbonUniform::boss_phase2();
    assert!(
        p2.edge_color.x > p1.edge_color.x,
        "Phase 2 slash burns hotter"
    );

    let mist = SoftParticleUniform::ground_mist(0.0);
    assert!(mist.color.w > 0.0 && mist.color.w < 0.25);

    let (albedo, normal, orm) = make_carved_basalt_ashlar_images();
    assert!(albedo.texture_descriptor.mip_level_count > 1);
    assert!(normal.texture_descriptor.mip_level_count > 1);
    assert!(orm.texture_descriptor.mip_level_count > 1);
}

#[test]
fn character_pbr_polish_enforces_metal_vs_cloth_material_contrast() {
    let mut plate = StandardMaterial::default();
    let mut cloth = StandardMaterial::default();
    let mut vaelor_iron = StandardMaterial::default();
    let mut vaelor_cloak = StandardMaterial::default();

    assert!(polish_named_standard_material(
        "PaladinArmorPlate",
        &mut plate
    ));
    assert!(polish_named_standard_material(
        "PaladinClothIvory",
        &mut cloth
    ));
    assert!(polish_named_standard_material(
        "VaelorArmorIron",
        &mut vaelor_iron
    ));
    assert!(polish_named_standard_material(
        "VaelorTatteredCloak",
        &mut vaelor_cloak
    ));

    assert!(plate.metallic >= 0.85 && plate.clearcoat == 0.0);
    assert!(plate.perceptual_roughness >= 0.75);
    assert!(cloth.metallic == 0.0 && cloth.perceptual_roughness >= 0.88);
    assert!(vaelor_iron.metallic >= 0.85 && vaelor_iron.clearcoat == 0.0);
    assert!(vaelor_cloak.metallic == 0.0 && vaelor_cloak.perceptual_roughness >= 0.90);
}

#[test]
fn graphics_quality_presets_scale_ssr_puddles_and_dynamic_lights_cleanly() {
    assert!(!GraphicsQuality::Low.deferred_enabled());
    assert!(!GraphicsQuality::Low.ssr_enabled());
    assert!(GraphicsQuality::Low.ssr_settings().is_none());
    assert_eq!(GraphicsQuality::Low.puddle_strength(), 0.0);
    assert!(!GraphicsQuality::Low.boss_sword_light_enabled());
    assert!(!GraphicsQuality::Low.boss_sword_light_shadows());
    assert_eq!(GraphicsQuality::Low.max_shadowed_braziers(), 0);
    assert!(GraphicsQuality::Low.shadow_map_size().is_power_of_two());

    assert!(!GraphicsQuality::Medium.deferred_enabled());
    assert!(!GraphicsQuality::Medium.ssr_enabled());
    assert!(GraphicsQuality::Medium.ssr_settings().is_none());
    assert!(GraphicsQuality::Medium.puddle_strength() > 0.5);
    assert!(GraphicsQuality::Medium.boss_sword_light_enabled());
    assert!(!GraphicsQuality::Medium.boss_sword_light_shadows());
    assert_eq!(GraphicsQuality::Medium.max_shadowed_braziers(), 0);
    assert!(GraphicsQuality::Medium.shadow_map_size().is_power_of_two());

    // High runs lean Deferred + 512px baked HDR IBL without full-4K SSR, with shadowed braziers.
    assert!(GraphicsQuality::High.deferred_enabled());
    assert!(!GraphicsQuality::High.ssr_enabled());
    assert!(GraphicsQuality::High.ssr_settings().is_none());
    assert!(GraphicsQuality::High.boss_sword_light_enabled());
    assert!(!GraphicsQuality::High.boss_sword_light_shadows());
    assert_eq!(GraphicsQuality::High.max_shadowed_braziers(), 6);
    assert_eq!(GraphicsQuality::High.directional_cascade_count(), 3);
    assert!(GraphicsQuality::High.directional_shadow_max_distance() <= 40.0);
    assert!(GraphicsQuality::High.shadow_map_size().is_power_of_two());

    // Ultra enables Deferred + lean SSR and shadows every brazier.
    assert!(GraphicsQuality::Ultra.deferred_enabled());
    assert!(GraphicsQuality::Ultra.ssr_enabled());
    let ultra_ssr = GraphicsQuality::Ultra
        .ssr_settings()
        .expect("Ultra enables SSR");
    assert!(ultra_ssr.linear_steps >= 8 && ultra_ssr.linear_steps <= 16);
    assert!(GraphicsQuality::Ultra.boss_sword_light_enabled());
    assert!(!GraphicsQuality::Ultra.boss_sword_light_shadows());
    assert_eq!(GraphicsQuality::Ultra.max_shadowed_braziers(), 6);
    assert_eq!(GraphicsQuality::Ultra.point_shadow_map_size(), 512);
    assert!(GraphicsQuality::Ultra.shadow_map_size().is_power_of_two());
}

#[test]
fn static_mesh_batcher_merges_transforms_normals_tangents_and_mirrored_winding() {
    let empty = StaticMeshBatcher::new();
    assert!(empty.is_empty());
    assert_eq!(extract_positions(&empty.build()).len(), 0);

    let non_tri = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default());
    let mut reject_batch = StaticMeshBatcher::new();
    assert!(!reject_batch.push_mesh(&non_tri, Transform::IDENTITY));
    assert!(reject_batch.is_empty());

    let block = build_beveled_stone_block_mesh(Vec3::new(2.0, 1.0, 1.0), 0.05, WORLD_STONE_TILE_M);
    let base_verts = extract_positions(&block).len();
    let base_tris = match block.indices() {
        Some(Indices::U32(i)) => i.len() / 3,
        Some(Indices::U16(i)) => i.len() / 3,
        None => base_verts / 3,
    };

    let mut batcher = StaticMeshBatcher::new();
    assert!(batcher.push_mesh(&block, Transform::from_xyz(10.0, 2.0, -4.0)));
    assert!(batcher.push_mesh(
        &block,
        Transform::from_xyz(-5.0, 0.0, 3.0).with_scale(Vec3::new(-1.0, 1.0, 1.0)),
    ));
    assert_eq!(batcher.instance_count(), 2);
    assert_eq!(batcher.vertex_count(), base_verts * 2);
    assert_eq!(batcher.triangle_count(), base_tris * 2);

    let merged = batcher.build();
    let positions = extract_positions(&merged);
    assert_eq!(positions.len(), base_verts * 2);
    assert!(merged.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
    assert!(merged.attribute(Mesh::ATTRIBUTE_UV_0).is_some());

    // First instance vertices should be translated around X = +10.0; second around X = -5.0.
    let first_avg_x: f32 =
        positions[..base_verts].iter().map(|p| p[0]).sum::<f32>() / base_verts as f32;
    let second_avg_x: f32 =
        positions[base_verts..].iter().map(|p| p[0]).sum::<f32>() / base_verts as f32;
    assert!((first_avg_x - 10.0).abs() < 0.05);
    assert!((second_avg_x + 5.0).abs() < 0.05);

    // Mirrored instance must flip tangent handedness sign compared to the unmirrored instance.
    let Some(VertexAttributeValues::Float32x4(tangents)) =
        merged.attribute(Mesh::ATTRIBUTE_TANGENT)
    else {
        panic!("Expected Float32x4 tangents on batched mesh");
    };
    assert_eq!(tangents.len(), base_verts * 2);
    assert!(
        (tangents[0][3] + tangents[base_verts][3]).abs() < 1e-4,
        "Expected mirrored instance to invert tangent handedness: {} vs {}",
        tangents[0][3],
        tangents[base_verts][3]
    );
}

#[test]
fn vfx_entity_ring_pool_recycles_free_slots_and_steals_oldest_when_saturated() {
    let mut empty = EntityRingPool::with_capacity(0);
    assert!(empty.is_empty());
    assert_eq!(empty.acquire(|_| true), None);

    let mut world = World::new();
    let e0 = world.spawn_empty().id();
    let e1 = world.spawn_empty().id();
    let e2 = world.spawn_empty().id();

    let mut pool = EntityRingPool::with_capacity(3);
    pool.push(e0);
    pool.push(e1);
    pool.push(e2);
    assert_eq!(pool.len(), 3);

    // Round-robin free acquisition
    let mut active = [false; 3];
    let idx_of = |e: Entity| {
        if e == e0 {
            0
        } else if e == e1 {
            1
        } else {
            2
        }
    };

    let a0 = pool.acquire(|e| !active[idx_of(e)]).unwrap();
    active[idx_of(a0)] = true;
    let a1 = pool.acquire(|e| !active[idx_of(e)]).unwrap();
    active[idx_of(a1)] = true;
    assert_eq!((a0, a1), (e0, e1));

    // Free e0 while e1 stays active; next free slot is e2, then e0 is recycled before stealing e1.
    active[0] = false;
    let a2 = pool.acquire(|e| !active[idx_of(e)]).unwrap();
    active[idx_of(a2)] = true;
    assert_eq!(a2, e2);

    let a3 = pool.acquire(|e| !active[idx_of(e)]).unwrap();
    active[idx_of(a3)] = true;
    assert_eq!(a3, e0);

    // All slots saturated -> steals in deterministic ring order starting from cursor (e1).
    let stolen = pool.acquire(|e| !active[idx_of(e)]).unwrap();
    assert_eq!(stolen, e1);
}

#[test]
fn hdri_cubemap_builder_generates_six_layer_rgba32f_cube_and_rejects_invalid_input() {
    assert!(build_cubemap_from_hdri_bytes(0, 2, &[], 8).is_none());
    assert!(build_cubemap_from_hdri_bytes(4, 2, &[0u8; 16], 8).is_none());
    assert!(build_cubemap_from_hdri_bytes(4, 2, &[0u8; 4 * 2 * 16], 0).is_none());

    let width = 4;
    let height = 2;
    let mut hdri_bytes = Vec::with_capacity(width * height * 16);
    for _ in 0..(width * height) {
        for c in [0.4_f32, 0.35, 0.55, 1.0] {
            hdri_bytes.extend_from_slice(&c.to_le_bytes());
        }
    }

    let face_size = 8;
    let img = build_cubemap_from_hdri_bytes(width, height, &hdri_bytes, face_size)
        .expect("Valid HDRI buffer must produce a 6-face cubemap");
    assert_eq!(img.texture_descriptor.size.width, face_size);
    assert_eq!(img.texture_descriptor.size.height, face_size);
    assert_eq!(img.texture_descriptor.size.depth_or_array_layers, 6);
    assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba32Float);
    assert_eq!(
        img.texture_view_descriptor
            .as_ref()
            .and_then(|d| d.dimension),
        Some(TextureViewDimension::Cube)
    );
    let data = img
        .data
        .as_ref()
        .expect("Cubemap image must contain pixel bytes");
    assert_eq!(
        data.len(),
        (face_size as usize) * (face_size as usize) * 6 * 16
    );
    for chunk in data.as_chunks::<4>().0 {
        let val = f32::from_le_bytes(*chunk);
        assert!(
            val.is_finite() && val >= 0.0,
            "Non-finite/negative cubemap pixel: {val}"
        );
    }
}

#[test]
fn emissive_change_guard_skips_redundant_asset_modified_events() {
    let mut materials = Assets::<StandardMaterial>::default();
    let initial = LinearRgba::rgb(1.0, 0.4, 0.1);
    let handle = materials.add(StandardMaterial {
        emissive: initial,
        ..default()
    });

    // Setting an identical emissive must return false and avoid get_mut.
    assert!(!set_material_emissive_if_changed(
        &mut materials,
        &handle,
        initial,
    ));
    assert_eq!(materials.get(&handle).unwrap().emissive, initial);

    // Missing handle returns false safely.
    assert!(!set_material_emissive_if_changed(
        &mut materials,
        &Handle::default(),
        LinearRgba::WHITE,
    ));

    // Setting a genuinely different emissive must return true and update the material.
    let updated = LinearRgba::rgb(3.2, 0.9, 0.25);
    assert!(set_material_emissive_if_changed(
        &mut materials,
        &handle,
        updated,
    ));
    assert_eq!(materials.get(&handle).unwrap().emissive, updated);

    // Repeating the updated value is again a no-op.
    assert!(!set_material_emissive_if_changed(
        &mut materials,
        &handle,
        updated,
    ));
}

#[test]
fn procedural_hud_equipment_icons_generate_valid_rgba8_images() {
    const {
        assert!(
            HUD_ICON_SIZE >= 192,
            "Procedural HUD equipment icons must render at high resolution (>= 192px) for 3x slots"
        );
    }
    let shield = build_heater_shield_icon();
    let prayer_full = build_prayer_icon(true);
    let prayer_empty = build_prayer_icon(false);
    let axe = build_battleaxe_icon();

    let expected_bytes = (HUD_ICON_SIZE as usize) * (HUD_ICON_SIZE as usize) * 4;
    for (name, img) in [
        ("heater_shield", &shield),
        ("prayer_filled", &prayer_full),
        ("prayer_empty", &prayer_empty),
        ("battleaxe", &axe),
    ] {
        assert_eq!(img.texture_descriptor.size.width, HUD_ICON_SIZE, "{name}");
        assert_eq!(img.texture_descriptor.size.height, HUD_ICON_SIZE, "{name}");
        assert_eq!(
            img.texture_descriptor.format,
            TextureFormat::Rgba8UnormSrgb,
            "{name} must be sRGB RGBA8"
        );
        let bytes = img.data.as_ref().expect("HUD icon must have pixel data");
        assert_eq!(bytes.len(), expected_bytes, "{name} byte size mismatch");

        let opaque_pixels = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] >= 200)
            .count();
        let transparent_pixels = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[3] <= 10)
            .count();
        assert!(
            opaque_pixels > 400,
            "{name} must contain a recognizable opaque icon silhouette (got {opaque_pixels})"
        );
        assert!(
            transparent_pixels > 200,
            "{name} must have clean transparent margins around the icon (got {transparent_pixels})"
        );
    }

    // Filled Prayer icon must be noticeably brighter/warmer (ivory-gold sanctuary glow) than empty icon
    let warm_energy = |img: &Image| -> u64 {
        img.data
            .as_ref()
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| (px[0] as u64) * (px[3] as u64) / 255)
            .sum()
    };
    let full_warm = warm_energy(&prayer_full);
    let empty_warm = warm_energy(&prayer_empty);
    assert!(
        full_warm > empty_warm * 2,
        "Filled Prayer icon must glow substantially warmer than empty icon ({full_warm} vs {empty_warm})"
    );
    assert_ne!(
        prayer_full.data, prayer_empty.data,
        "Filled and empty Prayer icons must be visually distinct"
    );
}

#[test]
fn enlarged_equipment_hud_spawns_at_3x_without_keybind_badges_and_avoids_boss_overlap() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    app.init_resource::<Assets<Image>>();
    app.add_systems(Startup, spawn_souls_hud);
    app.update();

    let world = app.world_mut();

    // 1. Verify EquipmentHudCluster has NO visible outer backdrop (transparent/default BackgroundColor & BorderColor, no BoxShadow)
    let cluster_ent = world
        .query_filtered::<Entity, With<EquipmentHudCluster>>()
        .single(world)
        .expect("EquipmentHudCluster must spawn");
    assert!(
        world
            .get::<BackgroundColor>(cluster_ent)
            .is_none_or(|bg| bg.0.alpha() == 0.0),
        "EquipmentHudCluster must not have a visible outer backdrop BackgroundColor"
    );
    assert!(
        world
            .get::<BorderColor>(cluster_ent)
            .is_none_or(|b| b.top.alpha() == 0.0
                && b.bottom.alpha() == 0.0
                && b.left.alpha() == 0.0
                && b.right.alpha() == 0.0),
        "EquipmentHudCluster must not have a visible outer backdrop BorderColor"
    );
    assert!(
        world.get::<BoxShadow>(cluster_ent).is_none(),
        "EquipmentHudCluster must not have an outer backdrop BoxShadow"
    );

    // 2. Verify LeftHandSlot and RightHandSlot have identical dimensions, and FlaskEmblemBadge is strictly larger
    let left_dims = {
        let n = world
            .query_filtered::<&Node, With<LeftHandSlot>>()
            .single(world)
            .expect("LeftHandSlot must spawn");
        (n.width, n.height)
    };
    let right_dims = {
        let n = world
            .query_filtered::<&Node, With<RightHandSlot>>()
            .single(world)
            .expect("RightHandSlot must spawn");
        (n.width, n.height)
    };
    let flask_dims = {
        let n = world
            .query_filtered::<&Node, With<FlaskEmblemBadge>>()
            .single(world)
            .expect("FlaskEmblemBadge must spawn");
        (n.width, n.height)
    };

    assert_eq!(left_dims, (Val::Px(172.0), Val::Px(196.0)));
    assert_eq!(
        left_dims, right_dims,
        "Left and right equipment slots must be identical size"
    );
    assert_eq!(flask_dims, (Val::Px(232.0), Val::Px(264.0)));

    // Also verify child icon ImageNodes: left & right equipment icons match and flask icon is larger
    let mut icon_sizes: std::collections::HashMap<String, (Val, Val)> =
        std::collections::HashMap::new();
    let mut icon_stack = vec![cluster_ent];
    while let Some(e) = icon_stack.pop() {
        if world.get::<ImageNode>(e).is_some()
            && let (Some(name), Some(node)) = (world.get::<Name>(e), world.get::<Node>(e))
        {
            icon_sizes.insert(name.as_str().to_string(), (node.width, node.height));
        }
        if let Some(children) = world.get::<Children>(e) {
            icon_stack.extend(children.iter());
        }
    }
    let shield_icon = icon_sizes["LeftHandShieldIcon"];
    let axe_icon = icon_sizes["RightHandBattleaxeIcon"];
    let prayer_icon = icon_sizes["PrayerIcon"];
    assert_eq!(
        shield_icon, axe_icon,
        "Equipment icons must be identical sizes"
    );
    assert_eq!(shield_icon, (Val::Px(134.0), Val::Px(134.0)));
    assert_eq!(prayer_icon, (Val::Px(188.0), Val::Px(188.0)));

    // 3. Verify EquipmentHudCluster contains ONLY the Estus charge counter text (no [F]/[R]/[LMB] keybind badges!)
    let mut stack = vec![cluster_ent];
    let mut text_entities = Vec::new();
    while let Some(e) = stack.pop() {
        if let Some(txt) = world.get::<Text>(e) {
            let is_count = world.get::<FlaskCountText>(e).is_some();
            let font_size = match world.get::<TextFont>(e).map(|f| f.font_size) {
                Some(FontSize::Px(px)) => px,
                _ => 0.0,
            };
            text_entities.push((txt.0.clone(), is_count, font_size));
        }
        if let Some(children) = world.get::<Children>(e) {
            stack.extend(children.iter());
        }
    }
    assert_eq!(
        text_entities.len(),
        1,
        "EquipmentHudCluster must contain only FlaskCountText and zero keybind badges, found: {text_entities:?}"
    );
    assert_eq!(text_entities[0].0, "5");
    assert!(text_entities[0].1, "Only text node must be FlaskCountText");
    assert!(
        text_entities[0].2 >= 40.0,
        "FlaskCountText font must scale cleanly to >= 40px at 3x size, got {}",
        text_entities[0].2
    );

    // 4. Verify BossHealthHud never overlaps EquipmentHudCluster or ControlsLegend across 720p..4K
    for &win_w in &[1280.0_f32, 1600.0, 1920.0, 2560.0, 3840.0] {
        for &hud_scale in &[0.60_f32, 1.0, 1.30] {
            let (boss_left, boss_w, bottom_px) = compute_boss_hud_layout(win_w, hud_scale);
            let boss_vis_left = boss_left + boss_w * 0.5 * (1.0 - hud_scale);
            let boss_vis_right = boss_left + boss_w * 0.5 * (1.0 + hud_scale);
            let cluster_vis_left = win_w - 24.0 - 608.0 * hud_scale;
            assert!(
                boss_vis_left >= 20.0,
                "BossHealthHud clips left edge at w={win_w}, scale={hud_scale}: left={boss_vis_left}"
            );
            assert!(
                boss_vis_right <= cluster_vis_left - 16.0,
                "BossHealthHud overlaps EquipmentHudCluster at w={win_w}, scale={hud_scale}: {boss_vis_right} vs {cluster_vis_left}"
            );
            assert!(
                bottom_px >= 10.0 + 24.0 * hud_scale,
                "BossHealthHud/EquipmentCluster must clear bottom-left ControlsLegend"
            );
        }
    }
}

fn assert_valid_mesh_geometry(mesh: &Mesh, label: &str) {
    let positions = extract_positions(mesh);
    assert!(
        positions.len() >= 3,
        "{label} must contain vertices (got {})",
        positions.len()
    );
    for p in positions {
        assert!(
            p[0].is_finite() && p[1].is_finite() && p[2].is_finite(),
            "{label} has non-finite vertex position: {p:?}"
        );
    }
    assert!(
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some(),
        "{label} must have normals"
    );
    assert!(
        mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some(),
        "{label} must have UVs"
    );
    let tri_count = match mesh.indices() {
        Some(Indices::U32(i)) => i.len() / 3,
        Some(Indices::U16(i)) => i.len() / 3,
        None => positions.len() / 3,
    };
    assert!(tri_count > 0, "{label} must have non-zero triangles");
}

#[test]
fn distant_vista_builders_produce_grounded_finite_horizon_silhouettes() {
    let mountains = build_distant_mountain_ring_mesh(74.0, 118.0, 64);
    assert_valid_mesh_geometry(&mountains, "distant_mountain_ring");
    let min_y = extract_positions(&mountains)
        .iter()
        .map(|p| p[1])
        .fold(f32::INFINITY, f32::min);
    let max_y = extract_positions(&mountains)
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        min_y <= -20.0,
        "Mountain skirt must ground deep below horizon"
    );
    assert!(
        max_y >= 18.0,
        "Mountain crags must rise visibly into skyline"
    );

    let aqueduct = build_broken_aqueduct_mesh(5, WORLD_STONE_TILE_M);
    assert_valid_mesh_geometry(&aqueduct, "broken_aqueduct");

    let tree = build_dead_tree_silhouette_mesh(9.0, 1);
    assert_valid_mesh_geometry(&tree, "dead_tree_silhouette");

    let mut vista_batch = StaticMeshBatcher::new();
    populate_distant_vista_batch(&mut vista_batch);
    assert!(
        vista_batch.instance_count() >= 20,
        "Distant vista batch must merge mountains, aqueducts, spires, and dead trees"
    );
    assert_valid_mesh_geometry(&vista_batch.build(), "merged_distant_vista");
}

#[test]
fn foliage_banners_and_storytelling_props_stay_valid_and_clear_inner_arena() {
    for (label, mesh) in [
        ("grass_tuft", build_grass_tuft_mesh(0.45, 0.55, 4, 1)),
        ("withered_fern", build_withered_fern_mesh(0.65, 0.50, 7, 2)),
        ("hanging_ivy", build_hanging_ivy_vine_mesh(0.8, 2.5, 3)),
        ("tattered_banner", build_tattered_banner_mesh(1.1, 3.8)),
        (
            "inlaid_stone_ring",
            build_inlaid_stone_ring_mesh(6.0, 6.45, 0.024, 48, WORLD_STONE_TILE_M),
        ),
        (
            "gothic_sarcophagus",
            build_gothic_sarcophagus_mesh(WORLD_STONE_TILE_M),
        ),
        (
            "weathered_statue",
            build_weathered_gothic_statue_mesh(WORLD_STONE_TILE_M),
        ),
        (
            "pillar_capital",
            build_pillar_capital_collar_mesh(1.15, WORLD_STONE_TILE_M),
        ),
        ("sunbeam_shaft", build_sunbeam_shaft_mesh(1.4, 3.2, 20.0)),
    ] {
        assert_valid_mesh_geometry(&mesh, label);
    }

    let (foliage_diff, foliage_norm) = make_foliage_card_images();
    assert!(foliage_diff.texture_descriptor.mip_level_count > 1);
    assert!(foliage_norm.texture_descriptor.mip_level_count > 1);
    let (banner_diff, banner_norm) = make_tattered_banner_images();
    assert!(banner_diff.texture_descriptor.mip_level_count > 1);
    assert!(banner_norm.texture_descriptor.mip_level_count > 1);

    for (name, img) in [
        ("hammered_metal_normal", make_hammered_metal_normal_image()),
        ("woven_cloth_normal", make_woven_cloth_normal_image()),
        ("worn_leather_normal", make_worn_leather_normal_image()),
    ] {
        assert!(
            img.texture_descriptor.mip_level_count > 1,
            "{name} must include a full mipmap chain"
        );
    }

    let mut primary = StaticMeshBatcher::new();
    let mut dense = StaticMeshBatcher::new();
    let mut banners = StaticMeshBatcher::new();
    let mut iron = StaticMeshBatcher::new();
    populate_sanctuary_foliage_and_banners(&[], &mut primary, &mut dense, &mut banners, &mut iron);
    assert!(primary.instance_count() > 40);
    assert!(dense.instance_count() > 20);
    assert!(banners.instance_count() >= 6);

    let primary_mesh = primary.build();
    assert_valid_mesh_geometry(&primary_mesh, "foliage_primary_batch");
    // Ensure inner playable duel circle (r < 12.5m) stays completely obstruction-free
    let min_foliage_r = extract_positions(&primary_mesh)
        .iter()
        .map(|p| Vec2::new(p[0], p[2]).length())
        .fold(f32::INFINITY, f32::min);
    assert!(
        min_foliage_r >= 12.5,
        "Foliage must stay outside the inner combat floor (min_r={min_foliage_r:.2})"
    );
}

#[test]
fn new_shader_uniforms_decal_pool_and_all_four_quality_tiers_scale_monotonically() {
    let foliage_u = FoliageWindUniform::foliage_default();
    let banner_u = FoliageWindUniform::banner_default();
    assert!(foliage_u.wind_params.x > 0.0 && foliage_u.sun_dir_and_mode.w < 0.5);
    assert!(banner_u.wind_params.x > foliage_u.wind_params.x && banner_u.sun_dir_and_mode.w > 0.5);

    let sunbeam_u = SunbeamUniform::default();
    // Low golden sun: the beams are warm, but stay paler than fire.
    let beam = sunbeam_u.color;
    assert!(beam.w > 0.0 && beam.x > beam.y && beam.y > beam.z && beam.z > 0.4 * beam.x);

    let floor_u = SanctuaryStoneUniform::floor_default();
    assert!(
        floor_u.detail_and_ripples.x > 0.5,
        "Floor puddle ripples active"
    );
    assert!(
        floor_u.detail_and_ripples.y > 0.4,
        "Close micro-normals active"
    );
    assert!(
        floor_u.detail_and_ripples.z > 0.5,
        "Analytic contact AO active"
    );

    let crack = BattleDecalUniform::for_kind(BattleDecalKind::SlamCrack, 1.0);
    let scorch = BattleDecalUniform::for_kind(BattleDecalKind::EmberScorch, 2.0);
    let blood = BattleDecalUniform::for_kind(BattleDecalKind::BloodSplatter, 3.0);
    assert_eq!(crack.params.x, 0.0);
    assert_eq!(scorch.params.x, 1.0);
    assert_eq!(blood.params.x, 2.0);
    assert!(
        scorch.color_secondary.x > 3.0,
        "Scorch ember veins glow in HDR"
    );
    const {
        assert!(BATTLE_DECAL_POOL_CAPACITY >= 48);
        assert!(IMPACT_PUFF_POOL_CAPACITY >= 24);
    }

    // Verify monotonic scaling across Low -> Medium -> High -> Ultra
    assert_eq!(GraphicsQuality::Low.puddle_ripple_strength(), 0.0);
    assert_eq!(GraphicsQuality::Low.micro_normal_strength(), 0.0);
    assert_eq!(GraphicsQuality::Low.sunbeam_intensity_scale(), 0.0);
    assert_eq!(GraphicsQuality::Low.foliage_max_tier(), None);
    assert_eq!(GraphicsQuality::Low.max_battle_decals(), 0);
    assert_eq!(GraphicsQuality::Low.anisotropy_clamp(), 1);

    assert_eq!(GraphicsQuality::Medium.puddle_ripple_strength(), 0.0);
    assert!(GraphicsQuality::Medium.sunbeam_intensity_scale() > 0.0);
    assert_eq!(GraphicsQuality::Medium.foliage_max_tier(), Some(0));
    assert_eq!(GraphicsQuality::Medium.max_battle_decals(), 24);
    assert_eq!(GraphicsQuality::Medium.anisotropy_clamp(), 4);

    assert!(
        GraphicsQuality::High.puddle_ripple_strength()
            > GraphicsQuality::Medium.puddle_ripple_strength()
    );
    assert_eq!(GraphicsQuality::High.foliage_max_tier(), Some(1));
    assert_eq!(GraphicsQuality::High.max_battle_decals(), 36);
    assert_eq!(GraphicsQuality::High.anisotropy_clamp(), 8);

    assert!(
        GraphicsQuality::Ultra.puddle_ripple_strength()
            >= GraphicsQuality::High.puddle_ripple_strength()
    );
    assert!(
        GraphicsQuality::Ultra.sunbeam_intensity_scale()
            > GraphicsQuality::High.sunbeam_intensity_scale()
    );
    assert_eq!(
        GraphicsQuality::Ultra.max_battle_decals(),
        BATTLE_DECAL_POOL_CAPACITY
    );
    assert_eq!(GraphicsQuality::Ultra.anisotropy_clamp(), 8);
}

#[test]
fn spatial_sector_batcher_partitions_props_into_four_cullable_quadrants() {
    let block = build_beveled_stone_block_mesh(Vec3::new(1.5, 2.0, 1.5), 0.06, WORLD_STONE_TILE_M);
    let mut sector_batcher = SpatialSectorBatcher::new();
    sector_batcher.push_mesh(&block, Transform::from_xyz(8.0, 0.0, -8.0)); // NE
    sector_batcher.push_mesh(&block, Transform::from_xyz(-8.0, 0.0, -8.0)); // NW
    sector_batcher.push_mesh(&block, Transform::from_xyz(8.0, 0.0, 8.0)); // SE
    sector_batcher.push_mesh(&block, Transform::from_xyz(-8.0, 0.0, 8.0)); // SW

    assert_eq!(sector_batcher.instance_count(), 4);
    assert_eq!(sector_batcher.non_empty_sector_count(), 4);
    let built = sector_batcher.build_sectors();
    assert_eq!(built.len(), 4);
    let names: Vec<&str> = built.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, vec!["NE", "NW", "SE", "SW"]);
    for (label, mesh) in &built {
        assert_valid_mesh_geometry(mesh, label);
    }
}

#[test]
fn prebaked_noise_atlas_and_batched_gpu_ambient_weather_meshes_are_valid() {
    let atlas = make_tileable_noise_atlas_image();
    assert_eq!(atlas.texture_descriptor.size.width, 256);
    assert_eq!(atlas.texture_descriptor.size.height, 256);
    assert_eq!(atlas.texture_descriptor.format, TextureFormat::Rgba8Unorm);
    assert!(
        atlas.texture_descriptor.mip_level_count > 1,
        "Shared noise atlas must include full mipmaps"
    );

    let ash = build_batched_ambient_ash_mesh();
    let embers = build_batched_brazier_embers_mesh();
    let mist = build_batched_ground_mist_mesh();
    let drizzle = build_batched_drizzle_mesh();

    assert_eq!(extract_positions(&ash).len(), AMBIENT_ASH_COUNT * 4);
    assert_eq!(
        extract_positions(&embers).len(),
        6 * BRAZIER_EMBERS_PER_FIRE * 4
    );
    assert_eq!(extract_positions(&mist).len(), GROUND_MIST_CARD_COUNT * 4);
    assert_eq!(extract_positions(&drizzle).len(), DRIZZLE_STREAK_COUNT * 4);

    for (label, mesh) in [
        ("batched_ash", &ash),
        ("batched_embers", &embers),
        ("batched_mist", &mist),
        ("batched_drizzle", &drizzle),
    ] {
        assert_valid_mesh_geometry(mesh, label);
        assert!(
            mesh.attribute(Mesh::ATTRIBUTE_UV_1).is_some(),
            "{label} must pack quad half-sizes in UV_1"
        );
        assert!(
            mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_some(),
            "{label} must pack tier/kinematic metadata in COLOR"
        );
    }

    assert_eq!(AmbientParticleUniform::ash_batch(2.0).params.x, 0.0);
    assert_eq!(AmbientParticleUniform::ember_batch(2.0).params.x, 1.0);
    assert_eq!(AmbientParticleUniform::drizzle_batch(2.0).params.x, 2.0);
    assert_eq!(AmbientParticleUniform::ground_mist_batch(1.0).params.x, 3.0);
}
