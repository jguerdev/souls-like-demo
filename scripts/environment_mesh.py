"""
Mesh helpers for `build_environment_models.py`. Runs inside Blender (`bpy`, `numpy`).

Geometry is authored in game space (+Y up, -Z north) and converted on the way into Blender.
"""

from __future__ import annotations

from pathlib import Path

import bmesh
import bpy
import numpy as np

STONE_TILE_M = 2.5  # Matches WORLD_STONE_TILE_M in src/arena/architecture.rs.


def to_blender(points: np.ndarray) -> np.ndarray:
    return np.stack([points[..., 0], -points[..., 2], points[..., 1]], axis=-1)


# ── Noise ────────────────────────────────────────────────────────────────────


def hash01(*coords, seed: int = 0) -> np.ndarray:
    """Hashes integer lattice coordinates to [0, 1)."""
    h = np.uint64(seed * 7919 + 1469598103)
    for k, c in enumerate(coords):
        c = np.asarray(c).astype(np.int64).astype(np.uint64)
        h = (h ^ (c * np.uint64(0x9E3779B97F4A7C15 + 2 * k))) * np.uint64(0xBF58476D1CE4E5B9)
        h = h ^ (h >> np.uint64(29))
    return (h >> np.uint64(40)).astype(np.float64) / float(1 << 24)


def value_noise(p: np.ndarray, seed: int = 0) -> np.ndarray:
    """Smooth noise in [0, 1] at 3D points (..., 3)."""
    i = np.floor(p)
    f = p - i
    u = f * f * f * (f * (f * 6 - 15) + 10)
    i = i.astype(np.int64)
    out = 0.0
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                w = np.ones(p.shape[:-1])
                for axis, d in enumerate((dx, dy, dz)):
                    w = w * (u[..., axis] if d else 1 - u[..., axis])
                out = out + w * hash01(i[..., 0] + dx, i[..., 1] + dy, i[..., 2] + dz, seed=seed)
    return out


def fbm(p: np.ndarray, octaves: int = 4, seed: int = 0) -> np.ndarray:
    """Fractal noise, roughly in [-0.5, 0.5]."""
    total, amp, norm = 0.0, 1.0, 0.0
    for o in range(octaves):
        total = total + amp * (value_noise(p * 2.03**o + 17.3 * o, seed + o) - 0.5)
        norm += amp
        amp *= 0.5
    return total / norm


# ── Block-cut masonry ────────────────────────────────────────────────────────


def cut_stones(along: np.ndarray, around: np.ndarray, course: float, stone: float, seed: int):
    """
    Lays staggered blocks over a surface measured in meters. Returns the distance to the nearest
    joint and a per-stone random value. `around` must span a whole number of stones to close.
    """
    row = np.floor(along / course)
    shifted = around / stone + np.where(row.astype(int) % 2 == 0, 0.0, 0.5)
    count = int(round(around.max() / stone))
    col = np.floor(shifted).astype(int) % max(count, 1)
    d_row = np.abs(along / course - np.round(along / course)) * course
    d_col = np.abs(shifted - np.round(shifted)) * stone
    return np.minimum(d_row, d_col), hash01(row, col, seed=seed)


def weather(
    base: np.ndarray,
    course: float,
    stone: float,
    seed: int,
    groove: float = 0.034,
    damage: float = 1.0,
) -> tuple[np.ndarray, np.ndarray]:
    """
    Cuts a smooth (rows, columns, 3) surface into worn blocks: joints, uneven faces, chipped
    edges, and erosion. The first and last columns must coincide. Returns points and a 0..1 shade
    that darkens the joints and varies per stone.
    """
    step_v = np.linalg.norm(np.diff(base, axis=0), axis=-1).mean(axis=1)
    along = np.concatenate([[0.0], np.cumsum(step_v)])[:, None] * np.ones(base.shape[1])
    step_u = np.linalg.norm(np.diff(base, axis=1), axis=-1).mean(axis=0)
    around = np.concatenate([[0.0], np.cumsum(step_u)])[None, :] * np.ones((base.shape[0], 1))
    stones = max(round(around.max() / stone), 1)
    joint, tone = cut_stones(along, around, course, around.max() / stones, seed)

    du = np.gradient(base, axis=1)
    du[:, 0] = du[:, -1] = base[:, 1] - base[:, -2]
    dv = np.gradient(base, axis=0)
    normal = np.cross(du, dv)
    normal /= np.maximum(np.linalg.norm(normal, axis=-1, keepdims=True), 1e-9)

    broad = fbm(base * 0.9, 3, seed + 3)
    rough = fbm(base * 4.5, 4, seed + 11)
    chip = np.clip(fbm(base * 2.6, 3, seed + 29) * 2.0 - 0.12, 0.0, 1.0)
    edge = np.clip(1.0 - joint / 0.05, 0.0, 1.0)
    near_edge = np.clip(1.0 - joint / 0.20, 0.0, 1.0)
    offset = (
        -groove * edge**1.5
        + (tone - 0.5) * 0.030
        + broad * 0.05
        + rough * 0.026
        - damage * chip * near_edge * 0.20
    )
    offset[:, -1] = offset[:, 0]
    shade = np.clip(1.0 - 0.62 * edge - 0.45 * chip * near_edge, 0.2, 1.0)
    shade = shade * (0.80 + 0.34 * tone)
    shade[:, -1] = shade[:, 0]
    return base + normal * offset[..., None], np.clip(shade, 0.12, 1.0)


def arc_uvs(base: np.ndarray) -> np.ndarray:
    """World-scale UVs following the surface, so stone texels never stretch."""
    step_u = np.linalg.norm(np.diff(base, axis=1), axis=-1).mean(axis=0)
    step_v = np.linalg.norm(np.diff(base, axis=0), axis=-1).mean(axis=1)
    u = np.concatenate([[0.0], np.cumsum(step_u)]) / STONE_TILE_M
    # A whole number of repeats hides the seam.
    u *= max(round(u[-1]), 1) / u[-1]
    v = np.concatenate([[0.0], np.cumsum(step_v)]) / STONE_TILE_M
    return np.stack(np.broadcast_arrays(u[None, :], v[:, None]), axis=-1)


# ── Blender objects ──────────────────────────────────────────────────────────


def grid_object(
    name: str, points: np.ndarray, uvs: np.ndarray, shade: np.ndarray, material: str
) -> bpy.types.Object:
    """Builds a smooth-shaded object from a (rows, columns) grid. `shade` is (r, c) or (r, c, 3)."""
    rows, cols = points.shape[:2]
    index = np.arange(rows * cols).reshape(rows, cols)
    quads = np.stack(
        [index[:-1, :-1], index[:-1, 1:], index[1:, 1:], index[1:, :-1]], axis=-1
    ).reshape(-1, 4)
    mesh = bpy.data.meshes.new(name)
    mesh.vertices.add(rows * cols)
    mesh.vertices.foreach_set("co", to_blender(points).reshape(-1))
    mesh.loops.add(quads.size)
    mesh.loops.foreach_set("vertex_index", quads.reshape(-1))
    mesh.polygons.add(len(quads))
    mesh.polygons.foreach_set("loop_start", np.arange(0, quads.size, 4))
    mesh.update(calc_edges=True)
    mesh.uv_layers.new(name="UVMap").data.foreach_set(
        "uv", uvs.reshape(-1, 2)[quads.reshape(-1)].reshape(-1)
    )
    set_colors(mesh, shade.reshape(rows * cols, -1))
    # UVs live on face corners, so welding a closed surface removes its shading seam.
    bm = bmesh.new()
    bm.from_mesh(mesh)
    bmesh.ops.remove_doubles(bm, verts=bm.verts[:], dist=1e-5)
    bm.to_mesh(mesh)
    bm.free()
    mesh.polygons.foreach_set("use_smooth", np.ones(len(mesh.polygons), bool))
    mesh.materials.append(named_material(material))
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(obj)
    return obj


def set_colors(mesh: bpy.types.Mesh, rgb: np.ndarray) -> None:
    """Writes linear per-vertex colors, which the game multiplies into the base color."""
    if "Color" in mesh.color_attributes:
        mesh.color_attributes.remove(mesh.color_attributes["Color"])
    rgba = np.ones((len(mesh.vertices), 4), np.float32)
    rgba[:, :3] = rgb
    layer = mesh.color_attributes.new("Color", "FLOAT_COLOR", "POINT")
    layer.data.foreach_set("color", rgba.reshape(-1))
    mesh.color_attributes.active_color = layer


def named_material(name: str) -> bpy.types.Material:
    return bpy.data.materials.get(name) or bpy.data.materials.new(name)


def activate(obj: bpy.types.Object) -> None:
    bpy.ops.object.select_all(action="DESELECT")
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj


def simplify(obj: bpy.types.Object, triangles: int, keep_normals: bool = True) -> None:
    """Reduces `obj` to about `triangles`, copying the detailed normals onto the result."""
    current = sum(len(p.vertices) - 2 for p in obj.data.polygons)
    if current <= triangles:
        return
    detailed = obj.copy()
    detailed.data = obj.data.copy()
    bpy.context.scene.collection.objects.link(detailed)
    activate(obj)
    mod = obj.modifiers.new("Decimate", "DECIMATE")
    mod.ratio = triangles / current
    mod.use_collapse_triangulate = True
    bpy.ops.object.modifier_apply(modifier=mod.name)
    if keep_normals:
        mod = obj.modifiers.new("Normals", "DATA_TRANSFER")
        mod.object = detailed
        mod.use_loop_data = True
        mod.data_types_loops = {"CUSTOM_NORMAL"}
        mod.loop_mapping = "POLYINTERP_NEAREST"
        bpy.ops.object.modifier_apply(modifier=mod.name)
    bpy.data.objects.remove(detailed)


def join(objects: list[bpy.types.Object], name: str) -> bpy.types.Object:
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]
    if len(objects) > 1:
        bpy.ops.object.join()
    objects[0].name = objects[0].data.name = name
    return objects[0]


def apply_transform(obj: bpy.types.Object) -> None:
    activate(obj)
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)


def import_parts(path: Path) -> list[bpy.types.Object]:
    """Imports a glTF source and returns its meshes with their transforms applied."""
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=str(path))
    added = [o for o in bpy.data.objects if o not in before]
    parts = [o for o in added if o.type == "MESH"]
    for obj in parts:
        world = obj.matrix_world.copy()
        obj.parent = None
        obj.matrix_world = world
        apply_transform(obj)
        # One UV layer under a shared name, so joined pieces keep using the same one.
        layers = obj.data.uv_layers
        for name in [layer.name for layer in layers if layer != layers.active]:
            layers.remove(layers[name])
        layers.active.name = "UVMap"
    for obj in added:
        if obj.type != "MESH":
            bpy.data.objects.remove(obj)
    return parts


def bounds(obj: bpy.types.Object) -> tuple[np.ndarray, np.ndarray]:
    """Lowest and highest corner in Blender space."""
    co = vertices(obj)
    return co.min(axis=0), co.max(axis=0)


def vertices(obj: bpy.types.Object) -> np.ndarray:
    co = np.empty(len(obj.data.vertices) * 3, np.float32)
    obj.data.vertices.foreach_get("co", co)
    return co.reshape(-1, 3)


def set_vertices(obj: bpy.types.Object, co: np.ndarray) -> None:
    obj.data.vertices.foreach_set("co", co.astype(np.float32).reshape(-1))
    obj.data.update()


def cut_below(obj: bpy.types.Object, height: float) -> None:
    """Removes everything under `height` (Blender Z)."""
    bm = bmesh.new()
    bm.from_mesh(obj.data)
    bmesh.ops.bisect_plane(
        bm,
        geom=bm.verts[:] + bm.edges[:] + bm.faces[:],
        plane_co=(0, 0, height),
        plane_no=(0, 0, 1),
        clear_inner=True,
    )
    bm.to_mesh(obj.data)
    bm.free()


def export(obj: bpy.types.Object, path: Path) -> None:
    """Writes `obj` alone as a texture-free `.glb` with tangents; the game assigns materials."""
    activate(obj)
    path.parent.mkdir(parents=True, exist_ok=True)
    bpy.ops.export_scene.gltf(
        filepath=str(path),
        export_format="GLB",
        use_selection=True,
        export_materials="PLACEHOLDER",
        export_tangents=True,
        export_vertex_color="ACTIVE",
        export_all_vertex_colors=False,
        export_animations=False,
        export_yup=True,
    )
    triangles = sum(len(p.vertices) - 2 for p in obj.data.polygons)
    lo, hi = bounds(obj)
    print(
        f"[build] {path.name}: {triangles} tris, {path.stat().st_size / 1024:.0f} KiB, "
        f"size x={hi[0] - lo[0]:.2f} y={hi[2] - lo[2]:.2f} z={hi[1] - lo[1]:.2f}, "
        f"slots={[m.name for m in obj.data.materials]}"
    )
