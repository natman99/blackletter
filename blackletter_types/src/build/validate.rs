//! Batch spec validation: resolve EVERY name-keyed reference and
//! progression choice against the corpus WITHOUT executing the build,
//! collecting all problems instead of bailing on the first. The
//! executor's own hard errors stay as the backstop — this pass exists
//! so a bad spec surfaces its whole error list in one run (the
//! build-verification loop iterates on specs, not on patience).

use std::str::FromStr;

use crate::database::corpus::Corpus;
use crate::language::Language;
use crate::sheet::Score;
use crate::sheet::class::ClassType;
use crate::sheet::levelup::plan_level_up;

use super::{BuildSpec, SpellPrompt, execute::cand_match};

/// Every problem found, as human-readable lines. Empty means the
/// executor should be able to run the spec to completion.
pub fn validate_spec(corpus: &Corpus, spec: &BuildSpec) -> Vec<String> {
    let mut errs = spec.validate();

    // ---- top-level rows ----
    let race = check(
        &mut errs,
        super::execute::find_row(&corpus.races, "race", &spec.race, |r| &r.index, |r| &r.name),
    );
    let subrace = spec.subrace.as_deref().map(|want| {
        check(
            &mut errs,
            super::execute::find_row(&corpus.subraces, "subrace", want, |s| &s.index, |s| &s.name),
        )
    });
    check(
        &mut errs,
        super::execute::find_row(
            &corpus.backgrounds,
            "background",
            &spec.background,
            |b| &b.index,
            |b| &b.name,
        ),
    );
    let classes: Vec<_> = spec
        .classes
        .iter()
        .map(|e| {
            check(
                &mut errs,
                super::execute::find_row(
                    &corpus.classes,
                    "class",
                    &e.class,
                    |cl| &cl.index,
                    |cl| &cl.name,
                ),
            )
        })
        .collect();
    let subclasses: Vec<_> = spec
        .classes
        .iter()
        .map(|e| {
            e.subclass.as_deref().map(|want| {
                check(
                    &mut errs,
                    super::execute::find_row(
                        &corpus.subclasses,
                        "subclass",
                        want,
                        |sc| &sc.index,
                        |sc| &sc.name,
                    ),
                )
            })
        })
        .collect();

    // ---- race-driven choices ----
    if let Some(race) = race {
        if let Some(opts) = &race.ability_bonus_options {
            let need = usize::try_from(opts.choose).unwrap_or(0);
            if spec.choices.ability_bonuses.len() != need {
                errs.push(format!(
                    "race {} offers {need} ability bonus choice(s); spec gives {:?}",
                    race.name, spec.choices.ability_bonuses
                ));
            }
            for want in &spec.choices.ability_bonuses {
                if !opts
                    .from
                    .options
                    .iter()
                    .any(|o| o.ability_score.index.eq_ignore_ascii_case(want))
                {
                    errs.push(format!(
                        "no ability bonus option {want:?}; {} offers: {}",
                        race.name,
                        opts.from
                            .options
                            .iter()
                            .map(|o| o.ability_score.index.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
        } else if !spec.choices.ability_bonuses.is_empty() {
            errs.push(format!(
                "race {} has fixed ability bonuses; spec must not give choices: {:?}",
                race.name, spec.choices.ability_bonuses
            ));
        }

        if !spec.choices.race_skills.is_empty() {
            match &race.skill_options {
                None => errs.push(format!(
                    "race {} offers no skill choices; spec gives {:?}",
                    race.name, spec.choices.race_skills
                )),
                Some(opt) => {
                    let cands = opt.candidates();
                    let need = usize::try_from(opt.choose).unwrap_or(0);
                    if spec.choices.race_skills.len() != need {
                        errs.push(format!(
                            "race {} offers {need} skill choice(s); spec gives {}",
                            race.name,
                            spec.choices.race_skills.len()
                        ));
                    }
                    for want in &spec.choices.race_skills {
                        if !cands.iter().any(|c| cand_match(c, want)) {
                            errs.push(format!(
                                "no skill match for {want:?}; race {} options: {}",
                                race.name,
                                cands
                                    .iter()
                                    .map(|c| c.index.trim_start_matches("skill-").to_string())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ));
                        }
                    }
                }
            }
        }

        validate_languages(corpus, race, subrace.flatten(), spec, &mut errs);
    }

    // ---- equipment + proficiency prompts (first class, like spec_to_draft) ----
    if let Some(class) = classes.first().copied().flatten() {
        let mut used = vec![false; spec.choices.equipment.len()];
        for opt in &class.starting_equipment_options {
            let cands = opt.candidates();
            let need = usize::try_from(opt.choose).unwrap_or(0);
            let mut chosen: Vec<usize> = Vec::new();
            for (si, want) in spec.choices.equipment.iter().enumerate() {
                if used[si] || opt.counted_selections(&chosen) == need {
                    continue;
                }
                if let Some(ci) = cands.iter().position(|c| cand_match(c, want)) {
                    chosen.push(ci);
                    used[si] = true;
                    if let Some(b) = cands[ci].bundle {
                        for (sj, sibling) in spec.choices.equipment.iter().enumerate() {
                            if !used[sj]
                                && let Some(cj) = cands
                                    .iter()
                                    .position(|c| c.bundle == Some(b) && cand_match(c, sibling))
                            {
                                chosen.push(cj);
                                used[sj] = true;
                            }
                        }
                    }
                }
            }
            let got = opt.counted_selections(&chosen);
            if got != need {
                errs.push(format!(
                    "equipment prompt {:?} (choose {need}) matched {got} of the given picks \
                     [{}]; options: {}",
                    opt.desc,
                    spec.choices.equipment.join(", "),
                    cands
                        .iter()
                        .map(|c| format!("{} ({})", c.name, c.index))
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
            }
        }
        for (want, u) in spec.choices.equipment.iter().zip(&used) {
            if !*u {
                errs.push(format!(
                    "equipment pick {want:?} matches no {} starting-equipment option",
                    class.name
                ));
            }
        }

        let mut pool: Vec<(&String, bool)> = spec
            .choices
            .skills
            .iter()
            .chain(&spec.choices.tools)
            .map(|w| (w, false))
            .collect();
        for opt in &class.proficiency_choices {
            let cands = opt.candidates();
            let need = usize::try_from(opt.choose).unwrap_or(0);
            let mut chosen = 0;
            for entry in &mut pool {
                if entry.1 {
                    continue;
                }
                if cands.iter().any(|c| cand_match(c, entry.0)) {
                    entry.1 = true;
                    chosen += 1;
                }
            }
            if chosen != need {
                errs.push(format!(
                    "{} proficiency prompt {:?} (choose {need}) got {chosen} pick(s); \
                     skills: {:?}, tools: {:?}; options: {}",
                    class.name,
                    opt.desc,
                    spec.choices.skills,
                    spec.choices.tools,
                    cands
                        .iter()
                        .map(|c| format!("{} ({})", c.name, c.index))
                        .collect::<Vec<_>>()
                        .join(", "),
                ));
            }
        }
        for (want, used) in pool {
            if !used {
                errs.push(format!(
                    "proficiency pick {want:?} matches no {} proficiency option",
                    class.name
                ));
            }
        }
    }

    // ---- feats + named features ----
    for want in &spec.feats {
        check(
            &mut errs,
            super::execute::find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name),
        );
    }
    for want in &spec.choices.features {
        check(
            &mut errs,
            super::execute::find_row(&corpus.features, "feature", want, |f| &f.index, |f| &f.name),
        );
    }
    for lc in &spec.progression.levels {
        if let Some(f) = &lc.feat {
            check(
                &mut errs,
                super::execute::find_row(&corpus.feats, "feat", f, |ft| &ft.index, |ft| &ft.name),
            );
        }
        for want in &lc.features {
            check(
                &mut errs,
                super::execute::find_row(
                    &corpus.features,
                    "feature",
                    want,
                    |f| &f.index,
                    |f| &f.name,
                ),
            );
        }
        for k in lc.asi.keys() {
            if !Score::ALL_STR.contains(&k.as_str()) {
                errs.push(format!("asi key {k:?} is not str..cha"));
            }
        }
    }

    // ---- per-class progression walk (mirrors the executor's loop) ----
    let con_mod = spec.scores.get("con").copied().unwrap_or(10) - 10;
    let mut char_level: i64 = 1;
    for (pos, entry) in spec.classes.iter().enumerate() {
        let Some(class) = classes[pos] else { continue };
        let sub = subclasses[pos].flatten();
        let ct: ClassType = class
            .index
            .parse()
            .unwrap_or(ClassType::Other(class.index.clone()));

        // L1 subclass prompt (the while loop below plans from level 2).
        if let Some(plan) = plan_level_up(corpus, &ct, 0, None, con_mod)
            && !plan.subclass_options.is_empty()
        {
            check_subclass(&mut errs, class, sub, 1, &plan.subclass_options);
        }

        for cur in 1..entry.levels {
            let Some(plan) =
                plan_level_up(corpus, &ct, cur, sub.map(|s| s.index.as_str()), con_mod)
            else {
                errs.push(format!(
                    "no Levels row for {} level {}",
                    class.index,
                    cur + 1
                ));
                break;
            };
            char_level += 1;
            if !plan.subclass_options.is_empty() {
                check_subclass(
                    &mut errs,
                    class,
                    sub,
                    plan.new_level,
                    &plan.subclass_options,
                );
            }
            let lc = spec
                .progression
                .levels
                .iter()
                .find(|l| l.level == char_level);
            if plan.asi_points > 0 {
                let Some(lc) = lc else {
                    errs.push(format!(
                        "level {char_level} grants an ASI — the spec must give feat or asi for it"
                    ));
                    continue;
                };
                if lc.asi.is_empty() && lc.feat.is_none() {
                    errs.push(format!(
                        "level {char_level} grants an ASI but the spec allocates neither asi nor feat"
                    ));
                }
            } else if lc.is_some_and(|l| l.features.is_empty()) {
                errs.push(format!(
                    "spec gives a progression entry for level {char_level} but {} level {} \
                     grants no ASI/feat",
                    class.name, plan.new_level
                ));
            }
        }
        // char_level tracks the running CHARACTER level across entries,
        // exactly like the executor: each gained class level increments.
    }

    // ---- spell totals + list membership (mirrors grant_spell_gains) ----
    for (pos, entry) in spec.classes.iter().enumerate() {
        let Some(class) = classes[pos] else {
            continue;
        };
        if matches!(class.index.as_str(), "cleric" | "druid") {
            continue; // full-list prepared casters: picks are inert
        }
        let prompts = super::spell_prompts(corpus, &class.index);
        let p_cantrips = prompts
            .iter()
            .find(|(p, _)| *p == SpellPrompt::Cantrips)
            .map(|(_, n)| *n)
            .unwrap_or(0);
        let p_known = prompts
            .iter()
            .find(|(p, _)| *p == SpellPrompt::Known)
            .map(|(_, n)| *n)
            .unwrap_or(0);
        let is_wizard = class.index == "wizard";
        let sc_last = corpus
            .level_row(&class.index, entry.levels as i32)
            .and_then(|r| r.spellcasting.as_ref())
            .cloned()
            .unwrap_or_default();
        let expect_cantrips =
            usize::try_from(sc_last.cantrips_known.unwrap_or(p_cantrips as i32)).unwrap_or(0);
        let expect_known = match sc_last.spells_known {
            Some(n) => usize::try_from(n).unwrap_or(0),
            None if is_wizard => 6 + 2 * (entry.levels as usize - 1),
            None => p_known,
        };
        if expect_cantrips == 0 && expect_known == 0 {
            continue;
        }
        if spec.spells.cantrips.len() != expect_cantrips {
            errs.push(format!(
                "{} {} expects {expect_cantrips} cantrip(s) by level {}, spec gives {}: {:?}",
                class.name,
                entry.levels,
                entry.levels,
                spec.spells.cantrips.len(),
                spec.spells.cantrips
            ));
        }
        if spec.spells.known.len() < expect_known
            || (!is_wizard && spec.spells.known.len() != expect_known)
        {
            errs.push(format!(
                "{} {} expects {expect_known} spell(s) known by level {}, spec gives {}: {:?}",
                class.name,
                entry.levels,
                entry.levels,
                spec.spells.known.len(),
                spec.spells.known
            ));
        }
        for want in &spec.spells.cantrips {
            if let Some(db) = check(
                &mut errs,
                super::execute::find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name),
            ) && db.level != 0
            {
                errs.push(format!(
                    "{} is level {}, but listed under cantrips",
                    db.name, db.level
                ));
            }
        }
        for want in &spec.spells.known {
            let Some(db) = check(
                &mut errs,
                super::execute::find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name),
            ) else {
                continue;
            };
            if !corpus
                .class_spell_list(&class.index, db.level)
                .iter()
                .any(|s| s.index == db.index)
            {
                errs.push(format!(
                    "spell {} (level {}) is not on the {} spell list",
                    db.name, db.level, class.name
                ));
            }
        }
    }
    errs
}

fn check<T, E: std::fmt::Display>(errs: &mut Vec<String>, r: Result<T, E>) -> Option<T> {
    match r {
        Ok(v) => Some(v),
        Err(e) => {
            errs.push(format!("{e}"));
            None
        }
    }
}

fn check_subclass(
    errs: &mut Vec<String>,
    class: &crate::database::class::DatabaseClass,
    sub: Option<&crate::database::subclass::DatabaseSubclass>,
    level: i64,
    options: &[(String, String)],
) {
    let names = || {
        options
            .iter()
            .map(|(_, n)| n.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match sub {
        Some(s) => {
            if !options.iter().any(|(i, _)| *i == s.index) {
                errs.push(format!(
                    "{} is not a subclass option for {} at level {level} (options: {})",
                    s.name,
                    class.name,
                    names()
                ));
            }
        }
        None => errs.push(format!(
            "level {level} requires a subclass choice for {} (options: {})",
            class.name,
            names()
        )),
    }
}

fn validate_languages(
    corpus: &Corpus,
    race: &crate::database::race::Race,
    subrace: Option<&crate::database::race::DatabaseSubrace>,
    spec: &BuildSpec,
    errs: &mut Vec<String>,
) {
    if spec.choices.languages.is_empty() {
        return;
    }
    if let Some(opts) = &race.language_options {
        let choose = usize::try_from(opts.choose).unwrap_or(0);
        if spec.choices.languages.len() > choose {
            errs.push(format!(
                "race {} offers {choose} extra language(s); spec gives {}",
                race.name,
                spec.choices.languages.len()
            ));
        }
        for want in &spec.choices.languages {
            if matches!(
                Language::from_str(want).unwrap_or(Language::Other(want.clone())),
                Language::Other(_)
            ) {
                errs.push(format!("no language match for {want:?}"));
            }
        }
        return;
    }
    let extra =
        subrace.is_some_and(|s| s.racial_traits.iter().any(|t| t.index == "extra-language"));
    if !extra {
        errs.push(format!(
            "race {} offers no language choices; spec gives {:?}",
            race.name, spec.choices.languages
        ));
        return;
    }
    if spec.choices.languages.len() > 1 {
        errs.push(format!(
            "subrace offers 1 extra language; spec gives {}",
            spec.choices.languages.len()
        ));
    }
    for want in &spec.choices.languages {
        if Language::from_str(want).is_err() {
            errs.push(format!("no language match for {want:?}"));
        }
    }
    let _ = corpus;
}
