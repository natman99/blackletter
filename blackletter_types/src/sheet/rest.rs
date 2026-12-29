//! The rest slice of `impl Character` (root: `sheet/mod.rs`).
//! Rust allows an inherent impl across sibling modules; `use
//! super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    /// Spend one hit die from the given class to heal (SRD short-rest
    /// healing; the player chooses each die). `roll` = roll the die,
    /// otherwise take the average. Returns the amount healed.
    pub fn spend_hit_die(&mut self, class_index: usize, roll: bool) -> Option<i64> {
        let before = self.health.current;
        let scores = self.effective_scores();
        self.classes
            .heal(class_index, roll, &mut self.health, &scores);
        let healed = self.health.current - before;
        if self.health.current > 0 {
            self.death_saves = Default::default();
        }
        (healed > 0).then_some(healed)
    }

    /// SRD short rest: meters that restore on a short rest refill.
    /// Hit dice spending is a separate player choice (`spend_hit_die`).
    /// The casting mechanic of the character's (first) casting class, or
    /// `None` for a non-caster. SRD "Known and Prepared Spells"
    /// (`Wiki/08 spellcasting.md:23`).
    #[must_use]
    pub fn casting_mechanic(&self) -> Option<crate::sheet::class::CastingMechanic> {
        self.classes
            .classes
            .iter()
            .find_map(|c| c.class.casting_mechanic())
    }

    /// Flip a known spell's prepared flag. Returns the new value, or `None`
    /// when the sheet doesn't have that spell.
    pub fn toggle_prepared(&mut self, spell_name: &str) -> Option<bool> {
        let spell = self.spells.spells.get_mut(spell_name)?;
        spell.prepared = !spell.prepared;
        Some(spell.prepared)
    }

    /// Begin concentrating on a spell. SRD: "You can't concentrate on
    /// two spells at once" — the previous concentration breaks, and its
    /// name is returned so the UI can say so (`save_dc` is the caster's
    /// spell save DC, kept for display).
    pub fn start_concentration(
        &mut self,
        spell_name: impl Into<String>,
        save_dc: i64,
    ) -> Option<String> {
        let previous = self.concentrating.replace(Concentration {
            spell_name: spell_name.into(),
            save_dc,
        });
        previous.map(|c| c.spell_name)
    }

    /// End concentration voluntarily (SRD: "You can end concentration at
    /// any time (no action required)").
    pub fn end_concentration(&mut self) -> Option<Concentration> {
        self.concentrating.take()
    }

    /// Taking damage while concentrating forces a CON save: DC is 10 or
    /// half the damage, whichever is higher (SRD `Wiki/08
    /// spellcasting.md:128`). Returns `None` when nothing is being
    /// concentrated on; on a failed save the concentration is cleared
    /// and `broken` reports it.
    pub fn concentration_save(
        &mut self,
        rng: &mut impl rand::Rng,
        damage: i64,
    ) -> Option<ConcentrationSave> {
        let dc = 10.max(damage / 2);
        let outcome = self.roll_save(rng, Score::Con, crate::sheet::roll::Advantage::Normal);
        let broken = outcome.result.total < dc;
        let spell_name = self.concentrating.as_ref()?.spell_name.clone();
        if broken {
            self.concentrating = None;
        }
        Some(ConcentrationSave {
            spell_name,
            dc,
            outcome,
            broken,
        })
    }

    /// The "prepare spells" prompt is answered: the day's list is set.
    pub fn finish_spell_prep(&mut self) {
        self.needs_spell_prep = false;
    }

    pub fn short_rest(&mut self) {
        for m in self.meters.meters.values_mut() {
            if m.restore.short_rest {
                m.restore_all();
            }
        }
    }

    /// SRD (2014) long rest: regain all lost hit points, regain spent hit
    /// dice up to half your total (rounded up), and refill long-rest meters.
    pub fn long_rest(&mut self) {
        self.health.heal(self.health.max);
        // SRD: finishing a long rest reduces exhaustion by 1
        // (assuming food and drink; set `exhaustion` directly otherwise).
        self.exhaustion = self.exhaustion.saturating_sub(1);
        self.death_saves = Default::default();
        for c in &mut self.classes.classes {
            let spent = (c.max_healing_die - c.healing_die_remaining).max(0);
            let regained = spent.min((c.max_healing_die + 1) / 2);
            c.healing_die_remaining += regained;
        }
        for m in self.meters.meters.values_mut() {
            // A short-rest resource also recovers after a long rest
            // (SRD: "short or long rest"); both-false meters never auto-restore.
            if m.restore.long_rest || m.restore.short_rest {
                m.restore_all();
            }
        }

        // SRD: finishing a long rest restores spell slots (:35); prepared
        // casters must also choose a fresh list — flag it for the UI.
        if matches!(
            self.casting_mechanic(),
            Some(crate::sheet::class::CastingMechanic::Prepared)
                | Some(crate::sheet::class::CastingMechanic::PreparedWithSpellbook)
        ) {
            self.needs_spell_prep = true;
        }
    }

    pub fn passive_senses(&self) -> PassiveSenses {
        PassiveSenses {
            insight: 10 + self.skill_check(&Skill::Insight) + self.senses.insight_bonus,
            perception: 10 + self.skill_check(&Skill::Perception) + self.senses.perception_bonus,
            investigation: 10
                + self.skill_check(&Skill::Investigation)
                + self.senses.investigation_bonus,
        }
    }
}
