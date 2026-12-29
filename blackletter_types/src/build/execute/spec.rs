//! Spec <-> draft <-> sheet conversions (root: `build/execute.rs`).

use super::*;

pub fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.chars().enumerate() {
        cur[0] = i + 1;
        for j in 0..b.len() {
            cur[j + 1] = (prev[j] + usize::from(ca != b[j]))
                .min(cur[j] + 1)
                .min(prev[j + 1] + 1);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Resolve `want` (corpus index, or display name case-insensitively,
/// or index with `-`→space) in a corpus table. On failure the error
/// lists the table's names (or close candidates for big tables).
pub(crate) fn find_row<'a, T>(
    table: &'a [T],
    what: &str,
    want: &str,
    index: impl Fn(&'a T) -> &'a str,
    name: impl Fn(&'a T) -> &'a str,
) -> anyhow::Result<&'a T> {
    anyhow::ensure!(!want.trim().is_empty(), "empty {what} name in build spec");
    let hit = table.iter().find(|r| index(r) == want).or_else(|| {
        table.iter().find(|r| {
            name(r).eq_ignore_ascii_case(want)
                || index(r).replace('-', " ").eq_ignore_ascii_case(want)
        })
    });
    hit.ok_or_else(|| {
        let mut names: Vec<String> = table.iter().map(|r| name(r).to_string()).collect();
        if names.len() > 25 {
            // Big tables (spells, equipment): suggest close matches only.
            let key = want.to_lowercase();
            names.retain(|n| n.to_lowercase().contains(&key));
            if names.is_empty() {
                let pref = &key[..key.len().min(4)];
                names = table
                    .iter()
                    .filter(|r| r_name(name(r)).contains(pref))
                    .map(|r| name(r).to_string())
                    .collect();
            }
            names.sort();
            return anyhow!(
                "corpus has no {what} matching {want:?}; close candidates: {}",
                names.join(", ")
            );
        }
        names.sort();
        anyhow!(
            "corpus has no {what} matching {want:?}; known: {}",
            names.join(", ")
        )
    })
}

pub(super) fn r_name(n: &str) -> String {
    n.to_lowercase()
}

/// Match one spec string against an option-set candidate. A pick may be
/// written as the row index (`sleight-of-hand`) or the human name
/// (`sleight of hand`), so separators are interchangeable on both sides.
/// Without that normalization every multi-word skill pick silently
/// matched nothing: `skill-sleight-of-hand` with `skill-` stripped still
/// reads `sleight-of-hand`, which is not `sleight of hand`, and the
/// failure surfaced as the misleading "matches no <class> proficiency
/// option".
pub(crate) fn cand_match(cand: &crate::database::options::Candidate, want: &str) -> bool {
    let norm = |s: &str| s.replace('-', " ").to_lowercase();
    let want = norm(want);
    cand.index == want
        || norm(cand.index.strip_prefix("skill-").unwrap_or(&cand.index)) == want
        || cand.name.eq_ignore_ascii_case(&want)
        || norm(&cand.index) == want
}

/// Turn the name-keyed spec into the wizard-shaped `Draft` (candidate
/// indexes into the class's option sets). `cantrips`/`known` are
/// truncated to the level-1 prompt counts; the executor grants the
/// rest as level-up gains after validating the totals.
pub fn spec_to_draft(corpus: &Corpus, spec: &BuildSpec) -> anyhow::Result<Draft> {
    let race = find_row(&corpus.races, "race", &spec.race, |r| &r.index, |r| &r.name)?;
    let subrace = spec
        .subrace
        .as_deref()
        .map(|s| find_row(&corpus.subraces, "subrace", s, |r| &r.index, |r| &r.name))
        .transpose()?;
    let class = find_row(
        &corpus.classes,
        "class",
        &spec.classes[0].class,
        |c| &c.index,
        |c| &c.name,
    )?;
    let bg = find_row(
        &corpus.backgrounds,
        "background",
        &spec.background,
        |b| &b.index,
        |b| &b.name,
    )?;

    let mut d = Draft {
        name: spec.name.clone(),
        race: Some(race.index.clone()),
        subrace: subrace.map(|s| s.index.clone()),
        class: Some(class.index.clone()),
        background: Some(bg.index.clone()),
        ..Default::default()
    };
    for (i, key) in Score::ALL_STR.iter().enumerate() {
        d.scores[i] = spec.scores.get(*key).copied();
    }
    d.ability_bonuses = spec.choices.ability_bonuses.clone();
    d.custom_origin_bonuses = spec.choices.custom_origin_bonuses.clone();

    // Equipment prompts: assign each spec pick to the prompt whose
    // candidate list contains it; every prompt must get exactly
    // `choose` selections (members of one `multiple` bundle collapse
    // to one), and no pick may go unused.
    let mut used = vec![false; spec.choices.equipment.len()];
    for opt in &class.starting_equipment_options {
        let cands = opt.candidates();
        let mut chosen: Vec<usize> = Vec::new();
        let need = usize::try_from(opt.choose).unwrap_or(0);
        for (si, want) in spec.choices.equipment.iter().enumerate() {
            if used[si] || opt.counted_selections(&chosen) == need {
                continue;
            }
            if let Some(ci) = cands.iter().position(|c| cand_match(c, want)) {
                chosen.push(ci);
                used[si] = true;
                // A `multiple` bundle ("a martial weapon AND a shield"):
                // pull sibling picks into the same selection so every
                // part of the bundle the spec names gets granted.
                if let Some(b) = cands[ci].bundle {
                    for (sj, sibling) in spec.choices.equipment.iter().enumerate() {
                        if used[sj] {
                            continue;
                        }
                        if let Some(cj) = cands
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
        if opt.counted_selections(&chosen) != need {
            bail!(
                "equipment prompt {:?} (choose {need}) matched {} of the given picks \
                 [{want_list}]; options: {opts}",
                opt.desc,
                chosen.len(),
                want_list = spec.choices.equipment.join(", "),
                opts = cands
                    .iter()
                    .map(|c| format!("{} ({})", c.name, c.index))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        d.choices.push(chosen);
    }
    // Background equipment choices (entertainer's instrument) draw from
    // the same equipment picks, but their `draft.choices` slots sit at
    // the very end, so collect them here and append after the
    // background proficiency prompts.
    let mut bg_eq_choices: Vec<Vec<usize>> = Vec::new();
    for opt in &crate::build::background_equipment_options(corpus, d.background.as_deref()) {
        let cands = opt.candidates();
        let mut chosen: Vec<usize> = Vec::new();
        let need = usize::try_from(opt.choose).unwrap_or(0);
        for (si, want) in spec.choices.equipment.iter().enumerate() {
            if used[si] || opt.counted_selections(&chosen) == need {
                continue;
            }
            if let Some(ci) = cands.iter().position(|c| cand_match(c, want)) {
                chosen.push(ci);
                used[si] = true;
            }
        }
        if opt.counted_selections(&chosen) != need {
            bail!(
                "background equipment prompt {:?} (choose {need}) matched {} of the given picks \
                 [{}]; options: {}",
                opt.desc,
                chosen.len(),
                spec.choices.equipment.join(", "),
                cands
                    .iter()
                    .map(|c| format!("{} ({})", c.name, c.index))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        bg_eq_choices.push(chosen);
    }
    if let Some(unused) = spec
        .choices
        .equipment
        .iter()
        .zip(&used)
        .find(|(_, u)| !**u)
        .map(|(w, _)| w)
    {
        bail!(
            "equipment pick {unused:?} matches no {} starting-equipment option; options: {}",
            class.name,
            class
                .starting_equipment_options
                .iter()
                .chain(
                    crate::build::background_equipment_options(corpus, d.background.as_deref())
                        .iter()
                )
                .flat_map(|o| o.candidates())
                .map(|c| format!("{} ({})", c.name, c.index))
                .collect::<Vec<_>>()
                .join(", "),
        );
    }

    // Proficiency prompts (skills AND class tool picks, e.g. the monk's
    // artisan's-tools option): route each spec pick to the prompt whose
    // candidates contain it. `choices.skills` feeds skill prompts,
    // `choices.tools` feeds the rest; every prompt must get exactly
    // `choose` picks and every pick must land somewhere.
    let mut pool: Vec<(&String, bool)> = spec
        .choices
        .skills
        .iter()
        .chain(&spec.choices.tools)
        .map(|w| (w, false))
        .collect();
    for opt in &class.proficiency_choices {
        let cands = opt.candidates();
        let mut chosen = Vec::new();
        let need = usize::try_from(opt.choose).unwrap_or(0);
        for entry in &mut pool {
            // Cap at `need`: a pick that also fits a later trait
            // prompt (Skill Versatility draws from ALL skills) must
            // stay in the pool for that prompt.
            if entry.1 || chosen.len() == need {
                continue;
            }
            if let Some(ci) = cands.iter().position(|c| cand_match(c, entry.0)) {
                entry.1 = true;
                chosen.push(ci);
            }
        }
        if chosen.len() != need {
            bail!(
                "{} proficiency prompt \"{}\" (choose {need}) got {} pick(s); skills: {:?}, tools: {:?}; options: {}",
                class.name,
                opt.desc,
                chosen.len(),
                spec.choices.skills,
                spec.choices.tools,
                cands
                    .iter()
                    .map(|c| format!("{} ({})", c.name, c.index))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        d.choices.push(chosen);
    }
    // Trait proficiency prompts (half-elf's Skill Versatility, dwarf's
    // Tool Proficiency) draw from the same skill/tool pool, after the
    // class prompts in `draft.choices` order.
    for opt in
        &crate::build::trait_proficiency_prompts(corpus, Some(&race.index), d.subrace.as_deref())
    {
        let cands = opt.candidates();
        let mut chosen = Vec::new();
        let need = usize::try_from(opt.choose).unwrap_or(0);
        for entry in &mut pool {
            if entry.1 || chosen.len() == need {
                continue;
            }
            if let Some(ci) = cands.iter().position(|c| cand_match(c, entry.0)) {
                entry.1 = true;
                chosen.push(ci);
            }
        }
        if chosen.len() != need {
            bail!(
                "trait proficiency prompt \"{}\" (choose {need}) got {} pick(s); skills: {:?}, tools: {:?}; options: {}",
                opt.desc,
                chosen.len(),
                spec.choices.skills,
                spec.choices.tools,
                cands
                    .iter()
                    .map(|c| format!("{} ({})", c.name, c.index))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        d.choices.push(chosen);
    }
    // Background proficiency prompts (noble's gaming set, folk hero's
    // artisan's tools, …) draw from the same pool, after the trait
    // prompts in `draft.choices` order.
    for opt in &crate::build::background_proficiency_prompts(corpus, d.background.as_deref()) {
        let cands = opt.candidates();
        let mut chosen = Vec::new();
        let need = usize::try_from(opt.choose).unwrap_or(0);
        for entry in &mut pool {
            if entry.1 || chosen.len() == need {
                continue;
            }
            if let Some(ci) = cands.iter().position(|c| cand_match(c, entry.0)) {
                entry.1 = true;
                chosen.push(ci);
            }
        }
        if chosen.len() != need {
            bail!(
                "background proficiency prompt \"{}\" (choose {need}) got {} pick(s); skills: {:?}, tools: {:?}; options: {}",
                opt.desc,
                chosen.len(),
                spec.choices.skills,
                spec.choices.tools,
                cands
                    .iter()
                    .map(|c| format!("{} ({})", c.name, c.index))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }
        d.choices.push(chosen);
    }
    // Background equipment prompt slots come last, matching the
    // apply-side ordinal scheme.
    d.choices.extend(bg_eq_choices);
    if let Some(unused) = pool.iter().find(|(_, used)| !*used).map(|(w, _)| *w) {
        bail!(
            "proficiency pick {unused:?} matches no {} proficiency option",
            class.name
        );
    }

    // Spell picks: resolve to indexes; truncate to the level-1 prompt
    // counts (the executor grants the remainder as level-up gains).
    let prompts = crate::build::spell_prompts(corpus, &class.index);
    for (p, n) in prompts {
        let all = match p {
            SpellPrompt::Cantrips => &spec.spells.cantrips,
            SpellPrompt::Known => &spec.spells.known,
        };
        if all.len() < n {
            bail!(
                "{} needs {n} {} pick(s) at level 1; spec gives {}: {:?}",
                class.name,
                p.label(),
                all.len(),
                all
            );
        }
        let mut picked = Vec::new();
        for want in all.iter().take(n) {
            let sp = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            picked.push(sp.index.clone());
        }
        match p {
            SpellPrompt::Cantrips => d.cantrips = picked,
            SpellPrompt::Known => d.known = picked,
        }
    }
    Ok(d)
}

/// The inverse of `spec_to_draft`: freeze a wizard draft into the
/// declarative spec it represents, so the workshop can branch the
/// character later (workshop plan, Phase 1). Returns `None` only when
/// the draft is missing race/class/background — a draft that could not
/// have built a character anyway. Choice candidates map back by
/// corpus index (the resolver matches indexes first).
#[must_use]
pub fn spec_from_draft(corpus: &Corpus, draft: &Draft) -> Option<BuildSpec> {
    let race = draft.race.clone()?;
    let class_index = draft.class.clone()?;
    let background = draft.background.clone()?;
    let class = corpus.class(&class_index)?;
    let mut spec = BuildSpec {
        name: draft.name.clone(),
        race,
        subrace: draft.subrace.clone(),
        classes: vec![ClassEntry {
            class: class_index,
            levels: 1,
            subclass: None,
        }],
        background,
        ..Default::default()
    };
    for (i, key) in Score::ALL_STR.iter().enumerate() {
        if let Some(v) = draft.scores[i] {
            spec.scores.insert((*key).to_string(), v);
        }
    }
    spec.choices.ability_bonuses = draft.ability_bonuses.clone();
    spec.choices.custom_origin_bonuses = draft.custom_origin_bonuses.clone();
    // Draft.choices mirrors the wizard's pending_options order:
    // equipment prompts first, then class proficiency prompts, then
    // trait proficiency prompts.
    let trait_prompts = crate::build::trait_proficiency_prompts(
        corpus,
        draft.race.as_deref(),
        draft.subrace.as_deref(),
    );
    let bg_prompts =
        crate::build::background_proficiency_prompts(corpus, draft.background.as_deref());
    let bg_eq = crate::build::background_equipment_options(corpus, draft.background.as_deref());
    // (prompt, grants-equipment) pairs in `draft.choices` slot order.
    let prompts: Vec<(&crate::database::options::ChoiceOption, bool)> = class
        .starting_equipment_options
        .iter()
        .map(|o| (o, true))
        .chain(class.proficiency_choices.iter().map(|o| (o, false)))
        .chain(trait_prompts.iter().map(|o| (o, false)))
        .chain(bg_prompts.iter().map(|o| (o, false)))
        .chain(bg_eq.iter().map(|o| (o, true)))
        .collect();
    for (oi, (opt, is_equip)) in prompts.into_iter().enumerate() {
        let cands = opt.candidates();
        let Some(picked) = draft.choices.get(oi) else {
            continue;
        };
        for &ci in picked {
            let Some(c) = cands.get(ci) else {
                continue;
            };
            if is_equip {
                spec.choices.equipment.push(c.index.clone());
            } else {
                // skills and tools pool together in the resolver and
                // are routed by prompt membership, so one bucket works.
                spec.choices.skills.push(c.index.clone());
            }
        }
    }
    spec.spells.cantrips = draft.cantrips.clone();
    spec.spells.known = draft.known.clone();
    Some(spec)
}

/// Best-effort reconstruction of the spec behind a sheet that does not
/// carry one (sheets predating the workshop, or edited outside the
/// build path). Identity, class stack, subclasses, base scores, feats,
/// and spells are read straight off the sheet; skill/language picks
/// subtract the background/race auto-grants; equipment picks are
/// inferred from inventory membership — the only place that choice
/// survives. ASI/feat progression and the per-level class order come
/// from the provenance ledger when it exists. Returns `None` only when
/// identity itself is missing. The Planner labels reconstructed specs
/// as such: re-executing one is a theory, not a copy of the sheet.
#[must_use]
pub fn spec_from_sheet(corpus: &Corpus, c: &Character) -> Option<BuildSpec> {
    let norm = |s: &str| s.to_lowercase().replace("skill-", "").replace(' ', "-");
    let race_sheet = c.race.as_ref()?;
    // A folded subrace renames the sheet race ("High Elf"), so look for
    // the subrace row first and take its parent as the race.
    let sub = corpus
        .subraces
        .iter()
        .find(|sr| sr.name.eq_ignore_ascii_case(&race_sheet.name));
    let (race_row, subrace) = match sub {
        Some(sr) => (
            corpus.races.iter().find(|r| r.index == sr.race.index)?,
            Some(sr.index.clone()),
        ),
        None => (
            corpus
                .races
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(&race_sheet.name))?,
            None,
        ),
    };
    let class_entries: Vec<ClassEntry> = c
        .classes
        .classes
        .iter()
        .map(|cl| ClassEntry {
            class: cl.class.index(),
            levels: cl.level.0,
            subclass: (!cl.subclass.is_empty()).then(|| cl.subclass.clone()),
        })
        .collect();
    if class_entries.is_empty() {
        return None;
    }
    let background = c.background.as_ref()?.name.clone();
    let class_row = corpus.class(&class_entries[0].class)?;

    let mut spec = BuildSpec {
        name: c.name.clone(),
        race: race_row.index.clone(),
        subrace,
        classes: class_entries.clone(),
        background: background.clone(),
        feats: c.feats.iter().map(|f| f.name.clone()).collect(),
        ..Default::default()
    };
    // Scores: the sheet's base equals the spec base PLUS the ASI bumps
    // apply_level_up wrote onto it; racial and feat +1s ride the race /
    // feat rows (the modifiers layer), NOT the base. Reconstructing the
    // raw sheet base double-counts every ASI and the cap fires on
    // rebuild (live bug 2026-12-11: Aldric's CHA 19 -> "reaches 22 at
    // level 4"). The ledger's per-level deltas are the exact inverse.
    // (A legacy sheet with no ledger cannot be un-bumped — its rebuild
    // is a theory, and the header already says so.)
    let mut base: [i64; 6] = [
        c.ability_scores.str.base,
        c.ability_scores.dex.base,
        c.ability_scores.con.base,
        c.ability_scores.int.base,
        c.ability_scores.wis.base,
        c.ability_scores.cha.base,
    ];
    for g in &c.level_grants {
        for (score, delta) in &g.deltas {
            if let Some(i) = Score::ALL.iter().position(|s| s == score) {
                base[i] -= *delta;
            }
        }
    }
    for (key, score) in [
        ("str", base[0]),
        ("dex", base[1]),
        ("con", base[2]),
        ("int", base[3]),
        ("wis", base[4]),
        ("cha", base[5]),
    ] {
        spec.scores.insert(key.to_string(), score);
    }

    // Spells: cantrips are level 0, the rest are the known list.
    // Subclass EXPANDED spells (clockwork soul's cleric list, nature
    // domain's warding bonds...) are granted automatically by the
    // engine at build time (grant_subclass_spells) — the spec must
    // carry only the table-driven picks, or validation double-counts
    // every expanded spell against the Levels-row known budget.
    let expanded: Vec<String> = spec
        .classes
        .first()
        .and_then(|e| e.subclass.as_ref())
        .and_then(|sub| corpus.subclasses.iter().find(|s| s.index == *sub))
        .map(|s| {
            let mut names: Vec<String> = s.spells.iter().map(|e| norm(&e.spell.name)).collect();
            names.extend(s.spells.iter().map(|e| norm(&e.spell.index)));
            names
        })
        .unwrap_or_default();
    // Expanded-table swaps ride the spec directly; the replacement
    // spell is granted BY the swap, so it must not also land in the
    // class-list known picks (double grant on rebuild).
    spec.spells.replacements = c
        .expanded_swaps
        .iter()
        .map(|r| crate::build::SpellReplacement {
            from: r.from.clone(),
            to: r.to.clone(),
        })
        .collect();
    let swapped_to: Vec<String> = c.expanded_swaps.iter().map(|r| norm(&r.to)).collect();
    for sp in c.spells.spells.values() {
        let n = norm(&sp.name);
        if expanded.iter().any(|e| *e == n) || swapped_to.iter().any(|t| t == &n) {
            continue;
        }
        if sp.level == 0 {
            spec.spells.cantrips.push(sp.name.clone());
        } else {
            spec.spells.known.push(sp.name.clone());
        }
    }

    // Background auto-grants (skill-* refs) and race-row languages are
    // NOT spec choices; everything else proficient/known is a pick.
    let bg_row = corpus
        .backgrounds
        .iter()
        .find(|b| b.name.eq_ignore_ascii_case(&background));
    // Specs carry the background INDEX; the sheet only kept its name.
    if let Some(b) = bg_row {
        spec.background = b.index.clone();
    }
    let bg_skills: Vec<String> = bg_row
        .map(|b| {
            b.starting_proficiencies
                .iter()
                .map(|r| norm(&r.index))
                .collect()
        })
        .unwrap_or_default();
    let free_skills: Vec<String> = c
        .skills
        .proficiencies
        .iter()
        .map(|sk| norm(&sk.to_string()))
        .filter(|sk| !bg_skills.contains(sk))
        .collect();
    for opt in &class_row.proficiency_choices {
        for cand in opt.candidates() {
            let ci = norm(&cand.index);
            let cn = norm(&cand.name);
            // Skills and tools pool together in the resolver and route
            // by prompt membership, so one bucket carries both.
            if free_skills.iter().any(|sk| *sk == ci || *sk == cn) {
                spec.choices.skills.push(cand.index.clone());
            }
        }
    }
    for opt in &crate::build::trait_proficiency_prompts(
        corpus,
        Some(&race_row.index),
        sub.map(|s| s.index.as_str()),
    ) {
        for cand in opt.candidates() {
            let ci = norm(&cand.index);
            let cn = norm(&cand.name);
            if free_skills.iter().any(|sk| *sk == ci || *sk == cn) {
                spec.choices.skills.push(cand.index.clone());
            }
        }
    }
    // Race-row languages and background refs are automatic; a
    // subrace's extra language (High Elf's bonus) stays a choice — if
    // the resolver cannot route it, validation says so loudly rather
    // than silently dropping a language off the reconstructed sheet.
    let mut race_langs: Vec<String> = race_row.languages.iter().map(|l| norm(&l.index)).collect();
    if let Some(b) = bg_row {
        race_langs.extend(b.starting_proficiencies.iter().map(|r| norm(&r.index)));
    }
    for lang in &c.languages.languages {
        let li = norm(&format!("{lang:?}"));
        if !race_langs.contains(&li) {
            spec.choices.languages.push(li);
        }
    }

    // Equipment picks: a candidate whose item sits in inventory.
    // Three fidelity rules: the class/background FIXED packages are
    // automatic grants — but inventory quantity ABOVE the fixed
    // quantity is evidence of a real pick (the warlock's two fixed
    // daggers do not satisfy its "any simple weapon" prompt; a third
    // dagger does); each prompt takes at most `choose` matches; and
    // each inventory item is consumed by at most one prompt. Without
    // these a sheet reconstructs an over- or under-full pick list
    // that validation rightly refuses.
    let mut inv_qty: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for i in c.inventory.0.values() {
        *inv_qty.entry(norm(&i.name)).or_default() += i64::from(i.quantity);
    }
    let mut fixed_qty: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
    for e in class_row
        .starting_equipment
        .iter()
        .chain(bg_row.into_iter().flat_map(|b| b.starting_equipment.iter()))
    {
        *fixed_qty.entry(norm(&e.equipment.name)).or_default() += e.quantity;
    }
    for opt in class_row.starting_equipment_options.iter().chain(
        bg_row
            .into_iter()
            .flat_map(|b| b.starting_equipment_options.iter()),
    ) {
        let need = usize::try_from(opt.choose.max(1)).unwrap_or(1);
        let mut taken = 0usize;
        for cand in opt.candidates() {
            if taken >= need {
                break;
            }
            let cn = norm(&cand.name);
            let ci = norm(&cand.index);
            let key = if inv_qty.contains_key(&cn) { cn } else { ci };
            let surplus =
                inv_qty.get(&key).copied().unwrap_or(0) - fixed_qty.get(&key).copied().unwrap_or(0);
            if surplus > 0 {
                if let Some(q) = inv_qty.get_mut(&key) {
                    *q -= 1;
                }
                spec.choices.equipment.push(cand.index.clone());
                taken += 1;
            }
        }
    }

    // Progression: the ledger records each entered level's ASI bumps or
    // feat; Vec order is the order levels were entered, which doubles as
    // the interleaved class order for multiclass stacks.
    let multi = spec.classes.len() > 1;
    let mut order = Vec::new();
    for (gi, g) in c.level_grants.iter().enumerate() {
        if multi {
            order.push(g.class_index.clone());
        }
        // Named feature picks: ledger features the class Levels row
        // does not itself grant by name (eldritch invocations,
        // Metamagic options, pact boon, psionic disciplines...). The
        // row grants the generic parent; the sheet's extra names are
        // the player's choices and belong in the spec, or a rebuild
        // silently drops them (live bug 2026-12-04).
        let row_names: Vec<String> = corpus
            .level_row(&g.class_index, g.level as i32)
            .map(|r| r.features.iter().map(|f| f.name.clone()).collect())
            .unwrap_or_default();
        let named: Vec<String> = g
            .feature_names
            .iter()
            .filter(|f| {
                !row_names.iter().any(|r| r.eq_ignore_ascii_case(f))
                    && !g
                        .subclass_feature_names
                        .iter()
                        .any(|sf| sf.eq_ignore_ascii_case(f))
            })
            .cloned()
            .collect();
        if g.deltas.is_empty() && g.feat.is_none() && named.is_empty() {
            continue;
        }
        let mut lc = crate::build::LevelChoice {
            // Ledger `level` is the CLASS level; for a single-class sheet
            // that is also the character level. The entry order (+2,
            // counting from the un-ledgered level 1) is the character
            // level for any stack.
            level: if multi { (gi + 2) as i64 } else { g.level },
            feat: g.feat.clone(),
            features: named,
            ..Default::default()
        };
        for (score, delta) in &g.deltas {
            lc.asi.insert(format!("{score:?}").to_lowercase(), *delta);
        }
        spec.progression.levels.push(lc);
    }
    if multi {
        spec.progression.level_order = Some(order);
    }

    // Named feature picks the ledger never recorded (legacy sheets,
    // and the GUI level-up flow granting Metamagic options / invocations
    // outside the row grants): anything the sheet carries that NO class
    // or subclass row of the stack names is a player pick. Fold them
    // into a progression entry so a rebuild keeps them — the level they
    // land at may drift from when they were actually taken, but the
    // feature set (and every derived number) matches.
    let mut row_feature_names: Vec<String> = Vec::new();
    for e in &spec.classes {
        for r in corpus.levels_for(&e.class, e.subclass.as_deref()) {
            row_feature_names.extend(r.features.iter().map(|f| f.name.clone()));
        }
    }
    row_feature_names.extend(race_row.traits.iter().map(|t| t.name.clone()));
    if let Some(sub) = spec.subrace.as_ref()
        && let Some(sr) = corpus.subraces.iter().find(|x| x.index == *sub)
    {
        row_feature_names.extend(sr.racial_traits.iter().map(|t| t.name.clone()));
    }
    if let Some(br) = corpus
        .backgrounds
        .iter()
        .find(|x| x.index == spec.background)
        && let Some(feat) = &br.feature
    {
        row_feature_names.push(feat.name.clone());
    }
    let mut extra: Vec<String> = Vec::new();
    for f in &c.features.inner {
        let n = &f.name;
        let known = row_feature_names.iter().any(|r| r.eq_ignore_ascii_case(n))
            || spec
                .progression
                .levels
                .iter()
                .any(|lc| lc.features.iter().any(|x| x.eq_ignore_ascii_case(n)))
            || spec
                .choices
                .features
                .iter()
                .any(|x| x.eq_ignore_ascii_case(n));
        if !known {
            extra.push(n.clone());
        }
    }
    if !extra.is_empty() {
        match spec.progression.levels.first_mut() {
            Some(lc) => lc.features.extend(extra),
            None => spec.progression.levels.push(crate::build::LevelChoice {
                level: 2,
                features: extra,
                ..Default::default()
            }),
        }
    }
    Some(spec)
}
