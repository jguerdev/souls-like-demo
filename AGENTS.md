# AGENTS.md — Engineering Rules & Verification Protocol for *Ashbound*

Read this entire file and [PLAN.md](./PLAN.md) before writing or modifying any code in this repository. These rules exist to prevent Bevy API drift, subtle combat frame bugs, silent runtime failures, and unverified changes.

---

## 1. Core Architectural Principles

1. **Deterministic Combat in `FixedUpdate` (60 Hz):**
   - Every combat timer, `ActionState` transition, input buffer TTL countdown, character displacement, hitbox query, stamina/poise tick, and boss AI decision **must** run in `FixedUpdate` using `Time<Fixed>`.
   - Never run hitbox checks or state-machine timers in variable-rate `Update`—doing so causes i-frames, parry windows, and lunges to break at 144 FPS vs 60 FPS.
2. **Headless Separability (`src/lib.rs` vs `src/main.rs`):**
   - Keep `CombatCorePlugin`, `BossPlugin`, and `TelemetryPlugin` decoupled from window/GPU rendering resources (`Mesh3d`, `StandardMaterial`, `Window`) so they run identically under `MinimalPlugins` in `cargo test` and `--headless --smoke-ticks N`.
   - Visual/audio systems (`AnimationPlugin`, `VfxPlugin`, `AudioPlugin`, `HudPlugin`) should react to `ActionState` components and combat `Message`s rather than owning gameplay state.
3. **Never Block on External Binary Assets:**
   - The game must **always** compile, boot, look intentional, and be 100% playable even if `assets/models/*.glb` or network-fetched textures are missing. Always maintain procedural PBR material fallbacks and the articulated armored knight rig alongside the `.glb` loader.
4. **Data-Driven Combat Tuning:**
   - Keep frame timings, stamina costs, damage, poise values, and hitbox dimensions in `AttackDef` / `CombatConfig` loaded from `assets/config/*.ron` (with compiled `Default` structs matching `PLAN.md` §5 so unit tests don't depend on filesystem CWD).

---

## 2. Bevy `0.20.1` & Avian3D `0.8.0` Guardrails (Do Not Use Deprecated APIs!)

Many LLMs were pre-trained on older Bevy `0.13–0.16` patterns that **do not compile** in Bevy `0.20.1`. Follow these exact `0.20.1` / `0.8.0` conventions:

1. **Verify Signatures Against Local Crate Source When Unsure:**
   - Never guess API names across 3+ failed compile attempts. Inspect the exact installed crate source directly under `~/.cargo/registry/src/` (with ripgrep/read) or run `cargo doc --no-deps` / `cargo check --message-format=short`.
2. **Buffered Messages vs. Observers (Bevy 0.17–0.20 Change):**
   - Buffered cross-system events use **`#[derive(Message)]`**, **`app.add_message::<MyMessage>()`**, **`MessageWriter<MyMessage>`**, and **`MessageReader<MyMessage>`** (replacing legacy `add_event` / `EventWriter` / `EventReader`).
   - Immediate reactive triggers use **`#[derive(Event)]`** with **`Observer`** / **`On<T>`** and **`commands.trigger(...)`**.
3. **Required Components Instead of Legacy `*Bundle` Types:**
   - **3D Meshes:** Spawn `(Mesh3d(mesh_handle), MeshMaterial3d(mat_handle), Transform::from_xyz(...))` — **not** deprecated `PbrBundle`.
   - **Cameras:** Spawn `(Camera3d::default(), Camera { hdr: true, ..default() }, Tonemapping::AcesFitted, Bloom::NATURAL, Transform::...)` (verify exact `Hdr` marker component vs `Camera` field in Bevy `0.20.1` local source!) — **not** `Camera3dBundle`.
   - **glTF Scenes & Animations:** Use `SceneRoot(asset_server.load("models/player.glb#Scene0"))` and `AnimationGraphHandle(graph_handle)` — **not** `SceneBundle` or bare `Handle<AnimationGraph>`.
   - **UI:** Spawn `(Node { ... }, BackgroundColor(...))` and `(Text::new("..."), TextFont { ... }, TextColor(...))` — **not** `NodeBundle` or `TextBundle`.
4. **Logging Subscriber Rule (`LogPlugin`):**
   - **NEVER** call `tracing_subscriber::fmt::init()` when `DefaultPlugins` / `LogPlugin` is active—it will panic on startup with `SetGlobalDefaultError`.
   - Attach the file appender via `LogPlugin { custom_layer, .. }` and store `tracing_appender::non_blocking::WorkerGuard` in a Bevy `Resource` so the background writer flushes cleanly and never drops logs.
   - In headless tests (`MinimalPlugins`), either attach `LogPlugin` once or guard subscriber init with `let _ = tracing_subscriber::fmt::try_init();`.
5. **Avian3D `0.8.0` Physics & Hitboxes:**
   - Global contact events in Avian3D require opt-in `CollisionEventsEnabled`.
   - For melee weapon swings and camera spring-arm collision, prefer **`SpatialQuery`** (`shape_intersections` / `cast_shape`) filtered by explicit **`CollisionLayers`** (`World`, `PlayerBody`, `EnemyBody`, `PlayerHurtbox`, `EnemyHurtbox`).
   - Every melee swing **must** track hit entities in `ActiveSwingTracker { already_hit: HashSet<Entity> }`, cleared whenever a new attack starts or combo step advances, guaranteeing at most 1 hit per swing per target.

---

## 3. Mandatory Logging & Debugging Standards

1. **No `println!` or `dbg!` in `src/`:**
   - Always use `tracing::{error, warn, info, debug, trace}` with an explicit target:
     - `ashbound::startup`, `ashbound::assets`, `ashbound::input`, `ashbound::combat`, `ashbound::hitbox`, `ashbound::damage`, `ashbound::boss_ai`, `ashbound::camera`, `ashbound::perf`.
2. **Keep the Combat Flight Recorder (`logs/combat_events.jsonl`) Accurate:**
   - Log every `ActionState` transition, input buffer push/consume/expire, hitbox window open/close, evade (i-frames), parry success, near-miss parry/roll timing offset (within `150ms`), HP/stamina/poise change, stagger, and boss AI move choice with `{ tick, time_s, ... }`.
3. **Debug Using Logs First:**
   - When a test fails or gameplay feels off (e.g., double-hits, dropped buffered inputs, boss spamming one move, parry failing), run with `--combat-trace` and inspect `logs/combat_events.jsonl` and `logs/ashbound.log` before guessing at fixes.

---

## 4. Verification Protocol (Mandatory Gates Before Completing Any Milestone)

Do **not** mark a milestone complete and do **not** proceed to the next milestone until **all four gates** pass with zero errors:

### Gate 1 — Formatting & Strict Lints
```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
```
*Rule:* Fix dead code and unused variable warnings properly (or wire up the intended system)—do not slap `#![allow(warnings)]` at crate root.

### Gate 2 — Deterministic Unit & ECS Integration Tests
```bash
cargo test
```
Every new mechanic added in a milestone must have a corresponding headless test in `tests/` asserting both the positive path and boundary/negative path (e.g., attack inside i-frames vs 1 tick after i-frames end; parry inside `0.07..0.28s` vs `0.32s`; buffered input at `0.15s` TTL vs expired `0.25s` TTL; exhausted stamina blocking roll).

### Gate 3 — Headless Simulation & Telemetry Audit
```bash
cargo run --features dev_dynamic -- --headless --smoke-ticks 600 --combat-trace
```
After running, inspect the generated logs:
- Confirm `logs/ashbound.log` contains **zero** `ERROR` entries, zero panics, and zero unhandled Bevy system ambiguity/hierarchy crashes.
- Confirm `logs/combat_events.jsonl` parses as valid JSON per line and shows expected state transitions, hit deduplication, and boss AI decisions.

### Gate 4 — Rendered Frame Smoke Check (When Display / GPU Is Available)
```bash
cargo run --features dev_dynamic -- --smoke-frames 120
```
- Confirm Vulkan adapter initializes cleanly, shaders compile without errors, PBR textures / fallback materials load without missing-asset spam, UI mounts without layout warnings, and average FPS is logged under `ashbound::perf`.

---

## 5. Souls-Like Game-Feel Checklist (Quality Bar)

Whenever implementing or tuning combat, movement, or boss AI, verify these design invariants:
- **No Floaty Skating:** Moving while attacking is disabled; forward displacement during an attack comes exclusively from the move's `lunge_speed` during `lunge_window`.
- **Responsive Commitment:** Pressing Roll or Light Attack slightly (`<= 220ms`) before recovery/cancel window opens must fire immediately on the exact frame the window opens.
- **Fair Boss Telegraphs:** Every boss strike has a distinct visual wind-up pose/glow before `active_start`, and boss rotational tracking locks `0.18s` prior to impact so directional rolls are rewarded.
- **Impact Juice:** Solid hits trigger Hitstop (`45ms` normal, `85ms` parry/riposte), directional sparks, subtle camera trauma shake, and trailing yellow HP bar drain.
- **Zero-Friction Practice Loop:** Dying displays the banner and one keypress (`Enter`/`Space`/`A`) returns the player to the last checkpoint with every undefeated enemy restored, in `< 0.1s` and without restarting the binary. A checkpoint sits just outside the boss gate. Once defeated, Vaelor stays dead until the player asks for a rematch in the arena (`Enter`/`A`).
