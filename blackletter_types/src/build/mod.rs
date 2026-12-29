//! Character creation (moved out of the GUI wizard, plan Task 5.1): the
//! draft is pure data, and `build_character` is a free function so the
//! grant math is testable without a window — and shared by the GUI
//! wizard and the CLI `build` command.
//!
//! `Draft` is the wizard's representation (option sets keyed by candidate
//! index); the declarative, name-keyed `BuildSpec` (added later in this
//! module) converts into the same machinery for headless builds.

use crate::database::corpus::Corpus;
use crate::sheet::{
    AbilityScores, Character, HitPoints, Item, Score, ability_score::AbilityScore, class::Class,
    skills::Skill, source::Source, spells::Spell, traits::Trait,
};
use serde::{Deserialize, Serialize};

pub mod execute;
pub mod expect;
pub mod validate;

/// Everything the wizard collects, as plain data (testable without gpui).
#[derive(Clone, Debug, Default)]
pub struct Draft {
    pub name: String,
    pub race: Option<String>,
    pub subrace: Option<String>,
    pub class: Option<String>,
    pub background: Option<String>,
    /// Standard-array values assigned per `Score::ALL` slot (str..cha).
    pub scores: [Option<i64>; 6],
    /// Per pending option: the chosen candidate indexes.
    pub choices: Vec<Vec<usize>>,
    /// Spell indexes chosen for the starting-spell prompts.
    pub cantrips: Vec<String>,
    pub known: Vec<String>,
    /// Picks for a race whose ability bonuses are a choice (variant
    /// human pack row): ability-score indexes like "dex", "int".
    pub ability_bonuses: Vec<String>,
    /// TCE "Customizing Your Origin" (p.8): when non-empty this REPLACES
    /// the race/subrace Ability Score Increase trait entirely. The bonus
    /// sizes must match the race's increases exactly (a +2 stays a +2),
    /// and no two increases may land on the same score.
    pub custom_origin_bonuses: Vec<crate::sheet::feature::AbilityScoreBonus>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpellPrompt {
    Cantrips,
    Known,
}

impl SpellPrompt {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            SpellPrompt::Cantrips => "cantrip",
            SpellPrompt::Known => "spell",
        }
    }

    /// Spell level the prompt draws from (0 = cantrips).
    #[must_use]
    pub fn spell_level(self) -> i64 {
        match self {
            SpellPrompt::Cantrips => 0,
            SpellPrompt::Known => 1,
        }
    }
}

/// The starting-spell prompts a class owes at level 1: (prompt, count).
/// Known-caster counts come from the Levels row; the wizard's spellbook
/// six is SRD prose ("a spellbook containing six 1st-level wizard
/// spells"), not a column, so it is special-cased. Full-list prepared
/// casters (cleric/druid) get no prompt — `build_character` grants their
/// whole 1st-level list per the 2014 prepared rule.
#[must_use]
pub fn spell_prompts(corpus: &Corpus, class_index: &str) -> Vec<(SpellPrompt, usize)> {
    let Some(row) = corpus.level_row(class_index, 1) else {
        return Vec::new();
    };
    let Some(sc) = row.spellcasting.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(n) = sc.cantrips_known.filter(|n| *n > 0) {
        out.push((SpellPrompt::Cantrips, n as usize));
    }
    let known = match sc.spells_known.filter(|n| *n > 0) {
        Some(n) => Some(n as usize),
        None if class_index == "wizard" => Some(6),
        None => None,
    };
    if let Some(n) = known {
        out.push((SpellPrompt::Known, n));
    }
    out
}

/// Candidate indexes the draft has ALREADY been granted: background and
/// class skill proficiencies, race languages, the class's fixed
/// proficiency references, and items in the class's fixed equipment
/// package. Nothing on the sheet applies twice, so the choice steps
/// cross these off and refuse to toggle them.
#[must_use]
pub fn granted_indexes(corpus: &Corpus, draft: &Draft) -> std::collections::HashSet<String> {
    let mut g = std::collections::HashSet::new();
    if let Some(bi) = draft.background.as_deref()
        && let Some(b) = corpus.background(bi)
    {
        g.extend(b.starting_proficiencies.iter().map(|p| p.index.clone()));
    }
    if let Some(ri) = draft.race.as_deref()
        && let Some(r) = corpus.race(ri)
    {
        g.extend(r.languages.iter().map(|l| l.index.clone()));
    }
    if let Some(ci) = draft.class.as_deref()
        && let Some(c) = corpus.class(ci)
    {
        g.extend(c.proficiencies.iter().map(|p| p.index.clone()));
        g.extend(
            c.starting_equipment
                .iter()
                .map(|e| e.equipment.index.clone()),
        );
    }
    g
}

/// Add an item to the inventory, STACKING quantity when the same item
/// arrives twice (the warlock's picked dagger next to its fixed two;
/// the acolyte's spellbook next to the wizard's). A plain insert would
/// silently drop one of them.
fn grant_item(c: &mut Character, item: Item) {
    if let Some(existing) = c.inventory.0.get_mut(&item.name) {
        existing.quantity += item.quantity;
    } else {
        c.inventory.0.insert(item.name.clone(), item);
    }
}

/// Grant one starting-equipment reference by index: the mundane
/// equipment table first, then the magic-items table (the hermit's
/// potion of healing is a magic item the equipment rows do not carry).
/// Magic items arrive as plain inventory: name + description, no
/// cost/weight bookkeeping, no roll.
#[cfg(feature = "serde")]
fn grant_equipment_ref(corpus: &Corpus, c: &mut Character, index: &str, quantity: i64) {
    if let Some(eq) = corpus.item(index)
        && let Ok(mut item) = Item::try_from_database(eq.clone())
    {
        item.quantity = quantity.max(1) as i32;
        item.equipped = eq.armor_class.is_some();
        grant_item(c, item);
        return;
    }
    if let Some(mi) = corpus.magic_item(index) {
        let item = Item {
            name: mi.name.clone(),
            description: mi.desc.join("\n"),
            quantity: quantity.max(1) as i32,
            ..Default::default()
        };
        grant_item(c, item);
    }
}

/// The multiset of a race's ability-score increases: fixed row bonuses,
/// subrace bonuses, and one bonus per CHOSEN option slot (rows are
/// uniform per slot; the first option's size stands in). TCE's
/// Customizing Your Origin reassigns exactly this multiset.
pub fn race_increase_pool(
    race_db: &crate::database::race::Race,
    subrace_db: Option<&crate::database::race::DatabaseSubrace>,
) -> Vec<i64> {
    let mut pool: Vec<i64> = race_db.ability_bonuses.iter().map(|b| b.bonus).collect();
    if let Some(sub) = subrace_db {
        pool.extend(sub.ability_bonuses.iter().map(|b| b.bonus));
    }
    if let Some(opts) = &race_db.ability_bonus_options {
        let each = opts.from.options.first().map(|o| o.bonus).unwrap_or(1);
        pool.extend(std::iter::repeat_n(
            each,
            usize::try_from(opts.choose).unwrap_or(0),
        ));
    }
    pool.sort_unstable();
    pool
}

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

/// Trait-borne "choose X from Y" proficiency prompts (half-elf's Skill
/// Versatility, dwarf's Tool Proficiency), in race-row then
/// subrace-row order, converted to the unified `ChoiceOption` so the
/// wizard, the spec resolver, and the executor treat them exactly like
/// class prompts. They occupy `draft.choices` immediately after the
/// class proficiency prompts.
#[must_use]
pub fn trait_proficiency_prompts(
    corpus: &Corpus,
    race: Option<&str>,
    subrace: Option<&str>,
) -> Vec<crate::database::options::ChoiceOption> {
    let mut indexes: Vec<String> = Vec::new();
    if let Some(r) = race.and_then(|r| corpus.race(r)) {
        indexes.extend(r.traits.iter().map(|t| t.index.clone()));
    }
    if let Some(s) = subrace.and_then(|s| corpus.subrace(s)) {
        indexes.extend(s.racial_traits.iter().map(|t| t.index.clone()));
    }
    let mut prompts = Vec::new();
    for ti in indexes {
        let Some(row) = corpus.traits.iter().find(|t| t.index == ti) else {
            continue;
        };
        let Some(pc) = &row.proficiency_choices else {
            continue;
        };
        prompts.push(crate::database::options::ChoiceOption {
            desc: row.name.clone(),
            choose: pc.choose,
            kind: pc.type_field.clone(),
            from: Some(crate::database::options::OptionSet {
                set_type: pc.from.option_set_type.clone(),
                options: pc
                    .from
                    .options
                    .iter()
                    .map(|o| crate::database::options::OptionItem {
                        item_type: o.option_type.clone(),
                        item: Some(crate::database::reference::Reference::new(
                            &o.item.index,
                            &o.item.name,
                        )),
                        ..Default::default()
                    })
                    .collect(),
                equipment_category: None,
            }),
        });
    }
    prompts
}

/// The background row's "choose N" proficiency grants (noble's gaming
/// set, folk hero's artisan's tools, soldier's land vehicles): same
/// machinery as the class `proficiency_choices`, occupying
/// `draft.choices` immediately after the trait prompts.
pub fn background_proficiency_prompts(
    corpus: &Corpus,
    background: Option<&str>,
) -> Vec<crate::database::options::ChoiceOption> {
    background_row(corpus, background)
        .map(|b| b.proficiency_choices.clone())
        .unwrap_or_default()
}

/// The background row's "choose an item" equipment grants
/// (entertainer's musical instrument), ordered in `draft.choices`
/// immediately after the background proficiency prompts.
pub fn background_equipment_options(
    corpus: &Corpus,
    background: Option<&str>,
) -> Vec<crate::database::options::ChoiceOption> {
    background_row(corpus, background)
        .map(|b| b.starting_equipment_options.clone())
        .unwrap_or_default()
}

/// Resolve a background reference: index first, name as fallback
/// (sheets and older specs sometimes carry the display name).
fn background_row<'a>(
    corpus: &'a Corpus,
    background: Option<&str>,
) -> Option<&'a crate::database::background::Background> {
    let b = background?;
    corpus.background(b).or_else(|| {
        corpus
            .backgrounds
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(b))
    })
}

/// Apply one chosen candidate from a proficiency prompt: skill refs
/// land on the skills field, everything else (tools, weapons, armor)
/// on the proficiency set.
fn apply_choice_candidate(c: &mut Character, index: &str) {
    if let Some(name) = index.strip_prefix("skill-")
        && let Ok(skill) = name.parse::<Skill>()
    {
        c.skills.proficiencies.insert(skill);
    } else {
        c.proficiencies.add_index(index);
    }
}

/// Level-gated spell grants from a trait row (infernal legacy, drow
/// magic). Idempotent: spells already on the sheet are skipped. Gated
/// spells (prereq > 1) get a 1/long-rest meter per the SRD's "once
/// with this trait" phrasing; the level-1 entry is at will
/// (thaumaturgy) and gets no meter.
fn grant_trait_spells(corpus: &Corpus, c: &mut Character, row: &crate::database::traits::Trait) {
    use crate::sheet::meter::{Meter, RestoreTime};
    for group in &row.spells {
        if group.prerequisite.index > c.classes.total_level() {
            continue;
        }
        for sp in &group.spells {
            let Some(db) = corpus.spells.iter().find(|s| s.index == sp.index) else {
                continue;
            };
            if !c.spells.spells.contains_key(&db.name)
                && let Ok(sheet_spell) =
                    crate::sheet::spells::Spell::try_from_database(db.clone(), c)
            {
                c.spells.spells.insert(db.name.clone(), sheet_spell);
            }
            // The meter is ensured independently of the spell: level-up
            // prunes grant-derived meters (prune_grant_meters), so a
            // level-down/level-up round trip drops the racial pool on
            // the way down (correct: the prereq no longer holds) and
            // this pass must put it back on the way up even though the
            // spell itself never left the sheet.
            if group.prerequisite.index > 1 {
                c.meters.meters.entry(db.name.clone()).or_insert_with(|| {
                    Meter::new(
                        db.name.clone(),
                        1,
                        RestoreTime {
                            short_rest: false,
                            long_rest: true,
                        },
                    )
                });
            }
        }
    }
}

/// Re-run racial trait grants after a level-up: spells whose character-
/// level prereqs just opened (hellish rebuke at 3, fireball at 5,
/// faerie fire at 3, …) land with their long-rest meters, and fixed
/// trait proficiencies are re-applied. Traits are matched by name
/// against the corpus trait rows; fully idempotent.
pub fn refresh_racial_trait_grants(corpus: &Corpus, c: &mut Character) {
    let names: Vec<String> = c.traits.iter().map(|t| t.name.clone()).collect();
    for name in names {
        if let Some(row) = corpus.traits.iter().find(|t| t.name == name) {
            for p in &row.proficiencies {
                c.proficiencies.add_index(&p.index);
            }
            grant_trait_spells(corpus, c, row);
        }
    }
}

/// Feature-granted spell entries — the primitive behind "You learn the
/// find familiar spell and can cast it as a ritual" (Pact of the Chain).
/// The sheet's features decide: every feature row the character holds
/// contributes its `spells` groups; a group's `prerequisite.index` is a
/// character level and gates the grant, like a trait's. Once granted the
/// entry rides the feature — it is pruned when the feature is gone, not
/// when a level dips (the level-up path can't hand out a feature below
/// its row level anyway). Provenance rides on the entry (`Spell::from_feature`),
/// so a spell the class learned the ordinary way is never pruned or
/// re-prepared by this pass, and a spell granted by a feature that goes
/// away (level down, warlock retraining) goes with it.
///
/// The PHB's "the spell doesn't count against your number of spells
/// known" is why no known-count bookkeeping happens here.
pub fn refresh_feature_spell_grants(corpus: &Corpus, c: &mut Character) {
    let total = c.classes.total_level();
    // Feats ride `c.feats`, not `c.features.inner`; a feat that grants a
    // spell (Telekinetic's Mage Hand) must be in the held set too.
    let held: Vec<String> = c
        .features
        .inner
        .iter()
        .map(|f| f.name.clone())
        .chain(c.feats.iter().map(|f| f.name.clone()))
        .collect();
    // A sheet feature can ride a Features row (class/subclass features)
    // or a Feats row (a feat's own name); both carry spell groups.
    let name_eq = |row_name: &str, held_name: &str| {
        crate::database::grants::name_eq(row_name, held_name)
            || row_name
                .rsplit(':')
                .next()
                .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), held_name))
            || held_name
                .rsplit(':')
                .next()
                .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), row_name))
    };
    for name in &held {
        let groups: Option<&Vec<crate::database::traits::TraitSpellGroup>> = corpus
            .features
            .iter()
            .find(|f| name_eq(&f.name, name))
            .map(|f| &f.spells)
            .or_else(|| {
                corpus
                    .feats
                    .iter()
                    .find(|f| name_eq(&f.name, name))
                    .map(|f| &f.spells)
            });
        let Some(groups) = groups else {
            continue;
        };
        for group in groups {
            if group.prerequisite.index > total {
                continue;
            }
            for sp in &group.spells {
                let Some(db) = corpus.spells.iter().find(|s| s.index == sp.index) else {
                    continue;
                };
                match c.spells.spells.get_mut(&db.name) {
                    Some(existing) => {
                        // Only our own grant may be re-stamped; a spell the
                        // class learned keeps its own preparation state.
                        if existing
                            .from_feature
                            .as_deref()
                            .is_none_or(|f| crate::database::grants::name_eq(f, name))
                        {
                            existing.from_feature = Some(name.clone());
                            if group.prepared {
                                existing.prepared = true;
                            }
                        }
                    }
                    None => {
                        if let Ok(mut sheet_spell) =
                            crate::sheet::spells::Spell::try_from_database(db.clone(), c)
                        {
                            sheet_spell.prepared = group.prepared;
                            sheet_spell.from_feature = Some(name.clone());
                            c.spells.spells.insert(db.name.clone(), sheet_spell);
                        }
                    }
                }
            }
        }
    }
    c.spells.spells.retain(|_, sp| match &sp.from_feature {
        None => true,
        Some(f) => held.iter().any(|n| crate::database::grants::name_eq(n, f)),
    });
}

/// Re-run companion grants after a level change: the drake lands when the
/// drakewarden feature lands, the steel defender when the battle smith's
/// does, and a level-down (or a revoked feature) drops them again — the
/// same provenance discipline `prune_grant_meters` uses for meters.
/// Idempotent, like `refresh_racial_trait_grants`.
///
/// Only identity, HP, summon state and the companion's own meters are
/// stored; its numbers come from the definition's formulas at query time,
/// so a level-up that moves PB or the artificer's Intelligence needs no
/// bookkeeping beyond seeding a fresh companion and clamping an existing
/// one to its new maximum. The drake's Draconic Essence is a RUNTIME choice
/// made at summon, so it starts `None` and the summon flow (Phase 3) sets
/// it — it is never a build-spec pick.
///
/// Returns granted indexes the corpus has no definition for: the executor
/// turns those into a hard error, because a feature that grants a
/// companion nobody defined is a pack bug, not a suggestion.
pub fn refresh_companions(corpus: &Corpus, c: &mut Character) -> Vec<String> {
    // Provenance decides the prune rule. A feature-granted companion goes
    // when the feature does; a spell-granted one (a familiar) goes when
    // its spell stops being castable.
    let granted: std::collections::BTreeSet<String> = c.companion_grants().into_iter().collect();
    let castable: Vec<(String, bool)> = c
        .companions
        .companions
        .iter()
        .filter_map(|x| {
            corpus
                .companion(&x.index)
                .map(|d| (x.index.clone(), companion_available(corpus, c, d)))
        })
        .collect();
    c.companions.companions.retain(|x| match &x.spell {
        Some(_) => castable.iter().any(|(idx, ok)| idx == &x.index && *ok),
        None => granted.contains(&x.index),
    });

    let mut missing = Vec::new();
    for index in granted {
        if c.companions.get(&index).is_some() {
            continue;
        }
        let Some(def) = corpus.companion(&index) else {
            missing.push(index);
            continue;
        };
        let companion = seed_companion(corpus, def, c, None);
        c.companions.companions.push(companion);
    }

    // A level-up can unlock a gated meter mid-adventure (the drake
    // reaching drakewarden 11 gains its breath charge). Existing charges
    // are left alone; only missing meters are added. Hit points need no
    // touch-up: the pool is derived, so it moves with the owner on its
    // own and `damage_taken` keeps meaning the same thing.
    let updates: Vec<(String, Vec<crate::sheet::meter::Meter>)> = c
        .companions
        .companions
        .iter()
        .filter_map(|companion| {
            let def = corpus.companion(&companion.index)?;
            let level = crate::sheet::companion::owner_class_level(c, &companion.owner_class);
            let unlocked = def
                .meters
                .iter()
                .filter(|m| {
                    let open = match crate::sheet::companion::meter_gate(def, &m.name) {
                        Some(at) => level >= at,
                        None => true,
                    };
                    open && !companion.meters.meters.contains_key(&m.name)
                })
                .cloned()
                .collect();
            Some((companion.index.clone(), unlocked))
        })
        .collect();
    for companion in &mut c.companions.companions {
        if let Some((_, unlocked)) = updates.iter().find(|(i, _)| i == &companion.index) {
            for m in unlocked {
                companion.meters.meters.insert(m.name.clone(), m.clone());
            }
        }
    }

    // A summon whose duration is concentration stands on the field only
    // while the owner is concentrating on the spell that made it: "An
    // elemental summoned by this spell disappears when it drops to 0 hit
    // points or when the spell ends." Concentration is sheet state, so
    // this pass is what turns a broken concentration into an empty field.
    for companion in &mut c.companions.companions {
        let Some(def) = corpus.companion(&companion.index) else {
            continue;
        };
        let Some(spell_index) = &def.spell else {
            continue;
        };
        let Some(sp) = corpus.spells.iter().find(|s| &s.index == spell_index) else {
            continue;
        };
        if !sp.concentration {
            continue;
        }
        companion.summoned = c
            .concentrating
            .as_ref()
            .is_some_and(|k| crate::database::grants::name_eq(&k.spell_name, &sp.name));
    }
    missing
}

/// Cast the spell that puts a minion on the field, spending a slot and
/// taking the horde up to the rule's cap.
///
/// animate dead creates one creature per casting ("Choose a pile of bones
/// or a corpse of a Medium or Small humanoid within range"), so a horde is
/// a stack of castings: the count is a runtime fact on the sheet, never a
/// definition row per type. The cap is the spell's control rule — "up to
/// four creatures" — and it is enforced across every minion granted by the
/// same spell, so skeletons and zombies together still stop at four.
///
/// A concentration duration (conjure minor elementals) also starts
/// concentrating here, which is what `refresh_companions` reads to decide
/// whether the summoning is still on the field. A non-concentration window
/// like animate dead's 24 hours of control is a campaign fact: the sheet
/// has no clock, so the engine records the control and `reassert_control`
/// models the re-casting the SRD demands.
///
/// Returns the new count for this minion.
pub fn cast_minion_spell(
    corpus: &Corpus,
    c: &mut Character,
    index: &str,
    count: i64,
) -> anyhow::Result<i64> {
    if count < 1 {
        anyhow::bail!("a summoning cast must bring at least one creature");
    }
    let def = corpus
        .companion(index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no companion definition {index:?}"))?;
    let spell_index = def.spell.clone().ok_or_else(|| {
        anyhow::anyhow!(
            "{index:?} is not a spell-granted minion; the feature that grants it decides how many exist"
        )
    })?;
    let sp = corpus
        .spells
        .iter()
        .find(|s| s.index == spell_index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no spell row for {spell_index:?}"))?;
    if !companion_available(corpus, c, def) {
        anyhow::bail!(
            "{index:?} is closed to this character: {} is not castable here",
            sp.name
        );
    }
    let held = controlled_of_spell(c, &spell_index);
    if let Some(cap) = def.max_count {
        if held + count > cap {
            anyhow::bail!(
                "{} grants control of up to {cap} at a time; this caster already holds {held}",
                sp.name
            );
        }
    }
    // One casting per creature: animate dead chooses "a pile of bones or
    // a corpse", so a horde of three costs three slots. (A group summon
    // like conjure minor elementals is one casting for a whole group;
    // when its rows land it will need a per-casting flag rather than
    // quietly reusing this rule.)
    if slots_left(c, sp.level) < count {
        anyhow::bail!(
            "not enough {}-level spell slots to animate {count} with {} ({} left)",
            sp.level,
            sp.name,
            slots_left(c, sp.level)
        );
    }
    for _ in 0..count {
        if !c.spend_spell_slot(sp.level) {
            anyhow::bail!("no {}-level spell slot left to cast {}", sp.level, sp.name);
        }
    }
    if sp.concentration {
        let dc = crate::sheet::spells::Spell::try_from_database(sp.clone(), c)
            .map(|s| c.spell_save_dc(&s))
            .unwrap_or(0);
        c.start_concentration(sp.name.clone(), dc);
    }
    if c.companions.get(index).is_none() {
        let mut fresh = seed_companion(corpus, def, c, Some(spell_index));
        fresh.count = count;
        fresh.summoned = true;
        c.companions.companions.push(fresh);
        return Ok(count);
    }
    let companion = c
        .companions
        .get_mut(index)
        .expect("just checked the row exists");
    companion.count += count;
    companion.summoned = true;
    Ok(companion.count)
}

/// Take thralls out of the horde (destroyed, dismissed, or simply left
/// behind). The row goes away when the last one does.
pub fn release_minion(
    corpus: &Corpus,
    c: &mut Character,
    index: &str,
    count: i64,
) -> anyhow::Result<i64> {
    if corpus.companion(index).is_none() {
        anyhow::bail!("corpus has no companion definition {index:?}");
    }
    let left = {
        let companion = c
            .companions
            .get_mut(index)
            .ok_or_else(|| anyhow::anyhow!("this character has no {index:?}"))?;
        companion.count = (companion.count - count).max(0);
        companion.count
    };
    if left == 0 {
        c.companions.companions.retain(|x| x.index != index);
    }
    Ok(left)
}

/// animate dead's maintenance casting: "To maintain control of the
/// creature for another 24 hours, you must cast this spell on the creature
/// again... This use of the spell reasserts your control over up to four
/// creatures you have animated with this spell, rather than animating a
/// new one." Spends the slot and reports how many thralls the casting
/// covers — the excess, if the horde is bigger than the rule allows, is
/// the one that stops obeying.
pub fn reassert_control(
    corpus: &Corpus,
    c: &mut Character,
    spell_index: &str,
) -> anyhow::Result<i64> {
    let sp = corpus
        .spells
        .iter()
        .find(|s| s.index == spell_index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no spell row for {spell_index:?}"))?;
    let held = controlled_of_spell(c, spell_index);
    let cap = corpus
        .companions
        .iter()
        .filter(|d| d.spell.as_deref() == Some(spell_index))
        .filter_map(|d| d.max_count)
        .max()
        .unwrap_or(held.max(1));
    if held == 0 {
        anyhow::bail!("no minions from {} to keep control of", sp.name);
    }
    if !c.spend_spell_slot(sp.level) {
        anyhow::bail!("no {}-level spell slot left to cast {}", sp.level, sp.name);
    }
    Ok(held.min(cap))
}

/// Slots left at one level, counting the classic and Pact pools.
fn slots_left(c: &Character, level: i64) -> i64 {
    [format!("spell_slot_{level}"), format!("pact_slot_{level}")]
        .iter()
        .filter_map(|n| c.meters.meters.get(n))
        .map(|m| i64::from(m.slot_number.saturating_sub(m.spent)))
        .sum()
}

/// How many minions this caster controls that a given spell granted.
fn controlled_of_spell(c: &Character, spell_index: &str) -> i64 {
    c.companions
        .companions
        .iter()
        .filter(|x| x.spell.as_deref() == Some(spell_index))
        .map(|x| x.count.max(1))
        .sum()
}

/// Resolve `Effect::CompanionChoice` markers into concrete grants. The
/// pick comes from `spec.choices.companions` (definition index or
/// display name) and lands as a named feature carrying a concrete
/// `Effect::Companion` — the same materialization expertise picks use —
/// so `companion_grants` provenance and pruning need no special case.
/// Idempotent: a choice whose options are already on the sheet is done.
pub fn resolve_companion_choices(
    corpus: &Corpus,
    c: &mut Character,
    spec: &BuildSpec,
) -> anyhow::Result<()> {
    use crate::sheet::feature::{Effect, Feature};

    let granted = c.companion_grants();
    let pending: Vec<(String, Option<crate::sheet::source::Source>, Vec<String>)> = c
        .features
        .inner
        .iter()
        .filter_map(|f| {
            f.effects.iter().find_map(|e| match e {
                Effect::CompanionChoice { options }
                    if !options.iter().any(|o| granted.contains(o)) =>
                {
                    Some((f.name.clone(), f.source.clone(), options.clone()))
                }
                _ => None,
            })
        })
        .collect();

    let resolve = |want: &str, options: &[String]| -> Option<String> {
        options
            .iter()
            .find(|o| {
                o.as_str() == want
                    || corpus
                        .companion(o)
                        .is_some_and(|d| crate::database::grants::name_eq(&d.name, want))
            })
            .cloned()
    };

    for (feature_name, source, options) in pending {
        let Some(index) = spec
            .choices
            .companions
            .iter()
            .find_map(|w| resolve(w, &options))
        else {
            anyhow::bail!(
                "feature {feature_name:?} grants a companion — choices.companions must name one of: {}",
                options.join(", ")
            );
        };
        let name = corpus
            .companion(&index)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| index.clone());
        c.add_feature(Feature {
            roll_triggers: Vec::new(),
            name,
            source,
            effects: vec![Effect::Companion { index }],
        });
    }

    // Spell-granted minions (find familiar) are OPT-IN: the spec names a
    // form and the sheet must be able to cast the spell. No pick means no
    // familiar — a wizard who has never sat through the ritual simply has
    // no familiar, and demanding one would be inventing a rule.
    let mut groups: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for def in &corpus.companions {
        if let Some(s) = &def.spell
            && companion_available(corpus, c, def)
        {
            groups.entry(s.clone()).or_default().push(def.index.clone());
        }
    }
    for (spell, options) in groups {
        if c.companions
            .companions
            .iter()
            .any(|x| x.spell.as_deref() == Some(spell.as_str()))
        {
            continue;
        }
        let Some(index) = spec
            .choices
            .companions
            .iter()
            .find_map(|w| resolve(w, &options))
        else {
            continue;
        };
        if let Some(def) = corpus.companion(&index) {
            let companion = seed_companion(corpus, def, c, Some(spell.clone()));
            c.companions.companions.push(companion);
        }
    }
    Ok(())
}

/// Can this sheet cast `spell` right now? It must sit on one of the
/// owner's class spell lists AND the owner must hold a slot of that
/// spell's level — the SRD multiclass slot table the sheet already
/// computes, not a second copy of it.
pub fn spell_castable(corpus: &Corpus, c: &Character, spell: &str) -> bool {
    let Some(sp) = corpus.spell(spell) else {
        return false;
    };
    c.spell_slots().get(&sp.level).is_some_and(|&n| n > 0)
        && c.classes.classes.iter().any(|cl| {
            sp.classes
                .iter()
                .any(|r| cl.class.to_string().eq_ignore_ascii_case(&r.index))
        })
}

/// Can this sheet put this minion in service? Three routes have to line
/// up. The spell must be reachable: on one of the owner's class spell
/// lists, or granted by a feature that says you cast it (`cast_via`:
/// Pact of the Chain). A RESTRICTED form (`requires_feature`) is open
/// only to a character holding that feature — the imp/quasit/sprite/
/// pseudodragon forms belong to a warlock with Pact of the Chain, and a
/// wizard never sees them. And the owner must hold a slot of the spell's
/// level: Pact Magic counts only when the feature is what grants the
/// casting, because the invocation says you cast it with your warlock
/// slots and a wizard's prepared spell cannot ride a pact slot.
pub fn companion_available(
    corpus: &Corpus,
    c: &Character,
    def: &crate::database::companion::DatabaseCompanion,
) -> bool {
    let Some(spell_index) = &def.spell else {
        // Feature-granted companions (drake, steel defender) are gated by
        // the feature pipeline, not by a spell.
        return true;
    };
    let Some(sp) = corpus.spell(spell_index) else {
        return false;
    };
    if let Some(gate) = &def.requires_feature
        && !has_feature_named(c, gate)
    {
        return false;
    }
    let on_list = c.classes.classes.iter().any(|cl| {
        sp.classes
            .iter()
            .any(|r| cl.class.to_string().eq_ignore_ascii_case(&r.index))
    });
    let via_feature = def.cast_via.iter().any(|f| has_feature_named(c, f));
    if !on_list && !via_feature {
        return false;
    }
    let spellcasting_slot = c.spell_slots().get(&sp.level).is_some_and(|&n| n > 0);
    let pact_slot = via_feature && c.pact_slots().is_some_and(|(_, level)| level >= sp.level);
    spellcasting_slot || pact_slot
}

/// Does the sheet carry this feature? A subfeature lands named after its
/// parent ("Pact Boon: Pact of the Chain"), so the last segment counts as
/// well as the whole name.
fn has_feature_named(c: &Character, name: &str) -> bool {
    c.features.inner.iter().any(|f| {
        crate::database::grants::name_eq(&f.name, name)
            || f.name
                .rsplit(':')
                .next()
                .is_some_and(|tail| crate::database::grants::name_eq(tail.trim(), name))
    })
}

/// Recasting find familiar while a familiar already serves: "you instead
/// cause it to adopt a new form". One familiar at a time, so the row
/// swaps in place — and because the new form brings a different block,
/// the hit-point pool is the new form's and the old body's wounds go with
/// it. The spirit type the caster chose carries over; re-casting lets them
/// choose again (`choose_familiar_type`).
pub fn change_familiar_form(corpus: &Corpus, c: &mut Character, index: &str) -> anyhow::Result<()> {
    let def = corpus
        .companion(index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no companion definition {index:?}"))?;
    let Some(spell) = def.spell.clone() else {
        anyhow::bail!(
            "{index:?} is not a spell-granted minion; its form is fixed by the feature that grants it"
        );
    };
    if !companion_available(corpus, c, def) {
        let options: Vec<String> = corpus
            .companions
            .iter()
            .filter(|d| d.spell.as_deref() == Some(spell.as_str()))
            .filter(|d| companion_available(corpus, c, d))
            .map(|d| format!("{} ({})", d.name, d.index))
            .collect();
        anyhow::bail!(
            "{index:?} is not an available form for this character; available: {}",
            options.join(", ")
        );
    }
    let Some(existing) = c
        .companions
        .companions
        .iter_mut()
        .find(|x| x.spell.as_deref() == Some(spell.as_str()))
    else {
        anyhow::bail!(
            "this character has no {spell} minion to reshape; name one in choices.companions first"
        );
    };
    existing.index = def.index.clone();
    existing.name = def.name.clone();
    existing.owner_class = def.class.index.clone();
    existing.damage_taken = 0;
    existing.meters = Default::default();
    Ok(())
}

/// The celestial/fey/fiend choice, remade each time the spell is cast.
/// `None` returns the row to its default (celestial).
pub fn choose_familiar_type(
    corpus: &Corpus,
    c: &mut Character,
    index: &str,
    kind: Option<&str>,
) -> anyhow::Result<()> {
    const KINDS: [&str; 3] = ["Celestial", "Fey", "Fiend"];
    let companion = c
        .companions
        .companions
        .iter_mut()
        .find(|x| x.index == index)
        .ok_or_else(|| anyhow::anyhow!("no companion {index:?} on this sheet"))?;
    let def = corpus
        .companion(index)
        .ok_or_else(|| anyhow::anyhow!("corpus has no companion definition {index:?}"))?;
    if !def.spirit_choice {
        anyhow::bail!("{index:?} is not a spirit whose type the caster chooses");
    }
    match kind {
        None => companion.spirit_type = None,
        Some(k) => match KINDS.iter().find(|s| s.eq_ignore_ascii_case(k)) {
            Some(k) => companion.spirit_type = Some((*k).to_string()),
            None => anyhow::bail!("a familiar's type is Celestial, Fey, or Fiend, not {k:?}"),
        },
    }
    Ok(())
}

/// Seed a companion's STORED state from its definition row: no wounds,
/// only the meters its actions have unlocked at this level (a meter
/// named by an action the owner hasn't reached — Drake's Breath at
/// drakewarden 11 — stays off the sheet until that action lands), and on
/// the field unless bringing it out costs a charge. The drake's summon
/// spends its 1/long-rest charge, so it starts off the field; the steel
/// defender reforms and a familiar reappears for free, so they start
/// present.
fn seed_companion(
    corpus: &Corpus,
    def: &crate::database::companion::DatabaseCompanion,
    c: &Character,
    spell: Option<String>,
) -> crate::sheet::companion::Companion {
    // A spell-granted minion belongs to whichever class on this sheet can
    // actually cast the spell (the definition row's class is only a
    // fallback: animate dead sits on the cleric AND wizard lists).
    let owner_class = spell
        .as_deref()
        .and_then(|sp| {
            corpus
                .spells
                .iter()
                .find(|s| s.index == sp)
                .and_then(|row| {
                    c.classes
                        .classes
                        .iter()
                        .map(|cl| cl.class.index().to_string())
                        .find(|idx| row.classes.iter().any(|k| &k.index == idx))
                })
        })
        .unwrap_or_else(|| def.class.index.clone());
    let level = crate::sheet::companion::owner_class_level(c, &owner_class);
    crate::sheet::companion::Companion {
        index: def.index.clone(),
        name: def.name.clone(),
        owner_class,
        spell,
        essence: None,
        damage_taken: 0,
        summoned: def.summon.as_ref().is_none_or(|s| s.meter.is_none()),
        count: 1,
        spirit_type: None,
        meters: crate::sheet::meter::Meters {
            meters: def
                .meters
                .iter()
                .filter(
                    |m| match crate::sheet::companion::meter_gate(def, &m.name) {
                        Some(at) => level >= at,
                        None => true,
                    },
                )
                .map(|m| (m.name.clone(), m.clone()))
                .collect(),
        },
    }
}

// Small context helpers (keeps build_character readable without anyhow's
// Option-ext feature churn).
trait OptionCtx<T> {
    fn ctx_missing(self, what: &str, index: &str) -> anyhow::Result<T>;
}
impl<T> OptionCtx<T> for Option<T> {
    fn ctx_missing(self, what: &str, index: &str) -> anyhow::Result<T> {
        self.ok_or_else(|| anyhow::anyhow!("corpus has no {what} {index}"))
    }
}

// ---- BuildSpec: declarative end-to-end builds (CLI `build`) ----

/// A whole character, name-keyed and corpus-resolved: the CLI's input
/// for end-to-end builds. Unlike the wizard's `Draft` (candidate
/// indexes, a UI artifact), every reference here is a corpus index or
/// display name, so a spec written from an online build guide stays
/// readable and survives corpus row reordering. Anything the executor
/// cannot resolve is a HARD error naming the option — that is the
/// verification signal for "can blackletter express this build?".
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BuildSpec {
    pub name: String,
    /// Corpus index or display name ("elf" / "High Elf").
    pub race: String,
    #[serde(default)]
    pub subrace: Option<String>,
    /// Ordered multiclass stack; the first entry is the level-1 class.
    pub classes: Vec<ClassEntry>,
    pub background: String,
    /// BASE scores (pre-racial), keyed "str".."cha"; all six required.
    pub scores: std::collections::BTreeMap<String, i64>,
    #[serde(default)]
    pub choices: Choices,
    #[serde(default)]
    pub spells: SpellPicks,
    /// Level-1 feats from non-level sources (variant human's bonus feat).
    /// ASI feats live in `progression.levels`.
    #[serde(default)]
    pub feats: Vec<String>,
    #[serde(default)]
    pub progression: Progression,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClassEntry {
    pub class: String,
    /// Levels taken in THIS class (total across entries <= 20).
    pub levels: i64,
    /// Applied at the class's subclass level (plan_level_up options).
    #[serde(default)]
    pub subclass: Option<String>,
}

/// Name-keyed starting choices beyond spells. The resolver maps each
/// value into the class/background option sets (index first, then
/// case-insensitive display name); unresolvable values error with the
/// set's valid options printed.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Choices {
    /// Class skill-choice picks (e.g. "arcana"). Background/race gains
    /// are automatic and must NOT be listed.
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub languages: Vec<String>,
    /// Chosen alternatives from the class equipment prompts
    /// ("component-pouch"); the fixed package is automatic.
    #[serde(default)]
    pub equipment: Vec<String>,
    /// Build-guide shopping: corpus equipment rows bought over the
    /// leveling journey (scale mail, shield, ...). Armor bought this
    /// way is equipped and drives AC like starting armor; background
    /// gold is not charged (creation gold is not the constraint).
    #[serde(default)]
    pub purchases: Vec<String>,
    /// Picks from a race's `skill_options` (variant human). Class skill
    /// picks stay in `skills`; background skills are automatic.
    #[serde(default)]
    pub race_skills: Vec<String>,
    /// Cantrips from a race/subrace trait that offers one (the high
    /// elf's "High Elf Cantrip"). Validated against the race rows;
    /// lands as a prepared cantrip outside the class cantrip budget.
    #[serde(default)]
    pub race_cantrips: Vec<String>,
    /// Named feature rows to grant at level 1 (e.g. the chosen fighting
    /// style "archery"). The generic parent feature is granted by the
    /// class rows; these name the specific option.
    #[serde(default)]
    pub features: Vec<String>,
    /// Picks for a race with chosen ability bonuses (variant human:
    /// ["dex", "int"]).
    #[serde(default)]
    pub ability_bonuses: Vec<String>,
    /// TCE "Customizing Your Origin" (p.8): replaces the race/subrace
    /// increases entirely; sizes must match the race's increases and
    /// scores must be distinct (validated).
    #[serde(default)]
    pub custom_origin_bonuses: Vec<crate::sheet::feature::AbilityScoreBonus>,
    /// Class proficiency picks that are not skills (monk's artisan's
    /// tools/instrument option etc.).
    #[serde(default)]
    pub tools: Vec<String>,
    /// Expertise picks (bard/rogue Expertise, Skill Expert): skills
    /// already proficient on this build whose proficiency bonus is
    /// doubled. The count must not exceed what the class stack and
    /// feats offer; no skill may be picked twice.
    #[serde(default)]
    pub expertise: Vec<String>,
    /// Skill-proficiency picks for feats that grant "proficiency in one
    /// skill of your choice" (Skill Expert). Count must not exceed the
    /// feats' `ChooseSkill` markers; the skill must not already be
    /// proficient by another source.
    #[serde(default)]
    pub feat_skills: Vec<String>,
    /// Companion picks for features whose companion is chosen (the TCE
    /// primal companion: "beast-of-the-land"). One pick per companion
    /// choice the class stack reaches; validated against the granting
    /// feature's option indexes (display names resolve too).
    #[serde(default)]
    pub companions: Vec<String>,
}

/// Starting spells, name-keyed. `known` is the TOTAL known list
/// (level-1 picks plus level-up gains), validated against the Levels
/// rows' `spells_known`/`cantrips_known` deltas for the class stack.
/// Cleric/druid ignore these (whole-list auto-prepare).
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpellPicks {
    #[serde(default)]
    pub cantrips: Vec<String>,
    #[serde(default)]
    pub known: Vec<String>,
    /// Warlock Mystic Arcanum, in gained order: pick 0 is the 6th-level
    /// spell (warlock 11), then 7th (13), 8th (15), 9th (17). Each lands
    /// as a known spell plus a 1/long-rest meter.
    #[serde(default)]
    pub mystic_arcanum: Vec<String>,
    /// Bard Magical Secrets: spells from ANY class list (the point is
    /// bypassing the class-list check). Count must equal what the bard
    /// entry has taken (2 at 6/10/14, +2 for eloquence at 11).
    #[serde(default)]
    pub magical_secrets: Vec<String>,
    /// Wizard Spell Mastery (wizard 11): exactly two 1st-2nd level
    /// spells already in the spellbook.
    #[serde(default)]
    pub spell_mastery: Vec<String>,
    /// Wizard Signature Spells (wizard 17): exactly two 3rd level
    /// spells already in the spellbook; each gets a 1/long-rest meter.
    #[serde(default)]
    pub signature_spells: Vec<String>,
    /// Expanded-list replacements: swap a spell granted by a subclass's
    /// expanded table for another spell of the same level (Clockwork
    /// Magic's replacement clause). Validated against the typed grant
    /// table in `database::grants` — a subclass with no modeled
    /// replacement rule is refused, never guessed.
    #[serde(default)]
    pub replacements: Vec<SpellReplacement>,
}

/// One expanded-table swap: `from` must be a table spell already on the
/// sheet; `to` is validated against the subclass's grant rule (lists,
/// schools, level cap) and must match `from`'s spell level.
#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SpellReplacement {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "lowercase"))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum HpMode {
    /// PHB fixed: half the die + 1 + CON (per level).
    #[default]
    Fixed,
    /// Roll per level; `--seed` makes it reproducible.
    Rolled,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Progression {
    #[serde(default)]
    pub hp: HpMode,
    /// One entry per ASI level: exactly one of `feat` or `asi`.
    /// Missing entries are errors — the spec must state every ASI.
    #[serde(default)]
    pub levels: Vec<LevelChoice>,
    /// Optional per-level class sequence for interleaved multiclass
    /// progressions: one class name per character level from 2 to the
    /// total, naming which `classes` entry gains that level. The first
    /// mention of a non-first entry is where that class is ENTERED
    /// (prereq gate, reduced proficiencies, level-1 features). Counts
    /// must match the entries' `levels`; the default is contiguous
    /// blocks in entry order.
    #[serde(default)]
    pub level_order: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct LevelChoice {
    /// Character level the choice lands at (>= 2).
    pub level: i64,
    /// Feat taken instead of the ASI (corpus index or name).
    #[serde(default)]
    pub feat: Option<String>,
    /// Score bumps, keyed "str".."cha"; values 1..=2, sum == 2.
    #[serde(default)]
    pub asi: std::collections::BTreeMap<String, i64>,
    /// Named feature rows to grant at this level (eldritch invocations,
    /// pact boons, Metamagic options — corpus rows the class Levels row
    /// only references generically).
    #[serde(default)]
    pub features: Vec<String>,
    /// Named feature rows RENOUNCED at this level, applied before
    /// `features` grants (warlock invocation retraining: "Retrain
    /// Fiendish Vigor -> Improved Pact Weapon"). The removed name must
    /// already be a grant on the sheet.
    #[serde(default)]
    pub replace_features: Vec<String>,
}

impl BuildSpec {
    /// Shape validation independent of the corpus: everything that can
    /// be checked before any lookup happens. Returns ALL problems.
    #[must_use]
    pub fn validate(&self) -> Vec<String> {
        let mut bad = Vec::new();
        if self.name.trim().is_empty() {
            bad.push("name must not be empty".into());
        }
        if self.race.trim().is_empty() {
            bad.push("race must not be empty".into());
        }
        if self.background.trim().is_empty() {
            bad.push("background must not be empty".into());
        }
        if self.classes.is_empty() {
            bad.push("classes must contain at least one entry".into());
        }
        let mut total = 0i64;
        for (i, c) in self.classes.iter().enumerate() {
            if c.class.trim().is_empty() {
                bad.push(format!("classes[{i}].class must not be empty"));
            }
            if c.levels < 1 {
                bad.push(format!("classes[{i}].levels must be >= 1"));
            }
            total += c.levels.max(0);
        }
        if total > 20 {
            bad.push(format!("total level {total} exceeds 20"));
        }
        let want: std::collections::BTreeSet<&str> = Score::ALL_STR.iter().copied().collect();
        let got: std::collections::BTreeSet<&str> =
            self.scores.keys().map(String::as_str).collect();
        if got != want {
            let missing: Vec<&str> = want.difference(&got).copied().collect();
            let extra: Vec<&str> = got.difference(&want).copied().collect();
            bad.push(format!(
                "scores must have exactly the six keys str..cha \
                 (missing {missing:?}, unexpected {extra:?})"
            ));
        }
        for (k, v) in &self.scores {
            if !(1..=30).contains(v) {
                bad.push(format!("scores.{k} = {v} is outside 1..=30"));
            }
        }
        let mut seen_levels = std::collections::BTreeSet::new();
        for lc in &self.progression.levels {
            if lc.level < 2 {
                bad.push(format!("progression level {} must be >= 2", lc.level));
            }
            if !seen_levels.insert(lc.level) {
                bad.push(format!("progression level {} listed twice", lc.level));
            }
            let has_asi = !lc.asi.is_empty();
            match (&lc.feat, has_asi) {
                (Some(_), true) => {
                    bad.push(format!(
                        "progression level {}: give either feat or asi",
                        lc.level
                    ));
                }
                (None, false) if lc.features.is_empty() => {
                    bad.push(format!("progression level {}: needs feat or asi", lc.level));
                }
                _ => {}
            }
            if has_asi {
                let mut sum = 0i64;
                for (k, v) in &lc.asi {
                    if !Score::ALL_STR.contains(&k.as_str()) {
                        bad.push(format!(
                            "progression level {}: asi key {k:?} is not str..cha",
                            lc.level
                        ));
                    }
                    if !(1..=2).contains(v) {
                        bad.push(format!(
                            "progression level {}: asi[{k}] = {v}, must be 1 or 2",
                            lc.level
                        ));
                    }
                    sum += *v.max(&0);
                }
                if sum != 2 {
                    bad.push(format!(
                        "progression level {}: asi points sum to {sum}, must be 2",
                        lc.level
                    ));
                }
            }
        }
        // Duplicate class entries: the sheet's class list can't tell two
        // entries of the same class apart, so dips must be one entry.
        {
            let mut seen = std::collections::BTreeSet::new();
            for (i, c) in self.classes.iter().enumerate() {
                if !seen.insert(c.class.to_lowercase()) {
                    bad.push(format!("classes[{i}]: duplicate class entry {:?}", c.class));
                }
            }
        }
        if let Some(order) = &self.progression.level_order {
            if order.len() as i64 != total - 1 {
                bad.push(format!(
                    "progression.level_order has {} entries, must be one per \
                     character level 2..={total} ({})",
                    order.len(),
                    total - 1
                ));
            }
            let mut counts = vec![0usize; self.classes.len()];
            for (lvl, name) in order.iter().enumerate() {
                match self
                    .classes
                    .iter()
                    .position(|c| c.class.eq_ignore_ascii_case(name))
                {
                    None => bad.push(format!(
                        "level_order for character level {}: {name:?} matches no \
                         classes entry ({})",
                        lvl + 2,
                        self.classes
                            .iter()
                            .map(|c| c.class.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )),
                    Some(pos) => counts[pos] += 1,
                }
            }
            for (pos, c) in self.classes.iter().enumerate() {
                // Entry 0's level 1 is the character's own level 1; every
                // other entry's first level_order mention IS its entry.
                let want = c.levels - if pos == 0 { 1 } else { 0 };
                if counts[pos] as i64 != want {
                    bad.push(format!(
                        "level_order gives {:?} {} level(s), entry says {want}",
                        c.class, counts[pos]
                    ));
                }
            }
        }
        bad
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    pub(crate) fn test_corpus() -> Arc<Corpus> {
        use crate::database::reference::Edition;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        Arc::new(Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"))
    }

    fn wizard_draft() -> Draft {
        let mut d = Draft {
            name: "Testy".into(),
            race: Some("elf".into()),
            subrace: Some("high-elf".into()),
            class: Some("wizard".into()),
            background: Some("acolyte".into()),
            ..Default::default()
        };
        d.scores = [Some(8), Some(15), Some(14), Some(13), Some(12), Some(10)];
        // Wizard has three equipment prompts (quarterstaff/dagger, pouch/
        // focus, scholar/explorer pack) then the skill choice: pick
        // Arcana + History there. The acolyte adds a holy-symbol
        // equipment prompt last: take the emblem.
        d.choices = vec![vec![0], vec![0], vec![0], vec![0, 1], vec![1]];
        d.cantrips = vec!["fire-bolt".into(), "light".into(), "mage-hand".into()];
        d.known = vec![
            "magic-missile".into(),
            "shield".into(),
            "detect-magic".into(),
            "burning-hands".into(),
            "charm-person".into(),
            "feather-fall".into(),
        ];
        d
    }

    /// A background row's "choose N" proficiency grants (noble's
    /// gaming set, folk hero's artisan's tools) ride the same prompt
    /// machinery as the class's, ordered after the trait prompts.
    #[test]
    fn background_proficiency_choice_grants_the_pick() {
        use crate::database::background::Background;
        use crate::database::options::{ChoiceOption, OptionItem, OptionSet};
        use crate::database::reference::Edition;
        use crate::database::reference::Reference;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let mut corpus = Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads");
        corpus.backgrounds.push(Background {
            index: "test-gamer".into(),
            name: "Test Gamer".into(),
            starting_proficiencies: vec![],
            proficiency_choices: vec![ChoiceOption {
                desc: "Choose a type of gaming set".into(),
                choose: 1,
                kind: "proficiencies".into(),
                from: Some(OptionSet {
                    set_type: "options_array".into(),
                    options: vec![
                        OptionItem {
                            item_type: "reference".into(),
                            item: Some(Reference::new("dice-set", "Dice Set")),
                            ..Default::default()
                        },
                        OptionItem {
                            item_type: "reference".into(),
                            item: Some(Reference::new("playing-card-set", "Playing Card Set")),
                            ..Default::default()
                        },
                    ],
                    equipment_category: None,
                }),
            }],
            starting_equipment_options: vec![ChoiceOption {
                desc: "Choose a musical instrument".into(),
                choose: 1,
                kind: "equipment".into(),
                from: Some(OptionSet {
                    set_type: "options_array".into(),
                    options: vec![
                        OptionItem {
                            item_type: "reference".into(),
                            item: Some(Reference::new("lute", "Lute")),
                            ..Default::default()
                        },
                        OptionItem {
                            item_type: "reference".into(),
                            item: Some(Reference::new("flute", "Flute")),
                            ..Default::default()
                        },
                    ],
                    equipment_category: None,
                }),
            }],
            language_options: None,
            starting_equipment: vec![],
            starting_gold: None,
            feature: None,
        });
        let corpus = Arc::new(corpus);
        let mut d = wizard_draft();
        d.background = Some("test-gamer".into());
        // Wizard prompts: 3 equipment + 1 class proficiency + 0 trait
        // prompts, then the background proficiency prompt (slot 4) and
        // the background equipment prompt (slot 5).
        d.choices = vec![vec![0], vec![0], vec![0], vec![0, 1], vec![1], vec![0]];
        let c = build_character(&corpus, &d).expect("gamer builds");
        assert!(
            c.proficiencies.has("playing-card-set"),
            "the picked gaming set lands on the sheet"
        );
        assert!(!c.proficiencies.has("dice-set"), "only the pick lands");
        assert!(
            c.inventory.0.values().any(|i| i.name == "Lute"),
            "the picked instrument lands in the inventory"
        );
        // Both prompts must be answered like every other one.
        let mut d2 = d;
        d2.choices.pop();
        let e = build_character(&corpus, &d2).unwrap_err().to_string();
        assert!(
            e.contains("unanswered choice: Choose a musical instrument"),
            "{e}"
        );
        d2.choices.pop();
        let e = build_character(&corpus, &d2).unwrap_err().to_string();
        assert!(
            e.contains("unanswered choice: Choose a type of gaming set"),
            "{e}"
        );
    }

    /// A background's fixed kit may name a MAGIC item — the hermit's
    /// potion of healing is not in the mundane equipment table. The
    /// grant path falls back to the magic-items table.
    #[test]
    fn background_kit_can_reference_a_magic_item() {
        use crate::database::background::Background;
        use crate::database::reference::Edition;
        use crate::database::reference::Reference;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let mut corpus = Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads");
        corpus.backgrounds.push(Background {
            index: "test-hermit".into(),
            name: "Test Hermit".into(),
            starting_proficiencies: vec![],
            proficiency_choices: vec![],
            language_options: None,
            starting_equipment: vec![
                crate::database::background::EquipmentEntry {
                    equipment: crate::database::background::Ref {
                        index: "herbalism-kit".into(),
                        name: "Herbalism kit".into(),
                        url: String::new(),
                    },
                    quantity: 1,
                },
                crate::database::background::EquipmentEntry {
                    equipment: crate::database::background::Ref {
                        index: "potion-of-healing".into(),
                        name: "Potion of healing".into(),
                        url: String::new(),
                    },
                    quantity: 1,
                },
            ],
            starting_gold: None,
            feature: None,
            starting_equipment_options: vec![],
        });
        let corpus = Arc::new(corpus);
        let mut d = wizard_draft();
        d.background = Some("test-hermit".into());
        let c = build_character(&corpus, &d).expect("hermit builds");
        assert!(
            c.inventory.0.values().any(|i| i.name == "Herbalism Kit"),
            "the mundane kit item lands"
        );
        let potion = c
            .inventory
            .0
            .values()
            .find(|i| i.name == "Potion of Healing");
        assert!(potion.is_some(), "the magic item lands in inventory");
    }

    /// TCE "Customizing Your Origin" (p.8): the draft may reassign the
    /// race's increases onto different scores — same sizes, no stacking.
    /// Half-elf pool: fixed +2 Cha plus two chosen +1s.
    #[test]
    fn custom_origin_reassigns_the_race_increases() {
        use crate::sheet::feature::AbilityScoreBonus;
        let corpus = test_corpus();
        let mut d = wizard_draft();
        d.race = Some("half-elf".into());
        d.subrace = None;
        // Half-elf adds a Skill Versatility prompt after the wizard's.
        d.choices = vec![vec![0], vec![0], vec![0], vec![0, 1], vec![0, 1], vec![1]];
        d.custom_origin_bonuses = vec![
            AbilityScoreBonus {
                score: Score::Int,
                bonus: 2,
            },
            AbilityScoreBonus {
                score: Score::Wis,
                bonus: 1,
            },
            AbilityScoreBonus {
                score: Score::Dex,
                bonus: 1,
            },
        ];
        let c = build_character(&corpus, &d).expect("custom-origin half-elf builds");
        // Draft scores: str8 dex15 con14 int13 wis12 cha10.
        let eff = c.effective_scores();
        assert_eq!(eff.get(&Score::Int).get(), 15, "the +2 moved to Int");
        assert_eq!(eff.get(&Score::Wis).get(), 13, "+1 to Wis");
        assert_eq!(eff.get(&Score::Dex).get(), 16, "+1 to Dex");
        assert_eq!(eff.get(&Score::Cha).get(), 10, "the fixed +2 Cha is gone");
        assert_eq!(
            c.race.as_ref().unwrap().ability_bonuses.len(),
            3,
            "allocation replaced the trait"
        );
    }

    /// Custom origin keeps the increase SIZES (a +2 stays a +2) and
    /// forbids stacking two increases on one score.
    #[test]
    fn custom_origin_rejects_stacking_and_wrong_multisets() {
        use crate::sheet::feature::AbilityScoreBonus;
        let corpus = test_corpus();
        let mut d = wizard_draft();
        d.race = Some("half-elf".into());
        d.subrace = None;
        d.choices = vec![vec![0], vec![0], vec![0], vec![0, 1], vec![0, 1], vec![1]];
        // Right sizes, but two increases land on Int.
        d.custom_origin_bonuses = vec![
            AbilityScoreBonus {
                score: Score::Int,
                bonus: 2,
            },
            AbilityScoreBonus {
                score: Score::Int,
                bonus: 1,
            },
            AbilityScoreBonus {
                score: Score::Dex,
                bonus: 1,
            },
        ];
        let e = build_character(&corpus, &d).unwrap_err().to_string();
        assert!(e.contains("can't stack"), "{e}");
        // Wrong sizes: [2,2] instead of the pool's [2,1,1].
        d.custom_origin_bonuses = vec![
            AbilityScoreBonus {
                score: Score::Int,
                bonus: 2,
            },
            AbilityScoreBonus {
                score: Score::Wis,
                bonus: 2,
            },
        ];
        let e = build_character(&corpus, &d).unwrap_err().to_string();
        assert!(e.contains("must reassign"), "{e}");
    }

    /// A fixed-bonus race (dragonborn: +2 Str, +1 Cha) can be fully
    /// remapped: the sizes travel, the targets move.
    #[test]
    fn custom_origin_remaps_a_fixed_bonus_race() {
        use crate::sheet::feature::AbilityScoreBonus;
        let corpus = test_corpus();
        let mut d = wizard_draft();
        d.race = Some("dragonborn".into());
        d.subrace = None;
        d.custom_origin_bonuses = vec![
            AbilityScoreBonus {
                score: Score::Cha,
                bonus: 2,
            },
            AbilityScoreBonus {
                score: Score::Str,
                bonus: 1,
            },
        ];
        let c = build_character(&corpus, &d).expect("custom-origin dragonborn builds");
        let eff = c.effective_scores();
        assert_eq!(eff.get(&Score::Cha).get(), 12, "the +2 moved to Cha");
        assert_eq!(eff.get(&Score::Str).get(), 9, "Str keeps only the +1");
    }

    #[test]
    fn granted_indexes_cross_off_background_and_race_gains() {
        let g = granted_indexes(&test_corpus(), &wizard_draft());
        // Acolyte skills — the wizard's skill prompt must not offer them.
        assert!(g.contains("skill-insight") && g.contains("skill-religion"));
        // Elf languages and the class's fixed grants.
        assert!(g.contains("common") && g.contains("elvish"));
        assert!(g.contains("spellbook"), "fixed equipment package");
        assert!(g.contains("saving-throw-int"), "class proficiencies");
        // The pickable skill rows (Arcana/History) are NOT in the set.
        assert!(!g.contains("skill-arcana") && !g.contains("skill-history"));
    }

    #[test]
    fn confirm_refuses_a_draft_with_holes() {
        // Engine-side gate mirrors the confirm step's: every prompt
        // answered or build_character refuses.
        let mut d = wizard_draft();
        d.known.pop();
        let e = build_character(&test_corpus(), &d).expect_err("six spellbook spells required");
        assert!(e.to_string().contains("spell selection"), "{e}");
        let mut d = wizard_draft();
        d.choices[3] = vec![0];
        let e = build_character(&test_corpus(), &d).expect_err("two skill picks required");
        assert!(e.to_string().contains("unanswered choice"), "{e}");
    }

    #[test]
    fn spell_prompts_follow_the_levels_rows() {
        let c = test_corpus();
        assert_eq!(
            spell_prompts(&c, "wizard"),
            vec![(SpellPrompt::Cantrips, 3), (SpellPrompt::Known, 6)]
        );
        assert_eq!(
            spell_prompts(&c, "sorcerer"),
            vec![(SpellPrompt::Cantrips, 4), (SpellPrompt::Known, 2)]
        );
        assert_eq!(
            spell_prompts(&c, "cleric"),
            vec![(SpellPrompt::Cantrips, 3)]
        );
        assert!(spell_prompts(&c, "fighter").is_empty());
        assert!(
            spell_prompts(&c, "ranger").is_empty(),
            "rangers cast at 2nd"
        );
    }

    #[test]
    fn a_full_draft_builds_a_granted_level_one_character() {
        let c = build_character(&test_corpus(), &wizard_draft()).expect("builds");
        assert_eq!(c.name, "Testy");
        assert_eq!(c.classes.classes[0].class, crate::class::ClassType::Wizard);
        assert_eq!(c.classes.classes[0].level, crate::class::Level(1));
        let race = c.race.clone().expect("race set");
        assert_eq!(race.name, "High Elf");
        assert_eq!(race.ability_bonuses.len(), 2, "elf + high-elf bonuses");
        // HP: d6 max + CON mod (14 => +2) = 8.
        assert_eq!(c.health.max, 8, "hp {}", c.health.max);
        // The class row's spellcasting ability landed on the sheet class.
        assert_eq!(c.classes.classes[0].spellcasting_ability, Some(Score::Int));
        // Wizard proficiencies: no armor, no weapons, hand crossbow
        // (from the fixed equipment package? no — from class row: none).
        // SRD wizard class proficiencies are only the two saves + skills.
        assert!(
            c.proficiencies.armor.is_empty() && c.proficiencies.weapons.is_empty(),
            "wizard gets no armor/weapon proficiencies"
        );
        // Class saving-throw proficiencies landed (wizard: INT + WIS).
        assert!(c.saving_throws.int && c.saving_throws.wis);
        assert!(!c.saving_throws.str);
        // Background skills + class skill choices are proficiencies.
        assert!(c.skills.proficiencies.contains(Skill::Insight));
        assert!(c.skills.proficiencies.contains(Skill::Religion));
        assert!(c.skills.proficiencies.contains(Skill::Arcana));
        assert!(c.skills.proficiencies.contains(Skill::History));
        // Level-1 wizard features.
        assert!(c.has_grant("Spellcasting: Wizard"));
        assert!(c.has_grant("Arcane Recovery"));
        // Race traits landed as prose grants.
        assert!(c.has_grant("Darkvision") || c.has_grant("Trance"));
        // Equipment: spellbook (fixed) + quarterstaff (chosen).
        assert!(c.inventory.0.contains_key("Spellbook"));
        assert!(c.inventory.0.contains_key("Quarterstaff"));
        assert!(c.inventory.0.contains_key("Component pouch"));
        // Background gold.
        assert_eq!(c.purse.gp, 15);
        // Spell slots exist for a level-1 full caster.
        assert!(c.meters.meters.contains_key("spell_slot_1"));
        // Starting spells: 3 cantrips prepared + 6 spellbook entries
        // unprepared (the wizard prepares from the spellbook).
        assert_eq!(
            c.spells.spells.len(),
            9,
            "spellbook: {:?}",
            c.spells.spells.keys()
        );
        assert!(
            c.spells.spells["Fire Bolt"].prepared,
            "cantrips stay prepared"
        );
        assert_eq!(c.spells.spells["Fire Bolt"].level, 0);
        assert!(
            !c.spells.spells["Magic Missile"].prepared,
            "spellbook entries start unprepared"
        );
    }

    #[test]
    fn spec_from_draft_freezes_the_wizard_recipe() {
        // The workshop branches from the spec stored on the sheet, so
        // the wizard's draft must survive a spec round trip: draft ->
        // spec -> draft -> character must match the direct build.
        use crate::build::execute::{spec_from_draft, spec_to_draft};
        let corpus = test_corpus();
        let d = wizard_draft();
        let spec = spec_from_draft(&corpus, &d).expect("complete draft yields a spec");
        assert_eq!(spec.classes.len(), 1);
        assert_eq!(spec.classes[0].class, "wizard");
        let via_draft = build_character(&corpus, &d).expect("draft builds");
        let d2 = spec_to_draft(&corpus, &spec).expect("spec resolves back to a draft");
        let via_spec = build_character(&corpus, &d2).expect("resolved draft builds");
        assert_eq!(via_draft.name, via_spec.name);
        assert_eq!(via_draft.classes, via_spec.classes);
        assert_eq!(via_draft.ability_scores, via_spec.ability_scores);
        assert_eq!(via_draft.skills, via_spec.skills);
        assert_eq!(via_draft.armor_class, via_spec.armor_class);
        assert_eq!(via_draft.spells, via_spec.spells);
        assert_eq!(via_draft.inventory, via_spec.inventory);
    }

    #[test]
    fn spec_from_sheet_excludes_subclass_expanded_spells() {
        use crate::build::execute::{execute_build, spec_from_sheet};
        // Fiend warlock: burning-hands and command are engine-granted
        // expanded spells (grant_subclass_spells), not spec picks —
        // the reconstruction must not fold them into `known` or the
        // Levels-row budget double-counts them (live bug 2026-12-04:
        // clockwork-soul Aldric's branch refused to build).
        let c = test_corpus();
        let spec = BuildSpec {
            name: "Warlocky".into(),
            race: "human".into(),
            classes: vec![ClassEntry {
                class: "warlock".into(),
                levels: 2,
                subclass: Some("fiend".into()),
            }],
            background: "acolyte".into(),
            scores: [
                ("str", 8),
                ("dex", 14),
                ("con", 14),
                ("int", 13),
                ("wis", 12),
                ("cha", 15),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            choices: Choices {
                skills: ["arcana", "deception"].map(String::from).to_vec(),
                languages: ["elven", "dwarven", "orc"].map(String::from).to_vec(),
                equipment: [
                    "crossbow-light",
                    "component-pouch",
                    "scholars-pack",
                    "quarterstaff",
                    "emblem",
                ]
                .map(String::from)
                .to_vec(),
                ..Default::default()
            },
            spells: SpellPicks {
                cantrips: ["eldritch-blast", "minor-illusion"]
                    .map(String::from)
                    .to_vec(),
                known: ["charm-person", "hellish-rebuke", "unseen-servant"]
                    .map(String::from)
                    .to_vec(),
                ..Default::default()
            },
            progression: Progression {
                levels: vec![LevelChoice {
                    level: 2,
                    features: [
                        "Eldritch Invocation: Agonizing Blast",
                        "Eldritch Invocation: Fiendish Vigor",
                    ]
                    .map(String::from)
                    .to_vec(),
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Default::default()
        };
        let sheet = execute_build(&c, &spec, Some(7)).expect("fiend warlock builds");
        assert!(
            sheet
                .spells
                .spells
                .values()
                .any(|sp| sp.name.eq_ignore_ascii_case("burning hands")),
            "expanded spells land on the sheet"
        );
        let rec = spec_from_sheet(&c, &sheet).expect("reconstructable");
        assert_eq!(
            rec.spells.known.len(),
            3,
            "expanded spells are engine-granted, not spec picks: {:?}",
            rec.spells.known
        );
        let sheet2 = execute_build(&c, &rec, Some(7)).expect("reconstruction rebuilds");
        let d = crate::sheet::diff::diff_characters(&sheet, &sheet2);
        assert!(d.is_empty(), "rebuild matches: {d:?}");
    }

    #[test]
    fn spec_from_sheet_caps_equipment_picks_and_skips_the_fixed_package() {
        use crate::build::execute::{execute_build, spec_from_sheet};
        // The sorcerer's fixed package is a dagger; the player's prompt
        // pick was a quarterstaff. The reconstruction must not read the
        // automatic dagger (or a second simple weapon) as a prompt pick
        // — over-full pick lists fail validation (live bug 2026-12-04:
        // Aldric's spear).
        let c = test_corpus();
        let spec = BuildSpec {
            name: "Sorcina".into(),
            race: "human".into(),
            classes: vec![ClassEntry {
                class: "sorcerer".into(),
                levels: 1,
                subclass: Some("draconic".into()),
            }],
            background: "acolyte".into(),
            scores: [
                ("str", 8),
                ("dex", 13),
                ("con", 14),
                ("int", 13),
                ("wis", 12),
                ("cha", 15),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
            choices: Choices {
                skills: ["arcana", "persuasion"].map(String::from).to_vec(),
                languages: ["elven", "dwarven", "orc"].map(String::from).to_vec(),
                equipment: [
                    "quarterstaff",
                    "component-pouch",
                    "dungeoneers-pack",
                    "emblem",
                ]
                .map(String::from)
                .to_vec(),
                ..Default::default()
            },
            spells: SpellPicks {
                cantrips: ["fire-bolt", "light", "mage-hand", "minor-illusion"]
                    .map(String::from)
                    .to_vec(),
                known: ["mage-armor", "shield"].map(String::from).to_vec(),
                ..Default::default()
            },
            ..Default::default()
        };
        let sheet = execute_build(&c, &spec, Some(7)).expect("sorcerer builds");
        let rec = spec_from_sheet(&c, &sheet).expect("reconstructable");
        assert_eq!(
            rec.choices.equipment,
            [
                "quarterstaff",
                "component-pouch",
                "dungeoneers-pack",
                "emblem"
            ]
            .map(String::from)
            .to_vec(),
            "fixed-package dagger never a pick; one match per prompt"
        );
        let sheet2 = execute_build(&c, &rec, Some(7)).expect("reconstruction rebuilds");
        assert!(
            crate::sheet::diff::diff_characters(&sheet, &sheet2).is_empty(),
            "rebuild matches"
        );
    }

    #[test]
    fn spec_from_sheet_reconstructs_a_rebuildable_recipe() {
        // A sheet predating the workshop carries no spec; the Planner
        // reconstructs one from the sheet + corpus and re-executes it.
        // The rebuilt character must match on everything the spec
        // claims to carry: identity, scores, class stack, skills, AC,
        // spells, and feats.
        use crate::build::execute::{execute_build, spec_from_sheet};
        let corpus = test_corpus();
        let c = build_character(&corpus, &wizard_draft()).expect("builds");
        let spec = spec_from_sheet(&corpus, &c).expect("wizard sheet reconstructs");
        assert_eq!(spec.race, "elf");
        assert_eq!(spec.subrace.as_deref(), Some("high-elf"));
        assert_eq!(spec.classes[0].class, "wizard");
        let rebuilt = execute_build(&corpus, &spec, Some(7)).expect("rebuilds");
        assert_eq!(rebuilt.name, c.name);
        assert_eq!(rebuilt.classes, c.classes);
        assert_eq!(rebuilt.ability_scores, c.ability_scores);
        assert_eq!(rebuilt.skills.proficiencies, c.skills.proficiencies);
        assert_eq!(rebuilt.armor_class, c.armor_class);
        assert_eq!(rebuilt.spells, c.spells);
        assert_eq!(rebuilt.languages, c.languages);
    }

    #[test]
    fn incomplete_drafts_are_rejected_with_a_reason() {
        let corpus = test_corpus();
        let d = Draft::default();
        let e = build_character(&corpus, &d).unwrap_err().to_string();
        assert!(e.contains("no name"), "{e}");
        let mut d = wizard_draft();
        d.scores[3] = None;
        let e = build_character(&corpus, &d).unwrap_err().to_string();
        assert!(e.contains("six scores"), "{e}");
    }

    const WIZARD_SPEC: &str = r#"{
        "name": "Elaria",
        "race": "elf",
        "subrace": "high-elf",
        "background": "sage",
        "classes": [{"class": "wizard", "levels": 5, "subclass": "school-of-evocation"}],
        "scores": {"str": 8, "dex": 14, "con": 12, "int": 16, "wis": 13, "cha": 10},
        "choices": {"skills": ["arcana", "history"]},
        "spells": {"cantrips": ["fire-bolt"], "known": ["magic-missile"]},
        "progression": {
            "hp": "fixed",
            "levels": [{"level": 4, "feat": "war-caster"}]
        }
    }"#;

    #[test]
    fn build_spec_round_trips_and_validates() {
        let spec: BuildSpec = serde_json::from_str(WIZARD_SPEC).expect("parses");
        assert_eq!(spec.validate(), Vec::<String>::new());
        let back = serde_json::to_string(&spec).expect("serializes");
        let spec2: BuildSpec = serde_json::from_str(&back).expect("re-parses");
        assert_eq!(spec, spec2);
    }

    #[test]
    fn build_spec_validation_names_every_problem() {
        let bad = BuildSpec::default().validate();
        assert!(bad.iter().any(|b| b.contains("name")), "{bad:?}");
        assert!(bad.iter().any(|b| b.contains("classes")), "{bad:?}");
        assert!(
            bad.iter().any(|b| b.contains("six keys")),
            "scores complaint names the missing keys: {bad:?}"
        );

        let mut spec: BuildSpec = serde_json::from_str(WIZARD_SPEC).unwrap();
        spec.progression.levels = vec![
            LevelChoice {
                level: 4,
                feat: Some("war-caster".into()),
                asi: [("int".into(), 1)].into_iter().collect(),
                features: Default::default(),
                replace_features: Default::default(),
            },
            LevelChoice {
                level: 4,
                feat: None,
                asi: Default::default(),
                features: Default::default(),
                replace_features: Default::default(),
            },
        ];
        let bad = spec.validate();
        assert!(
            bad.iter().any(|b| b.contains("either feat or asi")),
            "{bad:?}"
        );
        assert!(bad.iter().any(|b| b.contains("listed twice")), "{bad:?}");
        assert!(bad.iter().any(|b| b.contains("sum to 1")), "{bad:?}");
    }
}

#[cfg(all(test, feature = "serde"))]
mod companion_refresh_tests {
    use super::*;
    use crate::database::companion::{ActionKind, DatabaseCompanion, StatTerm, SummonRule};
    use crate::database::reference::Reference;
    use crate::sheet::class::ClassType;
    use crate::sheet::companion::CompanionStats;
    use crate::sheet::feature::{Effect, Feature};
    use crate::sheet::{AbilityScores, HitPoints};

    fn drake_corpus() -> Corpus {
        let mut corpus = Corpus::default();
        corpus.companions.push(DatabaseCompanion {
            index: "drake-companion".into(),
            name: "Drake Companion".into(),
            class: Reference {
                index: "ranger".into(),
                name: "Ranger".into(),
                url: "/api/2014/classes/ranger".into(),
            },
            level: 3,
            ac: vec![StatTerm::Flat(14), StatTerm::OwnerProficiency],
            hp: vec![StatTerm::Flat(5), StatTerm::OwnerClassLevel { per: 5 }],
            actions: vec![crate::database::companion::CompanionAction {
                name: "Drake's Breath".into(),
                desc: String::new(),
                meter: Some("Drake's Breath".into()),
                at_level: Some(11),
                ..Default::default()
            }],
            summon: Some(SummonRule {
                action: ActionKind::Action,
                range_ft: 30,
                meter: Some("Summon Drake".into()),
                slot_override: Some(1),
                recreate_on_long_rest: false,
            }),
            meters: vec![
                crate::sheet::meter::Meter::new("Summon Drake".into(), 1, Default::default()),
                crate::sheet::meter::Meter::new("Drake's Breath".into(), 1, Default::default()),
            ],
            ..Default::default()
        });
        corpus.build_indexes();
        corpus
    }

    fn drakewarden(level: i64) -> Character {
        let mut c = Character::new(
            "Warden".into(),
            level,
            HitPoints {
                current: 60,
                max: 60,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Ranger,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class("ranger");
        c.classes.classes[0].level = crate::sheet::class::Level(level);
        c.sync_proficiency_bonus();
        c.features.inner.push(Feature {
            roll_triggers: Vec::new(),
            name: "Drake Companion".into(),
            source: None,
            effects: vec![Effect::Companion {
                index: "drake-companion".into(),
            }],
        });
        c
    }

    #[test]
    fn granting_the_feature_seeds_the_companion_with_open_meters_only() {
        let corpus = drake_corpus();
        let mut c = drakewarden(8);
        assert!(refresh_companions(&corpus, &mut c).is_empty());
        let drake = c.companion("drake-companion").expect("seeded");
        assert_eq!(drake.damage_taken, 0, "a fresh companion is unwounded");
        let stats = CompanionStats::compute(
            &corpus,
            corpus.companion("drake-companion").unwrap(),
            drake,
            &c,
        );
        assert_eq!((stats.hp_max, stats.hp_current), (45, 45));
        assert!(
            !drake.summoned,
            "summon-gated: off the field until summoned"
        );
        assert!(drake.meters.meters.contains_key("Summon Drake"));
        assert!(
            !drake.meters.meters.contains_key("Drake's Breath"),
            "the breath meter belongs to drakewarden 11"
        );
        refresh_companions(&corpus, &mut c);
        assert_eq!(c.companions.companions.len(), 1, "refresh is idempotent");
    }

    #[test]
    fn leveling_up_grows_the_pool_and_unlocks_the_gated_meter() {
        let corpus = drake_corpus();
        let mut c = drakewarden(8);
        refresh_companions(&corpus, &mut c);
        c.classes.classes[0].level = crate::sheet::class::Level(11);
        c.sync_proficiency_bonus();
        refresh_companions(&corpus, &mut c);
        let drake = c.companion("drake-companion").expect("still there");
        let stats = CompanionStats::compute(
            &corpus,
            corpus.companion("drake-companion").unwrap(),
            drake,
            &c,
        );
        assert_eq!((stats.hp_max, stats.hp_current), (60, 60), "5 + 5 x 11");
        assert!(drake.meters.meters.contains_key("Drake's Breath"));
    }

    #[test]
    fn leveling_down_shrinks_the_derived_pool() {
        let corpus = drake_corpus();
        let mut c = drakewarden(11);
        refresh_companions(&corpus, &mut c);
        c.classes.classes[0].level = crate::sheet::class::Level(8);
        c.sync_proficiency_bonus();
        refresh_companions(&corpus, &mut c);
        let drake = c.companion("drake-companion").unwrap();
        let stats = CompanionStats::compute(
            &corpus,
            corpus.companion("drake-companion").unwrap(),
            drake,
            &c,
        );
        assert_eq!(
            (stats.hp_max, stats.hp_current),
            (45, 45),
            "the pool follows the owner down"
        );
    }

    #[test]
    fn revoking_the_grant_prunes_the_companion() {
        let corpus = drake_corpus();
        let mut c = drakewarden(8);
        refresh_companions(&corpus, &mut c);
        c.features.inner.clear();
        refresh_companions(&corpus, &mut c);
        assert!(c.companions.companions.is_empty());
    }

    #[test]
    fn a_grant_with_no_definition_row_is_reported() {
        let corpus = Corpus::default();
        let mut c = drakewarden(8);
        let missing = refresh_companions(&corpus, &mut c);
        assert_eq!(missing, vec!["drake-companion".to_string()]);
    }

    #[test]
    fn a_chosen_companion_resolves_from_choices_companions() {
        // The TCE primal companion: the feature offers three blocks and
        // the spec names one. The pick materializes as a concrete grant,
        // so refresh/prune provenance needs no special case.
        use crate::sheet::feature::{Effect, Feature};
        let mut corpus = Corpus::default();
        for (idx, name) in [
            ("beast-of-the-land", "Beast of the Land"),
            ("beast-of-the-sky", "Beast of the Sky"),
        ] {
            corpus
                .companions
                .push(crate::database::companion::DatabaseCompanion {
                    index: idx.into(),
                    name: name.into(),
                    class: crate::database::reference::Reference {
                        index: "ranger".into(),
                        name: "Ranger".into(),
                        url: "/api/2014/classes/ranger".into(),
                    },
                    level: 3,
                    ac: vec![StatTerm::Flat(13), StatTerm::OwnerProficiency],
                    hp: vec![StatTerm::Flat(5), StatTerm::OwnerClassLevel { per: 5 }],
                    ..Default::default()
                });
        }
        corpus.build_indexes();

        let mut c = drakewarden(8);
        c.features.inner.clear();
        c.features.inner.push(Feature {
            roll_triggers: Vec::new(),
            name: "Primal Companion".into(),
            source: None,
            effects: vec![Effect::CompanionChoice {
                options: vec!["beast-of-the-land".into(), "beast-of-the-sky".into()],
            }],
        });

        // No pick yet: the error names the options.
        let spec = BuildSpec {
            name: "Warden".into(),
            ..Default::default()
        };
        let err = resolve_companion_choices(&corpus, &mut c, &spec)
            .expect_err("an unnamed companion choice must fail");
        assert!(
            err.to_string()
                .contains("beast-of-the-land, beast-of-the-sky"),
            "{err}"
        );

        // A display name resolves as well as an index, and only once.
        let spec = BuildSpec {
            name: "Warden".into(),
            choices: Choices {
                companions: vec!["Beast of the Sky".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        resolve_companion_choices(&corpus, &mut c, &spec).expect("the pick resolves");
        resolve_companion_choices(&corpus, &mut c, &spec).expect("idempotent");
        assert_eq!(c.companion_grants(), vec!["beast-of-the-sky".to_string()]);
        refresh_companions(&corpus, &mut c);
        let sky = c.companion("beast-of-the-sky").expect("seeded");
        let stats = CompanionStats::compute(
            &corpus,
            corpus.companion("beast-of-the-sky").unwrap(),
            sky,
            &c,
        );
        assert_eq!((stats.ac, stats.hp_max), (16, 45), "13 + PB, 5 + 5 x 8");
    }

    /// A wizard sheet at `level`, no features.
    fn wizard(level: i64) -> Character {
        let mut c = Character::new(
            "Wizard".into(),
            level,
            HitPoints {
                current: 9,
                max: 9,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Wizard,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class("wizard");
        c.classes.classes[0].level = crate::sheet::class::Level(level);
        c.sync_proficiency_bonus();
        c
    }

    /// A spell-granted familiar (owl block) and a 3rd-level spell's thrall
    /// (zombie block), each backed by a monster row.
    fn spell_corpus() -> Corpus {
        let mut corpus = Corpus::default();
        let wizard_ref = crate::database::reference::Reference {
            index: "wizard".into(),
            name: "Wizard".into(),
            url: "/api/2014/classes/wizard".into(),
        };
        for (index, level, school) in [
            ("find-familiar", 1, "Conjuration"),
            ("raise-dead", 3, "Necromancy"),
        ] {
            corpus.spells.push(crate::database::spell::DatabaseSpell {
                index: index.into(),
                name: index.into(),
                level,
                school: crate::database::spell::School {
                    index: school.to_ascii_lowercase(),
                    name: school.into(),
                    url: String::new(),
                },
                classes: vec![crate::database::spell::Class {
                    index: "wizard".into(),
                    name: "Wizard".into(),
                    url: "/api/2014/classes/wizard".into(),
                }],
                ..Default::default()
            });
        }
        for (index, ac, hp, fly) in [("owl", 11, 1, Some("60 ft.")), ("zombie", 8, 22, None)] {
            let mut speed = std::collections::BTreeMap::new();
            speed.insert(
                "walk".into(),
                crate::database::monster::RawScalar("20 ft.".into()),
            );
            if let Some(f) = fly {
                speed.insert("fly".into(), crate::database::monster::RawScalar(f.into()));
            }
            corpus
                .monsters
                .push(crate::database::monster::DatabaseMonster {
                    index: index.into(),
                    name: index.into(),
                    size: "Tiny".into(),
                    r#type: "beast".into(),
                    armor_class: vec![crate::database::monster::MonsterArmorClass {
                        r#type: "natural".into(),
                        value: ac,
                        ..Default::default()
                    }],
                    hit_points: hp,
                    speed,
                    ..Default::default()
                });
        }
        for (index, spell, monster, at) in [
            ("familiar-owl", "find-familiar", "owl", 1),
            ("thrall-zombie", "raise-dead", "zombie", 5),
        ] {
            corpus
                .companions
                .push(crate::database::companion::DatabaseCompanion {
                    index: index.into(),
                    name: index.into(),
                    class: wizard_ref.clone(),
                    level: at,
                    spell: Some(spell.into()),
                    stat_block: crate::database::companion::StatBlock::Monster(monster.into()),
                    cannot_attack: spell == "find-familiar",
                    summon: Some(crate::database::companion::SummonRule {
                        action: crate::database::companion::ActionKind::Action,
                        range_ft: 30,
                        meter: None,
                        slot_override: None,
                        recreate_on_long_rest: false,
                    }),
                    ..Default::default()
                });
        }
        corpus.build_indexes();
        corpus
    }

    fn pick(names: &[&str]) -> BuildSpec {
        BuildSpec {
            name: "W".into(),
            choices: Choices {
                companions: names.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    /// The restricted Pact of the Chain form, and the wizard's own form,
    /// both spell-granted by find familiar.
    fn pact_corpus() -> Corpus {
        let mut corpus = spell_corpus();
        let wizard_ref = crate::database::reference::Reference {
            index: "wizard".into(),
            name: "Wizard".into(),
            url: "/api/2014/classes/wizard".into(),
        };
        for (index, ac, hp, fly) in [("imp", 13, 10, Some("40 ft.")), ("cat", 12, 2, None)] {
            let mut speed = std::collections::BTreeMap::new();
            speed.insert(
                "walk".to_string(),
                crate::database::monster::RawScalar("20 ft.".into()),
            );
            if let Some(f) = fly {
                speed.insert(
                    "fly".to_string(),
                    crate::database::monster::RawScalar(f.into()),
                );
            }
            corpus
                .monsters
                .push(crate::database::monster::DatabaseMonster {
                    index: index.into(),
                    name: index.into(),
                    size: "Tiny".into(),
                    r#type: if index == "imp" { "fiend" } else { "beast" }.into(),
                    armor_class: vec![crate::database::monster::MonsterArmorClass {
                        r#type: "natural".into(),
                        value: ac,
                        ..Default::default()
                    }],
                    hit_points: hp,
                    speed,
                    ..Default::default()
                });
        }
        for (index, monster, gate) in [
            ("familiar-imp", "imp", Some("Pact of the Chain")),
            ("familiar-cat", "cat", None),
        ] {
            corpus
                .companions
                .push(crate::database::companion::DatabaseCompanion {
                    index: index.into(),
                    name: index.into(),
                    class: wizard_ref.clone(),
                    level: 1,
                    spell: Some("find-familiar".into()),
                    stat_block: crate::database::companion::StatBlock::Monster(monster.into()),
                    cast_via: vec!["Pact of the Chain".into()],
                    requires_feature: gate.map(str::to_string),
                    spirit_choice: true,
                    cannot_attack: true,
                    ..Default::default()
                });
        }
        if let Some(owl) = corpus
            .companions
            .iter_mut()
            .find(|d| d.index == "familiar-owl")
        {
            owl.spirit_choice = true;
            owl.cast_via = vec!["Pact of the Chain".into()];
        }
        corpus.build_indexes();
        corpus
    }

    /// Warlock at `level` holding Pact of the Chain (a named feature pick
    /// at 3rd level in the build flow).
    fn chain_warlock(level: i64) -> Character {
        let mut c = Character::new(
            "Warlock".into(),
            level,
            HitPoints {
                current: 18,
                max: 18,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Warlock,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class("warlock");
        c.classes.classes[0].level = crate::sheet::class::Level(level);
        c.sync_proficiency_bonus();
        c.features.inner.push(Feature {
            roll_triggers: Vec::new(),
            name: "Pact of the Chain".into(),
            source: None,
            effects: vec![],
        });
        c
    }

    #[test]
    fn a_restricted_familiar_form_is_closed_to_everyone_else() {
        let corpus = pact_corpus();

        // A wizard can cast the ritual but never sees the imp.
        let wiz = wizard(1);
        let imp = corpus.companion("familiar-imp").unwrap();
        assert!(
            !companion_available(&corpus, &wiz, imp),
            "the imp form belongs to a warlock with Pact of the Chain"
        );
        assert!(companion_available(
            &corpus,
            &wiz,
            corpus.companion("familiar-owl").unwrap()
        ));

        // The warlock has no spellcasting list, but the invocation is the
        // casting route and Pact Magic supplies the slot.
        let war = chain_warlock(3);
        assert!(
            companion_available(&corpus, &war, imp),
            "Pact of the Chain grants both the casting and the form"
        );
        let mut war = war;
        resolve_companion_choices(&corpus, &mut war, &pick(&["familiar-imp"]))
            .expect("the pick seeds");
        refresh_companions(&corpus, &mut war);
        let imp_c = war.companion("familiar-imp").expect("seeded");
        let stats = CompanionStats::compute(&corpus, imp, imp_c, &war);
        assert_eq!((stats.ac, stats.hp_max, stats.fly), (13, 10, Some(40)));
        // The block says fiend, and no spirit choice is recorded yet, so
        // the printed type stands.
        assert_eq!(stats.creature_type, "fiend");
    }

    #[test]
    fn a_familiar_can_adopt_a_new_form_and_a_new_spirit_type() {
        let corpus = pact_corpus();
        let mut c = wizard(2);
        resolve_companion_choices(&corpus, &mut c, &pick(&["familiar-owl"])).expect("seeded");
        refresh_companions(&corpus, &mut c);

        // Recasting with a different form: one familiar at a time, the
        // block swaps, and the old body's wounds go with it.
        c.companions
            .companions
            .iter_mut()
            .find(|x| x.index == "familiar-owl")
            .expect("seeded")
            .damage_taken = 1;
        change_familiar_form(&corpus, &mut c, "familiar-imp")
            .expect_err("a wizard never gains the imp form");
        change_familiar_form(&corpus, &mut c, "familiar-cat").expect("the cat is a normal form");
        assert!(
            c.companion("familiar-owl").is_none(),
            "one familiar at a time"
        );
        // The type is the caster's choice each time the spell is cast.
        choose_familiar_type(&corpus, &mut c, "familiar-cat", Some("fiend"))
            .expect("fiend is one of the three");
        let cat = c.companion("familiar-cat").expect("reshaped");
        assert_eq!(cat.damage_taken, 0, "a new body, a new pool");
        let def = corpus.companion("familiar-cat").unwrap();
        let stats = CompanionStats::compute(&corpus, def, cat, &c);
        assert_eq!(stats.creature_type, "Fiend");
        assert_eq!(stats.size, "Tiny");
        choose_familiar_type(&corpus, &mut c, "familiar-cat", Some("aberration"))
            .expect_err("the spell offers celestial, fey, or fiend");
    }

    #[test]
    fn a_familiar_arrives_only_when_the_build_names_it() {
        // Spell-granted minions are opt-in: find familiar is on every
        // wizard's list, but a wizard who has never cast the ritual has
        // no familiar, and the engine must not invent one.
        let corpus = spell_corpus();
        let mut c = wizard(1);
        resolve_companion_choices(&corpus, &mut c, &pick(&[]))
            .expect("no pick is not an error for a spell-granted minion");
        assert!(
            c.companions.companions.is_empty(),
            "no ritual cast, no familiar"
        );

        resolve_companion_choices(&corpus, &mut c, &pick(&["familiar-owl"]))
            .expect("the pick seeds");
        refresh_companions(&corpus, &mut c);
        let owl = c.companion("familiar-owl").expect("seeded");
        assert_eq!(owl.spell.as_deref(), Some("find-familiar"));
        assert!(owl.summoned, "a dismissed familiar reappears for free");

        let def = corpus.companion("familiar-owl").unwrap();
        let stats = CompanionStats::compute(&corpus, def, owl, &c);
        assert_eq!(
            (stats.ac, stats.hp_max, stats.fly),
            (11, 1, Some(60)),
            "the owl's block, not an invented familiar"
        );
        assert!(
            crate::sheet::companion::actions_available(&corpus, def, owl, &c).is_empty(),
            "a familiar can't attack, so the owl's Bite stays off the sheet"
        );
    }

    #[test]
    fn a_spell_granted_companion_is_pruned_when_its_spell_goes_out_of_reach() {
        let corpus = spell_corpus();
        let mut c = wizard(5);
        resolve_companion_choices(&corpus, &mut c, &pick(&["thrall-zombie"]))
            .expect("a 3rd-level spell is castable at wizard 5");
        assert!(c.companion("thrall-zombie").is_some());

        // Level down past the slot and the thrall is gone: the spell, not
        // a class feature, is what keeps it in service.
        c.classes.classes[0].level = crate::sheet::class::Level(3);
        c.sync_proficiency_bonus();
        refresh_companions(&corpus, &mut c);
        assert!(c.companion("thrall-zombie").is_none(), "no 3rd-level slot");
    }

    #[test]
    fn a_wounded_companion_stays_wounded_by_the_same_amount() {
        // Storing damage rather than current hit points is what makes a
        // level-up safe: the pool grows, the wound stays the same size.
        let corpus = drake_corpus();
        let mut c = drakewarden(8);
        refresh_companions(&corpus, &mut c);
        c.companions
            .get_mut("drake-companion")
            .expect("seeded")
            .damage_taken = 10;
        c.classes.classes[0].level = crate::sheet::class::Level(11);
        c.sync_proficiency_bonus();
        refresh_companions(&corpus, &mut c);
        let drake = c.companion("drake-companion").unwrap();
        let stats = CompanionStats::compute(
            &corpus,
            corpus.companion("drake-companion").unwrap(),
            drake,
            &c,
        );
        assert_eq!((stats.hp_max, stats.hp_current), (60, 50));
    }

    #[test]
    fn stored_state_keeps_hp_and_meters_but_no_derived_numbers() {
        let corpus = drake_corpus();
        let mut c = drakewarden(8);
        refresh_companions(&corpus, &mut c);
        let json = serde_json::to_string(&c).expect("sheet serializes");
        assert!(json.contains("\"damage_taken\":0"), "{json}");
        assert!(!json.contains("\"ac\":"), "AC is derived, never stored");
        let back: Character = serde_json::from_str(&json).expect("round trip");
        assert_eq!(back.companions, c.companions);
    }

    fn chain_corpus() -> Corpus {
        let mut corpus = pact_corpus();
        corpus
            .features
            .push(crate::database::feature::DatabaseFeature {
                index: "pact-of-the-chain".into(),
                name: "Pact of the Chain".into(),
                level: 3,
                spells: vec![crate::database::traits::TraitSpellGroup {
                    prerequisite: crate::database::traits::TraitSpellPrereq {
                        index: 3,
                        type_field: "level".into(),
                    },
                    spells: vec![crate::database::traits::TraitSpellRef {
                        index: "find-familiar".into(),
                        name: "Find Familiar".into(),
                    }],
                    prepared: true,
                }],
                ..Default::default()
            });
        corpus.build_indexes();
        corpus
    }

    fn warlock_sheet(level: i64) -> Character {
        let mut c = Character::new(
            "Chain".into(),
            level,
            HitPoints {
                current: 27,
                max: 27,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Warlock,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class("warlock");
        c.classes.classes[0].level = crate::sheet::class::Level(level);
        c.sync_proficiency_bonus();
        c.features.inner.push(Feature {
            roll_triggers: Vec::new(),
            name: "Pact of the Chain".into(),
            source: None,
            effects: vec![],
        });
        c
    }

    /// animate dead (two thrall rows sharing one 4-creature control cap)
    /// plus a concentration summon, on top of the familiar fixture.
    fn horde_corpus() -> Corpus {
        let mut corpus = pact_corpus();
        for (index, level, concentration) in [("animate-dead", 3, false), ("bind-spirit", 3, true)]
        {
            if corpus.spells.iter().any(|s| s.index == index) {
                continue;
            }
            corpus.spells.push(crate::database::spell::DatabaseSpell {
                index: index.into(),
                name: index.into(),
                level,
                concentration,
                school: crate::database::spell::School {
                    index: "necromancy".into(),
                    name: "Necromancy".into(),
                    url: String::new(),
                },
                classes: vec![crate::database::spell::Class {
                    index: "wizard".into(),
                    name: "Wizard".into(),
                    url: "/api/2014/classes/wizard".into(),
                }],
                ..Default::default()
            });
        }
        if !corpus.monsters.iter().any(|m| m.index == "skeleton") {
            let mut speed = std::collections::BTreeMap::new();
            speed.insert(
                "walk".into(),
                crate::database::monster::RawScalar("30 ft.".into()),
            );
            corpus
                .monsters
                .push(crate::database::monster::DatabaseMonster {
                    index: "skeleton".into(),
                    name: "Skeleton".into(),
                    size: "Medium".into(),
                    r#type: "undead".into(),
                    armor_class: vec![crate::database::monster::MonsterArmorClass {
                        value: 13,
                        ..Default::default()
                    }],
                    hit_points: 13,
                    speed,
                    ..Default::default()
                });
        }
        for (index, monster, cap, spell) in [
            ("animate-dead-zombie", "zombie", Some(4), "animate-dead"),
            ("animate-dead-skeleton", "skeleton", Some(4), "animate-dead"),
            ("bound-spirit", "skeleton", None, "bind-spirit"),
        ] {
            corpus
                .companions
                .push(crate::database::companion::DatabaseCompanion {
                    index: index.into(),
                    name: index.into(),
                    class: crate::database::reference::Reference {
                        index: "wizard".into(),
                        name: "Wizard".into(),
                        url: "/api/2014/classes/wizard".into(),
                    },
                    level: 3,
                    spell: Some(spell.into()),
                    stat_block: crate::database::companion::StatBlock::Monster(monster.into()),
                    max_count: cap,
                    command: crate::database::companion::CommandRule::BonusActionCommand {
                        range_ft: 60,
                    },
                    ..Default::default()
                });
        }
        corpus.build_indexes();
        corpus
    }

    fn horde_wizard(level: i64) -> Character {
        let mut c = Character::new(
            "Necromancer".into(),
            level,
            HitPoints {
                current: 30,
                max: 30,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Wizard,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class("wizard");
        c.classes.classes[0].level = crate::sheet::class::Level(level);
        c.sync_proficiency_bonus();
        c.sync_spell_slots();
        c
    }

    #[test]
    fn thralls_stack_one_casting_at_a_time_and_stop_at_the_control_cap() {
        let corpus = horde_corpus();
        // Wizard 17 is where the class table finally gives four 3rd-level
        // slots, so the rule's cap is what stops the fifth casting.
        // The PHB full-caster table never gives a single caster four
        // 3rd-level slots, so the cap test opens the pool wide: the rule,
        // not the slot count, must be what stops the fifth creature.
        let mut c = horde_wizard(17);
        c.spell_slots_override = Some(vec![0, 0, 9]);
        c.sync_spell_slots();
        for expected in 1..=4 {
            let n = cast_minion_spell(&corpus, &mut c, "animate-dead-zombie", 1)
                .expect("a casting animates one corpse");
            assert_eq!(n, expected, "one creature per casting");
        }
        // The cap is the SPELL's rule, not the row's: a skeleton hits the
        // same ceiling of four, even though the zombie row is the full one.
        let err = cast_minion_spell(&corpus, &mut c, "animate-dead-skeleton", 1)
            .expect_err("five thralls is past the rule");
        assert!(
            err.to_string().contains("up to 4"),
            "the error names the cap: {err}"
        );
        assert_eq!(
            c.companions.companions.iter().map(|x| x.count).sum::<i64>(),
            4,
            "one row, four creatures"
        );
        assert_eq!(
            c.companions.companions.len(),
            1,
            "the horde is a count, not rows"
        );
    }

    #[test]
    fn the_slot_runs_out_before_the_rule_does_and_release_gives_it_back() {
        let corpus = horde_corpus();
        // Two 3rd-level slots, whatever the class table says at this
        // level: the point is that the slot pool, not the rule's cap of
        // four, is what refuses the next creature.
        let mut c = horde_wizard(9);
        c.spell_slots_override = Some(vec![0, 0, 2]);
        c.sync_spell_slots();
        cast_minion_spell(&corpus, &mut c, "animate-dead-zombie", 2).expect("two corpses");
        let err = cast_minion_spell(&corpus, &mut c, "animate-dead-zombie", 1)
            .expect_err("the third creature has no slot to pay for it");
        assert!(err.to_string().contains("spell slot"), "{err}");
        assert_eq!(
            release_minion(&corpus, &mut c, "animate-dead-zombie", 1).expect("release"),
            1
        );
        assert_eq!(
            release_minion(&corpus, &mut c, "animate-dead-zombie", 1).expect("last"),
            0
        );
        assert!(
            c.companions.companions.is_empty(),
            "the row goes with the last thrall"
        );
    }

    #[test]
    fn a_maintenance_casting_covers_up_to_the_cap_and_no_further() {
        let corpus = horde_corpus();
        let mut c = horde_wizard(17);
        c.spell_slots_override = Some(vec![0, 0, 4]);
        c.sync_spell_slots();
        cast_minion_spell(&corpus, &mut c, "animate-dead-zombie", 3).expect("three thralls");
        let covered = reassert_control(&corpus, &mut c, "animate-dead").expect("reassert");
        assert_eq!(covered, 3, "the maintenance casting covers the horde");
        assert_eq!(
            release_minion(&corpus, &mut c, "animate-dead-zombie", 2).expect("release"),
            1,
            "the horde shrinks by what actually left"
        );
        let err = reassert_control(&corpus, &mut c, "animate-dead")
            .expect_err("every 3rd-level slot is spent");
        assert!(err.to_string().contains("spell slot"), "{err}");
    }

    #[test]
    fn a_concentration_summon_leaves_when_the_concentration_breaks() {
        let corpus = horde_corpus();
        let mut c = horde_wizard(9);
        cast_minion_spell(&corpus, &mut c, "bound-spirit", 1).expect("summoned");
        assert!(
            c.companions.get("bound-spirit").is_some_and(|x| x.summoned),
            "concentration holds it on the field"
        );
        assert_eq!(
            c.concentrating.as_ref().map(|k| k.spell_name.as_str()),
            Some("bind-spirit"),
            "the casting starts concentrating"
        );
        c.end_concentration();
        refresh_companions(&corpus, &mut c);
        assert!(
            c.companions
                .get("bound-spirit")
                .is_some_and(|x| !x.summoned),
            "the spell ended, so the summoning is gone"
        );
    }

    #[test]
    fn a_feat_row_grants_its_spell_group_to_the_sheet() {
        // BUGS.md C (2026-12-12): the Telekinetic feat's Mage Hand
        // cantrip must land on the sheet as a typed spell grant riding
        // the feat row, and prune when the feat goes.
        let mut corpus = spell_corpus();
        corpus.spells.push(crate::database::spell::DatabaseSpell {
            index: "mage-hand".into(),
            name: "Mage Hand".into(),
            level: 0,
            school: crate::database::spell::School {
                index: "conjuration".into(),
                name: "Conjuration".into(),
                url: String::new(),
            },
            classes: vec![crate::database::spell::Class {
                index: "wizard".into(),
                name: "Wizard".into(),
                url: "/api/2014/classes/wizard".into(),
            }],
            ..Default::default()
        });
        corpus.feats.push(crate::database::feat::DatabaseFeat {
            index: "telekinetic-probe".into(),
            name: "Telekinetic Probe".into(),
            spells: vec![crate::database::traits::TraitSpellGroup {
                prerequisite: crate::database::traits::TraitSpellPrereq {
                    index: 1,
                    type_field: "level".into(),
                },
                spells: vec![crate::database::traits::TraitSpellRef {
                    index: "mage-hand".into(),
                    name: "Mage Hand".into(),
                }],
                prepared: false,
            }],
            ..Default::default()
        });
        let mut c = warlock_sheet(3);
        // The real path: feats live on `c.feats`, not `c.features.inner`.
        c.feats.push(crate::sheet::feat::Feat {
            name: "Telekinetic Probe".into(),
            ..Default::default()
        });
        refresh_feature_spell_grants(&corpus, &mut c);
        let mh = c
            .spells
            .spells
            .get("Mage Hand")
            .expect("the feat's cantrip lands on the sheet");
        assert_eq!(mh.from_feature.as_deref(), Some("Telekinetic Probe"));
        c.feats.retain(|f| f.name != "Telekinetic Probe");
        refresh_feature_spell_grants(&corpus, &mut c);
        assert!(
            !c.spells.spells.contains_key("Mage Hand"),
            "the cantrip rode the feat"
        );
    }

    #[test]
    fn a_feature_grants_its_spell_and_loses_it_when_the_feature_does() {
        let corpus = chain_corpus();
        let mut c = warlock_sheet(3);
        // A spell the class learned the ordinary way must never be
        // touched by the feature pass.
        // The gate is checked before the grant: at level 2 the feature
        // row's prereq is not met, so nothing lands.
        c.classes.classes[0].level = crate::sheet::class::Level(2);
        refresh_feature_spell_grants(&corpus, &mut c);
        assert!(
            !c.spells.spells.contains_key("find-familiar"),
            "prereq is character level 3"
        );
        c.classes.classes[0].level = crate::sheet::class::Level(3);

        let other = corpus
            .spells
            .iter()
            .find(|s| s.index == "raise-dead")
            .cloned()
            .expect("a second spell row");
        c.spells.spells.insert(
            other.name.clone(),
            crate::sheet::spells::Spell::try_from_database(other, &c).expect("sheet spell"),
        );

        refresh_feature_spell_grants(&corpus, &mut c);
        let ff = &c.spells.spells["find-familiar"];
        assert!(ff.prepared, "the grant row marks it prepared");
        assert_eq!(ff.from_feature.as_deref(), Some("Pact of the Chain"));
        refresh_feature_spell_grants(&corpus, &mut c);
        assert_eq!(c.spells.spells.len(), 2, "the pass is idempotent");

        // Take the feature away: the grant goes, the class spell stays.
        c.features.inner.clear();
        refresh_feature_spell_grants(&corpus, &mut c);
        assert!(
            !c.spells.spells.contains_key("find-familiar"),
            "the spell rode the feature"
        );
        assert!(
            c.spells.spells.contains_key("raise-dead"),
            "a class-learned spell is never pruned"
        );
        assert_eq!(c.spells.spells["raise-dead"].from_feature, None);
    }
}
