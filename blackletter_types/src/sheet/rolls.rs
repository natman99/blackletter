//! The rolls slice of `impl Character` (root: `sheet/mod.rs`).
//! Rust allows an inherent impl across sibling modules; `use
//! super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    /// Roll a d20 with `bonus`, applying the resolved advantage state.
    fn roll_d20(
        &self,
        rng: &mut impl rand::Rng,
        bonus: i64,
        advantage: crate::sheet::roll::Advantage,
    ) -> crate::sheet::roll::RollResult {
        crate::sheet::roll::Roll::new(&[crate::sheet::roll::Die::D20], bonus as i32)
            .roll(rng, advantage.to_modifier())
    }

    /// Ability check: granted bonuses folded in, condition disadvantage
    /// resolved, combined with any situational `extra` advantage.
    #[must_use]
    pub fn roll_check(
        &self,
        rng: &mut impl rand::Rng,
        skill: &Skill,
        extra: crate::sheet::roll::Advantage,
    ) -> RollOutcome {
        let m = self.modifiers();
        let advantage = m.check_advantage().combine(extra);
        let bonus = self.skill_check(skill);
        let result = self.roll_d20(rng, bonus, advantage);
        RollOutcome {
            result,
            bonus,
            advantage,
            auto_failed: false,
        }
    }

    /// Saving throw: condition auto-fails (Stunned et al.) and condition
    /// disadvantage (Restrained: Dex) are resolved here. Per the SRD an
    /// auto-fail needs no roll; the die is rolled anyway for transparency
    /// and `auto_failed` marks the outcome.
    #[must_use]
    pub fn roll_save(
        &self,
        rng: &mut impl rand::Rng,
        score: Score,
        extra: crate::sheet::roll::Advantage,
    ) -> RollOutcome {
        let m = self.modifiers();
        let advantage = m.save_advantage(score).combine(extra);
        let bonus = self.save_total(&score);
        let auto_failed = m.auto_fails_save(score);
        let result = self.roll_d20(rng, bonus, advantage);
        RollOutcome {
            result,
            bonus,
            advantage,
            auto_failed,
        }
    }

    /// Attack roll with the granted attack bonus. Crit detection:
    /// `result.is_critical_hit()` (natural 20), or any hit counts as a
    /// crit when the defender `auto_critical_against()` and the attacker
    /// is within 5 feet — the caller owns that context.
    #[must_use]
    pub fn roll_attack(
        &self,
        rng: &mut impl rand::Rng,
        extra: crate::sheet::roll::Advantage,
    ) -> RollOutcome {
        let m = self.modifiers();
        let advantage = m.attack_advantage().combine(extra);
        let bonus = self.attack_bonus() as i64;
        let result = self.roll_d20(rng, bonus, advantage);
        RollOutcome {
            result,
            bonus,
            advantage,
            auto_failed: false,
        }
    }

    /// True while melee attacks that hit this sheet within 5 feet are
    /// automatic critical hits (Paralyzed, Unconscious — SRD).
    #[must_use]
    pub fn auto_critical_against(&self) -> bool {
        self.modifiers().melee_auto_critical
    }

    // ---- spell slots (SRD-derived, overridable) ----

    /// Effective spellcaster level (PHB 2014 multiclass spellcasting,
    /// SRD "Spellcasting" multiclass rule): full levels + half your
    /// paladin/ranger levels ROUNDED DOWN + one-third your artificer
    /// levels rounded up (TCE). Only applies with 2+ Spellcasting
    /// classes; Pact Magic is tracked separately.
    #[must_use]
    pub fn caster_level(&self) -> i64 {
        use crate::spell_slots::CasterProgression::*;
        let mut level = 0i64;
        for c in &self.classes.classes {
            match c.class.caster_progression() {
                Full => level += c.level.0,
                Half => level += c.level.0 / 2,
                Third => level += (c.level.0 + 2) / 3,
                None | Pact => {}
            }
        }
        level
    }
}
