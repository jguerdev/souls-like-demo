pub mod flight_recorder;
pub mod smoke;

use std::collections::VecDeque;
use std::fs::{self, File};
use std::path::PathBuf;

use bevy::log::{BoxedLayer, Level, LogPlugin};
use bevy::prelude::*;
use tracing::{error, info, warn};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::layer::Layer;
use tracing_subscriber::{EnvFilter, fmt};

pub use flight_recorder::{CombatFlightRecorder, CombatLogEvent, CombatLogRecord};
pub use smoke::SmokeTestState;

/// Default tracing filter string matching PLAN.md §7.1.
pub const BASE_LOG_FILTER: &str = "info,wgpu_core=error,wgpu_hal=error,naga=warn,ashbound=debug";

/// Escalated tracing filter string when `--combat-trace` is supplied.
pub const COMBAT_TRACE_LOG_FILTER: &str = "info,wgpu_core=error,wgpu_hal=error,naga=warn,ashbound=debug,ashbound::combat=trace,ashbound::hitbox=trace,ashbound::damage=trace";

/// Parsed command-line runtime configuration.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct RunConfig {
    pub headless: bool,
    pub smoke_ticks: Option<u64>,
    pub smoke_frames: Option<u64>,
    pub screenshot_frame: Option<u64>,
    pub screenshot_out: PathBuf,
    pub inspect_view: Option<String>,
    /// Freezes the player mid-move for screenshots, e.g. `light1:0.22` (move and seconds into it).
    pub inspect_pose: Option<String>,
    pub combat_trace: bool,
    pub fsr3_mode: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub quality: Option<String>,
    pub no_vsync: bool,
    pub show_fps: bool,
    pub fullscreen: bool,
    /// Checkpoint id (or `sanctuary`) to begin at instead of the default.
    pub start: Option<String>,
    pub log_dir: PathBuf,
    pub write_files: bool,
}

impl Default for RunConfig {
    fn default() -> Self {
        Self {
            headless: false,
            smoke_ticks: None,
            smoke_frames: None,
            screenshot_frame: None,
            screenshot_out: PathBuf::from("logs/screenshot.png"),
            inspect_view: None,
            inspect_pose: None,
            combat_trace: false,
            fsr3_mode: None,
            width: None,
            height: None,
            quality: None,
            no_vsync: false,
            show_fps: false,
            fullscreen: false,
            start: None,
            log_dir: PathBuf::from("logs"),
            write_files: true,
        }
    }
}

impl RunConfig {
    /// Parses CLI arguments (excluding `argv[0]` or including it gracefully).
    pub fn parse_from_args<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut config = Self::default();
        let mut iter = args.into_iter().peekable();
        while let Some(arg) = iter.next() {
            match arg.as_ref() {
                "--headless" => {
                    config.headless = true;
                }
                "--combat-trace" => {
                    config.combat_trace = true;
                }
                "--smoke-ticks" => {
                    if let Some(val) = iter.next()
                        && let Ok(parsed) = val.as_ref().parse::<u64>()
                    {
                        config.smoke_ticks = Some(parsed);
                    }
                }
                "--smoke-frames" => {
                    if let Some(val) = iter.next()
                        && let Ok(parsed) = val.as_ref().parse::<u64>()
                    {
                        config.smoke_frames = Some(parsed);
                    }
                }
                "--screenshot-frame" => {
                    if let Some(val) = iter.next()
                        && let Ok(parsed) = val.as_ref().parse::<u64>()
                    {
                        config.screenshot_frame = Some(parsed);
                    }
                }
                "--screenshot-out" => {
                    if let Some(val) = iter.next() {
                        config.screenshot_out = PathBuf::from(val.as_ref());
                    }
                }
                "--inspect-view" => {
                    if let Some(val) = iter.next() {
                        config.inspect_view = Some(val.as_ref().to_string());
                    }
                }
                "--inspect-pose" => {
                    if let Some(val) = iter.next() {
                        config.inspect_pose = Some(val.as_ref().to_string());
                    }
                }
                "--start" => {
                    if let Some(val) = iter.next() {
                        config.start = Some(val.as_ref().to_string());
                    }
                }
                "--log-dir" => {
                    if let Some(val) = iter.next() {
                        config.log_dir = PathBuf::from(val.as_ref());
                    }
                }
                "--fsr3" => {
                    if let Some(val) = iter.next() {
                        config.fsr3_mode = Some(val.as_ref().to_string());
                    }
                }
                "--width" => {
                    if let Some(val) = iter.next()
                        && let Ok(parsed) = val.as_ref().parse::<u32>()
                    {
                        config.width = Some(parsed);
                    }
                }
                "--height" => {
                    if let Some(val) = iter.next()
                        && let Ok(parsed) = val.as_ref().parse::<u32>()
                    {
                        config.height = Some(parsed);
                    }
                }
                "--quality" => {
                    if let Some(val) = iter.next() {
                        config.quality = Some(val.as_ref().to_string());
                    }
                }
                "--no-vsync" => {
                    config.no_vsync = true;
                }
                "--show-fps" => {
                    config.show_fps = true;
                }
                "--fullscreen" => {
                    config.fullscreen = true;
                }
                other => {
                    if let Some(val) = other.strip_prefix("--smoke-ticks=")
                        && let Ok(parsed) = val.parse::<u64>()
                    {
                        config.smoke_ticks = Some(parsed);
                    } else if let Some(val) = other.strip_prefix("--smoke-frames=")
                        && let Ok(parsed) = val.parse::<u64>()
                    {
                        config.smoke_frames = Some(parsed);
                    } else if let Some(val) = other.strip_prefix("--screenshot-frame=")
                        && let Ok(parsed) = val.parse::<u64>()
                    {
                        config.screenshot_frame = Some(parsed);
                    } else if let Some(val) = other.strip_prefix("--screenshot-out=") {
                        config.screenshot_out = PathBuf::from(val);
                    } else if let Some(val) = other.strip_prefix("--inspect-view=") {
                        config.inspect_view = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--start=") {
                        config.start = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--log-dir=") {
                        config.log_dir = PathBuf::from(val);
                    } else if let Some(val) = other.strip_prefix("--fsr3=") {
                        config.fsr3_mode = Some(val.to_string());
                    } else if let Some(val) = other.strip_prefix("--width=")
                        && let Ok(parsed) = val.parse::<u32>()
                    {
                        config.width = Some(parsed);
                    } else if let Some(val) = other.strip_prefix("--height=")
                        && let Ok(parsed) = val.parse::<u32>()
                    {
                        config.height = Some(parsed);
                    } else if let Some(val) = other.strip_prefix("--quality=") {
                        config.quality = Some(val.to_string());
                    }
                }
            }
        }
        config
    }

    /// Returns the tracing `EnvFilter` directive string matching the current trace mode.
    pub fn log_filter(&self) -> &'static str {
        if self.combat_trace {
            COMBAT_TRACE_LOG_FILTER
        } else {
            BASE_LOG_FILTER
        }
    }

    /// Returns the output path for the plain-text runtime log file.
    pub fn ashbound_log_path(&self) -> PathBuf {
        self.log_dir.join("ashbound.log")
    }

    /// Returns the output path for the JSONL combat telemetry log file.
    pub fn combat_events_path(&self) -> PathBuf {
        self.log_dir.join("combat_events.jsonl")
    }
}

/// Persisted background-writer guard so `logs/ashbound.log` always flushes cleanly on drop.
#[derive(Resource)]
pub struct LogGuardResource(#[allow(dead_code)] WorkerGuard);

/// Builds a Bevy `LogPlugin` configured with both console output and a non-blocking
/// file layer writing plain-text logs to `<log_dir>/ashbound.log`.
///
/// Requires [`RunConfig`] to be inserted into the [`App`] before [`LogPlugin`] builds
/// (falls back to `RunConfig::default()` if absent).
pub fn build_log_plugin(config: &RunConfig) -> LogPlugin {
    LogPlugin {
        level: Level::INFO,
        filter: config.log_filter().to_string(),
        custom_layer: file_log_custom_layer,
        ..default()
    }
}

/// Builds the non-blocking file tracing layer and persists its [`WorkerGuard`] in the ECS world.
/// Applies its own `EnvFilter` because `LogPlugin::custom_layer` attaches ahead of the default filter.
fn file_log_custom_layer(app: &mut App) -> Option<BoxedLayer> {
    let config = app
        .world()
        .get_resource::<RunConfig>()
        .cloned()
        .unwrap_or_default();

    if !config.write_files {
        return None;
    }

    let log_path = config.ashbound_log_path();
    if let Some(parent) = log_path.parent()
        && !parent.as_os_str().is_empty()
        && fs::create_dir_all(parent).is_err()
    {
        return None;
    }

    let file = match File::create(&log_path) {
        Ok(f) => f,
        Err(_) => return None,
    };

    let (non_blocking, guard) = tracing_appender::non_blocking(file);
    app.insert_resource(LogGuardResource(guard));

    let env_filter = EnvFilter::builder().parse_lossy(config.log_filter());
    let file_layer = fmt::Layer::default()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_target(true)
        .with_level(true)
        .with_filter(env_filter);

    Some(Box::new(file_layer))
}

/// Deterministic 60 Hz fixed-simulation tick counter.
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct FixedTickCounter {
    pub tick: u64,
    pub time_s: f64,
}

/// Number of initial frames excluded from steady-state benchmark percentile statistics
/// (covers initial asynchronous pipeline/shader compilation, GLB upload, and GPU warmup).
pub const PERF_WARMUP_FRAMES: u64 = 120;

/// Maximum number of steady-state frame samples retained for percentile computation.
pub const STEADY_SAMPLE_CAPACITY: usize = 4096;

/// Steady-state (post-warmup) frame-time distribution statistics for benchmarks.
#[derive(Debug, Clone, Copy, Default)]
pub struct SteadyPerfStats {
    pub sample_count: usize,
    pub avg_fps: f64,
    pub avg_frame_ms: f64,
    pub p50_ms: f32,
    pub p95_ms: f32,
    pub p99_ms: f32,
    pub max_ms: f32,
    pub spikes_over_33ms: usize,
}

/// Tracks frame-time telemetry, logs periodic 5-second FPS summaries, and flags spikes > 33.3ms.
#[derive(Resource, Debug, Clone)]
pub struct FramePerfMonitor {
    pub total_frames: u64,
    pub total_time_s: f64,
    pub window_frames: u64,
    pub window_time_s: f64,
    pub window_max_ms: f32,
    pub session_max_ms: f32,
    pub spike_count: u64,
    pub last_fps: f32,
    pub last_frame_ms: f32,
    /// Bounded ring of post-warmup frame times in milliseconds for percentile computation.
    pub steady_samples_ms: VecDeque<f32>,
}

impl Default for FramePerfMonitor {
    fn default() -> Self {
        Self {
            total_frames: 0,
            total_time_s: 0.0,
            window_frames: 0,
            window_time_s: 0.0,
            window_max_ms: 0.0,
            session_max_ms: 0.0,
            spike_count: 0,
            last_fps: 60.0,
            last_frame_ms: 16.67,
            steady_samples_ms: VecDeque::with_capacity(STEADY_SAMPLE_CAPACITY),
        }
    }
}

impl FramePerfMonitor {
    /// Returns the session-wide average frames per second.
    pub fn average_fps(&self) -> f64 {
        if self.total_time_s > 0.0 {
            self.total_frames as f64 / self.total_time_s
        } else {
            0.0
        }
    }

    /// Returns the session-wide average frame duration in milliseconds.
    pub fn average_frame_ms(&self) -> f64 {
        if self.total_frames > 0 {
            (self.total_time_s * 1000.0) / self.total_frames as f64
        } else {
            0.0
        }
    }

    /// Records a post-warmup frame duration into the bounded steady-sample ring.
    pub fn record_steady_sample(&mut self, dt_ms: f32) {
        if self.steady_samples_ms.len() >= STEADY_SAMPLE_CAPACITY {
            self.steady_samples_ms.pop_front();
        }
        self.steady_samples_ms.push_back(dt_ms);
    }

    /// Computes post-warmup `avg_fps`, `avg_frame_ms`, `p50`, `p95`, `p99`, and `max_ms`.
    pub fn steady_stats(&self) -> SteadyPerfStats {
        if self.steady_samples_ms.is_empty() {
            let avg_ms = self.average_frame_ms();
            let avg_fps = self.average_fps();
            return SteadyPerfStats {
                sample_count: self.total_frames as usize,
                avg_fps,
                avg_frame_ms: avg_ms,
                p50_ms: avg_ms as f32,
                p95_ms: self.session_max_ms,
                p99_ms: self.session_max_ms,
                max_ms: self.session_max_ms,
                spikes_over_33ms: self.spike_count as usize,
            };
        }

        let mut sorted: Vec<f32> = self.steady_samples_ms.iter().copied().collect();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let n = sorted.len();
        let sum_ms: f64 = sorted.iter().map(|&v| v as f64).sum();
        let avg_ms = sum_ms / n as f64;
        let avg_fps = if avg_ms > 0.0 { 1000.0 / avg_ms } else { 0.0 };
        let pct = |p: f64| -> f32 {
            let idx = (((n - 1) as f64) * p).round() as usize;
            sorted[idx.min(n - 1)]
        };
        let spikes_over_33ms = sorted.iter().filter(|&&ms| ms > 33.3).count();
        SteadyPerfStats {
            sample_count: n,
            avg_fps,
            avg_frame_ms: avg_ms,
            p50_ms: pct(0.50),
            p95_ms: pct(0.95),
            p99_ms: pct(0.99),
            max_ms: sorted[n - 1],
            spikes_over_33ms,
        }
    }
}

/// FixedUpdate system sets governing the deterministic combat & telemetry ordering.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    TickAdvance,
    InputBuffer,
    BossAi,
    StateTransition,
    Movement,
    Hitbox,
    DamageResolve,
    Vitals,
    TelemetryFlush,
}

/// Core observability plugin — completely decoupled from rendering/window resources
/// so it runs identically in headless tests, headless smoke mode, and full Vulkan mode.
pub struct TelemetryPlugin;

impl Plugin for TelemetryPlugin {
    fn build(&self, app: &mut App) {
        let config = app
            .world()
            .get_resource::<RunConfig>()
            .cloned()
            .unwrap_or_default();

        let recorder = if config.write_files {
            CombatFlightRecorder::to_file(&config.combat_events_path())
        } else {
            CombatFlightRecorder::in_memory()
        };

        let smoke_state = SmokeTestState::from_config(&config);

        app.insert_resource(Time::<Fixed>::from_hz(60.0))
            .init_resource::<FixedTickCounter>()
            .init_resource::<FramePerfMonitor>()
            .insert_resource(recorder)
            .insert_resource(smoke_state)
            .configure_sets(
                FixedUpdate,
                (
                    SimSet::TickAdvance,
                    SimSet::InputBuffer,
                    SimSet::BossAi,
                    SimSet::StateTransition,
                    SimSet::Movement,
                    SimSet::Hitbox,
                    SimSet::DamageResolve,
                    SimSet::Vitals,
                    SimSet::TelemetryFlush,
                )
                    .chain(),
            )
            .add_systems(Startup, log_startup_banner)
            .add_systems(FixedUpdate, advance_fixed_tick.in_set(SimSet::TickAdvance))
            .add_systems(
                FixedUpdate,
                smoke::synthetic_duel_driver_system
                    .in_set(SimSet::TickAdvance)
                    .after(advance_fixed_tick),
            )
            .add_systems(
                FixedUpdate,
                smoke::smoke_fixed_tick_system.in_set(SimSet::TelemetryFlush),
            )
            .add_systems(
                Update,
                (update_frame_perf_monitor, smoke::smoke_frame_system).chain(),
            );
    }
}

/// Logs startup runtime configuration and writes the initial `SessionStart` telemetry record.
fn log_startup_banner(config: Option<Res<RunConfig>>, mut recorder: ResMut<CombatFlightRecorder>) {
    let cfg = config.map(|c| c.clone()).unwrap_or_default();
    let mode = if cfg.headless { "headless" } else { "windowed" };

    info!(
        target: "ashbound::startup",
        mode,
        combat_trace = cfg.combat_trace,
        smoke_ticks = ?cfg.smoke_ticks,
        smoke_frames = ?cfg.smoke_frames,
        log_dir = %cfg.log_dir.display(),
        "Ashbound telemetry online (FixedUpdate @ 60 Hz)"
    );

    recorder.record(
        0,
        0.0,
        CombatLogEvent::SessionStart {
            mode: mode.to_string(),
            combat_trace: cfg.combat_trace,
        },
    );
    recorder.flush();
}

/// Advances the deterministic 60 Hz simulation tick and elapsed time counters.
pub(crate) fn advance_fixed_tick(time: Res<Time<Fixed>>, mut counter: ResMut<FixedTickCounter>) {
    counter.tick += 1;
    counter.time_s += time.delta_secs_f64();
}

/// Samples real frame deltas, logs 5-second FPS summaries, and warns on windowed spikes > 33.3ms
/// after skipping the initial 5 warmup frames.
fn update_frame_perf_monitor(
    time: Res<Time<Real>>,
    config: Option<Res<RunConfig>>,
    mut perf: ResMut<FramePerfMonitor>,
) {
    let dt_s = time.delta_secs_f64();
    if dt_s <= 0.0 {
        return;
    }

    let dt_ms = (dt_s * 1000.0) as f32;
    perf.total_frames += 1;
    perf.total_time_s += dt_s;
    perf.window_frames += 1;
    perf.window_time_s += dt_s;
    perf.last_frame_ms = dt_ms;
    perf.last_fps = if dt_s > 0.0 { (1.0 / dt_s) as f32 } else { 0.0 };
    if dt_ms > perf.window_max_ms {
        perf.window_max_ms = dt_ms;
    }
    if perf.total_frames > 5 && dt_ms > perf.session_max_ms {
        perf.session_max_ms = dt_ms;
    }
    if perf.total_frames > PERF_WARMUP_FRAMES {
        perf.record_steady_sample(dt_ms);
    }

    let is_headless = config.map(|c| c.headless).unwrap_or(false);
    if !is_headless && perf.total_frames <= 10 {
        info!(
            target: "ashbound::perf",
            frame = perf.total_frames,
            frame_ms = format_args!("{dt_ms:.2}"),
            "Startup frame timing"
        );
    }
    if !is_headless && perf.total_frames > 5 && dt_ms > 33.3 {
        perf.spike_count += 1;
        warn!(
            target: "ashbound::perf",
            frame = perf.total_frames,
            frame_ms = format_args!("{dt_ms:.2}"),
            "Frame time spike exceeded 33.3ms budget"
        );
    }

    if perf.window_time_s >= 5.0 {
        let avg_fps = perf.window_frames as f64 / perf.window_time_s;
        let avg_ms = (perf.window_time_s * 1000.0) / perf.window_frames.max(1) as f64;
        info!(
            target: "ashbound::perf",
            avg_fps = format_args!("{avg_fps:.1}"),
            avg_frame_ms = format_args!("{avg_ms:.2}"),
            max_frame_ms = format_args!("{:.2}", perf.window_max_ms),
            spikes = perf.spike_count,
            "Periodic performance summary"
        );
        perf.window_frames = 0;
        perf.window_time_s = 0.0;
        perf.window_max_ms = 0.0;
    }
}

/// Logs an unrecoverable runtime error under `ashbound::startup` without using `println!`.
pub fn log_fatal_error(context: &str, detail: &str) {
    error!(target: "ashbound::startup", context, detail, "Fatal error");
}
