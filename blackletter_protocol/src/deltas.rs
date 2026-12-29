//! Semantic sheet deltas (plan §"Sync & State"): the ONLY way combat
//! state moves on the wire. Whole-sheet pushes are forbidden — they
//! race. Each delta is commutative-friendly (the server applies them
//! in event-log order, single writer) and carries the sheet's
//! `combat_revision` expectation so stale retries are rejected rather
//! than double-applied. `build_revision` CAS rides [`SheetDelta`]
//! variants that touch structure (inventory edits), matching the
//! split-revision seam landed in Phase 0.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "d", rename_all = "kebab-case")]
pub enum SheetDelta {
    /// current += amount (negative = damage), clamped to [0..=max];
    /// `temp` adjusts the temp-HP pool (damage absorbs temp first —
    /// server-side rule, per 2014 PHB order of operations).
    AdjustHp {
        amount: i32,
        #[serde(default)]
        temp: i32,
    },
    /// Set max HP (temporary buffs like Heroism do NOT use this —
    /// they ride temp HP; this is for genuine max changes).
    SetMaxHp {
        max: i32,
    },
    /// Spend one slot at `level` (0 = pact magic slot index semantics
    /// are a later phase; SRD slots are level-keyed).
    SpendSlot {
        level: u8,
    },
    RestoreSlots {
        level: u8,
        #[serde(default)]
        all: bool,
    },
    /// Add/remove a condition by name (SRD condition names; the
    /// sheet's `conditions` field is name-keyed).
    AddCondition {
        name: String,
    },
    RemoveCondition {
        name: String,
    },
    /// Concentration broken (server-side after a failed CON save).
    BreakConcentration,
    /// Death saving throws: `success` picks the pool, `natural_20` /
    /// `natural_1` apply the SRD two-at-once rules.
    DeathSave {
        success: bool,
        #[serde(default)]
        natural_20: bool,
        #[serde(default)]
        natural_1: bool,
    },
    /// Exhaustion level set (absolute, 0..=6; SRD exhaustion is a
    /// level, not a stack).
    SetExhaustion {
        level: u8,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deltas_round_trip() {
        let ds = vec![
            SheetDelta::AdjustHp {
                amount: -7,
                temp: 0,
            },
            SheetDelta::SpendSlot { level: 3 },
            SheetDelta::DeathSave {
                success: false,
                natural_20: false,
                natural_1: true,
            },
            SheetDelta::AddCondition {
                name: "Restrained".into(),
            },
        ];
        for d in ds {
            let back: SheetDelta =
                serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
            assert_eq!(back, d);
        }
    }
}
