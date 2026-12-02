//! Sheet-aware lenses: `owned:` / `eligible:` evaluated against a
//! borrowed `Character` snapshot at query time (wiki Phase G3). The GUI
//! clones the open sheet's character when a lens is active; the CLI has
//! no sheet and refuses the tokens. The index itself never stores sheet
//! state — no live coupling.

use super::{
    entry::{WikiId, WikiKind},
    facets::{FacetBag, SpellFacets},
};
use std::str::FromStr;

use crate::sheet::{Character, condition::ConditionKind, skills::Skill};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lens {
    /// The character already has this entry on the sheet.
    Owned,
    /// The character could take it right now: on a class spell list (or
    /// a cross-class grant like Magical Secrets) at an open slot level,
    /// feat prerequisites met, or a class feature at or below a class
    /// level they already have.
    Eligible,
}

#[must_use]
pub fn lens_matches(id: &WikiId, name: &str, facets: &FacetBag, lens: Lens, c: &Character) -> bool {
    match lens {
        Lens::Owned => owned(id.kind, name, c),
        Lens::Eligible => eligible(id.kind, name, facets, c),
    }
}

/// Cross-class spell-list grants (wiki G4): features or subclasses that
/// open another class's spell list — or a fixed spell table — to the
/// character (Bard's Magical Secrets, Clockwork Soul's Clockwork Magic,
/// Divine Soul's cleric list, EK/AT's restricted wizard list). Keyed by
/// display name, matched against sheet grants and subclass names.
/// Features whose grant is prose-only (Arcane Initiate's two chosen
/// spells, Pact Magic's patron list) are deliberately absent — never
/// fake a gate.
struct SpellGrant {
    /// Feature or subclass display names that carry the grant.
    keys: &'static [&'static str],
    /// Specific spells learned outright (wiki row names, case-insensitive).
    fixed: &'static [&'static str],
    /// Spell lists opened by the grant.
    lists: &'static [&'static str],
    /// If set, list access covers only these schools (spells-known
    /// restriction; `None` = whole list).
    schools: Option<&'static [&'static str]>,
    /// Highest spell level the list access reaches (0 = uncapped). The
    /// Clockwork replacement clause swaps "a spell of the same level"
    /// as a table spell, and the table tops out at 5th — so 6th-level
    /// abjuration/transmutation is never a legal pick even at 20th.
    max_level: u8,
}

const ALL_CASTER_LISTS: &[&str] = &[
    "artificer",
    "bard",
    "cleric",
    "druid",
    "ranger",
    "sorcerer",
    "warlock",
    "wizard",
];

const EK_AT_SCHOOLS: &[&str] = &[
    "abjuration",
    "divination",
    "enchantment",
    "evocation",
    "illusion",
];

const SPELL_LIST_GRANTS: &[SpellGrant] = &[
    SpellGrant {
        keys: &["Magical Secrets", "Additional Magical Secrets"],
        fixed: &[],
        lists: ALL_CASTER_LISTS,
        schools: None,
        max_level: 0,
    },
    SpellGrant {
        // 2024 PHB Clockwork Soul: the fixed table is learned outright;
        // replacements draw abjuration/transmutation from sorc/warlock/wiz.
        keys: &["Clockwork Magic", "Clockwork Soul"],
        fixed: &[
            "Alarm",
            "Protection from Evil and Good",
            "Aid",
            "Lesser Restoration",
            "Dispel Magic",
            "Protection from Energy",
            "Freedom of Movement",
            "Summon Construct",
            "Greater Restoration",
            "Wall of Force",
        ],
        lists: &["sorcerer", "warlock", "wizard"],
        schools: Some(&["abjuration", "transmutation"]),
        max_level: 5,
    },
    SpellGrant {
        // XGE Divine Soul: the whole cleric list counts as sorcerer.
        keys: &["Divine Soul"],
        fixed: &[],
        lists: &["cleric"],
        schools: None,
        max_level: 0,
    },
    SpellGrant {
        keys: &["Eldritch Knight"],
        fixed: &[],
        lists: &["wizard"],
        schools: Some(EK_AT_SCHOOLS),
        max_level: 0,
    },
    SpellGrant {
        keys: &["Arcane Trickster"],
        fixed: &[],
        lists: &["wizard"],
        schools: Some(EK_AT_SCHOOLS),
        max_level: 0,
    },
];

/// Whether a spell-list grant on the sheet covers this spell. The caller
/// has already applied the slot-budget gate.
fn granted_spell_access(c: &Character, name: &str, s: &SpellFacets) -> bool {
    SPELL_LIST_GRANTS.iter().any(|g| {
        let have = g.keys.iter().any(|k| {
            c.has_grant(k)
                || c.classes
                    .classes
                    .iter()
                    .any(|cl| !cl.subclass.is_empty() && cl.subclass.eq_ignore_ascii_case(k))
        });
        have && (g.fixed.iter().any(|f| f.eq_ignore_ascii_case(name))
            || (g.max_level == 0 || s.level <= g.max_level)
            && (g.schools.is_none_or(|sch| {
                sch.iter().any(|k| k.eq_ignore_ascii_case(&s.school))
            }) && s.classes.iter().any(|cls| {
                g.lists.iter().any(|l| l.eq_ignore_ascii_case(cls))
            })))
    })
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

fn eligible(kind: WikiKind, name: &str, facets: &FacetBag, c: &Character) -> bool {
    let sheet_classes = || c.classes.classes.iter();
    match kind {
        WikiKind::Spell => {
            let Some(s) = &facets.spell else {
                return false;
            };
            // Cantrips (level 0) fit any slot budget; the class-list
            // gate still applies. Pact slots count too (`pact_slot_N`).
            if s.level > max_slot_level(c) {
                return false;
            }
            sheet_classes().any(|cl| s.classes.iter().any(|cls| cl.class.index() == *cls))
                || granted_spell_access(c, name, s)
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
            feature::Feature,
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

    fn spell_facets(level: u8, classes: &[&str], school: &str) -> FacetBag {
        FacetBag {
            spell: Some(SpellFacets {
                level,
                school: school.into(),
                classes: classes.iter().map(|c| (*c).to_string()).collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn eligible_spells_gate_on_class_list_and_slot_budget() {
        let wiz = wizard(5); // slots through 3rd
        let f = |n: &str, lvl: u8, cls: &[&str]| {
            eligible(WikiKind::Spell, n, &spell_facets(lvl, cls, "evocation"), &wiz)
        };
        assert!(f("Acid Arrow", 3, &["wizard"]), "3rd-level wizard spell at 5th");
        assert!(f("Fire Bolt", 0, &["wizard"]), "cantrips fit any budget");
        assert!(!f("Cure Wounds", 3, &["cleric"]), "cleric list is not wizard-eligible");
        assert!(!f("Wish", 9, &["wizard"]), "no 9th-level slots at 5");
        assert!(!f("Alias", 3, &[]), "no class list, no eligibility");
    }

    #[test]
    fn magical_secrets_opens_other_class_lists() {
        let mut bard = Character::default();
        bard.classes.classes.push(Class::new(Level(10), "bard"));
        for n in 1..=5 {
            bard.meters.meters.insert(
                format!("spell_slot_{n}"),
                Meter::new(format!("spell_slot_{n}"), 2, RestoreTime::default()),
            );
        }
        let cleric2 = spell_facets(2, &["cleric"], "conjuration");
        assert!(
            !eligible(WikiKind::Spell, "Spiritual Weapon", &cleric2, &bard),
            "no feature, no grant"
        );
        bard.features.inner.push(Feature {
            name: "Magical Secrets".into(),
            ..Default::default()
        });
        assert!(
            eligible(WikiKind::Spell, "Spiritual Weapon", &cleric2, &bard),
            "cleric spell eligible once Magical Secrets is on the sheet"
        );
        assert!(
            !eligible(
                WikiKind::Spell,
                "True Resurrection",
                &spell_facets(9, &["cleric"], "conjuration"),
                &bard
            ),
            "slot budget still gates grants"
        );
    }

    #[test]
    fn clockwork_magic_grants_fixed_table_and_replacement_schools() {
        let mut sorc = Character::default();
        sorc.classes.classes.push(Class::new(Level(9), "sorcerer"));
        sorc.classes.classes[0].subclass = "Clockwork Soul".into();
        for n in 1..=5 {
            sorc.meters.meters.insert(
                format!("spell_slot_{n}"),
                Meter::new(format!("spell_slot_{n}"), 2, RestoreTime::default()),
            );
        }
        // Fixed-table spell, on no sorcerer list of its own.
        assert!(
            eligible(
                WikiKind::Spell,
                "Aid",
                &spell_facets(2, &["cleric", "paladin"], "abjuration"),
                &sorc
            ),
            "Clockwork table spells are eligible via the subclass"
        );
        // Replacement clause: wizard-list abjuration.
        assert!(
            eligible(
                WikiKind::Spell,
                "Magic Circle",
                &spell_facets(3, &["cleric", "warlock", "wizard"], "abjuration"),
                &sorc
            ),
            "abjuration from the wizard list is a legal replacement"
        );
        assert!(
            !eligible(
                WikiKind::Spell,
                "Animate Dead",
                &spell_facets(3, &["wizard"], "necromancy"),
                &sorc
            ),
            "wrong school is not a legal replacement"
        );
        assert!(
            !eligible(
                WikiKind::Spell,
                "Spiritual Weapon",
                &spell_facets(2, &["cleric"], "conjuration"),
                &sorc
            ),
            "the cleric list is not part of the replacement clause"
        );
    }

    #[test]
    fn clockwork_table_spells_are_never_slot_blocked() {
        // The 2024 table grants each spell at exactly the level the
        // slot budget reaches it — the gate must never eat a grant.
        // (gain level, spell level, table spell, its real class lists, school)
        let table = [
            (1u8, 1u8, "Alarm", &["ranger", "wizard"][..], "abjuration"),
            (3, 2, "Aid", &["cleric", "paladin"], "abjuration"),
            (5, 3, "Dispel Magic", &["cleric", "druid", "sorcerer", "wizard"], "abjuration"),
            (7, 4, "Freedom of Movement", &["cleric", "druid", "ranger"], "abjuration"),
            (9, 5, "Wall of Force", &["sorcerer", "wizard"], "evocation"),
        ];
        for (gain, spell_level, name, classes, school) in table {
            let mut sorc = Character::default();
            sorc.classes
                .classes
                .push(Class::new(Level(i64::from(gain)), "sorcerer"));
            sorc.classes.classes[0].subclass = "Clockwork Soul".into();
            for n in 1..=((gain + 1) / 2) {
                sorc.meters.meters.insert(
                    format!("spell_slot_{n}"),
                    Meter::new(format!("spell_slot_{n}"), 1, RestoreTime::default()),
                );
            }
            assert!(
                eligible(
                    WikiKind::Spell,
                    name,
                    &spell_facets(spell_level, classes, school),
                    &sorc
                ),
                "{name} eligible at sorcerer {gain}"
            );
        }
        // Swap clause caps at the table's top level (5th): a 6th-level
        // transmutation is not a legal replacement at 13th.
        let mut high = Character::default();
        high.classes
            .classes
            .push(Class::new(Level(13), "sorcerer"));
        high.classes.classes[0].subclass = "Clockwork Soul".into();
        for n in 1..=7 {
            high.meters.meters.insert(
                format!("spell_slot_{n}"),
                Meter::new(format!("spell_slot_{n}"), 1, RestoreTime::default()),
            );
        }
        assert!(
            eligible(
                WikiKind::Spell,
                "Wall of Force",
                &spell_facets(5, &["sorcerer", "wizard"], "evocation"),
                &high
            ),
            "5th-level table spell still eligible at 13th"
        );
        assert!(
            !eligible(
                WikiKind::Spell,
                "Create Golem",
                &spell_facets(6, &["wizard"], "transmutation"),
                &high
            ),
            "no 6th-level table spell to swap, so 6th-level swaps are out"
        );
    }

    #[test]
    fn eldritch_knight_wizard_access_is_school_gated() {
        let mut knight = Character::default();
        knight.classes.classes.push(Class::new(Level(7), "fighter"));
        knight.classes.classes[0].subclass = "Eldritch Knight".into();
        for n in 1..=4 {
            knight.meters.meters.insert(
                format!("spell_slot_{n}"),
                Meter::new(format!("spell_slot_{n}"), 2, RestoreTime::default()),
            );
        }
        assert!(
            eligible(
                WikiKind::Spell,
                "Fireball",
                &spell_facets(3, &["sorcerer", "wizard"], "evocation"),
                &knight
            ),
            "evocation from the wizard list is EK-eligible"
        );
        assert!(
            !eligible(
                WikiKind::Spell,
                "Stinking Cloud",
                &spell_facets(3, &["bard", "sorcerer", "wizard"], "conjuration"),
                &knight
            ),
            "conjuration is outside EK's schools"
        );
        assert!(
            !eligible(
                WikiKind::Spell,
                "Cure Wounds",
                &spell_facets(1, &["bard", "cleric", "druid", "ranger"], "evocation"),
                &knight
            ),
            "the cleric list is not EK's list"
        );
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
        assert!(eligible(WikiKind::Feat, "", &with, &c), "STR 15 meets 13");
        assert!(eligible(WikiKind::Feat, "", &open, &c), "no prereqs is open");
        c.ability_scores.str = AbilityScore::new(12, 0);
        assert!(!eligible(WikiKind::Feat, "", &with, &c), "STR 12 fails 13");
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
            eligible(WikiKind::Feature, "", &bag, &c)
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
