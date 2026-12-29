//! The apply_* / grant_* helpers that fold a spec's picks into a
//! character (root: `build/execute.rs`).

use super::*;

/// Validate the spec's total spell counts against the class stack's
/// Levels-row progression, then grant the beyond-level-1 picks.
pub(super) fn grant_spell_gains(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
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
pub(super) fn apply_special_spells(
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

pub(super) fn apply_languages(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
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
pub(super) fn apply_race_skills(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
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
pub(super) fn apply_starting_feats(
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
pub(super) fn apply_skill_choices(c: &mut Character, spec: &BuildSpec) -> anyhow::Result<()> {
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
pub(super) fn apply_race_cantrips(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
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
pub(super) fn apply_purchases(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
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
pub(super) fn apply_named_features(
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
pub(super) fn apply_spell_replacements(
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
pub(super) fn resolve_l1_subclass(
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
