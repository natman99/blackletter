//! Startup corpus loader (plan Task 4.1): loads the vendored
//! 5e-database SRD JSON into indexed in-memory tables. Every entry is
//! edition-tagged; the default and only auto-loaded edition is 2014.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

use super::{
    background::Background,
    class::DatabaseClass,
    companion::{DatabaseCompanion, StatBlock},
    condition::Condition,
    feat::DatabaseFeat,
    feature::DatabaseFeature,
    item::{Equipment, EquipmentCategory},
    level::DatabaseLevel,
    magic_item::MagicItem,
    monster::DatabaseMonster,
    race::Race,
    reference::{Edition, Reference},
    rule_section::RuleSection,
    skill::Skill,
    spell::DatabaseSpell,
    subclass::DatabaseSubclass,
    traits::Trait as DatabaseTrait,
};

/// Expand every equipment_category-backed option set on class and
/// background rows into concrete members. Runs at corpus load AND after
/// every pack merge, so pack-provided rows get the same treatment as
/// SRD rows.
fn expand_class_option_sets(
    classes: &mut [DatabaseClass],
    backgrounds: &mut [Background],
    categories: &[EquipmentCategory],
) {
    for class in classes {
        for opt in &mut class.starting_equipment_options {
            opt.expand_categories(categories);
        }
        for opt in &mut class.proficiency_choices {
            opt.expand_categories(categories);
        }
    }
    for bg in backgrounds {
        for opt in &mut bg.proficiency_choices {
            opt.expand_categories(categories);
        }
        for opt in &mut bg.starting_equipment_options {
            opt.expand_categories(categories);
        }
    }
}

/// The whole SRD, indexed. Immutable after load.
#[derive(Debug, Clone, Default)]
pub struct Corpus {
    pub edition: Edition,
    pub spells: Vec<DatabaseSpell>,
    pub items: Vec<Equipment>,
    pub equipment_categories: Vec<EquipmentCategory>,
    pub feats: Vec<DatabaseFeat>,
    pub levels: Vec<DatabaseLevel>,
    pub features: Vec<DatabaseFeature>,
    pub races: Vec<Race>,
    pub subraces: Vec<super::race::DatabaseSubrace>,
    pub classes: Vec<DatabaseClass>,
    pub subclasses: Vec<DatabaseSubclass>,
    pub backgrounds: Vec<Background>,
    pub traits: Vec<DatabaseTrait>,
    pub conditions: Vec<Condition>,
    /// Wiki-only reference tables: never granted onto sheets,
    /// browsed/searched by the wiki tab and CLI (plan wiki Phase A).
    pub magic_items: Vec<MagicItem>,
    pub skills: Vec<Skill>,
    pub rule_sections: Vec<RuleSection>,
    /// SRD creature stat blocks. Not granted onto sheets directly; the
    /// companion layer points at them for monster-backed minions
    /// (familiars, beast companions, thralls) and the wiki browses them.
    pub monsters: Vec<DatabaseMonster>,
    /// Owner-linked creature definitions (`5e-SRD-Companions.json`):
    /// stat FORMULAS over the owner, granted by `Effect::Companion`.
    pub companions: Vec<DatabaseCompanion>,
    /// Indexes of rows a merged content pack ADDED or REPLACED (system
    /// and campaign layers). SRD-only corpora leave this empty; the
    /// wiki stamps rows `Pack` from it. Indexes are globally unique
    /// across tables here — `build_indexes` already relies on that.
    pub pack_touched: std::collections::HashSet<String>,
    /// Applied house rules (roadmap item 3): index -> the per-field
    /// notes `Overrides::apply` recorded, citations included. The rows
    /// themselves carry the ruled values; this map is the join that
    /// answers "what did WE rule, and where does the ruling come from".
    pub house_rules: std::collections::BTreeMap<String, Vec<HouseRuleNote>>,
    /// Visibility corpus tags (VTT plan Phase 0): index -> non-default
    /// visibility, loaded from a pack sidecar `visibility.json`
    /// (`[{"index": "manticore-king", "visibility": "dm-only"}]`).
    /// Absent = Public; the SRD never appears here. The wiki stamps
    /// rows from this map, and the Player Window filters on the stamp.
    /// (Plain field: `Corpus` is a runtime type, not a serde type —
    /// the sidecar rows are the serde surface.)
    pub visibility: std::collections::BTreeMap<String, super::super::wiki::entry::Visibility>,
    indexes: CorpusIndexes,
}

/// One row of a pack's `visibility.json` sidecar.
#[cfg(feature = "serde")]
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
struct VisibilityTag {
    index: String,
    visibility: super::super::wiki::entry::Visibility,
}

/// One applied house-rule note: which field changed on a corpus row,
/// the ruled value as display text, and the citation (session, ruling
/// date, or `Wiki/NN:line` reference) — the doc_id discipline the
/// provenance work established, applied to house rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HouseRuleNote {
    pub field: String,
    pub value: String,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
struct CorpusIndexes {
    by_index: HashMap<String, usize>,
    class_levels: HashMap<(String, Option<String>), Vec<usize>>,
    /// Monster indexes live apart from `by_index`: the SRD reuses names
    /// across tables (monster `druid` vs class `druid`, monster `pony`
    /// vs item `pony`), and `by_index` must stay globally unique for
    /// cross-table reference resolution.
    monster_by_index: HashMap<String, usize>,
    /// Companion definitions likewise keep their own index space: a
    /// companion named `drake-companion` sits beside the FEATURE of the
    /// same name that grants it.
    companion_by_index: HashMap<String, usize>,
}

mod load;
mod lookup;
mod merge;
#[cfg(all(test, feature = "serde"))]
mod tests;
