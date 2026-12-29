"""
Composes the scenery outside the arena for `build_environment_models.py` (runs inside Blender).

Nothing here collides, so everything keeps clear of the walkable strip in
assets/levels/ashbound.ron: |x| < 9 for z between -85 and 81. The ground under the open ramps is a
chasm deeper than the kill floor (y = -30), so a falling player never passes through visible ground.
"""

from __future__ import annotations

from pathlib import Path

import bmesh
import bpy
import numpy as np

from environment_mesh import (
    apply_transform,
    bounds,
    export,
    fbm,
    grid_object,
    import_parts,
    join,
    named_material,
    set_colors,
    set_vertices,
    simplify,
    vertices,
)

HALF_EXTENT = 430.0
CELLS = 640
ROCK_TILE_M = 27.0  # Size of a rock texture tile at MID_RADIUS.
MID_RADIUS = 120.0

# Material slots of vista.glb, in the order src/arena/scenery.rs assigns them.
SLOTS = ("terrain", "fort_wall", "fort_trim", "cliff", "bark")

# (piece, x, z, base y, yaw degrees, scale, height scale). Towers and walls of the ruined citadel.
CITADEL = (
    # Northwest keep, framed by the apse and lit from behind.
    ("tower_round", -46, -62, -14, 20, 1.15, 1.75),
    ("wall_thick_straight_02", -58, -50, -14, 40, 1.1, 1.6),
    ("tower_round", -70, -38, -16, 75, 1.0, 1.5),
    ("wall_thick_end_02", -34, -70, -15, 10, 1.2, 1.5),
    ("tower_round", -60, -84, -10, 0, 0.8, 3.1),
    # Northeast bastion.
    ("tower_round", 42, -70, -15, 200, 1.0, 1.7),
    ("wall_walkway_straight_01", 53, -58, -15, 140, 1.15, 1.9),
    ("tower_round", 66, -46, -18, 130, 1.25, 1.55),
    ("tower_round", 58, -96, -12, 60, 0.85, 3.0),
    ("wall_thick_end_01", 32, -84, -15, 175, 1.2, 1.7),
    # Lone watchtowers on the flanks and behind the approach.
    ("tower_round", -84, 24, -18, 10, 0.9, 1.9),
    ("tower_round", 80, 34, -18, 90, 0.95, 1.8),
    ("wall_thin_gate_01", 74, 18, -18, 15, 1.4, 1.6),
    ("tower_round", -44, 88, -22, 45, 1.0, 1.8),
    ("tower_round", 50, 96, -22, 160, 0.9, 2.0),
)

# (source index, x, z, yaw degrees, height in meters)
TREES = (
    (0, -29.5, -16.0, 20, 9.5), (1, -31.0, 6.0, 130, 8.0),
    (0, -38.0, -27.0, 60, 13.0), (0, -27.5, 17.5, 220, 8.5),
    (1, 28.8, -17.0, 300, 8.5), (0, 31.5, 3.5, 80, 9.0),
    (0, 40.0, -24.0, 200, 12.5), (1, 27.5, 18.5, 10, 7.5),
    (0, -18.5, -30.0, 160, 9.0), (1, 19.5, -30.5, 250, 8.8),
    (0, -20.0, 31.0, 45, 8.0), (1, 21.0, 32.0, 100, 7.6),
)
TREE_SOURCES = ("tree_small_02", "island_tree_01")

# Rock under the walkable platforms: (x, z, top y, width, length).
SUPPORTS = (
    (0.0, 74.0, -7.1, 14.0, 14.0), (0.0, 50.0, -4.1, 18.0, 16.0), (0.0, 29.0, -0.7, 9.0, 12.0),
    (0.0, -29.0, -0.7, 9.0, 12.0), (0.0, -56.0, -5.1, 14.0, 18.0), (0.0, -80.0, -2.1, 10.0, 10.0),
)


def smoothstep(lo: float, hi: float, x: np.ndarray) -> np.ndarray:
    t = np.clip((x - lo) / (hi - lo), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def ridged(x: np.ndarray, z: np.ndarray, scale: float, octaves: int, seed: int) -> np.ndarray:
    """Sharp-crested mountain noise in [0, 1]."""
    total, amp, weight = 0.0, 0.5, 1.0
    p = np.stack([x / scale, np.full_like(x, seed * 3.7), z / scale], axis=-1)
    for o in range(octaves):
        n = 1.0 - np.abs(fbm(p * 2.05**o, 1, seed + o) * 2.0)
        n = n**2 * weight
        weight = np.clip(n * 1.6, 0.0, 1.0)
        total = total + amp * n
        amp *= 0.5
    return total


def erode(height: np.ndarray, cell: float, drops: int, steps: int, seed: int) -> np.ndarray:
    """Droplet erosion, many drops at a time: carves gullies and fills their feet with scree."""
    rng = np.random.default_rng(seed)
    h = height / cell
    n = h.shape[0]
    for _ in range(12):
        pos = rng.uniform(2, n - 3, (drops, 2))
        vel = np.zeros((drops, 2))
        load, speed = np.zeros(drops), np.ones(drops)
        for step in range(steps):
            i = pos.astype(int)
            f = pos - i
            a, b = h[i[:, 0], i[:, 1]], h[i[:, 0] + 1, i[:, 1]]
            c, d = h[i[:, 0], i[:, 1] + 1], h[i[:, 0] + 1, i[:, 1] + 1]
            grad = np.stack([(b - a) * (1 - f[:, 1]) + (d - c) * f[:, 1],
                             (c - a) * (1 - f[:, 0]) + (d - b) * f[:, 0]], axis=-1)
            vel = vel * 0.35 - grad * 0.65
            norm = np.linalg.norm(vel, axis=1, keepdims=True)
            direction = vel / np.maximum(norm, 1e-6)
            slope = np.linalg.norm(grad, axis=1)
            speed = np.sqrt(np.clip(speed**2 * 0.92 + slope * 0.9, 0.0, 9.0))
            capacity = np.minimum(slope, 1.6) * speed * 0.22 * (1 - step / steps)
            change = np.clip((load - capacity) * np.where(load > capacity, 0.30, 0.28), -0.06, 0.06)
            load -= change
            for di, dj, w in ((0, 0, (1 - f[:, 0]) * (1 - f[:, 1])), (1, 0, f[:, 0] * (1 - f[:, 1])),
                              (0, 1, (1 - f[:, 0]) * f[:, 1]), (1, 1, f[:, 0] * f[:, 1])):
                np.add.at(h, (i[:, 0] + di, i[:, 1] + dj), change * w)
            pos = np.clip(pos + direction, 1, n - 3)
    return h * cell


def landscape() -> tuple[np.ndarray, np.ndarray, np.ndarray]:
    axis = np.linspace(-HALF_EXTENT, HALF_EXTENT, CELLS)
    x, z = np.meshgrid(axis, axis, indexing="ij")
    warp = fbm(np.stack([x / 90, 0 * x, z / 90], -1), 5, 5) * 60
    r = np.hypot(x + warp, z + warp * 0.6)
    peaks = ridged(x + warp, z - warp, 150.0, 6, 21)
    near = smoothstep(92, 165, r) * (1 - 0.55 * smoothstep(190, 250, r))
    far = smoothstep(215, 330, r)
    # A lower saddle where the light breaks through behind the apse.
    toward_light = np.clip((-x * 0.507 - z * 0.862) / np.maximum(np.hypot(x, z), 1), 0, 1) ** 8
    height = -44 + near * (22 + 92 * peaks) * (1 - 0.42 * toward_light)
    height += far * (40 + 120 * peaks) * (1 - 0.30 * toward_light)
    height += fbm(np.stack([x / 34, 0 * x, z / 34], -1), 4, 9) * 11
    height = erode(height, axis[1] - axis[0], 22000, 40, 4)
    # Break the smooth faces into crags, most where the ground is steep.
    steep = np.hypot(*np.gradient(height, axis[1] - axis[0]))
    crags = ridged(x + warp * 0.4, z + warp * 0.3, 30.0, 4, 57) - 0.42
    height += crags * 17 * smoothstep(0.35, 1.3, steep)

    # The crag that carries the arena.
    d = np.hypot(x, z) + fbm(np.stack([x / 9, 0 * x, z / 9], -1), 4, 31) * 13
    crag = np.interp(d, [22, 29, 36, 46, 62, 80], [-2.6, -3.4, -7.0, -17.0, -30.0, -46.0])
    crag += fbm(np.stack([x / 5, 0 * x, z / 5], -1), 4, 33) * 2.6
    height = np.maximum(height, crag)
    # A rocky mount under every tower and wall of the citadel.
    rough = fbm(np.stack([x / 8, 0 * x, z / 8], -1), 4, 35) * 9
    for _, cx, cz, base, _, scale, _ in CITADEL:
        away = np.hypot(x - cx, z - cz) + rough - 8.5 * scale
        height = np.maximum(height, base + 1.5 - 1.15 * np.clip(away, 0, None) + rough * 0.15)
    # The chasm the walkways cross.
    strip = smoothstep(24, 13, np.abs(x) + fbm(np.stack([x / 11, 0 * x, z / 11], -1), 3, 37) * 9)
    strip *= smoothstep(31, 37, np.abs(z)) * smoothstep(104, 92, np.abs(z))
    height = height * (1 - strip) + np.minimum(height, -38.0) * strip
    inside = np.hypot(x, z) < 23.2
    return x, z, np.where(inside, np.minimum(height, -2.4), height)


def sample(field: np.ndarray, x: np.ndarray, z: np.ndarray) -> np.ndarray:
    u = np.clip((x + HALF_EXTENT) / (2 * HALF_EXTENT) * (CELLS - 1), 0, CELLS - 1.001)
    v = np.clip((z + HALF_EXTENT) / (2 * HALF_EXTENT) * (CELLS - 1), 0, CELLS - 1.001)
    i, j = u.astype(int), v.astype(int)
    f, g = u - i, v - j
    return ((field[i, j] * (1 - f) + field[i + 1, j] * f) * (1 - g)
            + (field[i, j + 1] * (1 - f) + field[i + 1, j + 1] * f) * g)


def terrain(height: np.ndarray) -> bpy.types.Object:
    # Clockwise from above, so the faces point up.
    angles = np.linspace(2 * np.pi, 0, 760)[None, :]
    radii = np.geomspace(21.0, HALF_EXTENT * 0.98, 230)[:, None]
    x, z = np.sin(angles) * radii, np.cos(angles) * radii
    y = sample(height, x, z)
    y[:, -1] = y[:, 0]
    points = np.stack([x, y, z], axis=-1)

    normal = np.cross(np.gradient(points, axis=1), np.gradient(points, axis=0))
    normal /= np.maximum(np.linalg.norm(normal, axis=-1, keepdims=True), 1e-9)
    flat = np.abs(normal[..., 1])
    grain = fbm(points / 14.0, 4, 41)
    rock = np.array([0.62, 0.64, 0.68])
    scree = np.array([0.80, 0.79, 0.78])
    ash = np.array([1.9, 1.95, 2.05])
    color = rock * (0.85 + grain[..., None] * 1.0)
    color = color + (scree - color) * (smoothstep(0.72, 0.86, flat + grain * 0.2) * 0.8)[..., None]
    # Pale ash settles on ledges, more of it higher up.
    settled = smoothstep(0.66, 0.84, flat + grain * 0.35) * smoothstep(4, 46, y + grain * 40)
    color = color + (ash - color) * (settled * 0.85)[..., None]
    # Gullies stay dark. The result is stored at 1/2.4 brightness: glTF colors stop at 1.
    around = (np.roll(y, 5, 1) + np.roll(y, -5, 1)) * 0.5
    color *= np.clip(1.0 + (y - around) / (radii * 0.05), 0.5, 1.15)[..., None]

    # Follow the surface outward, scaling with distance so tiles stay square on cliffs and flats.
    tiles_around = round(2 * np.pi * MID_RADIUS / ROCK_TILE_M)
    run = np.linalg.norm(np.diff(points, axis=0), axis=-1) / (radii[1:] / MID_RADIUS)
    along = np.concatenate([np.zeros((1, run.shape[1])), np.cumsum(run, axis=0)]) / ROCK_TILE_M
    uvs = np.stack(np.broadcast_arrays(angles / (2 * np.pi) * tiles_around, along), axis=-1)
    obj = grid_object("terrain", points, uvs, np.clip(color / 2.4, 0.02, 1.0), "terrain")
    simplify(obj, 38000, keep_normals=False)
    return obj


def place(obj: bpy.types.Object, x, z, y, yaw, scale, height_scale=None) -> bpy.types.Object:
    copy = obj.copy()
    copy.data = obj.data.copy()
    bpy.context.scene.collection.objects.link(copy)
    copy.location = (x, -z, y)
    copy.rotation_euler = (0, 0, np.radians(yaw))
    copy.scale = (scale, scale, scale * (height_scale or 1.0))
    bpy.context.view_layer.update()
    apply_transform(copy)
    return copy


def centered(obj: bpy.types.Object) -> bpy.types.Object:
    lo, hi = bounds(obj)
    set_vertices(obj, vertices(obj) - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]])
    return obj


def citadel(parts: dict) -> list[bpy.types.Object]:
    placed = []
    pieces = {name: centered(parts[name]) for name in {row[0] for row in CITADEL}}
    for k, (name, x, z, y, yaw, scale, tall) in enumerate(CITADEL):
        obj = place(pieces[name], x, z, y, yaw, scale, tall)
        co = vertices(obj)
        ruin = 0.62 + fbm(co * 0.10, 3, 50 + k) * 0.7
        set_colors(obj.data, np.clip(ruin, 0.3, 1.0)[:, None])
        placed.append(obj)
    for part in parts.values():
        bpy.data.objects.remove(part)
    return placed


def cliffs(source) -> list[bpy.types.Object]:
    """Scanned cliff faces wrapped around each platform and the arena's crag."""
    face = import_parts(source("namaqualand_cliff_02"))[0]
    simplify(face, 1300, keep_normals=False)
    face.data.materials.clear()
    face.data.materials.append(named_material("cliff"))
    co = vertices(face)
    lo, hi = co.min(axis=0), co.max(axis=0)
    set_vertices(face, co - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, hi[2]])
    size = hi - lo
    placed = []

    def put(x, z, top, yaw, width, drop, depth, seed):
        copy = place(face, 0, 0, 0, 0, 1)
        c = vertices(copy) * [width / size[0], depth / size[1], drop / size[2]]
        angle = np.radians(yaw)
        rot = np.array([[np.cos(angle), np.sin(angle)], [-np.sin(angle), np.cos(angle)]])
        c[:, :2] = c[:, :2] @ rot
        c += [x, -z, top]
        set_vertices(copy, c)
        shade = np.clip(0.75 + fbm(c * 0.12, 3, seed) * 0.8, 0.3, 1.0)
        set_colors(copy.data, shade[:, None])
        placed.append(copy)

    for k, (x, z, top, width, length) in enumerate(SUPPORTS):
        for side in (-1, 1):
            put(x + side * (width / 2 - 2.0), z, top, 90 * side, length * 1.15, 34, 7.5, 60 + k)
            put(x, z + side * (length / 2 - 2.0), top, 90 - 90 * side, width * 1.05, 34, 7.0, 70 + k)
    for k in range(11):
        a = (k + 0.5) / 11 * 2 * np.pi
        if abs(np.sin(a)) < 0.42:
            continue
        put(np.sin(a) * 33.0, np.cos(a) * 33.0, -4.5 - (k % 3) * 1.4, np.degrees(a) + 180,
            19 + (k % 4) * 2, 15 + (k % 3) * 3, 11, 80 + k)
    bpy.data.objects.remove(face)
    return placed


def drop_twigs(bm: bmesh.types.BMesh, keep: int) -> None:
    """Keeps the `keep` largest limbs; finer ones fall apart when simplified."""
    seen, limbs = set(), []
    for start in bm.verts:
        if start in seen:
            continue
        seen.add(start)
        limb, queue = [], [start]
        while queue:
            vert = queue.pop()
            limb.append(vert)
            for edge in vert.link_edges:
                other = edge.other_vert(vert)
                if other not in seen:
                    seen.add(other)
                    queue.append(other)
        limbs.append((sum(f.calc_area() for v in limb for f in v.link_faces), limb))
    limbs.sort(key=lambda pair: -pair[0])
    bmesh.ops.delete(bm, geom=[v for _, limb in limbs[keep:] for v in limb], context="VERTS")


def bare_tree(source, asset_id: str, triangles: int) -> bpy.types.Object:
    """A scanned tree without its leaves, with bark color baked into the vertices."""
    tree = join(import_parts(source(asset_id)), asset_id)
    leafy = {k for k, m in enumerate(tree.data.materials) if "leaves" in m.name}
    bm = bmesh.new()
    bm.from_mesh(tree.data)
    leaves = [f for f in bm.faces if f.material_index in leafy]
    bmesh.ops.delete(bm, geom=leaves, context="FACES")
    drop_twigs(bm, keep=70)
    bm.to_mesh(tree.data)
    bm.free()
    bpy.ops.object.shade_smooth()
    simplify(tree, triangles, keep_normals=False)
    co = vertices(tree)
    lo, hi = co.min(axis=0), co.max(axis=0)
    root = co[co[:, 2] < lo[2] + (hi[2] - lo[2]) * 0.03].mean(axis=0)
    set_vertices(tree, (co - [root[0], root[1], lo[2]]) / (hi[2] - lo[2]))
    tree.data.materials.clear()
    tree.data.materials.append(named_material("bark"))
    return tree


def trees(source, height: np.ndarray) -> list[bpy.types.Object]:
    originals = [bare_tree(source, name, tris) for name, tris in zip(TREE_SOURCES, (5200, 9000))]
    placed = []
    for k, (index, x, z, yaw, tall) in enumerate(TREES):
        ground = float(sample(height, np.array(x), np.array(z)))
        obj = place(originals[index], x, z, ground - 0.25, yaw, tall)
        co = vertices(obj)
        grain = np.clip(0.9 + fbm(co * [4, 4, 0.8], 3, 90 + k) * 1.2, 0.4, 1.4)[:, None]
        set_colors(obj.data, np.array([0.085, 0.078, 0.072]) * grain)
        placed.append(obj)
    for obj in originals:
        bpy.data.objects.remove(obj)
    return placed


def build(source, fort_parts, out: Path) -> None:
    _, _, height = landscape()
    pieces = [
        terrain(height), *citadel(fort_parts()), *cliffs(source), *trees(source, height)]
    vista = join(pieces, "vista")
    slots = [m.name.split(".")[0] for m in vista.data.materials]
    faces = np.empty(len(vista.data.polygons), np.int32)
    vista.data.polygons.foreach_get("material_index", faces)
    faces = np.array([SLOTS.index(name) for name in slots])[faces]
    vista.data.materials.clear()
    for name in SLOTS:
        vista.data.materials.append(named_material(name))
    vista.data.polygons.foreach_set("material_index", faces.astype(np.int32))
    export(vista, out / "vista.glb")
