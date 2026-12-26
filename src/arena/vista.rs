use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::*;

use crate::arena::architecture::{
    WORLD_STONE_TILE_M, build_beveled_stone_block_mesh, build_gothic_cathedral_spire_mesh,
    build_gothic_pointed_arch_mesh, with_tangents,
};
use crate::arena::batching::StaticMeshBatcher;

/// Builds a jagged basalt mountain ridge ring encircling the sanctuary valley (`inner_r..outer_r`),
/// grounded deep below the horizon (`y = -28m`) so distant peaks frame the dusk sky with rich
/// atmospheric perspective and zero floating gaps.
pub fn build_distant_mountain_ring_mesh(
    inner_radius: f32,
    outer_radius: f32,
    segments: usize,
) -> Mesh {
    let segs = segments.max(24);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    let base_y = -28.0_f32;
    let mid_r = (inner_radius + outer_radius) * 0.5;

    // 3 rings: inner valley skirt (y = base_y), jagged ridge crest (varied peak heights), outer drop
    for i in 0..=segs {
        let u = i as f32 / segs as f32;
        let theta = u * TAU;
        let dir_x = theta.sin();
        let dir_z = theta.cos();

        // Sculpt dramatic asymmetric crags; keep a natural valley notch directly behind the
        // North Cathedral Apse (-Z, theta ~ PI) so the dusk solar corona shines through!
        let north_notch = 1.0 - 0.50 * ((-dir_z).max(0.0).powi(4));
        let ridge_h = (15.5
            + 17.5 * ((theta * 3.0 + 0.4).sin() * 0.5 + 0.5)
            + 11.5 * ((theta * 7.0 - 1.2).cos() * 0.5 + 0.5)
            + 6.8 * ((theta * 13.0 + 2.3).sin().abs())
            + 4.0 * ((theta * 23.0 - 0.8).cos().abs()))
            * north_notch;

        let jitter_r = ((theta * 11.0 + 0.7).sin() * 4.5) + ((theta * 19.0).cos() * 2.2);
        let crest_r = mid_r + jitter_r;

        // Vertex 0: inner cliff base
        positions.push([dir_x * inner_radius, base_y, dir_z * inner_radius]);
        uvs.push([u * 18.0, 0.0]);

        // Vertex 1: mid crag shoulder (adds geological silhouette breakup)
        let shoulder_r = inner_radius + (crest_r - inner_radius) * 0.55;
        let shoulder_y = base_y + (ridge_h - base_y) * 0.58 + (theta * 17.0).sin() * 2.2;
        positions.push([dir_x * shoulder_r, shoulder_y, dir_z * shoulder_r]);
        uvs.push([u * 18.0, 1.5]);

        // Vertex 2: jagged mountain crest
        positions.push([dir_x * crest_r, ridge_h, dir_z * crest_r]);
        uvs.push([u * 18.0, 3.0]);

        // Vertex 3: outer back-slope drop
        positions.push([dir_x * outer_radius, base_y, dir_z * outer_radius]);
        uvs.push([u * 18.0, 4.5]);
    }

    let stride = 4_u32;
    for i in 0..segs as u32 {
        let a = i * stride;
        let b = (i + 1) * stride;
        // Inner face faces inward toward the arena center: (a0, a1, b1), (a0, b1, b0)
        for ring in 0..3_u32 {
            let v00 = a + ring;
            let v01 = a + ring + 1;
            let v10 = b + ring;
            let v11 = b + ring + 1;
            indices.extend_from_slice(&[v00, v11, v01, v00, v10, v11]);
        }
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh.duplicate_vertices();
    mesh.compute_flat_normals();
    with_tangents(mesh)
}

/// Builds a ruined Gothic stone viaduct / aqueduct bridge span with tall piers grounded deep into
/// the valley (`y = -22m`), pointed Gothic arches, and a dramatically collapsed mid-span gap.
pub fn build_broken_aqueduct_mesh(arches: usize, tile_meters: f32) -> Mesh {
    let mut batch = StaticMeshBatcher::new();
    let arch_span = 7.4_f32;
    let pier_w = 1.65_f32;
    let deck_y = 11.5_f32;
    let pier_h = 33.5_f32; // extends from y = -22.0 up to y = 11.5

    let pier_mesh =
        build_beveled_stone_block_mesh(Vec3::new(pier_w, pier_h, 2.35), 0.14, tile_meters);
    let arch_mesh = build_gothic_pointed_arch_mesh(arch_span * 0.42, 4.2, 0.85, 2.15);
    let deck_seg =
        build_beveled_stone_block_mesh(Vec3::new(arch_span + 0.5, 1.35, 2.55), 0.10, tile_meters);
    let broken_stub = build_beveled_stone_block_mesh(Vec3::new(2.8, 1.25, 2.45), 0.12, tile_meters);

    let total_w = arches as f32 * arch_span;
    let x0 = -total_w * 0.5;
    let collapsed_idx = arches / 2;

    for i in 0..=arches {
        let px = x0 + i as f32 * arch_span;
        // Slightly erode the piers flanking the collapsed central arch
        let h_scale = if i == collapsed_idx || i == collapsed_idx + 1 {
            0.94
        } else {
            1.0
        };
        batch.push_mesh(
            &pier_mesh,
            Transform::from_xyz(px, deck_y - pier_h * 0.5 * h_scale, 0.0)
                .with_scale(Vec3::new(1.0, h_scale, 1.0)),
        );
    }

    for i in 0..arches {
        let cx = x0 + (i as f32 + 0.5) * arch_span;
        if i == collapsed_idx {
            // Jagged broken masonry stubs jutting from both sides of the chasm
            batch.push_mesh(
                &broken_stub,
                Transform::from_xyz(cx - arch_span * 0.34, deck_y + 0.1, 0.0)
                    .with_rotation(Quat::from_rotation_z(-0.08)),
            );
            batch.push_mesh(
                &broken_stub,
                Transform::from_xyz(cx + arch_span * 0.36, deck_y - 0.15, 0.0)
                    .with_rotation(Quat::from_rotation_z(0.11)),
            );
            continue;
        }
        batch.push_mesh(&arch_mesh, Transform::from_xyz(cx, deck_y - 4.4, 0.0));
        batch.push_mesh(&deck_seg, Transform::from_xyz(cx, deck_y + 0.55, 0.0));
    }

    batch.build()
}

/// Builds a wind-swept, gnarled dead dark-fantasy tree silhouette (twisted tapered trunk + 5
/// splayed crooked branches) for distant crags and ruined cliff ridges.
pub fn build_dead_tree_silhouette_mesh(height: f32, seed: u32) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    let s = seed as f32 * 2.17;
    let mut push_tapered_limb = |p0: Vec3, p1: Vec3, r0: f32, r1: f32, sides: usize| {
        let dir = (p1 - p0).normalize_or(Vec3::Y);
        let ref_ax = if dir.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        let right = dir.cross(ref_ax).normalize_or(Vec3::X);
        let fwd = right.cross(dir).normalize_or(Vec3::Z);
        let base_idx = positions.len() as u32;

        for i in 0..=sides {
            let u = i as f32 / sides as f32;
            let a = u * TAU;
            let radial = right * a.cos() + fwd * a.sin();
            positions.push((p0 + radial * r0).to_array());
            uvs.push([u, 0.0]);
            positions.push((p1 + radial * r1).to_array());
            uvs.push([u, 1.0]);
        }
        for i in 0..sides as u32 {
            let b0 = base_idx + i * 2;
            let t0 = b0 + 1;
            let b1 = b0 + 2;
            let t1 = b0 + 3;
            indices.extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
        }
    };

    // Wind-bent 3-segment gnarled trunk
    let wind_lean = Vec3::new(
        0.18 * height * (s.cos() * 0.4 + 0.7),
        0.0,
        0.12 * height * s.sin(),
    );
    let t0 = Vec3::new(0.0, -0.6, 0.0);
    let t1 = Vec3::new(wind_lean.x * 0.25, height * 0.34, wind_lean.z * 0.25);
    let t2 = Vec3::new(wind_lean.x * 0.65, height * 0.68, wind_lean.z * 0.65);
    let t3 = Vec3::new(wind_lean.x * 1.05, height, wind_lean.z * 1.05);

    let r_base = height * 0.046;
    push_tapered_limb(t0, t1, r_base, r_base * 0.68, 6);
    push_tapered_limb(t1, t2, r_base * 0.68, r_base * 0.38, 6);
    push_tapered_limb(t2, t3, r_base * 0.38, r_base * 0.10, 5);

    // 5 crooked windswept primary & secondary boughs
    for b in 0..5_usize {
        let fb = b as f32;
        let anchor = if b < 2 {
            t1.lerp(t2, 0.45 + fb * 0.3)
        } else {
            t2.lerp(t3, (fb - 2.0) * 0.32)
        };
        let az = s + fb * 1.38;
        let reach = height * (0.28 + (fb % 2.0) * 0.10);
        let mid = anchor
            + Vec3::new(
                az.cos() * reach * 0.55 + wind_lean.x * 0.32,
                reach * 0.32,
                az.sin() * reach * 0.55,
            );
        let tip = mid
            + Vec3::new(
                az.cos() * reach * 0.48 + wind_lean.x * 0.42,
                reach * 0.10 - 0.12,
                az.sin() * reach * 0.44,
            );
        let br = r_base * (0.36 - fb * 0.04);
        push_tapered_limb(anchor, mid, br, br * 0.46, 5);
        push_tapered_limb(mid, tip, br * 0.46, br * 0.10, 4);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();
    with_tangents(mesh)
}

/// Populates a single static distant-vista batcher with encircling jagged mountain ridges,
/// broken Gothic viaduct bridges, ruined cathedral spires/towers, and gnarled dead trees.
/// All geometry sits well outside the `22m` arena parapet and renders in 1 draw call (`NotShadowCaster`).
pub fn populate_distant_vista_batch(batch: &mut StaticMeshBatcher) {
    // 1. Encircling jagged basalt mountain range (r = 104m..160m for rich aerial perspective haze)
    let mountain_ring = build_distant_mountain_ring_mesh(104.0, 160.0, 64);
    batch.push_mesh(&mountain_ring, Transform::IDENTITY);

    // 2. Two dramatic ruined Gothic aqueduct bridges spanning the NW and NE valley chasms
    let aqueduct = build_broken_aqueduct_mesh(5, WORLD_STONE_TILE_M);
    batch.push_mesh(
        &aqueduct,
        Transform::from_xyz(-38.0, -3.5, -42.0)
            .with_rotation(Quat::from_rotation_y(0.62))
            .with_scale(Vec3::splat(1.12)),
    );
    batch.push_mesh(
        &aqueduct,
        Transform::from_xyz(42.0, -4.5, -38.0)
            .with_rotation(Quat::from_rotation_y(-0.54))
            .with_scale(Vec3::splat(1.06)),
    );

    // 3. Layered ruined Gothic cathedral spires & shattered citadel ramparts framing the skyline
    let tall_spire_mesh = build_gothic_cathedral_spire_mesh(5.2, 24.0, 16.5, WORLD_STONE_TILE_M);
    let ruined_tower_mesh = build_gothic_cathedral_spire_mesh(5.8, 19.5, 0.0, WORLD_STONE_TILE_M);
    let ruined_wall_bg =
        build_beveled_stone_block_mesh(Vec3::new(15.5, 22.0, 2.8), 0.18, WORLD_STONE_TILE_M);

    let spire_placements: &[(f32, f32, f32, bool, bool)] = &[
        // (theta_rad, dist_m, height_scale, has_steeple, add_wall)
        (PI * 0.72, 46.0, 1.05, true, false),
        (PI * 0.86, 56.0, 1.24, true, true),
        (PI * 1.14, 54.0, 1.18, true, true),
        (PI * 1.29, 45.0, 0.98, false, false),
        (PI * 0.50, 52.0, 0.95, false, true),
        (PI * 1.52, 50.0, 1.08, true, false),
        (PI * 0.30, 58.0, 0.90, true, false),
        (PI * 1.72, 56.0, 0.92, false, true),
        // Farther second-layer cathedral silhouettes rising behind the northern haze
        (PI * 0.93, 76.0, 1.48, true, false),
        (PI * 1.08, 78.0, 1.42, true, false),
    ];

    for &(theta, dist, h_scale, has_steeple, add_wall) in spire_placements {
        let x = theta.sin() * dist;
        let z = theta.cos() * dist;
        let mesh_ref = if has_steeple {
            &tall_spire_mesh
        } else {
            &ruined_tower_mesh
        };
        batch.push_mesh(
            mesh_ref,
            Transform::from_xyz(x, 0.0, z)
                .with_scale(Vec3::new(1.0, h_scale, 1.0))
                .with_rotation(Quat::from_rotation_y(theta)),
        );
        if add_wall {
            let wall_off = Vec3::new(theta.cos() * 9.5, -2.0, -theta.sin() * 9.5);
            batch.push_mesh(
                &ruined_wall_bg,
                Transform::from_translation(Vec3::new(x, 0.0, z) + wall_off)
                    .with_rotation(Quat::from_rotation_y(theta + 0.22)),
            );
        }
    }

    // 4. Dead wind-swept gnarled trees perched on rocky outcroppings beyond the parapet rim
    let tree_variants: [Mesh; 3] = [
        build_dead_tree_silhouette_mesh(8.5, 1),
        build_dead_tree_silhouette_mesh(10.2, 2),
        build_dead_tree_silhouette_mesh(7.4, 3),
    ];
    for i in 0..14_usize {
        let theta = (i as f32 / 14.0) * TAU + 0.19;
        // Keep the south fog-gate corridor AND central North Apse sunbeam frame clear
        if theta.cos() > 0.93 || theta.cos() < -0.92 {
            continue;
        }
        let dist = 34.5 + ((i * 7) % 4) as f32 * 4.5;
        let x = theta.sin() * dist;
        let z = theta.cos() * dist;
        let scale = 0.80 + ((i * 5) % 4) as f32 * 0.12;
        batch.push_mesh(
            &tree_variants[i % tree_variants.len()],
            Transform::from_xyz(x, -1.2 - ((i * 3) % 3) as f32 * 0.6, z)
                .with_rotation(Quat::from_rotation_y(theta * 1.7 + i as f32))
                .with_scale(Vec3::splat(scale)),
        );
    }
}
