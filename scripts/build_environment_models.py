#!/usr/bin/env python3
"""
Builds assets/models/environment/*.glb with headless Blender 5:

    blender -b --factory-startup -P scripts/build_environment_models.py -- [piece ...]

Without arguments every piece is rebuilt. Sources come from `fetch_assets.py --models`.

- Pillars, arches, and tracery are cut stone by stone here, sized to the colliders in
  src/arena/mod.rs. They use the game's tiling stone materials.
- Walls, rubble, the statue, cliffs, and trees are cut down from CC0 Poly Haven models.
- `vista_*` holds the scenery outside the arena, composed once so it renders in a few draws.
"""

from __future__ import annotations

import sys
from pathlib import Path

import bpy
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))

import environment_vista  # noqa: E402
from environment_mesh import (  # noqa: E402
    apply_transform,
    arc_uvs,
    bounds,
    cut_below,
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
    weather,
)

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ROOT / "target/asset_sources/models"
OUT = ROOT / "assets/models/environment"

ARENA_RADIUS = 22.0
FORT_TILE_M = 9.0  # Meters the fort wall texture covers, measured from the source model.
PARAPET_SEGMENTS = 24


def source(asset_id: str) -> Path:
    path = SOURCES / asset_id / f"{asset_id}.gltf"
    if not path.exists():
        sys.exit(f"Missing {path}; run scripts/fetch_assets.py --models first")
    return path


# ── Block-cut stonework ──────────────────────────────────────────────────────


def smoothstep(lo: float, hi: float, x: np.ndarray) -> np.ndarray:
    t = np.clip((x - lo) / (hi - lo), 0.0, 1.0)
    return t * t * (3 - 2 * t)


def column(
    name: str,
    radius: float,
    height: float,
    seed: int,
    triangles: int,
    base_radius: float,
    capital: bool,
    broken: float,
    plinth: bool = True,
) -> bpy.types.Object:
    """
    A compound column on an octagonal plinth. `broken` meters of the top are bitten away; an
    unbroken column keeps its capital.
    """
    cols, rows = 220, int(height / 0.034)
    y = np.linspace(0.0, height, rows)[:, None]
    theta = np.linspace(0.0, 2 * np.pi, cols)[None, :]

    # Half-round shafts around the core. The deepest point stays inside the collider.
    lobes = np.abs(np.cos(theta * 4))
    shaft = radius * (0.89 + 0.11 * lobes**0.7)
    octagon = np.cos(np.pi / 8) / np.cos((theta + np.pi / 8) % (np.pi / 4) - np.pi / 8)
    r = np.broadcast_to(shaft, (rows, cols))
    if plinth:
        foot = base_radius * octagon
        r = np.where(y < 1.04, radius * 1.10 + 0.07 * np.sqrt(np.clip(1 - ((y - 0.92) / 0.12) ** 2, 0, 1)), r)
        r = np.where(y < 0.80, foot * 0.955, r)
        r = np.where(y < 0.62, foot, r)
    if capital:
        flare = smoothstep(height - 1.05, height - 0.34, y)
        r = np.where(y > height - 1.05, shaft + (base_radius * 0.97 * octagon - shaft) * flare, r)
        r = np.where(y > height - 0.34, base_radius * octagon, r)
        r = np.where(np.abs(y - (height - 1.10)) < 0.07, radius * 1.06, r)
    base = np.stack(np.broadcast_arrays(np.sin(theta) * r, y, np.cos(theta) * r), axis=-1).copy()

    points, shade = weather(base, course=0.72, stone=1.15, seed=seed, damage=1.0)
    uvs = arc_uvs(np.stack(np.broadcast_arrays(
        np.sin(theta) * radius, y, np.cos(theta) * radius), axis=-1))

    # Close the top with a rubble-core cap, then bite the break out of both.
    ring = points[-1]
    center = ring[:-1].mean(axis=0)
    fractions = np.linspace(0.0, 1.0, 14)[1:, None, None]
    cap = ring[None] * (1 - fractions) + center * fractions
    cap[..., 1] += fbm(cap * 2.4, 4, seed + 41) * 0.35 * np.minimum(fractions[..., 0] * 3, 1)
    cap[:, -1] = cap[:, 0]
    points = np.concatenate([points, cap])
    shade = np.concatenate([shade, np.full(cap.shape[:2], 0.62)])
    cap_uv = cap[..., [0, 2]] / 2.5
    uvs = np.concatenate([uvs, cap_uv])
    if broken > 0.0:
        xz = points * np.array([1.0, 0.0, 1.0])
        slope = xz[..., 0] * 0.55 * np.cos(seed) + xz[..., 2] * 0.55 * np.sin(seed)
        bite = broken * (0.45 + 1.3 * fbm(xz * 0.8 + seed, 2, seed + 53) + 0.42 * slope)
        limit = height - np.clip(bite, 0.0, broken)
        # Squeeze the shaft above mid-height down to the break instead of folding it over.
        pivot = height - broken - 0.4
        above = points[..., 1] > pivot
        scaled = pivot + (points[..., 1] - pivot) * (limit - pivot) / (height - pivot)
        points[..., 1] = np.where(above, scaled, points[..., 1])
    obj = grid_object(name, points, uvs, shade, "stone")
    simplify(obj, triangles)
    return obj


def sweep_profile(half_width: float, half_depth: float, columns: int) -> np.ndarray:
    """Chamfered rectangular cross-section as (columns, 2) points in (outward, depth)."""
    c = 0.16 * min(half_width, half_depth) * 2
    corners = np.array([
        (half_width - c, half_depth), (-half_width + c, half_depth),
        (-half_width, half_depth - c), (-half_width, -half_depth + c),
        (-half_width + c, -half_depth), (half_width - c, -half_depth),
        (half_width, -half_depth + c), (half_width, half_depth - c),
        (half_width - c, half_depth),
    ])
    length = np.concatenate([[0], np.cumsum(np.linalg.norm(np.diff(corners, axis=0), axis=1))])
    at = np.linspace(0, length[-1], columns)
    return np.stack([np.interp(at, length, corners[:, k]) for k in (0, 1)], axis=-1)


def sweep(
    name: str,
    path: np.ndarray,
    outward: np.ndarray,
    half_width: float,
    half_depth: float,
    course: float,
    seed: int,
    triangles: int,
) -> bpy.types.Object:
    """Runs a block-cut rib along `path` (n, 2) in the XY plane."""
    profile = sweep_profile(half_width, half_depth, 110)
    base = np.zeros((len(path), len(profile), 3))
    base[..., :2] = path[:, None] + outward[:, None] * profile[None, :, :1]
    base[..., 2] = profile[None, :, 1]
    points, shade = weather(base, course, stone=1.0, seed=seed, groove=0.04)
    obj = grid_object(name, points, arc_uvs(base), shade, "stone")
    simplify(obj, triangles)
    return obj


def pointed_arch(
    name: str, half_span: float, rise: float, thickness: float, depth: float, triangles: int
) -> bpy.types.Object:
    """A two-centered lancet arch springing at y = 0, built from one rib per side."""
    # Each side is an arc that starts vertical at the springing and meets the other at the apex.
    mid_half = half_span + thickness * 0.5
    mid_rise = rise + thickness * 0.55
    radius = (mid_half**2 + mid_rise**2) / (2 * mid_half)
    end = np.arcsin(min(mid_rise / radius, 1.0))
    sides = []
    for side in (-1.0, 1.0):
        # Run slightly past the apex and below the springing so the joints interlock.
        a = np.linspace(-0.12 / radius, end + 0.02, int(radius * end / 0.032))
        outward = np.stack([side * np.cos(a), np.sin(a)], axis=-1)
        path = np.array([side * (mid_half - radius), 0.0]) + outward * radius
        if side > 0:
            path, outward = path[::-1], outward[::-1]
        sides.append(
            sweep(f"{name}_{side}", path, outward, thickness * 0.5, depth * 0.5, 0.62,
                  seed=61 + int(side), triangles=triangles // 2)
        )
    keystone = sweep(
        f"{name}_key",
        np.stack([np.zeros(24), np.linspace(mid_rise - thickness * 0.60, mid_rise + thickness * 0.52, 24)], -1),
        np.tile([-1.0, 0.0], (24, 1)),
        thickness * 0.30, depth * 0.53, 5.0, seed=67, triangles=triangles // 10,
    )
    return join([*sides, keystone], name)


def rose_tracery() -> bpy.types.Object:
    """A broken stone rose: a ring, a smaller inner ring, and the spokes that still stand."""
    parts = []
    for radius, half, start, stop, tris in (
        (2.05, 0.21, 0.0, 2 * np.pi, 2600), (0.72, 0.11, 0.35, 5.2, 900)):
        a = np.linspace(start, stop, int(radius * (stop - start) / 0.035))
        outward = np.stack([np.cos(a), np.sin(a)], axis=-1)
        parts.append(sweep(f"rose_{radius}", outward * radius, outward, half, half * 1.15, 0.55,
                           seed=71, triangles=tris))
    for k in (0, 1, 2, 4, 5, 7):
        a = k * np.pi / 4 + 0.2
        reach = 1.95 if k != 5 else 1.25
        t = np.linspace(0.66, reach, 40)
        direction = np.array([np.cos(a), np.sin(a)])
        side = np.array([-direction[1], direction[0]])
        parts.append(sweep(f"rose_spoke_{k}", t[:, None] * direction, np.tile(-side, (40, 1)),
                           0.085, 0.13, 0.5, seed=80 + k, triangles=320))
    return join(parts, "rose_tracery")


def fallen_drum() -> bpy.types.Object:
    """A toppled piece of shaft, lying along X and settled into the ground."""
    drum = column("fallen_drum", 0.86, 2.1, 9, 2600, 0.86, False, 0.6, plinth=False)
    drum.rotation_euler = (0.0, np.pi / 2, 0.0)
    drum.location = (-0.9, 0.0, 0.52)
    apply_transform(drum)
    return drum


# ── Cut-down scans ───────────────────────────────────────────────────────────


def tint_by_height(obj: bpy.types.Object, seed: int, low: float = 0.55) -> None:
    """Darkens the base and adds broad stains, to break up repeated pieces."""
    co = vertices(obj)
    height = co[:, 2] - co[:, 2].min()
    stains = np.clip(0.86 + fbm(co * 0.45, 3, seed) * 0.9, 0.45, 1.0)
    set_colors(obj.data, (stains * (low + (1 - low) * np.clip(height / 1.6, 0, 1)))[:, None])


def rename_slots(obj: bpy.types.Object, order: tuple[tuple[str, str], ...]) -> None:
    """Rebuilds the material slots as `order`: pairs of (source name fragment, new name)."""
    slots = [m.name for m in obj.data.materials]
    faces = np.empty(len(obj.data.polygons), np.int32)
    obj.data.polygons.foreach_get("material_index", faces)
    remap = np.array([
        next((k for k, (part, _) in enumerate(order) if part in slot), 0) for slot in slots])
    faces = remap[faces]
    obj.data.materials.clear()
    for _, name in order:
        obj.data.materials.append(named_material(name))
    obj.data.polygons.foreach_set("material_index", faces.astype(np.int32))
    obj.data.update()


FORT_SLOTS = (("wall", "fort_wall"), ("trim", "fort_trim"))


def fort_parts() -> dict[str, bpy.types.Object]:
    parts = {}
    for obj in import_parts(source("modular_fort_01")):
        name = obj.name.replace("modular_fort_01_", "")
        rename_slots(obj, FORT_SLOTS)
        lo, _ = bounds(obj)
        set_vertices(obj, vertices(obj) - lo)
        parts[name] = obj
    return parts


def wall_length() -> float:
    """Segments meet behind the arena's edge, so neighbors overlap slightly at the front."""
    return 2 * (ARENA_RADIUS + 2.0) * np.tan(np.pi / PARAPET_SEGMENTS) + 0.12


def standing_wall(parts: dict, name: str, piece: str, visible: float, seed: int) -> bpy.types.Object:
    """
    One intact perimeter segment, sunk until `visible` meters stand above the floor. Its battered
    side faces the arena (-Z) and meets the floor at local z = 0, the inner face of the collider.
    """
    obj = parts[piece]
    co = vertices(obj)  # Blender space: x = thickness (battered side at max), y = length, z = height.
    scale = wall_length() / co[:, 1].max()
    co *= scale
    # A half turn about the vertical keeps the winding: -Z in game space is +Y in Blender.
    rotated = np.stack([-co[:, 1], co[:, 0], co[:, 2] - (co[:, 2].max() - visible)], axis=-1)
    rotated[:, 0] += wall_length() * 0.5
    set_vertices(obj, rotated)
    cut_below(obj, 0.0)
    co = vertices(obj)
    co[:, 1] -= co[:, 1].max()
    set_vertices(obj, co)
    tint_by_height(obj, seed)
    obj.name = obj.data.name = name
    return obj


def ruined_wall(name: str, tall: float, low: float, seed: int, triangles: int) -> bpy.types.Object:
    """A perimeter segment whose top has collapsed to between `low` and `tall` meters."""
    length, thickness = wall_length(), 1.75
    rows, cols = 210, 230
    x = np.linspace(-length / 2, length / 2, rows)[:, None]
    # Walk up the arena side, over the top, and down the back.
    t = np.linspace(0.0, 1.0, cols)[None, :]
    z = np.interp(t, [0, 0.42, 0.58, 1.0], [0.0, 0.22, thickness - 0.1, thickness])
    lift = np.interp(t, [0, 0.42, 0.58, 1.0], [0.0, 1.0, 1.0, 0.0])
    at = np.stack(np.broadcast_arrays(x * 0.42 + seed * 7.7, z * 0.25, 0.0 * x), axis=-1)
    drop = np.clip(0.5 + fbm(at, 2, seed) * 2.6, 0.0, 1.0)
    # Whole courses fall together, leaving steps.
    step = 0.34
    top = low + (tall - low) * drop
    stepped = np.floor(top / step) * step
    top = stepped + step * smoothstep(0.55, 1.0, (top - stepped) / step)
    rubble = fbm(np.stack(np.broadcast_arrays(x * 2.6, 0.0 * t, z * 2.6), -1), 3, seed + 5) * 0.34
    y = lift * (top + rubble * (lift > 0.98))
    base = np.stack(np.broadcast_arrays(x, y, z), axis=-1).copy()
    points = base.copy()
    face = lift < 0.995
    points[..., 2] += np.where(face, fbm(base * 3.0, 4, seed + 9) * 0.10 * np.sign(z - thickness / 2), 0)
    points[:, 0, 2] = 0.0
    points[..., 2] = np.maximum(points[..., 2], 0.0)
    # Mixing in the depth keeps the texture from stretching where the break runs downhill.
    uvs = np.stack(np.broadcast_arrays(x + 0.9 * z, y + z), axis=-1) / FORT_TILE_M
    shade = np.clip(0.88 + fbm(base * 0.45, 3, seed) * 0.9, 0.45, 1.0)
    shade = shade * (0.55 + 0.45 * np.clip(y / 1.6, 0, 1)) * np.where(face, 1.0, 0.72)
    obj = grid_object(name, points, uvs, shade, "fort_wall")
    simplify(obj, triangles)
    return obj


def build_walls() -> None:
    parts = fort_parts()
    for name, piece, visible, seed in (
        ("wall_crenel", "wall_thin_straight_04", 4.3, 1),
        ("wall_flat", "wall_thin_straight_03", 3.7, 2),
    ):
        export(standing_wall(parts, name, piece, visible, seed), OUT / f"{name}.glb")
    export(ruined_wall("wall_ruined_a", 3.6, 1.7, 3, 3200), OUT / "wall_ruined_a.glb")
    export(ruined_wall("wall_ruined_b", 2.9, 1.3, 11, 3200), OUT / "wall_ruined_b.glb")


def build_rocks() -> None:
    """Six rocks sharing one scanned atlas, each resting on the ground and about 1 m long."""
    for obj in import_parts(source("rock_moss_set_01")):
        index = int(obj.name[-2:]) if obj.name[-2:].isdigit() else int(obj.name[-6:-4])
        simplify(obj, 1100)
        co = vertices(obj)
        lo, hi = co.min(axis=0), co.max(axis=0)
        co = (co - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]]) / max(hi[0] - lo[0], hi[1] - lo[1])
        set_vertices(obj, co)
        rename_slots(obj, (("", "rock"),))
        set_colors(obj.data, (0.55 + 0.45 * np.clip(co[:, 2] / 0.25, 0, 1))[:, None])
        export(obj, OUT / f"rock_{index}.glb")


def build_statue() -> None:
    """The seated queen, scaled to 3.1 m and set on a cut-stone block."""
    statue = import_parts(source("gothic_statue"))[0]
    simplify(statue, 11000)
    co = vertices(statue)
    lo, hi = co.min(axis=0), co.max(axis=0)
    scale = 3.1 / (hi[2] - lo[2])
    set_vertices(statue, (co - [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, lo[2]]) * scale)
    rename_slots(statue, (("", "statue"),))
    set_colors(statue.data, np.ones((len(statue.data.vertices), 1)))
    export(statue, OUT / "statue.glb")


def build_cut_stone(name: str) -> None:
    builders = {
        "pillar_a": lambda: column("pillar_a", 1.14, 8.9, 3, 9000, 1.40, True, 0.0),
        "pillar_b": lambda: column("pillar_b", 1.14, 8.4, 5, 9000, 1.40, False, 1.7),
        "pillar_c": lambda: column("pillar_c", 1.14, 7.9, 8, 9000, 1.40, False, 1.1),
        "apse_pier": lambda: column("apse_pier", 0.84, 9.6, 13, 7500, 1.02, True, 0.0),
        "portal_pier": lambda: column("portal_pier", 0.72, 5.5, 17, 5000, 0.92, True, 0.0),
        "arch_center": lambda: pointed_arch("arch_center", 2.6, 4.4, 1.05, 1.5, 9000),
        "arch_side": lambda: pointed_arch("arch_side", 1.75, 3.0, 0.85, 1.3, 6000),
        "arch_portal": lambda: pointed_arch("arch_portal", 1.95, 3.1, 0.95, 1.35, 6500),
        "rose_tracery": rose_tracery,
        "fallen_drum": fallen_drum,
    }
    export(builders[name](), OUT / f"{name}.glb")


CUT_STONE = (
    "pillar_a", "pillar_b", "pillar_c", "apse_pier", "portal_pier",
    "arch_center", "arch_side", "arch_portal", "rose_tracery", "fallen_drum",
)
JOBS = {
    **{name: (lambda n=name: build_cut_stone(n)) for name in CUT_STONE},
    "walls": build_walls,
    "rocks": build_rocks,
    "statue": build_statue,
    "vista": lambda: environment_vista.build(source, fort_parts, OUT),
}


def main() -> None:
    wanted = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    unknown = set(wanted) - set(JOBS)
    if unknown:
        sys.exit(f"Unknown pieces {sorted(unknown)}; choose from {sorted(JOBS)}")
    for name in wanted or JOBS:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        JOBS[name]()


main()
