//! The boss encounter: starts when the player steps into the arena, seals the gates, and opens the
//! way north for good once Vaelor falls.

use avian3d::prelude::*;
use bevy::prelude::*;
use tracing::info;

use crate::arena::ARENA_RADIUS;
use crate::boss::BossVaelor;
use crate::combat::state::ActionState;
use crate::player::Player;
use crate::telemetry::{CombatFlightRecorder, FixedTickCounter};
use crate::world::level::{GateRole, LevelDef, world_layers};

/// How far inside the arena wall (meters) the player must be before the fight starts, so the
/// closing gate never catches them.
const TRIGGER_INSET: f32 = 2.5;

/// Progress of the Vaelor fight.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BossEncounter {
    /// Vaelor waits at his altar.
    #[default]
    Dormant,
    Active,
    Defeated,
}

impl BossEncounter {
    /// State of an undefeated encounter when the player starts at `feet`.
    pub fn for_spawn(feet: Vec3) -> Self {
        if in_boss_arena(feet) {
            Self::Active
        } else {
            Self::Dormant
        }
    }

    /// Whether a gate with `role` blocks passage right now.
    pub fn gate_closed(self, role: GateRole) -> bool {
        match role {
            GateRole::Entrance => self == Self::Active,
            GateRole::Exit => self != Self::Defeated,
        }
    }
}

/// Collider sealing one opening of the boss arena.
#[derive(Component, Debug, Clone, Copy)]
pub struct EncounterGate(pub GateRole);

/// Whether `position` is far enough inside the arena for the fight to be on.
pub fn in_boss_arena(position: Vec3) -> bool {
    Vec2::new(position.x, position.z).length() < ARENA_RADIUS - TRIGGER_INSET
}

/// Spawns gate colliders closed; [`sync_gates_system`] opens them as needed.
pub(super) fn spawn_gates(mut commands: Commands, level: Res<LevelDef>) {
    for gate in &level.gates {
        commands.spawn((
            Name::new(format!("Gate_{}", gate.id)),
            EncounterGate(gate.role),
            RigidBody::Static,
            Collider::cuboid(gate.size[0], gate.size[1], gate.size[2]),
            world_layers(),
            Transform::from_translation(Vec3::from(gate.at)),
        ));
    }
}

/// Starts the fight on entry and ends it when Vaelor dies.
pub(super) fn advance_encounter_system(
    tick: Res<FixedTickCounter>,
    mut encounter: ResMut<BossEncounter>,
    mut recorder: ResMut<CombatFlightRecorder>,
    player_q: Query<(&Transform, &ActionState), With<Player>>,
    boss_q: Query<&ActionState, With<BossVaelor>>,
) {
    let (Ok((player_tf, player_state)), Ok(boss_state)) = (player_q.single(), boss_q.single())
    else {
        return;
    };
    let next = match *encounter {
        BossEncounter::Dormant
            if !player_state.is_dead() && in_boss_arena(player_tf.translation) =>
        {
            BossEncounter::Active
        }
        BossEncounter::Active if boss_state.is_dead() => BossEncounter::Defeated,
        _ => return,
    };
    info!(target: "ashbound::combat", tick = tick.tick, from = ?*encounter, to = ?next, "Boss encounter changed");
    recorder.record_transition(
        &tick,
        "BossEncounter",
        format!("{:?}", *encounter),
        format!("{next:?}"),
    );
    *encounter = next;
}

/// Opens and closes gate colliders to match the encounter.
pub(super) fn sync_gates_system(
    mut commands: Commands,
    encounter: Res<BossEncounter>,
    gates: Query<(Entity, &EncounterGate, Has<ColliderDisabled>)>,
) {
    if !encounter.is_changed() {
        return;
    }
    for (entity, gate, open) in &gates {
        let closed = encounter.gate_closed(gate.0);
        if closed && open {
            commands.entity(entity).remove::<ColliderDisabled>();
        } else if !closed && !open {
            commands.entity(entity).insert(ColliderDisabled);
        }
    }
}
