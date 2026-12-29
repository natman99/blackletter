//! BuildSpec execution (plan Task 5/6): resolve every name-keyed
//! reference against the corpus, then drive the same engine chain the
//! GUI uses — `build_character` for level 1, then
//! `plan_level_up`/`apply_level_up`/`grant_subclass_features`/feat-tag
//! per level, multiclass entries entered through the prereq gate and
//! the reduced proficiency package.
//!
//! Error discipline (the whole point for build verification): anything
//! unresolvable is a HARD error, and the message names the option set
//! and its valid values. The CLI never silently succeeds past something
//! blackletter cannot express.

use anyhow::{anyhow, bail};
use rand::{RngExt as _, SeedableRng as _, rngs::StdRng};

use super::{BuildSpec, ClassEntry, Draft, SpellPrompt, build_character};
use crate::database::corpus::Corpus;
use crate::feat::Feat;
use crate::feature::Feature;
use crate::language::Language;
use crate::sheet::class::Class;
use crate::sheet::levelup::{meets_multiclass_prerequisites, plan_level_up};
use crate::sheet::skills::Skill;
use crate::sheet::{Character, Score, spells::Spell};
use std::str::FromStr;

/// Close-name suggestions for spell-list errors: the nearest legal
/// same-level options on the class list. Articles and hand-written
/// specs routinely carry a near-miss name or a wrong-class spell;
/// the nearest names are usually the intended one.
pub(crate) fn near_spell_names(
    corpus: &Corpus,
    class_index: &str,
    level: i64,
    want: &str,
) -> String {
    let list = corpus.class_spell_list(class_index, level);
    if list.is_empty() {
        return format!("the {class_index} list has no level-{level} spells at all");
    }
    let key = want.to_lowercase();
    let mut ranked: Vec<(usize, String)> = list
        .into_iter()
        .map(|s| (edit_distance(&key, &s.name.to_lowercase()), s.name.clone()))
        .collect();
    ranked.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    ranked.truncate(5);
    format!(
        "nearest level-{level} {class_index}-list options: {}",
        ranked
            .into_iter()
            .map(|(_, n)| n)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Wagner–Fischer edit distance over chars (small words; no deps).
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

fn r_name(n: &str) -> String {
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
    for opt in &super::background_equipment_options(corpus, d.background.as_deref()) {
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
                .chain(super::background_equipment_options(corpus, d.background.as_deref()).iter())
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
    for opt in &super::trait_proficiency_prompts(corpus, Some(&race.index), d.subrace.as_deref()) {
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
    for opt in &super::background_proficiency_prompts(corpus, d.background.as_deref()) {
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
    let prompts = super::spell_prompts(corpus, &class.index);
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
    let trait_prompts =
        super::trait_proficiency_prompts(corpus, draft.race.as_deref(), draft.subrace.as_deref());
    let bg_prompts = super::background_proficiency_prompts(corpus, draft.background.as_deref());
    let bg_eq = super::background_equipment_options(corpus, draft.background.as_deref());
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
    for opt in &super::trait_proficiency_prompts(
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

/// Validate the spec's total spell counts against the class stack's
/// Levels-row progression, then grant the beyond-level-1 picks.
fn grant_spell_gains(corpus: &Corpus, c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
    // The spec's spell lists are POSITIONAL across the class stack:
    // entry 0's picks first (its level-1 prompt picks leading, already
    // granted by build_character), then entry 1's, and so on. Expected
    // totals: the Levels rows carry CUMULATIVE columns
    // (cantrips_known/spells_known at the class's final level). The
    // wizard's spellbook gains are SRD PROSE ("add two spells",
    // Wiki/02 classes.md), not a column, so wizard is special-cased
    // like spell_prompts. Full-list prepared casters (cleric/druid)
    // take cantrip picks but no known picks (the class list lands
    // prepared).
    struct EntryCasting<'a> {
        pos: usize,
        class: &'a crate::database::class::DatabaseClass,
        subclass: Option<&'a str>,
        cantrips: usize,
        known: usize,
        p_cantrips: usize,
        p_known: usize,
        is_wizard: bool,
    }
    let mut plan: Vec<EntryCasting<'_>> = Vec::new();
    for (pos, entry) in spec.classes.iter().enumerate() {
        let class = find_row(
            &corpus.classes,
            "class",
            &entry.class,
            |cl| &cl.index,
            |cl| &cl.name,
        )?;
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
            // Martial/adventurer class with no spellcasting progression:
            // the spec's spell lists belong to another entry.
            continue;
        }
        plan.push(EntryCasting {
            pos,
            class,
            subclass: entry.subclass.as_deref(),
            cantrips,
            known,
            p_cantrips,
            p_known,
            is_wizard,
        });
    }
    let total_cantrips: usize = plan.iter().map(|e| e.cantrips).sum();
    let total_known: usize = plan.iter().map(|e| e.known).sum();
    let any_wizard = plan.iter().any(|e| e.is_wizard);
    if spec.spells.cantrips.len() != total_cantrips {
        bail!(
            "spell picks expect {total_cantrips} cantrip(s) across the class \
             stack ({}), spec gives {}: {:?}",
            plan.iter()
                .map(|e| format!("{} {}", e.class.name, e.cantrips))
                .collect::<Vec<_>>()
                .join(", "),
            spec.spells.cantrips.len(),
            spec.spells.cantrips
        );
    }
    // Wizards may exceed the minimum (spellbook copies are legal);
    // otherwise the known total must match exactly. Excess picks are
    // GRANTED too: they land on the last wizard entry, so features
    // like Spell Mastery can reference copied-in spells.
    if spec.spells.known.len() < total_known
        || (!any_wizard && spec.spells.known.len() != total_known)
    {
        bail!(
            "spell picks expect {total_known} known spell(s) across the class \
             stack ({}), spec gives {}: {:?}",
            plan.iter()
                .map(|e| format!("{} {}", e.class.name, e.known))
                .collect::<Vec<_>>()
                .join(", "),
            spec.spells.known.len(),
            spec.spells.known
        );
    }
    // Grant per-entry slices. Entry 0's level-1 prompt picks are
    // already on the sheet from build_character; every other entry's
    // level-1 picks land here.
    if any_wizard && spec.spells.known.len() > total_known {
        let extra = spec.spells.known.len() - total_known;
        if let Some(w) = plan.iter_mut().filter(|e| e.is_wizard).last() {
            w.known += extra;
        }
    }
    let mut off_c = 0usize;
    let mut off_k = 0usize;
    for e in &plan {
        let k_slice = &spec.spells.known[off_k..off_k + e.known];
        let c_slice = &spec.spells.cantrips[off_c..off_c + e.cantrips];
        off_k += e.known;
        off_c += e.cantrips;
        let prepared = !e.is_wizard;
        let skip = if e.pos == 0 { e.p_known } else { 0 };
        for want in k_slice.iter().skip(skip) {
            let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            if !corpus
                .class_spell_list_with_expanded(&e.class.index, e.subclass, db.level)
                .iter()
                .any(|s| s.index == db.index)
            {
                bail!(
                    "spell {} (level {}) is not on the {} spell list; {}",
                    db.name,
                    db.level,
                    e.class.name,
                    near_spell_names(corpus, &e.class.index, db.level, &db.name)
                );
            }
            let mut sp = Spell::try_from_database(db.clone(), c)?;
            sp.prepared = prepared;
            c.spells.spells.insert(sp.name.clone(), sp);
        }
        // Cantrips are always prepared.
        let skip_c = if e.pos == 0 { e.p_cantrips } else { 0 };
        for want in c_slice.iter().skip(skip_c) {
            let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            if db.level != 0 {
                bail!(
                    "{} is level {}, but listed under cantrips",
                    db.name,
                    db.level
                );
            }
            let mut sp = Spell::try_from_database(db.clone(), c)?;
            sp.prepared = true;
            c.spells.spells.insert(sp.name.clone(), sp);
        }
    }
    Ok(())
}

/// Features that pick spells outside the normal known/cantrip slots:
/// warlock Mystic Arcanum, bard Magical Secrets, wizard Spell Mastery
/// and Signature Spells. Each is validated against the class entry
/// that grants it; the once-per-long-rest ones land a meter.
fn apply_special_spells(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
    let long_rest = || crate::sheet::meter::RestoreTime {
        short_rest: false,
        long_rest: true,
    };
    let entry = |name: &str| {
        spec.classes
            .iter()
            .find(|e| e.class.eq_ignore_ascii_case(name))
    };

    // Mystic Arcanum: warlock 11/13/15/17 grants one spell each of
    // 6th..9th level, in gained order.
    if !spec.spells.mystic_arcanum.is_empty() {
        let wl = entry("warlock").ok_or_else(|| {
            anyhow!("mystic_arcanum picks given but the spec has no warlock entry")
        })?;
        let expected: usize = match wl.levels {
            l if l >= 17 => 4,
            l if l >= 15 => 3,
            l if l >= 13 => 2,
            l if l >= 11 => 1,
            _ => 0,
        };
        if spec.spells.mystic_arcanum.len() != expected {
            bail!(
                "warlock {} has {expected} Mystic Arcanum pick(s); spec gives {}: {:?}",
                wl.levels,
                spec.spells.mystic_arcanum.len(),
                spec.spells.mystic_arcanum
            );
        }
        for (i, want) in spec.spells.mystic_arcanum.iter().enumerate() {
            let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            let lvl = 6 + i as i64;
            if db.level != lvl {
                bail!(
                    "Mystic Arcanum pick {i} must be a level-{lvl} spell; {} is level {}",
                    db.name,
                    db.level
                );
            }
            if !corpus
                .class_spell_list_with_expanded("warlock", wl.subclass.as_deref(), db.level)
                .iter()
                .any(|s| s.index == db.index)
            {
                bail!(
                    "spell {} (level {}) is not on the Warlock spell list; {}",
                    db.name,
                    db.level,
                    near_spell_names(corpus, "warlock", db.level, &db.name)
                );
            }
            let mut sp = Spell::try_from_database(db.clone(), c)?;
            sp.prepared = false;
            c.spells.spells.insert(sp.name.clone(), sp);
            let mname = format!("mystic_arcanum_{}", db.index);
            c.meters.meters.insert(
                mname.clone(),
                crate::sheet::meter::Meter::new(mname, 1, long_rest()),
            );
        }
    }

    // Magical Secrets: the cross-class escape hatch — picks may come
    // from ANY class list; the count is what the bard entry has earned.
    if !spec.spells.magical_secrets.is_empty() {
        let bard = entry("bard")
            .ok_or_else(|| anyhow!("magical_secrets picks given but the spec has no bard entry"))?;
        let mut expected: usize = 0;
        for at in [6, 10, 14] {
            if bard.levels >= at {
                expected += 2;
            }
        }
        if bard
            .subclass
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().contains("eloquence"))
            && bard.levels >= 11
        {
            expected += 2;
        }
        if spec.spells.magical_secrets.len() != expected {
            bail!(
                "bard {} has {expected} Magical Secrets pick(s); spec gives {}: {:?}",
                bard.levels,
                spec.spells.magical_secrets.len(),
                spec.spells.magical_secrets
            );
        }
        for want in &spec.spells.magical_secrets {
            let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            if db.level == 0 {
                bail!("Magical Secrets pick {want} is a cantrip");
            }
            if c.spells.spells.contains_key(&db.name) {
                continue; // already known via the class lists
            }
            let mut sp = Spell::try_from_database(db.clone(), c)?;
            sp.prepared = true; // known-caster convention (grant_spell_gains)
            c.spells.spells.insert(sp.name.clone(), sp);
        }
    }

    // Spell Mastery (wizard 11): two 1st-2nd level spellbook spells,
    // castable at will in their lowest slot.
    if !spec.spells.spell_mastery.is_empty() {
        let wiz = entry("wizard")
            .ok_or_else(|| anyhow!("spell_mastery picks given but the spec has no wizard entry"))?;
        if wiz.levels < 11 {
            bail!(
                "spell_mastery given but the wizard entry is level {}",
                wiz.levels
            );
        }
        if spec.spells.spell_mastery.len() != 2 {
            bail!(
                "Spell Mastery takes exactly 2 spells; spec gives {}",
                spec.spells.spell_mastery.len()
            );
        }
        for want in &spec.spells.spell_mastery {
            let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            if !(1..=2).contains(&db.level) {
                bail!(
                    "Spell Mastery spell {} must be 1st or 2nd level (it is level {})",
                    db.name,
                    db.level
                );
            }
            if !c.spells.spells.contains_key(&db.name) {
                bail!("Spell Mastery spell {} is not in the spellbook", db.name);
            }
        }
        if let Some(f) = c
            .features
            .inner
            .iter_mut()
            .find(|f| f.name == "Spell Mastery")
        {
            f.effects.push(crate::feature::Effect::Custom(format!(
                "At will (lowest slot): {}",
                spec.spells.spell_mastery.join(", ")
            )));
        }
    }

    // Signature Spells (wizard 17): two 3rd-level spellbook spells,
    // each castable once per long rest without expending a slot.
    if !spec.spells.signature_spells.is_empty() {
        let wiz = entry("wizard")
            .ok_or_else(|| anyhow!("signature_spells given but the spec has no wizard entry"))?;
        if wiz.levels < 17 {
            bail!(
                "signature_spells given but the wizard entry is level {}",
                wiz.levels
            );
        }
        if spec.spells.signature_spells.len() != 2 {
            bail!(
                "Signature Spells takes exactly 2 spells; spec gives {}",
                spec.spells.signature_spells.len()
            );
        }
        let mut names = Vec::new();
        for want in &spec.spells.signature_spells {
            let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
            if db.level != 3 {
                bail!(
                    "Signature Spell {} must be 3rd level (it is level {})",
                    db.name,
                    db.level
                );
            }
            if !c.spells.spells.contains_key(&db.name) {
                bail!("Signature Spell {} is not in the spellbook", db.name);
            }
            names.push(db.name.clone());
            let mname = format!("signature_{}", db.index);
            c.meters.meters.insert(
                mname.clone(),
                crate::sheet::meter::Meter::new(mname, 1, long_rest()),
            );
        }
        if let Some(f) = c
            .features
            .inner
            .iter_mut()
            .find(|f| f.name == "Signature Spells")
        {
            f.effects.push(crate::feature::Effect::Custom(format!(
                "Once per long rest without a slot: {}",
                names.join(", ")
            )));
        }
    }
    Ok(())
}

/// One language-choice slot offered by the race, subrace, or
/// background. A restricted pool (`options_array`) constrains its
/// picks; a `resource_list` pool (acolyte-style) accepts any known
/// language.
#[derive(Debug)]
pub(crate) struct LangSlot {
    pub source: String,
    pub choose: usize,
    pub pool: Option<Vec<String>>,
}

/// Language slots: the race's `language_options` (data-driven, e.g.
/// human/half-elf), the subrace's prose "Extra Language" trait (e.g.
/// high elf: one pick), and the background's `language_options`
/// (e.g. acolyte: any two).
pub(crate) fn language_slots(corpus: &Corpus, spec: &BuildSpec) -> anyhow::Result<Vec<LangSlot>> {
    let race = find_row(&corpus.races, "race", &spec.race, |r| &r.index, |r| &r.name)?;
    let mut slots = Vec::new();
    let push_opts = |slots: &mut Vec<LangSlot>,
                     source: String,
                     opts: &crate::database::race::LanguageOptions| {
        let pool = if opts.from.option_set_type == "options_array" && !opts.from.options.is_empty()
        {
            Some(
                opts.from
                    .options
                    .iter()
                    .map(|o| o.item.name.clone())
                    .collect(),
            )
        } else {
            None // resource_list: any known language (PHB variant human)
        };
        slots.push(LangSlot {
            source,
            choose: usize::try_from(opts.choose).unwrap_or(0),
            pool,
        });
    };
    if let Some(opts) = &race.language_options {
        push_opts(&mut slots, format!("race {}", race.name), opts);
    }
    if let Some(want) = &spec.subrace {
        let s = find_row(&corpus.subraces, "subrace", want, |s| &s.index, |s| &s.name)?;
        // The 2014 shape is the "Extra Language" TRAIT (high elf); a
        // subrace row carries no language choice of its own (SCAG
        // mountain dwarf grants armour training, not a language).
        if s.racial_traits.iter().any(|t| t.index == "extra-language") {
            slots.push(LangSlot {
                source: format!("subrace {}", s.name),
                choose: 1,
                pool: None,
            });
        }
    }
    let b = find_row(
        &corpus.backgrounds,
        "background",
        &spec.background,
        |b| &b.index,
        |b| &b.name,
    )?;
    {
        if let Some(opts) = &b.language_options {
            let pool = match opts.from.as_ref() {
                Some(set) if set.set_type == "options_array" && !set.options.is_empty() => Some(
                    set.options
                        .iter()
                        .filter_map(|o| o.item.as_ref().map(|i| i.name.clone()))
                        .collect(),
                ),
                _ => None,
            };
            slots.push(LangSlot {
                source: format!("background {}", b.name),
                choose: usize::try_from(opts.choose).unwrap_or(0),
                pool,
            });
        }
    }
    Ok(slots)
}

/// Resolve a spec's language picks against the available slots: the
/// picks must fill every slot exactly, name known languages, and
/// satisfy each restricted pool. Anything unresolvable is a hard error
/// naming the slots — the verification signal for "can blackletter
/// express this build?".
pub(crate) fn resolve_languages(
    slots: &[LangSlot],
    wants: &[String],
) -> anyhow::Result<Vec<Language>> {
    let total: usize = slots.iter().map(|s| s.choose).sum();
    if wants.len() != total {
        bail!(
            "language slots total {total} ({}); spec gives {}",
            slots
                .iter()
                .map(|s| format!("{}: {}", s.source, s.choose))
                .collect::<Vec<_>>()
                .join(", "),
            wants.len()
        );
    }
    let mut langs = Vec::new();
    for w in wants {
        let Ok(lang) = Language::from_str(w) else {
            let known: Vec<String> = slots
                .iter()
                .filter_map(|s| s.pool.as_ref())
                .flatten()
                .cloned()
                .collect();
            if known.is_empty() {
                bail!("no language match for {w:?}");
            }
            bail!("no language match for {w:?}; options: {}", known.join(", "));
        };
        langs.push(lang);
    }
    // Restricted pools must be satisfiable from the picks.
    let mut spare = langs.clone();
    for slot in slots.iter().filter(|s| s.pool.is_some()) {
        let pool = slot.pool.clone().unwrap_or_default();
        let hits: Vec<Language> = spare
            .iter()
            .filter(|l| pool.contains(&l.to_string()))
            .cloned()
            .collect();
        if hits.len() < slot.choose {
            bail!(
                "slot {} needs {} language(s) from [{}]; spec gives {} of them ({})",
                slot.source,
                slot.choose,
                pool.join(", "),
                hits.len(),
                wants.join(", "),
            );
        }
        for h in hits.iter().take(slot.choose) {
            if let Some(p) = spare.iter().position(|l| l == h) {
                spare.remove(p);
            }
        }
    }
    Ok(langs)
}

fn apply_languages(corpus: &Corpus, c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
    if spec.choices.languages.is_empty() {
        return Ok(());
    }
    let slots = language_slots(corpus, spec)?;
    let langs = resolve_languages(&slots, &spec.choices.languages)?;
    for lang in langs {
        if !c.languages.languages.contains(&lang) {
            c.languages.languages.push(lang);
        }
    }
    Ok(())
}

/// Race skill choices (variant human): the race row's `skill_options`
/// is a pack-only seam; SRD races have none, so any pick is a hard
/// error naming the race.
fn apply_race_skills(corpus: &Corpus, c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
    if spec.choices.race_skills.is_empty() {
        return Ok(());
    }
    let race = find_row(&corpus.races, "race", &spec.race, |r| &r.index, |r| &r.name)?;
    let Some(opt) = &race.skill_options else {
        bail!(
            "race {} offers no skill choices; spec gives {:?}",
            race.name,
            spec.choices.race_skills
        );
    };
    let cands = opt.candidates();
    let need = usize::try_from(opt.choose).unwrap_or(0);
    if spec.choices.race_skills.len() != need {
        bail!(
            "race {} offers {need} skill choice(s); spec gives {}",
            race.name,
            spec.choices.race_skills.len()
        );
    }
    for want in &spec.choices.race_skills {
        let Some(cand) = cands.iter().find(|cd| cand_match(cd, want)) else {
            bail!(
                "no skill match for {want:?}; race {} options: {}",
                race.name,
                cands
                    .iter()
                    .map(|cd| cd.index.trim_start_matches("skill-").to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        };
        let skill = crate::sheet::skills::Skill::from_str(cand.index.trim_start_matches("skill-"))
            .map_err(|_| anyhow!("candidate {want:?} is not a skill"))?;
        c.skills.proficiencies.insert(skill);
    }
    Ok(())
}

/// Level-1 feats from non-level sources (variant human's bonus feat).
fn apply_starting_feats(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
    let con_before = c.ability_modifier_for(Score::Con);
    for want in &spec.feats {
        let row = find_row(&corpus.feats, "feat", want, |f| &f.index, |f| &f.name)?;
        if !c.feats.iter().any(|f| f.name == row.name) {
            c.feats.push(Feat::try_from_database(row.clone()));
        }
    }
    // A starting feat that raises CON (e.g. Custom Lineage's
    // Resilient (Constitution)) must feed back into level-1 HP, which
    // build_character computed before feats landed on the sheet.
    let con_after = c.ability_modifier_for(Score::Con);
    if con_after != con_before {
        let delta = con_after - con_before;
        c.health.max += delta;
        c.health.current += delta;
    }
    Ok(())
}

/// Fill the choice markers: `choices.expertise` doubles proficiency on
/// already-proficient skills (bard/rogue Expertise, Skill Expert), and
/// `choices.feat_skills` grants the feats' "proficiency in one skill of
/// your choice". Both land as named features carrying concrete
/// `Expertise`/`AddProficiency` effects; the sheet's `skill_check`
/// folds them in at query time.
fn apply_skill_choices(c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
    if !spec.choices.expertise.is_empty() {
        let mut f = Feature {
            name: "Expertise".to_string(),
            ..Default::default()
        };
        for want in &spec.choices.expertise {
            let skill = want
                .parse::<Skill>()
                .map_err(|_| anyhow!("expertise pick {want:?} is not a skill"))?;
            f.effects.push(crate::feature::Effect::Expertise(skill));
        }
        c.add_feature(f);
    }
    if !spec.choices.feat_skills.is_empty() {
        let mut f = Feature {
            name: "Skill Expert".to_string(),
            ..Default::default()
        };
        for want in &spec.choices.feat_skills {
            let skill = want
                .parse::<Skill>()
                .map_err(|_| anyhow!("feat_skills pick {want:?} is not a skill"))?;
            f.effects
                .push(crate::feature::Effect::AddProficiency(skill));
        }
        c.add_feature(f);
    }
    Ok(())
}

/// Racial cantrips (`choices.race_cantrips`): the race or subrace row
/// must offer a cantrip trait (high elf's "High Elf Cantrip"); picks
/// land as prepared cantrips outside the class cantrip budget.
fn apply_race_cantrips(corpus: &Corpus, c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
    if spec.choices.race_cantrips.is_empty() {
        return Ok(());
    }
    let hit =
        |idx: &str, name: &str| idx.contains("cantrip") || name.to_lowercase().contains("cantrip");
    let race_db = corpus
        .race(&spec.race)
        .ok_or_else(|| anyhow!("no race {}", spec.race))?;
    let mut offered = race_db.traits.iter().any(|t| hit(&t.index, &t.name));
    if let Some(si) = &spec.subrace
        && let Some(sub) = corpus.subrace(si)
    {
        offered |= sub.racial_traits.iter().any(|t| hit(&t.index, &t.name));
    }
    if !offered {
        bail!(
            "race {}{} offers no cantrip trait; remove choices.race_cantrips",
            race_db.name,
            spec.subrace
                .as_deref()
                .map_or_else(String::new, |s| format!(" ({s})"))
        );
    }
    for want in &spec.choices.race_cantrips {
        let db = find_row(&corpus.spells, "spell", want, |s| &s.index, |s| &s.name)?;
        if db.level != 0 {
            bail!(
                "racial cantrip {} is level {}, not a cantrip",
                db.name,
                db.level
            );
        }
        let mut sp = Spell::try_from_database(db.clone(), c)?;
        sp.prepared = true;
        c.spells.spells.insert(sp.name.clone(), sp);
    }
    Ok(())
}

/// Build-guide shopping (`choices.purchases`): resolve corpus equipment
/// rows and add them to the inventory, equipping armor/shields so bought
/// AC feeds the formula like starting equipment. NOT charged against
/// background gold — a build guide's shopping list is bought over the
/// whole leveling journey, and creation gold is not the constraint the
/// articles intend (the gold pin stays the background's).
fn apply_purchases(corpus: &Corpus, c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
    for want in &spec.choices.purchases {
        let row = find_row(&corpus.items, "equipment", want, |e| &e.index, |e| &e.name)?;
        if let Ok(mut item) = crate::Item::try_from_database(row.clone())
            && !c.inventory.0.contains_key(&item.name)
        {
            item.equipped = row.armor_class.is_some();
            c.inventory.0.insert(item.name.clone(), item);
        }
    }
    Ok(())
}

/// Named feature rows granted at level 1 — the specific option behind a
/// generic choice feature (fighting style "archery" next to the SRD's
/// generic "Fighting Style" row).
fn apply_named_features(
    corpus: &Corpus,
    c: &mut Character,
    names: &[String],
) -> anyhow::Result<()> {
    for want in names {
        let row = find_row(&corpus.features, "feature", want, |f| &f.index, |f| &f.name)?;
        if c.has_grant(&row.name) {
            continue;
        }
        let desc = row.desc.join("\n");
        let mut effects = row.effects.clone();
        if let Some(m) = crate::feature::charge_meter(&row.name, &desc) {
            c.meters.meters.insert(m.name.clone(), m.clone());
            effects.push(crate::feature::Effect::Meter(m));
        }
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: row.name.clone(),
            source: Some(crate::sheet::source::Source::Single("corpus pack".into())),
            effects,
        });
    }
    Ok(())
}

/// Expanded-list replacements (Clockwork Magic's clause: "replace one
/// spell you gained from this feature with another spell of the same
/// level"). `from` must be a spell the subclass's expanded table
/// granted; `to` is validated against the typed grant table in
/// `database::grants` — same spell level, inside the rule's lists,
/// schools, and level cap. Subclasses with no modeled replacement rule
/// are refused rather than guessed at (never fake a gate).
fn apply_spell_replacements(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
    for rep in &spec.spells.replacements {
        let Some(key) = c
            .spells
            .spells
            .keys()
            .find(|k| crate::database::grants::name_eq(k, &rep.from))
            .cloned()
        else {
            bail!("replacement source `{}` is not on the sheet", rep.from);
        };
        let (from_level, was_prepared) = {
            let sp = &c.spells.spells[&key];
            (sp.level, sp.prepared)
        };
        // Which subclass's expanded table granted this spell?
        let owner = c
            .classes
            .classes
            .iter()
            .filter(|cl| !cl.subclass.is_empty())
            .find_map(|cl| {
                corpus.subclasses.iter().find(|s| {
                    s.index == cl.subclass
                        && s.spells.iter().any(|e| {
                            crate::database::grants::name_eq(&e.spell.index, &key)
                                || crate::database::grants::name_eq(&e.spell.name, &key)
                        })
                })
            });
        let Some(sub) = owner else {
            bail!(
                "`{key}` was not granted by a subclass expanded table; \
                 replacements only swap table spells"
            );
        };
        let Some(grant) = crate::database::grants::grant_for(&sub.name) else {
            bail!(
                "no modeled replacement rule for {}'s expanded table — refusing to guess",
                sub.name
            );
        };
        let to = find_row(&corpus.spells, "spell", &rep.to, |s| &s.index, |s| &s.name)?;
        if to.level != from_level {
            bail!(
                "`{}` (level {}) is not the same spell level as `{}` (level {}) — \
                 replacements swap same-level spells",
                to.name,
                to.level,
                key,
                from_level
            );
        }
        let classes: Vec<String> = to.classes.iter().map(|r| r.index.clone()).collect();
        if !grant.covers_spell(to.level, &to.school.index, &classes) {
            bail!(
                "`{}` is not a legal replacement for `{key}` under {}'s rule \
                 (lists {:?}, schools {:?}, max level {})",
                to.name,
                sub.name,
                grant.lists,
                grant.schools.unwrap_or(&[]),
                grant.max_level
            );
        }
        let mut sp = crate::sheet::spells::Spell::try_from_database(to.clone(), c)
            .map_err(|e| anyhow::anyhow!("replacement `{}`: {e}", to.name))?;
        sp.prepared = was_prepared || to.level == 0;
        c.spells.spells.remove(&key);
        c.spells.spells.insert(sp.name.clone(), sp);
        // Record it: later retroactive table grants (level-up) must not
        // resurrect the swapped-out spell.
        c.expanded_swaps.push(crate::sheet::ExpandedSwap {
            from: key,
            to: rep.to.clone(),
        });
    }
    Ok(())
}

/// Resolve a class entry's level-1 subclass prompt (Warlock's
/// Otherworldly Patron, Cleric's Divine Domain): the level-up plans
/// start at level 2, so an L1 prompt must be resolved at entry or the
/// subclass features never land. Idempotent: build_character may
/// already have set the subclass for the first class, but it does not
/// grant the subclass's L1 features.
fn resolve_l1_subclass(
    corpus: &Corpus,
    c: &mut Character,
    pos: usize,
    row: &crate::database::class::DatabaseClass,
    subclass: Option<&crate::database::subclass::DatabaseSubclass>,
) -> anyhow::Result<()> {
    let l1_plan = plan_level_up(
        corpus,
        &c.classes.classes[pos].class,
        0,
        None,
        c.ability_modifier_for(Score::Con),
    );
    if let Some(p) = l1_plan
        && !p.subclass_options.is_empty()
    {
        match subclass {
            Some(s) => {
                if !p.subclass_options.iter().any(|(i, _)| *i == s.index) {
                    bail!(
                        "{} is not a subclass option for {} at level 1 (options: {})",
                        s.name,
                        row.name,
                        p.subclass_options
                            .iter()
                            .map(|(_, n)| n.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                if c.classes.classes[pos].subclass.is_empty() {
                    c.classes.classes[pos].subclass = s.index.clone();
                }
                c.grant_subclass_features(pos, corpus, &row.index, &s.index, 1);
                if let Err(missing) = c.grant_subclass_spells(corpus, &s.index, 1) {
                    bail!(
                        "{} {} expanded spell(s) missing from the corpus: {}",
                        row.name,
                        s.name,
                        missing.join(", ")
                    );
                }
            }
            None => bail!(
                "level 1 requires a subclass choice for {} (options: {})",
                row.name,
                p.subclass_options
                    .iter()
                    .map(|(_, n)| n.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }
    Ok(())
}

/// Which class entry gains each character level (levels 2..=total).
/// Default: contiguous blocks in entry order. `level_order` overrides
/// with an explicit per-level class name, enabling the interleaved
/// multiclass progressions real build guides use. Entry 0's level 1 is
/// the character's own level 1 (already granted); for every other
/// entry the FIRST mention in the sequence is where the class is
/// entered (no plan, no HP — PHB multiclass entry).
pub(crate) fn level_sequence(spec: &BuildSpec) -> anyhow::Result<Vec<usize>> {
    match &spec.progression.level_order {
        None => Ok((0..spec.classes.len())
            .flat_map(|p| {
                let n = spec.classes[p].levels - if p == 0 { 1 } else { 0 };
                std::iter::repeat(p).take(n.max(0) as usize)
            })
            .collect()),
        Some(names) => names
            .iter()
            .map(|n| {
                spec.classes
                    .iter()
                    .position(|c| c.class.eq_ignore_ascii_case(n))
                    .ok_or_else(|| {
                        anyhow!(
                            "level_order name {n:?} matches no classes entry ({})",
                            spec.classes
                                .iter()
                                .map(|c| c.class.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    })
            })
            .collect(),
    }
}

/// Run the whole build. `seed` makes `hp: "rolled"` reproducible.
pub fn execute_build(
    corpus: &Corpus,
    spec: &BuildSpec,
    seed: Option<u64>,
) -> anyhow::Result<Character> {
    let problems = super::validate::validate_spec(corpus, spec);
    if !problems.is_empty() {
        bail!(
            "build spec invalid ({} problem(s)):\n  - {}",
            problems.len(),
            problems.join("\n  - ")
        );
    }
    let mut c = build_character(corpus, &spec_to_draft(corpus, spec)?)?;
    let mut rng = seed.map(StdRng::seed_from_u64);
    apply_race_skills(corpus, &mut c, spec)?;
    apply_race_cantrips(corpus, &mut c, spec)?;
    apply_starting_feats(corpus, &mut c, spec)?;
    apply_named_features(corpus, &mut c, &spec.choices.features)?;
    apply_purchases(corpus, &mut c, spec)?;

    // Feats resolved up front so a bad feat name fails before mutation.
    let mut feat_for_level = std::collections::BTreeMap::new();
    for lc in &spec.progression.levels {
        if let Some(f) = &lc.feat {
            let row = find_row(&corpus.feats, "feat", f, |ft| &ft.index, |ft| &ft.name)?;
            feat_for_level.insert(lc.level, row.clone());
        }
    }

    let mut char_level: i64 = 1;
    // Resolve every class/subclass up front so a bad name fails before
    // any mutation.
    let mut resolved = Vec::new();
    for entry in &spec.classes {
        let row = find_row(
            &corpus.classes,
            "class",
            &entry.class,
            |cl| &cl.index,
            |cl| &cl.name,
        )?;
        let subclass = entry
            .subclass
            .as_deref()
            .map(|s| {
                find_row(
                    &corpus.subclasses,
                    "subclass",
                    s,
                    |sc| &sc.index,
                    |sc| &sc.name,
                )
            })
            .transpose()?;
        resolved.push((row, subclass));
    }
    // Race prerequisite on subclass rows (TCE bladesinging: "Elf or
    // Half-Elf") — the validator reports it; bail here too so a
    // hand-run execute never grants a gated subclass.
    if let Some(race_row) = corpus.race(&spec.race) {
        let subrace_row = spec
            .subrace
            .as_deref()
            .and_then(|want| corpus.subrace(want));
        let names: Vec<&str> = std::iter::once(race_row.name.as_str())
            .chain(std::iter::once(race_row.index.as_str()))
            .chain(
                subrace_row
                    .iter()
                    .flat_map(|s| [s.name.as_str(), s.index.as_str()]),
            )
            .collect();
        for (_, sub) in &resolved {
            if let Some(s) = sub
                && !crate::database::grants::race_gate_ok(&s.prerequisite, &names)
            {
                bail!(
                    "{} requires prerequisite {} (race is {})",
                    s.name,
                    s.prerequisite,
                    race_row.name
                );
            }
        }
    }
    // Which class entry gains each character level (levels 2..=total);
    // see `level_sequence`.
    let seq = level_sequence(spec)?;
    // Level-1 subclass prompt for the first class (Warlock's
    // Otherworldly Patron, Cleric's Divine Domain): build_character may
    // have set the subclass but did not grant its L1 features; entries
    // with pos > 0 resolve their own prompts at entry time below.
    resolve_l1_subclass(corpus, &mut c, 0, resolved[0].0, resolved[0].1)?;
    for &pos in &seq {
        let (row, subclass) = resolved[pos];
        if pos >= c.classes.classes.len() {
            // Entering a new class (GUI `m` flow): prereq gate, reduced
            // proficiency package, level-1 features — NO skills or
            // equipment (PHB multiclass entry, Wiki/03:87).
            // The gate reads EFFECTIVE scores: a half-elf cleric dip with
            // Wis 12 + the racial +1 meets the 13 prerequisite, and
            // reading raw base scores turned that into a false rejection.
            if !meets_multiclass_prerequisites(
                &c.effective_scores(),
                &row.index,
                row.multi_classing.as_ref(),
            ) {
                let need: Vec<String> = row
                    .multi_classing
                    .iter()
                    .flat_map(|mc| mc.prerequisites.iter())
                    .map(|p| format!("{} {}", p.ability_score.index, p.minimum_score))
                    .collect();
                bail!(
                    "{} multiclass prerequisites unmet (need {})",
                    row.name,
                    need.join(" or/and ")
                );
            }
            let mut class = Class::try_from_database(row);
            // Park at class level 0: the level-up below plans class
            // level 1, so the entry level grants its HP, level-1
            // features, and the subclass prompt through the normal
            // path (the PHB multiclass entry still consumes a
            // character level).
            class.set_level(0);
            c.classes.classes.push(class);
            if let Some(mc) = &row.multi_classing {
                c.gain_multiclass_proficiencies(mc);
            }
            // The entry itself consumes a character level (class level
            // 1 grants no ASI/feat — a spec entry here is a mistake).
            if let Some(lc) = spec
                .progression
                .levels
                .iter()
                .find(|l| l.level == char_level + 1)
                && (lc.feat.is_some() || !lc.asi.is_empty())
            {
                bail!(
                    "spec gives feat/asi at level {} but that is where {} is \
                     entered (class level 1 grants no ASI/feat)",
                    char_level + 1,
                    row.name
                );
            }
        }
        if c.classes.classes[pos].get_level() >= spec.classes[pos].levels {
            bail!(
                "level sequence over-levels {} past its entry's {} level(s)",
                row.name,
                spec.classes[pos].levels
            );
        }
        // One level-up for this class entry.
        {
            let con_mod = c.ability_modifier_for(Score::Con);
            // Mirror the GUI's plan_for: the sheet's current subclass
            // (empty until the archetype level prompts) drives whether
            // the plan offers subclass options.
            let plan = plan_level_up(
                corpus,
                &c.classes.classes[pos].class,
                c.classes.classes[pos].get_level(),
                Some(c.classes.classes[pos].subclass.as_str()),
                con_mod,
            )
            .ok_or_else(|| {
                anyhow!(
                    "no Levels row for {} level {}",
                    row.index,
                    c.classes.classes[pos].get_level() + 1
                )
            })?;
            char_level += 1;

            // Subclass: the plan prompts exactly at the class's
            // archetype level.
            let sub_pick = if plan.subclass_options.is_empty() {
                None
            } else {
                match subclass {
                    Some(s) => {
                        if !plan.subclass_options.iter().any(|(i, _)| i == &s.index) {
                            bail!(
                                "{} is not a subclass option for {} at level {} (options: {})",
                                s.name,
                                row.name,
                                plan.new_level,
                                plan.subclass_options
                                    .iter()
                                    .map(|(_, n)| n.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            );
                        }
                        Some((s.index.as_str(), s.name.as_str()))
                    }
                    None => bail!(
                        "level {} requires a subclass choice for {} (options: {})",
                        plan.new_level,
                        row.name,
                        plan.subclass_options
                            .iter()
                            .map(|(_, n)| n.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }
            };

            // ASI levels: the spec MUST state feat-or-asi (mirrors the
            // GUI's chained level-up → feat picker gate).
            let mut asi: Vec<(Score, i64)> = Vec::new();
            let feat = feat_for_level.get(&char_level);
            if plan.asi_points > 0 {
                let Some(lc) = spec
                    .progression
                    .levels
                    .iter()
                    .find(|l| l.level == char_level)
                else {
                    bail!(
                        "level {} grants an ASI — the spec must give feat or asi for it",
                        char_level
                    );
                };
                for (k, v) in &lc.asi {
                    let score = Score::ALL_STR
                        .iter()
                        .position(|s| s == k)
                        .map(|i| Score::ALL[i])
                        .ok_or_else(|| anyhow!("asi key {k:?} is not str..cha"))?;
                    asi.push((score, *v));
                }
                if asi.is_empty() && lc.feat.is_none() {
                    bail!(
                        "level {} grants an ASI but the spec allocates neither asi nor feat (features-only entries don't cover it)",
                        char_level
                    );
                }
            } else if spec
                .progression
                .levels
                .iter()
                .any(|l| l.level == char_level && l.features.is_empty())
            {
                bail!(
                    "spec gives a progression entry for level {} but {} level {} grants no ASI/feat",
                    char_level,
                    row.name,
                    plan.new_level
                );
            }

            let hp_gain = match spec.progression.hp {
                super::HpMode::Fixed => plan.hp_fixed,
                super::HpMode::Rolled => {
                    let raw = match &mut rng {
                        Some(r) => r.random_range(1..=plan.hit_die_max),
                        None => rand::rng().random_range(1..=plan.hit_die_max),
                    };
                    (raw + (plan.hp_fixed - (plan.hit_die_max / 2 + 1))).max(1)
                }
            };

            if !c.apply_level_up(pos, &plan, hp_gain, &asi, sub_pick) {
                bail!("apply_level_up failed for {} at class slot {pos}", row.name);
            }
            // Racial trait spell prereqs are CHARACTER levels (infernal
            // legacy at 3/5, drow magic at 3/5): re-run the trait grant
            // pass so newly-opened grants land at the right level.
            super::refresh_racial_trait_grants(corpus, &mut c);
            // A chosen companion (TCE primal companion) resolves from
            // choices.companions into a concrete grant first, so the
            // refresh pass below sees a plain `Companion` effect.
            super::resolve_companion_choices(corpus, &mut c, spec)?;
            // Feature-granted spell entries (Pact of the Chain's "you
            // learn the find familiar spell"): every feature the sheet
            // holds contributes its grants, and an entry whose feature is
            // gone is pruned.
            super::refresh_feature_spell_grants(corpus, &mut c);
            // Owner-linked companions (drake companion, steel defender)
            // land with the feature that grants them and go away without
            // it. An unresolvable definition is a pack bug: name it.
            let missing = super::refresh_companions(corpus, &mut c);
            if !missing.is_empty() {
                bail!(
                    "features grant companion(s) {} but the corpus has no definition row for them",
                    missing.join(", ")
                );
            }
            // Named feature picks at this level (invocations, pact boon,
            // Metamagic): the class Levels row grants the generic parent;
            // these name the specific options. `replace_features` drops a
            // grant first (warlock invocation retraining).
            if let Some(lc) = spec
                .progression
                .levels
                .iter()
                .find(|l| l.level == char_level)
                && !(lc.features.is_empty() && lc.replace_features.is_empty())
            {
                for want in &lc.replace_features {
                    let row =
                        find_row(&corpus.features, "feature", want, |f| &f.index, |f| &f.name)?;
                    if !c.remove_grant(&row.name) {
                        bail!(
                            "replace_features at level {}: {} is not a grant on the sheet \
                             (a retrain must drop something already taken)",
                            char_level,
                            row.name
                        );
                    }
                }
                apply_named_features(corpus, &mut c, &lc.features)?;
            }
            // Subclass features land at EVERY level once chosen (the GUI
            // level-up flow calls grant_subclass_features after each
            // apply_level_up, not just at the archetype pick).
            let sub_now: Option<String> = match sub_pick {
                Some((i, _)) => Some(i.to_string()),
                None => {
                    let s = c.classes.classes[pos].subclass.clone();
                    (!s.is_empty()).then_some(s)
                }
            };
            if let Some(i) = sub_now.as_deref() {
                c.grant_subclass_features(pos, corpus, &plan.class_index, i, plan.new_level);
                if let Err(missing) = c.grant_subclass_spells(corpus, i, plan.new_level) {
                    bail!(
                        "{} expanded spell(s) missing from the corpus: {}",
                        i,
                        missing.join(", ")
                    );
                }
            }
            if let Some(f) = feat {
                if c.has_grant(&f.name) {
                    bail!("feat {} already granted", f.name);
                }
                c.add_feat(Feat::try_from_database(f.clone()));
                c.tag_level_feat(pos, plan.new_level, &f.name);
            }
        }
    }

    // Expertise and feat skill-proficiency picks land AFTER leveling so
    // every proficiency source (class, background, race, feats) is on
    // the sheet; the effects are read at query time, so grant order
    // does not matter — the validation does.
    // One more feature-spell pass: a named pick at the build's last
    // level (Pact Boon at warlock 3 in a level-3 spec) lands after the
    // loop's last refresh, and the pass is idempotent.
    super::refresh_feature_spell_grants(corpus, &mut c);
    apply_skill_choices(&mut c, spec)?;
    grant_spell_gains(corpus, &mut c, spec)?;
    apply_special_spells(corpus, &mut c, spec)?;
    apply_spell_replacements(corpus, &mut c, spec)?;
    apply_languages(corpus, &mut c, spec)?;
    c.sync_proficiency_bonus();
    c.sync_spell_slots();
    // HealthBonusPerLevel grants (Tough: +2 HP per character level,
    // retroactive on acquisition). The class-row
    // `health_bonus_per_level` path only covers homebrew classes;
    // feat/trait effects land here.
    c.sync_health_bonuses();
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;
    use crate::feature::{Effect, Feature};
    use std::sync::Arc;

    #[test]
    fn subclass_features_land_at_their_own_levels() {
        // Champion's Improved Critical (15) and Remarkable Athlete (18)
        // live on SUBCLASS Levels rows, not the pick level — the
        // executor must apply them at every level-up (found via the
        // tabletopbuilds Battle Master build).
        let corpus = test_corpus();
        let spec = spec(
            r#"{
                "name": "Crit",
                "race": "human",
                "background": "acolyte",
                "classes": [{"class": "fighter", "levels": 15, "subclass": "champion"}],
                "scores": {"str": 15, "dex": 12, "con": 14, "int": 8, "wis": 12, "cha": 8},
                "choices": {"skills": ["athletics", "perception"],
                            "equipment": ["chain-mail", "longsword", "crossbow-light", "dungeoneers-pack", "emblem"]},
                "progression": {"hp": "fixed", "levels": [
                    {"level": 4, "asi": {"str": 2}},
                    {"level": 6, "asi": {"str": 2}},
                    {"level": 8, "asi": {"con": 2}},
                    {"level": 12, "asi": {"con": 1, "dex": 1}},
                    {"level": 14, "asi": {"dex": 2}}
                ]}
            }"#,
        );
        let c = execute_build(&corpus, &spec, None).expect("champion 15 builds");
        assert!(
            c.has_grant("Improved Critical"),
            "features: {:?}",
            c.features.inner.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
    }

    #[test]
    fn interleaved_level_order_places_asis_at_class_table_levels() {
        // level_order lets a dip land mid-build (Cleric 19 / Sorcerer 1
        // at character level 4, the twilight-cleric shape). ASIs must
        // land where the CLERIC table says (C4 at char 5, C8 at 9,
        // C12 at 13, C16 at 17, C19 at 20) — not at block-order levels.
        let corpus = test_corpus();
        let order = r#"["cleric","cleric","sorcerer","cleric","cleric","cleric","cleric",
            "cleric","cleric","cleric","cleric","cleric","cleric","cleric","cleric",
            "cleric","cleric","cleric","cleric"]"#;
        let levels = r#"[
            {"level": 5, "asi": {"wis": 2}},
            {"level": 9, "asi": {"wis": 2}},
            {"level": 13, "asi": {"con": 2}},
            {"level": 17, "asi": {"con": 1, "cha": 1}},
            {"level": 20, "asi": {"cha": 2}}
        ]"#;
        let base = r#"{
            "name": "Dip",
            "race": "human",
            "background": "acolyte",
            "classes": [
                {"class": "cleric", "levels": 19, "subclass": "life"},
                {"class": "sorcerer", "levels": 1, "subclass": "draconic"}
            ],
            "scores": {"str": 8, "dex": 10, "con": 14, "int": 8, "wis": 15, "cha": 13},
            "choices": {"skills": ["medicine", "religion"],
                        "equipment": ["mace", "scale mail", "crossbow-light",
                                      "priests-pack", "emblem",
                                      "amulet"]},
            "spells": {"cantrips": ["sacred flame", "spare the dying", "thaumaturgy",
                                    "guidance", "resistance",
                                    "fire bolt", "mage hand", "minor illusion",
                                    "ray of frost"],
                       "known": ["shield", "magic missile"]},
            "progression": {"hp": "fixed", "levels": LEVELS, "level_order": ORDER}
        }"#;
        let mk = |levels: &str, order: &str| {
            spec(&base.replace("LEVELS", levels).replace("ORDER", order))
        };
        assert!(mk(levels, order).progression.level_order.is_some());
        let c = execute_build(&corpus, &mk(levels, order), None)
            .expect("cleric 19 / sorcerer 1 interleaved builds");
        assert_eq!(c.classes.classes.len(), 2);
        assert_eq!(c.classes.classes[1].get_level(), 1);
        assert_eq!(c.classes.classes[1].subclass, "draconic");
        assert_eq!(c.classes.classes[0].get_level(), 19);

        // Block order would put C4's ASI at char 4; with the dip at L4
        // an ASI spec'd at 4 is wrong — the engine must reject the spec
        // because char 5 (C4) then has no stated ASI.
        let shifted = r#"[
            {"level": 4, "asi": {"wis": 2}},
            {"level": 9, "asi": {"wis": 2}},
            {"level": 13, "asi": {"con": 2}},
            {"level": 17, "asi": {"con": 1, "cha": 1}},
            {"level": 20, "asi": {"cha": 2}}
        ]"#;
        let err = execute_build(&corpus, &mk(shifted, order), None)
            .expect_err("ASI at char 4 is the wrong level for this order");
        assert!(
            err.to_string().contains("level 5 grants an ASI"),
            "error was: {err}"
        );
    }

    fn test_corpus() -> Arc<Corpus> {
        use crate::database::reference::Edition;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
    }

    const EVOKER: &str = r#"{
        "name": "Elaria",
        "race": "elf",
        "subrace": "high-elf",
        "background": "acolyte",
        "classes": [{"class": "wizard", "levels": 5, "subclass": "evocation"}],
        "scores": {"str": 8, "dex": 14, "con": 12, "int": 16, "wis": 13, "cha": 10},
        "choices": {
            "skills": ["arcana", "history"],
            "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
        },
        "spells": {
            "cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
            "known": ["magic-missile", "shield", "detect-magic", "burning-hands",
                      "charm-person", "feather-fall", "identify", "mirror-image",
                      "misty-step", "ray-of-enfeeblement", "web", "fireball",
                      "fly", "counterspell"]
        },
        "progression": {"hp": "fixed", "levels": [{"level": 4, "feat": "grappler"}]}
    }"#;

    fn spec(json: &str) -> BuildSpec {
        serde_json::from_str(json).expect("spec parses")
    }

    #[test]
    fn multi_word_skill_picks_match_their_prompt() {
        // A skill pick written as the human name ("sleight of hand")
        // rather than the row index ("sleight-of-hand") matched nothing:
        // stripping `skill-` leaves hyphens, so the comparison failed and
        // the error blamed the class ("matches no Bard proficiency
        // option"). Found building the vault's "Build Ideas" face build.
        let corpus = test_corpus();
        let spec = spec(
            r#"{
                "name": "Face",
                "race": "half-elf",
                "background": "acolyte",
                "classes": [{"class": "bard", "levels": 3, "subclass": "lore"}],
                "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 12, "cha": 15},
                "choices": {"ability_bonuses": ["dex", "con"],
                            "skills": ["sleight of hand", "intimidation",
                                       "deception", "persuasion", "performance"],
                            "equipment": ["rapier", "diplomats-pack", "lute", "emblem"],
                            "tools": ["lute", "lyre", "viol"]},
                "spells": {"cantrips": ["vicious mockery", "minor illusion"],
                           "known": ["healing word", "sleep", "charm person",
                                     "detect magic", "thunderwave", "calm emotions"]},
                "progression": {"hp": "fixed", "levels": []}
            }"#,
        );
        let c = execute_build(&corpus, &spec, None).expect("half-elf glamour bard builds");
        use crate::sheet::skills::Skill;
        for want in [
            Skill::SleightOfHand,
            Skill::Intimidation,
            Skill::Performance,
        ] {
            assert!(
                c.skills.proficiencies.contains(want),
                "{want:?} missing from {:?}",
                c.skills.proficiencies
            );
        }
    }

    #[test]
    fn multiclass_prereqs_count_the_racial_layer() {
        // The PHB gate is on the score you actually have. A half-elf with
        // Wis 12 plus the racial +1 clears the cleric's Wis 13; reading
        // raw base scores rejected the dip outright (found building the
        // vault's "Build Ideas" Eloquence/Peace face build).
        let corpus = test_corpus();
        let spec = spec(
            r#"{
                "name": "EloquencePeace",
                "race": "half-elf",
                "background": "acolyte",
                "classes": [
                    {"class": "bard", "levels": 4, "subclass": "lore"},
                    {"class": "cleric", "levels": 1, "subclass": "life"}
                ],
                "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 12, "cha": 15},
                "choices": {"ability_bonuses": ["wis", "con"],
                            "skills": ["sleight of hand", "intimidation",
                                       "deception", "persuasion", "insight"],
                            "equipment": ["rapier", "diplomats-pack", "lute", "emblem"],
                            "tools": ["lute", "lyre", "viol"]},
                "spells": {"cantrips": ["vicious mockery", "minor illusion", "guidance",
                                        "thaumaturgy", "sacred flame", "spare the dying"],
                           "known": ["healing word", "sleep", "charm person", "detect magic",
                                     "thunderwave", "bane", "suggestion"]},
                "progression": {"hp": "fixed",
                                "level_order": ["bard", "bard", "bard", "cleric"],
                                "levels": [{"level": 4, "asi": {"cha": 2}}]}
            }"#,
        );
        let c = execute_build(&corpus, &spec, None).expect("bard 4 / cleric 1 builds");
        assert_eq!(c.classes.classes.len(), 2, "both class entries landed");
        assert_eq!(c.ability_modifier_for(crate::Score::Wis), 1);
    }

    #[test]
    fn evoker_wizard_level_five_builds_end_to_end() {
        let c = execute_build(&test_corpus(), &spec(EVOKER), None).expect("builds");
        assert_eq!(c.name, "Elaria");
        assert_eq!(c.classes.classes[0].get_level(), 5);
        assert_eq!(c.classes.classes[0].subclass, "evocation");
        // HP: 6+2 at L1, then fixed 3+1+2 per level.
        assert_eq!(c.health.max, 27, "hp {}", c.health.max); // CON 12 => +1
        assert_eq!(c.skills.proficiency_bonus, 3);
        // Level-5 full-caster slots: 4/3/2, no 4th+.
        assert!(c.meters.meters.contains_key("spell_slot_3"));
        assert!(!c.meters.meters.contains_key("spell_slot_4"));
        // Subclass features landed.
        assert!(
            c.has_grant("Sculpt Spells"),
            "grants: {:?}",
            c.features.inner.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        // Feat at 4 (SRD feats table only carries Grappler — the one
        // feat the 2014 SRD corpus actually has).
        assert!(c.has_grant("Grappler"));
        // Provenance: one ledger entry per level entered.
        assert_eq!(c.level_grants.len(), 4);
        assert!(
            c.level_grants
                .iter()
                .any(|g| g.level == 4 && g.feat.as_deref() == Some("Grappler"))
        );
        // Spells: 4 cantrips + 14 known.
        assert_eq!(
            c.spells.spells.len(),
            18,
            "spells: {:?}",
            c.spells.spells.keys()
        );
        assert!(
            !c.spells.spells["Fireball"].prepared,
            "wizard spellbook entries stay unprepared"
        );
        // Race languages landed on the sheet.
        assert!(c.languages.languages.contains(&Language::Elvish));
    }

    #[test]
    fn armor_and_shield_from_starting_equipment_drive_ac() {
        let paladin = spec(
            r#"{
                "name": "Sir Dexless",
                "race": "human",
                "background": "acolyte",
                "classes": [{"class": "paladin", "levels": 1}],
                "scores": {"str": 16, "dex": 8, "con": 14, "int": 8, "wis": 10, "cha": 16},
                "choices": {
                    "skills": ["athletics", "persuasion"],
                    "equipment": ["longsword", "shield", "javelin", "explorers-pack", "emblem", "amulet"]
                },
                "progression": {"hp": "fixed"}
            }"#,
        );
        let mut c = execute_build(&test_corpus(), &paladin, None).expect("builds");
        // Chain mail (fixed package) + shield arrive WORN: 16 + 2, and
        // heavy armor ignores the Dex 8 (-1) modifier entirely.
        assert_eq!(c.armor_class_total(), 18, "ac {}", c.armor_class_total());
        // Unequipping the shield revokes its flat +2.
        c.unequip("Shield");
        assert_eq!(c.armor_class_total(), 16);
    }

    #[test]
    fn purchases_equip_bought_armor_and_drive_ac() {
        // Build-guide shopping: leather armor bought at creation
        // arrives equipped and drives AC; gold is NOT charged (the
        // guide's list is bought over the leveling journey).
        let s = spec(
            r#"{
                "name": "Buyer",
                "race": "human",
                "background": "acolyte",
                "classes": [{"class": "wizard", "levels": 1}],
                "scores": {"str": 8, "dex": 14, "con": 14, "int": 16, "wis": 10, "cha": 8},
                "choices": {
                    "skills": ["arcana", "history"],
                    "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"],
                    "purchases": ["leather-armor", "shield"]
                },
                "spells": {
                    "cantrips": ["fire-bolt", "light", "mage-hand"],
                    "known": ["magic-missile", "shield", "detect-magic",
                              "burning-hands", "charm-person", "feather-fall"]
                },
                "progression": {"hp": "fixed"}
            }"#,
        );
        let c = execute_build(&test_corpus(), &s, None).expect("builds");
        assert_eq!(c.purse.gp, 15, "purse {}", c.purse.display());
        // Leather (11) + Dex 2 + shield 2; the bought armor wins over
        // the unarmored default.
        assert_eq!(c.armor_class_total(), 15, "ac {}", c.armor_class_total());
        // A bad purchase name is a hard error naming the option.
        let mut bad = s.clone();
        bad.choices.purchases.push("mithral-plate".to_string());
        let err =
            execute_build(&test_corpus(), &bad, None).expect_err("unknown purchase must fail");
        assert!(err.to_string().contains("mithral-plate"), "{err}");
    }

    #[test]
    fn medium_armor_negative_dex_still_applies() {
        // The cap-0 heavy rule must NOT leak into medium armor: hide
        // (12, cap 2) with Dex 8 is 11, not 12.
        let mut c = Character::default();
        c.ability_scores.get_mut(&Score::Dex).base = 8;
        c.inventory.0.insert(
            "Hide Armor".to_string(),
            Item {
                name: "Hide Armor".to_string(),
                equipped: true,
                feature: Some(Feature {
                    name: "Armor Class: Hide Armor".to_string(),
                    effects: vec![Effect::ArmorClassBase {
                        base: 12,
                        dex_cap: Some(2),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert_eq!(c.armor_class_total(), 11, "ac {}", c.armor_class_total());
    }

    #[test]
    fn missing_asi_choice_is_a_hard_error() {
        let mut s = spec(EVOKER);
        s.progression.levels.clear();
        let e = execute_build(&test_corpus(), &s, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("grants an ASI"), "{e}");
    }

    #[test]
    fn unknown_feat_names_the_table() {
        let mut s = spec(EVOKER);
        s.progression.levels[0].feat = Some("skulker".into());
        let e = execute_build(&test_corpus(), &s, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("no feat matching"), "{e}");
    }

    #[test]
    fn spell_counts_are_validated_against_the_levels_rows() {
        let mut s = spec(EVOKER);
        s.spells.known.pop();
        let e = execute_build(&test_corpus(), &s, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("expect 14"), "{e}");
    }

    #[test]
    fn background_language_slots_must_be_filled() {
        // Acolyte grants two extra languages on top of the race slot;
        // a spec that underfills is a hard error naming every slot.
        let mut s = spec(
            r#"{
            "name": "Borri",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "fighter", "levels": 1}],
            "scores": {"str": 16, "dex": 14, "con": 14, "int": 10, "wis": 12, "cha": 10},
            "choices": {
                "skills": ["athletics", "intimidation"],
                "languages": ["draconic"],
                "equipment": ["chain-mail", "longsword", "handaxe", "explorers-pack", "emblem"]
            },
            "progression": {"hp": "fixed"}
        }"#,
        );
        let _ = &mut s;
        let e = execute_build(&test_corpus(), &s, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("language slots total 3"), "{e}");
        assert!(e.contains("background Acolyte: 2"), "{e}");
    }

    #[test]
    fn champion_fighter_with_feat_and_human_language_choice() {
        let s = spec(
            r#"{
            "name": "Borri",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "fighter", "levels": 4, "subclass": "champion"}],
            "scores": {"str": 16, "dex": 14, "con": 14, "int": 10, "wis": 12, "cha": 10},
            "choices": {
                "skills": ["athletics", "intimidation"],
                "languages": ["draconic", "thieves' cant", "undercommon"],
                "equipment": ["chain-mail", "longsword", "handaxe", "explorers-pack", "emblem"]
            },
            "progression": {"hp": "fixed", "levels": [{"level": 4, "feat": "grappler"}]}
        }"#,
        );
        let c = execute_build(&test_corpus(), &s, None).expect("builds");
        assert_eq!(c.health.max, 36, "hp {}", c.health.max); // 10+2 then 5+1+2 x3
        assert_eq!(c.classes.classes[0].subclass, "champion");
        assert!(c.has_grant("Action Surge (1 use)"));
        assert!(
            c.meters.meters.contains_key("Action Surge (1 use)"),
            "charge meter attached: {:?}",
            c.meters.meters.keys()
        );
        assert!(c.has_grant("Grappler"));
        assert_eq!(c.level_grants.len(), 3);
        assert!(c.languages.languages.contains(&Language::Draconic));
        // Acolyte's two extra slots land alongside the race pick.
        assert!(c.languages.languages.contains(&Language::ThievesCant));
        assert!(c.languages.languages.contains(&Language::Undercommon));
        assert!(c.proficiencies.armor.bits() != 0, "fighter armor profs");
    }

    #[test]
    fn multiclass_fighter_wizard_enters_with_reduced_package() {
        let s = spec(
            r#"{
            "name": "Warden",
            "race": "human",
            "background": "acolyte",
            "classes": [
                {"class": "fighter", "levels": 2},
                {"class": "wizard", "levels": 2, "subclass": "evocation"}
            ],
            "scores": {"str": 14, "dex": 12, "con": 14, "int": 15, "wis": 12, "cha": 8},
            "choices": {
                "skills": ["athletics", "perception"],
                "equipment": ["chain-mail", "longsword", "handaxe", "explorers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["fire-bolt", "light", "mage-hand"],
                "known": ["magic-missile", "shield", "detect-magic", "burning-hands",
                          "charm-person", "feather-fall", "identify", "mirror-image"]
            },
            "progression": {"hp": "fixed"}
        }"#,
        );
        let c = execute_build(&test_corpus(), &s, None).expect("builds");
        assert_eq!(c.classes.classes.len(), 2);
        assert_eq!(c.classes.classes[1].get_level(), 2);
        // Caster level 2 slots from the multiclass table.
        assert!(c.meters.meters.contains_key("spell_slot_1"));
        // Caster level 2 (wizard 2): still only 1st-level slots.
        assert!(!c.meters.meters.contains_key("spell_slot_2"));
        // All 8 wizard spells landed (the second class's level-1 picks
        // are granted by the executor, not build_character).
        assert_eq!(
            c.spells.spells.len(),
            11,
            "spells: {:?}",
            c.spells.spells.keys()
        );
        // f2 + wizard entry (class L1, parked-then-levelled) + w2.
        assert_eq!(c.level_grants.len(), 3);
    }

    #[test]
    fn a_starting_feats_score_bonus_reaches_effective_scores() {
        // BUGS.md A (2026-12-12): a level-1 feat from a non-level source
        // (the variant-human bonus feat) carries a typed
        // AbilityScoreBonus; it must fold into the sheet's scores.
        // Gerad's Telekinetic (+1 CHA) read 19 where the PHB says 20.
        let mut corpus = Corpus::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            crate::database::reference::Edition::Y2014,
        )
        .expect("vendored corpus loads");
        let mut feat = corpus
            .feats
            .iter()
            .find(|f| f.index == "grappler")
            .expect("grappler")
            .clone();
        feat.index = "telekinetic-probe".into();
        feat.name = "Telekinetic Probe".into();
        feat.effects.push(crate::feature::Effect::AbilityScoreBonus(
            crate::sheet::feature::AbilityScoreBonus {
                score: Score::Cha,
                bonus: 1,
            },
        ));
        corpus.feats.push(feat);
        corpus.build_indexes();
        let s = spec(
            r#"{
            "name": "Folded",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "wizard", "levels": 1}],
            "scores": {"str": 8, "dex": 14, "con": 14, "int": 15, "wis": 10, "cha": 15},
            "choices": {
                "skills": ["arcana", "history"],
                "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["fire-bolt", "light", "mage-hand"],
                "known": ["shield", "magic-missile", "detect-magic", "identify", "expeditious-retreat", "feather-fall"]
            },
            "feats": ["telekinetic-probe"],
            "progression": {"hp": "fixed", "levels": []}
        }"#,
        );
        let c = execute_build(&Arc::new(corpus), &s, None).expect("builds");
        // 15 written + 1 human racial + 1 starting feat.
        assert_eq!(
            c.effective_scores().get(&Score::Cha).get(),
            17,
            "the starting feat's +1 CHA folds into the score"
        );
        assert_eq!(c.ability_modifier_for(Score::Cha), 3, "and its modifier");
    }

    #[test]
    fn replacements_refuse_subclasses_without_a_modeled_rule() {
        // The Fiend's expanded table is real (SRD), but its "swap a
        // table spell when you gain a level" prose has no grant entry —
        // the executor must refuse rather than invent a legality rule.
        let s = spec(
            r#"{
            "name": "Refuser",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "warlock", "levels": 2, "subclass": "fiend"}],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {
                "skills": ["arcana", "deception"],
                "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["eldritch-blast", "minor-illusion"],
                "known": ["charm-person", "unseen-servant", "expeditious-retreat"],
                "replacements": [{"from": "burning-hands", "to": "command"}]
            },
            "progression": {"hp": "fixed", "levels": [{"level": 2, "features": ["eldritch invocation: agonizing blast"]}]}
        }"#,
        );
        let e = execute_build(&test_corpus(), &s, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("no modeled replacement rule"), "{e}");
    }

    #[test]
    fn modeled_replacement_swaps_and_survives_the_round_trip() {
        // A Clockwork-Soul-shaped subclass: clone the Fiend's real
        // expanded table onto a name the grants table models, so the
        // positive swap path (validate -> apply -> record -> reconstruct)
        // runs end to end without shipping homebrew in the SRD pack.
        let mut corpus = Corpus::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            crate::database::reference::Edition::Y2014,
        )
        .expect("vendored corpus loads");
        let mut sub = corpus
            .subclasses
            .iter()
            .find(|x| x.index == "fiend")
            .expect("fiend")
            .clone();
        sub.index = "clockwork-soul".into();
        sub.name = "Clockwork Soul".into();
        corpus.subclasses.push(sub);
        if let Some(warlock) = corpus.classes.iter_mut().find(|x| x.index == "warlock") {
            warlock
                .subclasses
                .push(crate::database::reference::Reference {
                    index: "clockwork-soul".into(),
                    name: "Clockwork Soul".into(),
                    url: String::new(),
                });
        }
        // The subclass prompt reads Levels rows: clone the Fiend's rows
        // under the new subclass key so the option resolves at level 1.
        let fiend_rows: Vec<_> = corpus
            .levels
            .iter()
            .filter(|l| l.subclass.as_ref().is_some_and(|r| r.index == "fiend"))
            .cloned()
            .collect();
        for mut row in fiend_rows {
            if let Some(r) = row.subclass.as_mut() {
                r.index = "clockwork-soul".into();
                r.name = "Clockwork Soul".into();
            }
            corpus.levels.push(row);
        }
        corpus.build_indexes();
        let corpus = Arc::new(corpus);
        let s = spec(
            r#"{
            "name": "Gearheart",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "warlock", "levels": 2, "subclass": "clockwork-soul"}],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {
                "skills": ["arcana", "deception"],
                "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["eldritch-blast", "minor-illusion"],
                "known": ["charm-person", "hellish-rebuke", "unseen-servant"],
                "replacements": [{"from": "burning-hands", "to": "expeditious-retreat"}]
            },
            "progression": {"hp": "fixed", "levels": [{"level": 2, "features": ["eldritch invocation: agonizing blast"]}]}
        }"#,
        );
        let c = execute_build(&corpus, &s, None).expect("builds");
        let names = c.spells.spells.keys().cloned().collect::<Vec<_>>();
        assert!(
            c.spells.spells.contains_key("Expeditious Retreat"),
            "replacement learned: {names:?}"
        );
        assert!(
            !c.spells.spells.contains_key("Burning Hands"),
            "table spell swapped out: {names:?}"
        );
        assert_eq!(
            c.expanded_swaps,
            vec![crate::sheet::ExpandedSwap {
                from: "Burning Hands".into(),
                to: "expeditious-retreat".into(),
            }],
            "the swap is recorded on the sheet"
        );
        // Reconstruction carries the swap back into the spec, and the
        // replacement spell is NOT double-counted as a known pick.
        let rec = spec_from_sheet(&corpus, &c).expect("reconstructs");
        assert_eq!(rec.spells.replacements.len(), 1);
        assert_eq!(rec.spells.replacements[0].to, "expeditious-retreat");
        assert!(
            !rec.spells
                .known
                .iter()
                .any(|k| k.eq_ignore_ascii_case("expeditious-retreat")
                    || k.eq_ignore_ascii_case("expeditious retreat")),
            "known: {:?}",
            rec.spells.known
        );
        let sheet2 = execute_build(&corpus, &rec, Some(7)).expect("rebuilds");
        let d = crate::sheet::diff::diff_characters(&c, &sheet2);
        assert!(d.is_empty(), "rebuild matches: {d:?}");
    }

    #[test]
    fn subclass_race_prerequisite_is_enforced() {
        // TCE bladesinging: "Prerequisite: Elf or Half-Elf". The gate
        // rides the subclass row's `prerequisite` field; a non-matching
        // race must fail validation AND execution.
        let mut corpus = Corpus::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            crate::database::reference::Edition::Y2014,
        )
        .expect("vendored corpus loads");
        if let Some(ev) = corpus
            .subclasses
            .iter_mut()
            .find(|s| s.index == "evocation")
        {
            ev.prerequisite = "Dwarf or Gnome".into();
        }
        let corpus = std::sync::Arc::new(corpus);
        let problems = crate::build::validate::validate_spec(&corpus, &spec(EVOKER));
        assert!(
            problems
                .iter()
                .any(|p| p.contains("Evocation requires prerequisite Dwarf or Gnome")),
            "problems: {problems:?}"
        );
        let err = execute_build(&corpus, &spec(EVOKER), None).unwrap_err();
        assert!(
            err.to_string().contains("requires prerequisite"),
            "executor also refuses: {err}"
        );
    }

    #[test]
    fn spec_from_sheet_unwinds_asi_bumps_from_score_bases() {
        // The sheet's base carries the ASI bumps apply_level_up wrote
        // onto it; the spec's scores are pre-ASI. Reconstructing the raw
        // sheet base double-counts every ASI and the cap fires on
        // rebuild (live bug 2026-12-11: Aldric's CHA 19 -> "reaches 22
        // at level 4").
        let corpus = test_corpus();
        let s = spec(
            r#"{
            "name": "Scorecheck",
            "race": "elf",
            "subrace": "high-elf",
            "background": "acolyte",
            "classes": [{"class": "wizard", "levels": 5, "subclass": "evocation"}],
            "scores": {"str": 8, "dex": 14, "con": 12, "int": 14, "wis": 13, "cha": 10},
            "choices": {
                "skills": ["arcana", "history"],
                "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
                "known": ["magic-missile", "shield", "detect-magic", "burning-hands",
                          "charm-person", "feather-fall", "identify", "mirror-image",
                          "misty-step", "ray-of-enfeeblement", "web", "fireball",
                          "fly", "counterspell"]
            },
            "progression": {"hp": "fixed", "levels": [
                {"level": 4, "asi": {"int": 2}}
            ]}
        }"#,
        );
        let c = execute_build(&corpus, &s, None).expect("builds");
        // Sheet base = spec + ASI +2 int (racial +2 dex rides the race
        // row's modifiers, NOT the base).
        assert_eq!(c.ability_scores.dex.base, 14);
        assert_eq!(c.ability_scores.int.base, 16);
        let rec = spec_from_sheet(&corpus, &c).expect("reconstructs");
        assert_eq!(rec.scores["dex"], 14, "dex untouched");
        assert_eq!(rec.scores["int"], 14, "ASI +2 subtracted");
        let sheet2 = execute_build(&corpus, &rec, Some(7)).expect("rebuilds");
        for score in Score::ALL {
            assert_eq!(
                c.ability_modifier_for(score),
                sheet2.ability_modifier_for(score),
                "{score:?} modifier matches after rebuild"
            );
        }
    }

    #[test]
    fn expanded_table_spells_are_eligible_known_picks() {
        // XGE p.74: an expanded list's spells "count as warlock spells
        // for you". Command is on the Fiend table but NOT the SRD
        // warlock list — it must still be a legal known pick.
        let s = spec(
            r#"{
            "name": "Tablepick",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "warlock", "levels": 2, "subclass": "fiend"}],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {
                "skills": ["arcana", "deception"],
                "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["eldritch-blast", "minor-illusion"],
                "known": ["charm-person", "command", "unseen-servant"]
            },
            "progression": {"hp": "fixed", "levels": [{"level": 2, "features": ["eldritch invocation: agonizing blast"]}]}
        }"#,
        );
        let c = execute_build(&test_corpus(), &s, None).expect("builds");
        assert!(
            c.spells.spells.contains_key("Command"),
            "{:?}",
            c.spells.spells.keys()
        );
    }

    #[test]
    fn arcanum_from_expanded_table_builds() {
        // Genie's wish at 9th is the poster case (TCE), and no SRD
        // expanded table carries a 6th+ spell — so clone the Fiend's
        // rows under a Genie-shaped subclass whose table grants wish,
        // exactly like the clockwork-soul clone test above.
        let mut corpus = Corpus::load(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            crate::database::reference::Edition::Y2014,
        )
        .expect("vendored corpus loads");
        let mut sub = corpus
            .subclasses
            .iter()
            .find(|x| x.index == "fiend")
            .expect("fiend")
            .clone();
        sub.index = "the-genie".into();
        sub.name = "The Genie".into();
        sub.spells = vec![crate::database::subclass::DatabaseSubclassSpell {
            prerequisites: vec![
                crate::database::subclass::DatabaseSubclassSpellPrerequisite {
                    index: "warlock-9".into(),
                    prereq_type: "level".into(),
                    name: "Warlock 9".into(),
                    url: String::new(),
                },
            ],
            spell: crate::database::reference::Reference {
                index: "wish".into(),
                name: "Wish".into(),
                url: String::new(),
            },
        }];
        corpus.subclasses.push(sub);
        if let Some(warlock) = corpus.classes.iter_mut().find(|x| x.index == "warlock") {
            warlock
                .subclasses
                .push(crate::database::reference::Reference {
                    index: "the-genie".into(),
                    name: "The Genie".into(),
                    url: String::new(),
                });
        }
        let fiend_rows: Vec<_> = corpus
            .levels
            .iter()
            .filter(|l| l.subclass.as_ref().is_some_and(|r| r.index == "fiend"))
            .cloned()
            .collect();
        for mut row in fiend_rows {
            if let Some(r) = row.subclass.as_mut() {
                r.index = "the-genie".into();
                r.name = "The Genie".into();
            }
            corpus.levels.push(row);
        }
        corpus.build_indexes();
        let corpus = Arc::new(corpus);
        let l9: Vec<String> = corpus
            .class_spell_list_with_expanded("warlock", Some("the-genie"), 9)
            .into_iter()
            .map(|s| s.index.clone())
            .collect();
        assert!(l9.contains(&"wish".to_string()), "helper: {l9:?}");
        assert!(
            !corpus
                .class_spell_list("warlock", 9)
                .iter()
                .any(|s| s.index == "wish"),
            "wish is table-only for this warlock"
        );
        let s = spec(
            r#"{
            "name": "Arcafire",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "warlock", "levels": 17, "subclass": "the-genie"}],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 18},
            "choices": {
                "skills": ["arcana", "deception"],
                "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["eldritch-blast", "minor-illusion", "mage-hand", "prestidigitation"],
                "known": ["charm-person", "chill-touch", "enthrall", "hellish-rebuke", "misty-step",
                          "ray-of-enfeeblement", "suggestion", "shatter", "unseen-servant",
                          "expeditious-retreat", "invisibility", "hold-person", "hypnotic-pattern",
                          "counterspell"],
                "mystic_arcanum": ["eyebite", "plane-shift", "glibness", "wish"]
            },
            "progression": {"hp": "fixed", "levels": [
                {"level": 2, "features": ["eldritch invocation: agonizing blast", "eldritch invocation: eldritch sight"]},
                {"level": 4, "asi": {"cha": 1, "con": 1}},
                {"level": 5, "features": ["eldritch invocation: thirsting blade"]},
                {"level": 7, "features": ["eldritch invocation: eyes of the rune keeper"]},
                {"level": 8, "asi": {"con": 2}},
                {"level": 9, "features": ["eldritch invocation: fiendish vigor"]},
                {"level": 11, "features": ["eldritch invocation: mask of many faces"]},
                {"level": 12, "asi": {"con": 2}},
                {"level": 15, "features": ["eldritch invocation: devil's sight"]},
                {"level": 16, "asi": {"dex": 1, "wis": 1}}
            ]}
        }"#,
        );
        let c = execute_build(&corpus, &s, None).expect("builds");
        assert!(
            c.spells.spells.contains_key("Wish"),
            "{:?}",
            c.spells.spells.keys()
        );
        assert!(c.meters.meters.contains_key("mystic_arcanum_wish"));
    }

    #[test]
    fn bad_arcanum_reports_in_validation_not_mid_executor() {
        // The whole point of mirroring the arcanum checks in
        // validate_spec: a bad pick surfaces with the other spec
        // problems in ONE pass instead of aborting the executor.
        let s = spec(
            r#"{
            "name": "Misarc",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "warlock", "levels": 11, "subclass": "fiend"}],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 11, "cha": 17},
            "choices": {
                "skills": ["arcana", "deception"],
                "equipment": ["crossbow-light", "crossbow-bolt", "dagger", "component-pouch", "dungeoneers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["eldritch-blast", "minor-illusion", "mage-hand", "prestidigitation"],
                "known": ["armor-of-agathys", "charm-person", "hex", "shatter", "unseen-servant",
                          "expeditious-retreat", "invisibility", "hold-person", "hypnotic-pattern",
                          "counterspell", "dispel-magic"],
                "mystic_arcanum": ["forcecage"]
            },
            "progression": {"hp": "fixed", "levels": [
                {"level": 2, "features": ["eldritch invocation: agonizing blast", "eldritch invocation: eldritch sight"]},
                {"level": 4, "asi": {"cha": 1, "con": 1}},
                {"level": 5, "features": ["eldritch invocation: thirsting blade"]},
                {"level": 7, "features": ["eldritch invocation: eyes of the rune keeper"]},
                {"level": 8, "asi": {"con": 2}},
                {"level": 9, "features": ["eldritch invocation: fiendish vigor"]},
                {"level": 11, "features": ["eldritch invocation: mask of many faces"]}
            ]}
        }"#,
        );
        let errs = crate::build::validate::validate_spec(&test_corpus(), &s);
        assert!(
            errs.iter()
                .any(|e| e.contains("Mystic Arcanum pick 0 must be a level-6 spell")),
            "{errs:?}"
        );
    }

    #[test]
    fn feat_choice_markers_must_be_named() {
        // Skill Expert's "proficiency in one skill of your choice" and
        // "expertise in one skill you already have" are ChooseSkill /
        // ChooseExpertise markers. With only an upper-bound check a spec
        // could take the feat and name neither choice, and the sheet
        // silently lost both benefits.
        let mut corpus = test_corpus().as_ref().clone();
        corpus.feats.push(crate::database::feat::DatabaseFeat {
            index: "skill-expert".to_string(),
            name: "Skill Expert".to_string(),
            prerequisites: vec![],
            desc: vec![],
            url: String::new(),
            effects: vec![
                crate::feature::Effect::ChooseSkill { count: 1 },
                crate::feature::Effect::ChooseExpertise { count: 1 },
            ],
            spells: vec![],
        });
        let base = r#"{
            "name": "Expertcase",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "fighter", "levels": 4, "subclass": "champion"}],
            "scores": {"str": 15, "dex": 12, "con": 14, "int": 8, "wis": 12, "cha": 8},
            "choices": {"skills": ["athletics", "perception"],
                        "equipment": ["chain-mail", "longsword", "crossbow-light", "dungeoneers-pack", "emblem"]COLS},
            "progression": {"hp": "fixed", "levels": [{"level": 4, "feat": "skill-expert"}]}
        }"#;
        let unnamed = spec(&base.replace("COLS", ""));
        let errs = crate::build::validate::validate_spec(&corpus, &unnamed);
        assert!(
            errs.iter().any(|e| e.contains("feat_skills")),
            "unmade ChooseSkill must error: {errs:?}"
        );
        assert!(
            errs.iter().any(|e| e.contains("expertise picks")),
            "unmade ChooseExpertise must error: {errs:?}"
        );
        let named = spec(&base.replace(
            "COLS",
            r#", "feat_skills": ["survival"], "expertise": ["athletics"]"#,
        ));
        let errs = crate::build::validate::validate_spec(&corpus, &named);
        assert!(
            errs.iter()
                .all(|e| !e.contains("feat_skills") && !e.contains("expertise picks")),
            "named choices must validate clean: {errs:?}"
        );
    }

    #[test]
    fn class_expertise_choices_must_be_named() {
        // expertise_choices is a pack seam (the vendored SRD dump ships
        // none), so inject it the way a content pack does. A bard/rogue
        // stack that names none of its Expertise picks used to validate,
        // leaving doubled proficiencies off the sheet.
        let mut corpus = test_corpus().as_ref().clone();
        let row = corpus
            .features
            .iter_mut()
            .find(|f| f.index == "bard-expertise-1")
            .expect("test corpus has bard-expertise-1");
        row.expertise_choices = 2;
        let unnamed = spec(
            r#"{
            "name": "Noexpertise",
            "race": "half-elf",
            "background": "acolyte",
            "classes": [{"class": "bard", "levels": 3, "subclass": "lore"}],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 10, "wis": 12, "cha": 15},
            "choices": {"ability_bonuses": ["dex", "con"],
                        "skills": ["sleight of hand", "intimidation",
                                   "deception", "persuasion", "performance"],
                        "equipment": ["rapier", "diplomats-pack", "lute", "emblem"],
                        "tools": ["lute", "lyre", "viol"]},
            "spells": {"cantrips": ["vicious mockery", "minor illusion"],
                       "known": ["healing word", "sleep", "charm person",
                                 "detect magic", "thunderwave", "calm emotions"]},
            "progression": {"hp": "fixed", "levels": []}
        }"#,
        );
        let errs = crate::build::validate::validate_spec(&corpus, &unnamed);
        assert!(
            errs.iter()
                .any(|e| e.contains("expertise picks") && e.contains("offer 2")),
            "{errs:?}"
        );
    }

    #[test]
    fn starting_equipment_quantities_and_background_kit_land_in_inventory() {
        // The class row's fixed kit carries per-entry quantities
        // (Sorcerer: dagger x2) and the background's fixed kit belongs
        // in the inventory too, not just on the Background display card.
        let s = spec(
            r#"{
            "name": "Quant",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "sorcerer", "levels": 1, "subclass": "draconic"}],
            "scores": {"str": 8, "dex": 14, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {
                "skills": ["arcana", "persuasion"],
                "equipment": ["crossbow-light", "crossbow-bolt", "component-pouch", "dungeoneers-pack", "emblem"]
            },
            "spells": {
                "cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
                "known": ["shield", "mage-armor"]
            },
            "progression": {"hp": "fixed"}
        }"#,
        );
        let c = execute_build(&test_corpus(), &s, None).expect("builds");
        assert_eq!(
            c.inventory.0.get("Dagger").map(|i| i.quantity),
            Some(2),
            "sorcerer fixed kit is dagger x2"
        );
        assert!(
            c.inventory.0.contains_key("Clothes, common") && c.inventory.0.contains_key("Pouch"),
            "acolyte fixed kit lands in inventory: {:?}",
            c.inventory.0.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn multiclass_prerequisites_are_enforced() {
        let s = spec(
            r#"{
            "name": "Wisp",
            "race": "elf",
            "background": "acolyte",
            "classes": [
                {"class": "wizard", "levels": 1},
                {"class": "barbarian", "levels": 2}
            ],
            "scores": {"str": 8, "dex": 12, "con": 14, "int": 15, "wis": 12, "cha": 8},
            "choices": {
                "skills": ["arcana", "history"],
                "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
            },
            "spells": {"cantrips": ["fire-bolt", "light", "mage-hand"],
                       "known": ["magic-missile", "shield", "detect-magic",
                                 "burning-hands", "charm-person", "feather-fall"]},
            "progression": {"hp": "fixed"}
        }"#,
        );
        let e = execute_build(&test_corpus(), &s, None)
            .unwrap_err()
            .to_string();
        assert!(e.contains("prerequisites unmet"), "{e}");
    }

    #[test]
    fn racial_trait_grants_land_spells_meters_and_proficiencies() {
        // Trait rows are mechanical, not just prose: the tiefling's
        // Infernal Legacy grants thaumaturgy at will (no meter) and
        // hellish rebuke 1/long rest at character level 3; fireball
        // (level 5) must NOT be there at level 3. Elf Weapon Training
        // puts the four weapons on the proficiency list.
        let s = spec(
            r#"{
            "name": "Ember",
            "race": "tiefling",
            "background": "acolyte",
            "classes": [{"class": "sorcerer", "levels": 3, "subclass": "draconic"}],
            "scores": {"str": 8, "dex": 14, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {"skills": ["arcana", "persuasion"],
                        "equipment": ["crossbow-light", "crossbow-bolt", "component-pouch", "dungeoneers-pack", "emblem"]},
            "spells": {"cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
                       "known": ["shield", "mage-armor", "burning-hands", "thunderwave"]},
            "progression": {"hp": "fixed"}
        }"#,
        );
        let c = execute_build(&test_corpus(), &s, None).expect("builds");
        assert!(
            c.spells.spells.contains_key("Thaumaturgy"),
            "thaumaturgy at will"
        );
        assert!(
            c.meters.meters.get("Thaumaturgy").is_none(),
            "at-will: no meter"
        );
        assert!(
            c.spells.spells.contains_key("Hellish Rebuke"),
            "level 3 grant at level 3"
        );
        assert_eq!(
            c.meters.meters.get("Hellish Rebuke").map(|m| m.slot_number),
            Some(1)
        );
        assert!(
            !c.spells.spells.contains_key("Fireball"),
            "level 5 grant not at level 3"
        );

        let s2 = spec(
            r#"{
            "name": "Elara",
            "race": "elf",
            "subrace": "high-elf",
            "background": "acolyte",
            "classes": [{"class": "sorcerer", "levels": 1, "subclass": "draconic"}],
            "scores": {"str": 8, "dex": 16, "con": 14, "int": 10, "wis": 11, "cha": 14},
            "choices": {"skills": ["arcana", "persuasion"],
                        "equipment": ["crossbow-light", "crossbow-bolt", "component-pouch", "dungeoneers-pack", "emblem"]},
            "spells": {"cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
                       "known": ["shield", "mage-armor"]},
            "progression": {"hp": "fixed"}
        }"#,
        );
        let c2 = execute_build(&test_corpus(), &s2, None).expect("builds");
        for p in ["longswords", "shortswords", "shortbows", "longbows"] {
            assert!(c2.proficiencies.has(p), "elf weapon training: {p}");
        }
    }

    #[test]
    fn rest_cycle_recovers_each_pool_by_its_own_rules() {
        // SRD 2014 play state: a short rest refills NOTHING here
        // (sorcerer slots, racial hellish rebuke, and hit dice are all
        // long-rest resources); the long rest heals to max, refills
        // slots and the racial pool, and regains spent hit dice up to
        // half the total rounded up (4 spent of 5 -> 3 regained).
        let s = spec(
            r#"{
            "name": "Emberling",
            "race": "tiefling",
            "background": "acolyte",
            "classes": [{"class": "sorcerer", "levels": 5, "subclass": "draconic"}],
            "scores": {"str": 8, "dex": 14, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {"skills": ["arcana", "persuasion"],
                        "equipment": ["crossbow-light", "crossbow-bolt", "component-pouch", "dungeoneers-pack", "emblem"]},
            "spells": {"cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation", "acid-splash"],
                       "known": ["shield", "mage-armor", "burning-hands", "thunderwave", "web", "haste"]},
            "progression": {"hp": "fixed", "levels": [{"level": 4, "asi": {"cha": 2}}]}
        }"#,
        );
        let mut c = execute_build(&test_corpus(), &s, None).expect("builds");
        c.health.current = 5;
        for _ in 0..4 {
            assert!(c.spend_hit_die(0, false).is_some(), "hit die available");
        }
        assert!(c.spend_spell_slot(1), "one 1st-level slot");
        assert!(c.spend_spell_slot(2), "one 2nd-level slot");
        c.meters
            .meters
            .get_mut("Hellish Rebuke")
            .expect("racial meter")
            .spend();

        c.short_rest();
        assert_eq!(
            c.meters.meters.get("spell_slot_1").map(|m| m.spent),
            Some(1)
        );
        assert_eq!(
            c.meters.meters.get("Hellish Rebuke").map(|m| m.spent),
            Some(1)
        );
        assert_eq!(
            c.classes.classes[0].healing_die_remaining, 1,
            "short rest spends no dice"
        );
        assert_eq!(
            c.health.current, 29,
            "the rest itself heals nothing (5 + 4 dice x 6)"
        );

        c.long_rest();
        assert_eq!(c.health.current, c.health.max, "long rest heals to max");
        assert_eq!(
            c.classes.classes[0].healing_die_remaining, 4,
            "4 spent of 5 regain 3 -> 1 still spent"
        );
        assert_eq!(
            c.meters.meters.get("spell_slot_1").map(|m| m.spent),
            Some(0)
        );
        assert_eq!(
            c.meters.meters.get("spell_slot_2").map(|m| m.spent),
            Some(0)
        );
        assert_eq!(
            c.meters.meters.get("spell_slot_3").map(|m| m.slot_number),
            Some(2)
        );
        assert_eq!(
            c.meters.meters.get("Hellish Rebuke").map(|m| m.spent),
            Some(0)
        );
    }

    #[test]
    fn short_rest_refills_short_rest_pools() {
        // Fighter: Action Surge ("short or long rest") recovers on a
        // short rest; the long-rest-only pools (slots, racial spells,
        // hit dice) do not — checked in the sibling test.
        let s = spec(
            r#"{
            "name": "Drey",
            "race": "human",
            "background": "acolyte",
            "classes": [{"class": "fighter", "levels": 5, "subclass": "champion"}],
            "scores": {"str": 16, "dex": 14, "con": 14, "int": 10, "wis": 12, "cha": 10},
            "choices": {"skills": ["athletics", "intimidation"],
                        "equipment": ["chain-mail", "longsword", "handaxe", "explorers-pack", "emblem"]},
            "progression": {"hp": "fixed", "levels": [{"level": 4, "asi": {"str": 2}}]}
        }"#,
        );
        let mut c = execute_build(&test_corpus(), &s, None).expect("builds");
        let surge = "Action Surge (1 use)";
        for name in [surge] {
            assert!(
                c.meters.meters.contains_key(name),
                "meter {name} missing: {:?}",
                c.meters.meters.keys()
            );
            let m = c.meters.meters.get_mut(name).expect("meter");
            while m.check() {
                m.spend();
            }
            assert_eq!(m.spent, m.slot_number, "{name} fully spent");
        }
        c.short_rest();
        for name in [surge] {
            assert_eq!(
                c.meters.meters.get(name).map(|m| m.spent),
                Some(0),
                "{name} back"
            );
        }
    }

    #[test]
    fn level_up_down_up_round_trip_keeps_racial_grants_consistent() {
        // GUI-shaped flow (plan -> apply -> refresh, then the stepper's
        // level-down revoke, then level up again): the level-3 racial
        // spell lands exactly once and its meter never double-charges.
        let corpus = test_corpus();
        let s = spec(
            r#"{
            "name": "Emberkin",
            "race": "tiefling",
            "background": "acolyte",
            "classes": [{"class": "sorcerer", "levels": 2, "subclass": "draconic"}],
            "scores": {"str": 8, "dex": 14, "con": 14, "int": 10, "wis": 11, "cha": 16},
            "choices": {"skills": ["arcana", "persuasion"],
                        "equipment": ["crossbow-light", "crossbow-bolt", "component-pouch", "dungeoneers-pack", "emblem"]},
            "spells": {"cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation"],
                       "known": ["shield", "mage-armor", "burning-hands"]},
            "progression": {"hp": "fixed"}
        }"#,
        );
        let mut c = execute_build(&corpus, &s, None).expect("builds");
        assert!(
            !c.spells.spells.contains_key("Hellish Rebuke"),
            "not at level 2"
        );

        let con_mod = c.ability_modifier_for(Score::Con);
        let plan = crate::sheet::levelup::plan_level_up(
            &corpus,
            &c.classes.classes[0].class,
            2,
            Some("draconic"),
            con_mod,
        )
        .expect("plan for level 3");
        assert!(
            c.apply_level_up(0, &plan, plan.hp_fixed, &[], None),
            "apply level 3"
        );
        crate::build::refresh_racial_trait_grants(&corpus, &mut c);
        assert!(
            c.spells.spells.contains_key("Hellish Rebuke"),
            "level 3 opens the grant"
        );
        assert_eq!(
            c.meters
                .meters
                .get("Hellish Rebuke")
                .map(|m| (m.slot_number, m.spent)),
            Some((1, 0))
        );

        // Stepper level-down (GUI change_level): decrement, revoke the
        // ledger entry, resync.
        c.classes.classes[0].level.0 = 2;
        c.revoke_level_grants(0, 3).expect("ledger entry for 3");
        c.sync_spell_slots();
        // The pool is pruned while its character-level prereq doesn't
        // hold (correct); the spell itself is ledger-untracked and
        // stays on the sheet — pre-existing edge, noted in the ledger.
        assert!(
            c.meters.meters.get("Hellish Rebuke").is_none(),
            "pool pruned below prereq"
        );

        // And back up: the refresh pass must not duplicate or
        // double-charge the racial pool.
        let plan = crate::sheet::levelup::plan_level_up(
            &corpus,
            &c.classes.classes[0].class,
            2,
            Some("draconic"),
            con_mod,
        )
        .expect("plan for level 3 again");
        assert!(
            c.apply_level_up(0, &plan, plan.hp_fixed, &[], None),
            "re-apply level 3"
        );
        crate::build::refresh_racial_trait_grants(&corpus, &mut c);
        assert_eq!(
            c.meters
                .meters
                .get("Hellish Rebuke")
                .map(|m| (m.slot_number, m.spent)),
            Some((1, 0)),
            "exactly one charge, unspent"
        );
        assert_eq!(c.classes.classes[0].get_level(), 3);
    }
}
