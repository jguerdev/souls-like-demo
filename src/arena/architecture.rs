use std::f32::consts::{PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::*;

/// Consistent world-space stone texel density (`1.0` UV tile per `2.5` meters) across all
/// Gothic architectural masonry (pillars, arches, plinths, parapets, buttresses, and spires).
pub const WORLD_STONE_TILE_M: f32 = 2.5;

/// Generates vertex tangents on any Bevy [`Mesh`] so PBR normal maps render crisply.
pub fn with_tangents(mesh: Mesh) -> Mesh {
    match mesh.clone().with_generated_tangents() {
        Ok(m) => m,
        Err(_) => mesh,
    }
}

/// Projects world-scale planar UVs (`meters / tile_meters`) onto a triangle from its geometric
/// normal so no architectural block, bevel, or spire ever exhibits stretched UVs.
fn box_project_uv(pos: Vec3, normal: Vec3, tile_meters: f32) -> [f32; 2] {
    let inv = 1.0 / tile_meters.max(0.1);
    let an = normal.abs();
    if an.y >= an.x && an.y >= an.z {
        [pos.x * inv, pos.z * inv]
    } else if an.x >= an.z {
        [pos.z * inv, pos.y * inv]
    } else {
        [pos.x * inv, pos.y * inv]
    }
}

/// Accumulates faceted/beveled architectural geometry with consistent world-scale planar UVs.
struct WorldUvMeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    tile_meters: f32,
}

impl WorldUvMeshBuilder {
    fn new(tile_meters: f32) -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            tile_meters,
        }
    }

    fn push_tri(&mut self, a: Vec3, b: Vec3, c: Vec3) {
        let n = (b - a).cross(c - a).normalize_or(Vec3::Y);
        let base = self.positions.len() as u32;
        self.positions
            .extend_from_slice(&[a.to_array(), b.to_array(), c.to_array()]);
        self.normals.extend_from_slice(&[n.to_array(); 3]);
        self.uvs.extend_from_slice(&[
            box_project_uv(a, n, self.tile_meters),
            box_project_uv(b, n, self.tile_meters),
            box_project_uv(c, n, self.tile_meters),
        ]);
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }

    fn push_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        self.push_tri(a, b, c);
        self.push_tri(a, c, d);
    }

    fn push_beveled_block(&mut self, center: Vec3, rot: Quat, size: Vec3, bevel: f32) {
        let hx = size.x * 0.5;
        let hy = size.y * 0.5;
        let hz = size.z * 0.5;
        let b = bevel
            .min(hx * 0.42)
            .min(hy * 0.42)
            .min(hz * 0.42)
            .max(0.005);
        let ix = hx - b;
        let iy = hy - b;
        let iz = hz - b;

        let xf = |p: Vec3| center + rot * p;

        // 6 main inset faces (CCW outward winding)
        let px0 = xf(Vec3::new(hx, -iy, iz));
        let px1 = xf(Vec3::new(hx, -iy, -iz));
        let px2 = xf(Vec3::new(hx, iy, -iz));
        let px3 = xf(Vec3::new(hx, iy, iz));
        self.push_quad(px0, px1, px2, px3);

        let nx0 = xf(Vec3::new(-hx, -iy, -iz));
        let nx1 = xf(Vec3::new(-hx, -iy, iz));
        let nx2 = xf(Vec3::new(-hx, iy, iz));
        let nx3 = xf(Vec3::new(-hx, iy, -iz));
        self.push_quad(nx0, nx1, nx2, nx3);

        let py0 = xf(Vec3::new(-ix, hy, iz));
        let py1 = xf(Vec3::new(ix, hy, iz));
        let py2 = xf(Vec3::new(ix, hy, -iz));
        let py3 = xf(Vec3::new(-ix, hy, -iz));
        self.push_quad(py0, py1, py2, py3);

        let ny0 = xf(Vec3::new(-ix, -hy, -iz));
        let ny1 = xf(Vec3::new(ix, -hy, -iz));
        let ny2 = xf(Vec3::new(ix, -hy, iz));
        let ny3 = xf(Vec3::new(-ix, -hy, iz));
        self.push_quad(ny0, ny1, ny2, ny3);

        let pz0 = xf(Vec3::new(-ix, -iy, hz));
        let pz1 = xf(Vec3::new(ix, -iy, hz));
        let pz2 = xf(Vec3::new(ix, iy, hz));
        let pz3 = xf(Vec3::new(-ix, iy, hz));
        self.push_quad(pz0, pz1, pz2, pz3);

        let nz0 = xf(Vec3::new(ix, -iy, -hz));
        let nz1 = xf(Vec3::new(-ix, -iy, -hz));
        let nz2 = xf(Vec3::new(-ix, iy, -hz));
        let nz3 = xf(Vec3::new(ix, iy, -hz));
        self.push_quad(nz0, nz1, nz2, nz3);

        // 12 chamfered edge bevel quads
        self.push_quad(pz3, pz2, py1, py0);
        self.push_quad(nz3, nz2, py3, py2);
        self.push_quad(px3, px2, py2, py1);
        self.push_quad(nx3, nx2, py0, py3);

        self.push_quad(ny3, ny2, pz1, pz0);
        self.push_quad(ny1, ny0, nz1, nz0);
        self.push_quad(ny2, ny1, px1, px0);
        self.push_quad(ny0, ny3, nx1, nx0);

        self.push_quad(pz1, px0, px3, pz2);
        self.push_quad(px1, nz0, nz3, px2);
        self.push_quad(nz1, nx0, nx3, nz2);
        self.push_quad(nx1, pz0, pz3, nx2);

        // 8 chamfered corner triangles
        self.push_tri(py1, pz2, px3);
        self.push_tri(py2, px2, nz3);
        self.push_tri(py3, nz2, nx3);
        self.push_tri(py0, nx2, pz3);

        self.push_tri(ny2, px0, pz1);
        self.push_tri(ny1, nz0, px1);
        self.push_tri(ny0, nx0, nz1);
        self.push_tri(ny3, pz0, nx1);
    }

    fn finish(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_indices(Indices::U32(self.indices));
        with_tangents(mesh)
    }
}

/// Builds a chamfered/beveled Gothic stone block with true world-space texel-density UVs
/// (`1` UV tile per `tile_meters`) and MikkTSpace tangents. Replaces raw un-beveled `Cuboid`
/// parapets, coping stones, pillar plinths, and buttresses.
pub fn build_beveled_stone_block_mesh(size: Vec3, bevel: f32, tile_meters: f32) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    b.push_beveled_block(Vec3::ZERO, Quat::IDENTITY, size, bevel);
    b.finish()
}

/// Builds a weathered, stepped/crumbled ruined parapet wall segment (centered horizontally,
/// resting at `y = -height * 0.5`) with chamfered masonry courses and world-space UVs.
pub fn build_ruined_parapet_wall_mesh(
    width: f32,
    height: f32,
    depth: f32,
    seed: u32,
    tile_meters: f32,
) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    let bays = 5_usize;
    let bay_w = width / bays as f32;
    let base_y = -height * 0.5;
    let s = seed as f32 * 1.91;

    // Continuous lower stone wall footing
    let footing_h = height * 0.62;
    b.push_beveled_block(
        Vec3::new(0.0, base_y + footing_h * 0.5, 0.0),
        Quat::IDENTITY,
        Vec3::new(width, footing_h, depth),
        0.06,
    );

    // Jagged broken upper masonry teeth with varied heights & slight depth erosion
    for i in 0..bays {
        let fi = i as f32;
        let x = -width * 0.5 + (fi + 0.5) * bay_w;
        let tooth_frac = 0.22
            + 0.45 * ((fi * 1.7 + s).sin() * 0.5 + 0.5)
            + 0.30 * ((fi * 3.1 - s * 0.7).cos() * 0.5 + 0.5);
        let tooth_h = height * 0.58 * tooth_frac;
        if tooth_h < 0.12 {
            continue;
        }
        let tooth_d = depth * (0.86 + 0.14 * ((fi * 2.3 + s).cos() * 0.5 + 0.5));
        b.push_beveled_block(
            Vec3::new(x, base_y + footing_h + tooth_h * 0.5 - 0.04, 0.0),
            Quat::IDENTITY,
            Vec3::new(bay_w * 0.96, tooth_h + 0.04, tooth_d),
            0.055,
        );
    }

    b.finish()
}

/// Builds a multi-tiered Gothic ruined cathedral bell-tower spire extending down to `y = -18.0`
/// (grounded deep into the outer cliffside so distant towers never float), featuring chamfered
/// corner buttresses, recessed pointed lancet openings, stepped stone cornices, an octagonal
/// gothic steeple roof, and exact world-scale UVs (`tile_meters`).
pub fn build_gothic_cathedral_spire_mesh(
    base_width: f32,
    shaft_height: f32,
    spire_height: f32,
    tile_meters: f32,
) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    let foundation_y = -18.0_f32;
    let lower_top = shaft_height * 0.52;
    let lower_h = lower_top - foundation_y;

    // 1. Chamfered lower tower shaft grounded deep below horizon
    b.push_beveled_block(
        Vec3::new(0.0, foundation_y + lower_h * 0.5, 0.0),
        Quat::IDENTITY,
        Vec3::new(base_width, lower_h, base_width),
        0.24,
    );

    // 2. Projecting corner Gothic buttresses on lower shaft
    let buttress_off = base_width * 0.46;
    let buttress_w = base_width * 0.24;
    let buttress_h = lower_h * 0.88;
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            b.push_beveled_block(
                Vec3::new(
                    sx * buttress_off,
                    foundation_y + buttress_h * 0.5,
                    sz * buttress_off,
                ),
                Quat::IDENTITY,
                Vec3::new(buttress_w, buttress_h, buttress_w),
                0.10,
            );
        }
    }

    // 3. Stepped mid-tower stringcourse cornice
    b.push_beveled_block(
        Vec3::new(0.0, lower_top + 0.32, 0.0),
        Quat::IDENTITY,
        Vec3::new(base_width * 1.14, 0.64, base_width * 1.14),
        0.12,
    );

    // 4. Open Gothic belfry lantern tier with 4 corner piers forming tall lancet window cutouts
    let belfry_bot = lower_top + 0.62;
    let belfry_h = shaft_height * 0.44;
    let belfry_w = base_width * 0.86;
    let pier_w = belfry_w * 0.28;
    let pier_off = belfry_w * 0.36;
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            b.push_beveled_block(
                Vec3::new(sx * pier_off, belfry_bot + belfry_h * 0.5, sz * pier_off),
                Quat::IDENTITY,
                Vec3::new(pier_w, belfry_h, pier_w),
                0.09,
            );
        }
    }
    // Recessed central masonry mullion core inside the belfry for layered lancet shadow depth
    b.push_beveled_block(
        Vec3::new(0.0, belfry_bot + belfry_h * 0.5, 0.0),
        Quat::IDENTITY,
        Vec3::new(belfry_w * 0.32, belfry_h * 0.96, belfry_w * 0.32),
        0.06,
    );

    // 5. Upper belfry crown cornice + 4 corner Gothic pinnacles
    let crown_y = belfry_bot + belfry_h;
    b.push_beveled_block(
        Vec3::new(0.0, crown_y + 0.42, 0.0),
        Quat::IDENTITY,
        Vec3::new(belfry_w * 1.16, 0.84, belfry_w * 1.16),
        0.14,
    );
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            b.push_beveled_block(
                Vec3::new(sx * pier_off * 1.12, crown_y + 2.1, sz * pier_off * 1.12),
                Quat::IDENTITY,
                Vec3::new(pier_w * 0.65, 3.2, pier_w * 0.65),
                0.08,
            );
        }
    }

    // 6. Octagonal tapered Gothic cathedral steeple pinnacle (if spire_height > 0.5)
    if spire_height > 0.5 {
        let oct = 8_usize;
        let r_bot = belfry_w * 0.56;
        let r_mid = belfry_w * 0.24;
        let y0 = crown_y + 0.82;
        let y1 = y0 + spire_height * 0.58;
        let y2 = y0 + spire_height;
        let tip = Vec3::new(0.0, y2, 0.0);

        for i in 0..oct {
            let a0 = (i as f32 / oct as f32) * TAU + PI / 8.0;
            let a1 = ((i + 1) as f32 / oct as f32) * TAU + PI / 8.0;
            let b0 = Vec3::new(a0.cos() * r_bot, y0, -a0.sin() * r_bot);
            let b1 = Vec3::new(a1.cos() * r_bot, y0, -a1.sin() * r_bot);
            let m0 = Vec3::new(a0.cos() * r_mid, y1, -a0.sin() * r_mid);
            let m1 = Vec3::new(a1.cos() * r_mid, y1, -a1.sin() * r_mid);
            b.push_quad(b0, b1, m1, m0);
            b.push_tri(m0, m1, tip);
        }
    }

    b.finish()
}

/// Builds a combined cluster of 5 broken, tilted, chamfered stone masonry blocks for outer-ring
/// environmental rubble storytelling with exact world-scale UVs and tangents.
pub fn build_rubble_cluster_mesh(seed: u32, tile_meters: f32) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    let s = seed as f32 * 2.37;
    let blocks: [(Vec3, Vec3, Vec3); 5] = [
        (
            Vec3::new(0.0, 0.24, 0.0),
            Vec3::new(0.92, 0.56, 0.68),
            Vec3::new(0.14, 0.35 + s, -0.18),
        ),
        (
            Vec3::new(0.68, 0.16, 0.38),
            Vec3::new(0.64, 0.40, 0.54),
            Vec3::new(-0.22, 1.15 - s, 0.12),
        ),
        (
            Vec3::new(-0.62, 0.14, 0.32),
            Vec3::new(0.58, 0.34, 0.48),
            Vec3::new(0.18, 2.25 + s * 0.7, 0.24),
        ),
        (
            Vec3::new(0.18, 0.11, -0.58),
            Vec3::new(0.50, 0.26, 0.42),
            Vec3::new(-0.10, -0.8 + s * 1.3, -0.15),
        ),
        (
            Vec3::new(-0.34, 0.08, -0.44),
            Vec3::new(0.36, 0.20, 0.32),
            Vec3::new(0.28, 0.5 - s, 0.19),
        ),
    ];

    for (pos, size, euler) in blocks {
        let rot = Quat::from_euler(EulerRot::YXZ, euler.y, euler.x, euler.z);
        b.push_beveled_block(pos, rot, size, 0.045);
    }

    b.finish()
}

/// Builds a 16-segment fluted Gothic compound pier shaft (`y = 0..height`) with 4 projecting
/// clustered colonnette ribs, world-scale cylindrical UVs (`WORLD_STONE_TILE_M`), smooth normals,
/// and tangents.
pub fn build_fluted_gothic_pillar_mesh(radius: f32, height: f32) -> Mesh {
    let segs = 32_usize;
    let rows = 8_usize;
    let circumference_tiles = (TAU * radius) / WORLD_STONE_TILE_M;
    let height_tiles = height / WORLD_STONE_TILE_M;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity((rows + 1) * (segs + 1));
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity((rows + 1) * (segs + 1));
    let mut indices: Vec<u32> = Vec::with_capacity(rows * segs * 6);

    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        let y = v * height;
        // Subtle architectural entasis + base/capital collar flare
        let flare = if v < 0.08 {
            1.0 + (1.0 - v / 0.08) * 0.09
        } else if v > 0.92 {
            1.0 + ((v - 0.92) / 0.08) * 0.07
        } else {
            1.0 - (v * PI).sin() * 0.025
        };

        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let theta = u * TAU;
            // 4 prominent Gothic colonnette ribs + 16 recessed vertical flutes
            let colonnette = (theta * 4.0).cos().max(0.0).powi(3) * 0.14;
            let flute = -(theta * 16.0).cos().max(0.0) * 0.032;
            let rad = radius * (0.94 + colonnette + flute) * flare;
            positions.push([theta.cos() * rad, y, -theta.sin() * rad]);
            uvs.push([u * circumference_tiles, v * height_tiles]);
        }
    }

    let stride = (segs + 1) as u32;
    for r in 0..rows as u32 {
        for s in 0..segs as u32 {
            let a = r * stride + s;
            let b = a + 1;
            let c = (r + 1) * stride + s + 1;
            let d = (r + 1) * stride + s;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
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

/// Builds a jagged shattered masonry crown sitting atop a ruined Gothic pillar so it reads
/// as broken cathedral stone rather than a flat cylinder cap.
pub fn build_broken_pillar_crown_mesh(radius: f32, seed: u32) -> Mesh {
    let segs = 16_usize;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    let s = seed as f32 * 1.73;
    let mut rim_bot = Vec::with_capacity(segs + 1);
    let mut rim_top = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let u = i as f32 / segs as f32;
        let theta = u * TAU;
        let jag = 0.25
            + 0.42 * ((theta * 2.0 + s).sin() * 0.5 + 0.5)
            + 0.28 * ((theta * 5.0 - s * 1.4).cos() * 0.5 + 0.5);
        let r_top = radius * (0.72 + 0.22 * (theta * 3.0 + s).sin().abs());
        rim_bot.push(Vec3::new(theta.cos() * radius, 0.0, -theta.sin() * radius));
        rim_top.push(Vec3::new(theta.cos() * r_top, jag, -theta.sin() * r_top));
    }

    // Outer fractured rim
    for (i, pt) in rim_bot.iter().enumerate() {
        let u = i as f32 / segs as f32;
        positions.push(pt.to_array());
        uvs.push([u * 2.0, 0.0]);
    }
    for (i, pt) in rim_top.iter().enumerate() {
        let u = i as f32 / segs as f32;
        positions.push(pt.to_array());
        uvs.push([u * 2.0, 0.45]);
    }
    let stride = (segs + 1) as u32;
    for i in 0..segs as u32 {
        let a = i;
        let b = i + 1;
        let c = stride + i + 1;
        let d = stride + i;
        indices.extend_from_slice(&[a, b, c, a, c, d]);
    }

    // Craggy fractured top cap
    let center_idx = positions.len() as u32;
    let center_y = 0.22 + 0.14 * s.sin().abs();
    positions.push([0.0, center_y, 0.0]);
    uvs.push([0.5, 0.5]);
    for i in 0..segs as u32 {
        indices.extend_from_slice(&[center_idx, stride + i, stride + i + 1]);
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

/// Builds a sculpted pointed Gothic lancet archway (ogive arch meeting at a sharp cathedral apex)
/// lying in the XY plane with depth along `±Z`. Bottom spring-line sits at `y = 0`.
pub fn build_gothic_pointed_arch_mesh(
    inner_half_span: f32,
    arch_height: f32,
    rib_thickness: f32,
    depth: f32,
) -> Mesh {
    let steps_per_side = 10_usize;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    let hd = depth * 0.5;
    let mut curve_pts: Vec<(Vec2, Vec2)> = Vec::with_capacity(steps_per_side * 2 + 1);

    // Left half rising from (-inner_half_span, 0) to (0, arch_height)
    for i in 0..=steps_per_side {
        let t = i as f32 / steps_per_side as f32;
        let x_in = -inner_half_span * (1.0 - t).powf(1.35);
        let y_in = arch_height * (t * PI * 0.5).sin();
        let x_out = -(inner_half_span + rib_thickness) * (1.0 - t).powf(1.28);
        let y_out = (arch_height + rib_thickness * 1.15) * (t * PI * 0.5).sin();
        curve_pts.push((Vec2::new(x_in, y_in), Vec2::new(x_out, y_out)));
    }
    // Right half descending from (0, arch_height) to (+inner_half_span, 0)
    for i in 1..=steps_per_side {
        let t = 1.0 - (i as f32 / steps_per_side as f32);
        let x_in = inner_half_span * (1.0 - t).powf(1.35);
        let y_in = arch_height * (t * PI * 0.5).sin();
        let x_out = (inner_half_span + rib_thickness) * (1.0 - t).powf(1.28);
        let y_out = (arch_height + rib_thickness * 1.15) * (t * PI * 0.5).sin();
        curve_pts.push((Vec2::new(x_in, y_in), Vec2::new(x_out, y_out)));
    }

    let mut push_quad = |a: Vec3, b: Vec3, c: Vec3, d: Vec3, u0: f32, u1: f32, v0: f32, v1: f32| {
        let base = positions.len() as u32;
        positions.extend_from_slice(&[a.to_array(), b.to_array(), c.to_array(), d.to_array()]);
        uvs.extend_from_slice(&[[u0, v0], [u1, v0], [u1, v1], [u0, v1]]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };

    let n = curve_pts.len();
    let mut arc_len = 0.0_f32;
    let v_rib = rib_thickness / WORLD_STONE_TILE_M;
    let v_depth = depth / WORLD_STONE_TILE_M;
    for i in 0..n - 1 {
        let (in0, out0) = curve_pts[i];
        let (in1, out1) = curve_pts[i + 1];
        let seg_len = ((in0 + out0) * 0.5).distance((in1 + out1) * 0.5);
        let u0 = arc_len / WORLD_STONE_TILE_M;
        arc_len += seg_len;
        let u1 = arc_len / WORLD_STONE_TILE_M;

        // Front face (+Z)
        push_quad(
            Vec3::new(in0.x, in0.y, hd),
            Vec3::new(in1.x, in1.y, hd),
            Vec3::new(out1.x, out1.y, hd),
            Vec3::new(out0.x, out0.y, hd),
            u0,
            u1,
            0.0,
            v_rib,
        );
        // Back face (-Z)
        push_quad(
            Vec3::new(out0.x, out0.y, -hd),
            Vec3::new(out1.x, out1.y, -hd),
            Vec3::new(in1.x, in1.y, -hd),
            Vec3::new(in0.x, in0.y, -hd),
            u0,
            u1,
            0.0,
            v_rib,
        );
        // Inner intrados soffit
        push_quad(
            Vec3::new(in0.x, in0.y, -hd),
            Vec3::new(in1.x, in1.y, -hd),
            Vec3::new(in1.x, in1.y, hd),
            Vec3::new(in0.x, in0.y, hd),
            u0,
            u1,
            0.0,
            v_depth,
        );
        // Outer extrados ridge
        push_quad(
            Vec3::new(out0.x, out0.y, hd),
            Vec3::new(out1.x, out1.y, hd),
            Vec3::new(out1.x, out1.y, -hd),
            Vec3::new(out0.x, out0.y, -hd),
            u0,
            u1,
            0.0,
            v_depth,
        );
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

/// Builds a sculpted wrought-iron Gothic brazier basin with flared rim and stepped pedestal bowl.
pub fn build_brazier_basin_mesh() -> Mesh {
    let segs = 16_usize;
    let profile: [(f32, f32); 7] = [
        (0.00, 0.24),
        (0.12, 0.34),
        (0.28, 0.56),
        (0.46, 0.68),
        (0.56, 0.74),
        (0.62, 0.66),
        (0.44, 0.54),
    ];

    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();

    for (r_idx, &(y, rad)) in profile.iter().enumerate() {
        let v = r_idx as f32 / (profile.len() - 1) as f32;
        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let theta = u * TAU;
            let rib = 1.0 + 0.04 * (theta * 8.0).cos().abs();
            positions.push([theta.cos() * rad * rib, y, -theta.sin() * rad * rib]);
            uvs.push([u * 2.0, v]);
        }
    }

    let stride = (segs + 1) as u32;
    for r in 0..(profile.len() - 1) as u32 {
        for s in 0..segs as u32 {
            let a = r * stride + s;
            let b = a + 1;
            let c = (r + 1) * stride + s + 1;
            let d = (r + 1) * stride + s;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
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

/// Builds a subdivided concentric-ring circular stone disc with distortion-free world-space
/// planar UVs (one tile per `WORLD_STONE_TILE_M`, like the masonry around it) and exact uniform world tangents so 4K Poly Haven
/// normal maps, AO/roughness maps, and Relief Parallax depth maps render crisply across the arena.
pub fn build_sanctuary_floor_disc_mesh(radius: f32, height: f32, segments: usize) -> Mesh {
    let rings = 16_usize;
    let tile_meters = WORLD_STONE_TILE_M;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut tangents: Vec<[f32; 4]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    let top_y = height * 0.5;
    let bot_y = -height * 0.5;

    // Top face: concentric subdivided rings from center to rim with exact uniform planar UVs
    // and uniform world-space tangent (+X) / bitangent (+Z).
    // glTF normal maps point green toward decreasing V, so `w = +1`.
    let center_idx = 0_u32;
    positions.push([0.0, top_y, 0.0]);
    normals.push([0.0, 1.0, 0.0]);
    uvs.push([0.0, 0.0]);
    tangents.push([1.0, 0.0, 0.0, 1.0]);

    for r in 1..=rings {
        let rad = radius * (r as f32 / rings as f32);
        for s in 0..=segments {
            let theta = (s as f32 / segments as f32) * TAU;
            let x = theta.cos() * rad;
            let z = -theta.sin() * rad;
            positions.push([x, top_y, z]);
            normals.push([0.0, 1.0, 0.0]);
            uvs.push([x / tile_meters, z / tile_meters]);
            tangents.push([1.0, 0.0, 0.0, 1.0]);
        }
    }

    let ring_stride = (segments + 1) as u32;
    // Innermost cap around center_idx
    for s in 0..segments as u32 {
        indices.extend_from_slice(&[center_idx, 1 + s, 1 + s + 1]);
    }
    // Concentric quad rings
    for r in 0..(rings - 1) as u32 {
        let r0 = 1 + r * ring_stride;
        let r1 = r0 + ring_stride;
        for s in 0..segments as u32 {
            let a = r0 + s;
            let b = r1 + s;
            let c = r1 + s + 1;
            let d = r0 + s + 1;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }

    // Outer cylindrical curb rim
    let side_base = positions.len() as u32;
    for i in 0..=segments {
        let u = i as f32 / segments as f32;
        let theta = u * TAU;
        let nx = theta.cos();
        let nz = -theta.sin();
        let tx = -theta.sin();
        let tz = -theta.cos();
        positions.push([nx * radius, bot_y, nz * radius]);
        normals.push([nx, 0.0, nz]);
        uvs.push([u * 16.0, 0.0]);
        tangents.push([tx, 0.0, tz, 1.0]);

        positions.push([nx * radius, top_y, nz * radius]);
        normals.push([nx, 0.0, nz]);
        uvs.push([u * 16.0, 0.25]);
        tangents.push([tx, 0.0, tz, 1.0]);
    }
    for i in 0..segments as u32 {
        let b0 = side_base + i * 2;
        let t0 = b0 + 1;
        let b1 = b0 + 2;
        let t1 = b0 + 3;
        indices.extend_from_slice(&[b0, b1, t1, b0, t1, t0]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, tangents);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Builds a flush, chiseled octagonal-profile inlaid stone floor ring replacing smooth plastic-like
/// torus pipes, with subtle weathered height relief (`0.024m`) and world-scale planar UVs.
pub fn build_inlaid_stone_ring_mesh(
    inner_radius: f32,
    outer_radius: f32,
    height: f32,
    segments: usize,
    tile_meters: f32,
) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    let segs = segments.max(16);
    let bev = ((outer_radius - inner_radius) * 0.16).min(height * 0.48);
    let y0 = 0.0;
    let y1 = height;

    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * TAU;
        let c0 = a0.cos();
        let s0 = -a0.sin();
        let c1 = a1.cos();
        let s1 = -a1.sin();

        let p = |r: f32, y: f32, c: f32, s: f32| Vec3::new(c * r, y, s * r);
        let in_b0 = p(inner_radius, y0, c0, s0);
        let in_b1 = p(inner_radius, y0, c1, s1);
        let in_t0 = p(inner_radius + bev, y1, c0, s0);
        let in_t1 = p(inner_radius + bev, y1, c1, s1);
        let out_t0 = p(outer_radius - bev, y1, c0, s0);
        let out_t1 = p(outer_radius - bev, y1, c1, s1);
        let out_b0 = p(outer_radius, y0, c0, s0);
        let out_b1 = p(outer_radius, y0, c1, s1);

        // Inner chamfer slope
        b.push_quad(in_b0, in_t0, in_t1, in_b1);
        // Flat chiseled top inlay
        b.push_quad(in_t0, out_t0, out_t1, in_t1);
        // Outer chamfer slope
        b.push_quad(out_t0, out_b0, out_b1, out_t1);
    }

    b.finish()
}

/// Builds a weathered Gothic stone sarcophagus tomb resting on stepped stone plinths with a
/// chamfered ridged lid (placed along outer parapet alcoves for environmental storytelling).
pub fn build_gothic_sarcophagus_mesh(tile_meters: f32) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    // Stepped stone dais base
    b.push_beveled_block(
        Vec3::new(0.0, 0.14, 0.0),
        Quat::IDENTITY,
        Vec3::new(1.48, 0.28, 2.62),
        0.05,
    );
    // Main carved casket body
    b.push_beveled_block(
        Vec3::new(0.0, 0.62, 0.0),
        Quat::IDENTITY,
        Vec3::new(1.16, 0.72, 2.28),
        0.06,
    );
    // Projecting corner relief pilasters
    for sx in [-1.0_f32, 1.0_f32] {
        for sz in [-1.0_f32, 1.0_f32] {
            b.push_beveled_block(
                Vec3::new(sx * 0.56, 0.60, sz * 1.08),
                Quat::IDENTITY,
                Vec3::new(0.18, 0.68, 0.18),
                0.03,
            );
        }
    }
    // Slightly displaced/cracked heavy gabled tomb lid
    b.push_beveled_block(
        Vec3::new(0.04, 1.08, -0.02),
        Quat::from_rotation_y(0.05),
        Vec3::new(1.28, 0.22, 2.40),
        0.05,
    );
    b.push_beveled_block(
        Vec3::new(0.04, 1.24, -0.02),
        Quat::from_rotation_y(0.05),
        Vec3::new(0.86, 0.14, 2.18),
        0.04,
    );
    b.finish()
}

/// Builds a weathered monolithic Gothic hooded knight/guardian statue on a carved pedestal,
/// flanking the North Cathedral Apse for unmistakable Dark Souls 3 cathedral storytelling.
pub fn build_weathered_gothic_statue_mesh(tile_meters: f32) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    // Two-tier carved pedestal
    b.push_beveled_block(
        Vec3::new(0.0, 0.28, 0.0),
        Quat::IDENTITY,
        Vec3::new(1.42, 0.56, 1.42),
        0.06,
    );
    b.push_beveled_block(
        Vec3::new(0.0, 0.96, 0.0),
        Quat::IDENTITY,
        Vec3::new(1.06, 0.86, 1.06),
        0.06,
    );
    b.push_beveled_block(
        Vec3::new(0.0, 1.44, 0.0),
        Quat::IDENTITY,
        Vec3::new(1.22, 0.16, 1.22),
        0.04,
    );
    // Robed lower column figure
    b.push_beveled_block(
        Vec3::new(0.0, 2.22, 0.0),
        Quat::IDENTITY,
        Vec3::new(0.76, 1.42, 0.64),
        0.08,
    );
    // Broad armored shoulders & draped mantle
    b.push_beveled_block(
        Vec3::new(0.0, 3.16, 0.0),
        Quat::IDENTITY,
        Vec3::new(0.96, 0.58, 0.62),
        0.09,
    );
    // Bowed hooded stone head
    b.push_beveled_block(
        Vec3::new(0.0, 3.68, 0.08),
        Quat::from_rotation_x(0.18),
        Vec3::new(0.46, 0.54, 0.48),
        0.08,
    );
    // Clasped stone greatsword planted vertically before the statue
    b.push_beveled_block(
        Vec3::new(0.0, 2.48, 0.38),
        Quat::IDENTITY,
        Vec3::new(0.14, 1.92, 0.10),
        0.025,
    );
    b.push_beveled_block(
        Vec3::new(0.0, 3.16, 0.38),
        Quat::IDENTITY,
        Vec3::new(0.64, 0.12, 0.14),
        0.025,
    );
    b.finish()
}

/// Builds a stepped carved Gothic pillar capital / abacus crown collar that breaks up cylindrical
/// shafts with sculpted masonry ledges.
pub fn build_pillar_capital_collar_mesh(radius: f32, tile_meters: f32) -> Mesh {
    let mut b = WorldUvMeshBuilder::new(tile_meters);
    let w = radius * 2.18;
    b.push_beveled_block(
        Vec3::new(0.0, 0.14, 0.0),
        Quat::IDENTITY,
        Vec3::new(w, 0.28, w),
        0.055,
    );
    let w2 = radius * 2.42;
    b.push_beveled_block(
        Vec3::new(0.0, 0.38, 0.0),
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_4),
        Vec3::new(w2 * 0.88, 0.22, w2 * 0.88),
        0.05,
    );
    b.finish()
}
