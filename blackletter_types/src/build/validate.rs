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
mod sections;

pub fn validate_spec(corpus: &Corpus, spec: &BuildSpec) -> Vec<String> {
    let mut errs = spec.validate();
    let (race, classes, subclasses) = sections::resolve_rows(corpus, spec, &mut errs);
    sections::expanded_spells(corpus, spec, &subclasses, &mut errs);
    sections::race_choices(corpus, spec, race, &mut errs);
    sections::equipment(corpus, spec, race, &classes, &mut errs);

    // ---- expertise + feat skill-proficiency picks ----
    validate_skill_choices(corpus, spec, race, &classes, &mut errs);

    // ---- companion choices (TCE primal companion) ----
    validate_companion_choices(corpus, spec, &classes, &mut errs);

    // ---- the ASI cap: no ability score may ride past 20 ----
    validate_score_cap(corpus, spec, race, &mut errs);

    sections::subclass_race_prereq(corpus, spec, race, &mut errs);

    sections::feats_and_features(corpus, spec, &mut errs);

    sections::progression_walk(corpus, spec, &classes, &subclasses, &mut errs);

    sections::spell_totals(corpus, spec, &classes, &mut errs);

    sections::mystic_arcanum(corpus, spec, &mut errs);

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
