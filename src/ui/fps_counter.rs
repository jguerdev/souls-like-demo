//! Optional FPS counter in the top-right corner, toggled in Settings -> Display.

use bevy::picking::Pickable;
use bevy::prelude::*;

use crate::telemetry::FramePerfMonitor;
use crate::ui::debug_hud::{DEBUG_PANEL_TOP, DebugStatsPanel};
use crate::ui::settings_menu::FPS_COUNTER_Z;
use crate::ui::{HudScaledRoot, SettingsMenuState, clamp_hud_ui_scale};

/// Seconds between counter updates, long enough to read and to average out single frames.
pub const FPS_REFRESH_S: f64 = 0.25;

/// Distance of the counter from the top and right screen edges.
const EDGE_MARGIN_PX: f32 = 16.0;

/// Gap between the counter and the `F3` panel below it.
const DEBUG_PANEL_GAP_PX: f32 = 8.0;

/// Marker for the counter's background pill.
#[derive(Component)]
pub struct FpsCounterRoot;

/// Marker for the counter's text.
#[derive(Component)]
pub struct FpsCounterText;

/// Averages [`FramePerfMonitor`] totals over [`FPS_REFRESH_S`] windows.
#[derive(Debug, Default, Clone, Copy)]
pub struct FpsSampler {
    frames: u64,
    time_s: f64,
}

impl FpsSampler {
    /// Returns the rounded average FPS once per window, and `None` in between.
    pub fn sample(&mut self, perf: &FramePerfMonitor) -> Option<u32> {
        let elapsed = perf.total_time_s - self.time_s;
        if elapsed < FPS_REFRESH_S {
            return None;
        }
        let frames = perf.total_frames.saturating_sub(self.frames);
        *self = Self {
            frames: perf.total_frames,
            time_s: perf.total_time_s,
        };
        Some((frames as f64 / elapsed).round() as u32)
    }
}

/// Spawns the counter and keeps its text, size and visibility current.
pub struct FpsCounterPlugin;

impl Plugin for FpsCounterPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, spawn_fps_counter).add_systems(
            Update,
            (
                update_fps_text,
                apply_fps_settings.run_if(resource_exists_and_changed::<SettingsMenuState>),
                keep_debug_panel_below_counter,
            ),
        );
    }
}

fn spawn_fps_counter(mut commands: Commands) {
    commands
        .spawn((
            Name::new("FpsCounter"),
            FpsCounterRoot,
            HudScaledRoot::TOP_RIGHT,
            GlobalZIndex(FPS_COUNTER_Z),
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(EDGE_MARGIN_PX),
                right: Val::Px(EDGE_MARGIN_PX),
                padding: UiRect::axes(Val::Px(9.0), Val::Px(4.0)),
                border_radius: BorderRadius::all(Val::Px(7.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.025, 0.035, 0.72)),
            Visibility::Hidden,
            Pickable::IGNORE,
        ))
        .with_children(|root| {
            root.spawn((
                FpsCounterText,
                Text::new("-- FPS"),
                TextFont::default(),
                TextColor(Color::srgb(0.96, 0.94, 0.88)),
                Pickable::IGNORE,
            ));
        });
}

/// Samples continuously, even while hidden, so the counter is already correct when switched on.
fn update_fps_text(
    perf: Res<FramePerfMonitor>,
    mut sampler: Local<FpsSampler>,
    mut shown_fps: Local<Option<u32>>,
    mut text_q: Query<&mut Text, With<FpsCounterText>>,
) {
    let Some(fps) = sampler.sample(&perf) else {
        return;
    };
    if *shown_fps != Some(fps)
        && let Ok(mut text) = text_q.single_mut()
    {
        text.0 = format!("{fps} FPS");
        *shown_fps = Some(fps);
    }
}

fn apply_fps_settings(
    menu: Res<SettingsMenuState>,
    mut root_q: Query<&mut Visibility, With<FpsCounterRoot>>,
    mut font_q: Query<&mut TextFont, With<FpsCounterText>>,
) {
    if let Ok(mut visibility) = root_q.single_mut() {
        visibility.set_if_neq(if menu.show_fps {
            Visibility::Visible
        } else {
            Visibility::Hidden
        });
    }
    if let Ok(mut font) = font_q.single_mut() {
        font.set_if_neq(TextFont::from_font_size(menu.fps_font_size.px()));
    }
}

/// The `F3` panel shares the top-right corner, so it moves down while the counter is shown.
fn keep_debug_panel_below_counter(
    menu: Res<SettingsMenuState>,
    counter_q: Query<&ComputedNode, With<FpsCounterRoot>>,
    mut panel_q: Query<&mut Node, With<DebugStatsPanel>>,
) {
    let (Ok(counter), Ok(mut panel)) = (counter_q.single(), panel_q.single_mut()) else {
        return;
    };
    let top = if menu.show_fps {
        let height = counter.size().y * counter.inverse_scale_factor();
        Val::Px(
            EDGE_MARGIN_PX + height * clamp_hud_ui_scale(menu.hud_ui_scale) + DEBUG_PANEL_GAP_PX,
        )
    } else {
        DEBUG_PANEL_TOP
    };
    if panel.top != top {
        panel.top = top;
    }
}
