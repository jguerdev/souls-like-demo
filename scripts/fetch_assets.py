#!/usr/bin/env python3
"""
Idempotent CC0 asset fetcher for Ashbound.

Downloads:
1. Poly Haven CC0 2K PBR textures (floor, pillars, metal) & dusk/moonlit HDRI
   via the official Poly Haven REST API (https://api.polyhaven.com).
2. Free CC0 rigged humanoid/knight GLB models (validated for glTF binary magic
   header and inspected for animation clip names).

Zero-fragility guarantee: if offline or any remote endpoint is unreachable,
the script logs a clear warning and exits 0; the game falls back seamlessly to
procedural PBR textures and articulated armored rigs.
"""

from __future__ import annotations

import json
import struct
import sys
import urllib.error
import urllib.request
from pathlib import Path

USER_AGENT = "AshboundPrototype/0.1 (CC0 Asset Fetcher)"
TIMEOUT_S = 25

ROOT_DIR = Path(__file__).resolve().parent.parent
ASSETS_DIR = ROOT_DIR / "assets"
TEX_DIR = ASSETS_DIR / "textures"
ENV_DIR = ASSETS_DIR / "environment"
MODEL_DIR = ASSETS_DIR / "models"
VOICE_DIR = ASSETS_DIR / "audio" / "voice"


def http_get_bytes(url: str) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    with urllib.request.urlopen(req, timeout=TIMEOUT_S) as resp:
        return resp.read()


def http_get_json(url: str) -> dict:
    return json.loads(http_get_bytes(url).decode("utf-8"))


def download_file(url: str, dest: Path, expected_magic: bytes | None = None) -> bool:
    if dest.exists() and dest.stat().st_size > 1024:
        if expected_magic is None or dest.read_bytes()[: len(expected_magic)] == expected_magic:
            print(f"[skip] {dest.relative_to(ROOT_DIR)} already exists")
            return True
    dest.parent.mkdir(parents=True, exist_ok=True)
    try:
        data = http_get_bytes(url)
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        print(f"[warn] failed to download {url}: {exc}")
        return False

    if expected_magic is not None and not data.startswith(expected_magic):
        print(f"[warn] magic header mismatch for {url}; skipping")
        return False

    dest.write_bytes(data)
    print(f"[ok]   {dest.relative_to(ROOT_DIR)} ({len(data) / 1024:.1f} KiB)")
    return True


def fetch_polyhaven_pbr(
    candidates: list[str], out_subdir: str, prefer_res: str = "2k", force: bool = False
) -> bool:
    maps_to_fetch = {
        "Diffuse": "diffuse",
        "nor_gl": "normal",
        "arm": "arm",
        "Rough": "roughness",
        "Displacement": "displacement",
    }
    for asset_id in candidates:
        api_url = f"https://api.polyhaven.com/files/{asset_id}"
        try:
            manifest = http_get_json(api_url)
        except Exception as exc:
            print(f"[warn] Poly Haven lookup failed for {asset_id}: {exc}")
            continue

        fetched_any = False
        for ph_key, local_stem in maps_to_fetch.items():
            channel = manifest.get(ph_key)
            if not isinstance(channel, dict):
                continue
            # Keep displacement at 2k for fast parallax lookup; fetch diffuse/normal/arm at prefer_res
            want_res = "2k" if ph_key == "Displacement" else prefer_res
            res_map = channel.get(want_res) or channel.get("2k") or channel.get("1k")
            if not isinstance(res_map, dict):
                continue
            # Prefer jpg for 4k diffuse/arm (compact & fast to load) or png when available
            ext_order = ("jpg", "png") if want_res == "4k" and ph_key == "Diffuse" else ("png", "jpg")
            chosen_ext = None
            chosen_url = None
            for ext in ext_order:
                entry = res_map.get(ext)
                if isinstance(entry, dict) and entry.get("url"):
                    chosen_ext = ext
                    chosen_url = entry["url"]
                    break
            if not chosen_url or not chosen_ext:
                continue
            dest = TEX_DIR / out_subdir / f"{local_stem}.{chosen_ext}"
            if force and dest.exists():
                dest.unlink()
            if download_file(chosen_url, dest):
                fetched_any = True
        if fetched_any:
            print(f"[info] Poly Haven PBR '{asset_id}' -> assets/textures/{out_subdir}/")
            return True
    print(f"[warn] Could not fetch PBR set for {out_subdir}; procedural fallback will be used.")
    return False


def fetch_polyhaven_hdri(candidates: list[str], out_name: str) -> bool:
    for asset_id in candidates:
        api_url = f"https://api.polyhaven.com/files/{asset_id}"
        try:
            manifest = http_get_json(api_url)
        except Exception as exc:
            print(f"[warn] Poly Haven HDRI lookup failed for {asset_id}: {exc}")
            continue

        hdri = manifest.get("hdri")
        if not isinstance(hdri, dict):
            continue
        res_map = hdri.get("2k") or hdri.get("1k")
        if not isinstance(res_map, dict):
            continue
        for ext in ("hdr", "exr"):
            entry = res_map.get(ext)
            if isinstance(entry, dict) and entry.get("url"):
                dest = ENV_DIR / f"{out_name}.{ext}"
                if download_file(entry["url"], dest):
                    print(f"[info] Poly Haven HDRI '{asset_id}' -> {dest.relative_to(ROOT_DIR)}")
                    return True
    print("[warn] Could not fetch HDRI; procedural moonlit lighting fallback will be used.")
    return False


def inspect_glb_animations(path: Path) -> list[str]:
    data = path.read_bytes()
    if len(data) < 20 or data[:4] != b"glTF":
        return []
    chunk_len, chunk_type = struct.unpack_from("<II", data, 12)
    if chunk_type != 0x4E4F534A:  # JSON
        return []
    gltf_json = json.loads(data[20 : 20 + chunk_len].decode("utf-8"))
    anims = gltf_json.get("animations", [])
    return [a.get("name", f"clip_{i}") for i, a in enumerate(anims)]


def fetch_cc0_models() -> None:
    # Public CC0 rigged knight/warrior mirrors (Khronos/CC0 sample or KayKit CC0 mirrors).
    # If unavailable, Ashbound renders its articulated PBR dark-iron armored knight rigs.
    model_sources = {
        "player.glb": [
            "https://raw.githubusercontent.com/KayKit-Game-Assets/KayKit-Character-Pack-Adventurers-1.0/main/Characters/gltf/Knight.glb",
        ],
        "boss.glb": [
            "https://raw.githubusercontent.com/KayKit-Game-Assets/KayKit-Character-Pack-Skeletons-1.0/main/characters/gltf/Skeleton_Warrior.glb",
        ],
    }

    for filename, urls in model_sources.items():
        dest = MODEL_DIR / filename
        fetched = False
        for url in urls:
            if download_file(url, dest, expected_magic=b"glTF"):
                clips = inspect_glb_animations(dest)
                print(
                    f"[info] Validated {dest.relative_to(ROOT_DIR)} (glTF magic ok, "
                    f"{len(clips)} animation clips: {clips[:8]})"
                )
                fetched = True
                break
        if not fetched:
            print(
                f"[warn] No CC0 GLB fetched for {filename}; "
                "built-in articulated PBR armored rig fallback will be used."
            )


def verify_voice_assets() -> None:
    """Verifies RIFF/WAVE headers for shipped CC0 human boss vocal clips in assets/audio/voice/."""
    required = [
        "grunt_1.wav",
        "grunt_2.wav",
        "grunt_3.wav",
        "grunt_4.wav",
        "scream_1.wav",
        "scream_2.wav",
        "scream_3.wav",
        "scream_4.wav",
        "charge_roar.wav",
        "pain_1.wav",
        "pain_2.wav",
        "death.wav",
        "cutscene_line.wav",
        "phase3_roar.wav",
        "phase3_scream_1.wav",
        "phase3_scream_2.wav",
        "phase3_scream_3.wav",
        "phase3_grunt_1.wav",
        "phase3_grunt_2.wav",
        "prayer_1.wav",
        "prayer_2.wav",
        "prayer_3.wav",
        "prayer_4.wav",
        "prayer_5.wav",
        "prayer_6.wav",
    ]
    valid = 0
    for name in required:
        p = VOICE_DIR / name
        if p.exists() and p.stat().st_size > 1024 and p.read_bytes()[:4] == b"RIFF":
            valid += 1
        else:
            print(f"[warn] Missing or invalid voice WAV: {p.relative_to(ROOT_DIR)} (procedural fallback active)")
    print(f"[info] Verified {valid}/{len(required)} CC0 human boss vocal WAV clips in assets/audio/voice/")


def main() -> int:
    print("=== Ashbound CC0 Asset Fetcher ===")
    fetch_polyhaven_pbr(["cobblestone_floor_08", "stone_tiles_02"], "floor", prefer_res="4k")
    fetch_polyhaven_pbr(["mossy_stone_wall", "castle_brick_broken_06"], "pillars", prefer_res="2k")
    fetch_polyhaven_pbr(["metal_plate", "rusty_metal_02"], "metal", prefer_res="2k")
    fetch_polyhaven_hdri(["kloppenheim_02", "moonless_golf"], "dusk_sky")
    fetch_cc0_models()
    verify_voice_assets()
    print("=== Asset fetch complete ===")
    return 0


if __name__ == "__main__":
    sys.exit(main())
