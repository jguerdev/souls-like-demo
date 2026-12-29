#!/usr/bin/env python3
"""
Mixes the recorded CC0 sounds of Ashbound into `assets/audio/sfx/`.

Downloads the sources listed in assets/audio/LICENSES.md into target/asset_sources/sounds/, then
layers, trims, and levels them. Needs numpy and ffmpeg, plus bsdtar for the .7z packs.

    python3 scripts/build_sounds.py                 # everything
    python3 scripts/build_sounds.py parry_clang     # only some clips
"""

from __future__ import annotations

import subprocess
import sys
import urllib.request
import wave
import zipfile
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ROOT / "target/asset_sources/sounds"
OUT = ROOT / "assets/audio/sfx"
RATE = 44_100

# Short id -> file on OpenGameArt. Every pack is CC0; see assets/audio/LICENSES.md.
PACKS = {
    "sword": "weapons-apparel.zip",
    "swish": "swoshes.7z",
    "iron": "cast_iron_clangs.7z",
    "rpg": "rpg_sound_pack.zip",
    "rpg80": "80-CC0-RPG-SFX_0.zip",
    "breaking": "sfx_breaking_and_falling.zip",
    "steps": "Fantozzi-footsteps.7z",
    "squish": "independent_nu_ljudbank-wet_squish_slurp_impacts.7z",
    "impact": "impact_-_starninjas.zip",
    "thwack": "thwack-1.0.zip",
    "boom": "NenadSimic%20-%20Muffled%20Distant%20Explosion.wav",
    "cavein": "cave_in_-_starninjas.ogg",
    "ignition": "ignition.flac",
    "fireplace": "fire.wav",
    "storm": "storm_arwen_2022.flac",
}


def fetch(pack: str) -> None:
    """Downloads and unpacks one source into its own folder, once."""
    folder = SOURCES / pack
    done = folder / ".done"
    if done.exists():
        return
    folder.mkdir(parents=True, exist_ok=True)
    file = folder / PACKS[pack]
    url = f"https://opengameart.org/sites/default/files/{PACKS[pack]}"
    request = urllib.request.Request(url, headers={"User-Agent": "cc0-asset-fetcher/1.0"})
    with urllib.request.urlopen(request, timeout=600) as response:
        file.write_bytes(response.read())
    if file.suffix == ".zip":
        with zipfile.ZipFile(file) as archive:
            archive.extractall(folder)
    elif file.suffix == ".7z":
        subprocess.run(["bsdtar", "-xf", file, "-C", folder], check=True)
    done.touch()


@lru_cache(maxsize=None)
def load(pack: str, name: str) -> np.ndarray:
    """One recording as mono samples. `name` is a file name without its extension."""
    found = [
        p for p in sorted((SOURCES / pack).rglob("*"))
        if p.is_file() and "__MACOSX" not in p.parts and p.name.split(".flac")[0].split(".mp3")[0]
        .removesuffix(".wav").removesuffix(".ogg") == name
    ]
    if not found:
        raise FileNotFoundError(f"{name} in {pack}")
    raw = subprocess.run(
        ["ffmpeg", "-v", "error", "-i", found[0], "-f", "f32le", "-ac", "1", "-ar", str(RATE), "-"],
        capture_output=True, check=True,
    ).stdout
    return np.frombuffer(raw, np.float32).astype(np.float64)


# ── Processing ───────────────────────────────────────────────────────────────


def band(x: np.ndarray, low: float = 0.0, high: float = 0.0) -> np.ndarray:
    """Second-order high-pass at `low` Hz and low-pass at `high` Hz; zero leaves that side open."""
    size = len(x) + 4096
    freq = np.fft.rfftfreq(size, 1 / RATE)
    gain = np.ones_like(freq)
    if low:
        gain *= 1 / np.sqrt(1 + (low / np.maximum(freq, 1e-3)) ** 4)
    if high:
        gain *= 1 / np.sqrt(1 + (freq / high) ** 4)
    return np.fft.irfft(np.fft.rfft(x, size) * gain, size)[: len(x)]


def fade(x: np.ndarray, attack: float, release: float) -> np.ndarray:
    x = x.copy()
    a, r = min(int(attack * RATE), len(x)), min(int(release * RATE), len(x))
    if a:
        x[:a] *= np.linspace(0, 1, a)
    if r:
        x[-r:] *= np.cos(np.linspace(0, np.pi / 2, r)) ** 2
    return x


def loudness(x: np.ndarray) -> float:
    """Loudest 50 ms in dBFS with A-weighting, close to how loud a short sound seems."""
    size = len(x) + 4096
    f2 = np.fft.rfftfreq(size, 1 / RATE) ** 2
    weight = 1.2589 * 12194**2 * f2**2 / (
        (f2 + 20.6**2) * np.sqrt((f2 + 107.7**2) * (f2 + 737.9**2)) * (f2 + 12194**2))
    power = np.fft.irfft(np.fft.rfft(x, size) * weight, size)[: len(x)] ** 2
    window = min(int(0.05 * RATE), len(x))
    total = np.cumsum(np.concatenate([[0.0], power]))
    return 10 * np.log10((total[window:] - total[:-window]).max() / window + 1e-12)


def limit(x: np.ndarray, ceiling: float = 0.89) -> np.ndarray:
    """Turns peaks above the ceiling down smoothly instead of cutting them off."""
    reach = int(0.004 * RATE)
    peaks = np.abs(x)
    padded = np.pad(peaks, reach)
    held = np.lib.stride_tricks.sliding_window_view(padded, 2 * reach + 1).max(axis=1)
    gain = np.minimum(1.0, ceiling / np.maximum(held, 1e-9))
    smooth = np.convolve(np.pad(gain, reach, mode="edge"), np.hanning(2 * reach + 1), "valid")
    return x * np.minimum(gain, smooth / np.hanning(2 * reach + 1).sum())


def reflections(x: np.ndarray, seconds: float, amount: float) -> np.ndarray:
    """Adds the echo of stone ruins."""
    rng = np.random.default_rng(3)
    t = np.arange(int(seconds * RATE)) / RATE
    tail = band(rng.normal(size=len(t)) * np.exp(-t * 6.9 / seconds), 180, 3800)
    tail[: int(0.012 * RATE)] = 0
    tail /= np.sqrt((tail**2).sum())
    size = len(x) + len(tail)
    wet = np.fft.irfft(np.fft.rfft(x, size) * np.fft.rfft(tail, size), size)
    return np.pad(x, (0, len(tail))) + wet * amount


@dataclass
class Layer:
    pack: str
    name: str
    gain: float = 1.0
    speed: float = 1.0  # Below 1 is slower and deeper.
    delay: float = 0.0
    low: float = 0.0
    high: float = 0.0
    length: float = 9.0
    lead: float = 0.012  # Most time kept between the start and the loudest point.
    attack: float = 0.002

    def render(self) -> np.ndarray:
        x = band(load(self.pack, self.name), 28.0)
        size = np.abs(x)
        peak = int(size.argmax())
        onset = int(np.argmax(size > size[peak] * 0.06))
        start = max(onset - int(0.001 * RATE), peak - int(self.lead * self.speed * RATE), 0)
        x = x[start:] / size[peak]
        at = np.arange(0, len(x) - 1, self.speed)
        x = band(np.interp(at, np.arange(len(x)), x), self.low, self.high)
        x = x[: int(self.length * RATE)]
        x = fade(x, self.attack, min(0.35 * len(x) / RATE, 0.25))
        return np.pad(x * self.gain, (int(self.delay * RATE), 0))


def mix(layers: list[Layer], level: float, echo: tuple[float, float] | None = None) -> np.ndarray:
    parts = [layer.render() for layer in layers]
    out = np.zeros(max(map(len, parts)))
    for part in parts:
        out[: len(part)] += part
    if echo:
        out = reflections(out, *echo)
    # Drop the inaudible tail.
    tail = np.convolve(np.abs(out), np.ones(441) / 441, "same")
    end = len(out) - int(np.argmax(tail[::-1] > tail.max() * 0.004))
    out = fade(out[:end], 0.001, min(0.08, end / RATE * 0.3))
    for _ in range(3):  # Limiting lowers the level a little, so approach it.
        out = limit(out * 10 ** ((level - loudness(out)) / 20))
    return out


def loop(pack: str, name: str, start: float, length: float, cross: float, level: float,
         low: float, high: float) -> np.ndarray:
    """A seamless loop: its end is blended into the part right before its start."""
    x = band(load(pack, name), low, high)
    a, n, c = int(start * RATE), int(length * RATE), int(cross * RATE)
    body = x[a : a + n].copy()
    ramp = np.linspace(0, np.pi / 2, c)
    body[-c:] = body[-c:] * np.cos(ramp) + x[a - c : a] * np.sin(ramp)
    for _ in range(3):
        body = limit(body * 10 ** ((level - loudness(body)) / 20))
    return body


# ── Recipes ──────────────────────────────────────────────────────────────────


def swish(n: int, **kw) -> Layer:
    return Layer("swish", f"swosh-{n:02}", **{"lead": 0.06, "attack": 0.008, "low": 70, **kw})


def clash(n: int, **kw) -> Layer:
    return Layer("sword", f"sword-knife-clash-{n:02}", **kw)


def scrape(n: int, **kw) -> Layer:
    return Layer("sword", f"sword-thermos-scrape-{n:02}", **{"lead": 0.2, "attack": 0.03, **kw})


def iron(n: int, **kw) -> Layer:
    return Layer("iron", f"cast iron clangs - Marker #{n}", **kw)


def wet(n: int, **kw) -> Layer:
    return Layer("squish", f"impactsplat{n:02}", **{"lead": 0.03, **kw})


def rock(name: str, **kw) -> Layer:
    return Layer("breaking", f"bfh1_rock_{name}", **kw)


def boom(**kw) -> Layer:
    return Layer("boom", "NenadSimic%20-%20Muffled%20Distant%20Explosion", **kw)


def fire(n: int, **kw) -> Layer:
    return Layer("rpg80", f"spell_fire_{n:02}", **{"lead": 0.12, "attack": 0.02, **kw})


def boot(n: int, **kw) -> Layer:
    return Layer("sword", f"boots-leather-step-{n:02}", **kw)


def stone_step(n: int, **kw) -> Layer:
    side = "L" if n % 2 == 0 else "R"
    return Layer("steps", f"Fantozzi-Stone{side}{n // 2 + 1}", **{"lead": 0.03, **kw})


def armor(n: int, **kw) -> Layer:
    pack, name = [
        ("rpg", "armor-light"), ("rpg", "chainmail1"), ("rpg", "chainmail2"),
        ("rpg80", "metal_01"), ("rpg80", "metal_03"),
    ][n % 5]
    return Layer(pack, name, **{"lead": 0.08, "attack": 0.01, **kw})


# Loudness targets: the parry stands out most, then hits, wind-ups, swings, and movement.
CLIPS = {
    "player_swing": lambda: [
        mix([swish(a, speed=0.92, low=140), swish(b, speed=1.25, gain=0.35, low=300)], -17)
        for a, b in ((17, 8), (14, 12), (22, 15), (20, 11))
    ],
    "boss_cleave": lambda: [
        mix([swish(a, speed=0.52, lead=0.08), swish(b, speed=0.8, gain=0.6, delay=0.02),
             scrape(c, speed=0.8, gain=0.10, length=0.4, lead=0.08)], -14)
        for a, b, c in ((13, 16, 1), (22, 20, 2), (17, 14, 3), (12, 8, 4))
    ],
    "boss_thrust": lambda: [
        mix([swish(a, speed=0.72, low=90), scrape(b, speed=1.0, gain=0.22, length=0.35, lead=0.05)], -14)
        for a, b in ((5, 4), (8, 5), (11, 3))
    ],
    "boss_pommel": lambda: [
        mix([swish(a, speed=0.62), armor(b, speed=0.8, gain=0.3)], -14)
        for a, b in ((3, 0), (9, 1), (10, 3))
    ],
    "boss_overhead": lambda: [
        mix([swish(a, speed=0.5, lead=0.09), swish(b, speed=0.42, gain=0.7, delay=0.03, lead=0.09)], -13)
        for a, b in ((29, 13), (13, 22), (30, 17))
    ],
    "boss_spin": lambda: [
        mix([swish(a, speed=0.62, lead=0.1), swish(b, speed=0.6, gain=0.8, delay=0.26)], -14)
        for a, b in ((29, 14), (30, 22), (31, 20))
    ],
    "boss_flame_slash": lambda: [
        mix([swish(a, speed=0.5, lead=0.08), fire(b, speed=0.75, gain=0.9, lead=0.08),
             Layer("ignition", "ignition", gain=0.4, speed=0.7, lead=0.1, attack=0.02)], -12)
        for a, b in ((13, 6), (22, 5), (17, 4))
    ],
    "flame_ignite": lambda: [
        mix([Layer("ignition", "ignition", speed=a, lead=0.08, attack=0.01),
             fire(b, speed=0.65, gain=0.9, lead=0.1), boom(gain=0.5, speed=1.5, high=400)],
            -12, (0.9, 0.25))
        for a, b in ((0.62, 3), (0.7, 4))
    ],
    # The blade drawn over stone, with the steel ringing: the warning before a heavy attack.
    "boss_telegraph": lambda: [
        mix([scrape(a, speed=0.55, gain=0.8, high=6500, length=0.8, lead=0.12),
             clash(b, speed=0.5, gain=0.55, attack=0.02, length=1.1)], -13, (1.0, 0.25))
        for a, b in ((2, 4), (3, 6), (5, 9))
    ],
    # Mail shifting and a short scrape: the warning before his lighter attacks.
    "boss_ready": lambda: [
        mix([armor(a, speed=0.75, lead=0.03), armor(a + 1, speed=0.65, gain=0.6, delay=0.05),
             scrape(b, speed=0.7, gain=0.3, high=6500, length=0.35, lead=0.05)], -16)
        for a, b in ((0, 1), (1, 4), (2, 2), (4, 5))
    ],
    "axe_hit": lambda: [
        mix([iron(a, speed=0.85, gain=0.8, length=0.45), clash(b, speed=0.8, gain=0.35, length=0.35),
             Layer("thwack", f"thwack-{c:02}", gain=0.8, speed=0.9), wet(d, gain=0.45, speed=0.9)], -11)
        for a, b, c, d in ((10, 1, 5, 3), (11, 14, 2, 7), (25, 2, 3, 2), (26, 28, 5, 6))
    ],
    "greatsword_hit": lambda: [
        mix([Layer("impact", f"impact.{a}", speed=0.75), clash(b, speed=0.7, gain=0.4, length=0.4),
             wet(c, gain=0.6, speed=0.85), iron(d, speed=0.7, gain=0.7, length=0.4)], -10.5)
        for a, b, c, d in ((1, 3, 1, 13), (4, 13, 5, 14), (6, 15, 4, 15), (8, 37, 6, 16))
    ],
    "heavy_slam": lambda: [
        mix([boom(speed=1.35, gain=0.9), iron(a, speed=0.6, gain=0.9, length=0.6),
             rock(b, speed=0.8, gain=0.4, delay=0.03), wet(c, speed=0.75, gain=0.45)],
            -10, (0.8, 0.2))
        for a, b, c in ((13, "falling_01", 1), (14, "breaking_02", 6), (15, "falling_09", 3))
    ],
    "parry_attempt": lambda: [
        mix([Layer("rpg80", f"blade_{n:02}", speed=0.8, lead=0.03), swish(15 + n, gain=0.6)], -18)
        for n in (1, 2, 3)
    ],
    # Steel on steel with a long ring over a solid strike.
    "parry_clang": lambda: [
        mix([clash(a, speed=0.92), iron(b, speed=1.0, gain=0.8, length=0.6),
             Layer("sword", "sword-thermos-hit-01", speed=c, gain=0.55)], -7, (1.3, 0.3))
        for a, b, c in ((5, 10, 0.70), (12, 26, 0.68), (4, 21, 0.72), (7, 25, 0.69))
    ],
    "riposte_stab": lambda: [
        mix([boom(speed=1.1), wet(a, speed=0.8, gain=0.9), clash(b, speed=0.75, gain=0.5, length=0.5),
             iron(27, speed=0.7, gain=0.6, length=0.5), wet(c, speed=0.7, gain=0.6, delay=0.16)],
            -9.5, (1.1, 0.25))
        for a, b, c in ((1, 27, 5), (6, 3, 2))
    ],
    "riposte_pullout": lambda: [
        mix([wet(a, speed=0.85), scrape(b, speed=0.75, gain=0.35, length=0.5, lead=0.06),
             wet(c, speed=0.7, gain=0.5, delay=0.12)], -12)
        for a, b, c in ((8, 4, 7), (5, 5, 3))
    ],
    "dodge_roll": lambda: [
        mix([Layer("rpg", a, speed=0.85, lead=0.05, attack=0.01), armor(b, gain=0.45, delay=0.04),
             Layer("sword", f"boots-leather-jump-{c:02}", gain=0.9, delay=0.2, low=60),
             armor(b + 2, gain=0.4, delay=0.22)], -17)
        for a, b, c in (("cloth-heavy", 0, 1), ("cloth", 1, 2), ("cloth-heavy", 3, 3), ("cloth", 2, 1))
    ],
    "heal": lambda: [
        mix([Layer("sword", "sword-thermos-hit-01", speed=0.5, attack=0.03, length=2.2),
             Layer("sword", "sword-thermos-hit-01", speed=0.75, gain=0.6, delay=0.12, attack=0.03, length=1.8),
             Layer("sword", "sword-thermos-hit-01", speed=1.0, gain=0.35, delay=0.26, attack=0.03, length=1.4)],
            -17, (1.2, 0.4))
    ],
    "heal_empty": lambda: [
        mix([Layer("rpg", f"metal-small{n}", speed=0.8), Layer("sword", f"belt-buckle-{n:02}", gain=0.5)], -18)
        for n in (1, 2)
    ],
    "footstep": lambda: [
        mix([stone_step(n, speed=0.88, high=6000), boot(n % 4 + 1, gain=0.6, high=900)], -22)
        for n in range(6)
    ],
    "boss_footstep": lambda: [
        mix([stone_step(n, speed=0.6, high=4000, gain=0.7), boot(n + 1, speed=0.65),
             Layer("thwack", f"thwack-{(3, 5, 3, 5)[n]:02}", speed=0.75, gain=0.8),
             armor(n + 1, speed=0.72, gain=0.35, delay=0.03)], -16)
        for n in range(4)
    ],
    "armor_move": lambda: [
        mix([armor(n, speed=0.9, low=250, high=7000, length=0.45, lead=0.012)], -25) for n in range(5)
    ],
    "armor_rip": lambda: [
        mix([Layer("breaking", a, speed=0.7), Layer("rpg80", "metal_02", speed=0.65, gain=0.8, lead=0.1),
             scrape(b, speed=0.6, gain=0.4, length=0.7)], -12, (0.9, 0.25))
        for a, b in (("bfh1_metal_falling_02", 4), ("bfh1_metal_falling_01", 5))
    ],
    "earth_shatter": lambda: [
        mix([boom(speed=0.9), rock(a, speed=0.55, gain=0.8, lead=0.1), rock(b, speed=0.7, gain=0.5, delay=0.12),
             Layer("cavein", "cave_in_-_starninjas", speed=0.6, gain=0.45, lead=0.1, length=1.5)],
            -10, (1.4, 0.3))
        for a, b in (("breaking_02", "falling_01"), ("breaking_01", "falling_03"))
    ],
    "sword_plant": lambda: [
        mix([boom(speed=1.0), iron(27, speed=0.7, length=0.6), clash(27, speed=0.7, gain=0.6),
             rock("breaking_01", speed=0.7, gain=0.6), Layer("rpg80", "stones_03", gain=0.35, delay=0.1)],
            -9.5, (1.6, 0.35))
    ],
    "sword_pull": lambda: [
        mix([scrape(1, speed=0.6, gain=0.9, high=7000, length=1.0),
             Layer("ignition", "ignition", speed=0.55, delay=0.45, lead=0.2, attack=0.1),
             fire(3, speed=0.6, delay=0.5, lead=0.2), boom(speed=1.3, gain=0.6, delay=0.62, high=500)],
            -10.5, (1.4, 0.3))
    ],
    "wind_loop": lambda: [loop("storm", "storm_arwen_2022", 40, 24, 3, -26, 60, 5000)],
    "fire_loop": lambda: [loop("fireplace", "fire", 4, 14, 1, -20, 150, 9000)],
}


def save(name: str, x: np.ndarray) -> str:
    path = OUT / f"{name}.wav"
    with wave.open(str(path), "wb") as file:
        file.setnchannels(1)
        file.setsampwidth(2)
        file.setframerate(RATE)
        file.writeframes((x * 32767).round().astype("<i2").tobytes())
    onset = np.argmax(np.abs(x) > np.abs(x).max() * 0.1) / RATE * 1000
    return (f"[sound] {name:20} {len(x) / RATE:5.2f} s  peak {np.abs(x).max():.2f} "
            f"loudness {loudness(x):6.1f} dB  onset {onset:4.0f} ms")


def build(name: str) -> list[str]:
    takes = CLIPS[name]()
    return [save(f"{name}_{i}", x) for i, x in enumerate(takes, 1)]


def main() -> None:
    wanted = sys.argv[1:] or list(CLIPS)
    unknown = set(wanted) - set(CLIPS)
    if unknown:
        sys.exit(f"Unknown clips {sorted(unknown)}; choose from {sorted(CLIPS)}")
    OUT.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(4) as pool:
        list(pool.map(fetch, PACKS))
        for lines in pool.map(build, wanted):
            print("\n".join(lines))


if __name__ == "__main__":
    main()
