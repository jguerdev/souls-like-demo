"""Composes the foliage atlas and the sanctuary banner from scanned Poly Haven maps.

Every function returns `(color_rgba, normal_rgba, arm_rgba)` as uint8 arrays.
"""

from __future__ import annotations

import functools

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

# Column layout shared with `FoliageCard` in src/arena/foliage.rs.
ATLAS_W, ATLAS_H = 2048, 1024
GRASS_X, FERN_X, IVY_X = (0, 1024), (1024, 1536), (1536, 2048)


def _islands(alpha: np.ndarray, min_area: int) -> list[tuple[int, int, int, int]]:
    """Bounding boxes (x0, y0, x1, y1) of the connected opaque islands in a scan atlas."""
    step = 4
    mask = alpha[::step, ::step] > 100
    seen = np.zeros_like(mask)
    boxes = []
    for sy, sx in zip(*np.nonzero(mask)):
        if seen[sy, sx]:
            continue
        stack, seen[sy, sx], area = [(sy, sx)], True, 0
        x0 = x1 = sx
        y0 = y1 = sy
        while stack:
            y, x = stack.pop()
            area += 1
            x0, x1, y0, y1 = min(x0, x), max(x1, x), min(y0, y), max(y1, y)
            for ny, nx in ((y - 1, x), (y + 1, x), (y, x - 1), (y, x + 1)):
                if 0 <= ny < mask.shape[0] and 0 <= nx < mask.shape[1] and mask[ny, nx] and not seen[ny, nx]:
                    seen[ny, nx] = True
                    stack.append((ny, nx))
        if area >= min_area:
            boxes.append((x0 * step, y0 * step, (x1 + 1) * step, (y1 + 1) * step))
    return boxes


class Canvas:
    """Alpha-composites scan cutouts, rotating their tangent-space normals along with them."""

    def __init__(self, w: int, h: int):
        self.color = Image.new("RGBA", (w, h), (0, 0, 0, 0))
        self.normal = Image.new("RGBA", (w, h), (128, 128, 255, 255))
        self.arm = Image.new("RGBA", (w, h), (255, 200, 0, 255))

    def paste(self, cut: dict[str, Image.Image], root: tuple[float, float], size, angle: float, shade: float):
        """Places `cut` with its bottom-center at `root`, turned `angle` degrees counterclockwise."""
        w, h = max(1, int(size[0])), max(1, int(size[1]))
        # Pad to twice the height so rotation happens around the root.
        def place(img: Image.Image, fill) -> Image.Image:
            pad = Image.new("RGBA", (max(w, 2 * h), 2 * h), fill)
            pad.paste(img.resize((w, h), Image.Resampling.LANCZOS), ((pad.width - w) // 2, 0))
            return pad.rotate(angle, Image.Resampling.BICUBIC, fillcolor=fill)

        color = place(cut["color"], (0, 0, 0, 0))
        mask = color.getchannel("A")
        rgb = np.array(color).astype(np.float32)
        rgb[..., :3] *= shade
        color = Image.fromarray(np.clip(rgb, 0, 255).astype(np.uint8))
        n = np.array(place(cut["normal"], (128, 128, 255, 255))).astype(np.float32) / 127.5 - 1.0
        c, s = np.cos(np.radians(angle)), np.sin(np.radians(angle))
        n[..., 0], n[..., 1] = c * n[..., 0] - s * n[..., 1], s * n[..., 0] + c * n[..., 1]
        normal = Image.fromarray(np.clip((n + 1.0) * 127.5, 0, 255).astype(np.uint8))
        at = (int(root[0] - color.width / 2), int(root[1] - h))
        self.color.paste(Image.composite(color, Image.new("RGBA", color.size), mask), at, mask)
        self.normal.paste(normal, at, mask)
        self.arm.paste(place(cut["arm"], (255, 200, 0, 255)), at, mask)


@functools.cache
def _cutouts(load, source, asset_id: str, color_stem: str, min_area: int) -> list[dict[str, Image.Image]]:
    color = load(source(asset_id, color_stem))
    size = color.shape[0]
    color[..., 3] = load(source(asset_id, "alpha"), size)[..., 0]
    normal, arm = (load(source(asset_id, stem), size) for stem in ("normal", "arm"))
    cuts = []
    for box in _islands(color[..., 3], min_area):
        cuts.append({k: Image.fromarray(a).crop(box) for k, a in (("color", color), ("normal", normal), ("arm", arm))})
    return cuts


def _grade(rgba: np.ndarray, saturation: float, gain: float) -> np.ndarray:
    rgb = rgba[..., :3].astype(np.float32)
    luma = (rgb @ np.array([0.2126, 0.7152, 0.0722], np.float32))[..., None]
    rgba[..., :3] = np.clip((luma + (rgb - luma) * saturation) * gain, 0, 255).astype(np.uint8)
    return rgba


def build_foliage_atlas(load, source):
    """Grass | fern | ivy columns. Row 0 is the root, because the wind shader sways by `uv.y`."""
    rng = np.random.default_rng(7)
    atlas = Canvas(ATLAS_W, ATLAS_H)

    # Grass: a tuft of dry and green blades fanning out from the bottom edge.
    blades = [
        c
        for stem in ("dry", "dry", "diffuse")
        for c in _cutouts(load, source, "grass_medium_02", stem, 60)
        if c["color"].height > 2.2 * c["color"].width
    ]
    tuft = Canvas(GRASS_X[1] - GRASS_X[0], ATLAS_H)
    for i in range(260):
        t = i / 259
        cut = blades[rng.integers(len(blades))]
        x = tuft.color.width * (0.5 + rng.normal(0, 0.15))
        lean = (0.5 - x / tuft.color.width) * 60 + rng.normal(0, 9)
        height = ATLAS_H * rng.uniform(0.38, 0.92) * (1.0 - 0.25 * t)
        width = height * cut["color"].width / cut["color"].height * 0.72
        tuft.paste(cut, (np.clip(x, 180, 844), ATLAS_H + 4), (width, height), lean, 0.35 + 0.45 * t)

    # Fern: one whole scanned frond.
    fronds = [c for c in _cutouts(load, source, "fern_02", "diffuse", 900) if c["color"].height > 700]
    fern = Canvas(FERN_X[1] - FERN_X[0], ATLAS_H)
    frond = max(fronds, key=lambda c: c["color"].height)
    fern.paste(frond, (256, ATLAS_H), (430, ATLAS_H - 10), 0.0, 1.0)

    # Ivy: leaves shingled along hanging stems. It is composed at the card's true proportions
    # (0.42 x 2.0 m) and squashed into its column afterwards, so leaves keep their shape in game.
    leaves = [
        c
        for stem in ("diffuse", "diffuse", "diffuse", "dry")
        for c in _cutouts(load, source, "nettle_plant", stem, 900)
        if 0.7 < c["color"].width / c["color"].height < 1.4 and c["color"].height < 620
    ]
    tall = 2438
    ivy = Canvas(IVY_X[1] - IVY_X[0], tall)
    draw = ImageDraw.Draw(ivy.color)
    stems = []
    for k in range(4):
        base, phase, end = 88 + 112 * k, rng.uniform(0, 6.28), (0.98, 0.70, 0.86, 0.58)[k]
        stems.append(
            [(base + 30 * np.sin(phase + 7 * t), tall * (1 - t * end)) for t in np.linspace(0, 1, 60)]
        )
        draw.line(stems[-1], fill=(46, 36, 26, 255), width=6)
    count = 420
    for i in range(count):
        # Lower leaves first, so upper ones overlap them. Each stem leafs out at its own height,
        # which hides the straight top edge of the card.
        first = (0.05, 0.13, 0.07, 0.17)[i % 4]
        t = first + (1.0 - first) * (1.0 - i / (count - 1))
        x, y = stems[i % 4][int(t * 59)]
        side = 1 if (i // 4) % 2 else -1
        height = rng.uniform(95, 150) * (1.0 - 0.45 * t)
        cut = leaves[rng.integers(len(leaves))]
        width = height * cut["color"].width / cut["color"].height
        shade = rng.uniform(0.35, 0.70)
        ivy.paste(cut, (np.clip(x, 60, 452), y), (width, height), -side * rng.uniform(20, 95), shade)
    for name in ("color", "normal", "arm"):
        setattr(ivy, name, getattr(ivy, name).resize((512, ATLAS_H), Image.Resampling.LANCZOS))

    for part, (x0, _) in ((tuft, GRASS_X), (fern, FERN_X), (ivy, IVY_X)):
        for name in ("color", "normal", "arm"):
            getattr(atlas, name).paste(getattr(part, name), (x0, 0))

    # Keep a transparent gutter between columns, then flip so roots sit at v = 0.
    color, normal, arm = (np.array(getattr(atlas, n)) for n in ("color", "normal", "arm"))
    for x0, x1 in (GRASS_X, FERN_X, IVY_X):
        color[:, x0 : x0 + 12, 3] = 0
        color[:, x1 - 12 : x1, 3] = 0
    color = _grade(color, 0.85, 0.72)
    ivy_columns = slice(*IVY_X)
    color[:, ivy_columns] = _grade(color[:, ivy_columns].copy(), 1.7, 0.80)
    normal[..., 1] = 255 - normal[..., 1]
    # The scans are of fresh, glossy leaves. Dusty, dying ones must not mirror the sky.
    arm[..., 1] = 190 + arm[..., 1] // 4
    return tuple(np.ascontiguousarray(a[::-1]) for a in (_bleed(color), normal, arm))


def _blur(a: np.ndarray, radius: int) -> np.ndarray:
    """Cheap wide blur of a float image: average down, then interpolate back up."""
    img = Image.fromarray(a.astype(np.float32))
    small = (max(1, img.width // radius), max(1, img.height // radius))
    return np.array(img.resize(small, Image.Resampling.BOX).resize(img.size, Image.Resampling.BILINEAR))


def _bleed(rgba: np.ndarray) -> np.ndarray:
    """Spreads opaque color under transparent texels so filtering never pulls in black."""
    rgb, weight = rgba[..., :3].astype(np.float32), rgba[..., 3].astype(np.float32) / 255.0
    out, filled = rgb.copy(), weight > 0.5
    for radius in (4, 16, 64, 256):
        w = _blur(weight, radius)
        todo = ~filled & (w > 1e-3)
        for c in range(3):
            out[..., c][todo] = (_blur(rgb[..., c] * weight, radius) / np.maximum(w, 1e-3))[todo]
        filled |= todo
    rgba[..., :3] = np.clip(out, 0, 255).astype(np.uint8)
    return rgba


def _noise(rng, shape: tuple[int, int], cells: tuple[int, int]) -> np.ndarray:
    grid = Image.fromarray(rng.random(cells).astype(np.float32))
    return np.array(grid.resize((shape[1], shape[0]), Image.Resampling.BICUBIC))


def _fbm(rng, shape, cells, octaves=4) -> np.ndarray:
    total, amp = np.zeros(shape, np.float32), 0.5
    for o in range(octaves):
        total += amp * _noise(rng, shape, (cells[0] << o, cells[1] << o))
        amp *= 0.5
    return total / (1.0 - 0.5**octaves)


def _smooth(lo: float, hi: float, x: np.ndarray) -> np.ndarray:
    t = np.clip((x - lo) / (hi - lo), 0.0, 1.0)
    return t * t * (3.0 - 2.0 * t)


def build_banner(load, source):
    """Dyed linen with a worn stitched sigil, water stains, and a torn hem. Row 0 is the rod."""
    w, h = 1024, 2048
    rng = np.random.default_rng(11)
    # The linen scan covers 0.27 m; the cloth is about 1.18 x 4.15 m.
    tile = (round(w * 0.27 / 1.18), round(h * 0.27 / 4.15))

    def tiled(stem: str) -> np.ndarray:
        img = Image.fromarray(load(source("rough_linen", stem))).resize(tile, Image.Resampling.LANCZOS)
        a = np.array(img).astype(np.float32) / 255.0
        return np.tile(a, (h // tile[1] + 1, w // tile[0] + 1, 1))[:h, :w]

    weave = tiled("diffuse")[..., :3].mean(-1)
    weave /= weave.mean()
    normal = tiled("normal")[..., :3] * 2.0 - 1.0
    arm = tiled("arm")

    v, u = np.meshgrid((np.arange(h) + 0.5) / h, (np.arange(w) + 0.5) / w, indexing="ij")
    broad, fine = _fbm(rng, (h, w), (6, 3)), _fbm(rng, (h, w), (40, 14))

    # Sigil in metres so circles stay round on the tall cloth.
    x, y = (u - 0.5) * 1.18, (v - 0.33) * 4.15
    r = np.hypot(x, y)
    line = lambda d, half: 1.0 - _smooth(half - 0.004, half + 0.004, np.abs(d))
    sigil = np.maximum.reduce(
        [
            line(r - 0.36, 0.022),
            line(r - 0.29, 0.008),
            line(x, 0.030 - 0.010 * np.clip(y, -1, 1)) * (np.abs(y + 0.12) < 0.86),
            line(y + 0.02, 0.028) * (np.abs(x) < 0.36),
            line(np.abs(x) - 0.505, 0.014),
            line(y + 1.24, 0.016) * (np.abs(x) < 0.505),
        ]
    )
    thread = sigil * _smooth(0.30, 0.46, fine + 0.10 * broad)  # threads have worn away in places

    dye = np.array([0.105, 0.017, 0.016], np.float32)
    gold = np.array([0.24, 0.165, 0.070], np.float32)
    faded = np.array([0.125, 0.070, 0.055], np.float32)
    cloth = dye + (faded - dye) * _smooth(0.42, 0.78, broad + 0.18 * v)[..., None]
    rgb = cloth + (gold - cloth) * thread[..., None]
    # Rain streaks from the rod and soot rising from the hem.
    streak = _smooth(0.50, 0.78, _noise(rng, (h, w), (3, 48)) * 0.7 + fine * 0.3) * (1.0 - v * 0.5)
    hem = _smooth(0.45, 1.0, v + (broad - 0.5) * 0.5)
    rgb *= (weave**1.6 * (0.82 + 0.36 * fine) * (1.0 - 0.42 * streak) * (1.0 - 0.55 * hem))[..., None]

    # Torn hem, frayed sides, and a few holes.
    tatter = _noise(rng, (h, w), (2, 26)) * 0.6 + _noise(rng, (h, w), (3, 90)) * 0.25
    # Cloth tears along the warp: a few long rips rise from the hem and narrow to a point.
    rips = np.ones((h, w), np.float32)
    for _ in range(7):
        at, top, half = rng.uniform(0.08, 0.92), rng.uniform(0.50, 0.80), rng.uniform(0.006, 0.020)
        wander = 0.012 * (_noise(rng, (h, w), (14, 1)) - 0.5)
        rips = np.minimum(rips, np.abs(u - at - wander) - half * _smooth(top, 1.0, v) - 1e-4)
        rips[v < top] = np.maximum(rips[v < top], 1e-3)
    cut = 0.99 - 0.30 * tatter - 0.06 * fine
    worn = _smooth(0.40, 0.95, v) * 0.10
    holes = _fbm(rng, (h, w), (56, 20), 3) > 0.86 - worn
    fray = 0.5 * _noise(rng, (h, w), (37, 1)) + 0.5 * _noise(rng, (h, w), (170, 1))
    side = np.minimum(u, 1.0 - u) - 0.006 - 0.022 * fray * (0.3 + v)
    keep = (v < cut) & (side > 0) & (rips > 0) & ~holes
    alpha = Image.fromarray((keep * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(1.2))

    # The stitched thread stands slightly proud of the cloth.
    raised = _blur(thread, 3)
    gy, gx = np.gradient(raised)
    normal[..., 0] -= gx * 2.5
    normal[..., 1] += gy * 2.5
    normal /= np.linalg.norm(normal, axis=-1, keepdims=True)
    arm[..., 1] = np.clip(arm[..., 1] * (1.0 - 0.25 * thread), 0, 1)
    arm[..., 2] = 0.35 * thread

    to_u8 = lambda a: np.clip(np.round(a * 255.0), 0, 255).astype(np.uint8)
    opaque = np.ones((h, w, 1), np.float32)
    srgb = np.clip(rgb, 0, 1) ** (1 / 2.2)
    color = np.dstack([to_u8(srgb), np.array(alpha)])
    normal_rgba = to_u8(np.concatenate([normal * 0.5 + 0.5, opaque], -1))
    arm_rgba = to_u8(np.concatenate([arm[..., :3], opaque], -1))
    return _bleed(color), normal_rgba, arm_rgba
