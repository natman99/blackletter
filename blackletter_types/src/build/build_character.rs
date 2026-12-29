//! The build_character slice of the build module (root: `build/mod.rs`).
//! `use super::*` keeps the root's imports and types in scope.

use super::*;

/// Turn a completed draft into a granted level-1 character (plan Task
/// 5.1 step 7): typed race/class/background, level-1 features, trait
/// prose, skill proficiencies, standard-array scores with race bonuses
/// folded into HP, starting equipment, gold, and spell slots.
pub fn build_character(corpus: &Corpus, draft: &Draft) -> anyhow::Result<Character> {
    anyhow::ensure!(!draft.name.trim().is_empty(), "no name");
    let ri = draft
        .race
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("no race"))?;
    let ci = draft
        .class
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("no class"))?;
    let bi = draft
        .background
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("no background"))?;
    anyhow::ensure!(
        draft.scores.iter().all(Option::is_some),
        "all six scores must be assigned"
    );

    // Race (+ subrace).
    let race_db = corpus.race(ri).ctx_missing("race", ri)?;
    let mut race = crate::sheet::race::Race::try_from_database(race_db.clone());
    // A race whose row grants bonuses as a CHOICE (variant human pack
    // row: +1 to two different scores): the draft's picks ADD to the
    // row's fixed bonuses (half-elf: fixed +2 Cha plus two chosen +1s).
    // Custom origin (TCE) replaces the whole trait, so the choice picks
    // are skipped when an allocation is present.
    if let Some(opts) = &race_db.ability_bonus_options
        && draft.custom_origin_bonuses.is_empty()
    {
        let need = usize::try_from(opts.choose).unwrap_or(0);
        if draft.ability_bonuses.len() != need {
            anyhow::bail!(
                "race {} offers {need} ability bonus choice(s); draft gives {:?}",
                race_db.name,
                draft.ability_bonuses
            );
        }
        let mut picked = Vec::new();
        for want in &draft.ability_bonuses {
            let Some(o) = opts
                .from
                .options
                .iter()
                .find(|o| o.ability_score.index.eq_ignore_ascii_case(want))
            else {
                anyhow::bail!(
                    "no ability bonus option {want:?}; {} offers: {}",
                    race_db.name,
                    opts.from
                        .options
                        .iter()
                        .map(|o| o.ability_score.index.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            };
            let Some(pos) = Score::ALL_STR
                .iter()
                .position(|s| *s == o.ability_score.index)
            else {
                anyhow::bail!(
                    "ability bonus option {:?} is not str..cha",
                    o.ability_score.index
                );
            };
            picked.push(crate::feature::AbilityScoreBonus {
                score: Score::ALL[pos],
                bonus: o.bonus as i32,
            });
        }
        race.ability_bonuses.extend(picked);
    }
    if let Some(si) = &draft.subrace {
        let sub = corpus.subrace(si).ctx_missing("subrace", si)?;
        race.apply_subrace(sub);
    }
    // TCE "Customizing Your Origin" (p.8): "take any ability score
    // increase you gain in your race or subrace and apply it to an
    // ability score of your choice. If you gain more than one increase,
    // you can't apply those increases to the same ability score". The
    // sizes are preserved (a +2 stays a +2); only the targets move.
    if !draft.custom_origin_bonuses.is_empty() {
        let pool = race_increase_pool(
            race_db,
            draft.subrace.as_deref().and_then(|si| corpus.subrace(si)),
        );
        let mut got: Vec<i64> = draft
            .custom_origin_bonuses
            .iter()
            .map(|b| i64::from(b.bonus))
            .collect();
        got.sort_unstable();
        anyhow::ensure!(
            got == pool,
            "custom origin must reassign exactly the race's increases {pool:?}; draft gives {got:?}"
        );
        let mut seen: Vec<Score> = Vec::new();
        for b in &draft.custom_origin_bonuses {
            anyhow::ensure!(
                !seen.contains(&b.score),
                "custom origin increases can't stack on one score ({:?} twice)",
                b.score
            );
            seen.push(b.score);
        }
        race.ability_bonuses = draft.custom_origin_bonuses.clone();
    }

    // Class.
    let class_db = corpus.class(ci).ctx_missing("class", ci)?;
    let class = Class::try_from_database(class_db);

    // Scores: standard array as bases; race bonuses ride the grant layer
    // (modifiers()), except CON, which the level-1 HP math needs inline.
    // The inline mod must be computed from the TOTAL (base + racial CON
    // bonus), not modifier(base) + bonus — modifiers are not additive
    // (CON 14 +1 = 15 is still +2, not +3).
    let mut scores = AbilityScores::default();
    for (i, v) in draft.scores.iter().enumerate() {
        let base = v.unwrap_or(8);
        match Score::ALL[i] {
            Score::Str => scores.str = AbilityScore::new(base, 0),
            Score::Dex => scores.dex = AbilityScore::new(base, 0),
            Score::Con => scores.con = AbilityScore::new(base, 0),
            Score::Int => scores.int = AbilityScore::new(base, 0),
            Score::Wis => scores.wis = AbilityScore::new(base, 0),
            Score::Cha => scores.cha = AbilityScore::new(base, 0),
        }
    }
    let con_bonus: i64 = race
        .ability_bonuses
        .iter()
        .filter(|b| b.score == Score::Con)
        .map(|b| b.bonus as i64)
        .sum();
    let con_mod = ((scores.con.get() + con_bonus) - 10).div_euclid(2);
    let hp = (i64::from(class_db.hit_die) + con_mod).max(1);

    let mut c = Character::new(
        draft.name.trim().to_string(),
        1,
        HitPoints {
            current: hp,
            max: hp,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        class.class.clone(),
        scores,
    );
    c.classes.classes[0] = class;
    c.race = Some(race.clone());

    // Race languages land on the sheet (SRD race row; the sheet default
    // already carries Common).
    for l in &race_db.languages {
        let lang = <crate::language::Language as std::str::FromStr>::from_str(&l.index)
            .unwrap_or_else(|_| crate::language::Language::Other(l.name.clone()));
        if !c.languages.languages.contains(&lang) {
            c.languages.languages.push(lang);
        }
    }

    // Saving-throw proficiencies: the initial class's only. SRD
    // multiclassing grants NO saving throws when you take a new class
    // (Wiki/03:87 table), so this belongs to creation, not Add Class.
    for st in &class_db.saving_throws {
        // The saving_throws refs point straight at ability scores
        // ("int", "wis"); the class proficiencies list carries the
        // parallel "saving-throw-int" proficiency rows.
        if let Ok(score) = st.index.parse::<Score>() {
            match score {
                Score::Str => c.saving_throws.str = true,
                Score::Dex => c.saving_throws.dex = true,
                Score::Con => c.saving_throws.con = true,
                Score::Int => c.saving_throws.int = true,
                Score::Wis => c.saving_throws.wis = true,
                Score::Cha => c.saving_throws.cha = true,
            }
        }
    }

    // Typed weapon/armor/tool proficiencies from the class row
    // (skill-* and saving-throw-* entries are skipped by add_index).
    for prof in &class_db.proficiencies {
        c.proficiencies.add_index(&prof.index);
    }

    // Background grant + its skill proficiencies (bitflags are the sheet's
    // proficiency truth; the grant carries the fiction).
    let bg_db = corpus.background(bi).ctx_missing("background", bi)?;
    let bg = crate::sheet::background::Background::try_from(bg_db.clone())
        .map_err(anyhow::Error::msg)?;
    for skill in bg.skill_proficiencies.clone() {
        c.skills.proficiencies.insert(skill);
    }
    // Tool/language proficiencies the background row carries beyond
    // its skills: tools land in `specific` (the free-form seam).
    for p in &bg_db.starting_proficiencies {
        let idx = p.index.as_str();
        if idx.starts_with("skill-")
            || idx.starts_with("language-")
            || idx.starts_with("saving-throw-")
            || idx == "tools"
        {
            continue;
        }
        c.proficiencies.add_index(idx);
    }
    // The background's fixed kit lands in the inventory like the class's
    // (the Background sheet object's `equipment` strings stay display
    // fiction). Quantities come from the row, same as the class kit.
    // A kit entry may name a MAGIC item (the hermit's potion of
    // healing): the equipment table misses, the magic-items table hits.
    for entry in &bg_db.starting_equipment {
        grant_equipment_ref(corpus, &mut c, &entry.equipment.index, entry.quantity);
    }
    c.purse = crate::sheet::purse::Purse::from_gold(bg.gold);
    c.background = Some(bg);

    // Race traits as prose grants (full corpus rows where available).
    let mut trait_indexes: Vec<String> = race_db.traits.iter().map(|t| t.index.clone()).collect();
    if let Some(si) = &draft.subrace
        && let Some(sub) = corpus.subrace(si)
    {
        trait_indexes.extend(sub.racial_traits.iter().map(|t| t.index.clone()));
    }
    for ti in trait_indexes {
        if let Some(row) = corpus.traits.iter().find(|t| t.index == ti) {
            let mut tr = Trait {
                name: row.name.clone(),
                desc: row.desc.join("\n\n"),
                feature: None,
                source: Some(Source::Single("SRD (2014)".into())),
            };
            // Typed mechanics on the trait row land as the trait's
            // wrapped feature (warforged Integrated Protection's AC
            // base); prose-only rows stay prose.
            if !row.effects.is_empty() {
                tr.feature = Some(crate::feature::Feature {
                    roll_triggers: Vec::new(),
                    name: row.name.clone(),
                    source: tr.source.clone(),
                    effects: row.effects.clone(),
                });
            }
            if !c.has_grant(&tr.name) {
                c.add_trait(tr);
            }
            // Fixed proficiencies the trait grants (Elf Weapon
            // Training's swords/bows, Dwarven Combat Training's
            // axes/hammer, Stonecunning's tools, Shadow Magic's
            // Perception). `add_index` is set-backed: idempotent.
            for p in &row.proficiencies {
                c.proficiencies.add_index(&p.index);
            }
            grant_trait_spells(corpus, &mut c, row);
        }
    }

    // Level-1 class features (prose; mechanics ride in with later phases).
    for f in corpus.level_features(ci, 1) {
        let mut effects = f.effects.clone();
        if let Some(m) = crate::sheet::feature::charge_meter(&f.name, &f.desc.join("\n")) {
            effects.push(crate::feature::Effect::Meter(m));
        }
        let feat = crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: f.name.clone(),
            source: Some(Source::Single("SRD (2014)".into())),
            effects,
        };
        if !c.has_grant(&feat.name) {
            c.add_feature(feat);
        }
    }

    // Class skill/tool choices (e.g. wizard: 2 from Arcana..Religion;
    // monk: 3 artisan's tools).
    for (i, opt) in class_db.proficiency_choices.iter().enumerate() {
        let Some(selected) = draft.choices.get(choice_index_for(class_db, i, true)) else {
            continue;
        };
        let cands = opt.candidates();
        for ci_idx in selected {
            let Some(cand) = cands.get(*ci_idx) else {
                continue;
            };
            apply_choice_candidate(&mut c, &cand.index);
        }
    }

    // Trait proficiency prompts (half-elf's Skill Versatility, dwarf's
    // Tool Proficiency): same machinery, occupying `draft.choices`
    // immediately after the class proficiency prompts.
    let trait_prompts =
        trait_proficiency_prompts(corpus, draft.race.as_deref(), draft.subrace.as_deref());
    let prof_base = class_db.starting_equipment_options.len() + class_db.proficiency_choices.len();
    for (i, opt) in trait_prompts.iter().enumerate() {
        let Some(selected) = draft.choices.get(prof_base + i) else {
            continue;
        };
        let cands = opt.candidates();
        for ci_idx in selected {
            let Some(cand) = cands.get(*ci_idx) else {
                continue;
            };
            apply_choice_candidate(&mut c, &cand.index);
        }
    }

    // Background proficiency prompts (noble's gaming set, folk hero's
    // artisan's tools, soldier's land vehicles): same machinery,
    // occupying `draft.choices` immediately after the trait prompts.
    let bg_prompts = background_proficiency_prompts(corpus, Some(bi));
    let bg_base = prof_base + trait_prompts.len();
    for (i, opt) in bg_prompts.iter().enumerate() {
        let Some(selected) = draft.choices.get(bg_base + i) else {
            continue;
        };
        let cands = opt.candidates();
        for ci_idx in selected {
            let Some(cand) = cands.get(*ci_idx) else {
                continue;
            };
            apply_choice_candidate(&mut c, &cand.index);
        }
    }

    // Background equipment choices (entertainer's musical instrument):
    // granted like the class's equipment options, occupying
    // `draft.choices` slots after the background proficiency prompts.
    let bg_eq = background_equipment_options(corpus, Some(bi));
    let bg_eq_base = bg_base + bg_prompts.len();
    for (i, opt) in bg_eq.iter().enumerate() {
        let Some(selected) = draft.choices.get(bg_eq_base + i) else {
            continue;
        };
        let cands = opt.candidates();
        for ci_idx in selected {
            let Some(cand) = cands.get(*ci_idx) else {
                continue;
            };
            grant_equipment_ref(corpus, &mut c, &cand.index, cand.quantity);
        }
    }

    // Starting equipment: the fixed package, then the chosen alternatives.
    // Armor and shields arrive WORN — a created character is assumed to
    // wear what it picked (equip/unequip remains live on the sheet).
    for entry in &class_db.starting_equipment {
        // The class row's per-entry quantity (Sorcerer's dagger x2) is
        // the purchase count; the item row's own quantity field is
        // unrelated (packaging, e.g. rations bundles).
        grant_equipment_ref(corpus, &mut c, &entry.equipment.index, entry.quantity);
    }
    for (i, opt) in class_db.starting_equipment_options.iter().enumerate() {
        let Some(selected) = draft.choices.get(choice_index_for(class_db, i, false)) else {
            continue;
        };
        let cands = opt.candidates();
        for ci_idx in selected {
            let Some(cand) = cands.get(*ci_idx) else {
                continue;
            };
            grant_equipment_ref(corpus, &mut c, &cand.index, cand.quantity);
        }
    }

    // Every class option prompt must be fully answered — the confirm
    // step gates on the same check; belt and braces for direct callers.
    for (i, opt) in class_db.starting_equipment_options.iter().enumerate() {
        let idx = choice_index_for(class_db, i, false);
        let have = draft
            .choices
            .get(idx)
            .map(|s| opt.counted_selections(s))
            .unwrap_or(0);
        let need = usize::try_from(opt.choose).unwrap_or(0);
        anyhow::ensure!(
            have == need,
            "unanswered choice: {} ({have}/{need})",
            opt.desc
        );
    }
    for (i, opt) in class_db.proficiency_choices.iter().enumerate() {
        let idx = choice_index_for(class_db, i, true);
        let have = draft
            .choices
            .get(idx)
            .map(|s| opt.counted_selections(s))
            .unwrap_or(0);
        let need = usize::try_from(opt.choose).unwrap_or(0);
        anyhow::ensure!(
            have == need,
            "unanswered choice: {} ({have}/{need})",
            opt.desc
        );
    }
    let trait_prompts =
        trait_proficiency_prompts(corpus, draft.race.as_deref(), draft.subrace.as_deref());
    let prof_base = class_db.starting_equipment_options.len() + class_db.proficiency_choices.len();
    for (i, opt) in trait_prompts.iter().enumerate() {
        let have = draft
            .choices
            .get(prof_base + i)
            .map(|s| opt.counted_selections(s))
            .unwrap_or(0);
        let need = usize::try_from(opt.choose).unwrap_or(0);
        anyhow::ensure!(
            have == need,
            "unanswered choice: {} ({have}/{need})",
            opt.desc
        );
    }
    let bg_prompts = background_proficiency_prompts(corpus, Some(bi));
    let bg_base = prof_base + trait_prompts.len();
    for (i, opt) in bg_prompts.iter().enumerate() {
        let have = draft
            .choices
            .get(bg_base + i)
            .map(|s| opt.counted_selections(s))
            .unwrap_or(0);
        let need = usize::try_from(opt.choose).unwrap_or(0);
        anyhow::ensure!(
            have == need,
            "unanswered choice: {} ({have}/{need})",
            opt.desc
        );
    }
    let bg_eq = background_equipment_options(corpus, Some(bi));
    let bg_eq_base = bg_base + bg_prompts.len();
    for (i, opt) in bg_eq.iter().enumerate() {
        let have = draft
            .choices
            .get(bg_eq_base + i)
            .map(|s| opt.counted_selections(s))
            .unwrap_or(0);
        let need = usize::try_from(opt.choose).unwrap_or(0);
        anyhow::ensure!(
            have == need,
            "unanswered choice: {} ({have}/{need})",
            opt.desc
        );
    }

    // Starting spells (plan Task 5.1). Cantrips are always prepared;
    // known-caster picks land known-and-prepared; the wizard's picks go
    // into the spellbook unprepared (they prepare from it after a long
    // rest, SRD "Preparing and Casting Spells").
    for (p, n) in spell_prompts(corpus, ci) {
        let picked: &[String] = match p {
            SpellPrompt::Cantrips => &draft.cantrips,
            SpellPrompt::Known => &draft.known,
        };
        anyhow::ensure!(
            picked.len() == n,
            "incomplete {} selection ({}/{n})",
            p.label(),
            picked.len()
        );
        let prepared = match p {
            SpellPrompt::Cantrips => true,
            SpellPrompt::Known => ci != "wizard",
        };
        for si in picked {
            let db = corpus.spell(si).ctx_missing("spell", si)?;
            let mut sp = Spell::try_from_database(db.clone(), &c)?;
            sp.prepared = prepared;
            c.spells.spells.insert(sp.name.clone(), sp);
        }
    }
    // Full-list prepared casters (2014 cleric/druid): the whole
    // 1st-level class list lands prepared, no choice step.
    if matches!(ci, "cleric" | "druid") {
        for db in corpus.class_spell_list(ci, 1) {
            let mut sp = Spell::try_from_database(db.clone(), &c)?;
            sp.prepared = true;
            c.spells.spells.insert(sp.name.clone(), sp);
        }
    }

    // Feats: none at level 1 (ASI is a level-up concern, Task 5.2).
    c.sync_spell_slots();
    Ok(c)
}

/// `draft.choices` is indexed equipment-options-first, then
/// proficiency-choices — map each list's local index into that space.
pub(crate) fn choice_index_for(
    class_db: &crate::database::class::DatabaseClass,
    i: usize,
    prof: bool,
) -> usize {
    if prof {
        class_db.starting_equipment_options.len() + i
    } else {
        i
    }
}
