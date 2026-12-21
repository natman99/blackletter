//! Roll triggers (VTT plan Phase 0): the seam the VTT's right-click
//! reaction menus query (plan §3.4). Like `zone_tags`, this is an
//! authored data seam — a pack or library override attaches triggers
//! to a feature/spell; the engine never infers them from prose.
//!
//! The window vocabulary is fixed against the vendored SRD text
//! (2026-12-21), quoting what each abstracts:
//!
//! - `AfterRollBeforeOutcome` — *Bardic Inspiration*: "can wait until
//!   after it rolls the d20 before deciding to use the Bardic
//!   Inspiration die, but must decide before the GM says whether the
//!   roll succeeds or fails."
//! - `OnAttackAgainstYou` — *Shield*: "a +5 bonus to AC, including
//!   against the triggering attack" (the reaction fires on the
//!   attack roll, before damage).
//! - `OnSpellCastWithinRange` — *Counterspell*: "attempt to interrupt
//!   a creature in the process of casting a spell."
//! - `OnTargetLeavesReach` — opportunity attacks (SRD "Making an
//!   Attack" / "Combat Movements": leaving reach provokes).
//! - `OnAllyRoll` — support reactions on an ally's roll (*Cutting
//!   Words* targets a roll an ally/foe makes; the SRD has no such
//!   row, so this window exists for pack content and is labeled
//!   non-SRD wherever it is used).
//!
//! The trigger's *resolution* (what the reaction does) stays with the
//! feature's existing `effects`/rolls; this enum only says WHEN the
//! feature may fire, which is all the projection layer needs to build
//! a legal/blocked reaction menu.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "schema")]
use schemars::JsonSchema;

use std::str::FromStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub enum RollTriggerWindow {
    AfterRollBeforeOutcome,
    OnAttackAgainstYou,
    OnSpellCastWithinRange,
    OnTargetLeavesReach,
    OnAllyRoll,
}

impl std::fmt::Display for RollTriggerWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            RollTriggerWindow::AfterRollBeforeOutcome => "after-roll",
            RollTriggerWindow::OnAttackAgainstYou => "on-attack-against-you",
            RollTriggerWindow::OnSpellCastWithinRange => "on-cast-in-range",
            RollTriggerWindow::OnTargetLeavesReach => "on-leaves-reach",
            RollTriggerWindow::OnAllyRoll => "on-ally-roll",
        };
        f.write_str(s)
    }
}

impl FromStr for RollTriggerWindow {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "after-roll" | "after-roll-before-outcome" => Ok(Self::AfterRollBeforeOutcome),
            "on-attack-against-you" => Ok(Self::OnAttackAgainstYou),
            "on-cast-in-range" => Ok(Self::OnSpellCastWithinRange),
            "on-leaves-reach" => Ok(Self::OnTargetLeavesReach),
            "on-ally-roll" => Ok(Self::OnAllyRoll),
            other => Err(format!("unknown roll trigger window `{other}`")),
        }
    }
}

/// One authored trigger on a feature or spell: when it may fire, and
/// the resource that pays for it (a meter name, a spell slot level,
/// or nothing — free reactions like opportunity attacks).
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct RollTrigger {
    pub window: RollTriggerWindow,
    /// Meter name (as `charge_meter` records it) that is spent, if the
    /// reaction costs a tracked use. `None` = costs the reaction
    /// itself only.
    #[cfg_attr(feature = "serde", serde(default))]
    pub cost_meter: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_fromstr_round_trip() {
        for w in [
            RollTriggerWindow::AfterRollBeforeOutcome,
            RollTriggerWindow::OnAttackAgainstYou,
            RollTriggerWindow::OnSpellCastWithinRange,
            RollTriggerWindow::OnTargetLeavesReach,
            RollTriggerWindow::OnAllyRoll,
        ] {
            assert_eq!(w.to_string().parse::<RollTriggerWindow>().unwrap(), w);
        }
        assert!("whenever".parse::<RollTriggerWindow>().is_err());
    }
}
