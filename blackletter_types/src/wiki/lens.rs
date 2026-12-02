//! Sheet-aware lenses: `owned:` / `eligible:` evaluated against a
//! borrowed `Character` snapshot at query time (wiki Phase G3). The GUI
//! clones the open sheet's character when a lens is active; the CLI has
//! no sheet and refuses the tokens. The index itself never stores sheet
//! state — no live coupling.

use super::{
    entry::{WikiId, WikiKind},
    facets::FacetBag,
};
use std::str::FromStr;

use crate::sheet::{Character, condition::ConditionKind, skills::Skill};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lens {
    /// The character already has this entry on the sheet.
    Owned,
    /// The character could take it right now: on a class spell list at
    /// an open slot level, feat prerequisites met, or a class feature
    /// at or below a class level they already have.
    Eligible,
}

#[must_use]
pub fn lens_matches(id: &WikiId, name: &str, facets: &FacetBag, lens: Lens, c: &Character) -> bool {
    match lens {
        Lens::Owned => owned(id.kind, name, c),
        Lens::Eligible => eligible(id.kind, facets, c),
    }
}

fn owned(kind: WikiKind, name: &str, c: &Character) -> bool {
    match kind {
        WikiKind::Spell => c.spells.spells.contains_key(name),
        WikiKind::Item | WikiKind::MagicItem => c.inventory.0.contains_key(name),
        WikiKind::Feat | WikiKind::Feature | WikiKind::Trait => c.has_grant(name),
        WikiKind::Race => c
            .race
            .as_ref()
            .is_some_and(|r| r.name.eq_ignore_ascii_case(name)),
        WikiKind::Class => c
            .classes
            .classes
            .iter()
            .any(|cl| cl.class.index().eq_ignore_ascii_case(name)),
        WikiKind::Subclass => c
            .classes
            .classes
            .iter()
            .any(|cl| !cl.subclass.is_empty() && cl.subclass.eq_ignore_ascii_case(name)),
        WikiKind::Condition => c.conditions.conditions.iter().any(|cond| {
            let n = match &cond.kind {
                ConditionKind::Custom(s) => s.clone(),
                k => format!("{k:?}"),
            };
            n.eq_ignore_ascii_case(name)
        }),
        // Wiki skill rows read "Sleight of Hand"; the enum parser
        // wants the squashed form.
        WikiKind::Skill => Skill::from_str(&name.replace(' ', ""))
            .map(|s| c.skills.proficiencies.contains(s))
            .unwrap_or(false),
        // The sheet folds subrace/background into grants; rule sections
        // are never "on" a sheet.
        WikiKind::Subrace | WikiKind::Background | WikiKind::RuleSection => false,
    }
}

fn eligible(kind: WikiKind, facets: &FacetBag, c: &Character) -> bool {
    let sheet_classes = || c.classes.classes.iter();
    match kind {
        WikiKind::Spell => {
            let Some(s) = &facets.spell else {
                return false;
            };
            // Cantrips (level 0) fit any slot budget; the class-list
            // gate still applies. Pact slots count too (`pact_slot_N`).
            s.level <= max_slot_level(c)
                && s.classes
                    .iter()
                    .any(|cls| sheet_classes().any(|cl| cl.class.index() == *cls))
        }
        WikiKind::Feat => {
            // Ability-score prerequisites are the expressible kind; a
            // feat with no such prereq is open to anyone (spellcasting
            // prereqs are prose and not modeled — never a fake gate).
            facets.feat.as_ref().is_none_or(|f| {
                f.prereqs.iter().all(|(ability, min)| {
                    let score = ability_score(c, ability);
                    score >= if *min == 0 { 13 } else { i64::from(*min) }
                })
            })
        }
        WikiKind::Feature => facets.feature.as_ref().is_some_and(|f| {
            f.class.as_ref().is_some_and(|cls| {
                sheet_classes()
                    .any(|cl| cl.class.index() == *cls && cl.level.0 >= i64::from(f.level))
            })
        }),
        // Everything else has no eligibility notion worth faking.
        _ => false,
    }
}

fn max_slot_level(c: &Character) -> u8 {
    c.meters
        .meters
        .keys()
        .filter_map(|k| {
            k.strip_prefix("spell_slot_")
                .or_else(|| k.strip_prefix("pact_slot_"))
                .and_then(|n| n.parse::<u8>().ok())
        })
        .max()
        .unwrap_or(0)
}

fn ability_score(c: &Character, index: &str) -> i64 {
    let a = &c.ability_scores;
    match index {
        "str" => a.str.get(),
        "dex" => a.dex.get(),
        "con" => a.con.get(),
        "int" => a.int.get(),
        "wis" => a.wis.get(),
        "cha" => a.cha.get(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        sheet::{
            Character,
            ability_score::AbilityScore,
            class::{Class, Level},
            condition::{Condition, ConditionKind},
            meter::{Meter, RestoreTime},
            skills::Skill,
            spells::Spell as SheetSpell,
        },
        wiki::{
            FacetBag,
            facets::{FeatFacets, FeatureFacets, SpellFacets},
        },
    };

    fn wizard(level: i64) -> Character {
        let mut c = Character::default();
        c.classes.classes.push(Class::new(Level(level), "wizard"));
        // Full-caster slot budget, roughly (level+1)/2 tiers.
        for n in 1..=((level + 1) / 2) {
            c.meters.meters.insert(
                format!("spell_slot_{n}"),
                Meter::new(format!("spell_slot_{n}"), 4, RestoreTime::default()),
            );
        }
        c
    }

    fn spell_facets(level: u8, classes: &[&str]) -> FacetBag {
        FacetBag {
            spell: Some(SpellFacets {
                level,
                classes: classes.iter().map(|c| (*c).to_string()).collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn eligible_spells_gate_on_class_list_and_slot_budget() {
        let wiz = wizard(5); // slots through 3rd
        let f = |lvl: u8, cls: &[&str]| eligible(WikiKind::Spell, &spell_facets(lvl, cls), &wiz);
        assert!(f(3, &["wizard"]), "3rd-level wizard spell at 5th");
        assert!(f(0, &["wizard"]), "cantrips fit any budget");
        assert!(!f(3, &["cleric"]), "cleric list is not wizard-eligible");
        assert!(!f(9, &["wizard"]), "no 9th-level slots at 5");
        assert!(!f(3, &[]), "no class list, no eligibility");
    }

    #[test]
    fn eligible_feats_gate_on_ability_prereqs() {
        let mut c = Character::default();
        c.classes.classes.push(Class::new(Level(1), "fighter"));
        c.ability_scores.str = AbilityScore::new(15, 0);
        let with = FacetBag {
            feat: Some(FeatFacets {
                prereqs: vec![("str".into(), 13)],
            }),
            ..Default::default()
        };
        let open = FacetBag {
            feat: Some(FeatFacets::default()),
            ..Default::default()
        };
        assert!(eligible(WikiKind::Feat, &with, &c), "STR 15 meets 13");
        assert!(eligible(WikiKind::Feat, &open, &c), "no prereqs is open");
        c.ability_scores.str = AbilityScore::new(12, 0);
        assert!(!eligible(WikiKind::Feat, &with, &c), "STR 12 fails 13");
    }

    #[test]
    fn eligible_features_gate_on_class_and_level() {
        let mut c = Character::default();
        c.classes.classes.push(Class::new(Level(5), "fighter"));
        let f = |class: Option<&str>, level: u8| {
            let bag = FacetBag {
                feature: Some(FeatureFacets {
                    class: class.map(str::to_string),
                    level,
                    ..Default::default()
                }),
                ..Default::default()
            };
            eligible(WikiKind::Feature, &bag, &c)
        };
        assert!(f(Some("fighter"), 5), "same class, same level");
        assert!(f(Some("fighter"), 2), "already past it");
        assert!(!f(Some("fighter"), 7), "not yet at 7th");
        assert!(!f(Some("rogue"), 1), "not that class");
        assert!(!f(None, 1), "classless feature row is not eligible-able");
    }

    #[test]
    fn owned_reads_the_sheet_maps_grants_and_classes() {
        let mut c = wizard(5);
        c.classes.classes[0].subclass = "Evocation".into();
        c.spells.spells.insert(
            "Acid Arrow".into(),
            SheetSpell {
                name: "Acid Arrow".into(),
                level: 2,
                ..Default::default()
            },
        );
        c.conditions.conditions.push(Condition {
            kind: ConditionKind::Blinded,
            ..Default::default()
        });
        c.skills.proficiencies.insert(Skill::Acrobatics);
        assert!(owned(WikiKind::Spell, "Acid Arrow", &c));
        assert!(!owned(WikiKind::Spell, "Fireball", &c));
        assert!(owned(WikiKind::Class, "Wizard", &c));
        assert!(owned(WikiKind::Subclass, "Evocation", &c));
        assert!(
            !owned(WikiKind::Subclass, "", &c),
            "empty subclass is nothing"
        );
        assert!(owned(WikiKind::Condition, "Blinded", &c));
        assert!(owned(WikiKind::Skill, "Acrobatics", &c));
        assert!(!owned(WikiKind::Skill, "Perception", &c));
        assert!(!owned(WikiKind::RuleSection, "the-order-of-combat", &c));
    }
}
