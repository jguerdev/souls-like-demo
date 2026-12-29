#!/usr/bin/env python3
"""
Packs the Poly Haven sources fetched by `fetch_assets.py` into assets/textures/ as KTX2 files with
prebuilt mipmaps and Zstandard supercompression.

- Color and packed occlusion/roughness/metallic maps use BC7, normal maps use two-channel BC5.
  Bevy 0.20.1 loads both and rebuilds the normal's Z for BC5 (`TWO_COMPONENT_NORMAL_MAP`). They take
  a quarter of the GPU memory of RGBA8.
- Color is filtered in linear light, normals are renormalized per level, and alpha-masked maps keep
  their coverage so distant foliage does not thin out.
- `foliage/` and `banner/` are composed here from scanned plants and linen (see LICENSES.md).

Requires: numpy, Pillow, zstandard, etcpak.
"""

from __future__ import annotations

import struct
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

import etcpak
import numpy as np
import zstandard as zstd
from PIL import Image

from fetch_assets import ROOT_DIR, SOURCE_DIR, TEX_DIR
from texture_composites import build_banner, build_foliage_atlas

KTX2_IDENTIFIER = bytes([0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A])
SUPERCOMPRESSION_ZSTD = 2

# kind -> (VkFormat, bytes per texel block, block size in texels, DFD color model, DFD samples)
FORMATS = {
    "color": (146, 16, 4, 134, [(0, 128, 0)]),  # BC7_SRGB_BLOCK
    "data": (145, 16, 4, 134, [(0, 128, 0)]),  # BC7_UNORM_BLOCK
    "normal": (141, 16, 4, 132, [(0, 64, 0), (64, 64, 1)]),  # BC5_UNORM_BLOCK
    "height": (9, 1, 1, 1, [(0, 8, 0)]),  # R8_UNORM
}


def load_rgba(path: Path, size: int | None = None) -> np.ndarray:
    """Loads any PNG/JPG (including 16-bit) as an HxWx4 uint8 array, resized to `size` squared."""
    arr = np.array(Image.open(path))
    if arr.dtype != np.uint8:
        arr = (arr.astype(np.uint32) >> 8).astype(np.uint8)
    img = Image.fromarray(arr).convert("RGBA")
    if size and img.size != (size, size):
        img = img.resize((size, size), Image.Resampling.LANCZOS)
    return np.array(img)


def source(asset_id: str, stem: str) -> Path:
    matches = sorted((SOURCE_DIR / asset_id).glob(f"{stem}.*"))
    if not matches:
        sys.exit(f"Missing {asset_id}/{stem}; run scripts/fetch_assets.py first")
    return matches[0]


def scale_alpha_to_coverage(alpha: np.ndarray, cutoff: float, coverage: float) -> np.ndarray:
    """Scales `alpha` so the share of texels above `cutoff` matches the top level's coverage."""
    lo, hi = 0.25, 8.0
    for _ in range(18):
        mid = (lo + hi) * 0.5
        if (np.clip(alpha * mid, 0, 1) > cutoff).mean() < coverage:
            lo = mid
        else:
            hi = mid
    return np.clip(alpha * hi, 0.0, 1.0)


def build_mip_chain(base: np.ndarray, kind: str, alpha_cutoff: float | None) -> list[np.ndarray]:
    """Builds every level from `base` (HxWx4 uint8, power-of-two sides) down to 1x1."""
    level = base.astype(np.float32) / 255.0
    if kind == "color":
        level[..., :3] **= 2.2
    elif kind == "normal":
        level[..., :3] = level[..., :3] * 2.0 - 1.0
    coverage = (level[..., 3] > alpha_cutoff).mean() if alpha_cutoff else 0.0

    mips = [base]
    while max(level.shape[:2]) > 1:
        h, w = level.shape[:2]
        fy, fx = min(h, 2), min(w, 2)
        blocks = level.reshape(h // fy, fy, w // fx, fx, 4)
        if alpha_cutoff and kind == "color":
            # Weight color by opacity so transparent texels never darken leaf edges.
            weight = blocks[..., 3:4] + 1e-4
            rgb = (blocks[..., :3] * weight).sum(axis=(1, 3)) / weight.sum(axis=(1, 3))
            level = np.concatenate([rgb, blocks[..., 3:4].mean(axis=(1, 3))], axis=-1)
        else:
            level = blocks.mean(axis=(1, 3))
        out = level.copy()
        if kind == "normal":
            n = out[..., :3]
            out[..., :3] = n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-5) * 0.5 + 0.5
        elif kind == "color":
            out[..., :3] = np.maximum(out[..., :3], 0.0) ** (1.0 / 2.2)
        if alpha_cutoff:
            out[..., 3] = scale_alpha_to_coverage(out[..., 3], alpha_cutoff, coverage)
        mips.append(np.clip(np.round(out * 255.0), 0, 255).astype(np.uint8))
    return mips


def encode_level(level: np.ndarray, kind: str) -> bytes:
    if kind == "height":
        return level[..., 0].tobytes()
    h, w = level.shape[:2]
    pad = ((0, -h % 4), (0, -w % 4), (0, 0))
    level = np.ascontiguousarray(np.pad(level, pad, mode="edge"))
    h, w = level.shape[:2]
    encode = etcpak.compress_bc5 if kind == "normal" else etcpak.compress_bc7
    return bytes(encode(level.tobytes(), w, h))


def build_dfd(kind: str) -> bytes:
    """Builds the Khronos basic data format descriptor (version 2)."""
    _, block_bytes, block_dim, model, samples = FORMATS[kind]
    size = 24 + 16 * len(samples)
    transfer = 2 if kind == "color" else 1
    dfd = struct.pack("<IIHH", 4 + size, 0, 2, size)
    dfd += struct.pack("<BBBB", model, 1, transfer, 0)
    dfd += struct.pack("<BBBB", block_dim - 1, block_dim - 1, 0, 0)
    dfd += struct.pack("<8B", block_bytes, 0, 0, 0, 0, 0, 0, 0)
    for offset, bits, channel in samples:
        upper = 255 if bits == 8 else 0xFFFFFFFF
        dfd += struct.pack("<HBB4BII", offset, bits - 1, channel, 0, 0, 0, 0, 0, upper)
    return dfd


def write_ktx2(out_path: Path, mips: list[np.ndarray], kind: str) -> None:
    height, width = mips[0].shape[:2]
    raw = [encode_level(m, kind) for m in mips]
    packed = [zstd.ZstdCompressor(level=15).compress(b) for b in raw]
    dfd = build_dfd(kind)
    dfd_offset = 80 + 24 * len(mips)
    cursor = dfd_offset + len(dfd)

    # Levels are stored smallest first, as the KTX2 specification requires.
    payload = bytearray()
    index = [(0, 0, 0)] * len(mips)
    for i in reversed(range(len(mips))):
        index[i] = (cursor + len(payload), len(packed[i]), len(raw[i]))
        payload += packed[i]

    header = KTX2_IDENTIFIER + struct.pack(
        "<13I2Q",
        FORMATS[kind][0], 1, width, height, 0, 0, 1, len(mips), SUPERCOMPRESSION_ZSTD,
        dfd_offset, len(dfd), 0, 0, 0, 0,
    )  # fmt: skip
    levels = b"".join(struct.pack("<3Q", *entry) for entry in index)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_bytes(header + levels + dfd + bytes(payload))


def pack(name: str, image: np.ndarray, kind: str, alpha_cutoff: float | None = None) -> str:
    dst = TEX_DIR / f"{name}.ktx2"
    write_ktx2(dst, build_mip_chain(image, kind, alpha_cutoff), kind)
    size_mib = dst.stat().st_size / 2**20
    return f"[ok] {dst.relative_to(ROOT_DIR)} ({image.shape[1]}x{image.shape[0]}, {size_mib:.1f} MiB)"


def neutral_grey(rgba: np.ndarray, mean: float) -> np.ndarray:
    """Removes the dye from a cloth scan and centers it on `mean`, so materials can tint it."""
    out = rgba.copy()
    luma = rgba[..., :3].astype(np.float32) @ np.array([0.2126, 0.7152, 0.0722], np.float32)
    out[..., :3] = np.clip(luma / luma.mean() * mean * 255.0, 0, 255)[..., None].astype(np.uint8)
    return out


def periodic_stains(size: int) -> np.ndarray:
    """Tileable brightness variation (0.88 to 1.06) from a few random whole-number sine waves."""
    rng = np.random.default_rng(3)
    y, x = np.mgrid[0:size, 0:size] * (2 * np.pi / size)
    total = np.zeros((size, size))
    for _ in range(28):
        fx, fy = rng.integers(-6, 7, 2)
        total += np.sin(fx * x + fy * y + rng.uniform(0, 6.28)) / (1.0 + np.hypot(fx, fy))
    total = (total - total.min()) / np.ptp(total)
    return 0.88 + 0.18 * total


def scanned_set(folder: str, asset_id: str, size: int) -> list[str]:
    return [
        pack(f"{folder}/diffuse", load_rgba(source(asset_id, "diffuse"), size), "color"),
        pack(f"{folder}/normal", load_rgba(source(asset_id, "normal"), size), "normal"),
        pack(f"{folder}/arm", load_rgba(source(asset_id, "arm"), size), "data"),
    ]


def model_set(folder: str, asset_id: str, stem: str, size: int) -> list[str]:
    """Packs the maps of a downloaded model, whose files are named `<stem>_<map>_<resolution>`."""
    maps = SOURCE_DIR / "models" / asset_id / "textures"

    def load(kind: str) -> np.ndarray | None:
        matches = sorted(maps.glob(f"{stem}_{kind}_*k.*"))
        return load_rgba(matches[-1], size) if matches else None

    color, normal, arm = load("diff"), load("nor_gl"), load("arm")
    if color is None or normal is None:
        sys.exit(f"Missing {maps}; run scripts/fetch_assets.py --models first")
    if arm is None:
        arm = np.full((size, size, 4), 255, np.uint8)
        arm[..., 1] = load("rough")[..., 0]
        arm[..., 2] = 0
    return [
        pack(f"{folder}/diffuse", color, "color"),
        pack(f"{folder}/normal", normal, "normal"),
        pack(f"{folder}/arm", arm, "data"),
    ]


def composed_set(folder: str, build, cutoff: float) -> list[str]:
    color, normal, arm = build(load_rgba, source)
    return [
        pack(f"{folder}/diffuse", color, "color", cutoff),
        pack(f"{folder}/normal", normal, "normal"),
        pack(f"{folder}/arm", arm, "data"),
    ]


def cloth_set() -> list[str]:
    """Two by two linen tiles (0.54 m) with soft periodic stains, neutral so materials can tint it."""
    size = 1024
    tiles = {k: np.tile(load_rgba(source("rough_linen", k), size // 2), (2, 2, 1)) for k in ("diffuse", "normal", "arm")}
    color = neutral_grey(tiles["diffuse"], 0.62)
    color[..., :3] = np.clip(color[..., :3] * periodic_stains(size)[..., None], 0, 255).astype(np.uint8)
    return [
        pack("cloth/diffuse", color, "color"),
        pack("cloth/normal", tiles["normal"], "normal"),
        pack("cloth/arm", tiles["arm"], "data"),
    ]


JOBS = {
    "floor": lambda: scanned_set("floor", "cobblestone_floor_08", 2048)
    + [pack("floor/depth", load_rgba(source("cobblestone_floor_08", "depth"), 1024), "height")],
    "pillars": lambda: scanned_set("pillars", "mossy_stone_wall", 2048),
    "dark_stone": lambda: scanned_set("dark_stone", "seaside_rock", 2048),
    "fort_wall": lambda: model_set("fort_wall", "modular_fort_01", "modular_fort_01_wall", 2048),
    "fort_trim": lambda: model_set("fort_trim", "modular_fort_01", "modular_fort_01_trim", 1024),
    "cliff": lambda: model_set("cliff", "namaqualand_cliff_02", "namaqualand_cliff_02", 1024),
    "rock": lambda: model_set("rock", "rock_moss_set_01", "rock_moss_set_01", 1024),
    "statue": lambda: model_set("statue", "gothic_statue", "gothic_statue", 1024),
    "metal": lambda: scanned_set("metal", "rust_coarse_01", 1024),
    "cloth": cloth_set,
    "leather": lambda: scanned_set("leather", "brown_leather", 1024),
    "wood": lambda: scanned_set("wood", "fine_grained_wood", 1024),
    "foliage": lambda: composed_set("foliage", build_foliage_atlas, 0.42),
    "banner": lambda: composed_set("banner", build_banner, 0.45),
}


def run_job(name: str) -> list[str]:
    return JOBS[name]()


def main() -> None:
    names = sys.argv[1:] or list(JOBS)
    with ProcessPoolExecutor(max_workers=6) as pool:
        for lines in pool.map(run_job, names):
            print("\n".join(lines))


if __name__ == "__main__":
    main()
