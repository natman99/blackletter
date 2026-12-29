//! The death/exhaustion/resistance slice of `impl Character` (root:
//! `sheet/mod.rs`). Rust allows an inherent impl across sibling
//! modules; `use super::*` keeps the root's imports in scope.
//! (Not to be confused with `sheet/death.rs`, the DeathSaveOutcome
//! type module.)

use super::*;

impl Character {
    /// Roll a death saving throw: d20 + `death_saves.bonus` only (SRD:
    /// not tied to an ability score). 10+ succeeds; natural 1 is two
    /// failures; natural 20 revives at 1 HP; three failures die; three
    /// successes stabilize.
    pub fn roll_death_save(
        &mut self,
        rng: &mut impl rand::Rng,
    ) -> (
        crate::sheet::roll::RollResult,
        crate::death::DeathSaveOutcome,
    ) {
        use crate::death::DeathSaveOutcome::*;
        if self.health.current > 0 {
            self.death_saves = Default::default();
        }
        let result = crate::sheet::roll::Roll::new(
            &[crate::sheet::roll::Die::D20],
            self.death_saves.bonus as i32,
        )
        .roll(rng, None);
        let nat = result.natural.unwrap_or(0);

        let outcome = if nat == 20 {
            self.health.current = 1;
            self.death_saves = Default::default();
            Revived
        } else {
            if nat == 1 {
                self.death_saves.failures += 2;
            } else if result.total >= 10 {
                self.death_saves.successes += 1;
            } else {
                self.death_saves.failures += 1;
            }
            if self.death_saves.failures >= 3 {
                Dead
            } else if self.death_saves.successes >= 3 {
                self.death_saves = Default::default();
                self.death_saves.stable = true;
                Stable
            } else if nat == 1 || result.total < 10 {
                Failure
            } else {
                Success
            }
        };
        (result, outcome)
    }

    /// SRD instant death (Wiki/07 combat.md:430): when damage reduces you
    /// to 0 hit points and the REMAINING damage equals or exceeds your hit
    /// point maximum, you die outright. Call with the damage dealt while
    /// still above 0 HP; on a massive hit this zeroes health and sets three
    /// failures (`is_dead()` becomes true). Returns whether it killed.
    pub fn check_instant_death(&mut self, dealt: i64) -> bool {
        if self.health.current > 0 && dealt - self.health.current >= self.max_health_total() {
            self.health.current = 0;
            self.death_saves.failures = 3;
            return true;
        }
        false
    }

    /// Damage taken at 0 HP: one death save failure (two on a crit), or
    /// instant death if the damage meets or exceeds max HP. Also breaks
    /// stability.
    pub fn damage_while_down(&mut self, damage: i64, critical: bool) {
        if self.health.current > 0 {
            return;
        }
        self.death_saves.stable = false;
        if damage >= self.max_health_total() {
            self.death_saves.failures = 3;
            return;
        }
        self.death_saves.failures += if critical { 2 } else { 1 };
    }

    #[must_use]
    pub fn is_dead(&self) -> bool {
        self.exhaustion >= 6 || self.death_saves.failures >= 3
    }

    pub fn reset_death_saves(&mut self) {
        self.death_saves = Default::default();
    }

    // ---- exhaustion (Wiki/12 conditions.md) ----

    /// Set exhaustion directly (house-rules seam); clamped to 6.
    pub fn set_exhaustion(&mut self, level: u8) {
        self.exhaustion = level.min(6);
    }

    /// Gain `n` levels of exhaustion; level 6 is death.
    pub fn add_exhaustion(&mut self, n: u8) {
        self.exhaustion = self.exhaustion.saturating_add(n).min(6);
    }

    /// How this character takes `kind` damage from a source that is
    /// `magical` or not.
    #[must_use]
    pub fn resistance_state(
        &self,
        kind: crate::damage::DamageType,
        magical: bool,
    ) -> crate::damage::ResistanceState {
        self.modifiers().resistance_state(kind, magical)
    }

    /// Reduce/double incoming damage per resistances (PHB 2014: half
    /// rounded down, double if vulnerable, zero if immune).
    #[must_use]
    pub fn apply_resistance(
        &self,
        kind: crate::damage::DamageType,
        magical: bool,
        amount: i64,
    ) -> i64 {
        self.resistance_state(kind, magical).apply(amount)
    }

    /// Whether the sheet can cover a spell's consumed material cost.
    /// Free components (cost 0) and non-consumed components always pass
    /// (the component-pouch abstraction: pay nothing, track nothing).
    #[must_use]
    pub fn can_afford_material(&self, spell: &spells::Spell) -> bool {
        match &spell.material {
            Some(m) if m.consumed && m.cost > 0 => self.purse.total_cp() >= m.cost * 100,
            _ => true,
        }
    }

    /// Deduct a consumed material component's cost from gold. Returns
    /// false and pays nothing if the cost can't be covered.
    pub fn pay_material_cost(&mut self, spell: &spells::Spell) -> bool {
        match &spell.material {
            Some(m) if m.consumed && m.cost > 0 => self
                .purse
                .pay_cp(m.cost * 100, &format!("Component: {}", spell.name))
                .is_ok(),
            _ => true,
        }
    }

    /// Fold a pre-purse save's `"gold": N` into the purse (load sites
    /// call this right after deserializing; the compat field is never
    /// written back).
    pub fn migrate_currency(&mut self) {
        if self.legacy_gold != 0 {
            self.purse.gp += self.legacy_gold;
            self.purse
                .push_ledger(self.legacy_gold * 100, "Migrated legacy gold");
            self.legacy_gold = 0;
        }
    }
}
