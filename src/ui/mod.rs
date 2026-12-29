pub mod debug_hud;
pub mod fps_counter;
pub mod hud_icons;
mod mob_bars;
pub mod notice;
pub mod settings_menu;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use crate::boss::BossVaelor;
use crate::camera::CameraRig;
use crate::combat::state::{ActionState, BossCutsceneState, CombatConfig, can_riposte_target};
use crate::combat::vitals::{HealingFlask, Health, Poise, Stamina};
use crate::combat::{CameraBasis, HealEmptyMessage, LockOnTarget, PrayerSpokenMessage};
use crate::enemy::EnemyBody;
use crate::input::{BindableAction, InputDevice, KeyBindings, PlayerInputState};
use crate::player::Player;
use crate::ui::mob_bars::{spawn_mob_bars, update_mob_bars};
use crate::ui::notice::{spawn_checkpoint_notice, update_checkpoint_notice};
use crate::world::encounter::BossEncounter;

pub use debug_hud::{DebugHudPlugin, DebugHudState};
pub use fps_counter::{FpsCounterPlugin, FpsCounterRoot, FpsCounterText};
pub use hud_icons::{
    HUD_ICON_SIZE, HudEquipmentIcons, build_battleaxe_icon, build_heater_shield_icon,
    build_prayer_icon,
};
pub use settings_menu::{
    DisplayModeChoice, FpsFontSize, GraphicsQuality, HUD_UI_SCALE_MAX, HUD_UI_SCALE_MIN,
    PersistedUserSettings, RESOLUTION_PRESETS, SETTINGS_MENU_SCALE_MAX, SETTINGS_MENU_SCALE_MIN,
    SETTINGS_VERSION, SettingsAction, SettingsDropdown, SettingsMenuPanel, SettingsMenuPlugin,
    SettingsMenuState, SettingsSection, SettingsSliderKind, UserSettingsPersistence,
    capture_rebind_input, clamp_hud_ui_scale, clamp_settings_menu_scale,
    compute_effective_settings_menu_scale, default_user_settings_path, load_settings_from_path,
    persist_runtime_settings, save_settings_to_path, toggle_settings_menu_on_escape,
};

/// Marks any non-settings gameplay or debug HUD root that scales with
/// [`SettingsMenuState::hud_ui_scale`] (independently of `settings_menu_scale`), anchored to its
/// screen corner/edge (`anchor` components in `[-1.0, 1.0]`: `-1` = left/top, `0` = center, `+1` = right/bottom).
#[derive(Component, Debug, Clone, Copy)]
pub struct HudScaledRoot {
    pub anchor: Vec2,
}

impl HudScaledRoot {
    pub const TOP_LEFT: Self = Self {
        anchor: Vec2::new(-1.0, -1.0),
    };
    pub const TOP_RIGHT: Self = Self {
        anchor: Vec2::new(1.0, -1.0),
    };
    pub const BOTTOM_LEFT: Self = Self {
        anchor: Vec2::new(-1.0, 1.0),
    };
    pub const BOTTOM_CENTER: Self = Self {
        anchor: Vec2::new(0.0, 1.0),
    };
    pub const BOTTOM_RIGHT: Self = Self {
        anchor: Vec2::new(1.0, 1.0),
    };
    pub const CENTER: Self = Self { anchor: Vec2::ZERO };
}

/// Computes an edge/corner-anchored [`UiTransform`] for a HUD node scaled by `scale`.
/// Keeps the anchor edge/corner pinned cleanly so nodes grow inward toward screen center without
/// clipping off screen borders.
#[inline]
pub fn hud_scale_ui_transform(scale: f32, anchor: Vec2) -> UiTransform {
    let s = clamp_hud_ui_scale(scale);
    let delta = s - 1.0;
    UiTransform {
        translation: Val2::percent(-anchor.x * 50.0 * delta, -anchor.y * 50.0 * delta),
        scale: Vec2::splat(s),
        rotation: Rot2::IDENTITY,
    }
}

/// Marker attached to every persistent gameplay HUD root (`PlayerVitalsHud`, `BossHealthHud`,
/// `EquipmentHudCluster`, `ControlsLegend`) so 100% of gameplay HUD chrome hides cleanly during
/// Vaelor's Phase 3 cinematic cutscene and restores immediately upon completion or rematch.
#[derive(Component, Debug, Clone, Copy)]
pub struct GameplayHudRoot;

/// Marker for the foreground fill bar of the player's current health.
#[derive(Component)]
struct PlayerHpFill;

/// Marker for the trailing yellow drain bar behind the player's current health.
#[derive(Component)]
struct PlayerHpTrailing;

/// Marker for the player's numeric HP readout.
#[derive(Component)]
struct PlayerHpText;

/// Marker for the player's stamina fill bar.
#[derive(Component)]
struct PlayerStaminaFill;

/// Marker for the player's thin poise indicator bar.
#[derive(Component)]
struct PlayerPoiseFill;

/// Marker for the healing flask emblem container badge (dimmed when empty, flashes on empty press).
#[derive(Component)]
pub struct FlaskEmblemBadge;

/// Marker for the Estus Flask procedural `ImageNode` inside the center equipment slot.
#[derive(Component)]
struct FlaskIconImage;

/// Marker for the healing flask charge counter number inside the center equipment slot.
#[derive(Component)]
pub struct FlaskCountText;

/// Marker for the left-hand Heater Shield slot container (`172×196 px`).
#[derive(Component)]
pub struct LeftHandSlot;

/// Marker for the right-hand Bearded Battleaxe slot container (`172×196 px`).
#[derive(Component)]
pub struct RightHandSlot;

/// Marker for the bottom-right equipment & healing flask cluster root.
#[derive(Component)]
pub struct EquipmentHudCluster;

/// Marker for the bottom-center Vaelor boss health card root.
#[derive(Component)]
pub struct BossHealthHud;

/// Marker for the bottom-left controls legend strip root.
#[derive(Component)]
pub struct ControlsLegend;

/// Marker for the inner Victory/Defeat banner band scaled with `hud_ui_scale`.
#[derive(Component)]
struct OutcomeBannerBand;

/// Marker for the foreground fill bar of Vaelor's current health.
#[derive(Component)]
struct BossHpFill;

/// Marker for the trailing yellow drain bar behind Vaelor's current health.
#[derive(Component)]
struct BossHpTrailing;

/// Marker for Vaelor's numeric HP readout.
#[derive(Component)]
pub struct BossHpText;

/// Marker for Vaelor's poise meter bar beneath the boss health bar.
#[derive(Component)]
struct BossPoiseFill;

/// Marker for Vaelor's Phase 2 / Phase 3 glowing badge container.
#[derive(Component)]
pub struct BossPhaseBadge;

/// Marker for Vaelor's Phase badge label text.
#[derive(Component)]
pub struct BossPhaseBadgeText;

/// Marker for the top cinematic cutscene letterbox bar.
#[derive(Component)]
struct CutsceneLetterboxTop;

/// Marker for the bottom cinematic cutscene letterbox bar.
#[derive(Component)]
struct CutsceneLetterboxBottom;

/// Marker for the Souls-style bottom-center cutscene subtitle container.
#[derive(Component)]
struct CutsceneSubtitleBox;

/// Marker for the cutscene subtitle dialogue text.
#[derive(Component)]
struct CutsceneSubtitleText;

/// Marker for the screen-space projected lock-on reticle node.
#[derive(Component)]
struct LockOnReticleNode;

/// Marker for the contextual riposte prompt container.
#[derive(Component)]
pub struct RipostePromptNode;

/// Marker for the device-aware riposte prompt label text.
#[derive(Component)]
struct RipostePromptText;

/// Marker for the understated bottom-center Prayer caption container.
#[derive(Component)]
pub struct PrayerCaptionBox;

/// Marker for the spoken Prayer caption text node.
#[derive(Component)]
pub struct PrayerCaptionText;

/// Marker for the bottom-right device-aware controls legend text.
#[derive(Component)]
struct ControlsLegendText;

/// Marker for the fullscreen victory/defeat banner overlay container.
#[derive(Component)]
struct OutcomeBannerOverlay;

/// Marker for the primary title text inside the outcome banner.
#[derive(Component)]
struct OutcomeBannerTitle;

/// Marker for the rematch prompt subtitle inside the outcome banner.
#[derive(Component)]
struct OutcomeBannerSubtitle;

/// Modern Souls-like HUD plugin: frosted glassmorphic Player vitals (HP + trailing drain +
/// Stamina + Poise + Crimson Flask emblem), elevated Vaelor boss plaque + Phase II pill + Poise,
/// luminous Lock-On reticle, floating Riposte callout, compact controls bar, cinematic
/// Victory/Death banner, and the `Esc` Settings menu.
pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((DebugHudPlugin, FpsCounterPlugin, SettingsMenuPlugin))
            .add_systems(Startup, (spawn_souls_hud, spawn_checkpoint_notice))
            .add_systems(
                Update,
                (
                    update_checkpoint_notice,
                    (spawn_mob_bars, update_mob_bars).chain(),
                ),
            )
            .add_systems(
                Update,
                (
                    update_player_hud_bars,
                    update_flask_badge_feedback,
                    update_prayer_caption,
                    update_boss_hud_bars,
                    update_lock_on_reticle,
                    update_riposte_prompt,
                    update_controls_legend,
                    update_outcome_banner,
                    update_cutscene_cinematic_ui,
                    sync_cutscene_hud_visibility,
                    sync_hud_ui_scale_and_layout,
                ),
            );
    }
}

/// Spawns all modern Souls HUD hierarchies with rounded glassmorphic surfaces, linear gradient
/// fills, subtle elevation shadows, 3× enlarged procedural bottom-right Dark Souls equipment/flask
/// icons (no icon keybind badges), and high-contrast typography readable in daytime lighting.
pub fn spawn_souls_hud(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let icons = HudEquipmentIcons {
        shield: images.add(build_heater_shield_icon()),
        prayer_filled: images.add(build_prayer_icon(true)),
        prayer_empty: images.add(build_prayer_icon(false)),
        battleaxe: images.add(build_battleaxe_icon()),
    };

    let card_bg = Color::srgba(0.05, 0.055, 0.075, 0.78);
    let card_border = Color::srgba(0.76, 0.65, 0.44, 0.42);
    let card_shadow = BoxShadow::new(
        Color::srgba(0.0, 0.0, 0.0, 0.45),
        Val::Px(0.0),
        Val::Px(8.0),
        Val::Px(0.0),
        Val::Px(20.0),
    );

    // ── Top-Left: Player Vitals Glassmorphic Card (Vitality, Stamina, Poise) ─────────
    commands
        .spawn((
            Name::new("PlayerVitalsHud"),
            GameplayHudRoot,
            HudScaledRoot::TOP_LEFT,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(22.0),
                left: Val::Px(24.0),
                padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            BackgroundColor(card_bg),
            BorderColor::all(card_border),
            card_shadow.clone(),
        ))
        .with_children(|card| {
            // Vitals bars column (HP, Stamina, Poise)
            card.spawn(Node {
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(7.0),
                width: Val::Px(310.0),
                ..default()
            })
            .with_children(|bars| {
                // HP header + numeric readout
                bars.spawn(Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Baseline,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        Text::new("VITALITY"),
                        TextFont::from_font_size(10.5),
                        TextColor(Color::srgb(0.76, 0.74, 0.72)),
                    ));
                    row.spawn((
                        PlayerHpText,
                        Text::new("1000 / 1000"),
                        TextFont::from_font_size(11.5),
                        TextColor(Color::srgb(0.92, 0.88, 0.84)),
                    ));
                });

                // Rounded HP bar with trailing gold drain and crimson gradient fill
                bars.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(13.0),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(5.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.06, 0.07, 0.94)),
                    BorderColor::all(Color::srgba(0.58, 0.48, 0.36, 0.55)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        PlayerHpTrailing,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.92, 0.74, 0.24)),
                    ));
                    bar.spawn((
                        PlayerHpFill,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_right(vec![
                            ColorStop::auto(Color::srgb(0.54, 0.09, 0.12)),
                            ColorStop::auto(Color::srgb(0.84, 0.16, 0.18)),
                        ]))]),
                    ));
                });

                // Rounded Stamina bar
                bars.spawn((
                    Node {
                        width: Val::Percent(86.0),
                        height: Val::Px(9.0),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(4.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.06, 0.08, 0.06, 0.92)),
                    BorderColor::all(Color::srgba(0.45, 0.50, 0.42, 0.45)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        PlayerStaminaFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.22, 0.68, 0.34)),
                    ));
                });

                // Subtle Poise micro-bar
                bars.spawn((
                    Node {
                        width: Val::Percent(64.0),
                        height: Val::Px(4.0),
                        border_radius: BorderRadius::all(Val::Px(2.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.10, 0.14, 0.85)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        PlayerPoiseFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.46, 0.68, 0.88)),
                    ));
                });
            });
        });

    // ── Bottom-Center: Vaelor Boss Health & Posture Plaque ───────────────────────────
    commands
        .spawn((
            Name::new("BossHealthHud"),
            BossHealthHud,
            GameplayHudRoot,
            HudScaledRoot::BOTTOM_CENTER,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(48.0),
                left: Val::Px(24.0),
                width: Val::Px(568.0),
                padding: UiRect::axes(Val::Px(18.0), Val::Px(12.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(12.0)),
                ..default()
            },
            BackgroundColor(card_bg),
            BorderColor::all(card_border),
            card_shadow.clone(),
        ))
        .with_children(|parent| {
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn(Node {
                        column_gap: Val::Px(12.0),
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|left| {
                        left.spawn((
                            Text::new("VAELOR, THE ASHBOUND WARDEN"),
                            TextFont::from_font_size(18.0),
                            TextColor(Color::srgb(0.95, 0.91, 0.82)),
                        ));
                        left.spawn((
                            BossPhaseBadge,
                            Node {
                                padding: UiRect::axes(Val::Px(9.0), Val::Px(3.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(99.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.42, 0.12, 0.04, 0.90)),
                            BorderColor::all(Color::srgb(1.0, 0.56, 0.20)),
                            Visibility::Hidden,
                        ))
                        .with_children(|pill| {
                            pill.spawn((
                                BossPhaseBadgeText,
                                Text::new("PHASE II · EMBER AWAKENED"),
                                TextFont::from_font_size(11.0),
                                TextColor(Color::srgb(1.0, 0.78, 0.42)),
                            ));
                        });
                    });

                    hdr.spawn((
                        BossHpText,
                        Text::new("2600 / 2600"),
                        TextFont::from_font_size(12.5),
                        TextColor(Color::srgb(0.82, 0.78, 0.72)),
                    ));
                });

            // Boss HP bar
            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(15.0),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(5.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.06, 0.05, 0.06, 0.95)),
                    BorderColor::all(Color::srgba(0.68, 0.56, 0.38, 0.60)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        BossHpTrailing,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.95, 0.75, 0.25)),
                    ));
                    bar.spawn((
                        BossHpFill,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_right(vec![
                            ColorStop::auto(Color::srgb(0.52, 0.08, 0.10)),
                            ColorStop::auto(Color::srgb(0.88, 0.22, 0.14)),
                        ]))]),
                    ));
                });

            // Boss Poise/Posture meter
            parent
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(5.0),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.08, 0.10, 0.85)),
                ))
                .with_children(|bar| {
                    bar.spawn((
                        BossPoiseFill,
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_right(vec![
                            ColorStop::auto(Color::srgb(0.76, 0.58, 0.22)),
                            ColorStop::auto(Color::srgb(0.98, 0.84, 0.42)),
                        ]))]),
                    ));
                });
        });

    // ── World-Space Luminous Circular Lock-On Reticle ────────────────────────────────
    commands
        .spawn((
            Name::new("LockOnReticle"),
            LockOnReticleNode,
            HudScaledRoot::CENTER,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                width: Val::Px(22.0),
                height: Val::Px(22.0),
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::all(Val::Px(99.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(1.0, 0.92, 0.68, 0.14)),
            BorderColor::all(Color::srgba(1.0, 0.88, 0.48, 0.92)),
            BoxShadow::new(
                Color::srgba(1.0, 0.80, 0.25, 0.55),
                Val::Px(0.0),
                Val::Px(0.0),
                Val::Px(1.0),
                Val::Px(8.0),
            ),
            Visibility::Hidden,
        ))
        .with_children(|ret| {
            ret.spawn((
                Node {
                    width: Val::Px(6.0),
                    height: Val::Px(6.0),
                    border_radius: BorderRadius::all(Val::Px(99.0)),
                    ..default()
                },
                BackgroundColor(Color::srgb(1.0, 0.96, 0.84)),
            ));
        });

    // ── Contextual Riposte Pill Callout ──────────────────────────────────────────────
    commands
        .spawn((
            Name::new("RipostePrompt"),
            RipostePromptNode,
            HudScaledRoot::BOTTOM_CENTER,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(148.0),
                left: Val::Percent(41.0),
                width: Val::Percent(18.0),
                justify_content: JustifyContent::Center,
                padding: UiRect::axes(Val::Px(16.0), Val::Px(8.0)),
                border: UiRect::all(Val::Px(1.5)),
                border_radius: BorderRadius::all(Val::Px(99.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.14, 0.10, 0.03, 0.90)),
            BorderColor::all(Color::srgb(1.0, 0.82, 0.30)),
            BoxShadow::new(
                Color::srgba(1.0, 0.72, 0.16, 0.45),
                Val::Px(0.0),
                Val::Px(4.0),
                Val::Px(0.0),
                Val::Px(16.0),
            ),
            Visibility::Hidden,
        ))
        .with_children(|p| {
            p.spawn((
                RipostePromptText,
                Text::new("[LMB]  RIPOSTE"),
                TextFont::from_font_size(15.0),
                TextColor(Color::srgb(1.0, 0.90, 0.48)),
            ));
        });

    // ── Bottom-Right: Backdrop-Free 3× Dark Souls Equipment & Enlarged Estus Flask Cluster ──
    let hand_slot_bg = BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
        ColorStop::auto(Color::srgba(0.11, 0.115, 0.15, 0.90)),
        ColorStop::auto(Color::srgba(0.045, 0.05, 0.068, 0.94)),
    ]))]);
    let hand_slot_border = BorderColor::all(Color::srgba(0.74, 0.63, 0.42, 0.56));
    let slot_shadow = BoxShadow::new(
        Color::srgba(0.0, 0.0, 0.0, 0.52),
        Val::Px(0.0),
        Val::Px(10.0),
        Val::Px(0.0),
        Val::Px(24.0),
    );

    commands
        .spawn((
            Name::new("EquipmentHudCluster"),
            EquipmentHudCluster,
            GameplayHudRoot,
            HudScaledRoot::BOTTOM_RIGHT,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(48.0),
                right: Val::Px(24.0),
                column_gap: Val::Px(16.0),
                align_items: AlignItems::FlexEnd,
                ..default()
            },
        ))
        .with_children(|cluster| {
            // Left Slot: Left-Hand Heater Shield (matches RightHandSlot size exactly; no backdrop)
            cluster
                .spawn((
                    Name::new("LeftHandSlot"),
                    LeftHandSlot,
                    Node {
                        width: Val::Px(172.0),
                        height: Val::Px(196.0),
                        padding: UiRect::all(Val::Px(12.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(3.0)),
                        border_radius: BorderRadius::all(Val::Px(20.0)),
                        ..default()
                    },
                    hand_slot_bg.clone(),
                    hand_slot_border,
                    slot_shadow.clone(),
                ))
                .with_children(|slot| {
                    slot.spawn((
                        Name::new("LeftHandShieldIcon"),
                        Node {
                            width: Val::Px(134.0),
                            height: Val::Px(134.0),
                            ..default()
                        },
                        ImageNode::new(icons.shield.clone()),
                    ));
                });

            // Center Slot (Larger & Accented): Paladin Prayer + Prominent Charge Counter
            cluster
                .spawn((
                    Name::new("FlaskEmblemBadge"),
                    FlaskEmblemBadge,
                    Node {
                        width: Val::Px(232.0),
                        height: Val::Px(264.0),
                        padding: UiRect::all(Val::Px(14.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(4.0)),
                        border_radius: BorderRadius::all(Val::Px(24.0)),
                        ..default()
                    },
                    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                        ColorStop::auto(Color::srgba(0.24, 0.17, 0.08, 0.92)),
                        ColorStop::auto(Color::srgba(0.08, 0.065, 0.055, 0.96)),
                    ]))]),
                    BorderColor::all(Color::srgba(0.92, 0.76, 0.38, 0.86)),
                    BoxShadow::new(
                        Color::srgba(0.0, 0.0, 0.0, 0.56),
                        Val::Px(0.0),
                        Val::Px(12.0),
                        Val::Px(0.0),
                        Val::Px(30.0),
                    ),
                ))
                .with_children(|slot| {
                    slot.spawn((
                        Name::new("PrayerIcon"),
                        FlaskIconImage,
                        Node {
                            width: Val::Px(188.0),
                            height: Val::Px(188.0),
                            ..default()
                        },
                        ImageNode::new(icons.prayer_filled.clone()),
                    ));

                    // Clean bottom-right charge count corner readout (no keybind badge)
                    slot.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            right: Val::Px(14.0),
                            bottom: Val::Px(10.0),
                            padding: UiRect::axes(Val::Px(11.0), Val::Px(2.0)),
                            border_radius: BorderRadius::all(Val::Px(10.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.03, 0.03, 0.045, 0.76)),
                    ))
                    .with_children(|pill| {
                        pill.spawn((
                            FlaskCountText,
                            Text::new("5"),
                            TextFont::from_font_size(48.0),
                            TextColor(Color::srgb(1.0, 0.90, 0.56)),
                        ));
                    });
                });

            // Right Slot: Right-Hand Bearded Battleaxe (identical size to LeftHandSlot)
            cluster
                .spawn((
                    Name::new("RightHandSlot"),
                    RightHandSlot,
                    Node {
                        width: Val::Px(172.0),
                        height: Val::Px(196.0),
                        padding: UiRect::all(Val::Px(12.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(3.0)),
                        border_radius: BorderRadius::all(Val::Px(20.0)),
                        ..default()
                    },
                    hand_slot_bg,
                    hand_slot_border,
                    slot_shadow,
                ))
                .with_children(|slot| {
                    slot.spawn((
                        Name::new("RightHandBattleaxeIcon"),
                        Node {
                            width: Val::Px(134.0),
                            height: Val::Px(134.0),
                            ..default()
                        },
                        ImageNode::new(icons.battleaxe.clone()),
                    ));
                });
        });

    commands.insert_resource(icons);

    // ── Subtle Atmospheric Prayer Caption (Fades in cleanly above Boss Health Bar) ───
    commands
        .spawn((
            Name::new("PrayerCaptionBox"),
            PrayerCaptionBox,
            HudScaledRoot::BOTTOM_CENTER,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(168.0),
                left: Val::Px(24.0),
                width: Val::Px(568.0),
                padding: UiRect::axes(Val::Px(18.0), Val::Px(7.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::vertical(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(8.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.03, 0.03, 0.045, 0.0)),
            BorderColor::all(Color::srgba(0.84, 0.72, 0.42, 0.0)),
            Visibility::Hidden,
        ))
        .with_children(|cap| {
            cap.spawn((
                PrayerCaptionText,
                Text::new(""),
                TextFont::from_font_size(17.5),
                TextColor(Color::srgba(0.98, 0.92, 0.76, 0.0)),
            ));
        });

    // ── Bottom-Left: Compact Frosted Controls Strip (Clear of Boss Bar & Equipment Cluster) ──
    commands
        .spawn((
            Name::new("ControlsLegend"),
            ControlsLegend,
            GameplayHudRoot,
            HudScaledRoot::BOTTOM_LEFT,
            UiTransform::IDENTITY,
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(10.0),
                left: Val::Px(24.0),
                padding: UiRect::axes(Val::Px(12.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(99.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.04, 0.045, 0.06, 0.72)),
            BorderColor::all(Color::srgba(0.68, 0.62, 0.52, 0.25)),
        ))
        .with_children(|p| {
            p.spawn((
                ControlsLegendText,
                Text::new(
                    "WASD Move | LMB Light | RMB Heavy | Space Roll | F Parry | Q Lock | R Pray | Esc Settings | F3/F4 Debug",
                ),
                TextFont::from_font_size(11.0),
                TextColor(Color::srgba(0.86, 0.88, 0.92, 0.88)),
            ));
        });

    // ── Fullscreen Cinematic Victory / Defeat Letterbox Banner ───────────────────────
    commands
        .spawn((
            Name::new("OutcomeBannerOverlay"),
            OutcomeBannerOverlay,
            GlobalZIndex(10),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.03, 0.62)),
            Visibility::Hidden,
        ))
        .with_children(|root| {
            root.spawn((
                Name::new("OutcomeBannerBand"),
                OutcomeBannerBand,
                HudScaledRoot::CENTER,
                UiTransform::IDENTITY,
                Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::vertical(Val::Px(42.0)),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(16.0),
                    border: UiRect::vertical(Val::Px(1.5)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.03, 0.04, 0.88)),
                BorderColor::all(Color::srgba(0.76, 0.64, 0.40, 0.45)),
            ))
            .with_children(|band| {
                band.spawn((
                    OutcomeBannerTitle,
                    Text::new("YOU DIED"),
                    TextFont::from_font_size(64.0),
                    TextColor(Color::srgb(0.84, 0.12, 0.14)),
                ));
                band.spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(18.0), Val::Px(7.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(99.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.12, 0.11, 0.10, 0.85)),
                    BorderColor::all(Color::srgba(0.76, 0.64, 0.40, 0.45)),
                ))
                .with_children(|pill| {
                    pill.spawn((
                        OutcomeBannerSubtitle,
                        Text::new("Press [Enter] or [Space] to Rise Again"),
                        TextFont::from_font_size(16.0),
                        TextColor(Color::srgb(0.92, 0.89, 0.82)),
                    ));
                });
            });
        });

    // ── Phase 3 Cutscene Cinematic Letterbox Bars & Souls-Style Subtitles ────────────
    commands.spawn((
        Name::new("CutsceneLetterboxTop"),
        CutsceneLetterboxTop,
        GlobalZIndex(8),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            top: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Px(0.0),
            ..default()
        },
        BackgroundColor(Color::srgba(0.01, 0.01, 0.015, 0.92)),
        Visibility::Hidden,
    ));

    commands.spawn((
        Name::new("CutsceneLetterboxBottom"),
        CutsceneLetterboxBottom,
        GlobalZIndex(8),
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            bottom: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Px(0.0),
            ..default()
        },
        BackgroundColor(Color::srgba(0.01, 0.01, 0.015, 0.92)),
        Visibility::Hidden,
    ));

    commands
        .spawn((
            Name::new("CutsceneSubtitleBox"),
            CutsceneSubtitleBox,
            GlobalZIndex(9),
            Node {
                position_type: PositionType::Absolute,
                bottom: Val::Px(74.0),
                left: Val::Percent(18.0),
                width: Val::Percent(64.0),
                padding: UiRect::axes(Val::Px(26.0), Val::Px(12.0)),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::vertical(Val::Px(1.0)),
                border_radius: BorderRadius::all(Val::Px(6.0)),
                ..default()
            },
            BackgroundColor(Color::srgba(0.02, 0.02, 0.03, 0.72)),
            BorderColor::all(Color::srgba(0.76, 0.60, 0.36, 0.38)),
            Visibility::Hidden,
        ))
        .with_children(|sub| {
            sub.spawn((
                CutsceneSubtitleText,
                Text::new("\"You made me do this. I need your foams.\""),
                TextFont::from_font_size(22.0),
                TextColor(Color::srgba(0.96, 0.92, 0.84, 0.98)),
            ));
        });
}

/// Cached player HUD display values so `Node`, `BackgroundColor`, and `Text` are only mutated
/// (avoiding per-frame Taffy layout & glyph dirtying) when values actually change.
#[derive(Default)]
struct PlayerHudCache {
    hp_pct: f32,
    trail_pct: f32,
    stam_pct: f32,
    stam_exhausted: Option<bool>,
    poise_pct: f32,
    hp_cur_ceil: i32,
    hp_max: i32,
    flask_charges: Option<u32>,
    initialized: bool,
}

/// Cached boss HUD display values to suppress redundant UI mutations.
#[derive(Default)]
pub struct BossHudCache {
    hp_pct: f32,
    trail_pct: f32,
    poise_pct: f32,
    hp_cur_ceil: i32,
    hp_max: i32,
    phase: Option<u8>,
    initialized: bool,
}

type PlayerBarNodeQuery<'w, 's, M, E1, E2, E3> =
    Query<'w, 's, &'static mut Node, (With<M>, Without<E1>, Without<E2>, Without<E3>)>;
type PlayerStamBarQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut BackgroundColor),
    (
        With<PlayerStaminaFill>,
        Without<PlayerHpFill>,
        Without<PlayerHpTrailing>,
        Without<PlayerPoiseFill>,
    ),
>;
type HudTextDisjointQuery<'w, 's, M, E1> = Query<'w, 's, &'static mut Text, (With<M>, Without<E1>)>;

/// Bundled mutable queries for [`update_player_hud_bars`].
#[derive(bevy::ecs::system::SystemParam)]
struct PlayerHudQueries<'w, 's> {
    hp_fill: PlayerBarNodeQuery<
        'w,
        's,
        PlayerHpFill,
        PlayerHpTrailing,
        PlayerStaminaFill,
        PlayerPoiseFill,
    >,
    hp_trail: PlayerBarNodeQuery<
        'w,
        's,
        PlayerHpTrailing,
        PlayerHpFill,
        PlayerStaminaFill,
        PlayerPoiseFill,
    >,
    stam_fill: PlayerStamBarQuery<'w, 's>,
    poise_fill: PlayerBarNodeQuery<
        'w,
        's,
        PlayerPoiseFill,
        PlayerHpFill,
        PlayerHpTrailing,
        PlayerStaminaFill,
    >,
    hp_text: HudTextDisjointQuery<'w, 's, PlayerHpText, FlaskCountText>,
    flask_count: HudTextDisjointQuery<'w, 's, FlaskCountText, PlayerHpText>,
}

/// Synchronizes player HP, trailing HP, numeric HP, stamina (tinted amber when exhausted),
/// poise micro-bar, and the Crimson Flask emblem counter — mutating UI nodes only on change.
fn update_player_hud_bars(
    player_q: Query<(&Health, &Stamina, &Poise, &HealingFlask), With<Player>>,
    mut cache: Local<PlayerHudCache>,
    mut ui: PlayerHudQueries,
) {
    let Ok((hp, stam, poise, flask)) = player_q.single() else {
        return;
    };

    let hp_pct = hp.ratio() * 100.0;
    if (!cache.initialized || (cache.hp_pct - hp_pct).abs() > 0.02)
        && let Ok(mut node) = ui.hp_fill.single_mut()
    {
        node.width = Val::Percent(hp_pct);
        cache.hp_pct = hp_pct;
    }

    let trail_pct = hp.trailing_ratio() * 100.0;
    if (!cache.initialized || (cache.trail_pct - trail_pct).abs() > 0.02)
        && let Ok(mut node) = ui.hp_trail.single_mut()
    {
        node.width = Val::Percent(trail_pct);
        cache.trail_pct = trail_pct;
    }

    let stam_pct = stam.ratio() * 100.0;
    let stam_width_changed = !cache.initialized || (cache.stam_pct - stam_pct).abs() > 0.02;
    let stam_exhaust_changed = cache.stam_exhausted != Some(stam.exhausted);
    if (stam_width_changed || stam_exhaust_changed)
        && let Ok((mut node, mut bg)) = ui.stam_fill.single_mut()
    {
        if stam_width_changed {
            node.width = Val::Percent(stam_pct);
            cache.stam_pct = stam_pct;
        }
        if stam_exhaust_changed {
            bg.0 = if stam.exhausted {
                Color::srgb(0.82, 0.56, 0.18)
            } else {
                Color::srgb(0.22, 0.68, 0.34)
            };
            cache.stam_exhausted = Some(stam.exhausted);
        }
    }

    let poise_pct = poise.ratio() * 100.0;
    if (!cache.initialized || (cache.poise_pct - poise_pct).abs() > 0.02)
        && let Ok(mut node) = ui.poise_fill.single_mut()
    {
        node.width = Val::Percent(poise_pct);
        cache.poise_pct = poise_pct;
    }

    let hp_cur_ceil = hp.current.ceil() as i32;
    let hp_max = hp.max.round() as i32;
    if (!cache.initialized || cache.hp_cur_ceil != hp_cur_ceil || cache.hp_max != hp_max)
        && let Ok(mut text) = ui.hp_text.single_mut()
    {
        text.0 = format!("{hp_cur_ceil} / {hp_max}");
        cache.hp_cur_ceil = hp_cur_ceil;
        cache.hp_max = hp_max;
    }

    if cache.flask_charges != Some(flask.charges)
        && let Ok(mut text) = ui.flask_count.single_mut()
    {
        text.0 = format!("{}", flask.charges);
        cache.flask_charges = Some(flask.charges);
    }

    cache.initialized = true;
}

/// Visual state cache for [`update_flask_badge_feedback`] to prevent per-frame UI writes.
#[derive(Default)]
struct FlaskBadgeVisualState {
    last_empty: Option<bool>,
    flash_remaining_s: f32,
    was_flashing: bool,
}

type FlaskBadgeContainerQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut BackgroundGradient, &'static mut BorderColor),
    With<FlaskEmblemBadge>,
>;

/// Bundled visual UI queries for [`update_flask_badge_feedback`].
#[derive(bevy::ecs::system::SystemParam)]
struct FlaskFeedbackQueries<'w, 's> {
    badge: FlaskBadgeContainerQuery<'w, 's>,
    icon: Query<'w, 's, &'static mut ImageNode, With<FlaskIconImage>>,
    count_col: Query<'w, 's, &'static mut TextColor, With<FlaskCountText>>,
}

/// Dims/desaturates the center HUD Estus Flask slot and swaps to the empty flask texture when
/// `charges == 0`, and triggers a brief crimson-amber flash on [`HealEmptyMessage`].
fn update_flask_badge_feedback(
    time: Res<Time>,
    icons: Option<Res<HudEquipmentIcons>>,
    mut empty_reader: MessageReader<HealEmptyMessage>,
    player_q: Query<&HealingFlask, With<Player>>,
    mut state: Local<FlaskBadgeVisualState>,
    mut ui: FlaskFeedbackQueries,
) {
    let Ok(flask) = player_q.single() else {
        return;
    };

    if empty_reader.read().count() > 0 {
        state.flash_remaining_s = 0.34;
    } else if state.flash_remaining_s > 0.0 {
        state.flash_remaining_s = (state.flash_remaining_s - time.delta_secs()).max(0.0);
    }

    let is_empty = flask.charges == 0;
    let is_flashing = state.flash_remaining_s > 0.0;
    if state.last_empty == Some(is_empty) && state.was_flashing == is_flashing && !is_flashing {
        return;
    }

    let (top_bg, bot_bg, border_col, count_col, icon_tint) = if is_flashing {
        let pulse = (state.flash_remaining_s / 0.34).clamp(0.0, 1.0);
        (
            Color::srgba(0.28 + 0.24 * pulse, 0.09 + 0.06 * pulse, 0.08, 0.94),
            Color::srgba(0.14 + 0.12 * pulse, 0.06, 0.06, 0.96),
            Color::srgba(0.95, 0.38 + 0.18 * pulse, 0.24, 0.95),
            Color::srgb(0.96, 0.56, 0.44),
            Color::srgb(
                1.0,
                0.62 + 0.20 * (1.0 - pulse),
                0.56 + 0.20 * (1.0 - pulse),
            ),
        )
    } else if is_empty {
        (
            Color::srgba(0.11, 0.115, 0.13, 0.88),
            Color::srgba(0.065, 0.07, 0.08, 0.92),
            Color::srgba(0.40, 0.39, 0.38, 0.42),
            Color::srgb(0.46, 0.45, 0.44),
            Color::srgba(0.76, 0.76, 0.78, 0.82),
        )
    } else {
        (
            Color::srgba(0.24, 0.17, 0.08, 0.92),
            Color::srgba(0.08, 0.065, 0.055, 0.96),
            Color::srgba(0.92, 0.76, 0.38, 0.86),
            Color::srgb(1.0, 0.90, 0.56),
            Color::WHITE,
        )
    };

    if let Ok((mut grad, mut border)) = ui.badge.single_mut() {
        *grad = BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
            ColorStop::auto(top_bg),
            ColorStop::auto(bot_bg),
        ]))]);
        *border = BorderColor::all(border_col);
    }
    if let Ok(mut img) = ui.icon.single_mut() {
        if let Some(ref icons) = icons {
            let target_handle = if is_empty {
                &icons.prayer_empty
            } else {
                &icons.prayer_filled
            };
            if img.image != *target_handle {
                img.image = target_handle.clone();
            }
        }
        if img.color != icon_tint {
            img.color = icon_tint;
        }
    }
    if let Ok(mut col) = ui.count_col.single_mut() {
        col.0 = count_col;
    }

    state.last_empty = Some(is_empty);
    state.was_flashing = is_flashing;
}

/// Runtime fade state for the understated HUD Prayer caption overlay.
#[derive(Default)]
struct PrayerCaptionVisualState {
    active: bool,
    elapsed_s: f32,
    duration_s: f32,
}

type PrayerCaptionBoxQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Visibility,
        &'static mut BackgroundColor,
        &'static mut BorderColor,
    ),
    With<PrayerCaptionBox>,
>;

/// Softly fades in the chosen Paladin prayer line above the bottom HUD bar when praying and
/// fades it out smoothly after completion (never obstructing combat or overlapping the boss bar).
fn update_prayer_caption(
    time: Res<Time>,
    cutscene: Option<Res<BossCutsceneState>>,
    mut prayer_reader: MessageReader<PrayerSpokenMessage>,
    player_q: Query<&ActionState, With<Player>>,
    mut state: Local<PrayerCaptionVisualState>,
    mut box_q: PrayerCaptionBoxQuery,
    mut text_q: Query<(&mut Text, &mut TextColor), With<PrayerCaptionText>>,
) {
    let mut newly_spoken: Option<&'static str> = None;
    for ev in prayer_reader.read() {
        newly_spoken = Some(ev.text);
    }

    let hidden_by_state = cutscene.as_deref().is_some_and(|c| c.active)
        || player_q.single().is_ok_and(|s| s.is_dead());

    if hidden_by_state {
        state.active = false;
        if let Ok((mut vis, _, _)) = box_q.single_mut()
            && *vis != Visibility::Hidden
        {
            *vis = Visibility::Hidden;
        }
        return;
    }

    if let Some(line) = newly_spoken {
        state.active = true;
        state.elapsed_s = 0.0;
        state.duration_s = 2.15;
        if let Ok((mut text, _)) = text_q.single_mut() {
            text.0 = format!("\"{line}\"");
        }
    }

    if !state.active {
        return;
    }

    state.elapsed_s += time.delta_secs();
    let fade_in = (state.elapsed_s / 0.18).clamp(0.0, 1.0);
    let fade_out = if state.elapsed_s > state.duration_s - 0.55 {
        ((state.duration_s - state.elapsed_s) / 0.55).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let alpha = (fade_in * fade_out).clamp(0.0, 1.0);

    if state.elapsed_s >= state.duration_s || alpha <= 0.001 {
        state.active = false;
        if let Ok((mut vis, _, _)) = box_q.single_mut()
            && *vis != Visibility::Hidden
        {
            *vis = Visibility::Hidden;
        }
        return;
    }

    if let Ok((mut vis, mut bg, mut border)) = box_q.single_mut() {
        if *vis != Visibility::Visible {
            *vis = Visibility::Visible;
        }
        bg.0 = Color::srgba(0.03, 0.03, 0.045, 0.54 * alpha);
        *border = BorderColor::all(Color::srgba(0.86, 0.74, 0.42, 0.34 * alpha));
    }
    if let Ok((_, mut col)) = text_q.single_mut() {
        col.0 = Color::srgba(0.98, 0.92, 0.76, 0.95 * alpha);
    }
}

type BossBarNodeQuery<'w, 's, M, E1, E2> =
    Query<'w, 's, &'static mut Node, (With<M>, Without<E1>, Without<E2>)>;

/// Bundled mutable queries for [`update_boss_hud_bars`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct BossHudQueries<'w, 's> {
    hp_fill: BossBarNodeQuery<'w, 's, BossHpFill, BossHpTrailing, BossPoiseFill>,
    hp_trail: BossBarNodeQuery<'w, 's, BossHpTrailing, BossHpFill, BossPoiseFill>,
    poise_fill: BossBarNodeQuery<'w, 's, BossPoiseFill, BossHpFill, BossHpTrailing>,
    hp_text: Query<'w, 's, &'static mut Text, (With<BossHpText>, Without<BossPhaseBadgeText>)>,
    phase_badge: Query<
        'w,
        's,
        (
            &'static mut Visibility,
            &'static mut BackgroundColor,
            &'static mut BorderColor,
        ),
        With<BossPhaseBadge>,
    >,
    phase_badge_text:
        Query<'w, 's, &'static mut Text, (With<BossPhaseBadgeText>, Without<BossHpText>)>,
}

/// Synchronizes Vaelor's HP, trailing HP, numeric HP, poise bar, and Phase 2 badge visibility.
pub fn update_boss_hud_bars(
    boss_q: Query<(&BossVaelor, &Health, &Poise), With<BossVaelor>>,
    cutscene: Option<Res<BossCutsceneState>>,
    mut cache: Local<BossHudCache>,
    mut ui: BossHudQueries,
) {
    let Ok((boss, hp, poise)) = boss_q.single() else {
        return;
    };

    let hp_pct = hp.ratio() * 100.0;
    if (!cache.initialized || (cache.hp_pct - hp_pct).abs() > 0.02)
        && let Ok(mut node) = ui.hp_fill.single_mut()
    {
        node.width = Val::Percent(hp_pct);
        cache.hp_pct = hp_pct;
    }

    let trail_pct = hp.trailing_ratio() * 100.0;
    if (!cache.initialized || (cache.trail_pct - trail_pct).abs() > 0.02)
        && let Ok(mut node) = ui.hp_trail.single_mut()
    {
        node.width = Val::Percent(trail_pct);
        cache.trail_pct = trail_pct;
    }

    let poise_pct = poise.ratio() * 100.0;
    if (!cache.initialized || (cache.poise_pct - poise_pct).abs() > 0.02)
        && let Ok(mut node) = ui.poise_fill.single_mut()
    {
        node.width = Val::Percent(poise_pct);
        cache.poise_pct = poise_pct;
    }

    let hp_cur_ceil = hp.current.ceil() as i32;
    let hp_max = hp.max.round() as i32;
    if (!cache.initialized || cache.hp_cur_ceil != hp_cur_ceil || cache.hp_max != hp_max)
        && let Ok(mut text) = ui.hp_text.single_mut()
    {
        text.0 = format!("{hp_cur_ceil} / {hp_max}");
        cache.hp_cur_ceil = hp_cur_ceil;
        cache.hp_max = hp_max;
    }

    // Badge visibility is re-evaluated every frame: it must never use `Visibility::Visible`
    // (which would override the hidden `GameplayHudRoot` parent during the cutscene).
    let cutscene_active = cutscene.as_deref().is_some_and(|c| c.active);
    if let Ok((mut vis, _, _)) = ui.phase_badge.single_mut() {
        let next = if cutscene_active || boss.phase < 2 {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *vis != next {
            *vis = next;
        }
    }

    if cache.phase != Some(boss.phase)
        && let Ok((_, mut bg, mut border)) = ui.phase_badge.single_mut()
    {
        if boss.phase >= 3 {
            bg.0 = Color::srgba(0.56, 0.08, 0.03, 0.94);
            *border = BorderColor::all(Color::srgb(1.0, 0.42, 0.12));
            if let Ok(mut text) = ui.phase_badge_text.single_mut() {
                text.0 = "PHASE III · ASHBOUND FURY".to_string();
            }
        } else if boss.phase == 2 {
            bg.0 = Color::srgba(0.42, 0.12, 0.04, 0.90);
            *border = BorderColor::all(Color::srgb(1.0, 0.56, 0.20));
            if let Ok(mut text) = ui.phase_badge_text.single_mut() {
                text.0 = "PHASE II · EMBER AWAKENED".to_string();
            }
        }
        cache.phase = Some(boss.phase);
    }

    cache.initialized = true;
}

/// Projects the locked target's chest position into viewport coordinates for the lock-on reticle.
fn update_lock_on_reticle(
    cutscene: Option<Res<BossCutsceneState>>,
    basis: Res<CameraBasis>,
    cam_q: Query<(&Camera, &GlobalTransform), With<CameraRig>>,
    targets: Query<(&GlobalTransform, &LockOnTarget, &EnemyBody)>,
    mut reticle_q: Query<(&mut Node, &mut Visibility), With<LockOnReticleNode>>,
) {
    let Ok((mut node, mut vis)) = reticle_q.single_mut() else {
        return;
    };
    if cutscene.as_deref().is_some_and(|c| c.active) {
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
        return;
    }
    let Ok((camera, cam_gtf)) = cam_q.single() else {
        return;
    };

    if let Some(target_e) = basis.locked_target
        && let Ok((target_gtf, lock, body)) = targets.get(target_e)
    {
        let world_pos = target_gtf.translation() + Vec3::Y * (lock.lock_height - body.center_y);
        if let Ok(screen_pos) = camera.world_to_viewport(cam_gtf, world_pos) {
            let next_left = Val::Px(screen_pos.x - 11.0);
            let next_top = Val::Px(screen_pos.y - 11.0);
            if node.left != next_left {
                node.left = next_left;
            }
            if node.top != next_top {
                node.top = next_top;
            }
            if *vis != Visibility::Visible {
                *vis = Visibility::Visible;
            }
            return;
        }
    }

    if *vis != Visibility::Hidden {
        *vis = Visibility::Hidden;
    }
}

type EnemyRiposteQuery<'w, 's> =
    Query<'w, 's, (&'static Transform, &'static ActionState), (With<EnemyBody>, Without<Player>)>;

/// Bundled prompt UI queries for [`update_riposte_prompt`].
#[derive(bevy::ecs::system::SystemParam)]
struct RipostePromptUi<'w, 's> {
    cutscene: Option<Res<'w, BossCutsceneState>>,
    vis: Query<'w, 's, &'static mut Visibility, With<RipostePromptNode>>,
    text: Query<'w, 's, &'static mut Text, With<RipostePromptText>>,
}

/// Shows the riposte prompt whenever the player is idle inside a staggered enemy's frontal cone.
fn update_riposte_prompt(
    cfg: Res<CombatConfig>,
    input: Res<PlayerInputState>,
    keybinds: Res<KeyBindings>,
    player_q: Query<(&Transform, &ActionState), With<Player>>,
    enemies_q: EnemyRiposteQuery,
    mut prompt_ui: RipostePromptUi,
    mut last_device: Local<Option<InputDevice>>,
) {
    let Ok(mut vis) = prompt_ui.vis.single_mut() else {
        return;
    };
    if prompt_ui.cutscene.as_deref().is_some_and(|c| c.active) {
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
        return;
    }
    let Ok((p_tf, p_state)) = player_q.single() else {
        return;
    };

    let show = matches!(*p_state, ActionState::Locomotion)
        && enemies_q.iter().any(|(tf, state)| {
            matches!(
                *state,
                ActionState::Staggered {
                    riposte_vulnerable: true,
                    ..
                }
            ) && can_riposte_target(
                p_tf.translation,
                tf.translation,
                tf.forward().as_vec3(),
                &cfg,
            )
        });

    let next_vis = if show {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    if *vis != next_vis {
        *vis = next_vis;
    }

    if show
        && (*last_device != Some(input.active_device) || keybinds.is_changed())
        && let Ok(mut text) = prompt_ui.text.single_mut()
    {
        let next = match input.active_device {
            InputDevice::KeyboardMouse => {
                format!("[{}]  RIPOSTE", keybinds.label(BindableAction::LightAttack))
            }
            InputDevice::Gamepad => "[RB]  RIPOSTE".to_string(),
        };
        if text.0 != next {
            text.0 = next;
        }
        *last_device = Some(input.active_device);
    }
}

/// Updates the bottom-right controls legend only when input device or keybinds actually change.
fn update_controls_legend(
    input: Res<PlayerInputState>,
    keybinds: Res<KeyBindings>,
    mut last_device: Local<Option<InputDevice>>,
    mut text_q: Query<&mut Text, With<ControlsLegendText>>,
) {
    if *last_device == Some(input.active_device) && !keybinds.is_changed() {
        return;
    }
    let Ok(mut text) = text_q.single_mut() else {
        return;
    };
    let next = match input.active_device {
        InputDevice::KeyboardMouse => format!(
            "{} Move | {} Light | {} Heavy | {} Roll | {} Sprint | {} Parry | {} Lock | {} Pray | Esc Settings | {}/{} Debug",
            keybinds.movement_summary(),
            keybinds.label(BindableAction::LightAttack),
            keybinds.label(BindableAction::HeavyAttack),
            keybinds.label(BindableAction::DodgeRoll),
            keybinds.label(BindableAction::Sprint),
            keybinds.label(BindableAction::Parry),
            keybinds.label(BindableAction::LockOn),
            keybinds.label(BindableAction::Heal),
            keybinds.label(BindableAction::DebugOverlay),
            keybinds.label(BindableAction::DebugFeed),
        ),
        InputDevice::Gamepad => {
            "LStick Move | RB Light | RT Heavy | B Roll/Sprint | LT Parry | R3 Lock | X Pray | Esc Settings | Select Debug".to_string()
        }
    };
    if text.0 != next {
        text.0 = next;
    }
    *last_device = Some(input.active_device);
}

/// Seconds the victory banner stays up before giving the view back to the player.
const VICTORY_BANNER_S: f32 = 6.0;

/// Outcome banner display state cached to prevent redundant text/visibility writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum OutcomeBannerState {
    #[default]
    Hidden,
    PlayerDead,
    BossDead,
}

type OutcomeTitleQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Text, &'static mut TextColor),
    (With<OutcomeBannerTitle>, Without<OutcomeBannerSubtitle>),
>;

type OutcomeSubQuery<'w, 's> =
    Query<'w, 's, &'static mut Text, (With<OutcomeBannerSubtitle>, Without<OutcomeBannerTitle>)>;

/// Bundled UI queries for [`update_outcome_banner`].
#[derive(bevy::ecs::system::SystemParam)]
struct OutcomeBannerUi<'w, 's> {
    overlay: Query<'w, 's, &'static mut Visibility, With<OutcomeBannerOverlay>>,
    title: OutcomeTitleQuery<'w, 's>,
    subtitle: OutcomeSubQuery<'w, 's>,
}

/// Displays the defeat banner until the player respawns, or the victory banner for a few seconds.
fn update_outcome_banner(
    cutscene: Option<Res<BossCutsceneState>>,
    input: Res<PlayerInputState>,
    keybinds: Res<KeyBindings>,
    player_q: Query<&ActionState, With<Player>>,
    boss_q: Query<&ActionState, With<BossVaelor>>,
    mut banner_ui: OutcomeBannerUi,
    mut cache: Local<(OutcomeBannerState, Option<InputDevice>)>,
) {
    let Ok(mut vis) = banner_ui.overlay.single_mut() else {
        return;
    };
    if cutscene.as_deref().is_some_and(|c| c.active) {
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
        cache.0 = OutcomeBannerState::Hidden;
        return;
    }
    let (Ok(p_state), Ok(b_state)) = (player_q.single(), boss_q.single()) else {
        return;
    };

    let next_state = if p_state.is_dead() {
        OutcomeBannerState::PlayerDead
    } else if matches!(b_state, ActionState::Dead { elapsed } if *elapsed < VICTORY_BANNER_S) {
        OutcomeBannerState::BossDead
    } else {
        OutcomeBannerState::Hidden
    };

    let device_or_binds_changed = cache.1 != Some(input.active_device) || keybinds.is_changed();
    if cache.0 == next_state
        && (next_state == OutcomeBannerState::Hidden || !device_or_binds_changed)
    {
        return;
    }

    match next_state {
        OutcomeBannerState::PlayerDead | OutcomeBannerState::BossDead => {
            if *vis != Visibility::Visible {
                *vis = Visibility::Visible;
            }
            if cache.0 != next_state
                && let Ok((mut t, mut c)) = banner_ui.title.single_mut()
            {
                if next_state == OutcomeBannerState::PlayerDead {
                    t.0 = "YOU DIED".to_string();
                    c.0 = Color::srgb(0.84, 0.12, 0.14);
                } else {
                    t.0 = "HEIR OF ASH FELLED".to_string();
                    c.0 = Color::srgb(0.96, 0.80, 0.36);
                }
            }
            if let Ok(mut s) = banner_ui.subtitle.single_mut() {
                let rematch_hint = match (next_state, input.active_device) {
                    (OutcomeBannerState::PlayerDead, InputDevice::KeyboardMouse) => {
                        format!("Press {} to Rise Again", keybinds.rematch_prompt())
                    }
                    (OutcomeBannerState::PlayerDead, InputDevice::Gamepad) => {
                        "Press [A] or [Start] to Rise Again".to_string()
                    }
                    (_, InputDevice::KeyboardMouse) => format!(
                        "The way north is open. Press [{}] in the arena for a Rematch",
                        keybinds.label(BindableAction::Rematch)
                    ),
                    (_, InputDevice::Gamepad) => {
                        "The way north is open. Press [A] or [Start] in the arena for a Rematch"
                            .to_string()
                    }
                };
                if s.0 != rematch_hint {
                    s.0 = rematch_hint;
                }
            }
            cache.1 = Some(input.active_device);
        }
        OutcomeBannerState::Hidden => {
            if *vis != Visibility::Hidden {
                *vis = Visibility::Hidden;
            }
        }
    }
    cache.0 = next_state;
}

type LetterboxTopQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut Visibility),
    (
        With<CutsceneLetterboxTop>,
        Without<CutsceneLetterboxBottom>,
        Without<CutsceneSubtitleBox>,
    ),
>;
type LetterboxBottomQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Node, &'static mut Visibility),
    (
        With<CutsceneLetterboxBottom>,
        Without<CutsceneLetterboxTop>,
        Without<CutsceneSubtitleBox>,
    ),
>;
type SubtitleBoxQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut Visibility, &'static mut BackgroundColor),
    (
        With<CutsceneSubtitleBox>,
        Without<CutsceneLetterboxTop>,
        Without<CutsceneLetterboxBottom>,
    ),
>;

/// Keeps letterbox bars and subtitle box hidden during Vaelor's Phase 3 cutscene so the screen
/// remains a 100% unobstructed full-screen cinema frame with zero UI nodes visible.
fn update_cutscene_cinematic_ui(
    mut top_q: LetterboxTopQuery,
    mut bot_q: LetterboxBottomQuery,
    mut sub_q: SubtitleBoxQuery,
    mut hidden_once: Local<bool>,
) {
    if *hidden_once {
        return;
    }
    if let Ok((mut node, mut vis)) = top_q.single_mut() {
        if node.height != Val::Px(0.0) {
            node.height = Val::Px(0.0);
        }
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
    if let Ok((mut node, mut vis)) = bot_q.single_mut() {
        if node.height != Val::Px(0.0) {
            node.height = Val::Px(0.0);
        }
        if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
    if let Ok((mut vis, _)) = sub_q.single_mut()
        && *vis != Visibility::Hidden
    {
        *vis = Visibility::Hidden;
    }
    *hidden_once = true;
}

/// Hides 100% of persistent [`GameplayHudRoot`] nodes while [`BossCutsceneState::active`] is
/// `true` and restores them immediately when the cutscene finishes or on rematch.
/// Vaelor's bar additionally stays hidden unless the fight is on.
pub fn sync_cutscene_hud_visibility(
    cutscene: Option<Res<BossCutsceneState>>,
    encounter: Option<Res<BossEncounter>>,
    mut roots_q: Query<(&mut Visibility, Has<BossHealthHud>), With<GameplayHudRoot>>,
) {
    let cinematic = cutscene.as_deref().is_some_and(|c| c.active);
    let fighting = encounter.is_none_or(|e| *e == BossEncounter::Active);
    for (mut vis, is_boss_bar) in &mut roots_q {
        let target = if cinematic || (is_boss_bar && !fighting) {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        vis.set_if_neq(target);
    }
}

/// Computes non-overlapping `(left_px, width_px, bottom_px)` for [`BossHealthHud`] given viewport
/// logical width and `hud_ui_scale`, guaranteeing clean separation from the 3× [`EquipmentHudCluster`]
/// and bottom-left [`ControlsLegend`] across `1280×720` through `3840×2160`.
pub fn compute_boss_hud_layout(viewport_width: f32, hud_scale: f32) -> (f32, f32, f32) {
    let s = clamp_hud_ui_scale(hud_scale);
    let bottom_px = 14.0 + 34.0 * s;
    let cluster_right_margin = 24.0;
    let cluster_base_width = 608.0;
    let cluster_left_edge = viewport_width - cluster_right_margin - cluster_base_width * s;
    let side_margin = 24.0;
    let gap_between = 20.0;

    let avail_visual_w = (cluster_left_edge - gap_between - side_margin).max(260.0);
    let ideal_base_w = (viewport_width * 0.42).clamp(440.0, 740.0);
    let boss_w = ideal_base_w.min((avail_visual_w / s).max(260.0));

    let centered_left = (viewport_width - boss_w) * 0.5;
    let max_left = (cluster_left_edge - gap_between) - boss_w * 0.5 * (1.0 + s);
    let min_left = side_margin - boss_w * 0.5 * (1.0 - s);
    let boss_left = centered_left.min(max_left).max(min_left);

    (boss_left, boss_w, bottom_px)
}

type BossHudNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<BossHealthHud>,
        Without<EquipmentHudCluster>,
        Without<RipostePromptNode>,
        Without<PrayerCaptionBox>,
    ),
>;
type EquipClusterNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<EquipmentHudCluster>,
        Without<BossHealthHud>,
        Without<RipostePromptNode>,
        Without<PrayerCaptionBox>,
    ),
>;
type RiposteNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<RipostePromptNode>,
        Without<BossHealthHud>,
        Without<EquipmentHudCluster>,
        Without<PrayerCaptionBox>,
    ),
>;
type PrayerCaptionNodeQuery<'w, 's> = Query<
    'w,
    's,
    &'static mut Node,
    (
        With<PrayerCaptionBox>,
        Without<BossHealthHud>,
        Without<EquipmentHudCluster>,
        Without<RipostePromptNode>,
    ),
>;

/// Applies [`SettingsMenuState::hud_ui_scale`] exclusively to all non-settings [`HudScaledRoot`]
/// elements (never touching the Settings Menu) and keeps `BossHealthHud` clear of the 3×
/// `EquipmentHudCluster` and `ControlsLegend` across all resolutions.
#[allow(clippy::too_many_arguments)]
pub fn sync_hud_ui_scale_and_layout(
    menu: Option<Res<SettingsMenuState>>,
    window_q: Query<&Window, With<PrimaryWindow>>,
    mut scaled_q: Query<(&HudScaledRoot, &mut UiTransform)>,
    mut boss_node_q: BossHudNodeQuery,
    mut equip_node_q: EquipClusterNodeQuery,
    mut riposte_node_q: RiposteNodeQuery,
    mut prayer_node_q: PrayerCaptionNodeQuery,
    mut last_state: Local<Option<(f32, f32)>>,
) {
    let hud_scale = menu
        .as_deref()
        .map(|m| clamp_hud_ui_scale(m.hud_ui_scale))
        .unwrap_or(1.0);
    let win_w = window_q.single().map(|w| w.width()).unwrap_or(1280.0);

    if let Some((prev_s, prev_w)) = *last_state
        && (prev_s - hud_scale).abs() < 1e-4
        && (prev_w - win_w).abs() < 0.5
    {
        return;
    }

    for (root, mut ui_tf) in &mut scaled_q {
        let next = hud_scale_ui_transform(hud_scale, root.anchor);
        if *ui_tf != next {
            *ui_tf = next;
        }
    }

    let (boss_left, boss_w, bottom_px) = compute_boss_hud_layout(win_w, hud_scale);
    if let Ok(mut node) = boss_node_q.single_mut() {
        let next_left = Val::Px(boss_left);
        let next_w = Val::Px(boss_w);
        let next_bot = Val::Px(bottom_px);
        if node.left != next_left {
            node.left = next_left;
        }
        if node.width != next_w {
            node.width = next_w;
        }
        if node.bottom != next_bot {
            node.bottom = next_bot;
        }
    }
    if let Ok(mut node) = equip_node_q.single_mut() {
        let next_bot = Val::Px(bottom_px);
        if node.bottom != next_bot {
            node.bottom = next_bot;
        }
    }
    if let Ok(mut node) = riposte_node_q.single_mut() {
        let next_bot = Val::Px(bottom_px + 104.0 * hud_scale);
        if node.bottom != next_bot {
            node.bottom = next_bot;
        }
    }
    if let Ok(mut node) = prayer_node_q.single_mut() {
        let next_left = Val::Px(boss_left);
        let next_w = Val::Px(boss_w);
        let next_bot = Val::Px(bottom_px + 122.0 * hud_scale);
        if node.left != next_left {
            node.left = next_left;
        }
        if node.width != next_w {
            node.width = next_w;
        }
        if node.bottom != next_bot {
            node.bottom = next_bot;
        }
    }

    *last_state = Some((hud_scale, win_w));
}
