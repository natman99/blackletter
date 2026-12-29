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
mod apply;
pub use apply::*;
mod spec;
pub use spec::*;
#[cfg(test)]
mod tests;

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
