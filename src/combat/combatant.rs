//! Per-entity combat identity: who an actor is, whose side it is on, and how it reacts to hits.
//!
//! Combat systems must branch on [`Combatant::faction`] and [`CombatTraits`] rather than asking
//! "is this the boss?", so new enemies only need different component values.

use std::borrow::Cow;

use bevy::prelude::*;

use crate::combat::GameLayer;
use crate::combat::state::CombatConfig;

/// Side a combatant fights for. Attacks only ever land on the opposing faction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Faction {
    Player,
    Enemy,
}

impl Faction {
    /// Returns the hurtbox layer this faction's attacks query against.
    pub const fn target_hurtbox_layer(self) -> GameLayer {
        match self {
            Self::Player => GameLayer::EnemyHurtbox,
            Self::Enemy => GameLayer::PlayerHurtbox,
        }
    }
}

/// Broad category carried by combat messages so audio & VFX can pick a presentation without
/// querying the (possibly despawned) source entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CombatantKind {
    Player,
    /// A bespoke named encounter such as Vaelor.
    Boss,
    /// A regular archetype-driven mob.
    Minion,
}

impl CombatantKind {
    /// Returns the side this kind of combatant fights for.
    pub const fn faction(self) -> Faction {
        match self {
            Self::Player => Faction::Player,
            Self::Boss | Self::Minion => Faction::Enemy,
        }
    }
}

/// Identifies a combatant for hit filtering, telemetry, and presentation.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct Combatant {
    pub kind: CombatantKind,
    /// Telemetry/display name (e.g. `"Player"`, `"Vaelor"`).
    pub name: Cow<'static, str>,
}

impl Combatant {
    /// Creates a combatant identity from a kind and display name.
    pub fn new(kind: CombatantKind, name: impl Into<Cow<'static, str>>) -> Self {
        Self {
            kind,
            name: name.into(),
        }
    }

    /// Returns the side this combatant fights for.
    pub const fn faction(&self) -> Faction {
        self.kind.faction()
    }
}

/// How a combatant reacts to being hit.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct CombatTraits {
    /// Regular hits never interrupt this combatant; only poise breaks and parries do.
    pub super_armor: bool,
    /// A poise break leaves this combatant open to a riposte.
    pub riposte_on_poise_break: bool,
    /// Stagger duration after a poise break (seconds).
    pub poise_stagger_s: f32,
    /// Hitstun duration for light hits (seconds). Unused with `super_armor`.
    pub hitstun_light_s: f32,
    /// Hitstun duration for heavy hits (seconds). Unused with `super_armor`.
    pub hitstun_heavy_s: f32,
}

impl CombatTraits {
    /// Player reactions: every unarmored hit interrupts, poise breaks never expose a riposte.
    pub fn player(cfg: &CombatConfig) -> Self {
        Self {
            super_armor: false,
            riposte_on_poise_break: false,
            poise_stagger_s: cfg.poise_stagger_player_s,
            hitstun_light_s: cfg.hitstun_player_light_s,
            hitstun_heavy_s: cfg.hitstun_player_heavy_s,
        }
    }

    /// Boss reactions: permanent super-armor, with poise breaks opening a riposte.
    pub fn boss(cfg: &CombatConfig) -> Self {
        Self {
            super_armor: true,
            riposte_on_poise_break: true,
            poise_stagger_s: cfg.poise_stagger_boss_s,
            hitstun_light_s: cfg.hitstun_boss_light_s,
            hitstun_heavy_s: cfg.hitstun_boss_heavy_s,
        }
    }
}
