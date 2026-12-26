use std::f32::consts::{FRAC_PI_2, PI, TAU};

use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use bevy::prelude::*;

/// Generates vertex tangents on `mesh` so PBR normal maps render crisply.
fn finalize_with_tangents(mesh: Mesh) -> Mesh {
    match mesh.clone().with_generated_tangents() {
        Ok(m) => m,
        Err(_) => mesh,
    }
}

/// Accumulates sharp flat-shaded triangles with proper planar UVs and generated tangents
/// for crisp beveled steel blades, crossguards, and wheel pommels.
struct FacetedMeshBuilder {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
}

impl FacetedMeshBuilder {
    fn new() -> Self {
        Self {
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
        }
    }

    fn push_tri(
        &mut self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        uv_a: [f32; 2],
        uv_b: [f32; 2],
        uv_c: [f32; 2],
    ) {
        let normal = (b - a).cross(c - a).normalize_or_zero();
        let n = if normal.length_squared() > 1e-6 {
            normal.to_array()
        } else {
            [0.0, 1.0, 0.0]
        };
        self.positions
            .extend_from_slice(&[a.to_array(), b.to_array(), c.to_array()]);
        self.normals.extend_from_slice(&[n, n, n]);
        self.uvs.extend_from_slice(&[uv_a, uv_b, uv_c]);
    }

    fn push_quad(
        &mut self,
        a: Vec3,
        b: Vec3,
        c: Vec3,
        d: Vec3,
        u_range: [f32; 2],
        v_range: [f32; 2],
    ) {
        let [u0, u1] = u_range;
        let [v0, v1] = v_range;
        self.push_tri(a, b, c, [u0, v0], [u1, v0], [u1, v1]);
        self.push_tri(a, c, d, [u0, v0], [u1, v1], [u0, v1]);
    }

    fn push_loft(&mut self, rings: &[Vec<Vec3>], cap_bottom: bool, cap_top: bool) {
        if rings.len() < 2 {
            return;
        }
        let segs = rings[0].len();
        let rows = rings.len() - 1;
        for r in 0..rows {
            let r0 = &rings[r];
            let r1 = &rings[r + 1];
            let v0 = r as f32 / rows as f32;
            let v1 = (r + 1) as f32 / rows as f32;
            for i in 0..segs {
                let next = (i + 1) % segs;
                let u0 = i as f32 / segs as f32;
                let u1 = (i + 1) as f32 / segs as f32;
                self.push_quad(r0[i], r0[next], r1[next], r1[i], [u0, u1], [v0, v1]);
            }
        }
        if cap_bottom && segs >= 3 {
            let r0 = &rings[0];
            let center: Vec3 = r0.iter().copied().sum::<Vec3>() / segs as f32;
            for i in 0..segs {
                let next = (i + 1) % segs;
                self.push_tri(center, r0[next], r0[i], [0.5, 0.5], [1.0, 0.0], [0.0, 0.0]);
            }
        }
        if cap_top && segs >= 3 {
            let rl = &rings[rings.len() - 1];
            let center: Vec3 = rl.iter().copied().sum::<Vec3>() / segs as f32;
            for i in 0..segs {
                let next = (i + 1) % segs;
                self.push_tri(center, rl[i], rl[next], [0.5, 0.5], [0.0, 1.0], [1.0, 1.0]);
            }
        }
    }

    fn transform_rotation(&mut self, rot: Quat) {
        for p in &mut self.positions {
            *p = (rot * Vec3::from_array(*p)).to_array();
        }
        for n in &mut self.normals {
            *n = (rot * Vec3::from_array(*n)).normalize_or_zero().to_array();
        }
    }

    fn build(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        finalize_with_tangents(mesh)
    }
}

/// Builds an indexed smooth-shaded lofted armor/cloth mesh with continuous cylindrical `(u, v)`
/// texture coordinates, smooth vertex normals, and generated MikkTSpace tangents.
fn build_smooth_loft(
    rings: &[Vec<Vec3>],
    uv_scale: Vec2,
    cap_bottom: bool,
    cap_top: bool,
    post_rot: Option<Quat>,
) -> Mesh {
    let rows = rings.len();
    let segs = rings[0].len();
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(rows * (segs + 1) + 2);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity(rows * (segs + 1) + 2);
    let mut indices: Vec<u32> = Vec::with_capacity((rows - 1) * segs * 6);

    let rot = post_rot.unwrap_or(Quat::IDENTITY);
    for (r, ring) in rings.iter().enumerate() {
        let v = (r as f32 / (rows - 1).max(1) as f32) * uv_scale.y;
        for s in 0..=segs {
            let idx = s % segs;
            let u = (s as f32 / segs as f32) * uv_scale.x;
            let p = rot * ring[idx];
            positions.push(p.to_array());
            uvs.push([u, v]);
        }
    }

    let stride = (segs + 1) as u32;
    for r in 0..(rows - 1) as u32 {
        for s in 0..segs as u32 {
            let a = r * stride + s;
            let b = a + 1;
            let c = (r + 1) * stride + s + 1;
            let d = (r + 1) * stride + s;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }

    if cap_bottom && segs >= 3 {
        let r0 = &rings[0];
        let center = rot * (r0.iter().copied().sum::<Vec3>() / segs as f32);
        let c_idx = positions.len() as u32;
        positions.push(center.to_array());
        uvs.push([0.5, 0.5]);
        for s in 0..segs as u32 {
            indices.extend_from_slice(&[c_idx, s + 1, s]);
        }
    }
    if cap_top && segs >= 3 {
        let rl = &rings[rows - 1];
        let center = rot * (rl.iter().copied().sum::<Vec3>() / segs as f32);
        let c_idx = positions.len() as u32;
        positions.push(center.to_array());
        uvs.push([0.5, 0.5]);
        let base = (rows - 1) as u32 * stride;
        for s in 0..segs as u32 {
            indices.extend_from_slice(&[c_idx, base + s, base + s + 1]);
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
    finalize_with_tangents(mesh)
}

/// Generates a smooth 16-point sculpted medieval plate ring at height `y` (counter-clockwise from `+Y`,
/// starting at `+X` and sweeping through `-Z` front) with an optional Gothic breastplate/visor keel
/// and subtle vertical fluting.
fn smooth_armor_ring(
    y: f32,
    half_w: f32,
    half_d_front: f32,
    half_d_back: f32,
    z_offset: f32,
    front_keel: f32,
    flute_amp: f32,
) -> Vec<Vec3> {
    let segs = 16_usize;
    (0..segs)
        .map(|i| {
            let theta = (i as f32 / segs as f32) * TAU;
            let cx = theta.cos();
            let sz = theta.sin(); // +1 at front (-Z), -1 at back (+Z)
            let depth = if sz >= 0.0 { half_d_front } else { half_d_back };
            let keel = if sz > 0.0 {
                front_keel * sz.powi(4)
            } else {
                0.0
            };
            let flute = 1.0 + flute_amp * (theta * 8.0).cos();
            let x = cx * half_w * flute;
            let z = z_offset - sz * (depth * flute + keel);
            Vec3::new(x, y, z)
        })
        .collect()
}

/// Builds a double-edged diamond-section medieval sword blade extending from `z = 0` to `z = -length`
/// with razor cutting edges along `±Y`, beveled steel flats facing `±X`, and tangents for normal maps.
pub fn build_sword_blade_mesh(length: f32, base_width: f32, thickness: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();
    let profile = |y: f32, width: f32, thick: f32| -> Vec<Vec3> {
        let hw = width * 0.5;
        let ht = thick * 0.5;
        vec![
            Vec3::new(ht, y, 0.0),
            Vec3::new(0.0, y, -hw),
            Vec3::new(-ht, y, 0.0),
            Vec3::new(0.0, y, hw),
        ]
    };

    let rings = vec![
        profile(0.0, base_width * 1.10, thickness * 1.18),
        profile(length * 0.12, base_width, thickness),
        profile(length * 0.45, base_width * 0.90, thickness * 0.90),
        profile(length * 0.78, base_width * 0.68, thickness * 0.70),
        profile(length * 0.92, base_width * 0.36, thickness * 0.42),
        profile(length, 0.004, 0.004),
    ];
    b.push_loft(&rings, true, true);
    b.transform_rotation(Quat::from_rotation_x(-FRAC_PI_2));
    b.build()
}

/// Builds a glowing recessed fuller vein nestled along the central spine of Vaelor's greatsword.
pub fn build_sword_ember_core_mesh(length: f32, base_width: f32, thickness: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();
    let core_len = length * 0.78;
    let profile = |y: f32, width: f32, thick: f32| -> Vec<Vec3> {
        let hw = width * 0.5;
        let ht = thick * 0.5;
        vec![
            Vec3::new(ht, y, 0.0),
            Vec3::new(0.0, y, -hw),
            Vec3::new(-ht, y, 0.0),
            Vec3::new(0.0, y, hw),
        ]
    };

    let rings = vec![
        profile(length * 0.04, base_width * 0.28, thickness * 1.08),
        profile(core_len * 0.65, base_width * 0.22, thickness * 0.96),
        profile(core_len, 0.005, thickness * 0.55),
    ];
    b.push_loft(&rings, true, true);
    b.transform_rotation(Quat::from_rotation_x(-FRAC_PI_2));
    b.build()
}

/// Builds a swept medieval quillon crossguard spanning `±Y` with forward-curving winged tips toward `-Z`.
pub fn build_sword_crossguard_mesh(span: f32, thickness: f32, forward_sweep: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();
    let half_span = span * 0.5;
    let ring = |y: f32, half_x: f32, half_z: f32, z_shift: f32| -> Vec<Vec3> {
        vec![
            Vec3::new(half_x, y, z_shift),
            Vec3::new(0.0, y, z_shift - half_z),
            Vec3::new(-half_x, y, z_shift),
            Vec3::new(0.0, y, z_shift + half_z),
        ]
    };

    let rings = vec![
        ring(
            -half_span,
            thickness * 0.42,
            thickness * 0.52,
            -forward_sweep,
        ),
        ring(
            -half_span * 0.55,
            thickness * 0.68,
            thickness * 0.78,
            -forward_sweep * 0.25,
        ),
        ring(0.0, thickness * 0.98, thickness * 1.18, 0.02),
        ring(
            half_span * 0.55,
            thickness * 0.68,
            thickness * 0.78,
            -forward_sweep * 0.25,
        ),
        ring(
            half_span,
            thickness * 0.42,
            thickness * 0.52,
            -forward_sweep,
        ),
    ];
    b.push_loft(&rings, true, true);
    b.build()
}

/// Builds an 8-sided sculpted hardwood battleaxe haft extending from `z = +0.26` (butt)
/// to `z = -length` (socket head), with subtle grip contour and tangents for normal maps.
pub fn build_axe_haft_mesh(length: f32, radius: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();
    let ring = |y: f32, rx: f32, rz: f32| -> Vec<Vec3> {
        (0..8)
            .map(|i| {
                let a = (i as f32 / 8.0) * TAU;
                Vec3::new(a.cos() * rx, y, -a.sin() * rz)
            })
            .collect()
    };
    let rings = vec![
        ring(-0.26, radius * 1.22, radius * 1.38),
        ring(-0.18, radius * 0.96, radius * 1.12),
        ring(0.02, radius * 1.06, radius * 1.24),
        ring(length * 0.35, radius * 0.92, radius * 1.12),
        ring(length * 0.72, radius * 1.04, radius * 1.32),
        ring(length * 0.92, radius * 1.18, radius * 1.52),
        ring(length, radius * 0.95, radius * 1.25),
    ];
    b.push_loft(&rings, true, true);
    b.transform_rotation(Quat::from_rotation_x(-FRAC_PI_2));
    b.build()
}

/// Builds a sculpted medieval bearded paladin battleaxe head centered at `z = 0` with a broad
/// double-beveled crescent cutting edge along `-Y`, forged central socket eye, and a faceted
/// armor-piercing back-spike along `+Y`.
pub fn build_axe_head_mesh(head_reach: f32, edge_span: f32, thickness: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();

    // 1. Broad sweeping crescent bearded axe blade along -Y (cutting arc spans along Z).
    // Loft from socket neck (s = 0) through concave waist (s = 0.35) to flared bevel (s = 0.78)
    // and razor-sharp curved cutting edge (s = 1.0).
    let blade_segs = 10_usize;
    let blade_rows: [(f32, f32, f32, f32); 5] = [
        // (y_dist_frac, half_z_span_frac, half_thickness_frac, z_beard_bias)
        (0.04, 0.24, 0.56, 0.00),
        (0.28, 0.28, 0.42, 0.02),
        (0.60, 0.44, 0.32, 0.04),
        (0.86, 0.54, 0.16, 0.05),
        (1.00, 0.50, 0.018, 0.06),
    ];

    let mut row_pts: Vec<Vec<(Vec3, Vec3)>> = Vec::with_capacity(blade_rows.len());
    for &(yf, zf, tf, z_bias) in &blade_rows {
        let mut pts = Vec::with_capacity(blade_segs + 1);
        for i in 0..=blade_segs {
            let u = (i as f32 / blade_segs as f32) * 2.0 - 1.0; // -1 (upper horn, -Z) .. +1 (beard, +Z)
            let arc_drop = (1.0 - u * u) * 0.16 * yf;
            let y = -(yf + arc_drop) * head_reach;
            let z = (u * zf + z_bias * (u + 1.0) * 0.5) * edge_span;
            // Taper thickness slightly toward upper/lower tips
            let tip_taper = 1.0 - 0.35 * u * u;
            let hx = (thickness * tf * tip_taper).max(0.0025);
            pts.push((Vec3::new(hx, y, z), Vec3::new(-hx, y, z)));
        }
        row_pts.push(pts);
    }

    for r in 0..(row_pts.len() - 1) {
        let v0 = r as f32 / (row_pts.len() - 1) as f32;
        let v1 = (r + 1) as f32 / (row_pts.len() - 1) as f32;
        for i in 0..blade_segs {
            let u0 = i as f32 / blade_segs as f32;
            let u1 = (i + 1) as f32 / blade_segs as f32;
            // +X face
            b.push_quad(
                row_pts[r][i].0,
                row_pts[r][i + 1].0,
                row_pts[r + 1][i + 1].0,
                row_pts[r + 1][i].0,
                [u0, u1],
                [v0, v1],
            );
            // -X face
            b.push_quad(
                row_pts[r][i + 1].1,
                row_pts[r][i].1,
                row_pts[r + 1][i].1,
                row_pts[r + 1][i + 1].1,
                [u0, u1],
                [v0, v1],
            );
        }
        // Upper (-Z) and lower (+Z) edge walls
        let top0 = row_pts[r][0];
        let top1 = row_pts[r + 1][0];
        b.push_quad(top0.1, top0.0, top1.0, top1.1, [0.0, 1.0], [v0, v1]);
        let bot0 = row_pts[r][blade_segs];
        let bot1 = row_pts[r + 1][blade_segs];
        b.push_quad(bot0.0, bot0.1, bot1.1, bot1.0, [0.0, 1.0], [v0, v1]);
    }

    // Stitch the razor cutting edge along the outermost row
    let last = &row_pts[row_pts.len() - 1];
    for i in 0..blade_segs {
        b.push_quad(
            last[i].0,
            last[i + 1].0,
            last[i + 1].1,
            last[i].1,
            [0.0, 1.0],
            [0.95, 1.0],
        );
    }

    // 2. Central forged eye-socket wrapping the haft
    let socket_ring = |z: f32, hx: f32, hy: f32| -> Vec<Vec3> {
        vec![
            Vec3::new(hx, 0.0, z),
            Vec3::new(hx * 0.72, -hy, z),
            Vec3::new(-hx * 0.72, -hy, z),
            Vec3::new(-hx, 0.0, z),
            Vec3::new(-hx * 0.72, hy, z),
            Vec3::new(hx * 0.72, hy, z),
        ]
    };
    let sock_z = edge_span * 0.25;
    let sock_rings = vec![
        socket_ring(sock_z, thickness * 0.65, thickness * 0.92),
        socket_ring(0.0, thickness * 0.74, thickness * 1.02),
        socket_ring(-sock_z, thickness * 0.65, thickness * 0.92),
    ];
    b.push_loft(&sock_rings, true, true);

    // 3. Rear armor-piercing diamond back-spike / hammer fluke along +Y
    let spike_len = head_reach * 0.46;
    let spike_ring = |y: f32, hx: f32, hz: f32, z_curve: f32| -> Vec<Vec3> {
        vec![
            Vec3::new(hx, y, z_curve),
            Vec3::new(0.0, y, z_curve - hz),
            Vec3::new(-hx, y, z_curve),
            Vec3::new(0.0, y, z_curve + hz),
        ]
    };
    let spike_rings = vec![
        spike_ring(thickness * 0.60, thickness * 0.56, edge_span * 0.14, 0.0),
        spike_ring(spike_len * 0.52, thickness * 0.34, edge_span * 0.09, 0.015),
        spike_ring(spike_len, 0.004, 0.004, 0.032),
    ];
    b.push_loft(&spike_rings, true, true);

    b.build()
}

/// Builds a faceted octagonal wheel pommel positioned along local `±Z`.
pub fn build_sword_pommel_mesh(radius: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();
    let ring = |y: f32, r: f32| -> Vec<Vec3> {
        (0..8)
            .map(|i| {
                let a = (i as f32 / 8.0) * TAU;
                Vec3::new(a.cos() * r, y, -a.sin() * r)
            })
            .collect()
    };
    let rings = vec![
        ring(-radius * 0.9, radius * 0.35),
        ring(-radius * 0.35, radius),
        ring(radius * 0.35, radius),
        ring(radius * 0.9, radius * 0.45),
    ];
    b.push_loft(&rings, true, true);
    b.transform_rotation(Quat::from_rotation_x(-FRAC_PI_2));
    b.build()
}

/// Builds a curved medieval heater shield/parrying buckler facing `-Z` with raised center keel
/// and tangents for forged-metal normal maps.
pub fn build_heater_shield_mesh(width: f32, height: f32, depth: f32) -> Mesh {
    let mut b = FacetedMeshBuilder::new();
    let hw = width * 0.5;
    let hh = height * 0.5;
    let hd = depth * 0.5;

    let front = [
        Vec3::new(-hw, hh, -hd * 0.4),
        Vec3::new(0.0, hh + 0.02, -hd * 1.65),
        Vec3::new(hw, hh, -hd * 0.4),
        Vec3::new(hw * 0.92, -hh * 0.10, -hd * 0.4),
        Vec3::new(hw * 0.52, -hh * 0.68, -hd * 0.6),
        Vec3::new(0.0, -hh, -hd * 1.1),
        Vec3::new(-hw * 0.52, -hh * 0.68, -hd * 0.6),
        Vec3::new(-hw * 0.92, -hh * 0.10, -hd * 0.4),
    ];
    let back = [
        Vec3::new(-hw * 0.96, hh * 0.98, hd),
        Vec3::new(0.0, hh, hd * 0.3),
        Vec3::new(hw * 0.96, hh * 0.98, hd),
        Vec3::new(hw * 0.88, -hh * 0.10, hd),
        Vec3::new(hw * 0.48, -hh * 0.66, hd),
        Vec3::new(0.0, -hh * 0.96, hd * 0.7),
        Vec3::new(-hw * 0.48, -hh * 0.66, hd),
        Vec3::new(-hw * 0.88, -hh * 0.10, hd),
    ];

    let front_center = Vec3::new(0.0, hh * 0.08, -hd * 2.15);
    let back_center = Vec3::new(0.0, hh * 0.08, hd * 0.45);
    let n = front.len();
    for i in 0..n {
        let next = (i + 1) % n;
        let uv_i = [0.5 + front[i].x / width, 0.5 - front[i].y / height];
        let uv_n = [0.5 + front[next].x / width, 0.5 - front[next].y / height];
        b.push_tri(front_center, front[next], front[i], [0.5, 0.5], uv_n, uv_i);
        b.push_tri(back_center, back[i], back[next], [0.5, 0.5], uv_i, uv_n);
        b.push_quad(
            front[i],
            front[next],
            back[next],
            back[i],
            [0.0, 1.0],
            [0.0, 0.2],
        );
    }
    b.build()
}

/// Builds a smooth 16-sided fluted Gothic plate cuirass (`y = 0.0` waist to `y = 0.65` gorget)
/// with sculpted pectoral keel, subtle Gothic fluting, and MikkTSpace tangents.
pub fn build_cuirass_mesh(is_boss: bool) -> Mesh {
    let bulk = if is_boss { 1.22 } else { 1.0 };
    let flute = if is_boss { 0.034 } else { 0.018 };
    let rings = vec![
        smooth_armor_ring(
            0.00,
            0.155 * bulk,
            0.115 * bulk,
            0.105 * bulk,
            0.0,
            0.012,
            flute * 0.5,
        ),
        smooth_armor_ring(
            0.13,
            0.145 * bulk,
            0.112 * bulk,
            0.102 * bulk,
            0.0,
            0.020,
            flute,
        ),
        smooth_armor_ring(
            0.26,
            0.175 * bulk,
            0.132 * bulk,
            0.116 * bulk,
            -0.006,
            0.032,
            flute,
        ),
        smooth_armor_ring(
            0.40,
            0.215 * bulk,
            0.146 * bulk,
            0.126 * bulk,
            -0.010,
            0.038,
            flute,
        ),
        smooth_armor_ring(
            0.51,
            0.238 * bulk,
            0.144 * bulk,
            0.128 * bulk,
            -0.010,
            0.032,
            flute * 0.7,
        ),
        smooth_armor_ring(
            0.59,
            0.192 * bulk,
            0.116 * bulk,
            0.112 * bulk,
            0.0,
            0.016,
            0.0,
        ),
        smooth_armor_ring(
            0.66,
            0.102 * bulk,
            0.095 * bulk,
            0.094 * bulk,
            0.0,
            0.012,
            0.0,
        ),
    ];
    build_smooth_loft(&rings, Vec2::new(2.0, 1.5), true, true, None)
}

/// Builds smooth layered armored hip faulds and tassets hanging from the waist belt over the thighs.
pub fn build_tasset_skirt_mesh(is_boss: bool) -> Mesh {
    let bulk = if is_boss { 1.20 } else { 1.0 };
    let rings = vec![
        smooth_armor_ring(
            -0.24,
            0.225 * bulk,
            0.158 * bulk,
            0.154 * bulk,
            0.0,
            0.018,
            0.032,
        ),
        smooth_armor_ring(
            -0.14,
            0.198 * bulk,
            0.142 * bulk,
            0.136 * bulk,
            0.0,
            0.016,
            0.022,
        ),
        smooth_armor_ring(
            -0.04,
            0.176 * bulk,
            0.128 * bulk,
            0.122 * bulk,
            0.0,
            0.014,
            0.012,
        ),
        smooth_armor_ring(
            0.05,
            0.162 * bulk,
            0.122 * bulk,
            0.114 * bulk,
            0.0,
            0.012,
            0.0,
        ),
    ];
    build_smooth_loft(&rings, Vec2::new(2.0, 1.0), true, true, None)
}

/// Builds a smooth sculpted Gothic armet/sallet knight helmet (or tall crowned warden greathelm
/// for Vaelor) with an angled visor prow along `-Z` and clean tangents.
pub fn build_knight_helm_mesh(is_boss: bool) -> Mesh {
    let h = if is_boss { 1.16 } else { 1.0 };
    let rings = vec![
        smooth_armor_ring(0.00, 0.080, 0.084, 0.084, 0.0, 0.018, 0.0),
        smooth_armor_ring(0.06 * h, 0.104, 0.114, 0.106, -0.005, 0.048, 0.012),
        smooth_armor_ring(0.13 * h, 0.114, 0.120, 0.115, -0.006, 0.062, 0.015),
        smooth_armor_ring(0.20 * h, 0.110, 0.114, 0.114, -0.002, 0.038, 0.012),
        smooth_armor_ring(0.27 * h, 0.088, 0.094, 0.098, 0.004, 0.018, 0.008),
        smooth_armor_ring(0.32 * h, 0.036, 0.058, 0.068, 0.008, 0.010, 0.0),
    ];
    build_smooth_loft(&rings, Vec2::new(1.5, 1.2), true, true, None)
}

/// Builds a smooth laminated Gothic shoulder pauldron angled over the left (`-1.0`) or right (`1.0`)
/// deltoid with tiered overlapping lames.
pub fn build_pauldron_mesh(side: f32) -> Mesh {
    let rings = vec![
        smooth_armor_ring(-0.10, 0.092, 0.116, 0.110, 0.0, 0.014, 0.02),
        smooth_armor_ring(-0.02, 0.112, 0.130, 0.124, 0.0, 0.018, 0.02),
        smooth_armor_ring(0.05, 0.102, 0.118, 0.112, 0.0, 0.014, 0.015),
        smooth_armor_ring(0.11, 0.074, 0.088, 0.084, 0.0, 0.010, 0.0),
        smooth_armor_ring(0.15, 0.034, 0.044, 0.040, 0.0, 0.004, 0.0),
    ];
    build_smooth_loft(
        &rings,
        Vec2::new(1.5, 1.0),
        true,
        true,
        Some(Quat::from_rotation_z(-side * 0.42)),
    )
}

/// Builds an imposing, flared dark-iron boss pauldron with a towering gothic ridge wing angled
/// over the left (`-1.0`) or right (`1.0`) shoulder for an unmistakable ominous silhouette.
pub fn build_boss_pauldron_mesh(side: f32) -> Mesh {
    let rings = vec![
        smooth_armor_ring(-0.14, 0.125, 0.152, 0.146, 0.0, 0.024, 0.032),
        smooth_armor_ring(-0.04, 0.152, 0.174, 0.166, 0.0, 0.032, 0.034),
        smooth_armor_ring(0.06, 0.138, 0.158, 0.150, 0.0, 0.026, 0.028),
        smooth_armor_ring(0.15, 0.096, 0.118, 0.112, 0.0, 0.020, 0.018),
        smooth_armor_ring(0.24, 0.038, 0.062, 0.056, 0.0, 0.014, 0.0),
    ];
    build_smooth_loft(
        &rings,
        Vec2::new(1.5, 1.0),
        true,
        true,
        Some(Quat::from_rotation_z(-side * 0.34)),
    )
}

/// Builds a smooth tapered armored limb segment (rerebrace, vambrace, cuisse, or greave)
/// spanning from `y = 0.0` down to `y = -length` with anatomical muscle taper and tangents.
pub fn build_tapered_limb_mesh(
    top_w: f32,
    top_d: f32,
    bot_w: f32,
    bot_d: f32,
    length: f32,
) -> Mesh {
    let mid_w = (top_w + bot_w) * 0.54;
    let mid_d = (top_d + bot_d) * 0.54;
    let rings = vec![
        smooth_armor_ring(-length, bot_w, bot_d, bot_d, 0.0, 0.010, 0.012),
        smooth_armor_ring(
            -length * 0.65,
            mid_w * 0.94,
            mid_d * 0.94,
            mid_d * 0.94,
            0.0,
            0.014,
            0.015,
        ),
        smooth_armor_ring(
            -length * 0.30,
            mid_w * 1.04,
            mid_d * 1.04,
            mid_d * 1.04,
            0.0,
            0.014,
            0.015,
        ),
        smooth_armor_ring(0.0, top_w, top_d, top_d, 0.0, 0.010, 0.010),
    ];
    build_smooth_loft(&rings, Vec2::new(1.2, 1.2), true, true, None)
}

/// Builds a sculpted diamond-beveled knee poleyn or elbow couter armor guard.
pub fn build_joint_guard_mesh(radius: f32) -> Mesh {
    let rings = vec![
        smooth_armor_ring(
            -radius,
            radius * 0.56,
            radius * 0.66,
            radius * 0.46,
            0.0,
            0.028,
            0.0,
        ),
        smooth_armor_ring(
            0.0,
            radius * 0.96,
            radius * 1.08,
            radius * 0.74,
            0.0,
            0.044,
            0.0,
        ),
        smooth_armor_ring(
            radius,
            radius * 0.56,
            radius * 0.66,
            radius * 0.46,
            0.0,
            0.028,
            0.0,
        ),
    ];
    build_smooth_loft(&rings, Vec2::new(1.0, 1.0), true, true, None)
}

/// Builds a grounded armored medieval sabaton boot extending forward along `-Z` with pointed toe-cap.
pub fn build_sabaton_boot_mesh() -> Mesh {
    let rings = vec![
        smooth_armor_ring(0.00, 0.070, 0.172, 0.078, -0.04, 0.042, 0.0),
        smooth_armor_ring(0.05, 0.066, 0.140, 0.072, -0.03, 0.030, 0.01),
        smooth_armor_ring(0.115, 0.058, 0.070, 0.066, 0.0, 0.010, 0.0),
    ];
    build_smooth_loft(&rings, Vec2::new(1.0, 1.0), true, true, None)
}

/// Builds an organically draped, multi-fold tattered Gothic knight cape hanging from `y = 0`
/// to `y = -length` with rippled cloth pleats and ragged torn bottom hem.
pub fn build_cape_mesh(top_width: f32, bottom_width: f32, length: f32) -> Mesh {
    let cols = 10_usize;
    let rows = 7_usize;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity((rows + 1) * (cols + 1));
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity((rows + 1) * (cols + 1));
    let mut indices: Vec<u32> = Vec::with_capacity(rows * cols * 6);

    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        let width = top_width + (bottom_width - top_width) * v.powf(0.85);
        for c in 0..=cols {
            let u = c as f32 / cols as f32;
            let x_norm = u * 2.0 - 1.0; // [-1, 1]
            let x = x_norm * width * 0.5;
            // Tattered torn hem modulation at bottom row
            let tatter = if r == rows {
                0.08 * (u * 5.0 * PI).sin().abs() + 0.04 * (u * 9.0 * PI).cos()
            } else {
                0.0
            };
            let y = -v * length + tatter;
            // Organic cloth drape + vertical pleated ripples growing toward the bottom
            let fold =
                (u * 4.0 * PI).sin() * 0.032 * v + (x_norm * x_norm) * 0.045 * (1.0 - v * 0.5);
            let z = 0.02 + v * 0.16 + fold;
            positions.push([x, y, z]);
            uvs.push([u * 1.5, v * 2.0]);
        }
    }

    let stride = (cols + 1) as u32;
    for r in 0..rows as u32 {
        for c in 0..cols as u32 {
            let a = r * stride + c;
            let b = a + 1;
            let d = (r + 1) * stride + c;
            let e = d + 1;
            indices.extend_from_slice(&[a, d, e, a, e, b]);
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
    finalize_with_tangents(mesh)
}

/// Builds a razor-tapered crescent blade-slash ribbon spanning `arc_radians` in the XZ plane
/// (for Dark Souls 3 ember/steel swing arcs instead of closed torus rings).
pub fn build_slash_crescent_mesh(inner_radius: f32, outer_radius: f32, arc_radians: f32) -> Mesh {
    let segs = 24_usize;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity((segs + 1) * 2);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity((segs + 1) * 2);
    let mut uvs: Vec<[f32; 2]> = Vec::with_capacity((segs + 1) * 2);
    let mut indices: Vec<u32> = Vec::with_capacity(segs * 6);

    let start_a = -arc_radians * 0.5;
    for i in 0..=segs {
        let t = i as f32 / segs as f32;
        let a = start_a + t * arc_radians;
        // Crescent taper: razor-thin at leading/trailing tips, full blade width in the middle
        let width_taper = (t * PI).sin().powf(0.65);
        let r_mid = (inner_radius + outer_radius) * 0.5;
        let half_w = (outer_radius - inner_radius) * 0.5 * width_taper;
        let r_in = r_mid - half_w;
        let r_out = r_mid + half_w;
        let (ca, sa) = (a.cos(), a.sin());

        positions.push([ca * r_in, 0.0, sa * r_in]);
        normals.push([0.0, 1.0, 0.0]);
        uvs.push([t, 0.0]);

        positions.push([ca * r_out, 0.0, sa * r_out]);
        normals.push([0.0, 1.0, 0.0]);
        uvs.push([t, 1.0]);
    }

    for i in 0..segs as u32 {
        let base = i * 2;
        indices.extend_from_slice(&[base, base + 2, base + 3, base, base + 3, base + 1]);
    }

    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// Builds a faceted 10-sided Dark Souls 3–style Estus Flask glass bottle along `+Y`
/// (from flat base at `y = -0.075` up to a flared lip at `y = +0.115`).
pub fn build_estus_flask_bottle_mesh() -> Mesh {
    let segs = 10_usize;
    let profile: &[(f32, f32)] = &[
        (-0.075, 0.036), // flat base
        (-0.055, 0.052), // lower chamfer
        (-0.010, 0.058), // wide faceted belly
        (0.032, 0.048),  // upper shoulder
        (0.062, 0.024),  // neck base
        (0.098, 0.021),  // slender neck
        (0.115, 0.029),  // flared bottle lip
    ];

    let mut rings = Vec::with_capacity(profile.len());
    for &(y, r) in profile {
        let mut ring = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = (i as f32 / segs as f32) * TAU;
            ring.push(Vec3::new(a.cos() * r, y, a.sin() * r));
        }
        rings.push(ring);
    }

    let mut builder = FacetedMeshBuilder::new();
    builder.push_loft(&rings, true, true);
    builder.build()
}

/// Builds the forged dark-iron collar and lip rim wrapping the Estus Flask's neck.
pub fn build_estus_flask_rim_mesh() -> Mesh {
    let segs = 10_usize;
    let profile: &[(f32, f32)] = &[
        (0.060, 0.027),
        (0.072, 0.031),
        (0.084, 0.026),
        (0.104, 0.025),
        (0.118, 0.033),
        (0.124, 0.026),
    ];

    let mut rings = Vec::with_capacity(profile.len());
    for &(y, r) in profile {
        let mut ring = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = (i as f32 / segs as f32) * TAU;
            ring.push(Vec3::new(a.cos() * r, y, a.sin() * r));
        }
        rings.push(ring);
    }

    let mut builder = FacetedMeshBuilder::new();
    builder.push_loft(&rings, true, true);
    builder.build()
}

/// Builds the glowing golden-orange inner Estus liquid core nested inside the glass bottle.
pub fn build_estus_flask_liquid_mesh() -> Mesh {
    let segs = 10_usize;
    let profile: &[(f32, f32)] = &[
        (-0.064, 0.029),
        (-0.048, 0.043),
        (-0.008, 0.048),
        (0.028, 0.039),
        (0.050, 0.022),
    ];

    let mut rings = Vec::with_capacity(profile.len());
    for &(y, r) in profile {
        let mut ring = Vec::with_capacity(segs);
        for i in 0..segs {
            let a = (i as f32 / segs as f32) * TAU;
            ring.push(Vec3::new(a.cos() * r, y, a.sin() * r));
        }
        rings.push(ring);
    }

    let mut builder = FacetedMeshBuilder::new();
    builder.push_loft(&rings, true, true);
    builder.build()
}
