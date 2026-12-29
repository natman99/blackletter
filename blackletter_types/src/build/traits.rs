//! The traits slice of the build module (root: `build/mod.rs`).
//! `use super::*` keeps the root's imports and types in scope.

use super::*;

/// Trait-borne "choose X from Y" proficiency prompts (half-elf's Skill
/// Versatility, dwarf's Tool Proficiency), in race-row then
/// subrace-row order, converted to the unified `ChoiceOption` so the
/// wizard, the spec resolver, and the executor treat them exactly like
/// class prompts. They occupy `draft.choices` immediately after the
/// class proficiency prompts.
#[must_use]
pub fn trait_proficiency_prompts(
    corpus: &Corpus,
    race: Option<&str>,
    subrace: Option<&str>,
) -> Vec<crate::database::options::ChoiceOption> {
    let mut indexes: Vec<String> = Vec::new();
    if let Some(r) = race.and_then(|r| corpus.race(r)) {
        indexes.extend(r.traits.iter().map(|t| t.index.clone()));
    }
    if let Some(s) = subrace.and_then(|s| corpus.subrace(s)) {
        indexes.extend(s.racial_traits.iter().map(|t| t.index.clone()));
    }
    let mut prompts = Vec::new();
    for ti in indexes {
        let Some(row) = corpus.traits.iter().find(|t| t.index == ti) else {
            continue;
        };
        let Some(pc) = &row.proficiency_choices else {
            continue;
        };
        prompts.push(crate::database::options::ChoiceOption {
            desc: row.name.clone(),
            choose: pc.choose,
            kind: pc.type_field.clone(),
            from: Some(crate::database::options::OptionSet {
                set_type: pc.from.option_set_type.clone(),
                options: pc
                    .from
                    .options
                    .iter()
                    .map(|o| crate::database::options::OptionItem {
                        item_type: o.option_type.clone(),
                        item: Some(crate::database::reference::Reference::new(
                            &o.item.index,
                            &o.item.name,
                        )),
                        ..Default::default()
                    })
                    .collect(),
                equipment_category: None,
            }),
        });
    }
    prompts
}

/// The background row's "choose N" proficiency grants (noble's gaming
/// set, folk hero's artisan's tools, soldier's land vehicles): same
/// machinery as the class `proficiency_choices`, occupying
/// `draft.choices` immediately after the trait prompts.
pub fn background_proficiency_prompts(
    corpus: &Corpus,
    background: Option<&str>,
) -> Vec<crate::database::options::ChoiceOption> {
    background_row(corpus, background)
        .map(|b| b.proficiency_choices.clone())
        .unwrap_or_default()
}

/// The background row's "choose an item" equipment grants
/// (entertainer's musical instrument), ordered in `draft.choices`
/// immediately after the background proficiency prompts.
pub fn background_equipment_options(
    corpus: &Corpus,
    background: Option<&str>,
) -> Vec<crate::database::options::ChoiceOption> {
    background_row(corpus, background)
        .map(|b| b.starting_equipment_options.clone())
        .unwrap_or_default()
}

/// Resolve a background reference: index first, name as fallback
/// (sheets and older specs sometimes carry the display name).
pub(super) fn background_row<'a>(
    corpus: &'a Corpus,
    background: Option<&str>,
) -> Option<&'a crate::database::background::Background> {
    let b = background?;
    corpus.background(b).or_else(|| {
        corpus
            .backgrounds
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(b))
    })
}

/// Apply one chosen candidate from a proficiency prompt: skill refs
/// land on the skills field, everything else (tools, weapons, armor)
/// on the proficiency set.
pub(super) fn apply_choice_candidate(c: &mut Character, index: &str) {
    if let Some(name) = index.strip_prefix("skill-")
        && let Ok(skill) = name.parse::<Skill>()
    {
        c.skills.proficiencies.insert(skill);
    } else {
        c.proficiencies.add_index(index);
    }
}

/// Level-gated spell grants from a trait row (infernal legacy, drow
/// magic). Idempotent: spells already on the sheet are skipped. Gated
/// spells (prereq > 1) get a 1/long-rest meter per the SRD's "once
/// with this trait" phrasing; the level-1 entry is at will
/// (thaumaturgy) and gets no meter.
pub(super) fn grant_trait_spells(
    corpus: &Corpus,
    c: &mut Character,
    row: &crate::database::traits::Trait,
) {
    use crate::sheet::meter::{Meter, RestoreTime};
    for group in &row.spells {
        if group.prerequisite.index > c.classes.total_level() {
            continue;
        }
        for sp in &group.spells {
            let Some(db) = corpus.spells.iter().find(|s| s.index == sp.index) else {
                continue;
            };
            if !c.spells.spells.contains_key(&db.name)
                && let Ok(sheet_spell) =
                    crate::sheet::spells::Spell::try_from_database(db.clone(), c)
            {
                c.spells.spells.insert(db.name.clone(), sheet_spell);
            }
            // The meter is ensured independently of the spell: level-up
            // prunes grant-derived meters (prune_grant_meters), so a
            // level-down/level-up round trip drops the racial pool on
            // the way down (correct: the prereq no longer holds) and
            // this pass must put it back on the way up even though the
            // spell itself never left the sheet.
            if group.prerequisite.index > 1 {
                c.meters.meters.entry(db.name.clone()).or_insert_with(|| {
                    Meter::new(
                        db.name.clone(),
                        1,
                        RestoreTime {
                            short_rest: false,
                            long_rest: true,
                        },
                    )
                });
            }
        }
    }
}

/// Re-run racial trait grants after a level-up: spells whose character-
/// level prereqs just opened (hellish rebuke at 3, fireball at 5,
/// faerie fire at 3, …) land with their long-rest meters, and fixed
/// trait proficiencies are re-applied. Traits are matched by name
/// against the corpus trait rows; fully idempotent.
pub fn refresh_racial_trait_grants(corpus: &Corpus, c: &mut Character) {
    let names: Vec<String> = c.traits.iter().map(|t| t.name.clone()).collect();
    for name in names {
        if let Some(row) = corpus.traits.iter().find(|t| t.name == name) {
            for p in &row.proficiencies {
                c.proficiencies.add_index(&p.index);
            }
            grant_trait_spells(corpus, c, row);
        }
    }
}

/// Feature-granted spell entries — the primitive behind "You learn the
/// find familiar spell and can cast it as a ritual" (Pact of the Chain).
/// The sheet's features decide: every feature row the character holds
/// contributes its `spells` groups; a group's `prerequisite.index` is a
/// character level and gates the grant, like a trait's. Once granted the
/// entry rides the feature — it is pruned when the feature is gone, not
/// when a level dips (the level-up path can't hand out a feature below
/// its row level anyway). Provenance rides on the entry (`Spell::from_feature`),
/// so a spell the class learned the ordinary way is never pruned or
/// re-prepared by this pass, and a spell granted by a feature that goes
/// away (level down, warlock retraining) goes with it.
///
/// The PHB's "the spell doesn't count against your number of spells
/// known" is why no known-count bookkeeping happens here.
pub fn refresh_feature_spell_grants(corpus: &Corpus, c: &mut Character) {
    let total = c.classes.total_level();
    // Feats ride `c.feats`, not `c.features.inner`; a feat that grants a
    // spell (Telekinetic's Mage Hand) must be in the held set too.
    let held: Vec<String> = c
        .features
        .inner
        .iter()
        .map(|f| f.name.clone())
        .chain(c.feats.iter().map(|f| f.name.clone()))
        .collect();
    // A sheet feature can ride a Features row (class/subclass features)
    // or a Feats row (a feat's own name); both carry spell groups.
    let name_eq = |row_name: &str, held_name: &str| {
        crate::database::grants::name_eq(row_name, held_name)
            || row_name
                .rsplit(':')
                .next()
                .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), held_name))
            || held_name
                .rsplit(':')
                .next()
                .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), row_name))
    };
    for name in &held {
        let groups: Option<&Vec<crate::database::traits::TraitSpellGroup>> = corpus
            .features
            .iter()
            .find(|f| name_eq(&f.name, name))
            .map(|f| &f.spells)
            .or_else(|| {
                corpus
                    .feats
                    .iter()
                    .find(|f| name_eq(&f.name, name))
                    .map(|f| &f.spells)
            });
        let Some(groups) = groups else {
            continue;
        };
        for group in groups {
            if group.prerequisite.index > total {
                continue;
            }
            for sp in &group.spells {
                let Some(db) = corpus.spells.iter().find(|s| s.index == sp.index) else {
                    continue;
                };
                match c.spells.spells.get_mut(&db.name) {
                    Some(existing) => {
                        // Only our own grant may be re-stamped; a spell the
                        // class learned keeps its own preparation state.
                        if existing
                            .from_feature
                            .as_deref()
                            .is_none_or(|f| crate::database::grants::name_eq(f, name))
                        {
                            existing.from_feature = Some(name.clone());
                            if group.prepared {
                                existing.prepared = true;
                            }
                        }
                    }
                    None => {
                        if let Ok(mut sheet_spell) =
                            crate::sheet::spells::Spell::try_from_database(db.clone(), c)
                        {
                            sheet_spell.prepared = group.prepared;
                            sheet_spell.from_feature = Some(name.clone());
                            c.spells.spells.insert(db.name.clone(), sheet_spell);
                        }
                    }
                }
            }
        }
    }
    c.spells.spells.retain(|_, sp| match &sp.from_feature {
        None => true,
        Some(f) => held.iter().any(|n| crate::database::grants::name_eq(n, f)),
    });
}
