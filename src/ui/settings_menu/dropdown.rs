//! Reusable dropdown for the Settings menu.
//!
//! To add one, give [`SettingsDropdown`] a variant and call [`spawn_dropdown`]. Its entries are
//! ordinary [`SettingsAction`] buttons, so they share the menu's hover, click and styling systems.

use bevy::picking::Pickable;
use bevy::picking::events::PointerPress;
use bevy::prelude::*;

use super::layout::{DROPDOWN_BACKDROP_Z, DROPDOWN_LIST_Z};
use super::state::{
    SettingsAction, SettingsDropdown, SettingsMenuState, SettingsNodeSlot, SettingsTextSlot,
};
use super::systems::{on_settings_button_click, on_settings_button_out, on_settings_button_over};

/// Spawns the closed dropdown button and its hidden list. The list is a sibling of the button,
/// not a child, so picking an entry does not bubble up and toggle the button again.
pub(super) fn spawn_dropdown(
    parent: &mut ChildSpawnerCommands,
    dropdown: SettingsDropdown,
    menu: &SettingsMenuState,
    pill_bg: Color,
    pill_border: Color,
) {
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        })
        .with_children(|anchor| {
            anchor
                .spawn((
                    Name::new(format!("DropdownBtn_{dropdown:?}")),
                    SettingsAction::ToggleDropdown(dropdown),
                    Node {
                        width: Val::Percent(100.0),
                        padding: UiRect::axes(Val::Px(12.0), Val::Px(7.0)),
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
                        SettingsTextSlot::DropdownValue(dropdown),
                        Text::new(dropdown.selected_label(menu)),
                        TextFont::from_font_size(13.0),
                        TextColor(Color::srgb(0.94, 0.92, 0.88)),
                        Pickable::IGNORE,
                    ));
                    // Chevron: the bottom and right edges of a small square turned 45 degrees.
                    btn.spawn((
                        Node {
                            width: Val::Px(8.0),
                            height: Val::Px(8.0),
                            margin: UiRect::bottom(Val::Px(4.0)),
                            border: UiRect {
                                right: Val::Px(2.0),
                                bottom: Val::Px(2.0),
                                ..default()
                            },
                            ..default()
                        },
                        UiTransform::from_rotation(Rot2::degrees(45.0)),
                        BorderColor::all(Color::srgb(0.86, 0.75, 0.50)),
                        Pickable::IGNORE,
                    ));
                });

            anchor
                .spawn((
                    Name::new(format!("DropdownList_{dropdown:?}")),
                    SettingsNodeSlot::DropdownList(dropdown),
                    GlobalZIndex(DROPDOWN_LIST_Z),
                    OverrideClip,
                    Node {
                        display: Display::None,
                        position_type: PositionType::Absolute,
                        top: Val::Percent(100.0),
                        left: Val::Px(0.0),
                        width: Val::Percent(100.0),
                        margin: UiRect::top(Val::Px(4.0)),
                        padding: UiRect::all(Val::Px(5.0)),
                        flex_direction: FlexDirection::Column,
                        row_gap: Val::Px(4.0),
                        border: UiRect::all(Val::Px(1.5)),
                        border_radius: BorderRadius::all(Val::Px(8.0)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.06, 0.065, 0.085)),
                    BorderColor::all(Color::srgba(0.76, 0.64, 0.40, 0.65)),
                    BoxShadow::new(
                        Color::srgba(0.0, 0.0, 0.0, 0.62),
                        Val::Px(0.0),
                        Val::Px(6.0),
                        Val::Px(0.0),
                        Val::Px(16.0),
                    ),
                ))
                .with_children(|list| {
                    for (label, action) in dropdown.options() {
                        list.spawn((
                            Name::new(format!("DropdownOption_{label}")),
                            action,
                            Node {
                                width: Val::Percent(100.0),
                                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::all(Val::Px(6.0)),
                                align_items: AlignItems::Center,
                                ..default()
                            },
                            BackgroundColor(pill_bg),
                            BorderColor::all(pill_border),
                        ))
                        .observe(on_settings_button_over)
                        .observe(on_settings_button_out)
                        .observe(on_settings_button_click)
                        .with_children(|option| {
                            option.spawn((
                                Text::new(label),
                                TextFont::from_font_size(13.0),
                                TextColor(Color::srgb(0.94, 0.92, 0.88)),
                                Pickable::IGNORE,
                            ));
                        });
                    }
                });
        });
}

/// Spawns the invisible full-screen layer shown under an open list. It takes every press outside
/// the list, closing the dropdown without also activating whatever is underneath.
pub(super) fn spawn_dropdown_backdrop(overlay: &mut ChildSpawnerCommands) {
    overlay
        .spawn((
            Name::new("DropdownBackdrop"),
            SettingsNodeSlot::DropdownBackdrop,
            GlobalZIndex(DROPDOWN_BACKDROP_Z),
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
        ))
        .observe(
            |_press: On<PointerPress>, mut menu: ResMut<SettingsMenuState>| menu.close_dropdown(),
        );
}
