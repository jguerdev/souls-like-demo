//! Plays motion clips on a character whose model carries them.
//!
//! Gameplay stays in charge: every frame the current [`ActionState`] picks a clip and the exact
//! moment in it, with the clip's strike lined up with the move's active window. Clips never move
//! the character or change any combat timing.

use std::f32::consts::TAU;

use bevy::gltf::Gltf;
use bevy::prelude::*;

use super::locomotion::LocomotionAnimState;
use crate::combat::state::{ActionState, AttackId, CombatConfig, MoveTable};
use crate::player::Player;
use crate::telemetry::RunConfig;

macro_rules! clips {
    ($($id:ident = $name:literal),+ $(,)?) => {
        /// A motion clip the game plays.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Clip { $($id),+ }
        impl Clip {
            pub const ALL: &'static [Clip] = &[$(Clip::$id),+];
            /// Name of the animation in the `.glb`.
            pub const fn name(self) -> &'static str {
                match self { $(Clip::$id => $name),+ }
            }
        }
    };
}

clips! {
    Idle = "km_warrior_idle_b",
    Walk = "km_walk_forward_inplace",
    Run = "km_run_forward_inplace",
    Sprint = "km_sprint_inplace",
    Back = "km_walk_backward_inplace",
    Left = "km_walk_left_inplace",
    Right = "km_walk_left_mirror_inplace",
    Roll = "km_roll_forward_inplace",
    Slash = "km_attack_slash",
    Combo = "km_attack_combo",
    Thrust = "km_attack_thrust",
    Chop = "slash",
    ShieldParry = "km_parry_riposte_mirror",
    Heal = "km_salute_formal",
    Flinch = "hit_to_body_02",
    Reel = "hit_to_stomach",
    Death = "km_death_forward",
}

pub const CLIP_COUNT: usize = Clip::ALL.len();

/// One stride cut out of a longer walking or running clip, in seconds. `left_plant` is the moment
/// within the stride, from 0 to 1, when the left foot lands.
struct Stride {
    clip: Clip,
    start: f32,
    length: f32,
    left_plant: f32,
}

const fn stride(clip: Clip, start: f32, length: f32, left_plant: f32) -> Stride {
    Stride {
        clip,
        start,
        length,
        left_plant,
    }
}

const WALK: Stride = stride(Clip::Walk, 1.042, 1.208, 0.66);
const RUN: Stride = stride(Clip::Run, 2.792, 0.792, 0.42);
const SPRINT: Stride = stride(Clip::Sprint, 2.333, 0.583, 0.14);
const BACK: Stride = stride(Clip::Back, 0.042, 1.167, 0.82);
const LEFT: Stride = stride(Clip::Left, 0.833, 1.042, 0.20);
const RIGHT: Stride = stride(Clip::Right, 0.833, 1.042, 0.68);

/// Ground speeds between which walking turns into running, in m/s.
const WALK_TO_RUN: (f32, f32) = (1.6, 3.4);
const IDLE_LENGTH: f32 = 4.9;

/// How strongly each clip shows, and at which second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipMix {
    pub weight: [f32; CLIP_COUNT],
    pub time: [f32; CLIP_COUNT],
    /// Seconds to fade over from whatever was showing before.
    pub fade: f32,
}

impl ClipMix {
    const fn empty(fade: f32) -> Self {
        Self {
            weight: [0.0; CLIP_COUNT],
            time: [0.0; CLIP_COUNT],
            fade,
        }
    }

    fn single(clip: Clip, time: f32, fade: f32) -> Self {
        let mut mix = Self::empty(fade);
        mix.set(clip, 1.0, time);
        mix
    }

    fn set(&mut self, clip: Clip, weight: f32, time: f32) {
        self.weight[clip as usize] = weight;
        self.time[clip as usize] = time;
    }

    fn stride(&mut self, stride: &Stride, weight: f32, phase: f32) {
        let u = (stride.left_plant + phase / TAU).rem_euclid(1.0);
        self.set(stride.clip, weight, stride.start + u * stride.length);
    }
}

/// Follows straight lines between `(state seconds, clip seconds)` points, holding both ends.
pub fn remap(t: f32, points: &[(f32, f32)]) -> f32 {
    let mut previous = points[0];
    if t <= previous.0 {
        return previous.1;
    }
    for &next in &points[1..] {
        if t <= next.0 {
            let u = (t - previous.0) / (next.0 - previous.0).max(1e-4);
            return previous.1 + (next.1 - previous.1) * u;
        }
        previous = next;
    }
    previous.1
}

/// Clip for a player attack and its `[start, strike begins, strike ends, end]` in clip seconds.
pub fn attack_clip(id: AttackId) -> Option<(Clip, [f32; 4])> {
    Some(match id {
        AttackId::Light1 => (Clip::Slash, [0.42, 0.92, 1.10, 1.90]),
        AttackId::Light2 => (Clip::Combo, [0.80, 1.08, 1.36, 1.56]),
        AttackId::Light3 => (Clip::Thrust, [0.75, 1.02, 1.20, 1.90]),
        AttackId::Heavy1 => (Clip::Chop, [1.25, 1.92, 2.15, 3.30]),
        AttackId::RollAttack => (Clip::Combo, [1.40, 1.62, 2.00, 2.40]),
        _ => return None,
    })
}

/// Chooses the clips for the player's current state.
pub fn clip_mix(
    now: f32,
    state: &ActionState,
    loco: &LocomotionAnimState,
    cfg: &CombatConfig,
    moves: &MoveTable,
) -> ClipMix {
    match *state {
        ActionState::Attack {
            move_id, elapsed, ..
        } => {
            let Some((clip, at)) = attack_clip(move_id) else {
                return ClipMix::single(Clip::Idle, now % IDLE_LENGTH, 0.15);
            };
            let def = moves.get(move_id);
            let points = [
                (0.0, at[0]),
                (def.active_start, at[1]),
                (def.active_end, at[2]),
                (def.total_duration, at[3]),
            ];
            ClipMix::single(clip, remap(elapsed, &points), 0.09)
        }
        ActionState::DodgeRoll { elapsed, .. } => {
            let points = [(0.0, 0.65), (cfg.dodge_total_s, 2.25)];
            ClipMix::single(Clip::Roll, remap(elapsed, &points), 0.06)
        }
        ActionState::Parry { elapsed } => {
            let points = [
                (0.0, 0.60),
                (cfg.parry_active_start_s, 0.85),
                (cfg.parry_active_end_s, 1.10),
                (cfg.parry_total_s, 1.70),
            ];
            ClipMix::single(Clip::ShieldParry, remap(elapsed, &points), 0.05)
        }
        ActionState::Riposte { elapsed, .. } => {
            let impact = cfg.riposte_impact_s;
            let points = [
                (0.0, 0.60),
                (impact, 1.12),
                (impact * 2.0, 1.25),
                (cfg.riposte_total_s, 2.10),
            ];
            ClipMix::single(Clip::Thrust, remap(elapsed, &points), 0.09)
        }
        ActionState::Heal { elapsed, .. } => {
            let points = [(0.0, 0.2), (cfg.flask_total_s, 3.3)];
            ClipMix::single(Clip::Heal, remap(elapsed, &points), 0.12)
        }
        ActionState::HitStun {
            remaining, total, ..
        } => {
            let points = [(0.0, 0.22), (total, 1.0)];
            ClipMix::single(Clip::Flinch, remap(total - remaining, &points), 0.05)
        }
        ActionState::Staggered {
            remaining, total, ..
        } => {
            let points = [(0.0, 0.10), (0.3, 0.45), (total, 1.45)];
            ClipMix::single(Clip::Reel, remap(total - remaining, &points), 0.06)
        }
        ActionState::Dead { elapsed, .. } => {
            ClipMix::single(Clip::Death, remap(elapsed, &[(0.0, 0.5), (3.4, 3.9)]), 0.12)
        }
        _ => locomotion_mix(now, loco),
    }
}

fn locomotion_mix(now: f32, loco: &LocomotionAnimState) -> ClipMix {
    let mut mix = ClipMix::empty(0.18);
    let moving = loco.move_blend.clamp(0.0, 1.0);
    let v = loco.smooth_local_vel;
    let total = (v.x.abs() + v.y.abs()).max(1e-3);
    let forward = moving * v.y.max(0.0) / total;
    let run =
        ((loco.smooth_speed - WALK_TO_RUN.0) / (WALK_TO_RUN.1 - WALK_TO_RUN.0)).clamp(0.0, 1.0);
    let sprint = loco.sprint_blend.clamp(0.0, 1.0);

    mix.set(Clip::Idle, 1.0 - moving, now % IDLE_LENGTH);
    mix.stride(&WALK, forward * (1.0 - run), loco.cycle_phase);
    mix.stride(&RUN, forward * run * (1.0 - sprint), loco.cycle_phase);
    mix.stride(&SPRINT, forward * run * sprint, loco.cycle_phase);
    mix.stride(&BACK, moving * (-v.y).max(0.0) / total, loco.cycle_phase);
    mix.stride(&LEFT, moving * (-v.x).max(0.0) / total, loco.cycle_phase);
    mix.stride(&RIGHT, moving * v.x.max(0.0) / total, loco.cycle_phase);
    mix
}

/// Clips of a loaded character, waiting for its skeleton to spawn.
#[derive(Component, Clone)]
pub struct ClipLibrary {
    graph: Handle<AnimationGraph>,
    nodes: [AnimationNodeIndex; CLIP_COUNT],
}

impl ClipLibrary {
    /// Collects every [`Clip`] from the model, or `None` if it lacks any of them.
    pub fn from_gltf(gltf: &Gltf, graphs: &mut Assets<AnimationGraph>) -> Option<Self> {
        let mut graph = AnimationGraph::new();
        let mut nodes = [AnimationNodeIndex::default(); CLIP_COUNT];
        for &clip in Clip::ALL {
            let handle = gltf.named_animations.get(clip.name())?;
            nodes[clip as usize] = graph.add_clip(handle.clone(), 1.0, graph.root);
        }
        Some(Self {
            graph: graphs.add(graph),
            nodes,
        })
    }
}

/// Shows clips on the skeleton entity it sits on, for the character `owner`.
#[derive(Component)]
pub struct ClipDriver {
    owner: Entity,
    scene_root: Entity,
    nodes: [AnimationNodeIndex; CLIP_COUNT],
    shown: ClipMix,
}

/// Hands the clips to the skeleton as soon as the model's animation player exists.
pub fn attach_clip_drivers(
    mut commands: Commands,
    libraries: Query<(Entity, &ClipLibrary, &ChildOf)>,
    children: Query<&Children>,
    players: Query<(), With<AnimationPlayer>>,
) {
    for (scene_root, library, parent) in &libraries {
        let Some(skeleton) = children
            .iter_descendants(scene_root)
            .find(|e| players.contains(*e))
        else {
            continue;
        };
        commands.entity(skeleton).insert((
            AnimationGraphHandle(library.graph.clone()),
            ClipDriver {
                owner: parent.parent(),
                scene_root,
                nodes: library.nodes,
                shown: ClipMix::empty(0.0),
            },
        ));
        commands.entity(scene_root).remove::<ClipLibrary>();
    }
}

/// Moves every clip to the frame its owner's state calls for and fades between states.
pub fn drive_clips(
    time: Res<Time>,
    cfg: Res<CombatConfig>,
    moves: Res<MoveTable>,
    owners: Query<(&ActionState, &LocomotionAnimState, &Transform)>,
    mut drivers: Query<(&mut ClipDriver, &mut AnimationPlayer)>,
    mut scene_roots: Query<&mut Transform, Without<LocomotionAnimState>>,
) {
    for (mut driver, mut player) in &mut drivers {
        let Ok((state, loco, transform)) = owners.get(driver.owner) else {
            continue;
        };
        let want = clip_mix(time.elapsed_secs(), state, loco, &cfg, &moves);
        let step = 1.0 - (-3.0 * time.delta_secs() / want.fade.max(1e-3)).exp();
        for (i, &node) in driver.nodes.clone().iter().enumerate() {
            let mut weight = driver.shown.weight[i];
            weight += (want.weight[i] - weight) * step;
            if want.weight[i] > 0.0 {
                driver.shown.time[i] = want.time[i];
            } else if weight < 0.005 {
                weight = 0.0;
            }
            driver.shown.weight[i] = weight;
            if weight > 0.0 {
                player
                    .play(node)
                    .set_weight(weight)
                    .seek_to(driver.shown.time[i])
                    .pause();
            } else if player.is_playing_animation(node) {
                player.stop(node);
            }
        }

        // A roll goes where the player dodges, not where they look.
        let yaw = match *state {
            ActionState::DodgeRoll { dir, .. } if dir.length_squared() > 0.01 => {
                let local = transform.rotation.inverse() * dir;
                Quat::from_rotation_y((-local.x).atan2(-local.z))
            }
            _ => Quat::IDENTITY,
        };
        if let Ok(mut root) = scene_roots.get_mut(driver.scene_root) {
            let next = root
                .rotation
                .slerp(yaw, 1.0 - (-28.0 * time.delta_secs()).exp());
            if root.rotation.angle_between(next) > 1e-4 {
                root.rotation = next;
            }
        }
    }
}

/// Developer aid for `--inspect-pose name:seconds`: holds the player in one moment of a move, or of
/// a stride (`run:0.25`, as a fraction of the cycle).
pub fn hold_inspected_pose(
    config: Option<Res<RunConfig>>,
    cfg: Res<CombatConfig>,
    mut player: Query<(&mut ActionState, &mut LocomotionAnimState), With<Player>>,
) {
    let Some(pose) = config.as_deref().and_then(|c| c.inspect_pose.as_deref()) else {
        return;
    };
    let (name, at) = pose.split_once(':').unwrap_or((pose, "0"));
    let elapsed: f32 = at.parse().unwrap_or(0.0);
    let Ok((mut state, mut loco)) = player.single_mut() else {
        return;
    };
    let attack = |move_id| ActionState::Attack {
        move_id,
        elapsed,
        lunge_dir: Vec3::ZERO,
        hitbox_opened: true,
        hitbox_closed: true,
        combo_chained: false,
    };
    let mut gait = |x: f32, y: f32, sprint: f32| {
        loco.smooth_local_vel = Vec2::new(x, y);
        loco.smooth_speed = x.hypot(y);
        loco.move_blend = 1.0;
        loco.sprint_blend = sprint;
        loco.cycle_phase = elapsed * TAU;
        ActionState::Locomotion
    };
    *state = match name {
        "light1" => attack(AttackId::Light1),
        "light2" => attack(AttackId::Light2),
        "light3" => attack(AttackId::Light3),
        "heavy1" => attack(AttackId::Heavy1),
        "rollattack" => attack(AttackId::RollAttack),
        "roll" => ActionState::DodgeRoll {
            elapsed,
            dir: Vec3::ZERO,
        },
        "parry" => ActionState::Parry { elapsed },
        "heal" => ActionState::Heal {
            elapsed,
            applied: true,
        },
        "stagger" => ActionState::Staggered {
            remaining: cfg.poise_stagger_player_s - elapsed,
            total: cfg.poise_stagger_player_s,
            riposte_vulnerable: false,
        },
        "walk" => gait(0.0, 1.5, 0.0),
        "run" => gait(0.0, 4.5, 0.0),
        "sprint" => gait(0.0, 8.2, 1.0),
        "back" => gait(0.0, -2.0, 0.0),
        "left" => gait(-2.0, 0.0, 0.0),
        _ => ActionState::Locomotion,
    };
}
