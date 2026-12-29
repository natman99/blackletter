//! The section helpers behind `validate_spec` (root: `build/validate.rs`).
//! Each mirrors one stage of the executor, so a bad spec reports every
//! problem instead of aborting at the first.

use super::*;

/// Resolve the spec's top-level rows against the corpus, reporting
/// misses; returns the race, class, and subclass rows by entry.
pub(super) fn resolve_rows<'a>(
    corpus: &'a Corpus,
    spec: &BuildSpec,
    errs: &mut Vec<String>,
) -> (
    Option<&'a crate::database::race::Race>,
    Vec<Option<&'a crate::database::class::DatabaseClass>>,
    Vec<Option<Option<&'a crate::database::subclass::DatabaseSubclass>>>,
) {
    // ---- top-level rows ----
    let race = check(
        errs,
        crate::build::execute::find_row(
            &corpus.races,
            "race",
            &spec.race,
            |r| &r.index,
            |r| &r.name,
        ),
    );
    if let Some(want) = spec.subrace.as_deref() {
        check(
            errs,
            crate::build::execute::find_row(
                &corpus.subraces,
                "subrace",
                want,
                |s| &s.index,
                |s| &s.name,
            ),
        );
    }
    check(
        errs,
        crate::build::execute::find_row(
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
                errs,
                crate::build::execute::find_row(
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
                    errs,
                    crate::build::execute::find_row(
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
    (race, classes, subclasses)
}
/// Every subclass expanded-spell entry must resolve in the corpus.
pub(super) fn expanded_spells(
    corpus: &Corpus,
    spec: &BuildSpec,
    subclasses: &[Option<Option<&crate::database::subclass::DatabaseSubclass>>],
    errs: &mut Vec<String>,
) {
    for sc in subclasses.iter().flatten().flatten() {
        for e in &sc.spells {
            if !corpus.spells.iter().any(|sp| sp.index == e.spell.index) {
                errs.push(format!(
                    "subclass {} expanded spell {} ({}) is not in the corpus",
                    sc.index,
                    e.spell.index,
                    e.prerequisites
                        .first()
                        .map(|p| p.index.clone())
                        .unwrap_or_else(|| "no level".into())
                ));
            }
        }
    }
}
/// Race/subrace-driven choice picks (skill counts, language slots,
/// custom origin bonuses).
pub(super) fn race_choices(
    corpus: &Corpus,
    spec: &BuildSpec,
    race: Option<&crate::database::race::Race>,
    errs: &mut Vec<String>,
) {
    // ---- race-driven choices ----
    if let Some(race) = race {
        let subrace_row = spec.subrace.as_deref().and_then(|want| {
            corpus
                .subraces
                .iter()
                .find(|s| s.index == want || s.name.eq_ignore_ascii_case(want))
        });
        if !spec.choices.custom_origin_bonuses.is_empty() {
            // TCE "Customizing Your Origin" (p.8): the race/subrace
            // increases are reassigned whole — same sizes, distinct
            // scores, no choice picks alongside.
            let pool = crate::build::race_increase_pool(race, subrace_row);
            let mut got: Vec<i64> = spec
                .choices
                .custom_origin_bonuses
                .iter()
                .map(|b| i64::from(b.bonus))
                .collect();
            got.sort_unstable();
            if got != pool {
                errs.push(format!(
                "custom origin must reassign exactly {}'s increases {pool:?}; spec gives {got:?}",
                race.name
            ));
            }
            let mut seen = Vec::new();
            for b in &spec.choices.custom_origin_bonuses {
                if seen.contains(&b.score) {
                    errs.push(format!(
                        "custom origin increases can't stack on one score ({:?} twice)",
                        b.score
                    ));
                }
                seen.push(b.score);
            }
            if !spec.choices.ability_bonuses.is_empty() {
                errs.push(format!(
                    "custom origin replaces the race's bonus choices; drop ability_bonuses: {:?}",
                    spec.choices.ability_bonuses
                ));
            }
        } else if let Some(opts) = &race.ability_bonus_options {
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
        } else if let Some(opt) = &race.skill_options {
            // The prompt exists, so the spec must answer it — silently
            // skipping the variant human's bonus skill used to pass.
            let need = usize::try_from(opt.choose).unwrap_or(0);
            if need > 0 {
                let cands = opt.candidates();
                errs.push(format!(
                    "race {} offers {need} skill choice(s) in choices.race_skills; \
                 spec gives none; options: {}",
                    race.name,
                    cands
                        .iter()
                        .map(|c| c.index.trim_start_matches("skill-").to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
        }

        validate_languages(corpus, spec, errs);
    }
}
/// Starting-equipment and proficiency prompts for the first class
/// (mirrors `spec_to_draft`).
pub(super) fn equipment(
    corpus: &Corpus,
    spec: &BuildSpec,
    race: Option<&crate::database::race::Race>,
    classes: &[Option<&crate::database::class::DatabaseClass>],
    errs: &mut Vec<String>,
) {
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
        for opt in &crate::build::background_equipment_options(corpus, Some(&spec.background)) {
            let cands = opt.candidates();
            let need = usize::try_from(opt.choose).unwrap_or(0);
            let mut chosen = 0;
            for (si, want) in spec.choices.equipment.iter().enumerate() {
                if used[si] || chosen == need {
                    continue;
                }
                if cands.iter().any(|c| cand_match(c, want)) {
                    used[si] = true;
                    chosen += 1;
                }
            }
            if chosen != need {
                errs.push(format!(
                "background equipment prompt {:?} (choose {need}) matched {chosen} of the given picks \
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
                // Cap at `need`: a pick that also fits a later trait
                // prompt (half-elf's Skill Versatility draws from ALL
                // skills) must stay in the pool for that prompt.
                if entry.1 || chosen == need {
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
        let sub_index = spec.subrace.as_deref().and_then(|want| {
            corpus
                .subraces
                .iter()
                .find(|s| s.index == want || s.name.eq_ignore_ascii_case(want))
                .map(|s| s.index.clone())
        });
        for opt in &crate::build::trait_proficiency_prompts(
            corpus,
            race.map(|r| r.index.as_str()),
            sub_index.as_deref(),
        ) {
            let cands = opt.candidates();
            let need = usize::try_from(opt.choose).unwrap_or(0);
            let mut chosen = 0;
            for entry in &mut pool {
                if entry.1 || chosen == need {
                    continue;
                }
                if cands.iter().any(|c| cand_match(c, entry.0)) {
                    entry.1 = true;
                    chosen += 1;
                }
            }
            if chosen != need {
                errs.push(format!(
                    "trait proficiency prompt {:?} (choose {need}) got {chosen} pick(s); \
                 skills: {:?}, tools: {:?}; options: {}",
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
        for opt in &crate::build::background_proficiency_prompts(corpus, Some(&spec.background)) {
            let cands = opt.candidates();
            let need = usize::try_from(opt.choose).unwrap_or(0);
            let mut chosen = 0;
            for entry in &mut pool {
                if entry.1 || chosen == need {
                    continue;
                }
                if cands.iter().any(|c| cand_match(c, entry.0)) {
                    entry.1 = true;
                    chosen += 1;
                }
            }
            if chosen != need {
                errs.push(format!(
                    "background proficiency prompt {:?} (choose {need}) got {chosen} pick(s); \
                 skills: {:?}, tools: {:?}; options: {}",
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
}
/// Subclass race prerequisites (TCE bladesinging gate). Checked for
/// EVERY entry pick, not just prompt levels: a spec pre-picking a
/// gated subclass must fail up front.
pub(super) fn subclass_race_prereq(
    corpus: &Corpus,
    spec: &BuildSpec,
    race: Option<&crate::database::race::Race>,
    errs: &mut Vec<String>,
) {
    if let Some(r) = race {
        let sub = spec.subrace.as_deref().and_then(|want| {
            corpus.subraces.iter().find(|s| {
                crate::database::grants::name_eq(&s.index, want)
                    || crate::database::grants::name_eq(&s.name, want)
            })
        });
        let names: Vec<&str> = std::iter::once(r.name.as_str())
            .chain(std::iter::once(r.index.as_str()))
            .chain(sub.iter().flat_map(|s| [s.name.as_str(), s.index.as_str()]))
            .collect();
        for entry in &spec.classes {
            let Some(si) = entry.subclass.as_deref() else {
                continue;
            };
            if let Some(s) = corpus.subclasses.iter().find(|s| s.index == si)
                && !crate::database::grants::race_gate_ok(&s.prerequisite, &names)
            {
                errs.push(format!(
                    "{} requires prerequisite {} (spec race is {})",
                    s.name, s.prerequisite, r.name
                ));
            }
        }
    }
}
/// Named feats and features must exist in the corpus.
pub(super) fn feats_and_features(corpus: &Corpus, spec: &BuildSpec, errs: &mut Vec<String>) {
    for want in &spec.feats {
        check(
            errs,
            crate::build::execute::find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name),
        );
    }
    for want in &spec.choices.features {
        check(
            errs,
            crate::build::execute::find_row(
                &corpus.features,
                "feature",
                want,
                |f| &f.index,
                |f| &f.name,
            ),
        );
    }
    for lc in &spec.progression.levels {
        if let Some(f) = &lc.feat {
            check(
                errs,
                crate::build::execute::find_row(
                    &corpus.feats,
                    "feat",
                    f,
                    |ft| &ft.index,
                    |ft| &ft.name,
                ),
            );
        }
        for want in &lc.features {
            check(
                errs,
                crate::build::execute::find_row(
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
}
/// Per-class progression walk (mirrors the executor's loop): ASI
/// placement, feat picks, and per-level plan sanity.
pub(super) fn progression_walk(
    corpus: &Corpus,
    spec: &BuildSpec,
    classes: &[Option<&crate::database::class::DatabaseClass>],
    subclasses: &[Option<Option<&crate::database::subclass::DatabaseSubclass>>],
    errs: &mut Vec<String>,
) {
    // ---- per-class progression walk (mirrors the executor's loop) ----
    let con_mod = spec.scores.get("con").copied().unwrap_or(10) - 10;
    let mut char_level: i64 = 1;
    let seq: Vec<usize> = match crate::build::execute::level_sequence(spec) {
        Ok(s) => s,
        Err(e) => {
            errs.push(e.to_string());
            Vec::new()
        }
    };
    let mut class_level = vec![0i64; spec.classes.len()];
    if !spec.classes.is_empty() {
        class_level[0] = 1;
        // L1 subclass prompt for the first class (plans start at 2).
        if let Some(class) = classes[0] {
            let ct: ClassType = class
                .index
                .parse()
                .unwrap_or(ClassType::Other(class.index.clone()));
            if let Some(plan) = plan_level_up(corpus, &ct, 0, None, con_mod)
                && !plan.subclass_options.is_empty()
            {
                check_subclass(
                    errs,
                    class,
                    subclasses[0].flatten(),
                    1,
                    &plan.subclass_options,
                );
            }
        }
    }
    for &pos in &seq {
        let Some(class) = classes[pos] else { continue };
        let sub = subclasses[pos].flatten();
        let ct: ClassType = class
            .index
            .parse()
            .unwrap_or(ClassType::Other(class.index.clone()));
        if class_level[pos] == 0 {
            // Class-entry occurrence: L1 prompt only, no plan/ASI check;
            // the entry itself consumes a character level.
            class_level[pos] = 1;
            if let Some(plan) = plan_level_up(corpus, &ct, 0, None, con_mod)
                && !plan.subclass_options.is_empty()
            {
                check_subclass(errs, class, sub, 1, &plan.subclass_options);
            }
            if let Some(lc) = spec
                .progression
                .levels
                .iter()
                .find(|l| l.level == char_level + 1)
                && (lc.feat.is_some() || !lc.asi.is_empty())
            {
                errs.push(format!(
                    "spec gives feat/asi at level {} but that is where {} is \
                 entered (class level 1 grants no ASI/feat)",
                    char_level + 1,
                    class.name
                ));
            }
            char_level += 1;
            continue;
        }
        let cur = class_level[pos];
        let Some(plan) = plan_level_up(corpus, &ct, cur, sub.map(|s| s.index.as_str()), con_mod)
        else {
            errs.push(format!(
                "no Levels row for {} level {}",
                class.index,
                cur + 1
            ));
            continue;
        };
        class_level[pos] += 1;
        char_level += 1;
        if !plan.subclass_options.is_empty() {
            check_subclass(errs, class, sub, plan.new_level, &plan.subclass_options);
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
}
/// Spell totals + list membership (mirrors `grant_spell_gains`:
/// positional per-entry slices, totals summed across the stack).
pub(super) fn spell_totals(
    corpus: &Corpus,
    spec: &BuildSpec,
    classes: &[Option<&crate::database::class::DatabaseClass>],
    errs: &mut Vec<String>,
) {
    // ---- spell totals + list membership (mirrors grant_spell_gains:
    // positional per-entry slices, totals summed across the stack) ----
    struct Expect {
        class_name: String,
        class_index: String,
        subclass_index: Option<String>,
        cantrips: usize,
        known: usize,
    }
    let mut plan: Vec<Expect> = Vec::new();
    for (pos, entry) in spec.classes.iter().enumerate() {
        let Some(class) = classes[pos] else {
            continue;
        };
        let full_list = matches!(class.index.as_str(), "cleric" | "druid");
        let prompts = crate::build::spell_prompts(corpus, &class.index);
        let p_cantrips = prompts
            .iter()
            .find(|(p, _)| *p == SpellPrompt::Cantrips)
            .map(|(_, n)| usize::try_from(*n).unwrap_or(0))
            .unwrap_or(0);
        let p_known = prompts
            .iter()
            .find(|(p, _)| *p == SpellPrompt::Known)
            .map(|(_, n)| usize::try_from(*n).unwrap_or(0))
            .unwrap_or(0);
        let is_wizard = class.index == "wizard";
        let sc_last = corpus
            .level_row(&class.index, entry.levels as i32)
            .and_then(|r| r.spellcasting.as_ref())
            .cloned()
            .unwrap_or_default();
        let cantrips = usize::try_from(sc_last.cantrips_known.unwrap_or(p_cantrips as i32))
            .unwrap_or(p_cantrips);
        let known = if full_list {
            0
        } else {
            match sc_last.spells_known {
                Some(n) => usize::try_from(n).unwrap_or(0),
                None if is_wizard => 6 + 2 * (entry.levels as usize - 1),
                None => p_known,
            }
        };
        if cantrips == 0 && known == 0 {
            continue;
        }
        plan.push(Expect {
            class_name: class.name.clone(),
            class_index: class.index.clone(),
            subclass_index: entry.subclass.clone(),
            cantrips,
            known,
        });
    }
    let total_cantrips: usize = plan.iter().map(|e| e.cantrips).sum();
    let total_known: usize = plan.iter().map(|e| e.known).sum();
    let any_wizard = plan.iter().any(|e| e.class_index == "wizard");
    if spec.spells.cantrips.len() != total_cantrips {
        errs.push(format!(
            "spell picks expect {total_cantrips} cantrip(s) across the class \
         stack ({}), spec gives {}: {:?}",
            plan.iter()
                .map(|e| format!("{} {}", e.class_name, e.cantrips))
                .collect::<Vec<_>>()
                .join(", "),
            spec.spells.cantrips.len(),
            spec.spells.cantrips
        ));
    }
    if spec.spells.known.len() < total_known
        || (!any_wizard && spec.spells.known.len() != total_known)
    {
        errs.push(format!(
            "spell picks expect {total_known} known spell(s) across the class \
         stack ({}), spec gives {}: {:?}",
            plan.iter()
                .map(|e| format!("{} {}", e.class_name, e.known))
                .collect::<Vec<_>>()
                .join(", "),
            spec.spells.known.len(),
            spec.spells.known
        ));
    }
    // Slice membership (lengths may be off per the errors above; the
    // slices clamp). Each entry's slice must belong to that class.
    let mut off_c = 0usize;
    let mut off_k = 0usize;
    for e in &plan {
        let c_slice = spec
            .spells
            .cantrips
            .get(off_c..off_c + e.cantrips)
            .unwrap_or(&[]);
        let k_slice = spec.spells.known.get(off_k..off_k + e.known).unwrap_or(&[]);
        off_c += e.cantrips;
        off_k += e.known;
        for want in c_slice {
            if let Some(db) = check(
                errs,
                crate::build::execute::find_row(
                    &corpus.spells,
                    "spell",
                    want,
                    |s| &s.index,
                    |s| &s.name,
                ),
            ) && db.level != 0
            {
                errs.push(format!(
                    "{} is level {}, but listed under cantrips",
                    db.name, db.level
                ));
            }
        }
        for want in k_slice {
            let Some(db) = check(
                errs,
                crate::build::execute::find_row(
                    &corpus.spells,
                    "spell",
                    want,
                    |s| &s.index,
                    |s| &s.name,
                ),
            ) else {
                continue;
            };
            if !corpus
                .class_spell_list_with_expanded(
                    &e.class_index,
                    e.subclass_index.as_deref(),
                    db.level,
                )
                .iter()
                .any(|s| s.index == db.index)
            {
                errs.push(format!(
                    "spell {} (level {}) is not on the {} spell list; {}",
                    db.name,
                    db.level,
                    e.class_name,
                    crate::build::execute::near_spell_names(
                        corpus,
                        &e.class_index,
                        db.level,
                        &db.name
                    )
                ));
            }
        }
    }
}
/// Mystic Arcanum (mirrors `apply_special_spells`: count, spell
/// level, list membership — so a bad arcanum pick reports alongside
/// the other spec problems instead of aborting the executor).
pub(super) fn mystic_arcanum(corpus: &Corpus, spec: &BuildSpec, errs: &mut Vec<String>) {
    // ---- Mystic Arcanum (mirrors apply_special_spells: count, spell
    // level, list membership — so a bad arcanum pick reports alongside
    // the other spec problems instead of aborting the executor) ----
    if !spec.spells.mystic_arcanum.is_empty() {
        let wl = spec
            .classes
            .iter()
            .find(|e| e.class.eq_ignore_ascii_case("warlock"));
        match wl {
            None => errs
                .push("mystic_arcanum picks given but the spec has no warlock entry".to_string()),
            Some(wl) => {
                let expected: usize = match wl.levels {
                    l if l >= 17 => 4,
                    l if l >= 15 => 3,
                    l if l >= 13 => 2,
                    l if l >= 11 => 1,
                    _ => 0,
                };
                if spec.spells.mystic_arcanum.len() != expected {
                    errs.push(format!(
                        "warlock {} has {expected} Mystic Arcanum pick(s); spec gives {}: {:?}",
                        wl.levels,
                        spec.spells.mystic_arcanum.len(),
                        spec.spells.mystic_arcanum
                    ));
                }
                for (i, want) in spec.spells.mystic_arcanum.iter().enumerate() {
                    let Some(db) = check(
                        errs,
                        crate::build::execute::find_row(
                            &corpus.spells,
                            "spell",
                            want,
                            |s| &s.index,
                            |s| &s.name,
                        ),
                    ) else {
                        continue;
                    };
                    let lvl = 6 + i as i64;
                    if db.level != lvl {
                        errs.push(format!(
                            "Mystic Arcanum pick {i} must be a level-{lvl} spell; {} is level {}",
                            db.name, db.level
                        ));
                        continue;
                    }
                    if !corpus
                        .class_spell_list_with_expanded("warlock", wl.subclass.as_deref(), db.level)
                        .iter()
                        .any(|s| s.index == db.index)
                    {
                        errs.push(format!(
                            "spell {} (level {}) is not on the Warlock spell list; {}",
                            db.name,
                            db.level,
                            crate::build::execute::near_spell_names(
                                corpus, "warlock", db.level, &db.name
                            )
                        ));
                    }
                }
            }
        }
    }
}
