//! Sheet-aware lenses: `owned:` / `eligible:` evaluated against a
//! borrowed `Character` snapshot at query time (wiki Phase G3). The GUI
//! clones the open sheet's character when a lens is active; the CLI has
//! no sheet and refuses the tokens. The index itself never stores sheet
//! state — no live coupling.

use super::{
    entry::{SourceLayer, WikiId, WikiKind},
    facets::{FacetBag, SpellFacets},
};
use std::{collections::BTreeSet, str::FromStr};

use crate::database::grants::{SPELL_LIST_GRANTS, name_eq};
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
pub fn lens_matches(
    id: &WikiId,
    name: &str,
    facets: &FacetBag,
    lens: Lens,
    sheet: &SheetContext<'_>,
) -> bool {
    // Campaign rows are vault notes, not sheet objects: never owned,
    // never eligible — even a campaign `#item` note that shares an
    // inventory item's name.
    if id.layer == SourceLayer::Campaign {
        return false;
    }
    match lens {
        Lens::Owned => {
            // A monster row is owned when a companion on the sheet stands
            // inside it — the hop the sheet alone cannot make.
            if id.kind == WikiKind::Monster {
                return sheet.lens.owned_monsters.contains(&id.index);
            }
            owned(id.kind, name, sheet.c)
        }
        Lens::Eligible => eligible(id.kind, name, facets, sheet.c),
    }
}

/// Whether a fixed-table grant on the sheet names this spell outright
/// (the Clockwork Magic table), keyed through a subclass entry whose
/// class level has reached the spell's table level. The 2014 TCE table
/// grants spell level n at class level n — BEFORE the slot budget
/// reaches it (2nd-level table spells at class level 2, 2nd-level
/// slots at 3) — so these grants bypass the slot gate, never eat one.
fn fixed_table_grant(c: &Character, name: &str, spell_level: u8) -> bool {
    SPELL_LIST_GRANTS.iter().any(|g| {
        !g.fixed.is_empty()
            && g.fixed.iter().any(|f| f.eq_ignore_ascii_case(name))
            && c.classes.classes.iter().any(|cl| {
                !cl.subclass.is_empty()
                    && cl.level.0 >= i64::from(spell_level)
                    && g.keys.iter().any(|k| name_eq(&cl.subclass, k))
            })
    })
}

/// Whether a spell-list grant on the sheet covers this spell (table in
/// `database::grants`, shared with the build executor). The caller has
/// already applied the slot-budget gate.
fn granted_spell_access(c: &Character, name: &str, s: &SpellFacets) -> bool {
    SPELL_LIST_GRANTS.iter().any(|g| {
        let have = g.keys.iter().any(|k| {
            c.has_grant(k)
                || c.classes
                    .classes
                    .iter()
                    .any(|cl| !cl.subclass.is_empty() && name_eq(&cl.subclass, k))
        });
        have && (g.fixed.iter().any(|f| f.eq_ignore_ascii_case(name))
            || g.covers_spell(i64::from(s.level), &s.school, &s.classes))
    })
}

/// What a sheet holds that the sheet itself cannot answer. A companion
/// row on a sheet is a *definition* row; the stat block it stands inside
/// is a separate monster row, and only a corpus can make that hop. The
/// lens module has no corpus (it stays feature-free), so the caller that
/// has one fills this in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SheetLens {
    /// Monster indexes the sheet's companions stand inside.
    pub owned_monsters: BTreeSet<String>,
}

/// The open sheet at query time, plus the corpus-resolved facts about it.
#[derive(Debug, Clone)]
pub struct SheetContext<'a> {
    pub c: &'a Character,
    pub lens: SheetLens,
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
            .any(|cl| !cl.subclass.is_empty() && name_eq(&cl.subclass, name)),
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
        // are never "on" a sheet. Campaign kinds only ever ride campaign
        // rows, which `lens_matches` refuses before reaching here. A
        // monster row is owned by INDEX, not name, and answered in
        // `lens_matches` from the corpus-resolved `SheetLens` — this
        // predicate has no corpus to make that hop.
        WikiKind::Subrace
        | WikiKind::Background
        | WikiKind::RuleSection
        | WikiKind::Npc
        | WikiKind::Character
        | WikiKind::Location
        | WikiKind::Event
        | WikiKind::Group
        | WikiKind::Monster
        | WikiKind::Lore
        | WikiKind::Dungeon => false,
    }
}

fn eligible(kind: WikiKind, name: &str, facets: &FacetBag, c: &Character) -> bool {
    let sheet_classes = || c.classes.classes.iter();
    match kind {
        WikiKind::Spell => {
            let Some(s) = &facets.spell else {
                return false;
            };
            // Fixed-table grants land at their table level regardless
            // of the slot budget (see `fixed_table_grant`).
            if fixed_table_grant(c, name, s.level) {
                return true;
            }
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
            condition::{Condition, ConditionKind},
            feature::Feature,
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
            eligible(
                WikiKind::Spell,
                n,
                &spell_facets(lvl, cls, "evocation"),
                &wiz,
            )
        };
        assert!(
            f("Acid Arrow", 3, &["wizard"]),
            "3rd-level wizard spell at 5th"
        );
        assert!(f("Fire Bolt", 0, &["wizard"]), "cantrips fit any budget");
        assert!(
            !f("Cure Wounds", 3, &["cleric"]),
            "cleric list is not wizard-eligible"
        );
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
        let mut cl = Class::new(Level(9), "sorcerer");
        cl.subclass = "Clockwork Soul".into();
        sorc.classes.classes.push(cl);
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
        // The 2014 TCE table grants each pair one class level EARLIER
        // than the slot budget reaches that spell level (2nd-level
        // table spells at class level 2, 2nd-level slots at 3) — the
        // gate must never eat a grant.
        // (gain level, spell level, table spell, its real class lists, school)
        let table = [
            (
                1u8,
                1u8,
                "Shield",
                &["sorcerer", "wizard"][..],
                "abjuration",
            ),
            (2, 2, "Aid", &["cleric", "paladin"], "abjuration"),
            (
                3,
                3,
                "Dispel Magic",
                &["cleric", "druid", "sorcerer", "wizard"],
                "abjuration",
            ),
            (
                4,
                4,
                "Banishment",
                &["paladin", "sorcerer", "warlock", "wizard"],
                "abjuration",
            ),
            (5, 5, "Wall of Force", &["sorcerer", "wizard"], "evocation"),
        ];
        for (gain, spell_level, name, classes, school) in table {
            let mut sorc = Character::default();
            let mut cl = Class::new(Level(i64::from(gain)), "sorcerer");
            cl.subclass = "Clockwork Soul".into();
            sorc.classes.classes.push(cl);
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
        // The bypass honors the table's own schedule: a 5th-level
        // table spell is not eligible at 1st.
        let mut low = Character::default();
        let mut cl = Class::new(Level(1), "sorcerer");
        cl.subclass = "Clockwork Soul".into();
        low.classes.classes.push(cl);
        assert!(
            !eligible(
                WikiKind::Spell,
                "Wall of Force",
                &spell_facets(5, &["sorcerer", "wizard"], "evocation"),
                &low
            ),
            "table spells land at their table level, not before"
        );
        // Swap clause caps at the table's top level (5th): a 6th-level
        // transmutation is not a legal replacement at 13th.
        let mut high = Character::default();
        let mut cl = Class::new(Level(13), "sorcerer");
        cl.subclass = "Clockwork Soul".into();
        high.classes.classes.push(cl);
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
        assert!(
            eligible(WikiKind::Feat, "", &open, &c),
            "no prereqs is open"
        );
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
    fn a_monster_is_owned_when_a_companion_stands_inside_it() {
        // The lens cannot make the companion-definition -> monster hop on
        // its own; the caller with a corpus fills it in, and this is what
        // it answers.
        let c = wizard(3);
        let ctx = SheetContext {
            c: &c,
            lens: SheetLens {
                owned_monsters: ["zombie".to_string()].into_iter().collect(),
            },
        };
        let monster = |index: &str| WikiId {
            layer: SourceLayer::Srd,
            kind: WikiKind::Monster,
            index: index.into(),
        };
        assert!(lens_matches(
            &monster("zombie"),
            "Animated Zombie",
            &FacetBag::default(),
            Lens::Owned,
            &ctx
        ));
        assert!(
            !lens_matches(
                &monster("skeleton"),
                "Animated Skeleton",
                &FacetBag::default(),
                Lens::Owned,
                &ctx
            ),
            "a monster the sheet holds no companion for is not owned"
        );
        // Eligibility has no notion for a monster row: the sheet cannot
        // "take" a stat block.
        assert!(
            !lens_matches(
                &monster("zombie"),
                "Animated Zombie",
                &FacetBag::default(),
                Lens::Eligible,
                &ctx
            ),
            "monsters are never eligible"
        );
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
