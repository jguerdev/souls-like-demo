use bevy::prelude::*;

use crate::combat::state::ActionState;

/// Which involuntary reaction just finished, so a brain can pick its own recovery delay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionKind {
    HitStun,
    Staggered,
    Riposted,
}

/// Result of advancing an involuntary reaction by one tick.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReactionTick {
    pub kind: ReactionKind,
    /// Knockback velocity to apply this tick.
    pub velocity: Vec3,
    /// The reaction ended and the state was returned to `Locomotion`.
    pub ended: bool,
}

/// Advances hitstun, stagger, or riposte timers. Returns `None` (leaving `state` untouched) when
/// the enemy is not currently in an involuntary reaction.
pub fn tick_reaction(state: &mut ActionState, dt: f32) -> Option<ReactionTick> {
    let tick = match *state {
        ActionState::HitStun {
            ref mut remaining,
            total,
            knockback_dir,
            knockback_speed,
        } => {
            *remaining -= dt;
            let frac = (*remaining / total.max(0.01)).clamp(0.0, 1.0);
            ReactionTick {
                kind: ReactionKind::HitStun,
                velocity: knockback_dir * (knockback_speed * frac.powf(2.2)),
                ended: *remaining <= 0.0,
            }
        }
        ActionState::Staggered {
            ref mut remaining, ..
        } => {
            *remaining -= dt;
            ReactionTick {
                kind: ReactionKind::Staggered,
                velocity: Vec3::ZERO,
                ended: *remaining <= 0.0,
            }
        }
        ActionState::Riposted {
            ref mut elapsed,
            duration,
            ..
        } => {
            *elapsed += dt;
            ReactionTick {
                kind: ReactionKind::Riposted,
                velocity: Vec3::ZERO,
                ended: *elapsed >= duration,
            }
        }
        _ => return None,
    };
    if tick.ended {
        *state = ActionState::Locomotion;
    }
    Some(tick)
}
