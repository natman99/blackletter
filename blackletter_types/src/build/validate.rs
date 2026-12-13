//! Batch spec validation: resolve EVERY name-keyed reference and
//! progression choice against the corpus WITHOUT executing the build,
//! collecting all problems instead of bailing on the first. The
//! executor's own hard errors stay as the backstop — this pass exists
//! so a bad spec surfaces its whole error list in one run (the
//! build-verification loop iterates on specs, not on patience).

use crate::database::corpus::Corpus;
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
    if let Some(want) = spec.subrace.as_deref() {
        check(
            &mut errs,
            super::execute::find_row(&corpus.subraces, "subrace", want, |s| &s.index, |s| &s.name),
        );
    }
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
    // ---- subclass expanded spells: every entry must resolve ----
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
            let pool = super::race_increase_pool(race, subrace_row);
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

        validate_languages(corpus, spec, &mut errs);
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
        for opt in &super::background_equipment_options(corpus, Some(&spec.background)) {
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
        for opt in &super::trait_proficiency_prompts(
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
        for opt in &super::background_proficiency_prompts(corpus, Some(&spec.background)) {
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

    // ---- expertise + feat skill-proficiency picks ----
    validate_skill_choices(corpus, spec, race, &classes, &mut errs);

    // ---- companion choices (TCE primal companion) ----
    validate_companion_choices(corpus, spec, &classes, &mut errs);

    // ---- the ASI cap: no ability score may ride past 20 ----
    validate_score_cap(corpus, spec, race, &mut errs);

    // ---- subclass race prerequisites (TCE bladesinging gate) ----
    // Checked for EVERY entry pick, not just prompt levels: a spec
    // pre-picking a gated subclass must fail up front.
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
    let seq: Vec<usize> = match super::execute::level_sequence(spec) {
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
                    &mut errs,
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
                check_subclass(&mut errs, class, sub, 1, &plan.subclass_options);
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
        let prompts = super::spell_prompts(corpus, &class.index);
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
        for want in k_slice {
            let Some(db) = check(
                &mut errs,
                super::execute::find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name),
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
                    super::execute::near_spell_names(corpus, &e.class_index, db.level, &db.name)
                ));
            }
        }
    }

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
                        &mut errs,
                        super::execute::find_row(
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
                            super::execute::near_spell_names(corpus, "warlock", db.level, &db.name)
                        ));
                    }
                }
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

/// Resolve a skill pick to its `skill-*` proficiency index via the
/// corpus skills table (index or display name).
fn skill_index(corpus: &Corpus, want: &str) -> Option<String> {
    let hit = |s: &str| s.eq_ignore_ascii_case(want);
    corpus
        .skills
        .iter()
        .find(|s| hit(&s.index) || hit(&s.name))
        .map(|s| format!("skill-{}", s.index))
}

/// Skill proficiencies the finished build will hold from automatic
/// sources: class fixed rows, background, race fixed rows, and the
/// race/feat skill picks.
fn proficient_skill_indexes(
    corpus: &Corpus,
    spec: &BuildSpec,
    race: Option<&crate::database::race::Race>,
    classes: &[Option<&crate::database::class::DatabaseClass>],
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |idx: &str| {
        if idx.starts_with("skill-") && !out.iter().any(|s| s == idx) {
            out.push(idx.to_string());
        }
    };
    for class in classes.iter().flatten() {
        for p in &class.proficiencies {
            add(&p.index);
        }
        // Class skill-choice picks (the "choose N" prompt) are also
        // proficiencies the build will hold.
        for opt in &class.proficiency_choices {
            if opt.choose <= 0 {
                continue;
            }
            for want in &spec.choices.skills {
                if opt.candidates().iter().any(|c| cand_match(c, want)) {
                    if let Some(idx) = skill_index(corpus, want) {
                        add(&idx);
                    }
                }
            }
        }
    }
    if let Some(bg) = corpus
        .backgrounds
        .iter()
        .find(|b| b.index == spec.background || b.name.eq_ignore_ascii_case(&spec.background))
    {
        for p in &bg.starting_proficiencies {
            add(&p.index);
        }
    }
    if let Some(r) = race {
        // Racial fixed proficiencies ride the trait rows (Skill
        // Versatility, Variant Human Skill, …).
        for t in &r.traits {
            if let Some(tr) = corpus.traits.iter().find(|x| x.index == t.index) {
                for p in &tr.proficiencies {
                    add(&p.index);
                }
            }
        }
        for want in &spec.choices.race_skills {
            if let Some(idx) = skill_index(corpus, want) {
                add(&idx);
            }
        }
    }
    for want in &spec.choices.feat_skills {
        if let Some(idx) = skill_index(corpus, want) {
            add(&idx);
        }
    }
    out
}

/// `choices.expertise` / `choices.feat_skills`: picks must fit the
/// sources the class stack and feats offer (SRD: Expertise "choose two
/// of your skill proficiencies"; Skill Expert "proficiency in one skill
/// of your choice"), name real skills, be picked once each, and — for
/// expertise — already be proficient.
/// Companion choices the class stack reaches must be named, and every
/// named pick must belong to a choice the build actually reaches. The
/// option indexes must exist as definition rows — a pack row pointing at
/// a companion nobody defined is caught here, not at build time.
fn validate_companion_choices(
    corpus: &Corpus,
    spec: &BuildSpec,
    classes: &[Option<&crate::database::class::DatabaseClass>],
    errs: &mut Vec<String>,
) {
    let mut reached: Vec<(String, Vec<String>)> = Vec::new();
    let mut reached_features: Vec<String> = Vec::new();
    for class in classes.iter().flatten() {
        let entry = spec.classes.iter().find(|e| {
            corpus.classes.iter().any(|c| {
                c.index == class.index
                    && (c.index == e.class || c.name.eq_ignore_ascii_case(&e.class))
            })
        });
        let Some(entry) = entry else { continue };
        // Base rows plus THIS build's subclass rows — the same walk the
        // level-up flow takes. Walking every class row would demand a
        // primal-companion pick from a drakewarden, who never sees it.
        let mut rows = corpus.levels_for(&class.index, None);
        if let Some(sub) = entry.subclass.as_deref() {
            rows.extend(corpus.levels_for(&class.index, Some(sub)));
        }
        let levels = entry.levels as i32;
        for row in rows.into_iter().filter(|r| r.level <= levels) {
            for f in &row.features {
                // Every feature this build's rows grant, index and name:
                // a spell-granted minion's `cast_via` / `requires_feature`
                // are matched against exactly this set.
                if !reached_features.iter().any(|x| x == &f.index) {
                    reached_features.push(f.index.clone());
                    reached_features.push(f.name.clone());
                }
                if reached.iter().any(|(idx, _)| idx == &f.index) {
                    continue;
                }
                let Some(fr) = corpus.features.iter().find(|x| x.index == f.index) else {
                    continue;
                };
                if let Some(options) = fr.effects.iter().find_map(|e| match e {
                    crate::feature::Effect::CompanionChoice { options } => Some(options.clone()),
                    _ => None,
                }) {
                    for o in &options {
                        if corpus.companion(o).is_none() {
                            errs.push(format!(
                                "feature {:?} offers companion {o:?} but the corpus has no definition row for it",
                                f.index
                            ));
                        }
                    }
                    reached.push((f.index.clone(), options));
                }
            }
        }
    }
    // The spec's own named feature picks count too: Pact Boon's boon is a
    // subfeature option the player names, so it lives in the progression,
    // not in the class row's feature list.
    for lc in &spec.progression.levels {
        for f in lc.features.iter().chain(lc.replace_features.iter()) {
            if !reached_features.iter().any(|x| x == f) {
                reached_features.push(f.clone());
            }
        }
    }
    let resolve = |want: &str, options: &[String]| -> bool {
        options.iter().any(|o| {
            o.as_str() == want
                || corpus
                    .companion(o)
                    .is_some_and(|d| crate::database::grants::name_eq(&d.name, want))
        })
    };
    let mut claimed: Vec<String> = Vec::new();
    for (feature_index, options) in &reached {
        match spec.choices.companions.iter().find(|w| resolve(w, options)) {
            Some(w) => claimed.push(w.clone()),
            None => errs.push(format!(
                "feature {feature_index:?} grants a companion: choices.companions must name one of [{}]",
                options.join(", ")
            )),
        }
    }

    // Spell-granted minions (find familiar) form choice sets too, but
    // they never DEMAND a pick: a wizard who has never cast the ritual
    // has no familiar. A pick still has to belong to a spell this build
    // can actually cast, which is the same test the executor applies.
    let mut spell_groups: Vec<(String, Vec<String>)> = Vec::new();
    for def in &corpus.companions {
        if let Some(s) = &def.spell {
            match spell_groups.iter_mut().find(|(idx, _)| idx == s) {
                Some((_, options)) => options.push(def.index.clone()),
                None => spell_groups.push((s.clone(), vec![def.index.clone()])),
            }
        }
    }
    for (spell, options) in &spell_groups {
        for o in options {
            if corpus.companion(o).is_none() {
                errs.push(format!(
                    "companion {o:?} claims to come from spell {spell:?} but has no definition row"
                ));
            }
        }
        for w in &spec.choices.companions {
            let Some(index) = options
                .iter()
                .find(|o| resolve(w, std::slice::from_ref(o)))
                .cloned()
            else {
                continue;
            };
            let Some(def) = corpus.companion(&index) else {
                continue;
            };
            if spec_def_available(corpus, spec, def, &reached_features) {
                claimed.push(w.clone());
            } else {
                // Name the reason, and don't also print the generic
                // "matches no choice this build reaches" for the same pick.
                claimed.push(w.clone());
                if let Some(gate) = &def.requires_feature {
                    errs.push(format!(
                        "choices.companions pick {index:?} requires {gate:?}, which this build never gains"
                    ));
                } else {
                    errs.push(format!(
                        "choices.companions pick {index:?} comes from spell {spell:?}, which this build cannot cast"
                    ));
                }
            }
        }
    }
    for want in &spec.choices.companions {
        if !claimed.contains(want) {
            errs.push(format!(
                "choices.companions pick {want:?} matches no companion choice this build reaches"
            ));
        }
    }
}

/// Spell slots one class entry reaches on its own progression (Pact Magic
/// is NOT included — see `spec_def_available`, which adds it only where a
/// feature is the casting route).
fn entry_slots(entry: &crate::build::ClassEntry) -> std::collections::BTreeMap<i64, i64> {
    use crate::spell_slots::CasterProgression::*;
    use std::str::FromStr;
    match crate::sheet::class::ClassType::from_str(&entry.class) {
        Ok(ct) => match ct.caster_progression() {
            Full => crate::spell_slots::full_caster_slots(entry.levels),
            Half => crate::spell_slots::full_caster_slots((entry.levels + 1) / 2),
            Third => crate::spell_slots::artificer_slots(entry.levels),
            Pact | None => Default::default(),
        },
        Err(_) => Default::default(),
    }
}

/// The spec-level twin of `build::companion_available` (validation runs
/// before any sheet exists): the spell must be reachable by class list or
/// by a feature the build's rows grant, a restricted form needs its
/// unlocking feature, and the build must reach a slot of the spell's
/// level — spellcasting progression, or Pact Magic when a feature is the
/// casting route.
fn spec_def_available(
    corpus: &Corpus,
    spec: &BuildSpec,
    def: &crate::database::companion::DatabaseCompanion,
    reached_features: &[String],
) -> bool {
    let Some(spell_index) = &def.spell else {
        return false;
    };
    let Some(sp) = corpus.spell(spell_index) else {
        return false;
    };
    let has = |name: &str| {
        reached_features.iter().any(|f| {
            crate::database::grants::name_eq(f, name)
                || f.rsplit(':')
                    .next()
                    .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), name))
        })
    };
    if let Some(gate) = &def.requires_feature
        && !has(gate)
    {
        return false;
    }
    let on_list = spec.classes.iter().any(|e| {
        sp.classes
            .iter()
            .any(|r| r.index == e.class || r.name.eq_ignore_ascii_case(&e.class))
    });
    let via_feature = def.cast_via.iter().any(|f| has(f));
    if !on_list && !via_feature {
        return false;
    }
    let spellcasting = spec
        .classes
        .iter()
        .any(|e| entry_slots(e).get(&sp.level).is_some_and(|&n| n > 0));
    let pact = via_feature
        && spec.classes.iter().any(|e| {
            crate::spell_slots::pact_magic(e.levels).is_some_and(|(_, level)| level >= sp.level)
        });
    spellcasting || pact
}

fn validate_skill_choices(
    corpus: &Corpus,
    spec: &BuildSpec,
    race: Option<&crate::database::race::Race>,
    classes: &[Option<&crate::database::class::DatabaseClass>],
    errs: &mut Vec<String>,
) {
    // Always evaluated (not only when picks exist): a feat that offers an
    // expertise choice must have that choice named in the spec.
    {
        let mut sources = 0i64;
        let mut feat_sources = 0i64;
        for class in classes.iter().flatten() {
            let levels = spec
                .classes
                .iter()
                .find(|e| {
                    corpus.classes.iter().any(|c| {
                        c.index == class.index
                            && (c.index == e.class || c.name.eq_ignore_ascii_case(&e.class))
                    })
                })
                .map(|e| e.levels as i32)
                .unwrap_or(0);
            // Distinct rows only: the SRD dump lists bard-expertise-1 at
            // both level 1 and 3, and counting it twice demanded Expertise
            // picks the character never gets (SRD 5.1 puts Expertise at
            // 3rd and 10th only).
            let mut seen_rows: Vec<&str> = Vec::new();
            for row in corpus
                .levels
                .iter()
                .filter(|r| r.class.index == class.index && r.level <= levels)
            {
                for f in &row.features {
                    if seen_rows.contains(&f.index.as_str()) {
                        continue;
                    }
                    seen_rows.push(f.index.as_str());
                    if let Some(fr) = corpus.features.iter().find(|x| x.index == f.index) {
                        sources += fr.expertise_choices;
                    }
                }
            }
        }
        for want in &spec.feats {
            if let Ok(f) =
                super::execute::find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name)
            {
                let n = f
                    .effects
                    .iter()
                    .filter(|e| matches!(e, crate::feature::Effect::ChooseExpertise { .. }))
                    .count() as i64;
                sources += n;
                feat_sources += n;
            }
        }
        for lc in &spec.progression.levels {
            if let Some(want) = &lc.feat
                && let Ok(f) =
                    super::execute::find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name)
            {
                let n = f
                    .effects
                    .iter()
                    .filter(|e| matches!(e, crate::feature::Effect::ChooseExpertise { .. }))
                    .count() as i64;
                sources += n;
                feat_sources += n;
            }
        }
        let mut seen: Vec<String> = Vec::new();
        for want in &spec.choices.expertise {
            let Some(idx) = skill_index(corpus, want) else {
                errs.push(format!("expertise pick {want:?} is not a known skill"));
                continue;
            };
            if seen.contains(&idx) {
                errs.push(format!(
                    "expertise pick {want:?} chosen twice — a skill's proficiency is doubled only once"
                ));
                continue;
            }
            seen.push(idx.clone());
            if !proficient_skill_indexes(corpus, spec, race, classes).contains(&idx) {
                errs.push(format!(
                    "expertise pick {want:?} is not a proficient skill on this build — \
                     Expertise doubles proficiencies you already have"
                ));
            }
        }
        if (spec.choices.expertise.len() as i64) > sources {
            errs.push(format!(
                "expertise picks: {} chosen but the class stack and feats offer {sources}",
                spec.choices.expertise.len()
            ));
        }
        // Both directions must be exact. An upper bound alone let a spec
        // take Skill Expert - or a whole bard/rogue level stack - and
        // never name the choices, so the sheet silently lost doubled
        // proficiencies the character actually has.
        if (spec.choices.expertise.len() as i64) < sources {
            errs.push(format!(
                "expertise picks: {} chosen but the class stack and feats offer {sources} \
                 ({feat_sources} from feats) — an unmade Expertise choice is a benefit that never lands",
                spec.choices.expertise.len()
            ));
        }
    }
    {
        let mut sources = 0i64;
        let mut feats: Vec<&String> = spec.feats.iter().collect();
        feats.extend(
            spec.progression
                .levels
                .iter()
                .filter_map(|lc| lc.feat.as_ref()),
        );
        for want in feats {
            if let Ok(f) =
                super::execute::find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name)
            {
                sources += f
                    .effects
                    .iter()
                    .filter(|e| matches!(e, crate::feature::Effect::ChooseSkill { .. }))
                    .count() as i64;
            }
        }
        if (spec.choices.feat_skills.len() as i64) > sources {
            errs.push(format!(
                "feat_skills: {} chosen but the feats offer {sources} skill-proficiency choice(s)",
                spec.choices.feat_skills.len()
            ));
        }
        if sources > 0 && (spec.choices.feat_skills.len() as i64) < sources {
            errs.push(format!(
                "feat_skills: the feats offer {sources} skill-proficiency choice(s) but the spec \
                 gives {} — an unmade choice is a feat benefit that never lands",
                spec.choices.feat_skills.len()
            ));
        }
        for want in &spec.choices.feat_skills {
            let Some(idx) = skill_index(corpus, want) else {
                errs.push(format!("feat_skills pick {want:?} is not a known skill"));
                continue;
            };
            let automatic = {
                let mut without_pick = spec.clone();
                without_pick.choices.feat_skills.retain(|w| w != want);
                proficient_skill_indexes(corpus, &without_pick, race, classes).contains(&idx)
            };
            if automatic {
                errs.push(format!(
                    "feat_skills pick {want:?} is already proficient from another source"
                ));
            }
        }
    }
}

/// The 20 cap (SRD: "You can't increase an ability score above 20
/// using this feature"; feat bumps carry the same ceiling). The total
/// checked is base + racial + feat bumps + ASI allocations up to each
/// level — the same effective number the ledger prints.
fn validate_score_cap(
    corpus: &Corpus,
    spec: &BuildSpec,
    race: Option<&crate::database::race::Race>,
    errs: &mut Vec<String>,
) {
    // Racial bonuses: fixed rows plus the spec's chosen +1s.
    let mut racial = [0i64; 6];
    if let Some(r) = race {
        for b in &r.ability_bonuses {
            if let Some(i) = Score::ALL_STR
                .iter()
                .position(|s| s.eq_ignore_ascii_case(&b.ability_score.index))
            {
                racial[i] += b.bonus;
            }
        }
        for want in &spec.choices.ability_bonuses {
            if let Some(i) = Score::ALL_STR
                .iter()
                .position(|s| s.eq_ignore_ascii_case(want))
            {
                racial[i] += 1;
            }
        }
    }
    let mut feat_bonuses = [0i64; 6];
    let mut feat_bonus = |want: &str| {
        if let Ok(f) =
            super::execute::find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name)
        {
            for e in &f.effects {
                if let crate::feature::Effect::AbilityScoreBonus(b) = e
                    && let Some(i) = Score::ALL.iter().position(|s| *s == b.score)
                {
                    feat_bonuses[i] += b.bonus as i64;
                }
            }
        }
    };
    for want in &spec.feats {
        feat_bonus(want);
    }
    for lc in &spec.progression.levels {
        if let Some(want) = &lc.feat {
            feat_bonus(want);
        }
    }
    let mut alloc = [0i64; 6];
    let mut levels: Vec<&super::LevelChoice> = spec.progression.levels.iter().collect();
    levels.sort_by_key(|lc| lc.level);
    for lc in levels {
        for (k, v) in &lc.asi {
            let Some(i) = Score::ALL_STR.iter().position(|s| s == k) else {
                continue; // the asi-key resolver names this elsewhere
            };
            alloc[i] += v;
            let total =
                spec.scores.get(k).copied().unwrap_or(0) + racial[i] + feat_bonuses[i] + alloc[i];
            if total > 20 {
                errs.push(format!(
                    "{} reaches {total} at level {} — ability scores can't go above 20 (ASI cap)",
                    k.to_uppercase(),
                    lc.level
                ));
            }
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

fn validate_languages(corpus: &Corpus, spec: &BuildSpec, errs: &mut Vec<String>) {
    if spec.choices.languages.is_empty() {
        return;
    }
    // Row-resolution problems are reported by the caller's own lookups;
    // only slot arithmetic and pool satisfaction are added here.
    if let Ok(slots) = super::execute::language_slots(corpus, spec)
        && let Err(e) = super::execute::resolve_languages(&slots, &spec.choices.languages)
    {
        errs.push(e.to_string());
    }
}
