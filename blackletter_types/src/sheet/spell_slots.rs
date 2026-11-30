//! SRD spell slot progression tables (2014).
//!
//! Slot counts are DERIVED from class levels; `Character::spell_slots_override`
//! and direct meter edits are the house-rules seams.

use std::collections::BTreeMap;

/// How a class contributes to the spellcaster level table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum CasterProgression {
    #[default]
    None,
    /// Bard, Cleric, Druid, Sorcerer, Wizard.
    Full,
    /// Paladin, Ranger: half your class level, rounded up.
    Half,
    /// Artificer: one-third your class level, rounded up.
    Third,
    /// Warlock: Pact Magic, tracked separately from other casters.
    Pact,
}

/// Full caster slots by class level: `FULL_CASTER_TABLE[level-1]` is the
/// list of slot counts for spell levels 1,2,3,... (trailing zeros omitted).
/// Wiki/02 classes.md (Cleric table); identical across the full casters.
const FULL_CASTER_TABLE: [[i64; 9]; 20] = [
    [2, 0, 0, 0, 0, 0, 0, 0, 0],
    [3, 0, 0, 0, 0, 0, 0, 0, 0],
    [4, 2, 0, 0, 0, 0, 0, 0, 0],
    [4, 3, 0, 0, 0, 0, 0, 0, 0],
    [4, 3, 2, 0, 0, 0, 0, 0, 0],
    [4, 3, 3, 0, 0, 0, 0, 0, 0],
    [4, 3, 3, 1, 0, 0, 0, 0, 0],
    [4, 3, 3, 2, 0, 0, 0, 0, 0],
    [4, 3, 3, 3, 1, 0, 0, 0, 0],
    [4, 3, 3, 3, 2, 0, 0, 0, 0],
    [4, 3, 3, 3, 2, 1, 0, 0, 0],
    [4, 3, 3, 3, 2, 1, 0, 0, 0],
    [4, 3, 3, 3, 2, 1, 1, 0, 0],
    [4, 3, 3, 3, 2, 1, 1, 0, 0],
    [4, 3, 3, 3, 2, 1, 1, 1, 0],
    [4, 3, 3, 3, 2, 1, 1, 1, 0],
    [4, 3, 3, 3, 2, 1, 1, 1, 1],
    [4, 3, 3, 3, 3, 1, 1, 1, 1],
    [4, 3, 3, 3, 3, 2, 1, 1, 1],
    [4, 3, 3, 3, 3, 2, 2, 1, 1],
];

/// Pact Magic (Warlock): `PACT_TABLE[level-1] = (slot_count, slot_level)`.
/// PHB values. NOTE: the free SRD (and the vault's copy) has a known
/// transcription bug in the Slot Level column (it shows 5th/8th at high
/// levels and misaligns 12th-16th); the printed PHB is 3x5th at 11th-12th,
/// 3x6th at 13th-14th, 3x7th at 15th-16th, 4x9th at 17th-20th. PHB values
/// encoded here; `spell_slots_override` covers any other table.
const PACT_TABLE: [(i64, i64); 20] = [
    (1, 1),
    (2, 1),
    (2, 2),
    (2, 2),
    (2, 3),
    (2, 3),
    (2, 4),
    (2, 4),
    (2, 5),
    (2, 5),
    (3, 5),
    (3, 5),
    (3, 6),
    (3, 6),
    (3, 7),
    (3, 7),
    (4, 9),
    (4, 9),
    (4, 9),
    (4, 9),
];

/// Slots for a given effective caster level (1..=20): spell level -> count.
#[must_use]
pub fn full_caster_slots(level: i64) -> BTreeMap<i64, i64> {
    if level < 1 {
        // Not a caster at all: no slots, no clamping up to the level-1 row.
        return BTreeMap::new();
    }
    let level = level.min(20) as usize - 1;
    let mut out = BTreeMap::new();
    for (i, &count) in FULL_CASTER_TABLE[level].iter().enumerate() {
        if count > 0 {
            out.insert(i as i64 + 1, count);
        }
    }
    out
}

/// Pact Magic slots for a Warlock class level: (count, slot_level).
#[must_use]
pub fn pact_magic(level: i64) -> Option<(i64, i64)> {
    if level < 1 {
        return None;
    }
    Some(PACT_TABLE[level.clamp(1, 20) as usize - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_caster_cleric_table_srd() {
        // Wiki/02 classes.md cleric rows.
        assert_eq!(full_caster_slots(1).get(&1), Some(&2));
        assert_eq!(full_caster_slots(3).get(&2), Some(&2));
        assert_eq!(full_caster_slots(5).get(&3), Some(&2));
        assert_eq!(full_caster_slots(9).get(&5), Some(&1));
        assert_eq!(full_caster_slots(17).get(&9), Some(&1));
        assert_eq!(full_caster_slots(18).get(&5), Some(&3));
        assert_eq!(full_caster_slots(20).get(&7), Some(&2));
        // 7th-level slots start at 13th, 9th-level slots at 17th.
        assert_eq!(full_caster_slots(12).get(&7), None);
        assert_eq!(full_caster_slots(13).get(&7), Some(&1));
        assert_eq!(full_caster_slots(16).get(&9), None);
    }

    #[test]
    fn full_caster_high_levels_phb() {
        // PHB full-caster rows 18-20: the tail rows had 8th/9th-level
        // slots dropped (found via the tabletopbuilds wizard build —
        // a level-20 wizard must have 8th AND 9th slots).
        assert_eq!(full_caster_slots(18).get(&9), Some(&1));
        assert_eq!(full_caster_slots(19).get(&8), Some(&1));
        assert_eq!(full_caster_slots(19).get(&9), Some(&1));
        assert_eq!(full_caster_slots(20).get(&8), Some(&1));
        assert_eq!(full_caster_slots(20).get(&9), Some(&1));
    }

    #[test]
    fn non_casters_get_no_slots() {
        // A fighter (caster level 0) must NOT clamp up to the level-1
        // row — that phantom gave martials 2 level-1 slots.
        assert!(full_caster_slots(0).is_empty());
        assert!(full_caster_slots(-3).is_empty());
    }

    #[test]
    fn pact_magic_table_phb() {
        // PHB values (the SRD/vault Slot Level column is buggy).
        assert_eq!(pact_magic(1), Some((1, 1)));
        assert_eq!(pact_magic(3), Some((2, 2)));
        assert_eq!(pact_magic(9), Some((2, 5)));
        assert_eq!(pact_magic(11), Some((3, 5)));
        assert_eq!(pact_magic(12), Some((3, 5)));
        assert_eq!(pact_magic(13), Some((3, 6)));
        assert_eq!(pact_magic(15), Some((3, 7)));
        assert_eq!(pact_magic(17), Some((4, 9)));
        assert_eq!(pact_magic(20), Some((4, 9)));
        assert_eq!(pact_magic(0), None);
    }
}
