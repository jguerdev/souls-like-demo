# Ashbound — Souls-Like Single-Boss Prototype Plan

## 1. Project Overview & Goals

**Ashbound** is a mechanics-first, 3D third-person Souls-like boss prototype built in **Rust** with **Bevy `0.20.1`** and **Avian3D `0.8.0`**. Rather than diluting focus across a sprawling world or inventory bloat, the project concentrates entirely on **tight, weighty melee combat feel**, **decent Stylized Dark Fantasy PBR visuals**, **high framerate (60–144 FPS)**, and **deep observability/logging** against a single showcase boss: **Vaelor, the Ashbound Warden**.

### Core Pillars
1. **Commitment-Driven Combat (`FixedUpdate` @ 60 Hz):** Hierarchical State Machine (HSM) strictly separating `Locomotion` from committed actions (`Attack`, `DodgeRoll`, `Parry`, `Riposte`, `Heal`, `Staggered`, `Dead`), paired with a `220ms` input buffer.
2. **Complete MVP Mechanics:**
   - 3-hit Light combo, committed Heavy overhead, and fast Roll Attack
   - Medium Dodge Roll with exact invulnerability frames (`i-frames`)
   - Timed **Parry** (`0.07s–0.28s` active deflect window) & high-damage **Riposte** critical execution (with full i-frames)
   - Stamina economy with regeneration lockout delay (`0.65s` normal, `1.10s` exhausted)
   - Poise / posture accumulation and stagger openings (both player and boss)
   - Estus-style Healing Flask (5 charges, slow-walk commitment)
   - **Vaelor, the Ashbound Warden** boss AI with 5 telegraphed moves, distance-band selection, and a **50% HP Phase 2 transition**
3. **Dual First-Class Controls:** Simultaneous **Keyboard + Mouse** and **Gamepad** (DualSense/Xbox standard Souls layout) with instant automatic hot-swap.
4. **Stylized Dark Fantasy PBR Graphics:** Free CC0 2K Poly Haven PBR stone/iron textures + dusk/moonlit HDRI, automatic free CC0 rigged `.glb` character/animation fetching (with a built-in articulated PBR armored rig fallback so the game always builds and runs cleanly), ACES tonemapping, bloom, volumetric fog, cascaded directional shadows, flickering braziers, slash ribbons, and hit sparks.
5. **First-Class Logging, Telemetry & Headless Smoke Testing:** Scoped `tracing` logs to console + `logs/ashbound.log`, a structured tick-by-tick JSONL **Combat Flight Recorder** (`logs/combat_events.jsonl`), an in-game `F3`/`F4` debug & hitbox overlay, and a `--headless --smoke-ticks N` CLI mode for automated verification.

---

## 2. Tech Stack & Build Configuration

| Layer | Choice | Version / Notes |
| :--- | :--- | :--- |
| **Language** | Rust | Edition `2024` (`rustc` 1.99+) |
| **Engine** | `bevy` | `0.20.1` (Vulkan Forward/PBR, `AnimationGraph`, Bevy UI) |
| **Physics & Spatial Queries** | `avian3d` | `0.8.0` (`3d`, `f32`, `parry-f32`, `parallel`) |
| **Data Config** | `serde`, `ron`, `serde_json` | Data-driven move frame tables (`assets/config/moves.ron`) & JSONL combat logs |
| **Logging & Telemetry** | `bevy::log::LogPlugin`, `tracing`, `tracing-subscriber`, `tracing-appender` | Console + rolling `logs/ashbound.log` + `logs/combat_events.jsonl` |
| **Dev Build Acceleration** | `clang` + `lld` + `bevy/dynamic_linking` | ~1–2s incremental links; dependencies compiled at `opt-level = 3` |

### `Cargo.toml`
```toml
[package]
name = "ashbound"
version = "0.1.0"
edition = "2024"

[dependencies]
bevy = { version = "0.20.1", features = ["wayland", "x11", "tonemapping_luts", "ktx2", "zstd_rust"] }
avian3d = { version = "0.8.0", features = ["3d", "f32", "parry-f32", "parallel"] }
rand = "0.9"
serde = { version = "1.0", features = ["derive"] }
serde_json = "1.0"
ron = "0.10"
tracing = "0.1"
tracing-subscriber = { version = "0.3.24", features = ["env-filter", "fmt"] }
tracing-appender = "0.2.6"

[features]
default = []
dev_dynamic = ["bevy/dynamic_linking"]

[profile.dev]
opt-level = 1

[profile.dev.package."*"]
opt-level = 3
```

### `.cargo/config.toml`
```toml
[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "link-arg=-fuse-ld=lld"]
```

---

## 3. Repository Structure

```text
souls-like/
├── AGENTS.md                     # Mandatory agent engineering rules & verification protocol
├── PLAN.md                       # This technical design & milestone roadmap
├── Cargo.toml
├── .cargo/
│   └── config.toml               # clang + lld fast Linux linking
├── scripts/
│   └── fetch_assets.py           # Downloads CC0 Poly Haven PBR/HDRI + CC0 rigged .glb models
├── assets/
│   ├── config/
│   │   ├── combat.ron            # Global stamina/poise/roll/parry/flask tuning parameters
│   │   └── moves.ron             # Player & Boss AttackDef frame-timing tables
│   ├── textures/                 # CC0 Poly Haven PBR textures (flagstone, mossy stone, iron)
│   ├── environment/              # CC0 HDRI skybox / environment map
│   └── models/                   # CC0 rigged player.glb / boss.glb (optional overrideable)
├── logs/                         # Git-ignored runtime logs (ashbound.log, combat_events.jsonl)
├── src/
│   ├── main.rs                   # CLI arg parser (--headless, --smoke-ticks, --combat-trace) & App boot
│   ├── lib.rs                    # GamePlugin (full) vs HeadlessSimPlugin / CombatCorePlugin
│   ├── telemetry/
│   │   ├── mod.rs                # LogPlugin custom_layer, WorkerGuard resource, frame-spike monitor
│   │   ├── flight_recorder.rs    # Tick-indexed JSONL combat telemetry writer & in-memory ring buffer
│   │   └── smoke.rs              # Headless & windowed smoke-test runner / synthetic duel driver
│   ├── input/
│   │   └── mod.rs                # Simultaneous KB+M + Gamepad mapper, Sprint hold vs Roll tap
│   ├── camera/
│   │   └── mod.rs                # Third-person orbit, Lock-On framing, Avian3D spring-arm, trauma shake
│   ├── combat/
│   │   ├── mod.rs                # FixedUpdate system sets & Bevy 0.20 Message registrations
│   │   ├── state.rs              # ActionState HSM, AttackId, AttackDef, cancel window logic
│   │   ├── input_buffer.rs       # 220ms TTL buffered action queue
│   │   ├── vitals.rs             # Health, Stamina (+ lockout), Poise (+ decay reset), HealingFlask
│   │   ├── hitbox.rs             # CollisionLayers, swept SpatialQuery hitboxes, ActiveSwingTracker
│   │   └── damage.rs             # Central DamagePipeline (i-frames -> Parry -> HP/Poise -> Hitstop)
│   ├── player/
│   │   └── mod.rs                # Player spawn, Move-and-Slide capsule controller, soft target tracking
│   ├── boss/
│   │   ├── mod.rs                # Vaelor spawn, stats, hurtbox/hitbox anchors, Phase 2 trigger
│   │   └── ai.rs                 # Distance-band & angle AI selector, cooldowns, combo chains
│   ├── arena/
│   │   └── mod.rs                # Ruined circular sanctuary, pillars, PBR materials, moon/braziers/fog
│   ├── animation/
│   │   └── mod.rs                # glTF AnimationGraph loader + articulated PBR armored knight fallback
│   ├── vfx/
│   │   └── mod.rs                # Weapon slash ribbons, hit sparks, parry burst, boss telegraph rings, ash
│   ├── audio/
│   │   └── mod.rs                # Procedural / OGG combat SFX triggers (swings, clangs, parry, slams)
│   └── ui/
│       ├── mod.rs                # Souls HUD (HP/trailing bar, Stamina, Flasks, Boss bar, Lock-on reticle, banners)
│       └── debug_hud.rs          # F3 state/FPS/hitbox gizmos + F4 live Combat Event Feed
└── tests/
    ├── combat_tests.rs           # Deterministic headless ECS tests for all combat mechanics
    └── boss_ai_tests.rs          # Deterministic tests for boss move selection, cooldowns & Phase 2
```

---

## 4. Architecture & System Flow

### 4.1 `FixedUpdate` (60 Hz) Deterministic Pipeline

All gameplay state transitions, movement displacements, hitbox queries, and damage calculations run strictly inside `FixedUpdate` at `60 Hz` (`16.667ms` per tick). `Update` is reserved for raw input sampling, camera smoothing, UI updates, gizmos, and visual particle interpolation.

```mermaid
flowchart LR
    Tick["TickCounter++"] --> Hitstop{"Hitstop Active?"}
    Hitstop -- "Yes (decrement timer)" --> Telemetry["TelemetryFlushSet"]
    Hitstop -- "No" --> IB["1. InputBufferSet"]
    IB --> AI["2. BossAiSet"]
    AI --> HSM["3. StateTransitionSet"]
    HSM --> Move["4. MovementSet (Avian3D Move-and-Slide)"]
    Move --> HB["5. HitboxSet (SpatialQuery)"]
    HB --> Dmg["6. DamageResolveSet"]
    Dmg --> Vit["7. VitalsSet (Stamina/Poise/Heal)"]
    Vit --> Telemetry
```

### 4.2 Player Hierarchical State Machine (HSM)

```mermaid
stateDiagram-v2
    [*] --> Locomotion
    Locomotion --> DodgeRoll : Dodge + Stamina > 0
    Locomotion --> Attack : Light/Heavy + Stamina > 0
    Locomotion --> Riposte : Light Attack in front cone of RiposteVulnerable Boss
    Locomotion --> Parry : Parry + Stamina > 0
    Locomotion --> Heal : Flask + Charges > 0

    Attack --> Attack : Buffered Light/Heavy >= combo_window_start
    Attack --> DodgeRoll : Buffered Dodge >= dodge_cancel_start
    Attack --> Parry : Buffered Parry >= dodge_cancel_start
    Attack --> Locomotion : elapsed >= total_duration

    DodgeRoll --> Attack : Buffered Light >= 0.42s (RollAttack)
    DodgeRoll --> Locomotion : elapsed >= 0.62s

    Parry --> Locomotion : elapsed >= 0.55s
    Riposte --> Locomotion : elapsed >= 1.15s (Full i-frames)
    Heal --> Locomotion : elapsed >= 1.10s

    Locomotion --> Staggered : Poise <= 0
    Attack --> Staggered : Poise <= 0 (unless hyper_armor)
    Parry --> Staggered : Hit outside parry window & Poise <= 0
    Heal --> Staggered : Any hit interrupts
    Staggered --> Locomotion : remaining <= 0

    Locomotion --> Dead : HP <= 0
    Attack --> Dead : HP <= 0
    Staggered --> Dead : HP <= 0
```

### 4.3 Central Damage Pipeline

```mermaid
sequenceDiagram
    participant HB as HitboxSet (Attacker)
    participant SQ as Avian3D SpatialQuery
    participant DP as DamageResolveSet
    participant Def as Defender
    participant Tel as CombatFlightRecorder

    HB->>SQ: Shape overlap query during [active_start..active_end]
    SQ-->>HB: Overlapping Hurtboxes
    HB->>HB: Deduplicate against ActiveSwingTracker.already_hit
    HB->>DP: Write HitAttemptMessage
    DP->>Def: 1. Is Defender in i-frames (DodgeRoll 0.04..0.36s or Riposte)?
    alt In i-frames
        DP->>Tel: Log DodgeEvade (0 dmg, remaining i-frame ms)
    else 2. Is Defender in Parry active window (0.07..0.28s) & move.parryable?
        DP->>Tel: Log ParrySuccess (window_offset_ms)
        DP->>HB: Force Attacker -> Staggered(riposte_vulnerable=true, 3.0s)
        DP->>DP: Trigger 85ms Hitstop + Golden Parry VFX
    else 3. Raw Hit Lands (log near-miss parry/roll offset if within 120ms!)
        DP->>Def: Subtract HP & Poise; reset Poise decay timer
        alt HP <= 0
            DP->>Def: Transition -> Dead
        else Poise <= 0
            DP->>Def: Transition -> Staggered(riposte_vulnerable=is_boss, reset Poise)
        end
        DP->>Tel: Log DamageApplied (hp_before, hp_after, poise_after)
        DP->>DP: Trigger 45ms Hitstop + Camera Shake + Hit Sparks
    end
```

---

## 5. Initial Frame Data & Combat Balancing Tables

All values below live in `assets/config/combat.ron` and `assets/config/moves.ron` (with compiled defaults in Rust if `.ron` files are absent during isolated unit tests).

### 5.1 Player Vitals & Core Actions
- **Health:** `1000` max | **Healing Flask:** `5` charges, restores `450` HP at `0.55s` into a `1.10s` slow-walk drink (`35%` move speed).
- **Stamina:** `120` max, `42/s` regen rate, `0.65s` regen lockout after spending (`1.10s` lockout if action drives stamina `<= 0`). Actions require `current > 0.0` (allows going slightly negative on final swing, classic Souls rule!).
- **Poise:** Player `45` max (`4.0s` reset timer) | Boss Vaelor `120` max (`5.5s` reset timer).
- **Dodge Roll:** `0.62s` total, **i-frames `0.04s..0.36s`**, rollattack cancel `0.42s`, stamina `22`.
- **Parry:** `0.55s` total, **active parry window `0.07s..0.28s`**, stamina `16`.
- **Riposte:** `1.15s` total, **i-frames `0.00s..1.15s`**, strike impact at `0.52s`, damage `380`, range `<= 2.6m`, front angle `<= 55°`.

### 5.2 Player Attack Frame Table
| Move ID | Total (s) | Active Hitbox (s) | Combo Cancel (s) | Dodge Cancel (s) | Stamina | HP Dmg | Poise Dmg | Lunge (m/s) | Next Combo |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| `Light1` | `0.72` | `0.22..0.36` | `0.44` | `0.48` | `18` | `110` | `28` | `3.2` | `Some(Light2)` |
| `Light2` | `0.74` | `0.20..0.35` | `0.45` | `0.48` | `18` | `125` | `30` | `3.0` | `Some(Light3)` |
| `Light3` | `0.95` | `0.28..0.44` | `0.75` | `0.68` | `24` | `165` | `48` | `4.2` | `None` |
| `Heavy1` | `1.18` | `0.48..0.66` | `0.92` | `0.85` | `34` | `240` | `72` | `5.0` | `None` |
| `RollAttack` | `0.68` | `0.18..0.32` | `0.44` | `0.46` | `16` | `105` | `25` | `4.5` | `Some(Light2)` |

### 5.3 Boss (*Vaelor, the Ashbound Warden*) Stats & Moveset
- **Boss Vitals:** `2600` HP, `120` Poise. Enters **Phase 2** at `<= 1300` HP (1.4s armored roar + ember weapon ignition + immediate `AshJumpSlam`, Phase 2 swings deal `+15%` damage with fiery slash trails).
- **Tracking Cutoff:** Boss rotates smoothly toward player during wind-up, locking rotation `0.18s` before `active_start` so timed side-rolls cleanly evade.

| Boss Move | Range Band | Total (s) | Windup / Active (s) | Punish Recovery (s) | Dmg | Poise Dmg | Parryable? | Notes |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: | :--- |
| `Cleave1` | `0.0–4.6m` | `1.25` | `0.00..0.62` / `0.62..0.78` | `0.47` (or chain) | `210` | `35` | **Yes** | 65% chance to chain into `Cleave2` if player `< 5.0m` |
| `Cleave2` | Follow-up | `1.30` | `0.00..0.46` / `0.46..0.62` | `0.68` | `230` | `40` | **Yes** | Reverse backhand sweep |
| `OverheadSlam` | `2.0–6.2m` | `1.95` | `0.00..0.85` / `0.85..1.02` | **`0.93`** | `340` | `65` | **No** | Glowing blade raise; prime dodge-and-punish window |
| `LungingThrust` | `5.5–12.5m` | `1.50` | `0.00..0.68` / `0.68..0.90` | `0.60` | `260` | `45` | **Yes** | 7m rapid gap-closer; highly rewarding to parry |
| `BackstepSweep` | Flank/Rear `< 3.8m` | `1.15` | `0.00..0.42` / `0.42..0.58` | `0.57` | `180` | `30` | **Yes** | Spinning slash + backward hop to reset spacing |
| `AshJumpSlam` | Phase 2 / `4–14m` | `2.25` | `0.00..1.05` / `1.05..1.35` | **`0.90`** | `380` | `80` | **No** | Leaps high; slams + expanding ash ring (`r = 1.5..8.5m`) |

---

## 6. Controls Specification (Simultaneous KB+M + Gamepad)

Both devices work simultaneously with zero menu toggling; HUD prompts dynamically reflect the last active device.

| Action | Keyboard + Mouse | Gamepad (Xbox / DualSense) | Notes |
| :--- | :--- | :--- | :--- |
| **Move** | `W A S D` | Left Stick | Camera-relative; strafes when locked on |
| **Camera / Switch Target** | Mouse Move | Right Stick | Free orbit or lock-on framing |
| **Dodge Roll (Tap)** | `Space` (tap `< 0.22s`) | `B` / `Circle` (tap `< 0.22s`) | 8-directional roll when locked on |
| **Sprint (Hold)** | `Left Shift` (or hold `Space`) | `B` / `Circle` (hold `>= 0.22s`) | Drains `12/s` stamina while moving |
| **Light Attack / Riposte** | `Left Mouse Button` | `RB` / `R1` | Triggers `Riposte` when in front of staggered/parried boss |
| **Heavy Attack** | `Right Mouse Button` | `RT` / `R2` | High poise damage overhead |
| **Parry** | `F` or `Tab` | `LT` / `L2` | Timed deflect (`0.07s..0.28s`) |
| **Toggle Lock-On** | `Q` or `Middle Mouse` | `R3` (Right Stick Press) | Acquires boss within `24m`; recenters camera otherwise |
| **Use Healing Flask** | `R` or `E` | `X` / `Square` | Consumes 1 charge (`5` max) |
| **Rise Again (on Death)**| `Enter` or `Space` | `A` / `Cross` or `Start` | Return to the last checkpoint |
| **Rematch (after Victory)**| `Enter` | `A` / `Cross` or `Start` | Restart the duel, from inside the arena |
| **Toggle Debug & Gizmos** | `F3` (Overlay+Hitboxes), `F4` (Log Feed) | `Select`/`Share` (`F3`) | Live telemetry & wireframe collision shapes |

---

## 7. Logging, Telemetry & Observability Architecture (`src/telemetry/`)

Logging is a **core gameplay & agent-debugging subsystem**, not an afterthought. Every subsystem must be observable both offline (via files) and live (in-game).

### 7.1 Dual Console + Non-Blocking Rolling File Logger
- Configured via Bevy `0.20`'s `LogPlugin::custom_layer` (never call `tracing_subscriber::fmt::init()` directly when `LogPlugin` is enabled).
- Uses `tracing_appender::non_blocking` writing to `logs/ashbound.log` (truncated or session-rotated on launch, `with_ansi(false)` for clean grep/LLM parsing).
- Stores `WorkerGuard` in a persistent Bevy `Resource` (`struct LogGuardResource(WorkerGuard)`) so logs always flush cleanly on shutdown.
- Default filter: `info,wgpu_core=error,wgpu_hal=error,naga=warn,ashbound=debug` (escalated to `ashbound::combat=trace` when `--combat-trace` is passed).

### 7.2 Scoped `tracing` Targets
All `info!`, `debug!`, `trace!`, `warn!`, and `error!` macros **must** specify an explicit target:
- `ashbound::startup` — CLI flags, GPU adapter info, window/headless mode, plugin init
- `ashbound::assets` — Poly Haven texture/HDRI load status, `.glb` vs procedural fallback selection, `.ron` config parsing
- `ashbound::input` — Device hot-swap events, buffered action pushes/expirations
- `ashbound::combat` — Every `ActionState` transition with tick number and elapsed durations
- `ashbound::hitbox` — Active window open/close, hurtbox overlap detections
- `ashbound::damage` — I-frame evades, parry window offsets (including near-misses!), HP/poise deltas, hitstop triggers
- `ashbound::boss_ai` — Distance, angle, candidate move weights, chosen move, Phase 2 transition
- `ashbound::perf` — Periodic 5-second FPS/frame-time summary + warning on any frame `> 33.3ms`

### 7.3 Structured JSONL Combat Flight Recorder (`logs/combat_events.jsonl`)
Every significant combat event appends a single-line JSON record serialized with `serde_json` (and pushes a short human summary to an in-memory 32-entry ring buffer displayed by `F4`):

```json
{"tick":418,"time_s":6.967,"event":"InputBuffered","actor":"Player","action":"Parry","ttl_s":0.22}
{"tick":420,"time_s":7.000,"event":"StateTransition","actor":"Player","from":"Locomotion","to":"Parry"}
{"tick":429,"time_s":7.150,"event":"ParrySuccess","defender":"Player","attacker":"Vaelor","move_id":"LungingThrust","parry_elapsed_s":0.150,"window":[0.07,0.28]}
{"tick":429,"time_s":7.150,"event":"StateTransition","actor":"Vaelor","from":"Attack(LungingThrust)","to":"Staggered(riposte_vulnerable=true,3.0s)"}
```
*Diagnostic Superpower:* Whenever a player gets hit within `150ms` of pressing Roll or Parry (or just after a Roll/Parry window closes), emit a `NearMissDiagnostic` event (`"reason": "parry_late_by_34ms"` or `"roll_iframes_ended_28ms_ago"`). This makes tuning combat fairness effortless.

### 7.4 Headless & Windowed Smoke-Test Modes (`src/telemetry/smoke.rs`)
To allow automated agents and CI to verify the full stack without manual input:
- `cargo run -- --headless --smoke-ticks 600 --combat-trace`:
  - Runs `MinimalPlugins` + `AssetPlugin` + Avian3D `PhysicsPlugins` + `CombatCorePlugin` + `BossPlugin` + `TelemetryPlugin` (no GPU window required).
  - Spawns Player and Vaelor in the arena collider and runs a scripted synthetic duel sequence (approach → dodge boss cleave → light combo → parry boss thrust → riposte → force Phase 2 transition) over 600 fixed ticks.
  - Verifies invariants (zero panics, expected state transitions logged in `logs/combat_events.jsonl`), prints a summary report, and exits `0`.
- `cargo run -- --smoke-frames 120`:
  - Boots the full windowed Vulkan PBR renderer, arena lighting, UI, and models for 120 rendered frames, logs GPU adapter & FPS, verifies zero asset/shader errors, and exits `0`.

---

## 8. Graphics, Arena & CC0 Asset Pipeline

### 8.1 `scripts/fetch_assets.py`
Idempotent Python 3 script (stdlib `urllib.request`, custom `User-Agent: AshboundPrototype/0.1`) that populates `assets/`:
1. **Poly Haven Official REST API (`https://api.polyhaven.com`):**
   - Arena floor PBR set (e.g., `medieval_blocks_05` or `cobblestone_floor_08` 2K diffuse/normal/roughness)
   - Ruined pillars PBR set (e.g., `mossy_stone_wall` or `castle_brick_broken_06` 2K)
   - Armor/weapon metal PBR set (e.g., `metal_plate` / `rusty_metal_02` 2K)
   - Dusk/night atmospheric HDRI (`kloppenheim_02` or `moonless_golf` 2K `.hdr` / `.exr`)
2. **Free CC0 Rigged Humanoid / Knight GLBs:**
   - Pulls free CC0 rigged `.glb` knight/adventurer & skeleton/warden character + animation packs from public CC0 GitHub mirrors (such as KayKit / Quaternius CC0 `.glb` releases) into `assets/models/player.glb` and `assets/models/boss.glb`.
   - Validates glTF magic header (`glTF` binary header) and logs discovered animation clip names.
   - **Zero-Fragility Guarantee:** If offline or any remote mirror changes URL, the script exits gracefully with a clear warning, and the engine automatically uses procedural PBR noise/stone textures and its built-in **Articulated Dark-Iron Armored Rigs**.

### 8.2 Ashbound Sanctuary Arena & Lighting (`src/arena/`)
- `22m` radius circular flagstone floor surrounded by a low ruined stone parapet, 8 outer broken Gothic pillars (with Avian3D static colliders), and a shimmering ash-fog gate at the south entrance.
- **Lighting Recipe:**
  - Cool steel-blue moonlit `DirectionalLight` (`illuminance: 6500.0`, cascaded shadows enabled).
  - 6 perimeter wrought-iron braziers, each with an emissive flame mesh + warm flickering `PointLight` (`color: rgb(1.0, 0.52, 0.18)`, shadows on key lights) creating dramatic warm/cool rim contrast on metallic armor.
  - `Camera3d` configured with `Hdr`, `Tonemapping::AcesFitted`, `Bloom::NATURAL`, `VolumetricFog`, and `DistanceFog`.

---

## 9. Step-by-Step Implementation Milestones

### Milestone 1: Scaffold, Telemetry/Logging & Headless Harness
- Initialize `Cargo.toml`, `.cargo/config.toml`, `.gitignore` (`target/`, `logs/`), `src/lib.rs`, and `src/main.rs` with CLI flag parsing (`--headless`, `--smoke-ticks`, `--smoke-frames`, `--combat-trace`).
- Implement `TelemetryPlugin` (`logs/ashbound.log` via `LogPlugin::custom_layer` + `WorkerGuard` resource, `CombatFlightRecorder` writing `logs/combat_events.jsonl`, and FPS/spike monitor).
- Write `scripts/fetch_assets.py` and run it to fetch CC0 Poly Haven PBR textures/HDRI and available CC0 `.glb` models.
- **Gate 1 Verification:** `cargo clippy --all-targets -- -D warnings`, `cargo test`, and `cargo run --features dev_dynamic -- --headless --smoke-ticks 60 --combat-trace` (verify `logs/ashbound.log` and `logs/combat_events.jsonl` are created and error-free).

### Milestone 2: Moonlit PBR Arena, Player Controller & Lock-On Camera
- Implement `ArenaPlugin` (circular sanctuary, pillars, braziers, moonlit shadows, HDR + ACES + Bloom + Fog, Poly Haven PBR materials with procedural fallback).
- Implement `InputPlugin` (simultaneous KB+M + Gamepad hot-swap, Roll tap vs Sprint hold).
- Implement `PlayerPlugin` (Avian3D kinematic Move-and-Slide capsule controller, arena collision, actor separation) and `CameraPlugin` (free orbit, Lock-On target framing against a dummy boss anchor, Avian3D spring-arm collision pullback).
- **Gate 2 Verification:** Unit tests for input tap/hold & camera math + `--smoke-frames 120` windowed render check verifying 0 wgpu/asset errors in `logs/ashbound.log`.

### Milestone 3: Deterministic Combat Core, Parry/Riposte & Unit Test Suite
- Implement `assets/config/combat.ron` & `moves.ron` loader (with built-in fallback defaults).
- Implement `ActionState` HSM (`Locomotion`, `Attack`, `DodgeRoll`, `Parry`, `Riposte`, `Heal`, `Staggered`, `Dead`), `220ms` `InputBuffer`, `Vitals` (HP, Stamina + lockout, Poise + decay, Flasks), swept Avian3D `SpatialQuery` `HitboxSet` with `ActiveSwingTracker`, `DamageResolveSet` (i-frames, Parry deflect, Riposte critical, Hitstop), and full `CombatFlightRecorder` instrumentation (including near-miss diagnostics).
- Write comprehensive headless ECS tests in `tests/combat_tests.rs` covering input buffering, stamina lockout, dodge i-frames, parry active window & riposte execution, single-hit deduplication, and poise break.
- **Gate 3 Verification:** `cargo test` passes 100% of combat invariants; `logs/combat_events.jsonl` captures exact tick-level transitions.

### Milestone 4: Boss AI (*Vaelor*), Dual Animation System & Full HUD Loop
- Implement `BossPlugin` & `ai.rs` for **Vaelor, the Ashbound Warden**: all 5 moves (`Cleave1`→`Cleave2`, `OverheadSlam`, `LungingThrust`, `BackstepSweep`, `AshJumpSlam` shockwave ring), distance/angle weighting, cooldowns, tracking cutoff, and 50% HP Phase 2 shift.
- Implement `AnimationPlugin`: loads rigged `.glb` clips into `AnimationGraph` + `AnimationTransitions` when present, and drives articulated dark-iron PBR armored meshes (with clear wind-up poses and glowing boss eyes/blade) when `.glb` clips are absent.
- Implement `HudPlugin` & `DebugHudPlugin`: player HP/trailing damage/stamina/flasks, Vaelor boss bar, world-space lock-on reticle, **"YOU DIED"** / **"HEIR OF ASH FELLED"** banners with instant rematch reset, plus `F3` gizmo hitboxes and `F4` live combat log feed.
- Add `tests/boss_ai_tests.rs` + upgrade `--headless --smoke-ticks 600` to run the full synthetic duel (dodge, combo, parry, riposte, Phase 2).
- **Gate 4 Verification:** `cargo test`, `--headless --smoke-ticks 600 --combat-trace`, and `--smoke-frames 180` pass with zero warnings/errors.

### Milestone 5: VFX, Audio & Game-Feel Polish
- Implement `VfxPlugin` (procedural blade slash ribbons, directional hit sparks, golden parry burst, boss telegraph blade glow & expanding Phase 2 ash shockwave ring, healing motes, ambient falling ash) and `CameraShake` trauma integration.
- Implement `AudioPlugin` (procedural synthesized or OGG combat SFX for swings, hit impacts, parry clang, heavy slam, dodge whoosh, flask chime) with graceful silent fallback on headless audio-less runners.
- Final pass over frame timings, logs, clippy lints, and README quickstart instructions.
- **Gate 5 Verification:** Full suite (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `--headless --smoke-ticks 600 --combat-trace`, `--smoke-frames 180`) passes cleanly.
