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
mod death_res;
mod derived;
mod grants;
#[cfg(feature = "serde")]
pub mod levelup;
pub mod lore;
pub mod meter;
pub mod proficiencies;
pub mod purse;
pub mod race;
mod rest;
mod rolls;
pub mod saving_throws;
pub mod senses;
mod slots;
pub mod source;
pub mod spell_slots;
mod sync;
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
mod tests;
