#!/usr/bin/env python3
"""
Idempotent CC0 asset fetcher for Ashbound.

Downloads:
1. Poly Haven CC0 PBR texture sources (into target/asset_sources/, packed afterwards by
   optimize_textures.py) & dusk HDRI via the official Poly Haven REST API
   (https://api.polyhaven.com).
2. Free CC0 rigged humanoid/knight GLB models (validated for glTF binary magic
   header and inspected for animation clip names).

Zero-fragility guarantee: if offline or any remote endpoint is unreachable,
the script logs a clear warning and exits 0; the game falls back seamlessly to
procedural PBR textures and articulated armored rigs.

With `--models` it instead downloads the model sources for build_environment_models.py.
"""

from __future__ import annotations

import json
import struct
import sys
import urllib.error
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

USER_AGENT = "cc0-asset-fetcher/1.0"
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


# Poly Haven texture sets packed by `optimize_textures.py`. Each entry names the Poly Haven asset
# and the resolution to download. Sources stay out of git; only the packed KTX2 files ship.
TEXTURE_SOURCES: dict[str, str] = {
    "cobblestone_floor_08": "4k",
    "mossy_stone_wall": "2k",
    "seaside_rock": "2k",
    "rust_coarse_01": "2k",
    "rough_linen": "2k",
    "brown_leather": "2k",
    "fine_grained_wood": "2k",
    "fern_02": "2k",
    "grass_medium_02": "2k",
    "nettle_plant": "2k",
}
SOURCE_DIR = ROOT_DIR / "target" / "asset_sources"
SOURCE_MAPS = {
    "Diffuse": "diffuse",
    "dry_diff": "dry",
    "nor_gl": "normal",
    "arm": "arm",
    "Alpha": "alpha",
}


def fetch_texture_source(asset_id: str, resolution: str) -> bool:
    """Downloads one Poly Haven texture set into target/asset_sources/<asset_id>/."""
    try:
        manifest = http_get_json(f"https://api.polyhaven.com/files/{asset_id}")
    except (urllib.error.URLError, TimeoutError, OSError, ValueError) as exc:
        print(f"[warn] Poly Haven lookup failed for {asset_id}: {exc}")
        return False
    wanted = dict(SOURCE_MAPS)
    if asset_id == "cobblestone_floor_08":
        wanted["Displacement"] = "depth"
    ok = True
    for channel, stem in wanted.items():
        resolutions = manifest.get(channel)
        if not isinstance(resolutions, dict):
            continue
        formats = resolutions.get(resolution) or resolutions.get("2k") or {}
        entry = formats.get("png") or formats.get("jpg")
        if not entry:
            continue
        suffix = Path(entry["url"]).suffix
        ok &= download_file(entry["url"], SOURCE_DIR / asset_id / f"{stem}{suffix}")
    return ok


# Poly Haven models cut down by `build_environment_models.py`, with the texture resolution to fetch.
MODEL_SOURCES: dict[str, str] = {
    "modular_fort_01": "2k",
    "gothic_statue": "1k",
    "rock_moss_set_01": "1k",
    "namaqualand_cliff_02": "1k",
    "tree_small_02": "1k",
    "island_tree_01": "1k",
}


def fetch_model_source(asset_id: str, resolution: str) -> bool:
    """Downloads one glTF model with its textures into target/asset_sources/models/<asset_id>/."""
    try:
        manifest = http_get_json(f"https://api.polyhaven.com/files/{asset_id}")
        entry = manifest["gltf"][resolution]["gltf"]
    except (urllib.error.URLError, TimeoutError, OSError, ValueError, KeyError) as exc:
        print(f"[warn] Poly Haven model lookup failed for {asset_id}: {exc}")
        return False
    folder = (SOURCE_DIR / "models" / asset_id).resolve()
    ok = download_file(entry["url"], folder / f"{asset_id}.gltf")
    for relative, part in entry["include"].items():
        dest = (folder / relative).resolve()
        if not dest.is_relative_to(folder):
            print(f"[warn] {asset_id} lists a file outside its folder: {relative}")
            return False
        ok &= download_file(part["url"], dest)
    return ok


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
    print("[warn] Could not fetch HDRI; the procedural sky fallback will be used.")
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
    if "--models" in sys.argv[1:]:
        with ThreadPoolExecutor(max_workers=6) as pool:
            fetched = list(pool.map(lambda item: fetch_model_source(*item), MODEL_SOURCES.items()))
        return 0 if all(fetched) else 1
    print("=== Ashbound CC0 Asset Fetcher ===")
    with ThreadPoolExecutor(max_workers=6) as pool:
        fetched = list(pool.map(lambda item: fetch_texture_source(*item), TEXTURE_SOURCES.items()))
    if all(fetched):
        print("[info] Run scripts/optimize_textures.py to pack the sources into assets/textures/")
    fetch_polyhaven_hdri(["kloppenheim_07_puresky"], "dusk_sky")
    fetch_cc0_models()
    verify_voice_assets()
    print("=== Asset fetch complete ===")
    return 0


if __name__ == "__main__":
    sys.exit(main())
