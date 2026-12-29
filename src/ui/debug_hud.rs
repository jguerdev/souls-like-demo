use std::fmt::Write;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::boss::BossVaelor;
use crate::combat::CameraBasis;
use crate::combat::hitbox::ActiveSwingTracker;
use crate::combat::state::{ActionState, BossCutsceneState, CombatConfig, HitboxShape};
use crate::combat::vitals::{Health, Poise, Stamina};
use crate::input::PlayerInputState;
use crate::player::Player;
use crate::render::{Fsr3RuntimeStats, Fsr3Supported};
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter, FramePerfMonitor};
use crate::ui::{HudScaledRoot, SettingsMenuState};

/// Toggle state for `F3` telemetry/hitbox gizmos and `F4` live Combat Event Feed.
#[derive(Resource, Debug, Default, Clone)]
pub struct DebugHudState {
    pub show_overlay_and_gizmos: bool,
    pub show_combat_feed: bool,
}

/// Distance of the `F3` panel from the top edge while the FPS counter is hidden.
pub(super) const DEBUG_PANEL_TOP: Val = Val::Px(16.0);

/// Marker for the top-right `F3` telemetry panel container.
#[derive(Component)]
pub(super) struct DebugStatsPanel;

/// Marker for the `F3` telemetry text node.
#[derive(Component)]
struct DebugStatsText;

/// Marker for the left-edge `F4` combat log panel container.
#[derive(Component)]
struct DebugFeedPanel;

/// Marker for the `F4` combat log text node.
#[derive(Component)]
struct DebugFeedText;

/// Provides `F3` live telemetry + wireframe hitbox/hurtbox gizmos and `F4` Combat Event Feed.
pub struct DebugHudPlugin;

impl Plugin for DebugHudPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DebugHudState>()
            .add_systems(Startup, spawn_debug_hud)
            .add_systems(
                Update,
                (
                    toggle_debug_overlays,
                    update_debug_stats_text,
                    update_debug_feed_text,
                    draw_combat_gizmos,
                ),
            );
    }
}

/// Spawns the hidden `F3` telemetry panel and `F4` combat flight recorder overlay.
fn spawn_debug_hud(mut commands: Commands) {
    commands
        .spawn((
            Name::new("DebugStatsPanel"),
            DebugStatsPanel,
            HudScaledRoot::TOP_RIGHT,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                top: DEBUG_PANEL_TOP,
                right: Val::Px(16.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.05, 0.075, 0.86)),
            BorderColor::all(Color::srgba(0.54, 0.66, 0.78, 0.35)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.42),
                Val::Px(0.0),
                Val::Px(6.0),
                Val::Px(0.0),
                Val::Px(16.0),
            ),
            Visibility::Hidden,
        ))
        .with_children(|parent| {
            parent.spawn((
                DebugStatsText,
                Text::new("F3 Debug Overlay"),
                TextFont::from_font_size(13.0),
                TextColor(Color::srgb(0.84, 0.92, 0.98)),
            ));
        });

    commands
        .spawn((
            Name::new("DebugFeedPanel"),
            DebugFeedPanel,
            HudScaledRoot::TOP_LEFT,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(124.0),
                left: Val::Px(24.0),
                max_width: Val::Px(540.0),
                padding: UiRect::all(Val::Px(12.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(10.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.045, 0.065, 0.86)),
            BorderColor::all(Color::srgba(0.76, 0.64, 0.40, 0.35)),
            BoxShadow::new(
                Color::srgba(0.0, 0.0, 0.0, 0.42),
                Val::Px(0.0),
                Val::Px(6.0),
                Val::Px(0.0),
                Val::Px(16.0),
            ),
            Visibility::Hidden,
        ))
        .with_children(|parent| {
            parent.spawn((
                DebugFeedText,
                Text::new("F4 Combat Feed"),
                TextFont::from_font_size(12.0),
                TextColor(Color::srgb(0.92, 0.86, 0.68)),
            ));
        });
}

/// Consumes `F3` and `F4` input latches and toggles overlay visibility in [`DebugHudState`],
/// forcing all debug panels hidden while the Phase 3 cutscene is active and restoring them afterward.
fn toggle_debug_overlays(
    cutscene: Option<Res<BossCutsceneState>>,
    mut input: ResMut<PlayerInputState>,
    mut dbg: ResMut<DebugHudState>,
    mut stats_vis: Query<&mut Visibility, (With<DebugStatsPanel>, Without<DebugFeedPanel>)>,
    mut feed_vis: Query<&mut Visibility, (With<DebugFeedPanel>, Without<DebugStatsPanel>)>,
) {
    if input.debug_overlay_toggled {
        input.debug_overlay_toggled = false;
        dbg.show_overlay_and_gizmos = !dbg.show_overlay_and_gizmos;
    }

    if input.debug_feed_toggled {
        input.debug_feed_toggled = false;
        dbg.show_combat_feed = !dbg.show_combat_feed;
    }

    let cutscene_active = cutscene.as_deref().is_some_and(|c| c.active);
    let want_stats = if !cutscene_active && dbg.show_overlay_and_gizmos {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    let want_feed = if !cutscene_active && dbg.show_combat_feed {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };

    if let Ok(mut vis) = stats_vis.single_mut()
        && *vis != want_stats
    {
        *vis = want_stats;
    }
    if let Ok(mut vis) = feed_vis.single_mut()
        && *vis != want_feed
    {
        *vis = want_feed;
    }
}

/// Bundled read-only resources for [`update_debug_stats_text`].
#[derive(SystemParam)]
struct DebugStatsResources<'w> {
    dbg: Res<'w, DebugHudState>,
    settings: Option<Res<'w, SettingsMenuState>>,
    fsr3_stats: Option<Res<'w, Fsr3RuntimeStats>>,
    fsr3_supported: Option<Res<'w, Fsr3Supported>>,
    perf: Res<'w, FramePerfMonitor>,
    tick: Res<'w, FixedTickCounter>,
    basis: Res<'w, CameraBasis>,
    time: Res<'w, Time<Real>>,
}

type DebugPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static ActionState,
        &'static Health,
        &'static Stamina,
        &'static Poise,
    ),
    With<Player>,
>;

type DebugBossQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Transform,
        &'static BossVaelor,
        &'static ActionState,
        &'static Health,
        &'static Poise,
    ),
    (With<BossVaelor>, Without<Player>),
>;

/// Refreshes the `F3` panel with live FPS, tick count, and Player/Vaelor combat states.
/// Uses a reusable scratch buffer and ~12 Hz throttle when open to avoid redundant text relayouts.
fn update_debug_stats_text(
    res: DebugStatsResources,
    player_q: DebugPlayerQuery,
    boss_q: DebugBossQuery,
    mut text_q: Query<&mut Text, With<DebugStatsText>>,
    mut scratch: Local<String>,
    mut accum_s: Local<f32>,
    mut was_shown: Local<bool>,
) {
    if !res.dbg.show_overlay_and_gizmos {
        *was_shown = false;
        return;
    }
    *accum_s += res.time.delta_secs();
    if *was_shown && *accum_s < 0.08 {
        return;
    }
    *was_shown = true;
    *accum_s = 0.0;

    let Ok(mut text) = text_q.single_mut() else {
        return;
    };

    let preset = res
        .settings
        .as_deref()
        .map(|s| s.graphics_quality.label())
        .unwrap_or("HIGH");

    scratch.clear();
    let _ = writeln!(
        scratch,
        "[F3 DEBUG] FPS: {:.1} ({:.2}ms) | Quality: {} | Tick: {} ({:.2}s) | LockOn: {}",
        res.perf.last_fps,
        res.perf.last_frame_ms,
        preset,
        res.tick.tick,
        res.tick.time_s,
        res.basis.locked_target.is_some(),
    );

    if let Some(stats) = res.fsr3_stats.as_deref()
        && stats.active
        && stats.render_resolution.x > 0
        && stats.display_resolution.x > 0
    {
        let _ = writeln!(
            scratch,
            "FSR 3.1: {} ({}x{} -> {}x{})",
            stats.quality.map(|q| q.display_name()).unwrap_or("Active"),
            stats.render_resolution.x,
            stats.render_resolution.y,
            stats.display_resolution.x,
            stats.display_resolution.y
        );
    } else if res.fsr3_supported.is_some() {
        scratch.push_str("FSR 3.1: Off (Native AA/TAA)\n");
    } else {
        scratch.push_str("FSR 3.1: Unavailable\n");
    }

    if let Ok((p_tf, p_state, p_hp, p_stam, p_poise)) = player_q.single() {
        let _ = writeln!(
            scratch,
            "Player: {} | HP {:.0}/{:.0} | Stam {:.0}/{:.0} | Poise {:.0}/{:.0}",
            p_state.label(),
            p_hp.current,
            p_hp.max,
            p_stam.current,
            p_stam.max,
            p_poise.current,
            p_poise.max
        );

        if let Ok((b_tf, boss, b_state, b_hp, b_poise)) = boss_q.single() {
            let dist = p_tf.translation.distance(b_tf.translation);
            let _ = write!(
                scratch,
                "Vaelor (P{}): {} | HP {:.0}/{:.0} | Poise {:.0}/{:.0} | Dist {:.2}m",
                boss.phase,
                b_state.label(),
                b_hp.current,
                b_hp.max,
                b_poise.current,
                b_poise.max,
                dist
            );
        }
    }

    if text.0 != *scratch {
        text.0.clone_from(&scratch);
    }
}

/// Refreshes the `F4` panel with the latest 16 summaries from [`CombatFlightRecorder`]
/// only when new combat events arrive or the overlay is freshly opened.
fn update_debug_feed_text(
    dbg: Res<DebugHudState>,
    recorder: Res<CombatFlightRecorder>,
    mut text_q: Query<&mut Text, With<DebugFeedText>>,
    mut last_total_events: Local<u64>,
    mut was_shown: Local<bool>,
) {
    if !dbg.show_combat_feed {
        *was_shown = false;
        return;
    }
    let total = recorder.total_events();
    if *was_shown && *last_total_events == total {
        return;
    }
    let Ok(mut text) = text_q.single_mut() else {
        return;
    };

    let entries = recorder.recent_entries();
    let start = entries.len().saturating_sub(16);
    let mut out = String::with_capacity(512);
    out.push_str("[F4 COMBAT FLIGHT RECORDER]\n");
    for line in entries.iter().skip(start) {
        out.push_str(line);
        out.push('\n');
    }
    if text.0 != out {
        text.0 = out;
    }
    *last_total_events = total;
    *was_shown = true;
}

/// Draws `F3` 3D wireframe gizmos for combatant hurtboxes (colored by i-frames/parry state),
/// golden riposte range rings, and active melee hitboxes or expanding shockwave rings.
fn draw_combat_gizmos(
    cutscene: Option<Res<BossCutsceneState>>,
    dbg: Res<DebugHudState>,
    cfg: Res<CombatConfig>,
    mut gizmos: Gizmos,
    combatants: Query<(
        &Transform,
        &ActionState,
        &ActiveSwingTracker,
        Option<&Player>,
    )>,
) {
    if !dbg.show_overlay_and_gizmos || cutscene.as_deref().is_some_and(|c| c.active) {
        return;
    }

    for (tf, state, tracker, is_player) in &combatants {
        let hurt_color = if state.is_in_iframes(&cfg) {
            Color::srgb(0.25, 0.95, 0.95)
        } else if state.is_in_parry_window(&cfg) {
            Color::srgb(1.0, 0.88, 0.25)
        } else if is_player.is_some() {
            Color::srgb(0.35, 0.72, 1.0)
        } else {
            Color::srgb(0.95, 0.65, 0.25)
        };

        let r = if is_player.is_some() { 0.52 } else { 0.85 };
        gizmos.sphere(Isometry3d::from_translation(tf.translation), r, hurt_color);

        if matches!(
            *state,
            ActionState::Staggered {
                riposte_vulnerable: true,
                ..
            }
        ) {
            gizmos.circle(
                Isometry3d::new(
                    Vec3::new(tf.translation.x, 0.12, tf.translation.z),
                    Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                ),
                cfg.riposte_max_range_m,
                Color::srgb(1.0, 0.85, 0.15),
            );
        }

        if let Some(hb) = tracker.active_debug {
            let color = if hb.unblockable {
                Color::srgb(1.0, 0.42, 0.05)
            } else {
                Color::srgb(1.0, 0.18, 0.18)
            };
            if hb.is_shockwave_ring {
                gizmos.circle(
                    Isometry3d::new(
                        Vec3::new(hb.center.x, 0.25, hb.center.z),
                        Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                    ),
                    hb.ring_radius,
                    Color::srgb(1.0, 0.28, 0.08),
                );
            } else {
                match hb.shape {
                    HitboxShape::PerimeterSpin => {
                        gizmos.circle(
                            Isometry3d::new(
                                Vec3::new(hb.center.x, hb.center.y, hb.center.z),
                                Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
                            ),
                            hb.radius,
                            color,
                        );
                    }
                    HitboxShape::TightBox | HitboxShape::VerticalCleave => {
                        gizmos.cube(
                            Transform::from_translation(hb.center)
                                .with_rotation(hb.rotation)
                                .with_scale(hb.half_extents * 2.0),
                            color,
                        );
                    }
                    HitboxShape::WideArc | HitboxShape::ForwardCapsule => {
                        gizmos.sphere(Isometry3d::new(hb.center, hb.rotation), hb.radius, color);
                        let axis = hb.rotation * Vec3::Y * hb.half_length;
                        gizmos.line(hb.center - axis, hb.center + axis, color);
                    }
                }
            }
        }
    }
}
