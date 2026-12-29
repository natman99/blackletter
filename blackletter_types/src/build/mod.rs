//! Character creation (moved out of the GUI wizard, plan Task 5.1): the
//! draft is pure data, and `build_character` is a free function so the
//! grant math is testable without a window — and shared by the GUI
//! wizard and the CLI `build` command.
//!
//! `Draft` is the wizard's representation (option sets keyed by candidate
//! index); the declarative, name-keyed `BuildSpec` (added later in this
//! module) converts into the same machinery for headless builds.

use crate::database::corpus::Corpus;
use crate::sheet::{
    AbilityScores, Character, HitPoints, Item, Score, ability_score::AbilityScore, class::Class,
    skills::Skill, source::Source, spells::Spell, traits::Trait,
};
use serde::{Deserialize, Serialize};

pub mod execute;
pub mod expect;
pub mod validate;
// Small context helpers (keeps build_character readable without anyhow's
// Option-ext feature churn).
trait OptionCtx<T> {
    fn ctx_missing(self, what: &str, index: &str) -> anyhow::Result<T>;
}
impl<T> OptionCtx<T> for Option<T> {
    fn ctx_missing(self, what: &str, index: &str) -> anyhow::Result<T> {
        self.ok_or_else(|| anyhow::anyhow!("corpus has no {what} {index}"))
    }
}

mod build_character;
mod companions;
mod traits;
pub use build_character::build_character;
pub use companions::*;
pub use traits::*;

/// Everything the wizard collects, as plain data (testable without gpui).
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub name: String,
    pub race: Option<String>,
    pub subrace: Option<String>,
    pub class: Option<String>,
    pub background: Option<String>,
    /// Standard-array values assigned per `Score::ALL` slot (str..cha).
    pub scores: [Option<i64>; 6],
    /// Per pending option: the chosen candidate indexes.
    pub choices: Vec<Vec<usize>>,
    /// Spell indexes chosen for the starting-spell prompts.
    pub cantrips: Vec<String>,
    pub known: Vec<String>,
    /// Picks for a race whose ability bonuses are a choice (variant
    /// human pack row): ability-score indexes like "dex", "int".
    pub ability_bonuses: Vec<String>,
    /// TCE "Customizing Your Origin" (p.8): when non-empty this REPLACES
    /// the race/subrace Ability Score Increase trait entirely. The bonus
    /// sizes must match the race's increases exactly (a +2 stays a +2),
    /// and no two increases may land on the same score.
    pub custom_origin_bonuses: Vec<crate::sheet::feature::AbilityScoreBonus>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellPrompt {
    Cantrips,
    Known,
}

impl SpellPrompt {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            SpellPrompt::Cantrips => "cantrip",
            SpellPrompt::Known => "spell",
        }
    }

    /// Spell level the prompt draws from (0 = cantrips).
    #[must_use]
    pub fn spell_level(self) -> i64 {
        match self {
            SpellPrompt::Cantrips => 0,
            SpellPrompt::Known => 1,
        }
    }
}

/// The starting-spell prompts a class owes at level 1: (prompt, count).
/// Known-caster counts come from the Levels row; the wizard's spellbook
/// six is SRD prose ("a spellbook containing six 1st-level wizard
/// spells"), not a column, so it is special-cased. Full-list prepared
/// casters (cleric/druid) get no prompt — `build_character` grants their
/// whole 1st-level list per the 2014 prepared rule.
#[must_use]
pub fn spell_prompts(corpus: &Corpus, class_index: &str) -> Vec<(SpellPrompt, usize)> {
    let Some(row) = corpus.level_row(class_index, 1) else {
        return Vec::new();
    };
    let Some(sc) = row.spellcasting.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(n) = sc.cantrips_known.filter(|n| *n > 0) {
        out.push((SpellPrompt::Cantrips, n as usize));
    }
    let known = match sc.spells_known.filter(|n| *n > 0) {
        Some(n) => Some(n as usize),
        None if class_index == "wizard" => Some(6),
        None => None,
    };
    if let Some(n) = known {
        out.push((SpellPrompt::Known, n));
    }
    out
}

/// Candidate indexes the draft has ALREADY been granted: background and
/// class skill proficiencies, race languages, the class's fixed
/// proficiency references, and items in the class's fixed equipment
/// package. Nothing on the sheet applies twice, so the choice steps
/// cross these off and refuse to toggle them.
#[must_use]
pub fn granted_indexes(corpus: &Corpus, draft: &Draft) -> std::collections::HashSet<String> {
    let mut g = std::collections::HashSet::new();
    if let Some(bi) = draft.background.as_deref()
        && let Some(b) = corpus.background(bi)
    {
        g.extend(b.starting_proficiencies.iter().map(|p| p.index.clone()));
    }
    if let Some(ri) = draft.race.as_deref()
        && let Some(r) = corpus.race(ri)
    {
        g.extend(r.languages.iter().map(|l| l.index.clone()));
    }
    if let Some(ci) = draft.class.as_deref()
        && let Some(c) = corpus.class(ci)
    {
        g.extend(c.proficiencies.iter().map(|p| p.index.clone()));
        g.extend(
            c.starting_equipment
                .iter()
                .map(|e| e.equipment.index.clone()),
        );
    }
    g
}

/// Add an item to the inventory, STACKING quantity when the same item
/// arrives twice (the warlock's picked dagger next to its fixed two;
/// the acolyte's spellbook next to the wizard's). A plain insert would
/// silently drop one of them.
fn grant_item(c: &mut Character, item: Item) {
    if let Some(existing) = c.inventory.0.get_mut(&item.name) {
        existing.quantity += item.quantity;
    } else {
        c.inventory.0.insert(item.name.clone(), item);
    }
}

/// Grant one starting-equipment reference by index: the mundane
/// equipment table first, then the magic-items table (the hermit's
/// potion of healing is a magic item the equipment rows do not carry).
/// Magic items arrive as plain inventory: name + description, no
/// cost/weight bookkeeping, no roll.
#[cfg(feature = "serde")]
fn grant_equipment_ref(corpus: &Corpus, c: &mut Character, index: &str, quantity: i64) {
    if let Some(eq) = corpus.item(index)
        && let Ok(mut item) = Item::try_from_database(eq.clone())
    {
        item.quantity = quantity.max(1) as i32;
        item.equipped = eq.armor_class.is_some();
        grant_item(c, item);
        return;
    }
    if let Some(mi) = corpus.magic_item(index) {
        let item = Item {
            name: mi.name.clone(),
            description: mi.desc.join("\n"),
            quantity: quantity.max(1) as i32,
            ..Default::default()
        };
        grant_item(c, item);
    }
}

/// The multiset of a race's ability-score increases: fixed row bonuses,
/// subrace bonuses, and one bonus per CHOSEN option slot (rows are
/// uniform per slot; the first option's size stands in). TCE's
/// Customizing Your Origin reassigns exactly this multiset.
pub fn race_increase_pool(
    race_db: &crate::database::race::Race,
    subrace_db: Option<&crate::database::race::DatabaseSubrace>,
) -> Vec<i64> {
    let mut pool: Vec<i64> = race_db.ability_bonuses.iter().map(|b| b.bonus).collect();
    if let Some(sub) = subrace_db {
        pool.extend(sub.ability_bonuses.iter().map(|b| b.bonus));
    }
    if let Some(opts) = &race_db.ability_bonus_options {
        let each = opts.from.options.first().map(|o| o.bonus).unwrap_or(1);
        pool.extend(std::iter::repeat_n(
            each,
            usize::try_from(opts.choose).unwrap_or(0),
        ));
    }
    pool.sort_unstable();
    pool
}

/// A whole character, name-keyed and corpus-resolved: the CLI's input
/// for end-to-end builds. Unlike the wizard's `Draft` (candidate
/// indexes, a UI artifact), every reference here is a corpus index or
/// display name, so a spec written from an online build guide stays
/// readable and survives corpus row reordering. Anything the executor
/// cannot resolve is a HARD error naming the option — that is the
/// verification signal for "can blackletter express this build?".
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BuildSpec {
    pub name: String,
    /// Corpus index or display name ("elf" / "High Elf").
    pub race: String,
    #[serde(default)]
    pub subrace: Option<String>,
    /// Ordered multiclass stack; the first entry is the level-1 class.
    pub classes: Vec<ClassEntry>,
    pub background: String,
    /// BASE scores (pre-racial), keyed "str".."cha"; all six required.
    pub scores: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub choices: Choices,
    #[serde(default)]
    pub spells: SpellPicks,
    /// Level-1 feats from non-level sources (variant human's bonus feat).
    /// ASI feats live in `progression.levels`.
    #[serde(default)]
    pub feats: Vec<String>,
    #[serde(default)]
    pub progression: Progression,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClassEntry {
    pub class: String,
    /// Levels taken in THIS class (total across entries <= 20).
    pub levels: i64,
    /// Applied at the class's subclass level (plan_level_up options).
    #[serde(default)]
    pub subclass: Option<String>,
}

/// Name-keyed starting choices beyond spells. The resolver maps each
/// value into the class/background option sets (index first, then
/// case-insensitive display name); unresolvable values error with the
/// set's valid options printed.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Choices {
    /// Class skill-choice picks (e.g. "arcana"). Background/race gains
    /// are automatic and must NOT be listed.
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    /// Chosen alternatives from the class equipment prompts
    /// ("component-pouch"); the fixed package is automatic.
    #[serde(default)]
    pub equipment: Vec<String>,
    /// Build-guide shopping: corpus equipment rows bought over the
    /// leveling journey (scale mail, shield, ...). Armor bought this
    /// way is equipped and drives AC like starting armor; background
    /// gold is not charged (creation gold is not the constraint).
    #[serde(default)]
    pub purchases: Vec<String>,
    /// Picks from a race's `skill_options` (variant human). Class skill
    /// picks stay in `skills`; background skills are automatic.
    #[serde(default)]
    pub race_skills: Vec<String>,
    /// Cantrips from a race/subrace trait that offers one (the high
    /// elf's "High Elf Cantrip"). Validated against the race rows;
    /// lands as a prepared cantrip outside the class cantrip budget.
    #[serde(default)]
    pub race_cantrips: Vec<String>,
    /// Named feature rows to grant at level 1 (e.g. the chosen fighting
    /// style "archery"). The generic parent feature is granted by the
    /// class rows; these name the specific option.
    #[serde(default)]
    pub features: Vec<String>,
    /// Picks for a race with chosen ability bonuses (variant human:
    /// ["dex", "int"]).
    #[serde(default)]
    pub ability_bonuses: Vec<String>,
    /// TCE "Customizing Your Origin" (p.8): replaces the race/subrace
    /// increases entirely; sizes must match the race's increases and
    /// scores must be distinct (validated).
    #[serde(default)]
    pub custom_origin_bonuses: Vec<crate::sheet::feature::AbilityScoreBonus>,
    /// Class proficiency picks that are not skills (monk's artisan's
    /// tools/instrument option etc.).
    #[serde(default)]
    pub tools: Vec<String>,
    /// Expertise picks (bard/rogue Expertise, Skill Expert): skills
    /// already proficient on this build whose proficiency bonus is
    /// doubled. The count must not exceed what the class stack and
    /// feats offer; no skill may be picked twice.
    #[serde(default)]
    pub expertise: Vec<String>,
    /// Skill-proficiency picks for feats that grant "proficiency in one
    /// skill of your choice" (Skill Expert). Count must not exceed the
    /// feats' `ChooseSkill` markers; the skill must not already be
    /// proficient by another source.
    #[serde(default)]
    pub feat_skills: Vec<String>,
    /// Companion picks for features whose companion is chosen (the TCE
    /// primal companion: "beast-of-the-land"). One pick per companion
    /// choice the class stack reaches; validated against the granting
    /// feature's option indexes (display names resolve too).
    #[serde(default)]
    pub companions: Vec<String>,
}

/// Starting spells, name-keyed. `known` is the TOTAL known list
/// (level-1 picks plus level-up gains), validated against the Levels
/// rows' `spells_known`/`cantrips_known` deltas for the class stack.
/// Cleric/druid ignore these (whole-list auto-prepare).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpellPicks {
    #[serde(default)]
    pub cantrips: Vec<String>,
    #[serde(default)]
    pub known: Vec<String>,
    /// Warlock Mystic Arcanum, in gained order: pick 0 is the 6th-level
    /// spell (warlock 11), then 7th (13), 8th (15), 9th (17). Each lands
    /// as a known spell plus a 1/long-rest meter.
    #[serde(default)]
    pub mystic_arcanum: Vec<String>,
    /// Bard Magical Secrets: spells from ANY class list (the point is
    /// bypassing the class-list check). Count must equal what the bard
    /// entry has taken (2 at 6/10/14, +2 for eloquence at 11).
    #[serde(default)]
    pub magical_secrets: Vec<String>,
    /// Wizard Spell Mastery (wizard 11): exactly two 1st-2nd level
    /// spells already in the spellbook.
    #[serde(default)]
    pub spell_mastery: Vec<String>,
    /// Wizard Signature Spells (wizard 17): exactly two 3rd level
    /// spells already in the spellbook; each gets a 1/long-rest meter.
    #[serde(default)]
    pub signature_spells: Vec<String>,
    /// Expanded-list replacements: swap a spell granted by a subclass's
    /// expanded table for another spell of the same level (Clockwork
    /// Magic's replacement clause). Validated against the typed grant
    /// table in `database::grants` — a subclass with no modeled
    /// replacement rule is refused, never guessed.
    #[serde(default)]
    pub replacements: Vec<SpellReplacement>,
}

/// One expanded-table swap: `from` must be a table spell already on the
/// sheet; `to` is validated against the subclass's grant rule (lists,
/// schools, level cap) and must match `from`'s spell level.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpellReplacement {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum HpMode {
    /// PHB fixed: half the die + 1 + CON (per level).
    #[default]
    Fixed,
    /// Roll per level; `--seed` makes it reproducible.
    Rolled,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Progression {
    #[serde(default)]
    pub hp: HpMode,
    /// One entry per ASI level: exactly one of `feat` or `asi`.
    /// Missing entries are errors — the spec must state every ASI.
    #[serde(default)]
    pub levels: Vec<LevelChoice>,
    /// Optional per-level class sequence for interleaved multiclass
    /// progressions: one class name per character level from 2 to the
    /// total, naming which `classes` entry gains that level. The first
    /// mention of a non-first entry is where that class is ENTERED
    /// (prereq gate, reduced proficiencies, level-1 features). Counts
    /// must match the entries' `levels`; the default is contiguous
    /// blocks in entry order.
    #[serde(default)]
    pub level_order: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LevelChoice {
    /// Character level the choice lands at (>= 2).
    pub level: i64,
    /// Feat taken instead of the ASI (corpus index or name).
    #[serde(default)]
    pub feat: Option<String>,
    /// Score bumps, keyed "str".."cha"; values 1..=2, sum == 2.
    #[serde(default)]
    pub asi: std::collections::BTreeMap<String, i64>,
    /// Named feature rows to grant at this level (eldritch invocations,
    /// pact boons, Metamagic options — corpus rows the class Levels row
    /// only references generically).
    #[serde(default)]
    pub features: Vec<String>,
    /// Named feature rows RENOUNCED at this level, applied before
    /// `features` grants (warlock invocation retraining: "Retrain
    /// Fiendish Vigor -> Improved Pact Weapon"). The removed name must
    /// already be a grant on the sheet.
    #[serde(default)]
    pub replace_features: Vec<String>,
}

impl BuildSpec {
    /// Shape validation independent of the corpus: everything that can
    /// be checked before any lookup happens. Returns ALL problems.
    #[must_use]
    pub fn validate(&self) -> Vec<String> {
        let mut bad = Vec::new();
        if self.name.trim().is_empty() {
            bad.push("name must not be empty".into());
        }
        if self.race.trim().is_empty() {
            bad.push("race must not be empty".into());
        }
        if self.background.trim().is_empty() {
            bad.push("background must not be empty".into());
        }
        if self.classes.is_empty() {
            bad.push("classes must contain at least one entry".into());
        }
        let mut total = 0i64;
        for (i, c) in self.classes.iter().enumerate() {
            if c.class.trim().is_empty() {
                bad.push(format!("classes[{i}].class must not be empty"));
            }
            if c.levels < 1 {
                bad.push(format!("classes[{i}].levels must be >= 1"));
            }
            total += c.levels.max(0);
        }
        if total > 20 {
            bad.push(format!("total level {total} exceeds 20"));
        }
        let want: std::collections::BTreeSet<&str> = Score::ALL_STR.iter().copied().collect();
        let got: std::collections::BTreeSet<&str> =
            self.scores.keys().map(String::as_str).collect();
        if got != want {
            let missing: Vec<&str> = want.difference(&got).copied().collect();
            let extra: Vec<&str> = got.difference(&want).copied().collect();
            bad.push(format!(
                "scores must have exactly the six keys str..cha \
                 (missing {missing:?}, unexpected {extra:?})"
            ));
        }
        for (k, v) in &self.scores {
            if !(1..=30).contains(v) {
                bad.push(format!("scores.{k} = {v} is outside 1..=30"));
            }
        }
        let mut seen_levels = std::collections::BTreeSet::new();
        for lc in &self.progression.levels {
            if lc.level < 2 {
                bad.push(format!("progression level {} must be >= 2", lc.level));
            }
            if !seen_levels.insert(lc.level) {
                bad.push(format!("progression level {} listed twice", lc.level));
            }
            let has_asi = !lc.asi.is_empty();
            match (&lc.feat, has_asi) {
                (Some(_), true) => {
                    bad.push(format!(
                        "progression level {}: give either feat or asi",
                        lc.level
                    ));
                }
                (None, false) if lc.features.is_empty() => {
                    bad.push(format!("progression level {}: needs feat or asi", lc.level));
                }
                _ => {}
            }
            if has_asi {
                let mut sum = 0i64;
                for (k, v) in &lc.asi {
                    if !Score::ALL_STR.contains(&k.as_str()) {
                        bad.push(format!(
                            "progression level {}: asi key {k:?} is not str..cha",
                            lc.level
                        ));
                    }
                    if !(1..=2).contains(v) {
                        bad.push(format!(
                            "progression level {}: asi[{k}] = {v}, must be 1 or 2",
                            lc.level
                        ));
                    }
                    sum += *v.max(&0);
                }
                if sum != 2 {
                    bad.push(format!(
                        "progression level {}: asi points sum to {sum}, must be 2",
                        lc.level
                    ));
                }
            }
        }
        // Duplicate class entries: the sheet's class list can't tell two
        // entries of the same class apart, so dips must be one entry.
        {
            let mut seen = std::collections::BTreeSet::new();
            for (i, c) in self.classes.iter().enumerate() {
                if !seen.insert(c.class.to_lowercase()) {
                    bad.push(format!("classes[{i}]: duplicate class entry {:?}", c.class));
                }
            }
        }
        if let Some(order) = &self.progression.level_order {
            if order.len() as i64 != total - 1 {
                bad.push(format!(
                    "progression.level_order has {} entries, must be one per \
                     character level 2..={total} ({})",
                    order.len(),
                    total - 1
                ));
            }
            let mut counts = vec![0usize; self.classes.len()];
            for (lvl, name) in order.iter().enumerate() {
                match self
                    .classes
                    .iter()
                    .position(|c| c.class.eq_ignore_ascii_case(name))
                {
                    None => bad.push(format!(
                        "level_order for character level {}: {name:?} matches no \
                         classes entry ({})",
                        lvl + 2,
                        self.classes
                            .iter()
                            .map(|c| c.class.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                    Some(pos) => counts[pos] += 1,
                }
            }
            for (pos, c) in self.classes.iter().enumerate() {
                // Entry 0's level 1 is the character's own level 1; every
                // other entry's first level_order mention IS its entry.
                let want = c.levels - if pos == 0 { 1 } else { 0 };
                if counts[pos] as i64 != want {
                    bad.push(format!(
                        "level_order gives {:?} {} level(s), entry says {want}",
                        c.class, counts[pos]
                    ));
                }
            }
        }
        bad
    }
}

#[cfg(test)]
mod companion_refresh_tests;
#[cfg(test)]
pub(crate) mod tests;
