//! Brief on-screen notice when a checkpoint is reached.

use bevy::prelude::*;

use crate::world::respawn::{CheckpointReachedMessage, WorldResetMessage};

/// Seconds a notice stays on screen, including its fades.
const NOTICE_DURATION_S: f32 = 3.2;

/// Seconds spent fading in and fading out.
const NOTICE_FADE_S: f32 = 0.5;

/// Marker for the notice text.
#[derive(Component)]
pub(super) struct CheckpointNotice;

pub(super) fn spawn_checkpoint_notice(mut commands: Commands) {
    commands
        .spawn((
            Name::new("CheckpointNoticeRoot"),
            Node {
                position_type: PositionType::Absolute,
                top: Val::Percent(24.0),
                width: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                ..default()
            },
        ))
        .with_children(|root| {
            root.spawn((
                CheckpointNotice,
                Text::new(""),
                TextFont::from_font_size(30.0),
                TextColor(Color::NONE),
                Visibility::Hidden,
            ));
        });
}

/// Opacity of a notice `elapsed` seconds after it appeared.
pub fn notice_alpha(elapsed: f32) -> f32 {
    let fade_in = elapsed / NOTICE_FADE_S;
    let fade_out = (NOTICE_DURATION_S - elapsed) / NOTICE_FADE_S;
    fade_in.min(fade_out).clamp(0.0, 1.0)
}

pub(super) fn update_checkpoint_notice(
    time: Res<Time>,
    mut reached: MessageReader<CheckpointReachedMessage>,
    mut resets: MessageReader<WorldResetMessage>,
    mut elapsed: Local<Option<f32>>,
    mut notice_q: Query<(&mut Text, &mut TextColor, &mut Visibility), With<CheckpointNotice>>,
) {
    let Ok((mut text, mut color, mut visibility)) = notice_q.single_mut() else {
        return;
    };
    if resets.read().count() > 0 {
        *elapsed = Some(NOTICE_DURATION_S);
    }
    if let Some(checkpoint) = reached.read().last() {
        text.0 = format!("Ember Kindled — {}", checkpoint.name);
        *visibility = Visibility::Inherited;
        *elapsed = Some(0.0);
    }
    let Some(t) = elapsed.as_mut() else {
        return;
    };
    *t += time.delta_secs();
    color.0 = Color::srgba(0.96, 0.80, 0.46, notice_alpha(*t));
    if *t >= NOTICE_DURATION_S {
        *visibility = Visibility::Hidden;
        *elapsed = None;
    }
}
