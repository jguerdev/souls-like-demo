# Ashbound — Warden of the Ruined Sanctuary

A mechanics-first, 3D third-person Souls-like single-boss prototype built in **Rust** with **Bevy `0.20.1`** and **Avian3D `0.8.0`**, pitting you against **Vaelor, the Ashbound Warden** inside a moonlit Gothic sanctuary.

## Quickstart

### 1. Optional: Rebuild the CC0 Textures and Scenery
The packed textures and models ship with the game, and it falls back to procedural ones if any are missing. To rebuild them from the free CC0 Poly Haven sources (listed in [`assets/textures/LICENSES.md`](assets/textures/LICENSES.md)):
```bash
python3 scripts/fetch_assets.py       # downloads into target/asset_sources/
pip install numpy pillow zstandard etcpak
python3 scripts/optimize_textures.py  # packs BC7/BC5 KTX2 files into assets/textures/

python3 scripts/fetch_assets.py --models  # sources of the environment models
blender -b --factory-startup -P scripts/build_environment_models.py
```
Model sources and licenses are in [`assets/models/environment/LICENSES.md`](assets/models/environment/LICENSES.md).

### Optional character art

Better characters exist under licenses that allow using them in a game but not publishing the files, so they stay out of this repository. The game uses anything it finds in the git-ignored `assets/private/` and otherwise falls back to the committed models. To add the knight, download the GLB of [Dark Fantasy Knight](https://darkplates.itch.io/dark-fantasy-knight-free) (free), save `Knight.glb` in `target/asset_sources/darkplates_knight/`, and run:

```bash
blender -b --python-exit-code 1 -P scripts/build_private_characters.py -- knight
```

That license also requires released builds to pack the files instead of shipping them loose.

The sound effects are mixed from CC0 recordings listed in [`assets/audio/LICENSES.md`](assets/audio/LICENSES.md), and fall back to synthesized ones. `python3 scripts/build_sounds.py` rebuilds them (needs `numpy`, `ffmpeg`, and `bsdtar`).

### 2. Play (Fast Incremental Link with `lld` + `dev_dynamic`)
```bash
cargo run --features dev_dynamic
```

### 3. Automated Headless & Rendered Smoke Tests
```bash
# Headless 600-tick synthetic duel against Vaelor + full combat trace JSONL
cargo run --features dev_dynamic -- --headless --smoke-ticks 600 --combat-trace --log-dir /tmp/ashbound-smoke
python3 scripts/validate_smoke.py /tmp/ashbound-smoke

# Full Vulkan PBR windowed render check (180 frames)
cargo run --features dev_dynamic -- --smoke-frames 180 --log-dir /tmp/ashbound-render
python3 scripts/validate_smoke.py /tmp/ashbound-render
```

### 4. Verification Suite
```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## CI/CD
GitHub Actions runs formatting, strict Clippy, tests, optional-feature checks, headless smoke telemetry validation, and a software-Vulkan rendered smoke on every pull request and push to `main`. Pushing a `v*` tag builds a Linux release bundle, runs the release binary through the headless smoke, and attaches the bundle to a GitHub Release; the release workflow can also be dispatched manually to produce an artifact.

## Controls (Simultaneous KB+M & Gamepad Hot-Swap)

| Action | Keyboard + Mouse | Gamepad (Xbox / DualSense) |
| :--- | :--- | :--- |
| **Move** | `W A S D` | Left Stick |
| **Camera** | Mouse Move (`Click` captures, `Esc` releases) | Right Stick |
| **Dodge Roll (Tap `< 0.22s`)** | `Space` (tap) | `B` / `Circle` (tap) |
| **Sprint (Hold `>= 0.22s`)** | `Left Shift` or hold `Space` | `B` / `Circle` (hold) |
| **Light Attack / Riposte** | `Left Mouse Button` | `RB` / `R1` |
| **Heavy Attack** | `Right Mouse Button` | `RT` / `R2` |
| **Timed Parry (`0.07–0.28s`)** | `F` or `Tab` | `LT` / `L2` |
| **Toggle Lock-On** | `Q` or `Middle Mouse` | `R3` (Right Stick Press) |
| **Switch Lock-On Target** | Flick mouse left / right | Flick right stick left / right |
| **Healing Flask (5 charges)** | `R` or `E` | `X` / `Square` |
| **Rise Again (after death)** | `Enter` or `Space` | `A` / `Cross` or `Start` |
| **Rematch (in the arena, after victory)** | `Enter` | `A` / `Cross` or `Start` |
| **Debug & Hitbox Gizmos** | `F3` (Overlay + Hitboxes), `F4` (Combat Log Feed) | `Select` / `Share` (`F3`) |

## Combat Tuning & Logs
- **Data-Driven Configs:** `assets/config/combat.ron`, `assets/config/moves.ron`, and `assets/config/enemies.ron`
- **World Layout:** `assets/levels/ashbound.ron` (blocks, ramps, gates, checkpoints, enemy spawns). Start anywhere with `--start <checkpoint id>`, or `--start sanctuary` for the duel. Set `scene` to a Blender `.glb` to replace the graybox visuals; collision still comes from the blocks and ramps, so keep them matching.
- **Runtime Log:** `logs/ashbound.log` (non-blocking rolling plain-text log)
- **Combat Flight Recorder:** `logs/combat_events.jsonl` (tick-indexed JSONL event trace including near-miss parry/roll timing diagnostics)
