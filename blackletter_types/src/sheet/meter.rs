use std::collections::HashMap;

#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

#[cfg(feature = "rhai")]
use rhai::CustomType;

use crate::sheet::source::{HasSource, Source};

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
pub struct Meters {
    pub meters: HashMap<String, Meter>,
}

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// A meter item. These are for counting any restorable consumable resources including spell slots.
pub struct Meter {
    pub name: String,
    pub slot_number: u32,
    pub spent: u32,

    pub restore: RestoreTime,
    pub source: Option<Source>,
    /// Slot count tracks the sheet's proficiency bonus (synced by
    /// `Character::sync_grant_meters`); `slot_number` is the base count
    /// for non-scaled meters. Subclass features phrased "a number of times
    /// equal to your proficiency bonus" set this flag.
    pub pb_scaled: bool,
    /// Multiplier on the proficiency bonus when `pb_scaled` — resources
    /// phrased "twice your proficiency bonus" (Psi Warrior / Soulknife
    /// Psionic Energy dice) set 2. Ignored unless `pb_scaled`; a 0 value
    /// is treated as 1.
    #[cfg_attr(feature = "serde", serde(default = "default_pb_multiple"))]
    pub pb_multiple: u32,
    /// Added to the scaled slot count for `pb_scaled`/`level_scaled`
    /// meters (Healing Light's pool is 1 + warlock level). Clamped at 0.
    #[cfg_attr(feature = "serde", serde(default))]
    pub scale_offset: i32,
    /// Slot count tracks the sheet's levels in a named class index (e.g.
    /// `"sorcerer"` for sorcery points: points equal to sorcerer level,
    /// multiclass-correct), OR levels in a subclass whose index matches
    /// (subclass-keyed pools like the Celestial's Healing Light). Checked
    /// after `pb_scaled`; `slot_number` stays the base for sheets with no
    /// levels in that class or subclass.
    #[cfg_attr(feature = "serde", serde(default))]
    pub level_scaled: Option<String>,
    /// Tiered breakpoints for `level_scaled` meters whose pool does NOT
    /// grow one-per-level: entries `(at_class_level, uses)` ascending, e.g.
    /// Barbarian Rage `[(1,2),(3,3),(6,4),(12,5),(17,6)]` (2014 SRD) or
    /// Channel Divinity `[(2,1),(6,2),(17,3)]`. When non-empty and
    /// `level_scaled` matches, the slot count is the last tier whose
    /// breakpoint the sheet's levels in that class/subclass reach (below
    /// the first breakpoint the meter keeps its base `slot_number`).
    /// Ignored without `level_scaled`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub scale_table: Vec<LevelTier>,
    /// Slot count tracks the sheet's modifier for a named ability score,
    /// minimum 1 (Bardic Inspiration: "a number of times equal to your
    /// Charisma modifier (a minimum of once)"). Checked after
    /// `pb_scaled`/`level_scaled`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub ability_scaled: Option<crate::sheet::Score>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// One `scale_table` breakpoint: `uses` charges once a scaled
/// class/subclass reaches `at_level`.
pub struct LevelTier {
    pub at_level: i64,
    pub uses: u32,
}

fn default_pb_multiple() -> u32 {
    1
}

impl Meter {
    pub fn new(name: String, slot_number: u32, restore: RestoreTime) -> Self {
        Self {
            name,
            restore,
            slot_number,
            spent: 0,
            source: None,
            pb_scaled: false,
            pb_multiple: 1,
            scale_offset: 0,
            level_scaled: None,
            scale_table: Vec::new(),
            ability_scaled: None,
        }
    }

    /// Check if a meter slot is available.
    pub fn check(&self) -> bool {
        self.spent < self.slot_number
    }
    pub fn spend(&mut self) {
        if self.spent < self.slot_number {
            self.spent += 1;
        }
    }

    pub fn restore(&mut self) {
        self.spent = self.spent.saturating_sub(1);
    }
    /// Restore all spell slots.
    pub fn restore_all(&mut self) {
        self.spent = 0;
    }

    pub fn add(&mut self) {
        self.slot_number += 1;
    }

    pub fn remove(&mut self) {
        self.slot_number = self.slot_number.saturating_sub(1);
    }
}

impl HasSource for Meter {
    fn source(&self) -> Option<&Source> {
        self.source.as_ref()
    }

    fn add_source(&mut self, source: Source) {
        self.source = Some(source)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
/// When the slot is restored. These can both be false.
pub struct RestoreTime {
    /// Restore on short rest.
    pub short_rest: bool,
    /// Restore on long rest.
    pub long_rest: bool,
}

impl Default for RestoreTime {
    fn default() -> Self {
        Self {
            short_rest: false,
            long_rest: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spend_and_check() {
        let mut m = Meter::new("Ki".to_string(), 2, RestoreTime::default());
        assert!(m.check());
        m.spend();
        assert!(m.check());
        m.spend();
        assert!(!m.check());
        // Spending beyond the cap is a no-op, not an overflow.
        m.spend();
        assert_eq!(m.spent, 2);
    }

    #[test]
    fn test_restore_one_and_all() {
        let mut m = Meter::new("Ki".to_string(), 3, RestoreTime::default());
        for _ in 0..3 {
            m.spend();
        }
        // restore() recovers exactly one slot per call.
        m.restore();
        assert_eq!(m.spent, 2);
        m.restore_all();
        assert_eq!(m.spent, 0);
        // Restoring an unspent meter never underflows.
        m.restore();
        assert_eq!(m.spent, 0);
    }

    #[test]
    fn test_add_and_remove_slots() {
        let mut m = Meter::new("Rage".to_string(), 1, RestoreTime::default());
        m.add();
        assert_eq!(m.slot_number, 2);
        m.remove();
        m.remove();
        // remove() saturates at zero.
        assert_eq!(m.slot_number, 0);
        assert!(!m.check());
    }
}
