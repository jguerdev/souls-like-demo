use bevy::app::AppExit;
use bevy::diagnostic::DiagnosticsStore;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};
use bevy::window::PrimaryWindow;
use tracing::{debug, info};

use super::flight_recorder::{CombatFlightRecorder, CombatLogEvent};
use super::{FixedTickCounter, FramePerfMonitor, RunConfig};
use crate::boss::BossVaelor;
use crate::combat::state::{ActionState, MoveTable};
use crate::combat::vitals::Health;
use crate::input::PlayerInputState;
use crate::player::Player;
use crate::render::Fsr3RuntimeStats;
use crate::ui::SettingsMenuState;

/// Tracks progress for automated `--smoke-ticks N` and `--smoke-frames N` runs,
/// including synthetic duel milestones exercised against Vaelor.
#[derive(Resource, Debug, Clone)]
pub struct SmokeTestState {
    pub target_ticks: Option<u64>,
    pub target_frames: Option<u64>,
    pub ticks_run: u64,
    pub frames_run: u64,
    pub screenshot_taken: bool,
    pub completed: bool,
    pub dodged_once: bool,
    pub parried_once: bool,
    pub forced_phase2: bool,
    pub forced_phase3: bool,
}

impl SmokeTestState {
    /// Initializes smoke-test targets from parsed CLI [`RunConfig`].
    pub fn from_config(config: &RunConfig) -> Self {
        Self {
            target_ticks: config.smoke_ticks,
            target_frames: config.smoke_frames,
            ticks_run: 0,
            frames_run: 0,
            screenshot_taken: false,
            completed: false,
            dodged_once: false,
            parried_once: false,
            forced_phase2: false,
            forced_phase3: false,
        }
    }

    /// Returns `true` when either a fixed-tick or rendered-frame smoke target is configured.
    pub fn is_active(&self) -> bool {
        self.target_ticks.is_some() || self.target_frames.is_some()
    }
}

type SmokeBossQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static BossVaelor,
        &'static ActionState,
        &'static mut Health,
    ),
    Without<Player>,
>;

/// Scripted synthetic duel driver active only during CLI `--headless --smoke-ticks N` runs
/// (`write_files == true`). Approaches Vaelor, dodges then parries incoming strikes, ripostes
/// staggered openings, combos in melee, and triggers Phase 2 by tick 360 to exercise all paths.
pub fn synthetic_duel_driver_system(
    tick: Res<FixedTickCounter>,
    config: Option<Res<RunConfig>>,
    moves: Res<MoveTable>,
    mut smoke: ResMut<SmokeTestState>,
    mut input: ResMut<PlayerInputState>,
    player_q: Query<(&Transform, &ActionState), With<Player>>,
    mut boss_q: SmokeBossQuery,
) {
    let Some(cfg) = config else {
        return;
    };
    if !cfg.headless || smoke.target_ticks.is_none() || !cfg.write_files || smoke.completed {
        return;
    }

    let (Ok((p_tf, p_state)), Ok((b_tf, boss, b_state, mut b_hp))) =
        (player_q.single(), boss_q.single_mut())
    else {
        return;
    };

    if p_state.is_dead() || b_state.is_dead() {
        input.move_axis = Vec2::ZERO;
        input.sprinting = false;
        return;
    }

    let to_boss = Vec3::new(
        b_tf.translation.x - p_tf.translation.x,
        0.0,
        b_tf.translation.z - p_tf.translation.z,
    );
    let dist = to_boss.length();
    let dir_xz = to_boss.normalize_or_zero();
    let approach_axis = Vec2::new(dir_xz.x, -dir_xz.z);

    if dist > 2.2 {
        input.move_axis = approach_axis;
        input.sprinting = dist > 5.5;
    } else {
        input.move_axis = Vec2::ZERO;
        input.sprinting = false;
    }

    if let ActionState::Attack {
        move_id, elapsed, ..
    } = *b_state
    {
        let def = moves.get(move_id);
        let time_to_hit = def.active_start - elapsed;
        if dist < 5.5 && (0.06..=0.18).contains(&time_to_hit) {
            if !smoke.dodged_once {
                smoke.dodged_once = true;
                input.move_axis = Vec2::new(1.0, 0.0);
                input.dodge_just_pressed = true;
                return;
            } else if !smoke.parried_once && def.parryable {
                smoke.parried_once = true;
                input.parry_just_pressed = true;
                return;
            }
        }
    }

    if matches!(
        *b_state,
        ActionState::Staggered {
            riposte_vulnerable: true,
            ..
        }
    ) && dist <= 2.5
    {
        input.light_attack_just_pressed = true;
        return;
    }

    if dist <= 2.6 && tick.tick.is_multiple_of(18) {
        input.light_attack_just_pressed = true;
    }

    if tick.tick >= 360 && !smoke.forced_phase2 && boss.phase == 1 {
        smoke.forced_phase2 = true;
        b_hp.current = (b_hp.max * 0.48).min(b_hp.current);
    }
    if smoke.target_ticks.is_some_and(|t| t >= 1500)
        && tick.tick >= 420
        && !smoke.forced_phase3
        && boss.phase < 3
    {
        smoke.forced_phase3 = true;
        b_hp.current = (b_hp.max * 0.34).min(b_hp.current);
    }
}

/// Runs inside `FixedUpdate` (60 Hz) to track deterministic smoke ticks and exit cleanly.
pub fn smoke_fixed_tick_system(
    tick: Res<FixedTickCounter>,
    mut smoke: ResMut<SmokeTestState>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut exit: MessageWriter<AppExit>,
) {
    if smoke.completed {
        return;
    }

    smoke.ticks_run = tick.tick;

    if smoke.target_ticks.is_some() && tick.tick == 1 {
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::StateTransition {
                actor: "Harness".to_string(),
                from: "Boot".to_string(),
                to: "FixedSimActive".to_string(),
            },
        );
    }

    if let Some(target) = smoke.target_ticks
        && smoke.ticks_run >= target
    {
        smoke.completed = true;
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::SessionEnd {
                ticks: smoke.ticks_run,
                frames: smoke.frames_run,
            },
        );
        recorder.flush();
        info!(
            target: "ashbound::startup",
            ticks = smoke.ticks_run,
            sim_time_s = format_args!("{:.3}", tick.time_s),
            events_recorded = recorder.total_events(),
            "Headless smoke test completed cleanly"
        );
        exit.write(AppExit::Success);
    }
}

/// Bundled read-only telemetry resources for [`smoke_frame_system`].
#[derive(SystemParam)]
pub struct SmokeFrameTelemetry<'w, 's> {
    config: Option<Res<'w, RunConfig>>,
    tick: Res<'w, FixedTickCounter>,
    perf: Res<'w, FramePerfMonitor>,
    fsr3_stats: Option<Res<'w, Fsr3RuntimeStats>>,
    menu: Option<Res<'w, SettingsMenuState>>,
    diagnostics: Option<Res<'w, DiagnosticsStore>>,
    window_q: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
}

/// Runs inside `Update` to track rendered frames during `--smoke-frames N` and `--screenshot-frame N` runs.
pub fn smoke_frame_system(
    mut commands: Commands,
    tel: SmokeFrameTelemetry,
    mut smoke: ResMut<SmokeTestState>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut exit: MessageWriter<AppExit>,
    diag_q: Query<(&Name, &GlobalTransform)>,
) {
    if smoke.completed {
        return;
    }

    smoke.frames_run += 1;

    if let Some(cfg) = tel.config.as_deref()
        && !cfg.headless
        && !smoke.screenshot_taken
        && let Some(cap_frame) = cfg.screenshot_frame
        && smoke.frames_run >= cap_frame
    {
        smoke.screenshot_taken = true;
        let out_path = cfg.screenshot_out.clone();
        if let Some(parent) = out_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        for (name, gtf) in &diag_q {
            if matches!(
                name.as_str(),
                "MainCamera"
                    | "ArenaFloorVisual"
                    | "Player"
                    | "PaladinGltfScene"
                    | "pelvis"
                    | "thigh_r"
                    | "calf_r"
                    | "foot_r"
                    | "ball_r"
                    | "head"
            ) {
                debug!(
                    target: "ashbound::startup",
                    entity = name.as_str(),
                    pos = ?gtf.translation(),
                    rot = ?gtf.to_scale_rotation_translation().1,
                    "Screenshot diagnostic transform"
                );
            }
        }
        info!(
            target: "ashbound::startup",
            frame = smoke.frames_run,
            path = %out_path.display(),
            "Capturing primary window screenshot"
        );
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(out_path));
    }

    if let Some(target) = smoke.target_frames
        && smoke.frames_run >= target
    {
        smoke.completed = true;
        let steady = tel.perf.steady_stats();
        let avg_fps = steady.avg_fps;
        let avg_ms = steady.avg_frame_ms;
        let quality_label = tel
            .menu
            .as_deref()
            .map(|m| m.graphics_quality.label())
            .unwrap_or("UNKNOWN");
        let (win_w, win_h) = tel
            .window_q
            .single()
            .map(|w| (w.physical_width(), w.physical_height()))
            .unwrap_or((0, 0));

        recorder.record(
            tel.tick.tick,
            tel.tick.time_s,
            CombatLogEvent::SessionEnd {
                ticks: smoke.ticks_run,
                frames: smoke.frames_run,
            },
        );
        recorder.flush();
        if let Some(fsr) = tel.fsr3_stats
            && fsr.active
        {
            info!(
                target: "ashbound::perf",
                frames = smoke.frames_run,
                steady_samples = steady.sample_count,
                ticks = smoke.ticks_run,
                quality = quality_label,
                window_px = format_args!("{win_w}x{win_h}"),
                avg_fps = format_args!("{avg_fps:.1}"),
                avg_frame_ms = format_args!("{avg_ms:.2}"),
                p50_ms = format_args!("{:.2}", steady.p50_ms),
                p95_ms = format_args!("{:.2}", steady.p95_ms),
                p99_ms = format_args!("{:.2}", steady.p99_ms),
                max_frame_ms = format_args!("{:.2}", steady.max_ms),
                spikes = steady.spikes_over_33ms,
                fsr3_version = %fsr.provider_version,
                fsr3_mode = fsr.quality.map(|q| q.display_name()).unwrap_or("Off"),
                fsr3_render_res = format_args!("{}x{}", fsr.render_resolution.x, fsr.render_resolution.y),
                fsr3_display_res = format_args!("{}x{}", fsr.display_resolution.x, fsr.display_resolution.y),
                fsr3_dispatches = fsr.dispatches,
                "Windowed benchmark completed cleanly (FSR 3.1 active)"
            );
        } else {
            info!(
                target: "ashbound::perf",
                frames = smoke.frames_run,
                steady_samples = steady.sample_count,
                ticks = smoke.ticks_run,
                quality = quality_label,
                window_px = format_args!("{win_w}x{win_h}"),
                avg_fps = format_args!("{avg_fps:.1}"),
                avg_frame_ms = format_args!("{avg_ms:.2}"),
                p50_ms = format_args!("{:.2}", steady.p50_ms),
                p95_ms = format_args!("{:.2}", steady.p95_ms),
                p99_ms = format_args!("{:.2}", steady.p99_ms),
                max_frame_ms = format_args!("{:.2}", steady.max_ms),
                spikes = steady.spikes_over_33ms,
                "Windowed benchmark completed cleanly"
            );
        }

        if let Some(diag_store) = tel.diagnostics.as_deref() {
            let mut gpu_passes: Vec<(String, f64)> = Vec::new();
            let mut cpu_passes: Vec<(String, f64)> = Vec::new();
            let min_hist = if smoke.frames_run > 60 { 5 } else { 1 };
            for diag in diag_store.iter() {
                if diag.history_len() < min_hist {
                    continue;
                }
                let path = diag.path().as_str();
                if let Some(val) = diag.smoothed().or_else(|| diag.average()) {
                    if let Some(pass) = path
                        .strip_prefix("render/")
                        .and_then(|s| s.strip_suffix("/elapsed_gpu"))
                    {
                        gpu_passes.push((pass.to_string(), val));
                    } else if let Some(pass) = path
                        .strip_prefix("render/")
                        .and_then(|s| s.strip_suffix("/elapsed_cpu"))
                    {
                        cpu_passes.push((pass.to_string(), val));
                    }
                }
            }
            gpu_passes.sort_by(|a, b| b.1.total_cmp(&a.1));
            cpu_passes.sort_by(|a, b| b.1.total_cmp(&a.1));
            if !gpu_passes.is_empty() {
                let total_gpu_ms: f64 = gpu_passes.iter().map(|(_, ms)| *ms).sum();
                let top_summary = gpu_passes
                    .iter()
                    .take(18)
                    .map(|(name, ms)| format!("{name}={ms:.3}ms"))
                    .collect::<Vec<_>>()
                    .join(", ");
                info!(
                    target: "ashbound::perf",
                    pass_count = gpu_passes.len(),
                    sum_gpu_ms = format_args!("{total_gpu_ms:.2}"),
                    top_gpu_passes = %top_summary,
                    "GPU render pass breakdown (steady-state)"
                );
            }
            if !cpu_passes.is_empty() {
                let total_cpu_ms: f64 = cpu_passes.iter().map(|(_, ms)| *ms).sum();
                let top_summary = cpu_passes
                    .iter()
                    .take(12)
                    .map(|(name, ms)| format!("{name}={ms:.3}ms"))
                    .collect::<Vec<_>>()
                    .join(", ");
                info!(
                    target: "ashbound::perf",
                    pass_count = cpu_passes.len(),
                    sum_cpu_ms = format_args!("{total_cpu_ms:.2}"),
                    top_cpu_passes = %top_summary,
                    "Render CPU pass breakdown (steady-state)"
                );
            }
        }
        exit.write(AppExit::Success);
    }
}
