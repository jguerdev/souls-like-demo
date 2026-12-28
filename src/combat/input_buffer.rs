use bevy::prelude::*;
use tracing::trace;

use crate::combat::CameraBasis;
use crate::combat::combatant::Combatant;
use crate::combat::state::{BossCutsceneState, CombatConfig, NearMissTracker};
use crate::input::PlayerInputState;
use crate::player::{Player, compute_camera_relative_move};
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};

/// Actions that can be buffered for up to `220ms` before a recovery/cancel window opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BufferedAction {
    LightAttack,
    HeavyAttack,
    DodgeRoll,
    Parry,
    Heal,
}

impl BufferedAction {
    /// Returns the telemetry label for this buffered combat action.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LightAttack => "LightAttack",
            Self::HeavyAttack => "HeavyAttack",
            Self::DodgeRoll => "DodgeRoll",
            Self::Parry => "Parry",
            Self::Heal => "Heal",
        }
    }
}

/// Single queued action entry with remaining time-to-live.
#[derive(Debug, Clone, Copy)]
pub struct BufferedEntry {
    pub action: BufferedAction,
    pub remaining_ttl: f32,
    pub age_s: f32,
    pub desired_dir: Vec3,
}

/// Per-entity combat input buffer (`220ms` TTL).
#[derive(Component, Debug, Default, Clone)]
pub struct InputBuffer {
    pub entry: Option<BufferedEntry>,
}

impl InputBuffer {
    /// Replaces any pending entry with `action` and resets its TTL to `ttl_s`.
    pub fn push(&mut self, action: BufferedAction, ttl_s: f32, desired_dir: Vec3) {
        self.entry = Some(BufferedEntry {
            action,
            remaining_ttl: ttl_s,
            age_s: 0.0,
            desired_dir,
        });
    }

    /// Returns the currently buffered entry without consuming it.
    pub fn peek(&self) -> Option<BufferedEntry> {
        self.entry
    }

    /// Removes and returns the currently buffered entry.
    pub fn consume(&mut self) -> Option<BufferedEntry> {
        self.entry.take()
    }

    /// Discards any buffered input immediately.
    pub fn clear(&mut self) {
        self.entry = None;
    }

    /// Ticks down TTL by `dt`. Returns the expired action if the buffer timed out.
    pub fn tick(&mut self, dt: f32) -> Option<BufferedAction> {
        let entry = self.entry.as_mut()?;
        entry.remaining_ttl -= dt;
        entry.age_s += dt;
        if entry.remaining_ttl <= 0.0 {
            let expired = entry.action;
            self.entry = None;
            Some(expired)
        } else {
            None
        }
    }
}

/// Bundled read-only simulation context for [`buffer_player_inputs_system`].
#[derive(bevy::ecs::system::SystemParam)]
pub struct InputBufferContext<'w> {
    time: Res<'w, Time<Fixed>>,
    tick: Res<'w, FixedTickCounter>,
    cfg: Res<'w, CombatConfig>,
    basis: Res<'w, CameraBasis>,
    cutscene: Option<Res<'w, BossCutsceneState>>,
}

/// Runs inside `FixedUpdate` (`SimSet::InputBuffer`): decrements existing buffer TTLs,
/// ingests latched player inputs (priority: Parry > DodgeRoll > Heal > Heavy > Light) into
/// [`InputBuffer`], records near-miss press timestamps, and clears combat latches.
pub fn buffer_player_inputs_system(
    ctx: InputBufferContext,
    mut input: ResMut<PlayerInputState>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut player_q: Query<(&mut InputBuffer, &mut NearMissTracker, &Combatant), With<Player>>,
) {
    let dt = ctx.time.delta_secs();
    let tick = &ctx.tick;
    let cfg = &ctx.cfg;
    let basis = &ctx.basis;
    let Ok((mut buffer, mut near_miss, combatant)) = player_q.single_mut() else {
        input.consume_combat_latches();
        return;
    };

    if ctx.cutscene.as_deref().is_some_and(|c| c.active) {
        buffer.clear();
        input.consume_combat_latches();
        return;
    }

    if let Some(expired) = buffer.tick(dt) {
        trace!(
            target: "ashbound::input",
            tick = tick.tick,
            action = expired.as_str(),
            "Buffered input expired"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::InputExpired {
                actor: combatant.name.to_string(),
                action: expired.as_str().to_string(),
            },
        );
    }

    let desired_dir = compute_camera_relative_move(input.move_axis, basis);

    let pushed = if input.parry_just_pressed {
        near_miss.last_parry_press_s = Some(tick.time_s);
        Some(BufferedAction::Parry)
    } else if input.dodge_just_pressed {
        near_miss.last_dodge_press_s = Some(tick.time_s);
        Some(BufferedAction::DodgeRoll)
    } else if input.heal_just_pressed {
        Some(BufferedAction::Heal)
    } else if input.heavy_attack_just_pressed {
        Some(BufferedAction::HeavyAttack)
    } else if input.light_attack_just_pressed {
        Some(BufferedAction::LightAttack)
    } else {
        None
    };

    if let Some(action) = pushed {
        buffer.push(action, cfg.input_buffer_ttl_s, desired_dir);
        trace!(
            target: "ashbound::input",
            tick = tick.tick,
            action = action.as_str(),
            ttl_s = cfg.input_buffer_ttl_s,
            "Buffered combat action"
        );
        recorder.record(
            tick.tick,
            tick.time_s,
            CombatLogEvent::InputBuffered {
                actor: combatant.name.to_string(),
                action: action.as_str().to_string(),
                ttl_s: cfg.input_buffer_ttl_s,
            },
        );
    }

    input.consume_combat_latches();
}
