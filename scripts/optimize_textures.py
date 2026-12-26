#!/usr/bin/env python3
"""
Converts bloated 4K / 16-bit uncompressed PNG textures under assets/textures/{floor,pillars,metal}
into crisp 2K Zstandard-compressed KTX2 textures with full prebuilt mipmap chains.

Benefits:
- Eliminates ~130ms+ startup CPU mipmap-generation frame spikes (mip_level_count == 12 prebuilt).
- Properly generates mipmaps for 16-bit PNG sets (pillars & metal) that previously bypassed RGBA8 mipgen.
- Properly renormalizes tangent-space normal maps at every mip level and linear-light filters sRGB albedo.
- Shrinks assets/textures/ disk footprint dramatically while staying 100% compatible with Bevy 0.20.1 (`ktx2` + `zstd_rust`).
"""

from __future__ import annotations

import struct
from pathlib import Path

import numpy as np
import zstandard as zstd
from PIL import Image

ROOT_DIR = Path(__file__).resolve().parent.parent
TEX_DIR = ROOT_DIR / "assets" / "textures"

KTX2_IDENTIFIER = bytes([0xAB, 0x4B, 0x54, 0x58, 0x20, 0x32, 0x30, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A])

# Vulkan VkFormat constants supported natively by bevy_image 0.20.1
VK_FORMAT_R8_UNORM = 9
VK_FORMAT_R8G8B8A8_UNORM = 37
VK_FORMAT_R8G8B8A8_SRGB = 43
SUPERCOMPRESSION_ZSTD = 2


def load_image_u8(path: Path, max_size: int, channels: int) -> np.ndarray:
    """Loads PNG/JPG (including 16-bit PNGs) into uint8 HxWxC (or HxW for channels==1), resized to <= max_size."""
    img = Image.open(path)
    # Handle 16-bit grayscale / RGB PNGs safely via numpy before PIL resizing
    arr = np.array(img)
    if arr.dtype == np.uint16:
        arr = (arr >> 8).astype(np.uint8)
    elif arr.dtype != np.uint8:
        arr = np.clip(arr, 0, 255).astype(np.uint8)

    if arr.ndim == 2:
        mode = "L"
    elif arr.shape[2] == 3:
        mode = "RGB"
    else:
        mode = "RGBA"

    pil_img = Image.fromarray(arr, mode=mode)
    if channels == 1:
        pil_img = pil_img.convert("L")
    else:
        pil_img = pil_img.convert("RGBA")

    w, h = pil_img.size
    if w > max_size or h > max_size:
        scale = min(max_size / w, max_size / h)
        nw = max(1, int(round(w * scale)))
        nh = max(1, int(round(h * scale)))
        # Snap to power of two for clean mip chains
        nw = 1 << (nw.bit_length() - 1)
        nh = 1 << (nh.bit_length() - 1)
        pil_img = pil_img.resize((nw, nh), Image.Resampling.LANCZOS)

    out = np.array(pil_img, dtype=np.uint8)
    return out


def build_mip_chain(base: np.ndarray, is_srgb: bool, is_normal: bool) -> list[np.ndarray]:
    """Builds a full power-of-two mipmap chain from base level down to 1x1."""
    mips = [base]
    cur = base
    while cur.shape[0] > 1 or cur.shape[1] > 1:
        h, w = cur.shape[0], cur.shape[1]
        nh = max(1, h // 2)
        nw = max(1, w // 2)
        # Pad odd dimensions if any
        if cur.shape[0] == 1:
            cur = np.repeat(cur, 2, axis=0)
        if cur.shape[1] == 1:
            cur = np.repeat(cur, 2, axis=1)

        if cur.ndim == 2:
            f = cur.astype(np.float32)
            blocks = f.reshape(nh, 2, nw, 2)
            down = blocks.mean(axis=(1, 3))
            nxt = np.clip(np.round(down), 0, 255).astype(np.uint8)
        elif is_normal:
            f = cur[:, :, :3].astype(np.float32) / 127.5 - 1.0
            blocks = f.reshape(nh, 2, nw, 2, 3)
            avg = blocks.mean(axis=(1, 3))
            norm = np.linalg.norm(avg, axis=-1, keepdims=True)
            avg = np.where(norm > 1e-5, avg / np.maximum(norm, 1e-5), np.array([0.0, 0.0, 1.0], dtype=np.float32))
            rgb = np.clip(np.round((avg * 0.5 + 0.5) * 255.0), 0, 255).astype(np.uint8)
            alpha = np.full((nh, nw, 1), 255, dtype=np.uint8)
            nxt = np.concatenate([rgb, alpha], axis=-1)
        elif is_srgb:
            rgb = (cur[:, :, :3].astype(np.float32) / 255.0) ** 2.2
            a = cur[:, :, 3:4].astype(np.float32) / 255.0
            rgb_down = rgb.reshape(nh, 2, nw, 2, 3).mean(axis=(1, 3))
            a_down = a.reshape(nh, 2, nw, 2, 1).mean(axis=(1, 3))
            rgb_u8 = np.clip(np.round((np.maximum(rgb_down, 0.0) ** (1.0 / 2.2)) * 255.0), 0, 255).astype(np.uint8)
            a_u8 = np.clip(np.round(a_down * 255.0), 0, 255).astype(np.uint8)
            nxt = np.concatenate([rgb_u8, a_u8], axis=-1)
        else:
            f = cur.astype(np.float32)
            down = f.reshape(nh, 2, nw, 2, 4).mean(axis=(1, 3))
            nxt = np.clip(np.round(down), 0, 255).astype(np.uint8)

        mips.append(nxt)
        cur = nxt
    return mips


def build_basic_dfd(channels: int, is_srgb: bool) -> bytes:
    """Builds a valid Khronos KTX2 Basic Data Format Descriptor (version 2)."""
    # Basic DFD header: 24 bytes + 16 bytes per channel sample
    sample_count = channels
    descriptor_block_size = 24 + 16 * sample_count
    total_size = 4 + descriptor_block_size

    color_model = 1  # KHR_DF_MODEL_RGBSDA
    color_primaries = 1  # KHR_DF_PRIMARIES_BT709
    transfer_function = 2 if is_srgb else 1  # SRGB vs LINEAR
    flags = 0

    dfd = bytearray()
    dfd += struct.pack("<I", total_size)
    # 24-byte basic descriptor header:
    # word0: vendorId(17) | descriptorType(15) -> 0
    # word1: versionNumber(16)=2 | descriptorBlockSize(16)
    # word2: colorModel(8) | colorPrimaries(8) | transferFunction(8) | flags(8)
    # word3: texelBlockDimension[0..3] = 0,0,0,0
    # word4: bytesPlane[0..3] = channels, 0, 0, 0
    # word5: bytesPlane[4..7] = 0, 0, 0, 0
    dfd += struct.pack("<I", 0)
    dfd += struct.pack("<HH", 2, descriptor_block_size)
    dfd += struct.pack("<BBBB", color_model, color_primaries, transfer_function, flags)
    dfd += struct.pack("<BBBB", 0, 0, 0, 0)
    dfd += struct.pack("<BBBB", channels, 0, 0, 0)
    dfd += struct.pack("<BBBB", 0, 0, 0, 0)

    channel_ids = [0, 1, 2, 15] if channels == 4 else [0]  # R, G, B, A(15)
    for idx, ch_id in enumerate(channel_ids):
        bit_offset = idx * 8
        bit_length = 7  # 8 - 1
        # samplePosition[0..3] = 0, sampleLower = 0, sampleUpper = 255
        dfd += struct.pack("<HBBBBBBII", bit_offset, bit_length, ch_id, 0, 0, 0, 0, 0, 255)

    assert len(dfd) == total_size
    return bytes(dfd)


def write_ktx2_zstd(out_path: Path, mips: list[np.ndarray], vk_format: int, channels: int, is_srgb: bool) -> None:
    """Writes a Khronos-compliant KTX2 file with Zstandard supercompressed mip levels."""
    height, width = mips[0].shape[0], mips[0].shape[1]
    level_count = len(mips)
    compressor = zstd.ZstdCompressor(level=12)

    raw_levels = [m.tobytes() for m in mips]
    comp_levels = [compressor.compress(b) for b in raw_levels]

    dfd = build_basic_dfd(channels, is_srgb)

    header_size = 80
    level_index_size = 24 * level_count
    dfd_offset = header_size + level_index_size
    dfd_length = len(dfd)

    # KTX2 spec stores mip levels from smallest (level_count-1) to largest (0)
    cursor = dfd_offset + dfd_length
    # Align data start to 4 bytes
    pad = (4 - (cursor % 4)) % 4
    cursor += pad

    level_entries: list[tuple[int, int, int]] = [(0, 0, 0)] * level_count
    payload = bytearray(b"\x00" * pad)

    for lvl in reversed(range(level_count)):
        cbytes = comp_levels[lvl]
        ubytes = len(raw_levels[lvl])
        level_entries[lvl] = (cursor, len(cbytes), ubytes)
        payload += cbytes
        cursor += len(cbytes)

    header = bytearray()
    header += KTX2_IDENTIFIER
    header += struct.pack(
        "<IIIIIIIIIIIII",
        vk_format,
        1,  # typeSize (1 byte per component)
        width,
        height,
        0,  # pixelDepth
        0,  # layerCount
        1,  # faceCount
        level_count,
        SUPERCOMPRESSION_ZSTD,
        dfd_offset,
        dfd_length,
        0,  # kvdByteOffset
        0,  # kvdByteLength
    )
    header += struct.pack("<QQ", 0, 0)  # sgdByteOffset, sgdByteLength
    assert len(header) == 80

    level_index = bytearray()
    for byte_off, byte_len, uncomp_len in level_entries:
        level_index += struct.pack("<QQQ", byte_off, byte_len, uncomp_len)

    out_path.write_bytes(bytes(header) + bytes(level_index) + dfd + bytes(payload))


def convert_texture(src: Path, dst: Path, max_size: int, channels: int, is_srgb: bool, is_normal: bool) -> None:
    arr = load_image_u8(src, max_size=max_size, channels=channels)
    mips = build_mip_chain(arr, is_srgb=is_srgb, is_normal=is_normal)
    vk_fmt = (
        VK_FORMAT_R8_UNORM
        if channels == 1
        else (VK_FORMAT_R8G8B8A8_SRGB if is_srgb else VK_FORMAT_R8G8B8A8_UNORM)
    )
    write_ktx2_zstd(dst, mips, vk_fmt, channels, is_srgb)
    src_mb = src.stat().st_size / (1024 * 1024)
    dst_mb = dst.stat().st_size / (1024 * 1024)
    print(f"[ok] {src.relative_to(ROOT_DIR)} ({src_mb:.1f} MB) -> {dst.relative_to(ROOT_DIR)} ({dst_mb:.1f} MB, {arr.shape[1]}x{arr.shape[0]}, {len(mips)} mips)")


def main() -> None:
    jobs = [
        # Floor: crisp 2K KTX2 (was 4K 21-31MB uncompressed PNGs!) + 1K depth
        ("floor/diffuse.jpg", "floor/diffuse.ktx2", 2048, 4, True, False),
        ("floor/normal.png", "floor/normal.ktx2", 2048, 4, False, True),
        ("floor/arm.png", "floor/arm.ktx2", 2048, 4, False, False),
        ("floor/depth.png", "floor/depth.ktx2", 1024, 1, False, False),
        # Pillars: crisp 2K KTX2 (was 16-bit 26-27MB RGBA PNGs without mipmaps!)
        ("pillars/diffuse.png", "pillars/diffuse.ktx2", 2048, 4, True, False),
        ("pillars/normal.png", "pillars/normal.ktx2", 2048, 4, False, True),
        ("pillars/arm.png", "pillars/arm.ktx2", 2048, 4, False, False),
        # Metal: crisp 1K KTX2 (used on braziers, rings, fallback knight armor; was 20-22MB 16-bit PNGs!)
        ("metal/diffuse.png", "metal/diffuse.ktx2", 1024, 4, True, False),
        ("metal/normal.png", "metal/normal.ktx2", 1024, 4, False, True),
        ("metal/arm.png", "metal/arm.ktx2", 1024, 4, False, False),
    ]

    for src_rel, dst_rel, max_sz, ch, is_srgb, is_norm in jobs:
        src = TEX_DIR / src_rel
        dst = TEX_DIR / dst_rel
        if not src.exists():
            print(f"[skip] missing {src_rel}")
            continue
        convert_texture(src, dst, max_sz, ch, is_srgb, is_norm)


if __name__ == "__main__":
    main()
