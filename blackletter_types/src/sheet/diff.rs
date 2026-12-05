//! Field-by-field character diff (workshop plan, Phase 1): the delta
//! set the Planner's A/B branch view renders. Deliberately "meaningful
//! changes" only — the numbers a branch decision actually moves (level,
//! scores, AC, HP, saves, proficient skills, slots, feats, features,
//! spells, languages) — because a raw struct diff floods on churn like
//! inventory ordering and current HP.

use crate::sheet::{Character, Score, skills::Skill};

/// One meaningful difference: the field label plus each side's value.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Delta {
    pub field: String,
    pub a: String,
    pub b: String,
}

/// Diff two characters into display-ready deltas. Save totals use the
/// effective modifiers (feat/item/feature grants included); skill rows
/// only appear when at least one side is proficient, so a branch that
/// only reshuffles non-proficient skills stays quiet.
#[must_use]
pub fn diff_characters(a: &Character, b: &Character) -> Vec<Delta> {
    let mut out: Vec<Delta> = Vec::new();
    macro_rules! push {
        ($field:expr, $va:expr, $vb:expr) => {{
            let (sa, sb) = ($va.to_string(), $vb.to_string());
            if sa != sb {
                out.push(Delta {
                    field: $field.into(),
                    a: sa,
                    b: sb,
                });
            }
        }};
    }

    push!("level", a.classes.total_level(), b.classes.total_level());
    push!("classes", class_stack(a), class_stack(b));
    for score in Score::ALL {
        push!(
            format!("{score:?}"),
            a.ability_modifier_for(score),
            b.ability_modifier_for(score)
        );
        let save = |c: &Character| {
            let prof = i64::from(c.saving_throws.proficient(&score));
            prof * c.skills.proficiency_bonus + c.ability_modifier_for(score)
        };
        push!(format!("{score:?} save"), save(a), save(b));
    }
    push!("armor class", a.armor_class_total(), b.armor_class_total());
    push!("hit points", a.health.max, b.health.max);
    push!("initiative", a.initiative(), b.initiative());
    push!("walking speed", a.walking_speed.0, b.walking_speed.0);

    for skill in Skill::ALL {
        let pa = a.skills.proficiencies.contains(skill);
        let pb = b.skills.proficiencies.contains(skill);
        if pa || pb {
            push!(
                format!("{skill}"),
                a.skills.check(&skill, &a.ability_scores),
                b.skills.check(&skill, &b.ability_scores)
            );
        }
    }

    // Spell slots by spell level, union of both sides' tables.
    let (sa, sb) = (a.spell_slots(), b.spell_slots());
    let mut levels: Vec<i64> = sa.keys().chain(sb.keys()).copied().collect();
    levels.sort_unstable();
    for level in levels {
        let va = sa.get(&level).copied().unwrap_or(0);
        let vb = sb.get(&level).copied().unwrap_or(0);
        if va != 0 || vb != 0 {
            push!(format!("{level}-level slots"), va, vb);
        }
    }

    push!(
        "feats",
        names_sorted(a.feats.iter().map(|f| f.name.clone())),
        names_sorted(b.feats.iter().map(|f| f.name.clone()))
    );
    push!(
        "features",
        names_sorted(a.features.inner.iter().map(|f| f.name.clone())),
        names_sorted(b.features.inner.iter().map(|f| f.name.clone()))
    );
    let spell_list = |c: &Character, min_level: i64| {
        names_sorted(
            c.spells
                .spells
                .values()
                .filter(|sp| sp.level >= min_level)
                .map(|sp| sp.name.clone()),
        )
    };
    push!("cantrips", spell_list(a, 0), spell_list(b, 0));
    push!("spells", spell_list(a, 1), spell_list(b, 1));
    push!(
        "languages",
        names_sorted(a.languages.languages.iter().map(|l| format!("{l:?}"))),
        names_sorted(b.languages.languages.iter().map(|l| format!("{l:?}")))
    );

    out
}

fn class_stack(c: &Character) -> String {
    c.classes
        .classes
        .iter()
        .map(|cl| {
            let sub = if cl.subclass.is_empty() {
                String::new()
            } else {
                format!(" ({})", cl.subclass)
            };
            format!("{} {}{}", cl.class.index(), cl.level.0, sub)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn names_sorted(it: impl Iterator<Item = String>) -> String {
    let mut v: Vec<String> = it.collect();
    v.sort();
    v.join(", ")
}

#[cfg(all(test, feature = "serde"))]
mod tests {
    use super::*;
    use crate::build::{
        BuildSpec, ClassEntry, LevelChoice, execute::execute_build, tests::test_corpus,
    };
    use std::collections::BTreeMap;

    fn base_spec() -> BuildSpec {
        let mut scores = BTreeMap::new();
        for (k, v) in [
            ("str", 8),
            ("dex", 15),
            ("con", 14),
            ("int", 13),
            ("wis", 12),
            ("cha", 10),
        ] {
            scores.insert(k.to_string(), v);
        }
        BuildSpec {
            name: "Testy".into(),
            race: "elf".into(),
            subrace: Some("high-elf".into()),
            classes: vec![ClassEntry {
                class: "wizard".into(),
                levels: 1,
                subclass: Some("Evocation".into()),
            }],
            background: "acolyte".into(),
            scores,
            choices: crate::build::Choices {
                equipment: vec![
                    "quarterstaff".into(),
                    "component-pouch".into(),
                    "scholars-pack".into(),
                ],
                skills: vec!["arcana".into(), "history".into()],
                ..Default::default()
            },
            spells: crate::build::SpellPicks {
                cantrips: vec!["fire-bolt".into(), "light".into(), "mage-hand".into()],
                known: vec![
                    "magic-missile".into(),
                    "shield".into(),
                    "detect-magic".into(),
                    "burning-hands".into(),
                    "charm-person".into(),
                    "feather-fall".into(),
                ],
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn self_diff_is_empty() {
        let corpus = test_corpus();
        let a = execute_build(&corpus, &base_spec(), Some(7)).expect("builds");
        assert!(diff_characters(&a, &a).is_empty());
    }

    #[test]
    fn a_level_4_con_as_branch_shows_exactly_the_moved_numbers() {
        let corpus = test_corpus();
        let one = execute_build(&corpus, &base_spec(), Some(7)).expect("lv1");
        let mut four = base_spec();
        four.classes[0].levels = 4;
        four.spells.cantrips.push("prestidigitation".into());
        four.spells.known.extend(
            [
                "sleep",
                "web",
                "invisibility",
                "mirror-image",
                "ray-of-enfeeblement",
                "spider-climb",
            ]
            .map(String::from),
        );
        four.progression.levels = vec![LevelChoice {
            level: 4,
            asi: [("con".to_string(), 2)].into_iter().collect(),
            ..Default::default()
        }];

        let b = execute_build(&corpus, &four, Some(7)).expect("lv4");
        let deltas = diff_characters(&one, &b);
        let fields: Vec<&str> = deltas.iter().map(|d| d.field.as_str()).collect();
        assert!(fields.contains(&"level"));
        assert!(fields.contains(&"Con"));
        assert!(fields.contains(&"Con save"));
        assert!(fields.contains(&"hit points"));
        assert!(fields.contains(&"2-level slots"));
        assert!(fields.contains(&"spells"));
        // Nothing the branch did not touch stays quiet.
        assert!(!fields.contains(&"armor class"));
        assert!(!fields.contains(&"STR"));
    }
}
