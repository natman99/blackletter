//! Level-up flow (plan Task 5.2): compute what the next level grants
//! from the corpus `Levels` rows, then apply it to a `Character`.
//!
//! The plan is pure data (roll-vs-fixed HP is the caller's choice);
//! `Character::apply_level_up` mutates the sheet: level, HP, prose
//! feature grants, ASI bumps, and the subclass choice at the class's
//! archetype level.

use crate::database::corpus::Corpus;
use crate::sheet::AbilityScores;
use crate::sheet::class::ClassType;
use crate::sheet::feature::Feature;
use crate::sheet::source::Source;
use crate::sheet::{Character, LevelGrant, Score};

/// What the next level grants for one class in the stack.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelUpPlan {
    /// SRD class index ("fighter").
    pub class_index: String,
    /// The level being entered.
    pub new_level: i64,
    pub hit_die_max: i64,
    /// Fixed HP gain: half the die + 1 + CON modifier (PHB).
    pub hp_fixed: i64,
    /// Feature names granted at this level (corpus rows, display names).
    pub feature_names: Vec<String>,
    /// Charge meters for features whose names carry "(N uses)"
    /// (Action Surge, Indomitable); attached as `Effect::Meter` on
    /// grant.
    pub feature_meters: Vec<crate::sheet::meter::Meter>,
    /// Structured effects carried by the corpus feature rows
    /// (Unarmored Defense's `AbilityAcBonus`, …), keyed by feature name.
    pub feature_effects: Vec<(String, Vec<crate::feature::Effect>)>,
    /// ASI points at this level (2 per ASI; 0 = no ASI here).
    pub asi_points: i32,
    /// Non-empty when this is the class's subclass level and the sheet
    /// has no subclass yet: (subclass index, name) options.
    pub subclass_options: Vec<(String, String)>,
    /// Gain in spells known / cantrips known (known-caster bookkeeping).
    pub spells_known_gain: i32,
    pub cantrips_known_gain: i32,
}

/// Compute the plan for `current_level + 1` of one class. `con_mod`
/// must already include every source (race grants included). Returns
/// `None` past level 20 or for classes with no level rows.
#[must_use]
pub fn plan_level_up(
    corpus: &Corpus,
    class: &ClassType,
    current_level: i64,
    subclass_index: Option<&str>,
    con_mod: i64,
) -> Option<LevelUpPlan> {
    let class_index = class.index().to_string();
    let rows = corpus.levels_for(&class_index, None);
    let new_level = current_level + 1;
    let row = rows.iter().find(|l| i64::from(l.level) == new_level)?;
    let prev = rows.iter().find(|l| i64::from(l.level) == current_level);

    let hit_die_max = i64::from(class.get_hit_dice().max());
    let mut feature_names = Vec::new();
    let mut feature_meters = Vec::new();
    let mut feature_effects = Vec::new();
    for f in &row.features {
        if let Some(f) = corpus.feature(&f.index) {
            feature_names.push(f.name.clone());
            if let Some(m) = crate::sheet::feature::charge_meter(&f.name, &f.desc.join("\n")) {
                feature_meters.push(m);
            }
            if !f.effects.is_empty() {
                feature_effects.push((f.name.clone(), f.effects.clone()));
            }
        }
    }

    let asi_delta = row.ability_score_bonuses - prev.map_or(0, |p| p.ability_score_bonuses);
    debug_assert!(
        asi_delta == 0 || asi_delta == 1,
        "unexpected ASI delta {asi_delta}"
    );

    // Subclass prompt: the class's first subclass level, if none chosen.
    let mut subclass_options = Vec::new();
    if subclass_index.unwrap_or("").is_empty()
        && let Some(db) = corpus.class(&class_index)
    {
        for sub in &db.subclasses {
            let first = corpus
                .levels_for(&class_index, Some(&sub.index))
                .first()
                .map_or(i64::MAX, |l| i64::from(l.level));
            if first == new_level {
                subclass_options.push((sub.index.clone(), sub.name.clone()));
            }
        }
    }

    let gain = |field: fn(&crate::database::level::SpellcastingProgression) -> Option<i32>| {
        let new = row.spellcasting.as_ref().and_then(field).unwrap_or(0);
        let old = prev
            .and_then(|p| p.spellcasting.as_ref())
            .and_then(field)
            .unwrap_or(0);
        new - old
    };

    Some(LevelUpPlan {
        class_index,
        new_level,
        hit_die_max,
        hp_fixed: hit_die_max / 2 + 1 + con_mod,
        feature_names,
        feature_meters,
        feature_effects,
        asi_points: asi_delta * 2,
        subclass_options,
        spells_known_gain: gain(|p| p.spells_known),
        cantrips_known_gain: gain(|p| p.cantrips_known),
    })
}

/// SRD multiclassing prerequisites (Wiki/03:52). Multiple entries are
/// AND ("Dexterity 13 and Wisdom 13"). The fighter's "Strength 13 or
/// Dexterity 13" is the only OR — and the SRD JSON carries NO fighter
/// prerequisites at all, so the table's rule is special-cased here.
#[must_use]
pub fn meets_multiclass_prerequisites(
    scores: &AbilityScores,
    class_index: &str,
    mc: Option<&crate::database::class::MultiClassing>,
) -> bool {
    if class_index == "fighter" {
        return scores.str.get() >= 13 || scores.dex.get() >= 13;
    }
    mc.is_none_or(|mc| {
        mc.prerequisites.iter().all(|p| {
            p.ability_score
                .index
                .parse::<Score>()
                .is_ok_and(|score| scores.get(&score).get() >= i64::from(p.minimum_score))
        })
    })
}

/// Roll the HP gain for a level: (die result, total incl. CON mod).
/// The CON mod is recovered from `hp_fixed` (half die + 1 + CON).
#[must_use]
pub fn roll_hp_gain(plan: &LevelUpPlan) -> (i64, i64) {
    use rand::RngExt as _;
    let raw = rand::rng().random_range(1..=plan.hit_die_max);
    let con_mod = plan.hp_fixed - (plan.hit_die_max / 2 + 1);
    (raw, (raw + con_mod).max(1))
}

mod apply;
#[cfg(all(test, feature = "serde"))]
mod tests;
