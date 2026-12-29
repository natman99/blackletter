//! The derived slice of `impl Character` (root: `sheet/mod.rs`).
//! Rust allows an inherent impl across sibling modules; `use
//! super::*` keeps the root's imports in scope.

use super::*;

impl Character {
    pub fn ability_modifier(&self) -> i64 {
        self.ability_modifier_for(self.ability_modifier)
    }
    /// Ability modifier including any score bonuses granted by feats,
    /// items, features, or traits.
    pub fn ability_modifier_for(&self, score: Score) -> i64 {
        self.effective_modifier(score, &self.modifiers())
    }
    fn effective_modifier(&self, score: Score, m: &Modifiers) -> i64 {
        let total = self.ability_scores.get(&score).get() + m.score_bonus(score);
        (total - 10).div_euclid(2)
    }
    /// Attack bonus.
    /// Ability modifier + proficiency bonus.
    pub fn attack_bonus(&self) -> i32 {
        let f = self.ability_modifier_for(self.ability_modifier);
        self.skills.proficiency_bonus as i32 + f as i32
    }
    /// Spell attack bonus. Alias for `self.attack_bonus()`
    pub fn spell_bonus(&self) -> i32 {
        self.attack_bonus()
    }
    pub fn save_dc(&self) -> i64 {
        8 + self.skills.proficiency_bonus + self.ability_modifier_for(self.ability_modifier)
    }

    /// The ability a given spell uses for its attack roll / save DC.
    /// Resolution order (SRD: each class's spells ride that class's
    /// spellcasting ability, Wiki/02 class sections):
    /// 1. the spell's own `casting_ability` override (feats/homebrew),
    /// 2. the first class on this sheet that can cast the spell and has
    ///    a `spellcasting_ability` (for multiclass overlap the player
    ///    can pin the choice with the override),
    /// 3. the sheet's general `ability_modifier` as a fallback.
    #[must_use]
    pub fn spell_ability(&self, spell: &crate::spells::Spell) -> Score {
        if let Some(a) = spell.casting_ability {
            return a;
        }
        for ct in &spell.classes {
            if let Some(c) = self.classes.classes.iter().find(|c| &c.class == ct)
                && let Some(a) = c.spellcasting_ability
            {
                return a;
            }
        }
        self.ability_modifier
    }

    /// Save DC for one spell (per-class ability; multiclass-safe).
    #[must_use]
    pub fn spell_save_dc(&self, spell: &crate::spells::Spell) -> i64 {
        8 + self.skills.proficiency_bonus + self.ability_modifier_for(self.spell_ability(spell))
    }

    /// Attack bonus for one spell attack (per-class ability).
    #[must_use]
    pub fn spell_attack_bonus(&self, spell: &crate::spells::Spell) -> i64 {
        self.skills.proficiency_bonus + self.ability_modifier_for(self.spell_ability(spell))
    }

    /// SRD Character Advancement table (`Wiki/03:16-37`): total XP
    /// required to REACH a level. `None` past level 20.
    #[must_use]
    pub fn xp_for_level(level: i64) -> Option<i64> {
        const TABLE: [i64; 20] = [
            0, 300, 900, 2_700, 6_500, 14_000, 23_000, 34_000, 48_000, 64_000, 85_000, 100_000,
            120_000, 140_000, 165_000, 195_000, 225_000, 265_000, 305_000, 355_000,
        ];
        TABLE
            .get((level - 1).try_into().unwrap_or(usize::MAX))
            .copied()
    }

    /// XP needed to reach the next level, or `None` at level 20.
    #[must_use]
    pub fn xp_next_threshold(&self) -> Option<i64> {
        Self::xp_for_level(self.classes.total_level() + 1)
    }

    /// Suggestion only: enough XP banked for the next level. The sheet
    /// displays this; it never auto-levels (user ruling — many tables
    /// don't track XP at all, and a low total is not an error).
    #[must_use]
    pub fn xp_ready_to_level(&self) -> bool {
        self.xp_next_threshold().is_some_and(|t| self.xp >= t)
    }

    /// Extra attacks beyond the first, from the Extra Attack feature.
    /// SRD multiclassing (`Wiki/03:114`): versions from different classes
    /// DO NOT stack — "You can't make more than two attacks with this
    /// feature unless it says you do (as the fighter's version ...
    /// does)". So the strongest single source wins: fighter scales
    /// 5th->+1, 11th->+2, 20th->+3; every other class that grants the
    /// feature caps at +1.
    #[must_use]
    pub fn extra_attacks(&self) -> usize {
        let mut best = 0usize;
        for cl in &self.classes.classes {
            let n = match cl.class {
                ClassType::Fighter => match cl.level.0 {
                    l if l >= 20 => 3,
                    l if l >= 11 => 2,
                    l if l >= 5 => 1,
                    _ => 0,
                },
                _ => usize::from(self.has_grant("Extra Attack")),
            };
            best = best.max(n);
        }
        best
    }

    pub fn initiative(&self) -> i64 {
        let m = self.modifiers();
        self.initiative.get(&self.effective_scores()) + m.initiative
    }

    /// Aggregate every currently-granted effect (features, feats, equipped
    /// items, traits, active conditions). Never stored, so removing a grant
    /// can't leave residue behind.
    #[must_use]
    pub fn modifiers(&self) -> Modifiers {
        let mut m = Modifiers::default();
        for f in &self.features.inner {
            m.absorb(f);
        }
        for f in &self.feats {
            m.absorb(f);
        }
        for item in self.inventory.0.values() {
            if item.equipped {
                m.absorb(item);
            }
        }
        for t in &self.traits {
            m.absorb(t);
        }
        if let Some(race) = &self.race {
            m.absorb(race);
        }
        if let Some(bg) = &self.background {
            m.absorb(bg);
        }
        for c in &self.conditions.conditions {
            m.absorb_condition(c);
        }
        m.exhaustion_level = self.exhaustion;
        m.finish();
        m
    }

    /// The scores as they actually stand: the written base plus every
    /// score bonus the grant layer carries (the race row's racial bump,
    /// feats, items). `ability_scores` alone is what the player wrote
    /// down; anything that turns a score into a modifier, a heal, or a
    /// spell's MOD must read this instead (live check 2026-12-12: the
    /// Skills section read the base and showed a mountain dwarf's
    /// Athletics +5 where the roll itself returned +6).
    #[must_use]
    pub fn effective_scores(&self) -> AbilityScores {
        let m = self.modifiers();
        let mut s = self.ability_scores.clone();
        for score in Score::ALL {
            let base = s.get(&score).base;
            let entry = s.get_mut(&score);
            *entry = AbilityScore::new(base, m.score_bonus(score));
        }
        s
    }

    /// Skill check including granted bonuses, proficiencies, and expertise.
    #[must_use]
    pub fn skill_check(&self, skill: &Skill) -> i64 {
        let m = self.modifiers();
        let mut total = self.skills.check(skill, &self.effective_scores()) + m.skill_bonus(*skill);
        // Granted proficiency/expertise only add what the base sheet lacks.
        if m.has_proficiency(*skill) && !self.skills.proficiencies.contains(*skill) {
            total += self.skills.proficiency_bonus;
        }
        if m.has_expertise(*skill) && !self.skills.expertise.contains(*skill) {
            total += self.skills.proficiency_bonus;
        }
        total
    }

    /// Saving throw total including granted bonuses. Does not apply
    /// condition auto-fails; check `auto_fails_save` at the roll site.
    #[must_use]
    pub fn save_total(&self, score: &Score) -> i64 {
        let m = self.modifiers();
        self.saving_throws
            .check(score, &self.effective_scores(), &self.skills)
            + m.save_bonus(*score)
    }

    /// True if an active condition makes this save an automatic failure.
    #[must_use]
    pub fn auto_fails_save(&self, score: Score) -> bool {
        self.modifiers().auto_fails_save(score)
    }

    /// True if the sheet can currently be subjected to this condition.
    #[must_use]
    pub fn can_be_conditioned(&self, kind: &crate::condition::ConditionKind) -> bool {
        !self.modifiers().is_immune_to(kind)
    }

    #[must_use]
    pub fn can_take_actions(&self) -> bool {
        !self.modifiers().cant_take_actions
    }

    /// Effective armor class: the best armor formula in effect. WORN
    /// armor supplies base + Dex (capped; heavy armor takes no Dex at
    /// all). While not wearing armor, the best unarmored formula wins:
    /// plain 10, a feature base like Mage Armor's 13, or Unarmored
    /// Defense's 10 + Con/Wis (`AbilityAcBonus` folds into the plain-10
    /// formula only — it never stacks onto Mage Armor or armor). Flat AC
    /// bonuses (shields, rings) always stack; `armor_class.flat`
    /// overrides the formula outright (monsters, house rules).
    #[must_use]
    pub fn armor_class_total(&self) -> i64 {
        let m = self.modifiers();
        let dex = self.effective_modifier(Score::Dex, &m);
        let base = match self.armor_class.flat {
            Some(flat) => flat,
            None if m.wearing_armor => {
                let (base, cap) = m.best_armor();
                // Heavy armor (cap Some(0)) ignores the Dex modifier
                // ENTIRELY — a negative Dex does not lower AC (PHB:
                // "you take no bonus"; the modifier simply doesn't apply).
                let dex = match cap {
                    Some(0) => 0,
                    Some(c) => dex.min(c),
                    None => dex,
                };
                base + dex
            }
            None => {
                let ability_ac: i64 = m
                    .ability_ac_bonuses
                    .iter()
                    .map(|s| self.effective_modifier(*s, &m))
                    .sum();
                let (feature_base, _) = m.best_armor();
                feature_base.max(10 + ability_ac) + dex
            }
        };
        base + m.ac
    }

    /// Walking speed including granted speed bonuses.
    #[must_use]
    pub fn speed_total(&self) -> i64 {
        let m = self.modifiers();
        if m.speed_zero {
            0
        } else {
            let base = self
                .race
                .as_ref()
                .and_then(|r| r.speed)
                .unwrap_or(self.walking_speed.0);
            let total = base + m.speed;
            if m.speed_halved { total / 2 } else { total }
        }
    }
}
