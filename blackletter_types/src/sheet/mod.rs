#[cfg(feature = "rhai")]
use rhai::CustomType;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use std::{collections::BTreeMap, fmt::Display};
use strum::EnumString;

pub mod ability_score;
pub mod background;
pub mod class;
pub mod companion;
mod hit_points;
mod item;
pub mod roll;
pub mod skills;
pub mod spells;

pub mod condition;
pub mod damage;
pub mod death;
pub mod diff;
pub mod feat;
pub mod feature;
pub mod grant;
pub mod language;
// Corpus-driven (the database modules it reads are serde-gated), so the
// whole module rides the same feature — standalone `cargo test -p
// blackletter_types` must not depend on workspace feature unification.
#[cfg(feature = "serde")]
pub mod levelup;
pub mod lore;
pub mod meter;
pub mod proficiencies;
pub mod purse;
pub mod race;
pub mod saving_throws;
pub mod senses;
pub mod source;
pub mod spell_slots;
pub mod traits;

pub use background::Background;
pub use hit_points::HitPoints;
pub use item::Item;

use ability_score::AbilityScore;

use crate::{
    class::{Class, Classes, Level},
    condition::{Condition, Conditions},
    feat::Feat,
    feature::Features,
    grant::Modifiers,
    language::Languages,
    lore::Lore,
    meter::{Meter, Meters, RestoreTime},
    race::Race,
    saving_throws::SavingThrows,
    senses::Senses,
    sheet::{
        class::ClassType,
        skills::{Skill, Skills},
        spells::Spells,
    },
    traits::Trait,
};

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]

pub struct Character {
    pub name: String,
    pub race: Option<Race>,
    /// The purse: coins by denomination, gems/art objects, and the
    /// transaction ledger. Pays consumed material component costs.
    #[cfg_attr(feature = "serde", serde(default))]
    pub purse: purse::Purse,
    /// Pre-purse saves carry `"gold": N`; folded into `purse.gp` by
    /// `migrate_currency` at every load site, never written back.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing, rename = "gold"))]
    pub legacy_gold: i64,
    pub classes: Classes,
    pub initiative: Initiative,
    pub armor_class: ArmorClass,
    pub health: HitPoints,
    pub inventory: Inventory,
    pub ability_scores: AbilityScores,
    pub skills: Skills,
    pub saving_throws: SavingThrows,
    /// Typed weapon/armor/tool proficiencies (skills and saves have
    /// their own fields). `specific` is the homebrew seam — free-form.
    #[cfg_attr(feature = "serde", serde(default))]
    pub proficiencies: proficiencies::Proficiencies,
    /// Experience points. TRACKED, NOT ENFORCED (user ruling): the sheet
    /// suggests level-ups from the SRD advancement table but never forces
    /// one, and a low XP total for the level is fine (XP-less tables).
    #[cfg_attr(feature = "serde", serde(default))]
    pub xp: i64,
    pub spells: Spells,
    pub senses: Senses,
    pub features: Features,
    pub feats: Vec<Feat>,
    pub traits: Vec<Trait>,
    pub ability_modifier: Score,
    pub meters: Meters,
    pub lore: Lore,
    pub walking_speed: WalkingSpeed,
    pub languages: Languages,
    pub conditions: Conditions,
    pub death_saves: crate::death::DeathSaves,
    /// Exhaustion level 0..=6 (SRD). Set directly for house rules; the
    /// effects are derived in `Modifiers::finish`.
    pub exhaustion: u8,
    /// The character's background, if chosen. Its mechanical effects
    /// (skill proficiencies) flow through `modifiers()` like other grants.
    #[cfg_attr(feature = "serde", serde(default))]
    pub background: Option<Background>,
    /// The spell currently being concentrated on, if any. SRD
    /// "Concentration" (`Wiki/08 spellcasting.md:120-129`): casting
    /// another concentration spell breaks the old; damage forces a CON
    /// save vs DC 10 or half the damage (min 10).
    #[cfg_attr(feature = "serde", serde(default))]
    pub concentrating: Option<Concentration>,
    /// Set by `long_rest` for prepared casters: the day's prepared list is
    /// spent and the UI should prompt "prepare spells" (SRD: a wizard
    /// needs 1 minute of prayer after a long rest to prepare; a cleric
    /// prepares after finishing a long rest). Plain bookkeeping — no
    /// timer modeling. Cleared by `finish_spell_prep`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub needs_spell_prep: bool,
    /// House-rules seam for spell slots: slot counts for spell levels
    /// 1..=9 (index 0 = 1st level). When set, replaces the derived table
    /// until cleared; Pact Magic is unaffected (edit its meter directly).
    pub spell_slots_override: Option<Vec<i64>>,
    /// Provenance ledger (provenance plan, Phase 2): one entry per
    /// class level ENTERED via the level-up flow, recording exactly what
    /// that level gave — HP, class/subclass features, ASI bumps, and any
    /// feat taken instead of the bumps. Level-down consumes the entry,
    /// so revocation is exact even for rolled HP and feat swaps; a bare
    /// level number cannot reconstruct any of that.
    #[cfg_attr(feature = "serde", serde(default))]
    pub level_grants: Vec<LevelGrant>,
    /// Expanded-table spell swaps (Clockwork Magic's clause): each pair
    /// records that a spell the subclass's expanded table would grant
    /// was replaced at learning time. `grant_subclass_spells` honours
    /// these — without the record, the next level-up's retroactive
    /// table grant silently resurrects the swapped-out spell.
    #[cfg_attr(feature = "serde", serde(default))]
    pub expanded_swaps: Vec<ExpandedSwap>,
    /// Owner-linked creatures granted by features (drake companion, steel
    /// defender). Only identity, HP, summon state and the companion's own
    /// meters are stored; its numbers are formulas over this sheet and are
    /// recomputed by `companion::CompanionStats::compute`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub companions: companion::Companions,
    /// The build spec this character was created from, when it was built
    /// by the wizard or the CLI (workshop plan): the reproducible
    /// recipe the Planner branches from. Sheets predating it, or edited
    /// outside the build path, carry `None` and get reconstructed
    /// speculatively (`spec_from_sheet`).
    #[cfg(feature = "serde")]
    #[cfg_attr(feature = "serde", serde(default))]
    pub spec: Option<crate::build::BuildSpec>,
    /// VTT sync (VTT plan Phase 0): bumped by every combat-state change
    /// (HP, temp HP, spell slots, conditions, concentration, death
    /// saves). The server mutates it only through commutative semantic
    /// deltas (`AdjustHp`, `SpendSlot`, …) — never full-sheet pushes.
    #[cfg_attr(feature = "serde", serde(default))]
    pub combat_revision: u64,
    /// VTT sync: bumped by every structural edit (Workshop `BuildSpec`
    /// commits, inventory/feat changes). Writes against a running table
    /// carry `expected_build_revision` and are rejected on mismatch —
    /// the Compare-and-Swap that makes two-way sync overwrite-free.
    #[cfg_attr(feature = "serde", serde(default))]
    pub build_revision: u64,
    /// VTT plan Phase 0: how this character's token presents on the
    /// table. Senses are NOT duplicated here — the sheet's `senses`
    /// field is the single source (darkvision etc. already flow
    /// through it); this struct holds only what the sheet otherwise
    /// lacks.
    #[cfg_attr(feature = "serde", serde(default))]
    pub token: TokenDefaults,
}

/// Token presentation defaults (VTT plan Phase 0). All optional:
/// the table falls back to race size and a generated portrait when
/// unset, so sheets predating the field behave sanely.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct TokenDefaults {
    /// blake3 hex of the token art file, if the owner picked one.
    /// Content-addressed like the corpus manifest, so art syncs with
    /// the same fetch-by-hash flow.
    #[cfg_attr(feature = "serde", serde(default))]
    pub art_hash: Option<String>,
    /// Footprint override in 5-ft squares (SRD sizes give the default:
    /// Tiny 2.5, Sm/Md 5, La 10, Hu 15, Gg 20 — the table derives it
    /// from race size unless this says otherwise, e.g. a Small race
    /// squeezed through a duct at 1 square).
    #[cfg_attr(feature = "serde", serde(default))]
    pub footprint_squares: Option<u8>,
    /// Light the token emits: radius in feet, bright then dim
    /// (SRD light: torch 20 ft bright, 20 more dim). `None` = none.
    #[cfg_attr(feature = "serde", serde(default))]
    pub light: Option<TokenLight>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct TokenLight {
    pub bright_ft: u16,
    pub dim_ft: u16,
}

/// One expanded-table swap: `from` is the table spell (index or name),
/// `to` the replacement learned instead. Legality is enforced where the
/// swap is made (build validation / the sheet's swap flow), not here.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct ExpandedSwap {
    pub from: String,
    pub to: String,
}

/// Provenance for one class level entered. Keyed by `class_pos` (the
/// slot in the class stack) because the same class can legitimately
/// appear twice in a multiclass; `class_index` rides along for display.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
pub struct LevelGrant {
    /// Slot in `classes.classes` this level belongs to.
    pub class_pos: usize,
    /// Corpus class index, e.g. "fighter" (display only).
    pub class_index: String,
    /// The class level that was entered (the level this entry describes).
    pub level: i64,
    /// HP added to `health.max`/`current` by this level (rolled or fixed).
    pub hp: i64,
    /// Class features granted at exactly this level (newly added only).
    pub feature_names: Vec<String>,
    /// Subclass features granted at exactly this level.
    pub subclass_feature_names: Vec<String>,
    /// ASI bumps applied to score bases, e.g. `[(Str, 2)]`.
    pub deltas: Vec<(Score, i64)>,
    /// Feat name when the ASI was taken as a feat instead.
    pub feat: Option<String>,
    /// Features this level SUPERSEDED (a tiered grant replacing a
    /// lower tier: Bardic Inspiration (d6) -> (d8) at 5th). Re-added
    /// verbatim when this level is revoked, so a level-down never
    /// strands the sheet without the resource.
    #[cfg_attr(feature = "serde", serde(default))]
    pub superseded_features: Vec<crate::feature::Feature>,
}

/// Split a tiered charge-meter name: `"X (4 uses)"` / `"X (2/rest)"`
/// -> `("X", 4)` / `("X", 2)`. `None` for un-tiered names.
fn meter_tier(name: &str) -> Option<(&str, u32)> {
    if !name.ends_with(')') {
        return None;
    }
    let open = name.rfind(" (")?;
    let tail = &name[open + 2..name.len() - 1];
    let (num, word) = tail.split_once(' ').or_else(|| tail.split_once('/'))?;
    if !matches!(word, "use" | "uses" | "rest") {
        return None;
    }
    Some((&name[..open], num.parse().ok()?))
}

/// Tiered SRD feature names: "Bardic Inspiration (d8)",
/// "Action Surge (1 use)", "Channel Divinity (2/rest)" ->
/// ("Bardic Inspiration", 8) / ("Action Surge", 1) / ("Channel
/// Divinity", 2). The SRD 2014 models scaling dice (bardic
/// inspiration) and scaling use counts as SEPARATE per-tier
/// features; the sheet keeps only the highest tier granted.
/// Ordinal: die face for dice, the count otherwise.
pub(crate) fn feature_tier(name: &str) -> Option<(String, u32)> {
    if !name.ends_with(')') {
        return None;
    }
    let open = name.rfind(" (")?;
    let tail = &name[open + 2..name.len() - 1];
    if let Some(die) = tail.strip_prefix('d')
        && let Ok(face) = die.parse::<u32>()
        && matches!(face, 4 | 6 | 8 | 10 | 12)
    {
        return Some((name[..open].to_string(), face));
    }
    let (base, ord) = meter_tier(name)?;
    Some((base.to_string(), ord))
}

impl Character {
    pub fn new(
        name: String,
        level: i64,
        health: HitPoints,
        class: ClassType,
        ability_scores: AbilityScores,
    ) -> Self {
        let mut sheet = Self {
            name,
            health,
            needs_spell_prep: false,
            concentrating: None,
            level_grants: Vec::new(),
            expanded_swaps: Vec::new(),
            companions: Default::default(),
            combat_revision: 0,
            build_revision: 0,
            token: TokenDefaults::default(),
            #[cfg(feature = "serde")]
            spec: None,
            background: None,
            classes: Classes {
                classes: vec![Class {
                    spellcasting_ability: None,
                    level: Level(level),
                    hit_dice: class.get_hit_dice(),
                    health_bonus_per_level: 0,
                    class,
                    healing_die_remaining: level,
                    subclass: String::new(),
                    max_healing_die: level,
                }],
            },
            skills: Skills::default(),
            proficiencies: Default::default(),
            xp: 0,
            inventory: Default::default(),
            spells: Default::default(),
            senses: Default::default(),
            initiative: Default::default(),
            armor_class: ArmorClass::new(&ability_scores),
            ability_modifier: Score::Str,
            meters: Default::default(),
            features: Default::default(),
            race: Some(Race::new("Elf")),
            purse: purse::Purse::default(),
            legacy_gold: 0,
            lore: Default::default(),
            walking_speed: Default::default(),
            languages: Default::default(),
            conditions: Default::default(),
            feats: Vec::new(),
            traits: Vec::new(),
            death_saves: Default::default(),
            exhaustion: 0,
            spell_slots_override: None,
            ability_scores,
            saving_throws: Default::default(),
        };
        sheet.sync_proficiency_bonus();
        sheet
    }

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

    /// Add a feature grant (its `Effect::Meter` grants materialize into
    /// live meters immediately).
    /// Add a feature. A TIERED name ("Bardic Inspiration (d8)")
    /// supersedes lower tiers of the same base ("… (d6)"): the SRD
    /// grants scaling dice and use counts as separate per-tier
    /// features, and the sheet shows only the current tier. Returns
    /// the superseded features so the caller's provenance ledger can
    /// re-add them on a level-down.
    pub fn add_feature(
        &mut self,
        feature: crate::feature::Feature,
    ) -> Vec<crate::feature::Feature> {
        let superseded = match feature_tier(&feature.name) {
            Some((base, tier)) => {
                let gone: Vec<_> = self
                    .features
                    .inner
                    .iter()
                    .filter(|f| feature_tier(&f.name).is_some_and(|(b, t)| b == base && t < tier))
                    .cloned()
                    .collect();
                self.features.inner.retain(|f| {
                    !(feature_tier(&f.name).is_some_and(|(b, t)| b == base && t < tier))
                });
                gone
            }
            None => Vec::new(),
        };
        self.features.inner.push(feature);
        self.sync_grant_meters();
        superseded
    }
    /// A re-granted feature name (the paladin class row grants a generic
    /// "Channel Divinity"; the oath row refines it with the metered pool)
    /// merges its `Effect::Meter` grants into the existing feature instead
    /// of being discarded by name-dedup. Deduped by meter name.
    pub fn merge_feature_meters(&mut self, name: &str, effects: &[crate::feature::Effect]) {
        let mut merged = false;
        if let Some(f) = self.features.inner.iter_mut().find(|f| f.name == name) {
            for e in effects {
                if let crate::feature::Effect::Meter(m) = e
                    && !f.effects.iter().any(|existing| {
                        matches!(existing,
                            crate::feature::Effect::Meter(em) if em.name == m.name)
                    })
                {
                    f.effects.push(e.clone());
                    merged = true;
                }
            }
        }
        if merged {
            self.sync_grant_meters();
        }
    }
    /// Add a feat grant.
    pub fn add_feat(&mut self, feat: Feat) {
        self.feats.push(feat);
        self.sync_grant_meters();
    }
    /// Attach the feat name to the ledger entry for `class_pos` at
    /// `level` (the level-up flow calls this after `add_feat`, since
    /// the corpus lookup lives outside the sheet).
    pub fn tag_level_feat(&mut self, class_pos: usize, level: i64, feat: &str) {
        if let Some(g) = self
            .level_grants
            .iter_mut()
            .find(|g| g.class_pos == class_pos && g.level == level)
        {
            g.feat = Some(feat.to_string());
        }
    }
    /// Revoke everything the ledger says `class_pos` gained on entering
    /// `level`: HP, class + subclass features, ASI bumps, and any feat
    /// taken instead. Returns the consumed entry — `None` when that
    /// level has no ledger entry (a level granted outside the level-up
    /// flow, or a sheet predating the ledger, in which case there is
    /// nothing to revoke honestly).
    pub fn revoke_level_grants(&mut self, class_pos: usize, level: i64) -> Option<LevelGrant> {
        let i = self
            .level_grants
            .iter()
            .position(|g| g.class_pos == class_pos && g.level == level)?;
        let grant = self.level_grants.remove(i);
        self.health.max = (self.health.max - grant.hp).max(1);
        self.health.current = self.health.current.min(self.health.max);
        for (score, n) in &grant.deltas {
            let s = self.ability_scores.get_mut(score);
            s.base = (s.base - n).max(1);
        }
        for name in grant
            .feature_names
            .iter()
            .chain(&grant.subclass_feature_names)
        {
            self.features.inner.retain(|f| &f.name != name);
        }
        if let Some(name) = &grant.feat {
            self.feats.retain(|f| &f.name != name);
        }
        // The tier this level replaced comes back: level 5 -> 4 puts
        // "Bardic Inspiration (d6)" back on the sheet.
        for f in grant.superseded_features.clone() {
            if !self.features.inner.iter().any(|cur| cur.name == f.name) {
                self.features.inner.push(f);
            }
        }
        self.prune_grant_meters();
        self.sync_health_bonuses();
        Some(grant)
    }
    /// A class was removed from slot `removed_pos`: ledger entries for
    /// it are dropped, and every higher slot's `class_pos` shifts down
    /// so the ledger keeps pointing at the right class.
    pub fn shift_class_pos_after_removal(&mut self, removed_pos: usize) {
        self.level_grants.retain(|g| g.class_pos != removed_pos);
        for g in &mut self.level_grants {
            if g.class_pos > removed_pos {
                g.class_pos -= 1;
            }
        }
    }
    /// Add a trait grant.
    pub fn add_trait(&mut self, trait_: Trait) {
        self.traits.push(trait_);
        self.sync_grant_meters();
    }
    /// Add a condition (respects condition immunities; returns whether it
    /// was applied).
    pub fn add_condition(&mut self, condition: Condition) -> bool {
        if !self.can_be_conditioned(&condition.kind) {
            return false;
        }
        self.conditions.conditions.push(condition);
        true
    }
    /// Equip an inventory item by name so its effects count.
    pub fn equip(&mut self, name: &str) -> bool {
        match self.inventory.0.get_mut(name) {
            Some(item) => {
                item.equipped = true;
                true
            }
            None => false,
        }
    }
    /// Unequip an inventory item by name, revoking its effects.
    pub fn unequip(&mut self, name: &str) -> bool {
        match self.inventory.0.get_mut(name) {
            Some(item) if item.equipped => {
                item.equipped = false;
                true
            }
            _ => false,
        }
    }
    /// Remove the first grant matching `name` (case-insensitive): feature,
    /// feat, trait, or condition. Equipped items are unequipped rather than
    /// deleted. Returns whether anything was removed.
    pub fn remove_grant(&mut self, name: &str) -> bool {
        if let Some(i) = self
            .features
            .inner
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
        {
            self.features.inner.remove(i);
            self.prune_grant_meters();
            return true;
        }
        if let Some(i) = self
            .feats
            .iter()
            .position(|f| f.name.eq_ignore_ascii_case(name))
        {
            self.feats.remove(i);
            self.prune_grant_meters();
            return true;
        }
        if let Some(i) = self
            .traits
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(name))
        {
            self.traits.remove(i);
            self.prune_grant_meters();
            return true;
        }
        if let Some(i) = self
            .conditions
            .conditions
            .iter()
            .position(|c| c.kind.to_string().eq_ignore_ascii_case(name))
        {
            self.conditions.conditions.remove(i);
            return true;
        }
        // Items: match the inventory key case-insensitively, then unequip.
        if let Some(key) = self
            .inventory
            .0
            .keys()
            .find(|k| k.eq_ignore_ascii_case(name))
            .cloned()
        {
            return self.unequip(&key);
        }
        false
    }
    /// Whether any grant (feature, feat, trait, condition, equipped item)
    /// matches `name` (case-insensitive).
    #[must_use]
    pub fn has_grant(&self, name: &str) -> bool {
        self.features
            .inner
            .iter()
            .any(|f| f.name.eq_ignore_ascii_case(name))
            || self.feats.iter().any(|f| f.name.eq_ignore_ascii_case(name))
            || self
                .traits
                .iter()
                .any(|t| t.name.eq_ignore_ascii_case(name))
            || self
                .conditions
                .conditions
                .iter()
                .any(|c| c.kind.to_string().eq_ignore_ascii_case(name))
            || self
                .inventory
                .0
                .values()
                .any(|i| i.equipped && i.name.eq_ignore_ascii_case(name))
    }

    /// Advance condition durations by one turn, removing expired ones.
    pub fn tick_conditions(&mut self) {
        for c in &mut self.conditions.conditions {
            c.tick();
        }
        self.conditions.conditions.retain(|c| c.duration != 0);
    }

    // ---- d20 rolls resolved against the sheet ----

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

    /// Max hit points including exhaustion's level-4 halving.
    #[must_use]
    pub fn max_health_total(&self) -> i64 {
        let m = self.modifiers();
        if m.max_hp_halved {
            self.health.max / 2
        } else {
            self.health.max
        }
    }

    /// Refresh `skills.proficiency_bonus` from the SRD table for the
    /// character's total level. Call after any level change; a manually
    /// set value is treated as a house-rules override until the next sync.
    pub fn sync_proficiency_bonus(&mut self) {
        self.skills.proficiency_bonus = self.classes.proficiency_bonus();
        // PB-scaled grant meters ("uses = your proficiency bonus") follow.
        self.sync_grant_meters();
    }

    /// Reconcile max HP with absorbed `HealthBonusPerLevel` grants
    /// (Tough: +2 per character level). Retroactive on acquisition and
    /// reversed on revoke: the applied amount is tracked in
    /// `health.health_bonus_applied`, so the sync is idempotent. Call
    /// after any grant/revoke that can change the modifier sum, and
    /// after level changes.
    pub fn sync_health_bonuses(&mut self) {
        let hpl = self.modifiers().health_bonus_per_level;
        let total_level: i64 = self.classes.classes.iter().map(|cl| cl.get_level()).sum();
        let want = hpl * total_level;
        let delta = want - self.health.health_bonus_applied;
        self.health.max = (self.health.max + delta).max(1);
        self.health.current = (self.health.current + delta).max(0).min(self.health.max);
        self.health.health_bonus_applied = want;
    }

    /// Materialize `Effect::Meter` grants (features/feats/traits/items) into
    /// the live `meters` map — the wiring that makes a feat or subclass
    /// feature's resource pool spendable and rest-restorable. Spent state
    /// persists across syncs; slot counts follow the grant, and
    /// `pb_scaled` meters track proficiency bonus. Meters left behind by a
    /// removed grant linger (they may carry manual edits); delete them
    /// directly from `meters` if unwanted.
    pub fn sync_grant_meters(&mut self) {
        // Same-name grants are ONE pool, never stacked: the SRD
        // multiclass rule for Channel Divinity ("getting the feature
        // again doesn't give you an additional use of it. You gain
        // additional uses only when you reach a class level that
        // explicitly grants them") generalizes — a cleric 6/paladin 4
        // has 2 CD uses (the cleric tier), not 2+1 and not whichever
        // grant happened to sync last. The grant whose computed count
        // is highest owns the pool's metadata.
        let grants = self.modifiers().meters;
        let mut best: std::collections::BTreeMap<&str, (u32, &Meter)> =
            std::collections::BTreeMap::new();
        for grant in &grants {
            let mut count = grant.slot_number;
            if grant.pb_scaled {
                count = (self.skills.proficiency_bonus.max(0) as u32)
                    .saturating_mul(grant.pb_multiple.max(1));
            } else if let Some(cls) = grant.level_scaled.as_deref() {
                let levels: u32 = self
                    .classes
                    .classes
                    .iter()
                    .filter(|c| c.class.index() == cls || c.subclass == cls)
                    .map(|c| c.level.0.max(0) as u32)
                    .sum();
                if !grant.scale_table.is_empty() {
                    // Tiered pool (Rage, Channel Divinity): the count is
                    // the last breakpoint the class levels reach.
                    count = grant
                        .scale_table
                        .iter()
                        .filter(|t| (t.at_level.max(0) as u32) <= levels)
                        .map(|t| t.uses)
                        .next_back()
                        .unwrap_or(grant.slot_number);
                } else if levels > 0 {
                    count = levels;
                }
            } else if let Some(score) = grant.ability_scaled {
                // Charisma-modifier pools (Bardic Inspiration): the
                // modifier, minimum one use.
                count = self.ability_modifier_for(score).max(1) as u32;
            }
            if grant.pb_scaled || grant.level_scaled.is_some() || grant.ability_scaled.is_some() {
                count = (count as i64 + grant.scale_offset as i64).max(0) as u32;
            }
            match best.get(grant.name.as_str()) {
                Some((c, _)) if *c >= count => {}
                _ => {
                    best.insert(grant.name.as_str(), (count, grant));
                }
            }
        }
        for (name, (count, grant)) in best {
            let entry = self
                .meters
                .meters
                .entry(name.to_string())
                .or_insert_with(|| grant.clone());
            entry.restore = grant.restore;
            entry.pb_scaled = grant.pb_scaled;
            entry.level_scaled = grant.level_scaled.clone();
            entry.scale_table = grant.scale_table.clone();
            entry.ability_scaled = grant.ability_scaled;
            entry.slot_number = count;
            entry.spent = entry.spent.min(entry.slot_number);
        }
        // Tiered feature-name meters ("Combat Superiority (4 uses)" ->
        // "(5 uses)", "Channel Divinity (1/rest)" -> "(2/rest)") are
        // upgrades of ONE resource, not extra pools: keep only the
        // highest tier present and drop the superseded siblings. A plain
        // "X" meter that carries scaling metadata (scale_table etc.) is
        // the authoritative pool — it folds the SRD's static "(N/rest)"
        // name-parsed siblings into itself.
        let mut best: std::collections::BTreeMap<String, (u32, bool)> =
            std::collections::BTreeMap::new();
        for (name, m) in &self.meters.meters {
            match meter_tier(name) {
                Some((base, tier)) => {
                    let e = best.entry(base.to_string()).or_insert((0, false));
                    e.0 = e.0.max(tier);
                }
                None if self
                    .meters
                    .meters
                    .keys()
                    .any(|k| meter_tier(k).is_some_and(|(b, _)| b == name.as_str())) =>
                {
                    let scaled =
                        m.pb_scaled || m.level_scaled.is_some() || !m.scale_table.is_empty();
                    if scaled {
                        let e = best.entry(name.clone()).or_insert((0, false));
                        e.1 = true;
                    }
                }
                None => {}
            }
        }
        self.meters.meters.retain(|name, m| match meter_tier(name) {
            Some((base, tier)) => match best.get(base) {
                Some((b, plain_scaled)) => {
                    if *plain_scaled {
                        false
                    } else {
                        *b == tier
                    }
                }
                None => true,
            },
            None => {
                // Drop a plain-name duplicate when a tiered sibling won.
                !best.contains_key(name)
                    || (m.pb_scaled || m.level_scaled.is_some() || !m.scale_table.is_empty())
            }
        });
    }
    /// Drop grant-derived meters that no longer have a grant behind
    /// them — revoked or removed features used to leave their charge
    /// meters (Action Surge etc.) orphaned on the sheet. Spell-slot
    /// meters are owned by `sync_spell_slots` and never touched here.
    pub fn prune_grant_meters(&mut self) {
        let wanted: std::collections::BTreeSet<String> = self
            .modifiers()
            .meters
            .iter()
            .map(|m| m.name.clone())
            .collect();
        self.meters
            .meters
            .retain(|name, _| name.starts_with("spell_slot_") || wanted.contains(name));
    }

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

impl Default for Character {
    fn default() -> Self {
        Self {
            name: "name".to_string(),
            race: Some(Race::new("Elf")),
            needs_spell_prep: false,
            concentrating: None,
            level_grants: Vec::new(),
            expanded_swaps: Vec::new(),
            companions: Default::default(),
            combat_revision: 0,
            build_revision: 0,
            token: TokenDefaults::default(),
            #[cfg(feature = "serde")]
            spec: None,
            background: None,
            purse: purse::Purse::default(),
            legacy_gold: 0,
            classes: Default::default(),
            initiative: Default::default(),
            armor_class: Default::default(),
            health: Default::default(),
            inventory: Default::default(),
            ability_scores: Default::default(),
            skills: Default::default(),
            saving_throws: Default::default(),
            proficiencies: Default::default(),
            xp: 0,
            spells: Default::default(),
            senses: Default::default(),
            features: Default::default(),
            ability_modifier: Default::default(),
            meters: Default::default(),
            lore: Default::default(),
            walking_speed: Default::default(),
            languages: Default::default(),
            conditions: Default::default(),
            feats: Vec::new(),
            traits: Vec::new(),
            death_saves: Default::default(),
            exhaustion: 0,
            spell_slots_override: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassiveSenses {
    pub insight: i64,
    pub perception: i64,
    pub investigation: i64,
}

/// A spell being concentrated on: the name plus the caster's spell save
/// DC at cast time, for display.
#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
pub struct Concentration {
    pub spell_name: String,
    pub save_dc: i64,
}

/// The result of the CON save forced by damage while concentrating.
#[derive(Debug, Clone, PartialEq)]
pub struct ConcentrationSave {
    pub spell_name: String,
    /// The DC that was set: `max(10, damage / 2)`.
    pub dc: i64,
    pub outcome: RollOutcome,
    /// The save failed: concentration ended.
    pub broken: bool,
}

/// A d20 roll resolved against the sheet: the dice, the modifier that was
/// added, the resolved advantage state, and whether a condition forced a
/// failure regardless of the die.
#[derive(Debug, Clone, PartialEq)]
pub struct RollOutcome {
    pub result: crate::sheet::roll::RollResult,
    /// Total modifier added to the d20 (from sheet + grants).
    pub bonus: i64,
    /// Resolved advantage (conditions combined with situational input).
    pub advantage: crate::sheet::roll::Advantage,
    /// A condition auto-failed this roll (SRD: no roll needed; the die is
    /// rolled anyway for transparency).
    pub auto_failed: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// An inventory containing a hash map of `Item`s
pub struct Inventory(pub BTreeMap<String, Item>);

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// Ability scores. Defaults to ten.
pub struct AbilityScores {
    #[cfg_attr(feature = "rhai", rhai_type(get = Self::get_str, set = Self::set_str))]
    pub str: AbilityScore,

    #[cfg_attr(feature = "rhai", rhai_type(get = Self::get_dex, set = Self::set_dex))]
    pub dex: AbilityScore,

    #[cfg_attr(feature = "rhai", rhai_type(get = Self::get_con, set = Self::set_con))]
    pub con: AbilityScore,

    #[cfg_attr(feature = "rhai", rhai_type(get = Self::get_int, set = Self::set_int))]
    pub int: AbilityScore,

    #[cfg_attr(feature = "rhai", rhai_type(get = Self::get_wis, set = Self::set_wis))]
    pub wis: AbilityScore,

    #[cfg_attr(feature = "rhai", rhai_type(get = Self::get_cha, set = Self::set_cha))]
    pub cha: AbilityScore,
}

impl AbilityScores {
    /// Collect all scores into an iter
    pub fn iter(&self) -> [&AbilityScore; 6] {
        [
            &self.str, &self.dex, &self.con, &self.int, &self.wis, &self.cha,
        ]
    }

    pub fn get(&self, score: &Score) -> &AbilityScore {
        match score {
            Score::Str => &self.str,
            Score::Dex => &self.dex,
            Score::Con => &self.con,
            Score::Int => &self.int,
            Score::Wis => &self.wis,
            Score::Cha => &self.cha,
        }
    }

    pub fn get_mut(&mut self, score: &Score) -> &mut AbilityScore {
        match score {
            Score::Str => &mut self.str,
            Score::Dex => &mut self.dex,
            Score::Con => &mut self.con,
            Score::Int => &mut self.int,
            Score::Wis => &mut self.wis,
            Score::Cha => &mut self.cha,
        }
    }

    pub fn set_bonus(&mut self, score: &Score, num: i64) {
        match score {
            Score::Str => self.str.set_bonus(num),
            Score::Dex => self.dex.set_bonus(num),
            Score::Con => self.con.set_bonus(num),
            Score::Int => self.int.set_bonus(num),
            Score::Wis => self.wis.set_bonus(num),
            Score::Cha => self.cha.set_bonus(num),
        }
    }

    /// Reset all bonuses.
    pub fn reset(&mut self) {
        self.str.reset();
        self.dex.reset();
        self.con.reset();
        self.int.reset();
        self.cha.reset();
        self.wis.reset();
    }

    pub fn get_str(&self) -> i64 {
        self.str.base
    }

    pub fn set_str(&mut self, new: i64) {
        self.str.base = new;
    }

    pub fn get_dex(&self) -> i64 {
        self.dex.base
    }

    pub fn set_dex(&mut self, new: i64) {
        self.dex.base = new;
    }

    pub fn get_con(&self) -> i64 {
        self.con.base
    }

    pub fn set_con(&mut self, new: i64) {
        self.con.base = new;
    }

    pub fn get_int(&self) -> i64 {
        self.int.base
    }

    pub fn set_int(&mut self, new: i64) {
        self.int.base = new;
    }

    pub fn get_wis(&self) -> i64 {
        self.wis.base
    }

    pub fn set_wis(&mut self, new: i64) {
        self.wis.base = new;
    }

    pub fn get_cha(&self) -> i64 {
        self.cha.base
    }

    pub fn set_cha(&mut self, new: i64) {
        self.cha.base = new;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, EnumString, Hash, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[strum(ascii_case_insensitive)]
/// Scores enum.
pub enum Score {
    #[default]
    Str,
    Dex,
    Con,
    Int,
    Wis,
    Cha,
}

impl Score {
    pub const ALL: [Self; 6] = [
        Self::Str,
        Self::Dex,
        Self::Con,
        Self::Int,
        Self::Wis,
        Self::Cha,
    ];

    pub const ALL_STR: [&str; 6] = ["str", "dex", "con", "int", "wis", "cha"];
}

impl Display for Score {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Score::Str => "Str",
            Score::Dex => "Dex",
            Score::Con => "Con",
            Score::Int => "Int",
            Score::Wis => "Wis",
            Score::Cha => "Cha",
        };
        write!(f, "{}", s)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// Armor class. Normally `flat` is `None` and AC is *derived*: best armor
/// formula among grants (default unarmored 10 + Dex) + Dex + bonuses.
/// Setting `flat` overrides the formula outright (monster statblocks,
/// house rules); flat bonuses (shields, `AbilityAcBonus`) still apply.
pub struct ArmorClass {
    #[cfg_attr(feature = "rhai", rhai_type(set = Self::set, get = Self::get))]
    pub flat: Option<i64>,
}

impl ArmorClass {
    fn new(_scores: &AbilityScores) -> Self {
        Self { flat: None }
    }

    /// The flat override, or the unarmored default if derived.
    pub fn get(&self) -> i64 {
        self.flat.unwrap_or(10)
    }

    pub fn set(&mut self, s: i64) {
        self.flat = Some(s);
    }
}

impl Display for ArmorClass {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.flat {
            Some(v) => write!(f, "{v}"),
            None => write!(f, "derived"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// Initiative score.
#[derive(Default)]
pub struct Initiative {
    pub bonus: i64,
}

impl Initiative {
    pub fn get(&self, scores: &AbilityScores) -> i64 {
        scores.get(&Score::Dex).modifier() + self.bonus
    }
}

impl Display for Initiative {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.bonus == 0 {
            write!(f, "0")
        } else {
            write!(f, "{:+}", self.bonus)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "rhai", derive(CustomType))]
/// Walking speed in feet.
pub struct WalkingSpeed(pub i64);

impl Default for WalkingSpeed {
    fn default() -> Self {
        Self(30)
    }
}

impl Display for WalkingSpeed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ft", &self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feature::{AbilityScoreBonus, Effect, Feature};
    use crate::meter::{Meter, RestoreTime};
    use crate::senses::Sense;
    use std::str::FromStr;

    #[test]
    fn test_scores() {
        Score::from_str("str").unwrap();
        Score::from_str("Str").unwrap();
    }

    #[test]
    fn test_passive_senses_srd_example() {
        // PHB passive checks: 10 + all applicable modifiers.
        // Wis 15, proficient in Perception -> passive 14.
        let mut sheet = Character::default();
        sheet.ability_scores.wis.base = 15;
        sheet
            .skills
            .proficiencies
            .set(skills::Skill::Perception, true);
        assert_eq!(sheet.passive_senses().perception, 14);
        // Investigation scales from Intelligence, not Perception.
        sheet.ability_scores.int.base = 12;
        assert_eq!(sheet.passive_senses().investigation, 11);
    }

    #[test]
    fn test_sync_proficiency_bonus() {
        let mut sheet = Character::new(
            "A".to_string(),
            5,
            HitPoints::new(10),
            ClassType::Fighter,
            AbilityScores::default(),
        );
        assert_eq!(sheet.skills.proficiency_bonus, 3); // level 5 -> +3
        sheet.classes[0].level = Level(17);
        sheet.sync_proficiency_bonus();
        assert_eq!(sheet.skills.proficiency_bonus, 6);
    }

    #[test]
    fn casting_mechanic_per_class_srd() {
        // SRD "Known and Prepared Spells" (Wiki/08 spellcasting.md:23-25).
        use crate::sheet::class::CastingMechanic::*;
        assert_eq!(ClassType::Cleric.casting_mechanic(), Some(Prepared));
        assert_eq!(ClassType::Paladin.casting_mechanic(), Some(Prepared));
        assert_eq!(ClassType::Ranger.casting_mechanic(), Some(Prepared));
        assert_eq!(ClassType::Druid.casting_mechanic(), Some(Prepared));
        assert_eq!(
            ClassType::Wizard.casting_mechanic(),
            Some(PreparedWithSpellbook)
        );
        assert_eq!(ClassType::Bard.casting_mechanic(), Some(Known));
        assert_eq!(ClassType::Sorcerer.casting_mechanic(), Some(Known));
        assert_eq!(ClassType::Warlock.casting_mechanic(), Some(Known));
        assert_eq!(ClassType::Fighter.casting_mechanic(), None);
        // Multiclass: the first casting class decides the UI mechanic.
        let mut sheet = Character::default();
        sheet.classes.classes[0].class = ClassType::Fighter;
        sheet.classes.classes.push(Class {
            class: ClassType::Cleric,
            ..Default::default()
        });
        assert_eq!(
            sheet.casting_mechanic(),
            Some(crate::sheet::class::CastingMechanic::Prepared)
        );
    }

    #[test]
    fn long_rest_flags_prepared_casters_for_prep() {
        // SRD: a long rest restores slots (:35) and prepared casters pick a
        // fresh list; the flag drives the UI prompt, nothing else.
        let mut cleric = Character::new(
            "C".to_string(),
            1,
            HitPoints::new(8),
            ClassType::Cleric,
            AbilityScores::default(),
        );
        assert!(!cleric.needs_spell_prep);
        cleric.long_rest();
        assert!(cleric.needs_spell_prep);
        cleric.finish_spell_prep();
        assert!(!cleric.needs_spell_prep);

        let mut fighter = Character::new(
            "F".to_string(),
            1,
            HitPoints::new(10),
            ClassType::Fighter,
            AbilityScores::default(),
        );
        fighter.long_rest();
        assert!(!fighter.needs_spell_prep, "non-casters get no prompt");
    }

    #[test]
    fn background_grants_skill_proficiencies() {
        use crate::background::Background;
        use crate::skills::Skill;
        let mut sheet = Character::default();
        let before = sheet.skill_check(&Skill::Insight);
        sheet.background = Some(Background {
            name: "Acolyte".into(),
            skill_proficiencies: vec![Skill::Insight, Skill::Religion],
            gold: 15,
            ..Default::default()
        });
        let after = sheet.skill_check(&Skill::Insight);
        assert_eq!(
            after,
            before + sheet.skills.proficiency_bonus as i64,
            "proficient"
        );
        // Lossless removal.
        sheet.background = None;
        assert_eq!(sheet.skill_check(&Skill::Insight), before);
    }

    #[test]
    fn concentration_rules_srd_2014() {
        // Wiki/08 spellcasting.md:120-129.
        use rand::SeedableRng;
        let mut sheet = Character::default();
        sheet.ability_scores.con.base = 20;

        // One concentration at a time: the old one breaks and is reported.
        assert_eq!(sheet.start_concentration("Haste", 13), None);
        assert_eq!(
            sheet.start_concentration("Fly", 13),
            Some("Haste".to_string())
        );
        assert_eq!(sheet.concentrating.as_ref().unwrap().spell_name, "Fly");

        // DC is 10 or half the damage, whichever is higher.
        let mut rng = rand::rngs::StdRng::seed_from_u64(7);
        let light = sheet.concentration_save(&mut rng, 5).unwrap();
        assert_eq!(light.dc, 10, "half of 5 is below the floor");
        let heavy = sheet.concentration_save(&mut rng, 30).unwrap();
        assert_eq!(heavy.dc, 15, "half of 30 beats the floor");

        // State agrees with the roll either way.
        assert_eq!(heavy.broken, heavy.outcome.result.total < 15);
        assert_eq!(
            sheet.concentrating.is_none(),
            heavy.broken,
            "a failed save ends it, a saved one keeps it",
        );

        // Voluntary end, and no save when nothing is up.
        assert!(sheet.end_concentration().is_some() || heavy.broken);
        assert!(sheet.concentration_save(&mut rng, 10).is_none());
    }

    #[test]
    fn prepared_flag_toggles() {
        let mut sheet = Character::default();
        let spell = crate::spells::Spell {
            name: "Shield of Faith".to_string(),
            ..Default::default()
        };
        sheet.spells.spells.insert(spell.name.clone(), spell);
        assert_eq!(sheet.toggle_prepared("Shield of Faith"), Some(true));
        assert!(sheet.spells.spells["Shield of Faith"].prepared);
        assert_eq!(sheet.toggle_prepared("Shield of Faith"), Some(false));
        assert_eq!(sheet.toggle_prepared("Not a Spell"), None);
    }

    /// A save written before `prepared` existed still loads (serde default).
    #[cfg(feature = "serde")]
    #[test]
    fn prepared_flag_survives_old_saves() {
        let mut sheet = Character::default();
        let spell = crate::spells::Spell {
            name: "Shield of Faith".to_string(),
            ..Default::default()
        };
        sheet.spells.spells.insert(spell.name.clone(), spell);
        sheet.toggle_prepared("Shield of Faith");
        let json = serde_json::to_string(&sheet).unwrap();
        let stripped = json.replace("\"prepared\":true,", "");
        assert_ne!(json, stripped, "the field was in the save to strip");
        let back: Character = serde_json::from_str(&stripped).unwrap();
        assert!(!back.spells.spells["Shield of Faith"].prepared);
    }

    #[test]
    fn test_long_rest_srd_2014() {
        let mut sheet = Character::new(
            "A".to_string(),
            5,
            HitPoints::new(50),
            ClassType::Fighter,
            AbilityScores::default(),
        );
        for _ in 0..5 {
            sheet.spend_hit_die(0, false);
        }
        sheet.health.hit(30);
        assert_eq!(sheet.health.current, 20);
        assert_eq!(sheet.classes[0].healing_die_remaining, 0);

        sheet.meters.meters.insert(
            "ki".to_string(),
            Meter::new(
                "ki".to_string(),
                3,
                RestoreTime {
                    short_rest: true,
                    long_rest: false,
                },
            ),
        );
        sheet.meters.meters.insert(
            "slots".to_string(),
            Meter::new("slots".to_string(), 4, RestoreTime::default()),
        );
        for _ in 0..3 {
            sheet.meters.meters.get_mut("ki").unwrap().spend();
        }
        for _ in 0..4 {
            sheet.meters.meters.get_mut("slots").unwrap().spend();
        }

        sheet.long_rest();
        assert_eq!(sheet.health.current, 50); // full HP
        // Half of 5 total dice, rounded up: 3 regained.
        assert_eq!(sheet.classes[0].healing_die_remaining, 3);
        // Both meters refill (ki is a "short or long rest" resource).
        assert_eq!(sheet.meters.meters["ki"].spent, 0);
        assert_eq!(sheet.meters.meters["slots"].spent, 0);
    }

    #[test]
    fn test_short_rest_only_refills_short_meters() {
        let mut sheet = Character::default();
        sheet.meters.meters.insert(
            "ki".to_string(),
            Meter::new(
                "ki".to_string(),
                1,
                RestoreTime {
                    short_rest: true,
                    long_rest: false,
                },
            ),
        );
        sheet.meters.meters.insert(
            "slots".to_string(),
            Meter::new(
                "slots".to_string(),
                1,
                RestoreTime {
                    short_rest: false,
                    long_rest: true,
                },
            ),
        );
        sheet.meters.meters.get_mut("ki").unwrap().spend();
        sheet.meters.meters.get_mut("slots").unwrap().spend();

        sheet.short_rest();
        assert_eq!(sheet.meters.meters["ki"].spent, 0);
        assert_eq!(sheet.meters.meters["slots"].spent, 1);
    }

    // ---- grant system: lossless apply/remove ----

    fn granted_feat(name: &str, effects: Vec<crate::feature::Effect>) -> Feat {
        Feat {
            name: name.to_string(),
            desc: String::new(),
            feature: Some(crate::feature::Feature {
                roll_triggers: Vec::new(),
                name: name.to_string(),
                source: None,
                effects,
            }),
            source: None,
        }
    }

    #[test]
    fn test_grant_apply_remove_is_lossless() {
        use crate::feature::Effect;
        let mut sheet = Character::default();
        let snapshot = sheet.clone();

        sheet.add_feat(granted_feat(
            "Alertness",
            vec![
                Effect::InitiativeBonus(2),
                Effect::AcBonus(1),
                Effect::AddProficiency(skills::Skill::Perception),
                Effect::SkillBonus {
                    skill: skills::Skill::Athletics,
                    bonus: 1,
                },
                Effect::AbilityScoreBonus(crate::feature::AbilityScoreBonus {
                    score: Score::Wis,
                    bonus: 2,
                }),
            ],
        ));

        // All default scores 10 (+0), PB +2.
        assert_eq!(sheet.initiative(), 2);
        // PB +2 from granted proficiency, +1 from the granted Wis bonus.
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 3);
        assert_eq!(sheet.skill_check(&skills::Skill::Athletics), 1);
        assert_eq!(sheet.passive_senses().perception, 13); // 10 + 3
        assert_eq!(sheet.ability_modifier_for(Score::Wis), 1); // Wis 12
        assert_eq!(sheet.modifiers().meters.len(), 0);

        assert!(sheet.has_grant("alertness")); // case-insensitive
        assert!(sheet.remove_grant("alertness"));

        // The sheet is byte-identical to before: no residue, no side effects.
        assert_eq!(sheet, snapshot);
        assert_eq!(sheet.initiative(), 0);
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 0);
        assert_eq!(sheet.passive_senses().perception, 10);
    }

    #[test]
    fn test_granted_proficiency_is_a_union() {
        use crate::feature::{Effect, Feature};
        let mut sheet = Character::default();
        sheet.add_feature(Feature {
            roll_triggers: Vec::new(),
            name: "Feature A".to_string(),
            source: None,
            effects: vec![Effect::AddProficiency(skills::Skill::Perception)],
        });
        sheet.add_feature(Feature {
            roll_triggers: Vec::new(),
            name: "Feature B".to_string(),
            source: None,
            effects: vec![Effect::AddProficiency(skills::Skill::Perception)],
        });
        // Two sources, one proficiency: counted once (PB +2, not +4).
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 2);
        // Removing one still leaves the other.
        assert!(sheet.remove_grant("Feature A"));
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 2);
        assert!(sheet.remove_grant("Feature B"));
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 0);
    }

    #[test]
    fn test_granted_expertise_doubles() {
        use crate::feature::{Effect, Feature};
        let mut sheet = Character::default();
        sheet.add_feature(Feature {
            roll_triggers: Vec::new(),
            name: "Expert".to_string(),
            source: None,
            effects: vec![
                Effect::AddProficiency(skills::Skill::Perception),
                Effect::Expertise(skills::Skill::Perception),
            ],
        });
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 4);
        assert!(sheet.remove_grant("Expert"));
        assert_eq!(sheet.skill_check(&skills::Skill::Perception), 0);
    }

    #[test]
    fn test_condition_effects_and_removal() {
        let mut sheet = Character::default();
        let snapshot = sheet.clone();

        assert!(sheet.add_condition(Condition::new("Stunned", 2)));
        assert!(sheet.auto_fails_save(Score::Dex));
        assert!(sheet.auto_fails_save(Score::Str));
        assert!(!sheet.auto_fails_save(Score::Con));
        assert!(!sheet.can_take_actions());
        // SRD: Stunned gives advantage vs attacks, but melee auto-crits
        // apply only to Paralyzed/Unconscious.
        assert!(!sheet.modifiers().melee_auto_critical);
        assert!(sheet.modifiers().attacks_against_advantage);

        assert!(sheet.remove_grant("stunned")); // case-insensitive
        assert!(!sheet.auto_fails_save(Score::Dex));
        assert!(sheet.can_take_actions());
        assert_eq!(sheet, snapshot);
    }

    #[test]
    fn test_condition_immunity_blocks_condition() {
        use crate::feature::Effect;
        let mut sheet = Character::default();
        sheet.add_feat(granted_feat(
            "Brave Heart",
            vec![Effect::ConditionImmunity(
                crate::condition::ConditionKind::Frightened,
            )],
        ));
        assert!(!sheet.add_condition(Condition::new("Frightened", 3)));
        assert!(sheet.add_condition(Condition::new("Poisoned", 3)));
        assert_eq!(sheet.conditions.conditions.len(), 1);
    }

    #[test]
    fn test_item_equip_unequip_is_lossless() {
        use crate::feature::Effect;
        let mut sheet = Character::default();
        let base_ac = sheet.armor_class_total();

        let mut cloak = Item::new("Cloak of Protection".to_string());
        cloak.add(Effect::AcBonus(1));
        sheet
            .inventory
            .0
            .insert("Cloak of Protection".to_string(), cloak);

        // In the backpack: no effect.
        assert_eq!(sheet.armor_class_total(), base_ac);
        assert!(sheet.equip("Cloak of Protection"));
        assert_eq!(sheet.armor_class_total(), base_ac + 1);
        // "Removing" the grant unequips rather than deleting.
        assert!(sheet.remove_grant("cloak of protection"));
        assert_eq!(sheet.armor_class_total(), base_ac);
        assert!(sheet.inventory.0.contains_key("Cloak of Protection"));
    }

    #[test]
    fn test_tick_conditions_removes_expired() {
        let mut sheet = Character::default();
        sheet.add_condition(Condition::new("Stunned", 1));
        sheet.add_condition(Condition::new("Poisoned", -1)); // permanent
        sheet.tick_conditions();
        assert_eq!(sheet.conditions.conditions.len(), 1);
        assert_eq!(sheet.conditions.conditions[0].kind.to_string(), "Poisoned");
        sheet.tick_conditions();
        assert_eq!(sheet.conditions.conditions.len(), 1);
    }

    #[test]
    fn test_speed_and_save_bonuses() {
        use crate::feature::Effect;
        let mut sheet = Character::default();
        let base_speed = sheet.speed_total();
        let base_save = sheet.save_total(&Score::Str);

        sheet.add_feat(granted_feat(
            "Swift",
            vec![
                Effect::SpeedBonus(10),
                Effect::SaveBonus {
                    score: Score::Str,
                    bonus: 2,
                },
            ],
        ));
        assert_eq!(sheet.speed_total(), base_speed + 10);
        assert_eq!(sheet.save_total(&Score::Str), base_save + 2);
        assert!(sheet.remove_grant("Swift"));
        assert_eq!(sheet.speed_total(), base_speed);
        assert_eq!(sheet.save_total(&Score::Str), base_save);
    }

    // ---- rolls consume the grant/condition system ----

    #[test]
    fn test_roll_save_auto_fail_and_disadvantage() {
        use crate::sheet::roll::Advantage;
        let mut sheet = Character::default();
        let mut rng = rand::rng();

        // Stunned: Str and Dex saves auto-fail (SRD).
        sheet.add_condition(Condition::new("Stunned", 2));
        let out = sheet.roll_save(&mut rng, Score::Dex, Advantage::Normal);
        assert!(out.auto_failed);
        // Stunned auto-fails but adds no disadvantage die.
        assert!(out.result.failures.is_empty());

        // Restrained: disadvantage on Dex saves only.
        sheet.remove_grant("stunned");
        sheet.add_condition(Condition::new("Restrained", 2));
        let out = sheet.roll_save(&mut rng, Score::Dex, Advantage::Normal);
        assert_eq!(out.advantage, Advantage::Disadvantage);
        assert!(!out.auto_failed);
        assert_eq!(out.result.failures.len(), 1);
        let out = sheet.roll_save(&mut rng, Score::Wis, Advantage::Normal);
        assert_eq!(out.advantage, Advantage::Normal);
    }

    #[test]
    fn test_roll_attack_advantage_cancels() {
        use crate::sheet::roll::Advantage;
        let mut sheet = Character::default();
        let mut rng = rand::rng();

        // Poisoned: disadvantage on the sheet's attack rolls.
        sheet.add_condition(Condition::new("Poisoned", 2));
        let out = sheet.roll_attack(&mut rng, Advantage::Normal);
        assert_eq!(out.advantage, Advantage::Disadvantage);
        assert_eq!(out.result.failures.len(), 1);

        // Invisible grants own-attack advantage: cancels Poisoned.
        sheet.add_condition(Condition::new("Invisible", 2));
        let out = sheet.roll_attack(&mut rng, Advantage::Normal);
        assert_eq!(out.advantage, Advantage::Normal);
        assert!(out.result.failures.is_empty());

        // Remove the disadvantage: advantage shows through.
        sheet.remove_grant("poisoned");
        let out = sheet.roll_attack(&mut rng, Advantage::Normal);
        assert_eq!(out.advantage, Advantage::Advantage);
    }

    #[test]
    fn test_roll_check_uses_granted_bonuses() {
        use crate::feature::{Effect, Feature};
        use crate::sheet::roll::Advantage;
        let mut sheet = Character::default();
        sheet.add_feature(Feature {
            roll_triggers: Vec::new(),
            name: "Expert".to_string(),
            source: None,
            effects: vec![
                Effect::AddProficiency(skills::Skill::Perception),
                Effect::Expertise(skills::Skill::Perception),
            ],
        });
        let mut rng = rand::rng();
        let out = sheet.roll_check(&mut rng, &skills::Skill::Perception, Advantage::Normal);
        assert_eq!(out.bonus, 4); // PB +2 doubled by expertise
        let nat = out.result.natural.expect("d20 natural exposed");
        assert_eq!(out.result.total, nat + 4);
    }

    #[test]
    fn test_auto_critical_against() {
        let mut sheet = Character::default();
        assert!(!sheet.auto_critical_against());
        sheet.add_condition(Condition::new("Unconscious", -1));
        assert!(sheet.auto_critical_against());
        sheet.remove_grant("unconscious");
        assert!(!sheet.auto_critical_against());
    }

    #[cfg(feature = "serde")]
    #[test]
    fn sheets_predate_the_vtt_revisions() {
        // VTT plan Phase 0 back-compat contract: sheet JSON written
        // before combat_revision/build_revision existed must load with
        // both at 0 (serde(default)), and round-trip must not change
        // any pre-existing field.
        let base = Character::default();
        let mut json = serde_json::to_value(&base).expect("sheet serializes");
        let obj = json.as_object_mut().expect("sheet is an object");
        obj.remove("combat_revision");
        obj.remove("build_revision");
        let loaded: Character = serde_json::from_value(json).expect("pre-revision sheet loads");
        assert_eq!(loaded.combat_revision, 0);
        assert_eq!(loaded.build_revision, 0);
        assert_eq!(loaded.name, base.name);
        assert_eq!(loaded.health.current, base.health.current);
    }

    #[cfg(feature = "serde")]
    #[test]
    fn sheets_predate_token_defaults() {
        // Phase 0 back-compat: a sheet without the token field loads
        // with empty defaults (art/footprint/light all unset — the
        // table falls back to race size and a generated portrait).
        let mut json = serde_json::to_value(Character::default()).expect("sheet serializes");
        let obj = json.as_object_mut().expect("sheet is an object");
        obj.remove("token");
        let loaded: Character = serde_json::from_value(json).expect("pre-token sheet loads");
        assert_eq!(loaded.token.art_hash, None);
        assert_eq!(loaded.token.footprint_squares, None);
        assert_eq!(loaded.token.light, None);
        // And a configured token round-trips.
        let mut sheet = Character::default();
        sheet.token.art_hash = Some(blake3::hash(b"portrait").to_hex().to_string());
        sheet.token.light = Some(TokenLight {
            bright_ft: 20,
            dim_ft: 40,
        });
        let back: Character =
            serde_json::from_value(serde_json::to_value(&sheet).unwrap()).unwrap();
        assert_eq!(back.token, sheet.token);
    }

    // ---- spell slots ----

    fn leveled(class: ClassType, level: i64) -> Character {
        Character::new(
            "A".to_string(),
            level,
            HitPoints::new(30),
            class,
            AbilityScores::default(),
        )
    }

    #[test]
    fn xp_advancement_table_matches_srd_and_only_suggests() {
        // Wiki/03:16-37 anchors.
        assert_eq!(Character::xp_for_level(1), Some(0));
        assert_eq!(Character::xp_for_level(5), Some(6_500));
        assert_eq!(Character::xp_for_level(20), Some(355_000));
        assert_eq!(Character::xp_for_level(21), None);
        let mut c = leveled(ClassType::Wizard, 4);
        assert_eq!(c.xp_next_threshold(), Some(6_500));
        assert!(!c.xp_ready_to_level(), "0 XP never nags");
        c.xp = 6_499;
        assert!(!c.xp_ready_to_level());
        c.xp = 6_500;
        assert!(c.xp_ready_to_level(), "suggestion only — no auto-level");
        // XP below the level's threshold is legal (XP-less tables).
        c.xp = 0;
        assert_eq!(c.classes.total_level(), 4, "no enforcement either way");
    }

    #[test]
    fn extra_attack_does_not_stack_strongest_wins() {
        // Wiki/03:114: versions don't add together; fighter's does.
        let mut c = leveled(ClassType::Fighter, 4);
        assert_eq!(c.extra_attacks(), 0);
        c.classes.classes[0].level = Level(5);
        assert_eq!(c.extra_attacks(), 1);
        c.classes.classes[0].level = Level(11);
        assert_eq!(c.extra_attacks(), 2);
        c.classes.classes[0].level = Level(20);
        assert_eq!(c.extra_attacks(), 3);
        // Fighter 5 / rogue 5: rogue's Extra Attack grant exists but
        // must NOT add — strongest source wins.
        let mut multi = leveled(ClassType::Fighter, 5);
        multi.classes.classes.push(Class {
            class: ClassType::Rogue,
            spellcasting_ability: None,
            level: Level(5),
            hit_dice: ClassType::Rogue.get_hit_dice(),
            health_bonus_per_level: 0,
            healing_die_remaining: 5,
            subclass: String::new(),
            max_healing_die: 5,
        });
        multi.add_feature(Feature {
            name: "Extra Attack".into(),
            ..Default::default()
        });
        assert_eq!(multi.extra_attacks(), 1, "no stacking");
    }

    #[test]
    fn spell_ability_resolves_class_ability_then_per_spell_override() {
        let mut sheet = leveled(ClassType::Wizard, 1);
        sheet.ability_scores.int.base = 16; // +3
        sheet.ability_scores.dex.base = 10; // +0
        sheet.skills.proficiency_bonus = 2;
        sheet.classes.classes[0].spellcasting_ability = Some(Score::Int);
        let mut spell = crate::spells::Spell {
            name: "Fire Bolt".into(),
            classes: vec![ClassType::Wizard],
            ..Default::default()
        };
        assert_eq!(sheet.spell_ability(&spell), Score::Int);
        assert_eq!(sheet.spell_save_dc(&spell), 8 + 2 + 3);
        assert_eq!(sheet.spell_attack_bonus(&spell), 2 + 3);
        // A feat/homebrew override pinned on the spell wins.
        spell.casting_ability = Some(Score::Dex);
        assert_eq!(sheet.spell_save_dc(&spell), 10); // DEX +0, no INT
        // Unknown class + no override: falls back to the sheet's general
        // attack ability rather than guessing.
        let orphan = crate::spells::Spell {
            name: "Mystery".into(),
            ..Default::default()
        };
        assert_eq!(sheet.spell_ability(&orphan), sheet.ability_modifier);
    }

    #[test]
    fn grant_meters_materialize_and_scale_with_pb() {
        use crate::sheet::meter::RestoreTime;
        let mut c = Character::new(
            "Test".into(),
            5,
            HitPoints {
                current: 34,
                max: 34,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Sorcerer,
            AbilityScores::default(),
        );
        c.sync_proficiency_bonus();
        let mut meter = Meter::new("restore_balance".into(), 0, RestoreTime::default());
        meter.pb_scaled = true;
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Restore Balance".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(meter)],
        });
        // PB-scaled: 3 uses at level 5, and the long-rest restore flag rides.
        let m = c.meters.meters.get("restore_balance").unwrap();
        assert_eq!(m.slot_number, 3);
        assert!(m.restore.long_rest);
        // Spend all three, long rest refills them.
        for _ in 0..3 {
            assert!(c.meters.meters["restore_balance"].check());
            c.meters.meters.get_mut("restore_balance").unwrap().spend();
        }
        assert!(!c.meters.meters["restore_balance"].check());
        c.long_rest();
        assert_eq!(c.meters.meters.get("restore_balance").unwrap().spent, 0);
        // Level 9: PB rises to +4, the meter follows, spent state survives.
        c.classes.classes[0].level = Level(9);
        c.sync_proficiency_bonus();
        assert_eq!(
            c.meters.meters.get("restore_balance").unwrap().slot_number,
            4
        );
    }

    #[test]
    fn tiered_scale_table_meters() {
        // Barbarian Rage: 2 uses at 1st, 4 at 5th, 5 at 11th, 6 at 17th —
        // a tiered level_scaled pool, not one-per-level.
        use crate::sheet::meter::{LevelTier, RestoreTime};
        let mut c = Character::new(
            "Test".into(),
            6,
            HitPoints {
                current: 60,
                max: 60,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Barbarian,
            AbilityScores::default(),
        );
        let mut meter = Meter::new("Rage".into(), 2, RestoreTime::default());
        meter.level_scaled = Some("barbarian".into());
        meter.scale_table = vec![
            LevelTier {
                at_level: 1,
                uses: 2,
            },
            LevelTier {
                at_level: 5,
                uses: 4,
            },
            LevelTier {
                at_level: 11,
                uses: 5,
            },
            LevelTier {
                at_level: 17,
                uses: 6,
            },
        ];
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Rage".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(meter)],
        });
        assert_eq!(c.meters.meters.get("Rage").unwrap().slot_number, 4);
        c.classes.classes[0].level = Level(11);
        c.sync_grant_meters();
        assert_eq!(c.meters.meters.get("Rage").unwrap().slot_number, 5);
        c.classes.classes[0].level = Level(20);
        c.sync_grant_meters();
        assert_eq!(c.meters.meters.get("Rage").unwrap().slot_number, 6);
    }

    #[test]
    fn ability_scaled_meter_tracks_ability_modifier() {
        // Bardic Inspiration: "a number of times equal to your Charisma
        // modifier (a minimum of once)".
        use crate::sheet::meter::RestoreTime;
        let mut c = Character::new(
            "Test".into(),
            5,
            HitPoints {
                current: 30,
                max: 30,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Bard,
            AbilityScores::default(),
        );
        c.ability_scores.get_mut(&Score::Cha).base = 16;
        let mut meter = Meter::new("Bardic Inspiration".into(), 1, RestoreTime::default());
        meter.ability_scaled = Some(Score::Cha);
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Bardic Inspiration (d6)".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(meter)],
        });
        assert_eq!(
            c.meters
                .meters
                .get("Bardic Inspiration")
                .unwrap()
                .slot_number,
            3
        );
        // Minimum one use even with a negative modifier.
        c.ability_scores.get_mut(&Score::Cha).base = 8;
        c.sync_grant_meters();
        assert_eq!(
            c.meters
                .meters
                .get("Bardic Inspiration")
                .unwrap()
                .slot_number,
            1
        );
    }

    #[test]
    fn multiclass_same_name_meters_do_not_stack() {
        // SRD multiclass Channel Divinity: "getting the feature again
        // doesn't give you an additional use of it. You gain additional
        // uses only when you reach a class level that explicitly grants
        // them." Cleric 6 / paladin 4 = 2 uses (the cleric tier), in
        // either grant order — never 2+1, never last-wins.
        use crate::sheet::meter::{LevelTier, RestoreTime};
        fn cleric_cd() -> crate::feature::Feature {
            let mut m = Meter::new("Channel Divinity".into(), 1, RestoreTime::default());
            m.level_scaled = Some("cleric".into());
            m.scale_table = vec![
                LevelTier {
                    at_level: 2,
                    uses: 1,
                },
                LevelTier {
                    at_level: 6,
                    uses: 2,
                },
                LevelTier {
                    at_level: 17,
                    uses: 3,
                },
            ];
            crate::feature::Feature {
                roll_triggers: Vec::new(),
                name: "Channel Divinity (Cleric)".into(),
                source: None,
                effects: vec![crate::feature::Effect::Meter(m)],
            }
        }
        fn paladin_cd() -> crate::feature::Feature {
            let mut m = Meter::new("Channel Divinity".into(), 1, RestoreTime::default());
            m.level_scaled = Some("paladin".into());
            m.scale_table = vec![
                LevelTier {
                    at_level: 2,
                    uses: 1,
                },
                LevelTier {
                    at_level: 10,
                    uses: 2,
                },
                LevelTier {
                    at_level: 17,
                    uses: 3,
                },
            ];
            crate::feature::Feature {
                roll_triggers: Vec::new(),
                name: "Channel Divinity (Paladin)".into(),
                source: None,
                effects: vec![crate::feature::Effect::Meter(m)],
            }
        }
        let mk = |first: &dyn Fn() -> crate::feature::Feature,
                  second: &dyn Fn() -> crate::feature::Feature| {
            let mut c = Character::new(
                "Test".into(),
                10,
                HitPoints {
                    current: 90,
                    max: 90,
                    level_bonus: 0,
                    bonus: 0,
                    health_bonus_applied: 0,
                },
                ClassType::Cleric,
                AbilityScores::default(),
            );
            c.classes.classes[0].level = Level(6);
            c.classes.classes.push(crate::sheet::class::Class {
                class: ClassType::Paladin,
                subclass: String::new(),
                spellcasting_ability: Some(Score::Cha),
                level: Level(4),
                hit_dice: ClassType::Paladin.get_hit_dice(),
                health_bonus_per_level: 0,
                healing_die_remaining: 4,
                max_healing_die: 4,
            });
            c.add_feature(first());
            c.add_feature(second());
            c.sync_grant_meters();
            c
        };
        let a = mk(&cleric_cd, &paladin_cd);
        assert_eq!(
            a.meters.meters.get("Channel Divinity").unwrap().slot_number,
            2
        );
        let b = mk(&paladin_cd, &cleric_cd);
        assert_eq!(
            b.meters.meters.get("Channel Divinity").unwrap().slot_number,
            2
        );
        // Paladin 10 / cleric 1: the paladin tier owns the pool.
        let mut c = Character::new(
            "Test".into(),
            11,
            HitPoints {
                current: 100,
                max: 100,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Paladin,
            AbilityScores::default(),
        );
        c.classes.classes[0].level = Level(10);
        c.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Cleric,
            subclass: String::new(),
            spellcasting_ability: Some(Score::Wis),
            level: Level(1),
            hit_dice: ClassType::Cleric.get_hit_dice(),
            health_bonus_per_level: 0,
            healing_die_remaining: 1,
            max_healing_die: 1,
        });
        c.add_feature(paladin_cd());
        c.add_feature(cleric_cd());
        c.sync_grant_meters();
        assert_eq!(
            c.meters.meters.get("Channel Divinity").unwrap().slot_number,
            2
        );
    }

    #[test]
    fn tiered_charge_meters_collapse_to_highest() {
        // Fighter 3 grants "Combat Superiority (4 uses)", fighter 7
        // upgrades it to "(5 uses)": one resource, one meter.
        use crate::sheet::meter::RestoreTime;
        let mut c = Character::new(
            "Test".into(),
            8,
            HitPoints {
                current: 70,
                max: 70,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Fighter,
            AbilityScores::default(),
        );
        for (name, uses) in [
            ("Combat Superiority (4 uses)", 4),
            ("Combat Superiority (5 uses)", 5),
        ] {
            c.add_feature(crate::feature::Feature {
                roll_triggers: Vec::new(),
                name: name.into(),
                source: None,
                effects: vec![crate::feature::Effect::Meter(Meter::new(
                    name.into(),
                    uses,
                    RestoreTime::default(),
                ))],
            });
        }
        let names: Vec<String> = c
            .meters
            .meters
            .keys()
            .filter(|k| k.starts_with("Combat Superiority"))
            .cloned()
            .collect();
        assert_eq!(names, vec!["Combat Superiority (5 uses)".to_string()]);
    }

    #[test]
    fn the_grant_layers_score_bonuses_reach_every_derived_number() {
        // A mountain dwarf barbarian: STR 16 written on the sheet, the
        // +2 racial riding the race row (build/mod.rs:220 keeps racial
        // out of the base). Every derived number must see 18. The Skills
        // section used to read the base and print +5 while the roll
        // itself returned +6 (live check 2026-12-12).
        let mut c = Character::new(
            "Test".into(),
            3,
            HitPoints {
                current: 35,
                max: 35,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Barbarian,
            AbilityScores::default(),
        );
        c.ability_scores.str = AbilityScore::new(16, 0);
        c.ability_scores.con = AbilityScore::new(15, 0);
        c.skills.proficiency_bonus = 2;
        c.skills.proficiencies.insert(Skill::Athletics);
        c.saving_throws.con = true;
        let mut race = crate::sheet::race::Race::new("Mountain Dwarf");
        race.ability_bonuses = vec![
            crate::sheet::feature::AbilityScoreBonus {
                score: Score::Str,
                bonus: 2,
            },
            crate::sheet::feature::AbilityScoreBonus {
                score: Score::Con,
                bonus: 2,
            },
        ];
        c.race = Some(race);

        assert_eq!(c.effective_scores().get(&Score::Str).get(), 18);
        assert_eq!(c.skill_check(&Skill::Athletics), 6, "STR 18 (+4) + PB 2");
        assert_eq!(c.save_total(&Score::Con), 5, "CON 17 (+3) + prof 2");
        assert_eq!(c.passive_senses().perception, 10, "WIS 10, not proficient");
        // Short-rest hit die: average (12/2+1 = 7) plus the CON 17 mod.
        c.health.current = 20;
        c.classes.classes[0].healing_die_remaining = 1;
        let healed = c.spend_hit_die(0, false).expect("a die");
        assert_eq!(healed, 10, "7 + CON 17 (+3), not 7 + CON 15 (+2)");
    }

    #[test]
    fn pact_slot_meters_collapse_as_warlock_levels() {
        // Pact Magic is ONE shared-level pool: a level-14 warlock has
        // 3x5th, not a museum of pact_slot_1..pact_slot_5 meters.
        let mut c = Character::new(
            "Test".into(),
            14,
            HitPoints {
                current: 90,
                max: 90,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Warlock,
            AbilityScores::default(),
        );
        c.sync_spell_slots();
        let pact: Vec<String> = c
            .meters
            .meters
            .keys()
            .filter(|k| k.starts_with("pact_slot_"))
            .cloned()
            .collect();
        assert_eq!(pact, vec!["pact_slot_5".to_string()], "one pool");
        assert_eq!(c.meters.meters["pact_slot_5"].slot_number, 3);
        assert_eq!(c.pact_slots(), Some((3, 5)));
    }

    #[test]
    fn multiclass_slot_math_2014() {
        // SRD multiclass spellcasting: half-caster levels contribute
        // HALF ROUNDED DOWN; a single Spellcasting class uses its own
        // table. Sorcadin (paladin 3 / sorcerer 17) = caster 18, not 19.
        let mut c = Character::new(
            "Test".into(),
            20,
            HitPoints {
                current: 100,
                max: 100,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Paladin,
            AbilityScores::default(),
        );
        // Single-class paladin 3: own table (3x1st).
        c.classes.classes[0].level = Level(3);
        assert_eq!(c.spell_slots().get(&1), Some(&3));
        assert_eq!(c.spell_slots().get(&2), None);
        // Add sorcerer 17: caster level 17 + floor(3/2) = 18.
        c.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Sorcerer,
            subclass: String::new(),
            spellcasting_ability: Some(Score::Cha),
            level: Level(17),
            hit_dice: ClassType::Sorcerer.get_hit_dice(),
            health_bonus_per_level: 0,
            healing_die_remaining: 17,
            max_healing_die: 17,
        });
        assert_eq!(c.caster_level(), 18);
        let slots = c.spell_slots();
        assert_eq!(slots.get(&5), Some(&3), "18th-level row");
        assert_eq!(slots.get(&6), Some(&1));
        assert_eq!(slots.get(&9), Some(&1));
        // Ranger 5 / cleric 1: floor(5/2) + 1 = 3 -> 4x1st, 2x2nd.
        let mut r = Character::new(
            "Test".into(),
            6,
            HitPoints {
                current: 50,
                max: 50,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Ranger,
            AbilityScores::default(),
        );
        r.classes.classes[0].level = Level(5);
        r.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Cleric,
            subclass: String::new(),
            spellcasting_ability: Some(Score::Wis),
            level: Level(1),
            hit_dice: ClassType::Cleric.get_hit_dice(),
            health_bonus_per_level: 0,
            healing_die_remaining: 1,
            max_healing_die: 1,
        });
        assert_eq!(r.caster_level(), 3);
        assert_eq!(r.spell_slots().get(&2), Some(&2));
        assert_eq!(r.spell_slots().get(&3), None);
    }

    #[test]
    fn artificer_uses_own_table_single_class() {
        // TCE artificer 20: 4/3/3/3/2 — ahead of the full table at
        // ceil(20/3)=7 the engine used to apply.
        let mut c = Character::new(
            "Test".into(),
            20,
            HitPoints {
                current: 100,
                max: 100,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Artificer,
            AbilityScores::default(),
        );
        let slots = c.spell_slots();
        assert_eq!(slots.get(&5), Some(&2));
        assert_eq!(slots.get(&4), Some(&3));
        assert_eq!(slots.get(&3), Some(&3));
        c.classes.classes[0].level = Level(11);
        assert_eq!(c.spell_slots().get(&3), Some(&3), "11th: 4/3/3");
    }

    #[test]
    fn grant_meters_scale_with_class_levels() {
        // `level_scaled` meters (sorcery points: points equal to sorcerer
        // level) track levels in the named class — multiclass-correct,
        // unlike pb_scaled or a static slot_number.
        use crate::sheet::meter::RestoreTime;
        let mut c = Character::new(
            "Test".into(),
            5,
            HitPoints {
                current: 37,
                max: 37,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Sorcerer,
            AbilityScores::default(),
        );
        let mut meter = Meter::new("Sorcery Point".into(), 2, RestoreTime::default());
        meter.level_scaled = Some("sorcerer".into());
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Font of Magic".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(meter)],
        });
        assert_eq!(c.meters.meters.get("Sorcery Point").unwrap().slot_number, 5);
        // Two warlock levels must NOT add sorcery points.
        c.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Warlock,
            subclass: String::new(),
            spellcasting_ability: Some(Score::Cha),
            level: Level(2),
            hit_dice: Default::default(),
            health_bonus_per_level: 0,
            healing_die_remaining: 0,
            max_healing_die: 0,
        });
        c.sync_grant_meters();
        assert_eq!(c.meters.meters.get("Sorcery Point").unwrap().slot_number, 5);
    }

    #[test]
    fn grant_meters_pb_multiple_and_scale_offset() {
        // "Twice your proficiency bonus" pools (Psionic Energy dice) use
        // pb_multiple; `scale_offset` rides on top of either scaling mode
        // (Healing Light's pool is 1 + levels).
        use crate::sheet::meter::RestoreTime;
        let mut c = Character::new(
            "Test".into(),
            5,
            HitPoints {
                current: 34,
                max: 34,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Fighter,
            AbilityScores::default(),
        );
        c.sync_proficiency_bonus();
        let mut dice = Meter::new("Psionic Energy Die".into(), 0, RestoreTime::default());
        dice.pb_scaled = true;
        dice.pb_multiple = 2;
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Psionic Power".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(dice)],
        });
        // Level 5: PB +3, twice that is 6 dice.
        assert_eq!(
            c.meters
                .meters
                .get("Psionic Energy Die")
                .unwrap()
                .slot_number,
            6
        );
        let mut light = Meter::new("Healing Light".into(), 2, RestoreTime::default());
        light.level_scaled = Some("the-celestial".into());
        light.scale_offset = 1;
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Healing Light".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(light)],
        });
        // No levels in the subclass yet: slot_number stays the base (2)
        // plus the offset.
        assert_eq!(c.meters.meters.get("Healing Light").unwrap().slot_number, 3);
        // A warlock level in the Celestial subclass feeds the pool.
        c.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Warlock,
            subclass: "the-celestial".into(),
            spellcasting_ability: Some(Score::Cha),
            level: Level(2),
            hit_dice: Default::default(),
            health_bonus_per_level: 0,
            healing_die_remaining: 0,
            max_healing_die: 0,
        });
        c.sync_grant_meters();
        assert_eq!(c.meters.meters.get("Healing Light").unwrap().slot_number, 3);
        c.classes.classes[1].level = Level(8);
        c.sync_grant_meters();
        assert_eq!(c.meters.meters.get("Healing Light").unwrap().slot_number, 9);
    }
    #[test]
    fn test_spell_slots_full_caster() {
        let sheet = leveled(ClassType::Cleric, 5);
        assert_eq!(sheet.caster_level(), 5);
        let slots = sheet.spell_slots();
        assert_eq!(slots.get(&1), Some(&4));
        assert_eq!(slots.get(&2), Some(&3));
        assert_eq!(slots.get(&3), Some(&2));
        assert_eq!(slots.get(&4), None);
    }

    #[test]
    fn test_spell_slots_half_and_multiclass() {
        // Paladin 5: caster_level() is the multiclass formula (floor);
        // slots come from the paladin's OWN table (4x1st, 2x2nd).
        let sheet = leveled(ClassType::Paladin, 5);
        assert_eq!(sheet.caster_level(), 2);
        assert_eq!(sheet.spell_slots().get(&2), Some(&2));
        assert_eq!(sheet.spell_slots().get(&3), None);

        // Wizard 3 + Paladin 3: 3 + floor(3/2) = 4 (SRD: half levels
        // round DOWN), so 3rd-level slots are still out of reach.
        let mut sheet = leveled(ClassType::Wizard, 3);
        sheet.classes.classes.push(Class {
            level: Level(3),
            spellcasting_ability: None,
            hit_dice: ClassType::Paladin.get_hit_dice(),
            health_bonus_per_level: 0,
            class: ClassType::Paladin,
            healing_die_remaining: 3,
            subclass: String::new(),
            max_healing_die: 3,
        });
        assert_eq!(sheet.caster_level(), 4);
        assert_eq!(sheet.spell_slots().get(&3), None);
        assert_eq!(sheet.spell_slots().get(&2), Some(&3));
    }

    #[test]
    fn test_spell_slots_sync_spend_rest() {
        let mut sheet = leveled(ClassType::Cleric, 5);
        sheet.sync_spell_slots();
        assert_eq!(sheet.meters.meters["spell_slot_1"].slot_number, 4);
        assert!(sheet.spend_spell_slot(1));
        assert_eq!(sheet.meters.meters["spell_slot_1"].spent, 1);
        assert!(sheet.spend_spell_slot(3));
        // No 9th-level slots at level 5.
        assert!(!sheet.spend_spell_slot(9));
        sheet.long_rest();
        assert_eq!(sheet.meters.meters["spell_slot_1"].spent, 0);
        assert_eq!(sheet.meters.meters["spell_slot_3"].spent, 0);
    }

    #[test]
    fn test_spell_slots_override_roundtrip() {
        let mut sheet = leveled(ClassType::Cleric, 5);
        // House rule: one 1st-level slot, nothing else.
        sheet.spell_slots_override = Some(vec![1, 0, 0, 0, 0, 0, 0, 0, 0]);
        sheet.sync_spell_slots();
        assert_eq!(sheet.meters.meters["spell_slot_1"].slot_number, 1);
        assert!(!sheet.meters.meters.contains_key("spell_slot_2"));
        // Clearing the override restores the SRD table on next sync.
        sheet.spell_slots_override = None;
        sheet.sync_spell_slots();
        assert_eq!(sheet.meters.meters["spell_slot_1"].slot_number, 4);
        assert_eq!(sheet.meters.meters["spell_slot_2"].slot_number, 3);
    }

    #[test]
    fn test_pact_magic_short_rest() {
        let mut sheet = leveled(ClassType::Warlock, 5);
        assert_eq!(sheet.pact_slots(), Some((2, 3)));
        assert_eq!(sheet.caster_level(), 0); // Pact doesn't combine
        sheet.sync_spell_slots();
        let m = &sheet.meters.meters["pact_slot_3"];
        assert_eq!(m.slot_number, 2);
        assert!(m.restore.short_rest);
        assert!(sheet.spend_spell_slot(3));
        assert!(sheet.spend_spell_slot(3));
        assert!(!sheet.spend_spell_slot(3));
        sheet.short_rest();
        assert_eq!(sheet.meters.meters["pact_slot_3"].spent, 0);
    }

    // ---- death saves ----

    #[test]
    fn test_damage_while_down() {
        let mut sheet = leveled(ClassType::Fighter, 1);
        sheet.health.current = 0;
        sheet.damage_while_down(1, false);
        assert_eq!(sheet.death_saves.failures, 1);
        sheet.damage_while_down(1, true); // crit: two failures
        assert_eq!(sheet.death_saves.failures, 3);
        assert!(sheet.is_dead());

        // SRD instant death from FULL HP: overflow >= max HP kills outright
        // (Wiki/07 combat.md:434 example: 12 max, at 6, takes 18 -> dead).
        let mut c = leveled(ClassType::Fighter, 1);
        c.health.max = 12;
        c.health.current = 6;
        assert!(c.check_instant_death(18));
        assert!(c.is_dead());
        let mut c = leveled(ClassType::Fighter, 1);
        c.health.max = 12;
        c.health.current = 6;
        assert!(
            !c.check_instant_death(17),
            "overflow 11 < max 12: down, not dead"
        );
        assert_eq!(c.health.current, 6, "non-lethal check mutates nothing");

        // Massive damage (>= max HP): instant death.
        let mut sheet2 = leveled(ClassType::Fighter, 1);
        sheet2.health.current = 0;
        sheet2.damage_while_down(30, false);
        assert!(sheet2.is_dead());
    }

    #[test]
    fn test_death_saves_terminate() {
        use crate::death::DeathSaveOutcome::*;
        use rand::SeedableRng;
        // Deterministic seeds: every run of saves must end in one of the
        // terminal outcomes, and counts must stay SRD-consistent.
        let mut saw_dead = false;
        let mut saw_stable = false;
        let mut saw_revived = false;
        for seed in 0..40u64 {
            let mut sheet = Character::default();
            sheet.health.current = 0;
            let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
            for _ in 0..40 {
                let (r, o) = sheet.roll_death_save(&mut rng);
                match o {
                    Dead => {
                        assert!(sheet.is_dead());
                        saw_dead = true;
                        break;
                    }
                    Stable => {
                        assert!(sheet.death_saves.stable);
                        saw_stable = true;
                        break;
                    }
                    Revived => {
                        assert_eq!(r.natural, Some(20));
                        assert_eq!(sheet.health.current, 1);
                        saw_revived = true;
                        break;
                    }
                    Success | Failure => {
                        assert!(sheet.death_saves.failures < 3);
                        assert!(sheet.death_saves.successes < 3);
                    }
                }
            }
        }
        assert!(saw_dead && saw_stable && saw_revived);
    }

    // ---- exhaustion ----

    #[test]
    fn test_exhaustion_srd_ladder() {
        let mut sheet = leveled(ClassType::Fighter, 1); // max HP 30, speed 30
        assert_eq!(sheet.speed_total(), 30);

        sheet.set_exhaustion(1);
        assert!(sheet.modifiers().check_disadvantage);
        assert!(!sheet.modifiers().attack_disadvantage);

        sheet.set_exhaustion(2);
        assert_eq!(sheet.speed_total(), 15); // halved

        sheet.set_exhaustion(3);
        assert!(sheet.modifiers().attack_disadvantage);
        assert!(sheet.modifiers().all_saves_disadvantaged);
        assert_eq!(
            sheet.modifiers().save_advantage(Score::Con),
            crate::sheet::roll::Advantage::Disadvantage
        );

        sheet.set_exhaustion(4);
        assert_eq!(sheet.max_health_total(), 15); // halved

        sheet.set_exhaustion(5);
        assert_eq!(sheet.speed_total(), 0);

        sheet.set_exhaustion(6);
        assert!(sheet.is_dead()); // level 6: death

        // Long rest reduces by 1 (SRD, with food/drink assumed).
        sheet.set_exhaustion(3);
        sheet.long_rest();
        assert_eq!(sheet.exhaustion, 2);

        // add_exhaustion stacks and clamps at 6.
        sheet.set_exhaustion(0);
        sheet.add_exhaustion(2);
        sheet.add_exhaustion(10);
        assert_eq!(sheet.exhaustion, 6);
    }

    // ---- damage resistances ----

    use crate::damage::{DamageType, ResistanceState};

    fn res_feat(name: &str, effects: Vec<Effect>) -> Feat {
        Feat {
            name: name.to_string(),
            desc: String::new(),
            feature: Some(Feature {
                name: name.to_string(),
                effects,
                ..Feature::default()
            }),
            source: None,
        }
    }

    #[test]
    fn test_resistance_grant_remove_lossless() {
        let mut sheet = Character::default();
        assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 11), 11);
        sheet.add_feat(res_feat(
            "Fire Resistance",
            vec![Effect::Resistance(DamageType::Fire)],
        ));
        assert_eq!(
            sheet.resistance_state(DamageType::Fire, true),
            ResistanceState::Resistant
        );
        assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 11), 5); // halved, floor
        assert_eq!(sheet.apply_resistance(DamageType::Cold, true, 11), 11);
        sheet.remove_grant("fire resistance");
        assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 11), 11);
    }

    #[test]
    fn test_immunity_and_vulnerability() {
        let mut sheet = Character::default();
        sheet.add_feat(res_feat(
            "Bait",
            vec![
                Effect::Immunity(DamageType::Poison),
                Effect::Vulnerability(DamageType::Radiant),
            ],
        ));
        assert_eq!(sheet.apply_resistance(DamageType::Poison, false, 20), 0);
        assert_eq!(sheet.apply_resistance(DamageType::Radiant, false, 7), 14);
    }

    #[test]
    fn test_nonmagical_weapon_resistance() {
        let mut sheet = Character::default();
        sheet.add_feat(res_feat(
            "Werewolf-ish",
            vec![Effect::NonmagicalWeaponResistance],
        ));
        assert_eq!(sheet.apply_resistance(DamageType::Slashing, false, 9), 4); // nonmagical
        assert_eq!(sheet.apply_resistance(DamageType::Slashing, true, 9), 9); // magical: full
        assert_eq!(sheet.apply_resistance(DamageType::Fire, false, 9), 9); // not weapon damage
    }

    #[test]
    fn test_petrified_resists_all_damage() {
        let mut sheet = Character::default();
        sheet.add_condition(Condition::new("Petrified", -1));
        assert_eq!(
            sheet.resistance_state(DamageType::Acid, true),
            ResistanceState::Resistant
        );
        assert_eq!(sheet.apply_resistance(DamageType::Acid, true, 8), 4);
        assert_eq!(
            sheet.resistance_state(DamageType::Poison, false),
            ResistanceState::Immune
        );
        sheet.remove_grant("petrified");
        assert_eq!(sheet.apply_resistance(DamageType::Acid, true, 8), 8);
    }

    #[test]
    fn test_resistance_and_vulnerability_cancel() {
        let mut sheet = Character::default();
        sheet.add_feat(res_feat(
            "Mixed",
            vec![
                Effect::Resistance(DamageType::Fire),
                Effect::Vulnerability(DamageType::Fire),
            ],
        ));
        assert_eq!(
            sheet.resistance_state(DamageType::Fire, true),
            ResistanceState::Normal
        );
        assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 10), 10);
    }

    // ---- armor class ----

    fn armored_item(name: &str, effects: Vec<Effect>) -> Item {
        let mut item = Item::new(name.to_string());
        for e in effects {
            item.add(e);
        }
        item
    }

    #[test]
    fn test_armor_class_derivation_srd() {
        let mut sheet = Character::default(); // Dex 10 (+0)
        sheet.ability_scores.dex = AbilityScore::new(14, 0); // +2
        // Unarmored: 10 + Dex.
        assert_eq!(sheet.armor_class_total(), 12);

        // Leather: 11 + Dex (uncapped).
        sheet.inventory.0.insert(
            "Leather Armor".to_string(),
            armored_item(
                "Leather Armor",
                vec![Effect::ArmorClassBase {
                    base: 11,
                    dex_cap: None,
                }],
            ),
        );
        sheet.equip("Leather Armor");
        assert_eq!(sheet.armor_class_total(), 13);

        // Shield: +2 flat, stacks with armor.
        sheet.inventory.0.insert(
            "Shield".to_string(),
            armored_item("Shield", vec![Effect::AcBonus(2)]),
        );
        sheet.equip("Shield");
        assert_eq!(sheet.armor_class_total(), 15);

        // Chain mail: 16, no Dex (heavy). Highest base wins over leather.
        sheet.inventory.0.insert(
            "Chain Mail".to_string(),
            armored_item(
                "Chain Mail",
                vec![Effect::ArmorClassBase {
                    base: 16,
                    dex_cap: Some(0),
                }],
            ),
        );
        sheet.equip("Chain Mail");
        assert_eq!(sheet.armor_class_total(), 18); // 16 + 0 + 2

        // Unequipping chain falls back to leather's formula.
        sheet.remove_grant("chain mail");
        assert_eq!(sheet.armor_class_total(), 15);

        // Flat override (statblock/house rule): formula bypassed, bonuses
        // still apply.
        sheet.armor_class.set(15);
        assert_eq!(sheet.armor_class_total(), 17); // 15 + shield 2
        sheet.armor_class.flat = None; // back to derived
        assert_eq!(sheet.armor_class_total(), 15);
    }

    #[test]
    fn test_unarmored_defense_features() {
        // Monk-style: 10 + Dex + Wis.
        let mut sheet = Character::default();
        sheet.ability_scores.dex = AbilityScore::new(16, 0); // +3
        sheet.ability_scores.wis = AbilityScore::new(14, 0); // +2
        assert_eq!(sheet.armor_class_total(), 13); // unarmored 10 + Dex
        sheet.add_feature(Feature {
            name: "Unarmored Defense".to_string(),
            effects: vec![Effect::AbilityAcBonus(Score::Wis)],
            ..Feature::default()
        });
        assert_eq!(sheet.armor_class_total(), 15); // + Wis
        sheet.remove_grant("unarmored defense");
        assert_eq!(sheet.armor_class_total(), 13);
    }

    #[test]
    fn test_unarmored_defense_suppressed_by_worn_armor() {
        // Barbarian-style UD (10 + Dex + Con) applies only while NOT
        // wearing armor; worn armor's formula wins outright.
        let mut sheet = Character::default();
        sheet.ability_scores.dex = AbilityScore::new(16, 0); // +3
        sheet.ability_scores.con = AbilityScore::new(16, 0); // +3
        sheet.add_feature(Feature {
            name: "Unarmored Defense".to_string(),
            effects: vec![Effect::AbilityAcBonus(Score::Con)],
            ..Feature::default()
        });
        assert_eq!(sheet.armor_class_total(), 16); // 10 + 3 + 3
        let mut chain = crate::Item::new("Chain Mail".to_string());
        chain.equipped = true;
        chain.feature = Some(Feature {
            name: "Armor Class: Chain Mail".to_string(),
            effects: vec![Effect::ArmorClassBase {
                base: 16,
                dex_cap: Some(0),
            }],
            ..Feature::default()
        });
        sheet.inventory.0.insert("chain-mail".to_string(), chain);
        assert_eq!(sheet.armor_class_total(), 16); // plate formula, no Con
    }

    #[test]
    fn test_mage_armor_and_unarmored_defense_do_not_stack() {
        // Both are unarmored formulas; the better one wins, they never
        // add together (monk with Mage Armor: max(13, 10+Wis) + Dex).
        let mut sheet = Character::default();
        sheet.ability_scores.dex = AbilityScore::new(16, 0); // +3
        sheet.ability_scores.wis = AbilityScore::new(20, 0); // +5
        sheet.add_feature(Feature {
            name: "Mage Armor".to_string(),
            effects: vec![Effect::ArmorClassBase {
                base: 13,
                dex_cap: None,
            }],
            ..Feature::default()
        });
        sheet.add_feature(Feature {
            name: "Unarmored Defense".to_string(),
            effects: vec![Effect::AbilityAcBonus(Score::Wis)],
            ..Feature::default()
        });
        assert_eq!(sheet.armor_class_total(), 18); // max(13, 15) + 3
    }

    // ---- race ----

    #[test]
    fn test_race_grants_are_lossless() {
        let mut sheet = Character::default();
        assert_eq!(sheet.ability_modifier_for(Score::Dex), 0);
        sheet.race = Some(Race {
            name: "Elf".to_string(),
            ability_bonuses: vec![AbilityScoreBonus {
                score: Score::Dex,
                bonus: 2,
            }],
            feature: Some(Feature {
                name: "Darkvision".to_string(),
                effects: vec![Effect::Sense(Sense::DarkVision)],
                ..Feature::default()
            }),
            ..Race::default()
        });
        assert_eq!(sheet.ability_modifier_for(Score::Dex), 1); // +2 score = +1 mod
        assert!(sheet.modifiers().has_sense(&Sense::DarkVision));

        // Racial speed overrides the sheet default.
        sheet.race = Some(Race {
            name: "Dwarf".to_string(),
            speed: Some(25),
            ..Race::default()
        });
        assert_eq!(sheet.speed_total(), 25);
        assert!(!sheet.modifiers().has_sense(&Sense::DarkVision));

        // Removing the race removes everything.
        sheet.race = None;
        assert_eq!(sheet.ability_modifier_for(Score::Dex), 0);
        assert_eq!(sheet.speed_total(), 30);
    }

    // ---- material components ----

    #[test]
    fn test_material_component_costs() {
        use crate::spells::{MaterialComponent, Spell};
        let mut sheet = Character::default();
        assert_eq!(sheet.purse.total_cp(), 0);

        // Identify-style: 100 gp pearl, consumed.
        let identify = Spell {
            name: "identify".to_string(),
            material: Some(MaterialComponent {
                name: "a pearl worth at least 100 gp".to_string(),
                cost: 100,
                consumed: true,
            }),
            ..Spell::default()
        };
        assert!(!sheet.can_afford_material(&identify));
        assert!(!sheet.pay_material_cost(&identify));
        assert_eq!(sheet.purse.total_cp(), 0); // failed payment pays nothing
        sheet.purse.gp = 150;
        assert!(sheet.can_afford_material(&identify));
        assert!(sheet.pay_material_cost(&identify));
        assert_eq!(sheet.purse.total_cp(), 50 * 100);

        // Pouch components (cost 0 / not consumed) are free by design.
        let fireball = Spell {
            name: "fireball".to_string(),
            material: Some(MaterialComponent {
                name: "a tiny ball of bat guano and sulfur".to_string(),
                cost: 0,
                consumed: false,
            }),
            ..Spell::default()
        };
        assert!(sheet.pay_material_cost(&fireball));
        assert_eq!(sheet.purse.total_cp(), 50 * 100);
    }

    #[test]
    fn legacy_gold_migrates_into_the_purse() {
        // A pre-purse save: {"gold": 15} with no purse.
        #[cfg(feature = "serde")]
        {
            let mut c: Character = serde_json::from_str(r#"{"name":"Old","gold":15}"#).unwrap();
            assert_eq!(c.purse.gp, 0);
            c.migrate_currency();
            assert_eq!(c.purse.gp, 15);
            assert_eq!(c.legacy_gold, 0);
            // The compat field never round-trips back out.
            let out = serde_json::to_string(&c).unwrap();
            assert!(!out.contains("legacy_gold"));
            assert!(out.contains("\"purse\""));
        }
    }
}
