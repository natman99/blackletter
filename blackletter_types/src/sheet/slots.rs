//! The slots slice of `impl Character` (root: `sheet/mod.rs`).
//! Rust allows an inherent impl across sibling modules; `use
//! super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    /// Spell slots (spell level -> count): the override if set, else the
    /// SRD table for `caster_level`.
    #[must_use]
    pub fn spell_slots(&self) -> BTreeMap<i64, i64> {
        if let Some(v) = &self.spell_slots_override {
            let mut out = BTreeMap::new();
            for (i, &count) in v.iter().enumerate() {
                if count > 0 {
                    out.insert(i as i64 + 1, count);
                }
            }
            return out;
        }
        // SRD multiclass rule: "If you multiclass but have the
        // Spellcasting feature from only one class, you follow the rules
        // as described in that class" — single casters use their own
        // class table; the combined caster level only kicks in with two
        // or more Spellcasting classes.
        let casters: Vec<&crate::sheet::class::Class> = self
            .classes
            .classes
            .iter()
            .filter(|c| {
                !matches!(
                    c.class.caster_progression(),
                    crate::spell_slots::CasterProgression::None
                        | crate::spell_slots::CasterProgression::Pact
                )
            })
            .collect();
        if casters.len() == 1 {
            use crate::spell_slots::CasterProgression::*;
            let c = casters[0];
            return match c.class.caster_progression() {
                // Paladin/ranger 2014 tables ARE the full-caster rows at
                // ceil(level/2) (paladin 3: 3x1st, 5: 4/2, 9: 4/3/2,
                // 13: 4/3/3/1, 17: 4/3/3/3/1, 20: 4/3/3/3/2).
                Half => crate::spell_slots::full_caster_slots((c.level.0 + 1) / 2),
                Third => crate::spell_slots::artificer_slots(c.level.0),
                _ => crate::spell_slots::full_caster_slots(c.level.0),
            };
        }
        crate::spell_slots::full_caster_slots(self.caster_level())
    }

    /// Pact Magic (Warlock): (slot count, shared slot level).
    #[must_use]
    pub fn pact_slots(&self) -> Option<(i64, i64)> {
        let warlock_levels: i64 = self
            .classes
            .classes
            .iter()
            .filter(|c| c.class.caster_progression() == crate::spell_slots::CasterProgression::Pact)
            .map(|c| c.level.0)
            .sum();
        crate::spell_slots::pact_magic(warlock_levels)
    }

    /// Materialize spell slots as meters: `spell_slot_N` (long-rest
    /// restore) and `pact_slot_N` (short-rest restore, SRD Pact Magic).
    /// Manual meter edits persist as house rules until the next sync
    /// (same pattern as `skills.proficiency_bonus`).
    pub fn sync_spell_slots(&mut self) {
        let slots = self.spell_slots();
        for (level, count) in &slots {
            let name = format!("spell_slot_{level}");
            let m = self.meters.meters.entry(name.clone()).or_insert_with(|| {
                Meter::new(
                    name,
                    0,
                    RestoreTime {
                        short_rest: false,
                        long_rest: true,
                    },
                )
            });
            m.slot_number = *count as u32;
            m.spent = m.spent.min(m.slot_number);
            m.restore.long_rest = true;
        }
        self.meters.meters.retain(|name, _| {
            if let Some(lvl) = name.strip_prefix("spell_slot_") {
                slots.contains_key(&lvl.parse().unwrap_or(0))
            } else {
                true
            }
        });
        match self.pact_slots() {
            Some((count, level)) => {
                let name = format!("pact_slot_{level}");
                let m = self.meters.meters.entry(name.clone()).or_insert_with(|| {
                    Meter::new(
                        name,
                        0,
                        RestoreTime {
                            short_rest: true,
                            long_rest: true,
                        },
                    )
                });
                m.slot_number = count as u32;
                m.spent = m.spent.min(m.slot_number);
                m.restore.short_rest = true;
                // Pact slots collapse into ONE shared-level pool: when the
                // warlock's pact level advances, the old-level meter must
                // go (a level-14 warlock has 3x5th, not a museum of
                // pact_slot_1..pact_slot_5).
                self.meters.meters.retain(|mname, _| {
                    !mname.starts_with("pact_slot_") || mname == &format!("pact_slot_{level}")
                });
            }
            None => {
                self.meters
                    .meters
                    .retain(|name, _| !name.starts_with("pact_slot_"));
            }
        }
    }

    /// Spend one slot of the given spell level (classic or Pact).
    pub fn spend_spell_slot(&mut self, level: i64) -> bool {
        for name in [format!("spell_slot_{level}"), format!("pact_slot_{level}")] {
            if let Some(m) = self.meters.meters.get_mut(&name)
                && m.check()
            {
                m.spend();
                return true;
            }
        }
        false
    }

    // ---- death saving throws (Wiki/07 combat.md:440) ----
}
