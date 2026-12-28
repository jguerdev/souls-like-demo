//! Small health bars floating over regular enemies that are locked on or were recently hurt.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::camera::CameraRig;
use crate::combat::CameraBasis;
use crate::combat::state::{ActionState, BossCutsceneState};
use crate::combat::vitals::Health;
use crate::enemy::mob::Mob;

const BAR_WIDTH_PX: f32 = 76.0;
const BAR_HEIGHT_PX: f32 = 7.0;

/// Height of the bar above the capsule center (meters).
const BAR_OFFSET_Y: f32 = 1.05;

/// Seconds a bar stays up after the last hit.
const BAR_LINGER_S: f32 = 5.0;

/// Farthest distance from the camera at which bars are drawn (meters).
const BAR_MAX_DISTANCE: f32 = 32.0;

/// Health bar belonging to one mob.
#[derive(Component)]
pub(super) struct MobHealthBar {
    owner: Entity,
    fill: Entity,
    last_hp: f32,
    linger_s: f32,
}

/// Creates a hidden bar for every new mob.
pub(super) fn spawn_mob_bars(mut commands: Commands, mobs: Query<(Entity, &Health), Added<Mob>>) {
    for (owner, health) in &mobs {
        let fill = commands
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(Color::srgb(0.72, 0.13, 0.12)),
            ))
            .id();
        commands
            .spawn((
                Name::new("MobHealthBar"),
                MobHealthBar {
                    owner,
                    fill,
                    last_hp: health.current,
                    linger_s: 0.0,
                },
                Node {
                    position_type: PositionType::Absolute,
                    width: Val::Px(BAR_WIDTH_PX),
                    height: Val::Px(BAR_HEIGHT_PX),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.03, 0.03, 0.04, 0.82)),
                BorderColor::all(Color::srgba(0.76, 0.65, 0.44, 0.45)),
                Visibility::Hidden,
            ))
            .add_child(fill);
    }
}

/// What the bars need to know about the current view.
#[derive(SystemParam)]
pub(super) struct MobBarView<'w, 's> {
    basis: Res<'w, CameraBasis>,
    cutscene: Option<Res<'w, BossCutsceneState>>,
    camera: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<CameraRig>>,
}

/// Places, fills, and shows or hides every bar.
pub(super) fn update_mob_bars(
    time: Res<Time>,
    view: MobBarView,
    mobs: Query<(&GlobalTransform, &Health, &ActionState), With<Mob>>,
    mut bars: Query<(Entity, &mut MobHealthBar, &mut Node, &mut Visibility)>,
    mut fills: Query<&mut Node, Without<MobHealthBar>>,
    mut commands: Commands,
) {
    let Ok((camera, cam_gtf)) = view.camera.single() else {
        return;
    };
    let cutscene_active = view.cutscene.is_some_and(|c| c.active);
    for (entity, mut bar, mut node, mut visibility) in &mut bars {
        let Ok((gtf, health, state)) = mobs.get(bar.owner) else {
            commands.entity(entity).despawn();
            continue;
        };
        bar.linger_s = if health.current < bar.last_hp {
            BAR_LINGER_S
        } else {
            (bar.linger_s - time.delta_secs()).max(0.0)
        };
        bar.last_hp = health.current;

        let wanted = bar.linger_s > 0.0 || view.basis.locked_target == Some(bar.owner);
        let head = gtf.translation() + Vec3::Y * BAR_OFFSET_Y;
        let screen = (wanted
            && !cutscene_active
            && !state.is_dead()
            && head.distance(cam_gtf.translation()) <= BAR_MAX_DISTANCE)
            .then(|| camera.world_to_viewport(cam_gtf, head).ok())
            .flatten();
        let Some(screen) = screen else {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        };
        node.left = Val::Px(screen.x - BAR_WIDTH_PX * 0.5);
        node.top = Val::Px(screen.y - BAR_HEIGHT_PX);
        visibility.set_if_neq(Visibility::Inherited);
        if let Ok(mut fill) = fills.get_mut(bar.fill) {
            let width = Val::Percent(health.current / health.max * 100.0);
            if fill.width != width {
                fill.width = width;
            }
        }
    }
}
