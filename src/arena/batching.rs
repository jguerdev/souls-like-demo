use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use bevy::prelude::*;

/// Merges multiple static same-material Bevy [`Mesh`] instances into a single batched [`Mesh`],
/// accurately transforming positions, inverse-transpose normals, MikkTSpace tangents (including
/// handedness under mirrored transforms), UVs, and triangle indices.
#[derive(Debug, Default)]
pub struct StaticMeshBatcher {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    tangents: Vec<[f32; 4]>,
    indices: Vec<u32>,
    instance_count: usize,
}

impl StaticMeshBatcher {
    /// Creates an empty static mesh batcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of mesh instances merged into this batch so far.
    pub fn instance_count(&self) -> usize {
        self.instance_count
    }

    /// Returns `true` if no geometry has been added yet.
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    /// Returns total accumulated vertex count.
    pub fn vertex_count(&self) -> usize {
        self.positions.len()
    }

    /// Returns total accumulated triangle count.
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Appends `mesh` baked with `transform` into the combined batch.
    /// Returns `false` if `mesh` lacks `Float32x3` positions or uses a non-`TriangleList` topology.
    pub fn push_mesh(&mut self, mesh: &Mesh, transform: Transform) -> bool {
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return false;
        }
        let Some(VertexAttributeValues::Float32x3(src_positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return false;
        };
        if src_positions.is_empty() {
            return false;
        }

        let src_normals = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
            Some(VertexAttributeValues::Float32x3(v)) if v.len() == src_positions.len() => Some(v),
            _ => None,
        };
        let src_uvs = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
            Some(VertexAttributeValues::Float32x2(v)) if v.len() == src_positions.len() => Some(v),
            _ => None,
        };
        let src_tangents = match mesh.attribute(Mesh::ATTRIBUTE_TANGENT) {
            Some(VertexAttributeValues::Float32x4(v)) if v.len() == src_positions.len() => Some(v),
            _ => None,
        };

        let mat = transform.to_matrix();
        let linear = Mat3::from_mat4(mat);
        let det = linear.determinant();
        let normal_mat = if det.abs() > 1e-8 {
            linear.inverse().transpose()
        } else {
            Mat3::IDENTITY
        };
        let flip_handedness = det < 0.0;
        let handedness_sign = if flip_handedness { -1.0 } else { 1.0 };

        let base_vertex = self.positions.len() as u32;
        let count = src_positions.len();
        self.positions.reserve(count);
        self.normals.reserve(count);
        self.uvs.reserve(count);
        self.tangents.reserve(count);

        for i in 0..count {
            let p = mat.transform_point3(Vec3::from_array(src_positions[i]));
            let n_raw = src_normals.map_or(Vec3::Y, |v| Vec3::from_array(v[i]));
            let n = (normal_mat * n_raw).normalize_or(Vec3::Y);
            let uv = src_uvs.map_or([0.0, 0.0], |v| v[i]);

            let tangent = if let Some(t_arr) = src_tangents {
                let t = t_arr[i];
                let t_world = linear * Vec3::new(t[0], t[1], t[2]);
                let ortho = (t_world - n * t_world.dot(n)).normalize_or_zero();
                let dir = if ortho.length_squared() > 1e-6 {
                    ortho
                } else {
                    fallback_tangent(n)
                };
                [dir.x, dir.y, dir.z, t[3] * handedness_sign]
            } else {
                let dir = fallback_tangent(n);
                [dir.x, dir.y, dir.z, handedness_sign]
            };

            self.positions.push(p.to_array());
            self.normals.push(n.to_array());
            self.uvs.push(uv);
            self.tangents.push(tangent);
        }

        match mesh.indices() {
            Some(Indices::U32(src_idx)) => {
                self.indices.reserve(src_idx.len());
                if flip_handedness {
                    for tri in src_idx.as_chunks::<3>().0 {
                        self.indices.extend_from_slice(&[
                            base_vertex + tri[0],
                            base_vertex + tri[2],
                            base_vertex + tri[1],
                        ]);
                    }
                } else {
                    for &idx in src_idx {
                        self.indices.push(base_vertex + idx);
                    }
                }
            }
            Some(Indices::U16(src_idx)) => {
                self.indices.reserve(src_idx.len());
                if flip_handedness {
                    for tri in src_idx.as_chunks::<3>().0 {
                        self.indices.extend_from_slice(&[
                            base_vertex + tri[0] as u32,
                            base_vertex + tri[2] as u32,
                            base_vertex + tri[1] as u32,
                        ]);
                    }
                } else {
                    for &idx in src_idx {
                        self.indices.push(base_vertex + idx as u32);
                    }
                }
            }
            None => {
                self.indices.reserve(count);
                if flip_handedness {
                    for i in (0..count as u32).step_by(3) {
                        if i + 2 < count as u32 {
                            self.indices.extend_from_slice(&[
                                base_vertex + i,
                                base_vertex + i + 2,
                                base_vertex + i + 1,
                            ]);
                        }
                    }
                } else {
                    for i in 0..count as u32 {
                        self.indices.push(base_vertex + i);
                    }
                }
            }
        }

        self.instance_count += 1;
        true
    }

    /// Consumes the batcher and produces a single ready-to-render Bevy [`Mesh`].
    pub fn build(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        );
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, self.tangents);
        mesh.insert_indices(Indices::U32(self.indices));
        mesh
    }
}

/// Computes a deterministic unit tangent orthogonal to `normal` when source tangents are absent.
fn fallback_tangent(normal: Vec3) -> Vec3 {
    let ref_axis = if normal.y.abs() < 0.95 {
        Vec3::Y
    } else {
        Vec3::X
    };
    ref_axis.cross(normal).normalize_or(Vec3::X)
}

/// Quadrant names for [`SpatialSectorBatcher`] (`NE`, `NW`, `SE`, `SW` in arena XZ coordinates).
pub const SECTOR_QUADRANT_NAMES: [&str; 4] = ["NE", "NW", "SE", "SW"];

/// Partitions static same-material arena props into 4 spatial XZ quadrants (`NE`, `NW`, `SE`, `SW`)
/// based on each instance's world XZ center. Keeps draw calls tiny while enabling Bevy's frustum
/// and directional/point shadow culling to discard 50–75% of off-screen arena geometry.
#[derive(Debug, Default)]
pub struct SpatialSectorBatcher {
    sectors: [StaticMeshBatcher; 4],
}

impl SpatialSectorBatcher {
    /// Creates an empty 4-quadrant spatial batcher.
    pub fn new() -> Self {
        Self::default()
    }

    /// Maps an XZ position to its quadrant index: `0 = NE (+x,-z)`, `1 = NW (-x,-z)`,
    /// `2 = SE (+x,+z)`, `3 = SW (-x,+z)`.
    #[inline]
    pub fn quadrant_index(x: f32, z: f32) -> usize {
        match (x >= 0.0, z >= 0.0) {
            (true, false) => 0,  // NE
            (false, false) => 1, // NW
            (true, true) => 2,   // SE
            (false, true) => 3,  // SW
        }
    }

    /// Appends `mesh` with `transform` into the quadrant matching `transform.translation`'s XZ center.
    pub fn push_mesh(&mut self, mesh: &Mesh, transform: Transform) -> bool {
        let idx = Self::quadrant_index(transform.translation.x, transform.translation.z);
        self.sectors[idx].push_mesh(mesh, transform)
    }

    /// Returns total merged mesh instances across all 4 quadrants.
    pub fn instance_count(&self) -> usize {
        self.sectors.iter().map(|s| s.instance_count()).sum()
    }

    /// Returns the number of non-empty quadrants.
    pub fn non_empty_sector_count(&self) -> usize {
        self.sectors.iter().filter(|s| !s.is_empty()).count()
    }

    /// Consumes the spatial batcher and returns `(quadrant_suffix, Mesh)` for each non-empty sector.
    pub fn build_sectors(self) -> Vec<(&'static str, Mesh)> {
        self.sectors
            .into_iter()
            .enumerate()
            .filter(|(_, batch)| !batch.is_empty())
            .map(|(idx, batch)| (SECTOR_QUADRANT_NAMES[idx], batch.build()))
            .collect()
    }
}
