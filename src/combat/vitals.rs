use bevy::prelude::*;

use crate::combat::combatant::Combatant;
use crate::combat::state::{ActionState, CombatConfig};
use crate::input::PlayerInputState;
use crate::player::Player;
use crate::telemetry::{CombatFlightRecorder, CombatLogEvent, FixedTickCounter};

/// Combatant hit points plus trailing yellow damage bar state.
#[derive(Component, Debug, Clone)]
pub struct Health {
    pub current: f32,
    pub max: f32,
    /// Trailing bar value that smoothly catches up to `current` after `trailing_delay`.
    pub trailing: f32,
    pub trailing_delay: f32,
}

impl Health {
    /// Creates a full health pool with matching trailing bar state.
    pub fn new(max: f32) -> Self {
        Self {
            current: max,
            max,
            trailing: max,
            trailing_delay: 0.0,
        }
    }

    /// Returns normalized current HP in `[0.0, 1.0]`.
    pub fn ratio(&self) -> f32 {
        if self.max > 0.0 {
            (self.current / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Returns normalized trailing damage-bar HP in `[0.0, 1.0]`.
    pub fn trailing_ratio(&self) -> f32 {
        if self.max > 0.0 {
            (self.trailing / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Subtracts `amount`, restarts the trailing drain delay, and returns `(hp_before, hp_after)`.
    pub fn apply_damage(&mut self, amount: f32) -> (f32, f32) {
        let before = self.current;
        self.current = (self.current - amount.max(0.0)).max(0.0);
        self.trailing_delay = 0.42;
        (before, self.current)
    }

    /// Restores up to `amount` HP clamped to `max` and returns the actual HP gained.
    pub fn heal(&mut self, amount: f32) -> f32 {
        let before = self.current;
        self.current = (self.current + amount.max(0.0)).min(self.max);
        self.trailing = self.trailing.max(self.current);
        self.current - before
    }

    /// Restores current and trailing health to `max`.
    pub fn reset(&mut self) {
        self.current = self.max;
        self.trailing = self.max;
        self.trailing_delay = 0.0;
    }
}

/// Classic Souls stamina pool with regeneration lockout (`0.65s` normal, `1.10s` exhausted).
/// Actions require `current > 0.0`, allowing a final swing to dip slightly negative.
#[derive(Component, Debug, Clone)]
pub struct Stamina {
    pub current: f32,
    pub max: f32,
    pub regen_rate: f32,
    pub lockout_remaining: f32,
    pub exhausted: bool,
}

impl Stamina {
    /// Creates a full stamina pool regenerating at `regen_rate` per second.
    pub fn new(max: f32, regen_rate: f32) -> Self {
        Self {
            current: max,
            max,
            regen_rate,
            lockout_remaining: 0.0,
            exhausted: false,
        }
    }

    /// Returns normalized stamina in `[0.0, 1.0]` (negative dips clamp to `0.0`).
    pub fn ratio(&self) -> f32 {
        if self.max > 0.0 {
            (self.current / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Classic Souls stamina check: any positive stamina permits initiating an action.
    pub fn can_spend(&self) -> bool {
        self.current > 0.0
    }

    /// Deducts `cost`, allowing negative dip down to `-30.0`, and starts the lockout timer.
    pub fn spend(&mut self, cost: f32, cfg: &CombatConfig) -> bool {
        if !self.can_spend() {
            return false;
        }
        self.current = (self.current - cost.max(0.0)).max(-30.0);
        if self.current <= 0.0 {
            self.exhausted = true;
            self.lockout_remaining = self.lockout_remaining.max(cfg.stamina_lockout_exhausted_s);
        } else {
            self.lockout_remaining = self.lockout_remaining.max(cfg.stamina_lockout_normal_s);
        }
        true
    }

    /// Restores stamina to `max` and clears lockout and exhaustion state.
    pub fn reset(&mut self) {
        self.current = self.max;
        self.lockout_remaining = 0.0;
        self.exhausted = false;
    }
}

/// Posture/Poise bar that triggers `Staggered` when depleted and resets after `reset_delay`
/// without taking a hit.
#[derive(Component, Debug, Clone)]
pub struct Poise {
    pub current: f32,
    pub max: f32,
    pub reset_timer: f32,
    pub reset_delay: f32,
}

impl Poise {
    /// Creates a full poise pool that resets after `reset_delay` seconds without taking hits.
    pub fn new(max: f32, reset_delay: f32) -> Self {
        Self {
            current: max,
            max,
            reset_timer: 0.0,
            reset_delay,
        }
    }

    /// Returns normalized poise in `[0.0, 1.0]`.
    pub fn ratio(&self) -> f32 {
        if self.max > 0.0 {
            (self.current / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Applies poise damage and resets the decay timer. Returns `true` if poise broke (`<= 0`).
    pub fn apply_damage(&mut self, amount: f32) -> bool {
        self.current = (self.current - amount.max(0.0)).max(0.0);
        self.reset_timer = self.reset_delay;
        self.current <= 0.0
    }

    /// Restores poise to `max` and clears the reset timer.
    pub fn reset(&mut self) {
        self.current = self.max;
        self.reset_timer = 0.0;
    }
}

/// Estus-style healing flask charges.
#[derive(Component, Debug, Clone)]
pub struct HealingFlask {
    pub charges: u32,
    pub max_charges: u32,
    pub heal_amount: f32,
}

impl HealingFlask {
    /// Creates a full flask inventory with `max_charges` uses restoring `heal_amount` HP each.
    pub fn new(max_charges: u32, heal_amount: f32) -> Self {
        Self {
            charges: max_charges,
            max_charges,
            heal_amount,
        }
    }

    /// Refills flask charges to `max_charges`.
    pub fn reset(&mut self) {
        self.charges = self.max_charges;
    }
}

/// Query tuple used by [`vitals_tick_system`] to update all combatant vitals.
type VitalsTickQuery<'a> = (
    &'a Combatant,
    &'a ActionState,
    &'a mut Health,
    Option<&'a mut Stamina>,
    &'a mut Poise,
    Option<&'a Player>,
);

/// Ticks stamina sprint drain & regeneration lockout, poise decay reset, and trailing HP drain
/// strictly inside `FixedUpdate` (`SimSet::Vitals`).
pub fn vitals_tick_system(
    time: Res<Time<Fixed>>,
    tick: Res<FixedTickCounter>,
    cfg: Res<CombatConfig>,
    mut input: ResMut<PlayerInputState>,
    mut recorder: ResMut<CombatFlightRecorder>,
    mut q: Query<VitalsTickQuery>,
) {
    let dt = time.delta_secs();

    for (combatant, state, mut health, stamina_opt, mut poise, is_player) in &mut q {
        if health.trailing > health.current {
            if health.trailing_delay > 0.0 {
                health.trailing_delay = (health.trailing_delay - dt).max(0.0);
            } else {
                let drain = (health.max * 0.45) * dt;
                health.trailing = (health.trailing - drain).max(health.current);
            }
        } else {
            health.trailing = health.current;
        }

        if poise.current < poise.max {
            poise.reset_timer -= dt;
            if poise.reset_timer <= 0.0 {
                poise.current = poise.max;
                poise.reset_timer = 0.0;
            }
        }

        let Some(mut stamina) = stamina_opt else {
            continue;
        };

        let sprinting_now = is_player.is_some()
            && matches!(state, ActionState::Locomotion)
            && input.sprinting
            && input.move_axis.length_squared() > 0.04;

        if sprinting_now {
            if stamina.can_spend() {
                stamina.current = (stamina.current - cfg.sprint_stamina_per_sec * dt).max(0.0);
                if stamina.current <= 0.0 {
                    stamina.exhausted = true;
                    stamina.lockout_remaining = cfg.stamina_lockout_exhausted_s;
                    input.sprinting = false;
                    recorder.record(
                        tick.tick,
                        tick.time_s,
                        CombatLogEvent::StaminaChanged {
                            actor: combatant.name.to_string(),
                            current: stamina.current,
                            max: stamina.max,
                            exhausted: true,
                        },
                    );
                } else {
                    stamina.lockout_remaining = stamina
                        .lockout_remaining
                        .max(cfg.stamina_lockout_normal_s * 0.5);
                }
            } else {
                input.sprinting = false;
            }
        } else if stamina.lockout_remaining > 0.0 {
            stamina.lockout_remaining = (stamina.lockout_remaining - dt).max(0.0);
        } else if matches!(
            state,
            ActionState::Locomotion | ActionState::Staggered { .. } | ActionState::Heal { .. }
        ) && stamina.current < stamina.max
        {
            stamina.current = (stamina.current + stamina.regen_rate * dt).min(stamina.max);
            if stamina.current >= stamina.max * 0.2 {
                stamina.exhausted = false;
            }
        }
    }
}
