use bevy::picking::Pickable;
use bevy::prelude::*;

use crate::audio::AudioSettings;
use crate::input::{BindableAction, KeyBindings};
use crate::render::{Fsr3QualityMode, Fsr3Supported};

use super::dropdown::{spawn_dropdown, spawn_dropdown_backdrop};
use super::state::{
    DisplayModeChoice, GraphicsQuality, RESOLUTION_PRESETS, SettingsAction, SettingsDropdown,
    SettingsMenuOverlay, SettingsMenuPanel, SettingsMenuState, SettingsModalScrollBody,
    SettingsNodeSlot, SettingsSection, SettingsSliderKind, SettingsTextSlot,
};
use super::systems::{
    on_settings_button_click, on_settings_button_out, on_settings_button_over, on_slider_drag,
    on_slider_drag_end, on_slider_drag_start, on_slider_pointer_press,
};

/// UI layers of the Settings menu. The FPS counter sits between the dimmed overlay and the panel,
/// so it stays readable while its settings are being changed and never covers the panel.
const OVERLAY_Z: i32 = 20;
pub(in crate::ui) const FPS_COUNTER_Z: i32 = 21;
const PANEL_Z: i32 = 22;
pub(super) const DROPDOWN_BACKDROP_Z: i32 = 23;
pub(super) const DROPDOWN_LIST_Z: i32 = 24;

/// Spawns the modern glassmorphic sectioned `Esc` Settings modal (Hub landing view + dedicated
/// Display, Graphics Quality, Audio, and Keybindings sub-pages).
pub(super) fn spawn_settings_menu(
    mut commands: Commands,
    fsr3_supported: Option<Res<Fsr3Supported>>,
    menu: Res<SettingsMenuState>,
    audio: Res<AudioSettings>,
    keybinds: Res<KeyBindings>,
) {
    let fsr3_available = fsr3_supported.is_some();
    let pill_bg = Color::srgba(0.11, 0.12, 0.15, 0.90);
    let pill_border = Color::srgba(0.46, 0.44, 0.42, 0.45);
    let section_label_col = Color::srgb(0.86, 0.75, 0.50);

    commands
        .spawn((
            Name::new("SettingsMenuOverlay"),
            SettingsMenuOverlay,
            GlobalZIndex(OVERLAY_Z),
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
            BackgroundColor(Color::srgba(0.02, 0.025, 0.035, 0.68)),
            Visibility::Hidden,
        ))
        .with_children(|root| {
            spawn_dropdown_backdrop(root);
            root.spawn((
                Name::new("SettingsMenuPanel"),
                SettingsMenuPanel,
                GlobalZIndex(PANEL_Z),
                UiTransform::IDENTITY,
                Node {
                    width: Val::Px(660.0),
                    padding: UiRect::all(Val::Px(20.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(10.0),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(14.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.06, 0.065, 0.085, 0.95)),
                BorderColor::all(Color::srgba(0.76, 0.64, 0.40, 0.65)),
                BoxShadow::new(
                    Color::srgba(0.0, 0.0, 0.0, 0.62),
                    Val::Px(0.0),
                    Val::Px(16.0),
                    Val::Px(4.0),
                    Val::Px(36.0),
                ),
            ))
            .with_children(|panel| {
                // Header row: title + live active summary badge
                panel
                    .spawn(Node {
                        width: Val::Percent(100.0),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    })
                    .with_children(|hdr| {
                        hdr.spawn((
                            Text::new("SETTINGS"),
                            TextFont::from_font_size(24.0),
                            TextColor(Color::srgb(0.96, 0.91, 0.80)),
                            Pickable::IGNORE,
                        ));
                        hdr.spawn((
                            Node {
                                padding: UiRect::axes(Val::Px(11.0), Val::Px(5.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(99.0)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.14, 0.13, 0.11, 0.90)),
                            BorderColor::all(Color::srgba(0.76, 0.64, 0.40, 0.45)),
                            Pickable::IGNORE,
                        ))
                        .with_children(|pill| {
                            pill.spawn((
                                SettingsTextSlot::StatusBadge,
                                Text::new("HIGH  ·  1280 × 720  ·  VSync On"),
                                TextFont::from_font_size(11.5),
                                TextColor(Color::srgb(0.88, 0.82, 0.68)),
                                Pickable::IGNORE,
                            ));
                        });
                    });

                // Hairline gold gradient divider
                panel.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(1.0),
                        margin: UiRect::vertical(Val::Px(1.0)),
                        ..default()
                    },
                    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_right(vec![
                        ColorStop::auto(Color::srgba(0.76, 0.64, 0.40, 0.55)),
                        ColorStop::auto(Color::srgba(0.76, 0.64, 0.40, 0.05)),
                    ]))]),
                    Pickable::IGNORE,
                ));

                // Sub-page navigation header (`← BACK` + active section title; hidden on Hub)
                panel
                    .spawn((
                        Name::new("SettingsSubpageHeader"),
                        SettingsNodeSlot::SubpageHeader,
                        Node {
                            width: Val::Percent(100.0),
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            display: Display::None,
                            ..default()
                        },
                    ))
                    .with_children(|nav| {
                        nav.spawn((
                            Name::new("SettingsBackBtn"),
                            SettingsAction::BackToHub,
                            Node {
                                padding: UiRect::axes(Val::Px(14.0), Val::Px(7.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new("← BACK"),
                                TextFont::from_font_size(12.5),
                                TextColor(Color::srgb(0.95, 0.90, 0.78)),
                                Pickable::IGNORE,
                            ));
                        });

                        nav.spawn((
                            SettingsTextSlot::SubpageTitle,
                            Text::new("DISPLAY"),
                            TextFont::from_font_size(16.0),
                            TextColor(section_label_col),
                            Pickable::IGNORE,
                        ));
                    });

                // Scrollable inner section body so scaling the modal up to 175% never clips
                // controls off-screen or hides sliders on 720p viewports.
                panel
                    .spawn((
                        Name::new("SettingsModalScrollBody"),
                        SettingsModalScrollBody,
                        Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            flex_shrink: 1.0,
                            min_height: Val::Px(0.0),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        },
                        ScrollPosition::default(),
                    ))
                    .with_children(|body| {
                        spawn_hub_section(body, pill_bg, pill_border);
                        spawn_display_section(body, &menu, pill_bg, pill_border, section_label_col);
                        spawn_graphics_section(
                            body,
                            fsr3_available,
                            &menu,
                            pill_bg,
                            pill_border,
                            section_label_col,
                        );
                        spawn_audio_section(body, &audio, pill_bg, pill_border, section_label_col);
                        spawn_keybinds_section(
                            body,
                            &keybinds,
                            pill_bg,
                            pill_border,
                            section_label_col,
                        );
                    });

                panel.spawn((
                    SettingsTextSlot::FooterHint,
                    Text::new("Select a settings section  ·  Esc: Resume Game"),
                    TextFont::from_font_size(11.0),
                    TextColor(Color::srgb(0.56, 0.58, 0.62)),
                    Pickable::IGNORE,
                ));
            });
        });
}

fn spawn_hub_section(panel: &mut ChildSpawnerCommands, pill_bg: Color, pill_border: Color) {
    panel
        .spawn((
            Name::new("SettingsHubContainer"),
            SettingsNodeSlot::HubContainer,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                display: Display::Flex,
                ..default()
            },
        ))
        .with_children(|hub| {
            for section in SettingsSection::SUBPAGES {
                hub.spawn((
                    Name::new(format!("SettingsHubCard_{}", section.title())),
                    SettingsAction::OpenSection(section),
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(16.0), Val::Px(13.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(10.0)),
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|card| {
                    card.spawn((
                        Node {
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(3.0),
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|left| {
                        left.spawn((
                            Text::new(section.title()),
                            TextFont::from_font_size(15.0),
                            TextColor(Color::srgb(0.96, 0.92, 0.84)),
                            Pickable::IGNORE,
                        ));
                        left.spawn((
                            Text::new(section.description()),
                            TextFont::from_font_size(11.5),
                            TextColor(Color::srgb(0.64, 0.66, 0.72)),
                            Pickable::IGNORE,
                        ));
                    });

                    card.spawn((
                        Node {
                            column_gap: Val::Px(12.0),
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        Pickable::IGNORE,
                    ))
                    .with_children(|right| {
                        right.spawn((
                            SettingsTextSlot::HubSummary(section),
                            Text::new(""),
                            TextFont::from_font_size(12.0),
                            TextColor(Color::srgb(0.88, 0.78, 0.52)),
                            Pickable::IGNORE,
                        ));
                        right.spawn((
                            Text::new("›"),
                            TextFont::from_font_size(20.0),
                            TextColor(Color::srgb(0.86, 0.75, 0.50)),
                            Pickable::IGNORE,
                        ));
                    });
                });
            }

            // Hub Footer Row: Resume Game | Reset All | Quit to Desktop
            hub.spawn(Node {
                width: Val::Percent(100.0),
                margin: UiRect::top(Val::Px(6.0)),
                column_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Name::new("ResumeGameBtn"),
                    SettingsAction::Resume,
                    Node {
                        flex_grow: 1.0,
                        padding: UiRect::axes(Val::Px(16.0), Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(9.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.24, 0.19, 0.11, 0.96)),
                    BorderColor::all(Color::srgb(0.86, 0.70, 0.36)),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("RESUME GAME   [Esc]"),
                        TextFont::from_font_size(14.0),
                        TextColor(Color::srgb(0.99, 0.94, 0.80)),
                        Pickable::IGNORE,
                    ));
                });

                row.spawn((
                    Name::new("ResetAllSettingsBtn"),
                    SettingsAction::ResetAllSettings,
                    Node {
                        width: Val::Px(140.0),
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(9.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("RESET ALL"),
                        TextFont::from_font_size(13.0),
                        TextColor(Color::srgb(0.92, 0.85, 0.72)),
                        Pickable::IGNORE,
                    ));
                });

                row.spawn((
                    Name::new("QuitGameBtn"),
                    SettingsAction::Quit,
                    Node {
                        width: Val::Px(150.0),
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(9.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.22, 0.08, 0.09, 0.94)),
                    BorderColor::all(Color::srgba(0.76, 0.28, 0.30, 0.75)),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("QUIT TO DESKTOP"),
                        TextFont::from_font_size(12.5),
                        TextColor(Color::srgb(0.96, 0.76, 0.76)),
                        Pickable::IGNORE,
                    ));
                });
            });
        });
}

fn spawn_display_section(
    panel: &mut ChildSpawnerCommands,
    menu: &SettingsMenuState,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    panel
        .spawn((
            Name::new("DisplaySettingsContainer"),
            SettingsNodeSlot::DisplayContainer,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(8.0),
                display: Display::None,
                ..default()
            },
        ))
        .with_children(|display| {
            // Resolution Presets
            display.spawn((
                Text::new("RESOLUTION"),
                TextFont::from_font_size(12.0),
                TextColor(section_label_col),
                Pickable::IGNORE,
            ));

            display
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(8.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|grid| {
                    let tags = ["720p", "900p", "1080p", "1440p", "4K"];
                    for (idx, &(_, _, label)) in RESOLUTION_PRESETS.iter().enumerate() {
                        let tag = tags.get(idx).copied().unwrap_or("");
                        grid.spawn((
                            Name::new(format!("ResolutionBtn_{idx}")),
                            SettingsAction::Resolution(idx),
                            Node {
                                width: Val::Px(198.0),
                                padding: UiRect::axes(Val::Px(11.0), Val::Px(7.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(label),
                                TextFont::from_font_size(12.5),
                                TextColor(Color::srgb(0.93, 0.92, 0.90)),
                                Pickable::IGNORE,
                            ));
                            btn.spawn((
                                Text::new(tag),
                                TextFont::from_font_size(10.5),
                                TextColor(Color::srgb(0.66, 0.64, 0.60)),
                                Pickable::IGNORE,
                            ));
                        });
                    }
                });

            // Window Mode & VSync side-by-side compact rows
            display.spawn((
                Text::new("WINDOW MODE"),
                TextFont::from_font_size(12.0),
                TextColor(section_label_col),
                Node {
                    margin: UiRect::top(Val::Px(2.0)),
                    ..default()
                },
                Pickable::IGNORE,
            ));

            display
                .spawn(Node {
                    width: Val::Percent(100.0),
                    column_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|row| {
                    for mode in [
                        DisplayModeChoice::Windowed,
                        DisplayModeChoice::BorderlessFullscreen,
                    ] {
                        row.spawn((
                            Name::new(format!("DisplayModeBtn_{}", mode.label())),
                            SettingsAction::SetDisplayMode(mode),
                            Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(mode.label()),
                                TextFont::from_font_size(13.0),
                                TextColor(Color::srgb(0.94, 0.92, 0.88)),
                                Pickable::IGNORE,
                            ));
                        });
                    }
                });

            // VSync
            display.spawn((
                Text::new("VSYNC"),
                TextFont::from_font_size(12.0),
                TextColor(section_label_col),
                Node {
                    margin: UiRect::top(Val::Px(2.0)),
                    ..default()
                },
                Pickable::IGNORE,
            ));

            display
                .spawn(Node {
                    width: Val::Percent(100.0),
                    column_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|row| {
                    for (enabled, label) in [(true, "VSync On"), (false, "VSync Off")] {
                        row.spawn((
                            Name::new(format!("VsyncBtn_{enabled}")),
                            SettingsAction::SetVsync(enabled),
                            Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(label),
                                TextFont::from_font_size(13.0),
                                TextColor(Color::srgb(0.94, 0.92, 0.88)),
                                Pickable::IGNORE,
                            ));
                        });
                    }
                });

            spawn_fps_counter_row(display, menu, pill_bg, pill_border, section_label_col);

            // Independent Live Scale Sliders: Settings Menu Scale & HUD / UI Scale
            spawn_scale_slider_row(
                display,
                "SETTINGS MENU SCALE",
                "75% - 175%",
                menu.settings_menu_scale_percent(),
                SettingsSliderKind::SettingsMenuScale.value_to_norm(menu.settings_menu_scale),
                SettingsSliderKind::SettingsMenuScale,
                SettingsAction::SettingsMenuScaleDelta(-5),
                SettingsAction::SettingsMenuScaleDelta(5),
                SettingsTextSlot::SettingsMenuScaleValue,
                SettingsNodeSlot::SettingsMenuScaleFillBar,
                SettingsNodeSlot::SettingsMenuScaleThumb,
                pill_bg,
                pill_border,
                section_label_col,
            );

            spawn_scale_slider_row(
                display,
                "HUD / UI SCALE",
                "60% - 160%",
                menu.hud_ui_scale_percent(),
                SettingsSliderKind::HudUiScale.value_to_norm(menu.hud_ui_scale),
                SettingsSliderKind::HudUiScale,
                SettingsAction::HudUiScaleDelta(-5),
                SettingsAction::HudUiScaleDelta(5),
                SettingsTextSlot::HudUiScaleValue,
                SettingsNodeSlot::HudUiScaleFillBar,
                SettingsNodeSlot::HudUiScaleThumb,
                pill_bg,
                pill_border,
                section_label_col,
            );

            display.spawn((
                Text::new("Drag sliders or use -/+  |  Settings Menu Scale & HUD Scale are fully independent"),
                TextFont::from_font_size(10.5),
                TextColor(Color::srgb(0.64, 0.66, 0.72)),
                Pickable::IGNORE,
            ));
        });
}

/// Spawns the FPS counter options: the on/off pair and the font size dropdown beside it.
fn spawn_fps_counter_row(
    parent: &mut ChildSpawnerCommands,
    menu: &SettingsMenuState,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    let column = || Node {
        flex_grow: 1.0,
        flex_basis: Val::Px(0.0),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px(8.0),
        ..default()
    };
    let heading = |text: &str| {
        (
            Text::new(text),
            TextFont::from_font_size(12.0),
            TextColor(section_label_col),
            Pickable::IGNORE,
        )
    };

    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            margin: UiRect::top(Val::Px(2.0)),
            column_gap: Val::Px(10.0),
            ..default()
        })
        .with_children(|row| {
            row.spawn(column()).with_children(|col| {
                col.spawn(heading("SHOW FPS"));
                col.spawn(Node {
                    column_gap: Val::Px(10.0),
                    ..default()
                })
                .with_children(|pair| {
                    for (show, label) in [(true, "On"), (false, "Off")] {
                        pair.spawn((
                            Name::new(format!("ShowFpsBtn_{show}")),
                            SettingsAction::SetShowFps(show),
                            Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(label),
                                TextFont::from_font_size(13.0),
                                TextColor(Color::srgb(0.94, 0.92, 0.88)),
                                Pickable::IGNORE,
                            ));
                        });
                    }
                });
            });

            row.spawn(column()).with_children(|col| {
                col.spawn(heading("FPS FONT SIZE"));
                spawn_dropdown(
                    col,
                    SettingsDropdown::FpsFontSize,
                    menu,
                    pill_bg,
                    pill_border,
                );
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_scale_slider_row(
    parent: &mut ChildSpawnerCommands,
    title: &str,
    range_hint: &str,
    initial_pct: u32,
    initial_norm: f32,
    slider_kind: SettingsSliderKind,
    dec_action: SettingsAction,
    inc_action: SettingsAction,
    value_slot: SettingsTextSlot,
    fill_slot: SettingsNodeSlot,
    thumb_slot: SettingsNodeSlot,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    let pct = (initial_norm.clamp(0.0, 1.0)) * 100.0;
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            margin: UiRect::top(Val::Px(3.0)),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(5.0),
            ..default()
        })
        .with_children(|col| {
            col.spawn(Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn(Node {
                    column_gap: Val::Px(8.0),
                    align_items: AlignItems::Baseline,
                    ..default()
                })
                .with_children(|left| {
                    left.spawn((
                        Text::new(title),
                        TextFont::from_font_size(12.0),
                        TextColor(section_label_col),
                        Pickable::IGNORE,
                    ));
                    left.spawn((
                        Text::new(range_hint),
                        TextFont::from_font_size(10.5),
                        TextColor(Color::srgb(0.56, 0.58, 0.64)),
                        Pickable::IGNORE,
                    ));
                });
                hdr.spawn((
                    value_slot,
                    Text::new(format!("{initial_pct}%")),
                    TextFont::from_font_size(13.0),
                    TextColor(Color::srgb(0.96, 0.92, 0.84)),
                    Pickable::IGNORE,
                ));
            });

            col.spawn(Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|row| {
                // Fine-step `-` button
                row.spawn((
                    Name::new(format!("SliderDecBtn_{title}")),
                    dec_action,
                    Node {
                        width: Val::Px(38.0),
                        padding: UiRect::axes(Val::Px(6.0), Val::Px(6.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(7.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("-"),
                        TextFont::from_font_size(14.0),
                        TextColor(Color::srgb(0.95, 0.92, 0.86)),
                        Pickable::IGNORE,
                    ));
                });

                // Interactive clickable + draggable slider track (generous 24px vertical hit target)
                row.spawn((
                    Name::new(format!("ScaleSliderTrack_{title}")),
                    slider_kind,
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(24.0),
                        justify_content: JustifyContent::FlexStart,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                ))
                .observe(on_slider_pointer_press)
                .observe(on_slider_drag_start)
                .observe(on_slider_drag)
                .observe(on_slider_drag_end)
                .with_children(|hit_area| {
                    // Visible recessed track groove
                    hit_area
                        .spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(10.0),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(5.0)),
                                overflow: Overflow::clip(),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.08, 0.085, 0.11, 0.95)),
                            BorderColor::all(Color::srgba(0.56, 0.48, 0.34, 0.62)),
                            Pickable::IGNORE,
                        ))
                        .with_children(|groove| {
                            groove.spawn((
                                fill_slot,
                                Node {
                                    width: Val::Percent(pct),
                                    height: Val::Percent(100.0),
                                    ..default()
                                },
                                BackgroundGradient(vec![Gradient::Linear(
                                    LinearGradient::to_right(vec![
                                        ColorStop::auto(Color::srgb(0.68, 0.48, 0.18)),
                                        ColorStop::auto(Color::srgb(0.96, 0.78, 0.36)),
                                    ]),
                                )]),
                                Pickable::IGNORE,
                            ));
                        });

                    // Draggable thumb handle positioned along the track
                    hit_area.spawn((
                        thumb_slot,
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Percent(pct),
                            top: Val::Px(3.0),
                            margin: UiRect::left(Val::Px(-9.0)),
                            width: Val::Px(18.0),
                            height: Val::Px(18.0),
                            border: UiRect::all(Val::Px(2.0)),
                            border_radius: BorderRadius::all(Val::Px(99.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.98, 0.86, 0.54)),
                        BorderColor::all(Color::srgb(0.20, 0.14, 0.06)),
                        BoxShadow::new(
                            Color::srgba(0.0, 0.0, 0.0, 0.55),
                            Val::Px(0.0),
                            Val::Px(2.0),
                            Val::Px(0.0),
                            Val::Px(6.0),
                        ),
                        Pickable::IGNORE,
                    ));
                });

                // Fine-step `+` button
                row.spawn((
                    Name::new(format!("SliderIncBtn_{title}")),
                    inc_action,
                    Node {
                        width: Val::Px(38.0),
                        padding: UiRect::axes(Val::Px(6.0), Val::Px(6.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(7.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("+"),
                        TextFont::from_font_size(14.0),
                        TextColor(Color::srgb(0.95, 0.92, 0.86)),
                        Pickable::IGNORE,
                    ));
                });
            });
        });
}

fn spawn_graphics_section(
    panel: &mut ChildSpawnerCommands,
    fsr3_available: bool,
    menu: &SettingsMenuState,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    panel
        .spawn((
            Name::new("GraphicsSettingsContainer"),
            SettingsNodeSlot::GraphicsContainer,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(10.0),
                display: Display::None,
                ..default()
            },
        ))
        .with_children(|gfx| {
            gfx.spawn((
                Text::new("QUALITY PRESET"),
                TextFont::from_font_size(12.0),
                TextColor(section_label_col),
                Pickable::IGNORE,
            ));

            gfx.spawn(Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(8.0),
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|row| {
                for quality in GraphicsQuality::ALL {
                    row.spawn((
                        Name::new(format!("GraphicsPresetBtn_{}", quality.label())),
                        SettingsAction::GraphicsPreset(quality),
                        Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            padding: UiRect::axes(Val::Px(10.0), Val::Px(10.0)),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(8.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(pill_bg),
                        BorderColor::all(pill_border),
                    ))
                    .observe(on_settings_button_over)
                    .observe(on_settings_button_out)
                    .observe(on_settings_button_click)
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new(quality.label()),
                            TextFont::from_font_size(13.5),
                            TextColor(Color::srgb(0.94, 0.92, 0.88)),
                            Pickable::IGNORE,
                        ));
                    });
                }
            });

            gfx.spawn((
                SettingsTextSlot::GraphicsDetail,
                Text::new(menu.graphics_quality.summary()),
                TextFont::from_font_size(11.5),
                TextColor(Color::srgb(0.68, 0.70, 0.75)),
                Pickable::IGNORE,
            ));

            gfx.spawn((
                Text::new("AMD FSR 3.1 UPSCALING"),
                TextFont::from_font_size(12.0),
                TextColor(section_label_col),
                Node {
                    margin: UiRect::top(Val::Px(6.0)),
                    ..default()
                },
                Pickable::IGNORE,
            ));

            if fsr3_available {
                gfx.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_wrap: FlexWrap::Wrap,
                    column_gap: Val::Px(6.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|row| {
                    let options: [(Option<Fsr3QualityMode>, &str); 6] = [
                        (None, "OFF"),
                        (
                            Some(Fsr3QualityMode::NativeAA),
                            Fsr3QualityMode::NativeAA.label(),
                        ),
                        (
                            Some(Fsr3QualityMode::Quality),
                            Fsr3QualityMode::Quality.label(),
                        ),
                        (
                            Some(Fsr3QualityMode::Balanced),
                            Fsr3QualityMode::Balanced.label(),
                        ),
                        (
                            Some(Fsr3QualityMode::Performance),
                            Fsr3QualityMode::Performance.label(),
                        ),
                        (
                            Some(Fsr3QualityMode::UltraPerformance),
                            Fsr3QualityMode::UltraPerformance.label(),
                        ),
                    ];
                    for (mode, label) in options {
                        row.spawn((
                            Name::new(format!("Fsr3ModeBtn_{label}")),
                            SettingsAction::SetFsr3Mode(mode),
                            Node {
                                flex_grow: 1.0,
                                min_width: Val::Px(94.0),
                                padding: UiRect::axes(Val::Px(8.0), Val::Px(9.0)),
                                border: UiRect::all(Val::Px(1.5)),
                                border_radius: BorderRadius::all(Val::Px(8.0)),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(label),
                                TextFont::from_font_size(12.0),
                                TextColor(Color::srgb(0.94, 0.92, 0.88)),
                                Pickable::IGNORE,
                            ));
                        });
                    }
                });
            } else {
                gfx.spawn((
                    Name::new("Fsr3UnavailablePill"),
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.09, 0.095, 0.115, 0.72)),
                    BorderColor::all(Color::srgba(0.38, 0.38, 0.42, 0.35)),
                    Pickable::IGNORE,
                ))
                .with_children(|pill| {
                    pill.spawn((
                        Text::new("FSR 3.1 Unavailable (Requires Vulkan + fsr3 feature)"),
                        TextFont::from_font_size(12.0),
                        TextColor(Color::srgb(0.62, 0.64, 0.69)),
                        Pickable::IGNORE,
                    ));
                });
            }

            gfx.spawn((
                SettingsTextSlot::Fsr3Detail,
                Text::new(menu.fsr3_detail_text(fsr3_available)),
                TextFont::from_font_size(11.5),
                TextColor(Color::srgb(0.68, 0.70, 0.75)),
                Pickable::IGNORE,
            ));
        });
}

fn spawn_audio_section(
    panel: &mut ChildSpawnerCommands,
    audio: &AudioSettings,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    panel
        .spawn((
            Name::new("AudioSettingsContainer"),
            SettingsNodeSlot::AudioContainer,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(12.0),
                display: Display::None,
                ..default()
            },
        ))
        .with_children(|aud| {
            // Master Volume row
            spawn_volume_slider_row(
                aud,
                "MASTER VOLUME",
                audio.master_percent(),
                SettingsAction::MasterVolumeDelta(-10),
                SettingsAction::MasterVolumeDelta(10),
                SettingsTextSlot::MasterVolumeValue,
                SettingsNodeSlot::MasterVolumeFillBar,
                pill_bg,
                pill_border,
                section_label_col,
            );

            // Combat SFX Volume row
            spawn_volume_slider_row(
                aud,
                "COMBAT SFX VOLUME",
                audio.sfx_percent(),
                SettingsAction::SfxVolumeDelta(-10),
                SettingsAction::SfxVolumeDelta(10),
                SettingsTextSlot::SfxVolumeValue,
                SettingsNodeSlot::SfxVolumeFillBar,
                pill_bg,
                pill_border,
                section_label_col,
            );

            // Mute toggle & Test Sound button
            aud.spawn(Node {
                width: Val::Percent(100.0),
                margin: UiRect::top(Val::Px(4.0)),
                column_gap: Val::Px(10.0),
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    Name::new("AudioMuteBtn"),
                    SettingsAction::ToggleMute,
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        SettingsTextSlot::MuteStatus,
                        Text::new(if audio.muted {
                            "MUTE AUDIO: ON"
                        } else {
                            "MUTE AUDIO: OFF"
                        }),
                        TextFont::from_font_size(13.0),
                        TextColor(Color::srgb(0.94, 0.92, 0.88)),
                        Pickable::IGNORE,
                    ));
                });

                row.spawn((
                    Name::new("AudioTestSoundBtn"),
                    SettingsAction::TestAudioSound,
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        padding: UiRect::axes(Val::Px(14.0), Val::Px(10.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.22, 0.18, 0.10, 0.94)),
                    BorderColor::all(Color::srgba(0.86, 0.70, 0.36, 0.82)),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("TEST SOUND"),
                        TextFont::from_font_size(13.0),
                        TextColor(Color::srgb(0.99, 0.93, 0.76)),
                        Pickable::IGNORE,
                    ));
                });
            });
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_volume_slider_row<V: Component, B: Component>(
    parent: &mut ChildSpawnerCommands,
    title: &str,
    initial_pct: u32,
    dec_action: SettingsAction,
    inc_action: SettingsAction,
    value_marker: V,
    bar_marker: B,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(6.0),
            ..default()
        })
        .with_children(|col| {
            col.spawn(Node {
                width: Val::Percent(100.0),
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new(title),
                    TextFont::from_font_size(12.0),
                    TextColor(section_label_col),
                    Pickable::IGNORE,
                ));
                hdr.spawn((
                    value_marker,
                    Text::new(format!("{initial_pct}%")),
                    TextFont::from_font_size(13.0),
                    TextColor(Color::srgb(0.95, 0.92, 0.86)),
                    Pickable::IGNORE,
                ));
            });

            col.spawn(Node {
                width: Val::Percent(100.0),
                column_gap: Val::Px(10.0),
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|row| {
                row.spawn((
                    dec_action,
                    Node {
                        width: Val::Px(46.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("-10%"),
                        TextFont::from_font_size(12.0),
                        TextColor(Color::srgb(0.94, 0.92, 0.88)),
                        Pickable::IGNORE,
                    ));
                });

                // Visual volume progress track
                row.spawn((
                    Node {
                        flex_grow: 1.0,
                        height: Val::Px(14.0),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(7.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.08, 0.085, 0.11, 0.95)),
                    BorderColor::all(Color::srgba(0.56, 0.48, 0.34, 0.55)),
                    Pickable::IGNORE,
                ))
                .with_children(|track| {
                    track.spawn((
                        bar_marker,
                        Node {
                            width: Val::Percent(initial_pct as f32),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_right(vec![
                            ColorStop::auto(Color::srgb(0.68, 0.48, 0.18)),
                            ColorStop::auto(Color::srgb(0.96, 0.78, 0.36)),
                        ]))]),
                        Pickable::IGNORE,
                    ));
                });

                row.spawn((
                    inc_action,
                    Node {
                        width: Val::Px(46.0),
                        padding: UiRect::axes(Val::Px(8.0), Val::Px(8.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    BackgroundColor(pill_bg),
                    BorderColor::all(pill_border),
                ))
                .observe(on_settings_button_over)
                .observe(on_settings_button_out)
                .observe(on_settings_button_click)
                .with_children(|btn| {
                    btn.spawn((
                        Text::new("+10%"),
                        TextFont::from_font_size(12.0),
                        TextColor(Color::srgb(0.94, 0.92, 0.88)),
                        Pickable::IGNORE,
                    ));
                });
            });
        });
}

fn spawn_keybinds_section(
    panel: &mut ChildSpawnerCommands,
    keybinds: &KeyBindings,
    pill_bg: Color,
    pill_border: Color,
    section_label_col: Color,
) {
    panel
        .spawn((
            Name::new("KeybindsSettingsContainer"),
            SettingsNodeSlot::KeybindsContainer,
            Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(9.0),
                display: Display::None,
                ..default()
            },
        ))
        .with_children(|kb_tab| {
            kb_tab
                .spawn(Node {
                    width: Val::Percent(100.0),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|hdr| {
                    hdr.spawn((
                        Text::new("KEYBOARD & MOUSE KEYBINDS"),
                        TextFont::from_font_size(12.0),
                        TextColor(section_label_col),
                        Pickable::IGNORE,
                    ));
                    hdr.spawn((
                        SettingsTextSlot::KeybindNotice,
                        Text::new("Click any binding to change  |  Esc cancels"),
                        TextFont::from_font_size(11.5),
                        TextColor(Color::srgb(0.68, 0.70, 0.75)),
                        Pickable::IGNORE,
                    ));
                });

            kb_tab
                .spawn(Node {
                    width: Val::Percent(100.0),
                    display: Display::Grid,
                    grid_template_columns: RepeatedGridTrack::flex(2, 1.0),
                    column_gap: Val::Px(10.0),
                    row_gap: Val::Px(6.0),
                    ..default()
                })
                .with_children(|grid| {
                    for action in BindableAction::ALL {
                        grid.spawn((
                            Name::new(format!("KeybindRow_{}", action.label())),
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(5.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(7.0)),
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.085, 0.092, 0.115, 0.86)),
                            BorderColor::all(Color::srgba(0.36, 0.36, 0.40, 0.32)),
                        ))
                        .with_children(|row| {
                            row.spawn((
                                Text::new(action.label()),
                                TextFont::from_font_size(12.5),
                                TextColor(Color::srgb(0.90, 0.89, 0.85)),
                                Pickable::IGNORE,
                            ));
                            row.spawn((
                                Name::new(format!("KeybindBtn_{}", action.label())),
                                SettingsAction::StartRebind(action),
                                Node {
                                    min_width: Val::Px(82.0),
                                    padding: UiRect::axes(Val::Px(9.0), Val::Px(5.0)),
                                    border: UiRect::all(Val::Px(1.5)),
                                    border_radius: BorderRadius::all(Val::Px(6.0)),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                BackgroundColor(pill_bg),
                                BorderColor::all(pill_border),
                            ))
                            .observe(on_settings_button_over)
                            .observe(on_settings_button_out)
                            .observe(on_settings_button_click)
                            .with_children(|btn| {
                                btn.spawn((
                                    SettingsTextSlot::KeybindValue(action),
                                    Text::new(keybinds.label(action)),
                                    TextFont::from_font_size(12.0),
                                    TextColor(Color::srgb(0.95, 0.93, 0.88)),
                                    Pickable::IGNORE,
                                ));
                            });
                        });
                    }
                });

            kb_tab
                .spawn(Node {
                    width: Val::Percent(100.0),
                    margin: UiRect::top(Val::Px(3.0)),
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((
                        Text::new("Esc - Back / Settings Menu (Reserved)"),
                        TextFont::from_font_size(11.5),
                        TextColor(Color::srgb(0.58, 0.60, 0.66)),
                        Pickable::IGNORE,
                    ));
                    row.spawn((
                        Name::new("ResetKeybindsBtn"),
                        SettingsAction::ResetKeybinds,
                        Node {
                            padding: UiRect::axes(Val::Px(14.0), Val::Px(8.0)),
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(8.0)),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(pill_bg),
                        BorderColor::all(pill_border),
                    ))
                    .observe(on_settings_button_over)
                    .observe(on_settings_button_out)
                    .observe(on_settings_button_click)
                    .with_children(|btn| {
                        btn.spawn((
                            Text::new("RESET KEYBINDS TO DEFAULT"),
                            TextFont::from_font_size(12.0),
                            TextColor(Color::srgb(0.96, 0.88, 0.72)),
                            Pickable::IGNORE,
                        ));
                    });
                });
        });
}
