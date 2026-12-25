//! Level-up flow (plan Task 5.2): compute what the next level grants
//! from the corpus `Levels` rows, then apply it to a `Character`.
//!
//! The plan is pure data (roll-vs-fixed HP is the caller's choice);
//! `Character::apply_level_up` mutates the sheet: level, HP, prose
//! feature grants, ASI bumps, and the subclass choice at the class's
//! archetype level.

use crate::database::corpus::Corpus;
use crate::sheet::AbilityScores;
use crate::sheet::class::ClassType;
use crate::sheet::feature::Feature;
use crate::sheet::source::Source;
use crate::sheet::{Character, LevelGrant, Score};

/// What the next level grants for one class in the stack.
#[derive(Debug, Clone, PartialEq)]
pub struct LevelUpPlan {
    /// SRD class index ("fighter").
    pub class_index: String,
    /// The level being entered.
    pub new_level: i64,
    pub hit_die_max: i64,
    /// Fixed HP gain: half the die + 1 + CON modifier (PHB).
    pub hp_fixed: i64,
    /// Feature names granted at this level (corpus rows, display names).
    pub feature_names: Vec<String>,
    /// Charge meters for features whose names carry "(N uses)"
    /// (Action Surge, Indomitable); attached as `Effect::Meter` on
    /// grant.
    pub feature_meters: Vec<crate::sheet::meter::Meter>,
    /// Structured effects carried by the corpus feature rows
    /// (Unarmored Defense's `AbilityAcBonus`, …), keyed by feature name.
    pub feature_effects: Vec<(String, Vec<crate::feature::Effect>)>,
    /// ASI points at this level (2 per ASI; 0 = no ASI here).
    pub asi_points: i32,
    /// Non-empty when this is the class's subclass level and the sheet
    /// has no subclass yet: (subclass index, name) options.
    pub subclass_options: Vec<(String, String)>,
    /// Gain in spells known / cantrips known (known-caster bookkeeping).
    pub spells_known_gain: i32,
    pub cantrips_known_gain: i32,
}

/// Compute the plan for `current_level + 1` of one class. `con_mod`
/// must already include every source (race grants included). Returns
/// `None` past level 20 or for classes with no level rows.
#[must_use]
pub fn plan_level_up(
    corpus: &Corpus,
    class: &ClassType,
    current_level: i64,
    subclass_index: Option<&str>,
    con_mod: i64,
) -> Option<LevelUpPlan> {
    let class_index = class.index().to_string();
    let rows = corpus.levels_for(&class_index, None);
    let new_level = current_level + 1;
    let row = rows.iter().find(|l| i64::from(l.level) == new_level)?;
    let prev = rows.iter().find(|l| i64::from(l.level) == current_level);

    let hit_die_max = i64::from(class.get_hit_dice().max());
    let mut feature_names = Vec::new();
    let mut feature_meters = Vec::new();
    let mut feature_effects = Vec::new();
    for f in &row.features {
        if let Some(f) = corpus.feature(&f.index) {
            feature_names.push(f.name.clone());
            if let Some(m) = crate::sheet::feature::charge_meter(&f.name, &f.desc.join("\n")) {
                feature_meters.push(m);
            }
            if !f.effects.is_empty() {
                feature_effects.push((f.name.clone(), f.effects.clone()));
            }
        }
    }

    let asi_delta = row.ability_score_bonuses - prev.map_or(0, |p| p.ability_score_bonuses);
    debug_assert!(
        asi_delta == 0 || asi_delta == 1,
        "unexpected ASI delta {asi_delta}"
    );

    // Subclass prompt: the class's first subclass level, if none chosen.
    let mut subclass_options = Vec::new();
    if subclass_index.unwrap_or("").is_empty()
        && let Some(db) = corpus.class(&class_index)
    {
        for sub in &db.subclasses {
            let first = corpus
                .levels_for(&class_index, Some(&sub.index))
                .first()
                .map_or(i64::MAX, |l| i64::from(l.level));
            if first == new_level {
                subclass_options.push((sub.index.clone(), sub.name.clone()));
            }
        }
    }

    let gain = |field: fn(&crate::database::level::SpellcastingProgression) -> Option<i32>| {
        let new = row.spellcasting.as_ref().and_then(field).unwrap_or(0);
        let old = prev
            .and_then(|p| p.spellcasting.as_ref())
            .and_then(field)
            .unwrap_or(0);
        new - old
    };

    Some(LevelUpPlan {
        class_index,
        new_level,
        hit_die_max,
        hp_fixed: hit_die_max / 2 + 1 + con_mod,
        feature_names,
        feature_meters,
        feature_effects,
        asi_points: asi_delta * 2,
        subclass_options,
        spells_known_gain: gain(|p| p.spells_known),
        cantrips_known_gain: gain(|p| p.cantrips_known),
    })
}

/// SRD multiclassing prerequisites (Wiki/03:52). Multiple entries are
/// AND ("Dexterity 13 and Wisdom 13"). The fighter's "Strength 13 or
/// Dexterity 13" is the only OR — and the SRD JSON carries NO fighter
/// prerequisites at all, so the table's rule is special-cased here.
#[must_use]
pub fn meets_multiclass_prerequisites(
    scores: &AbilityScores,
    class_index: &str,
    mc: Option<&crate::database::class::MultiClassing>,
) -> bool {
    if class_index == "fighter" {
        return scores.str.get() >= 13 || scores.dex.get() >= 13;
    }
    mc.is_none_or(|mc| {
        mc.prerequisites.iter().all(|p| {
            p.ability_score
                .index
                .parse::<Score>()
                .is_ok_and(|score| scores.get(&score).get() >= i64::from(p.minimum_score))
        })
    })
}

/// Roll the HP gain for a level: (die result, total incl. CON mod).
/// The CON mod is recovered from `hp_fixed` (half die + 1 + CON).
#[must_use]
pub fn roll_hp_gain(plan: &LevelUpPlan) -> (i64, i64) {
    use rand::RngExt as _;
    let raw = rand::rng().random_range(1..=plan.hit_die_max);
    let con_mod = plan.hp_fixed - (plan.hit_die_max / 2 + 1);
    (raw, (raw + con_mod).max(1))
}

impl Character {
    /// Add the REDUCED proficiency set granted by multiclassing into a
    /// class (Wiki/03:87 table — e.g. cleric into fighter gains only
    /// light/medium armor + shields, not martial weapons). Used by the
    /// Add Class flow; idempotent.
    pub fn gain_multiclass_proficiencies(&mut self, mc: &crate::database::class::MultiClassing) {
        for prof in &mc.proficiencies {
            self.proficiencies.add_index(&prof.index);
        }
    }

    /// Apply a level-up plan. `hp_gain` is the rolled or fixed amount
    /// (caller decides; `plan.hp_fixed` is the fixed option). `asi`
    /// distributes ASI points onto score bases (PHB: 2 to one or 1+1).
    /// `new_subclass` picks from `plan.subclass_options` (index, name)
    /// and grants that subclass's features for all levels up to the
    /// new level. Returns false if the class slot is out of range.
    pub fn apply_level_up(
        &mut self,
        class_pos: usize,
        plan: &LevelUpPlan,
        hp_gain: i64,
        asi: &[(Score, i64)],
        new_subclass: Option<(&str, &str)>,
    ) -> bool {
        if class_pos >= self.classes.classes.len() {
            return false;
        }
        let cl = &mut self.classes[class_pos];
        cl.set_level(plan.new_level);
        if let Some((idx, _name)) = new_subclass {
            // The index is the machine truth; the UI prettifies via the
            // corpus (falling back to the index).
            cl.subclass = idx.to_string();
        }

        self.health.max += hp_gain;
        self.health.current += hp_gain;

        let mut granted: Vec<String> = Vec::new();
        let mut superseded_by_this_level: Vec<Feature> = Vec::new();
        for name in &plan.feature_names {
            let mut effects = plan
                .feature_meters
                .iter()
                .filter(|m| &m.name == name)
                .cloned()
                .map(crate::feature::Effect::Meter)
                .collect::<Vec<_>>();
            effects.extend(
                plan.feature_effects
                    .iter()
                    .filter(|(n, _)| n == name)
                    .flat_map(|(_, es)| es.iter().cloned()),
            );
            if self.has_grant(name) {
                self.merge_feature_meters(name, &effects);
            } else {
                let superseded = self.add_feature(Feature {
                    roll_triggers: Vec::new(),
                    name: name.clone(),
                    source: Some(Source::Single("SRD (2014)".into())),
                    effects,
                });
                granted.push(name.clone());
                superseded_by_this_level.extend(superseded);
            }
        }
        for (score, n) in asi {
            // SRD/Wiki/03: "You can't increase an ability score above
            // 20 using this feature." The clamp is the backstop — the
            // spec validator and the GUI's ASI menu refuse the overflow
            // with a message first.
            let s = self.ability_scores.get_mut(score);
            s.base = (s.base + n).min(20);
        }
        // Provenance ledger: record what this level actually gave, so a
        // level-down can revoke it exactly (rolled HP and feat swaps are
        // not reconstructible from the level number). Re-record (not
        // append) keeps a re-applied level idempotent; the feat tag is
        // patched in by the caller that owns the corpus lookup.
        // A re-applied level must not lose superseded features recorded
        // by the entry it replaces (idempotent re-apply): carry the old
        // entry's superseded list into the new one. Read it BEFORE the
        // retain drops the old entry.
        let carried: Vec<Feature> = self
            .level_grants
            .iter()
            .find(|g| g.class_pos == class_pos && g.level == plan.new_level)
            .into_iter()
            .flat_map(|g| g.superseded_features.clone())
            .collect();
        self.level_grants
            .retain(|g| !(g.class_pos == class_pos && g.level == plan.new_level));
        self.level_grants.push(LevelGrant {
            class_pos,
            class_index: plan.class_index.clone(),
            level: plan.new_level,
            hp: hp_gain,
            feature_names: granted,
            subclass_feature_names: Vec::new(),
            deltas: asi.to_vec(),
            feat: None,
            superseded_features: {
                let mut all = carried;
                all.retain(|f| {
                    !superseded_by_this_level.iter().any(|n| n.name == f.name)
                });
                all.extend(superseded_by_this_level);
                all
            },
        });
        // The sheet's derived numbers ride the new level: proficiency
        // bonus (off total level) and spell-slot tables (off caster
        // level, pact kept separate).
        self.sync_proficiency_bonus();
        self.sync_spell_slots();
        self.sync_health_bonuses();
        true
    }

    /// Grant the chosen subclass's prose features (levels up to
    /// `level`). Needs the corpus, so it's a separate step from
    /// `apply_level_up` to keep the sheet corpus-free. Features granted
    /// at exactly `level` are recorded on that level's ledger entry so
    /// a level-down can revoke them.
    pub fn grant_subclass_features(
        &mut self,
        class_pos: usize,
        corpus: &Corpus,
        class_index: &str,
        subclass_index: &str,
        level: i64,
    ) {
        let mut at_this_level: Vec<String> = Vec::new();
        let mut at_this_level_superseded: Vec<Feature> = Vec::new();
        for row in corpus.levels_for(class_index, Some(subclass_index)) {
            if i64::from(row.level) > level {
                continue;
            }
            let exact = i64::from(row.level) == level;
            for f in &row.features {
                if let Some(f) = corpus.feature(&f.index) {
                    let mut effects =
                        crate::sheet::feature::charge_meter(&f.name, &f.desc.join("\n"))
                            .map_or_else(Vec::new, |m| vec![crate::feature::Effect::Meter(m)]);
                    effects.extend(f.effects.iter().cloned());
                    if self.has_grant(&f.name) {
                        // The class row granted a generic feature of this
                        // name first (paladin's meterless "Channel
                        // Divinity"); the subclass row refines it — merge
                        // the meter effects rather than dropping them.
                        self.merge_feature_meters(&f.name, &effects);
                        continue;
                    }
                    let superseded = self.add_feature(Feature {
                        roll_triggers: Vec::new(),
                        name: f.name.clone(),
                        source: Some(Source::Single("SRD (2014)".into())),
                        effects,
                    });
                    if exact {
                        at_this_level.push(f.name.clone());
                        at_this_level_superseded.extend(superseded);
                    }
                }
            }
        }
        if !at_this_level.is_empty()
            && let Some(g) = self
                .level_grants
                .iter_mut()
                .find(|g| g.class_pos == class_pos && g.level == level)
        {
            g.subclass_feature_names.extend(at_this_level);
            g.superseded_features.extend(at_this_level_superseded);
        }
    }

    /// Add the subclass's expanded spell list (`DatabaseSubclass::spells`:
    /// SRD domain/patron spells, Tasha's optional expanded lists) up to
    /// `level`. Retroactive: calling at any level grants every entry whose
    /// prerequisite level has been reached. Prepared casters always have
    /// them prepared; spellbook/known casters get them in the book/known
    /// list. Returns Err listing spell names missing from the corpus —
    /// that is the pack-coverage signal, never a silent skip.
    pub fn grant_subclass_spells(
        &mut self,
        corpus: &Corpus,
        subclass_index: &str,
        level: i64,
    ) -> Result<Vec<String>, Vec<String>> {
        let Some(sub) = corpus.subclasses.iter().find(|s| s.index == subclass_index) else {
            return Ok(Vec::new());
        };
        let prepared = matches!(
            self.casting_mechanic(),
            Some(crate::sheet::class::CastingMechanic::Prepared)
        );
        let mut granted = Vec::new();
        let mut unresolved = Vec::new();
        for entry in &sub.spells {
            let at = entry
                .prerequisites
                .iter()
                .map(|p| p.level())
                .min()
                .unwrap_or(1);
            if at > level {
                continue;
            }
            let want = &entry.spell;
            let Some(db) = corpus.spells.iter().find(|s| s.index == want.index) else {
                let name = if want.name.is_empty() {
                    want.index.clone()
                } else {
                    want.name.clone()
                };
                let norm = |s: &str| -> String {
                    s.chars()
                        .filter(|c| !c.is_whitespace())
                        .flat_map(char::to_lowercase)
                        .collect::<String>()
                };
                if !self
                    .spells
                    .spells
                    .values()
                    .any(|s| norm(&s.name) == norm(&name))
                {
                    unresolved.push(name);
                }
                continue;
            };
            match crate::sheet::spells::Spell::try_from_database(db.clone(), self) {
                Ok(mut sp) => {
                    sp.prepared = prepared || db.level == 0;
                    granted.push(sp.name.clone());
                    self.spells.spells.insert(sp.name.clone(), sp);
                }
                Err(e) => unresolved.push(format!("{}: {e}", want.index)),
            }
        }
        // Expanded-table swaps (Clockwork Magic's clause): the table
        // grants `from`, the sheet learns `to` instead. The grant is
        // retroactive, so without this pass every later level-up would
        // resurrect the swapped-out spell.
        for swap in &self.expanded_swaps {
            let in_table = sub.spells.iter().any(|e| {
                let at = e.prerequisites.iter().map(|p| p.level()).min().unwrap_or(1);
                at <= level
                    && (crate::database::grants::name_eq(&e.spell.index, &swap.from)
                        || crate::database::grants::name_eq(&e.spell.name, &swap.from))
            });
            if !in_table {
                continue;
            }
            if let Some(k) = self
                .spells
                .spells
                .keys()
                .find(|k| crate::database::grants::name_eq(k, &swap.from))
                .cloned()
            {
                self.spells.spells.remove(&k);
                granted.retain(|g| !crate::database::grants::name_eq(g, &k));
            }
            let already = self
                .spells
                .spells
                .values()
                .any(|s| crate::database::grants::name_eq(&s.name, &swap.to));
            if already {
                continue;
            }
            let found = corpus
                .spells
                .iter()
                .find(|s| {
                    crate::database::grants::name_eq(&s.index, &swap.to)
                        || crate::database::grants::name_eq(&s.name, &swap.to)
                })
                .cloned();
            match found {
                Some(db) => {
                    match crate::sheet::spells::Spell::try_from_database(db.clone(), self) {
                        Ok(mut sp) => {
                            sp.prepared = prepared || db.level == 0;
                            granted.push(sp.name.clone());
                            self.spells.spells.insert(sp.name.clone(), sp);
                        }
                        Err(e) => unresolved.push(format!("{}: {e}", swap.to)),
                    }
                }
                None => unresolved.push(swap.to.clone()),
            }
        }
        if unresolved.is_empty() {
            Ok(granted)
        } else {
            unresolved.sort();
            unresolved.dedup();
            Err(unresolved)
        }
    }
}

#[cfg(all(test, feature = "serde"))]
mod tests {
    use super::*;
    use crate::database::reference::Edition;
    use std::path::Path;

    fn corpus() -> Corpus {
        Corpus::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en"),
            Edition::Y2014,
        )
        .expect("vendored corpus loads")
    }

    fn fighter(con_mod: i64) -> Character {
        let mut c = Character::new(
            "Testy".into(),
            1,
            crate::sheet::HitPoints {
                current: 10 + con_mod,
                max: 10 + con_mod,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Fighter,
            AbilityScores::default(),
        );
        c.classes.classes[0].set_class("fighter");
        c
    }

    #[test]
    fn fighter_level_2_gets_action_surge_charges() {
        let corpus = corpus();
        let mut c = fighter(0);
        let plan = plan_level_up(&corpus, &ClassType::Fighter, 1, Some(""), 0).unwrap();
        assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &[], None));
        let m = c
            .meters
            .meters
            .get("Action Surge (1 use)")
            .expect("action surge charge meter");
        assert_eq!(m.slot_number, 1);
        assert!(m.restore.short_rest);
        // And the phantom spell slots are gone for good.
        assert!(!c.meters.meters.contains_key("spell_slot_1"));
    }

    #[test]
    fn level_grant_ledger_revokes_hp_features_and_asi() {
        let corpus = corpus();
        let mut c = fighter(0);
        // Walk to level 4, taking +2 STR at the ASI level.
        let hp0 = c.health.max;
        for _ in 1..4 {
            let lvl = c.classes[0].get_level();
            let plan = plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(""), 0).unwrap();
            let asi: Vec<(Score, i64)> = if plan.asi_points > 0 {
                vec![(Score::Str, 2)]
            } else {
                vec![]
            };
            assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &asi, None));
        }
        assert_eq!(c.ability_scores.str.base, 12);
        assert_eq!(c.level_grants.len(), 3, "one entry per level entered");
        // Revoke L4: ASI bumps back off, L4 HP off, entry consumed.
        let hp4 = c.health.max;
        let g = c.revoke_level_grants(0, 4).expect("ledger entry");
        assert_eq!(g.deltas, vec![(Score::Str, 2)]);
        assert_eq!(c.ability_scores.str.base, 10);
        assert_eq!(c.health.max, hp4 - g.hp, "the level's HP was revoked");
        assert_eq!(c.level_grants.len(), 2);
        // Revoke L2: the Action Surge feature (and its charge meter)
        // came off with the level.
        let g2 = c.revoke_level_grants(0, 2).expect("ledger entry");
        assert!(
            g2.feature_names.iter().any(|f| f.contains("Action Surge")),
            "the level-2 feature is on the ledger"
        );
        assert!(
            !c.features
                .inner
                .iter()
                .any(|f| f.name.contains("Action Surge")),
            "and off the sheet after revoke"
        );
        assert!(!c.meters.meters.contains_key("Action Surge (1 use)"));
        // A second revoke honestly reports nothing.
        assert!(c.revoke_level_grants(0, 2).is_none());
        assert!(c.revoke_level_grants(1, 2).is_none(), "class_pos is keyed");
        assert!(c.health.max > hp0, "L3's HP is still in");
    }

    #[test]
    fn swapped_expanded_spell_is_not_resurrected_by_later_grants() {
        // Clockwork Magic's clause in sheet form: the swap record must
        // survive every later retroactive table grant, or leveling up
        // silently relearns the spell the character traded away.
        let corpus = corpus();
        let mut c = Character::new(
            "Swapling".into(),
            14,
            crate::sheet::hit_points::HitPoints::new(100),
            ClassType::Paladin,
            AbilityScores::default(),
        );
        c.classes.classes[0].subclass = "devotion".into();
        c.expanded_swaps.push(crate::sheet::ExpandedSwap {
            from: "sanctuary".into(),
            to: "expeditious-retreat".into(),
        });
        c.grant_subclass_spells(&corpus, "devotion", 14)
            .expect("grants");
        assert!(
            !c.spells.spells.contains_key("Sanctuary"),
            "swapped-out spell stays out: {:?}",
            c.spells.spells.keys().collect::<Vec<_>>()
        );
        assert!(
            c.spells.spells.contains_key("Expeditious Retreat"),
            "replacement learned"
        );
        assert!(
            c.spells.spells.contains_key("Zone of Truth"),
            "untouched table spell"
        );
        // Idempotent: a second pass does not re-add or double-learn.
        c.grant_subclass_spells(&corpus, "devotion", 14)
            .expect("grants");
        assert!(!c.spells.spells.contains_key("Sanctuary"));
    }

    #[test]
    fn devotion_expanded_spells_land_retroactively() {
        let corpus = corpus();
        let mut scores = AbilityScores::default();
        scores.cha.base = 16;
        let mut c = Character::new(
            "Serah".into(),
            13,
            crate::sheet::hit_points::HitPoints::new(100),
            ClassType::Paladin,
            scores,
        );
        c.classes.classes[0].subclass = "devotion".into();
        let granted = c
            .grant_subclass_spells(&corpus, "devotion", 13)
            .expect("SRD devotion spells all resolve");
        assert!(!granted.is_empty());
        for name in [
            "Sanctuary",
            "Zone of Truth",
            "Beacon of Hope",
            "Dispel Magic",
            "Freedom of Movement",
            "Guardian of Faith",
        ] {
            assert!(
                c.spells.spells.contains_key(name),
                "missing {name}: {:?}",
                c.spells.spells.keys().collect::<Vec<_>>()
            );
            // Paladin is a prepared caster: expanded spells are always prepared.
            assert!(c.spells.spells[name].prepared, "{name} prepared");
        }
        // Paladin-17 entries (commune, flame strike) are NOT in yet at 13.
        assert!(!c.spells.spells.contains_key("Flame Strike"));
        // Idempotent: re-running at the same level changes nothing.
        let n = c.spells.spells.len();
        c.grant_subclass_spells(&corpus, "devotion", 13).unwrap();
        assert_eq!(c.spells.spells.len(), n);
        // Level 17 reaches the next tier.
        c.grant_subclass_spells(&corpus, "devotion", 17).unwrap();
        assert!(c.spells.spells.contains_key("Flame Strike"));
    }

    #[test]
    fn expanded_spells_missing_from_the_corpus_hard_error() {
        let mut corpus = Corpus::default();
        corpus
            .subclasses
            .push(crate::database::subclass::DatabaseSubclass {
                index: "test-order".into(),
                name: "Test Order".into(),
                spells: vec![crate::database::subclass::DatabaseSubclassSpell {
                    prerequisites: vec![
                        crate::database::subclass::DatabaseSubclassSpellPrerequisite {
                            index: "paladin-3".into(),
                            prereq_type: "level".into(),
                            name: "Paladin 3".into(),
                            url: String::new(),
                        },
                    ],
                    spell: crate::database::reference::Reference {
                        index: "mystery-spell".into(),
                        name: "Mystery Spell".into(),
                        ..Default::default()
                    },
                }],
                ..Default::default()
            });
        let mut c = Character::new(
            "Testy".into(),
            5,
            crate::sheet::hit_points::HitPoints::new(50),
            ClassType::Paladin,
            AbilityScores::default(),
        );
        let err = c
            .grant_subclass_spells(&corpus, "test-order", 5)
            .expect_err("missing expanded spell is loud");
        assert!(
            err.iter().any(|m| m.contains("Mystery Spell")),
            "error names the option: {err:?}"
        );
    }

    #[test]
    fn subclass_features_record_on_the_level_that_granted_them() {
        let corpus = corpus();
        let mut c = fighter(0);
        for lvl in 1..3 {
            let plan = plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(""), 0).unwrap();
            let sub_pick = plan
                .subclass_options
                .first()
                .map(|(i, n)| (i.as_str(), n.as_str()));
            assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &[], sub_pick));
            if lvl == 2 {
                c.grant_subclass_features(0, &corpus, "fighter", "champion", 3);
            }
        }
        // Champion's level-3 feature sits on the L3 entry only.
        let g3 = c.level_grants.iter().find(|g| g.level == 3).unwrap();
        assert!(
            g3.subclass_feature_names
                .iter()
                .any(|f| f.contains("Improved Critical")),
            "granted at exactly level 3"
        );
        assert!(
            c.revoke_level_grants(0, 3)
                .expect("L3 entry")
                .subclass_feature_names
                .iter()
                .any(|f| f.contains("Improved Critical"))
        );
        assert!(
            !c.features
                .inner
                .iter()
                .any(|f| f.name.contains("Improved Critical")),
            "the subclass feature was revoked with its level"
        );
    }

    #[test]
    fn tough_granted_on_levelup_raises_max_hp_retroactively() {
        let corpus = corpus();
        let mut c = fighter(0);
        for _ in 1..4 {
            let lvl = c.classes[0].get_level();
            let plan = plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(""), 0).unwrap();
            assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &[], None));
        }
        let hp_before = c.health.max;
        let plan = plan_level_up(&corpus, &ClassType::Fighter, 4, Some(""), 0).unwrap();
        assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &[], None));
        c.add_feat(crate::sheet::feat::Feat {
            name: "Tough".into(),
            feature: Some(crate::feature::Feature {
                name: "Tough".into(),
                effects: vec![crate::feature::Effect::HealthBonusPerLevel(2)],
                ..Default::default()
            }),
            ..Default::default()
        });
        c.tag_level_feat(0, 5, "Tough");
        c.sync_health_bonuses();
        // +2 per CHARACTER level (5 now), on top of the level's HP gain.
        assert_eq!(c.health.max, hp_before + plan.hp_fixed + 2 * 5);
        assert_eq!(c.health.health_bonus_applied, 10);
        // Level-down revokes the feat AND the retroactive bonus.
        let g = c.revoke_level_grants(0, 5).expect("ledger entry");
        assert_eq!(g.feat.as_deref(), Some("Tough"));
        assert_eq!(c.health.max, hp_before, "the Tough bonus reversed");
        assert_eq!(c.health.health_bonus_applied, 0);
    }

    #[test]
    fn asi_feat_tag_revokes_with_the_level() {
        let corpus = corpus();
        let mut c = fighter(0);
        for _ in 1..4 {
            let lvl = c.classes[0].get_level();
            let plan = plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(""), 0).unwrap();
            assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &[], None));
        }
        c.add_feat(crate::sheet::feat::Feat {
            name: "Grappler".into(),
            ..Default::default()
        });
        c.tag_level_feat(0, 4, "Grappler");
        let g = c.revoke_level_grants(0, 4).expect("ledger entry");
        assert_eq!(g.feat.as_deref(), Some("Grappler"));
        assert!(c.feats.is_empty(), "the ASI-swap feat was revoked");
    }

    #[test]
    fn class_removal_shifts_the_ledger() {
        let corpus = corpus();
        let mut c = fighter(0);
        // Two classes: fighter levels and a wizard level at class_pos 1.
        for _ in 1..3 {
            let lvl = c.classes[0].get_level();
            let plan = plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(""), 0).unwrap();
            assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &[], None));
        }
        c.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Wizard,
            ..c.classes.classes[0].clone()
        });
        c.classes.classes[1].set_level(1);
        c.classes.classes[1].subclass = String::new();
        let wplan = plan_level_up(&corpus, &ClassType::Wizard, 1, Some(""), 0).unwrap();
        assert!(c.apply_level_up(1, &wplan, wplan.hp_fixed, &[], None));
        // Remove the FIRST class: its entries drop and the wizard's
        // shift down to class_pos 0 (the UI blocks this case; the
        // engine stays honest for any other caller).
        c.shift_class_pos_after_removal(0);
        assert!(c.level_grants.iter().all(|g| g.class_pos == 0));
        assert!(c.level_grants.iter().all(|g| g.class_index == "wizard"));
        // Remove the (now-first) wizard class: ledger empties.
        c.shift_class_pos_after_removal(0);
        assert!(c.level_grants.is_empty());
    }

    #[test]
    fn fighter_1_to_20_grants_match_levels_json() {
        let corpus = corpus();
        let mut c = fighter(2);
        // Level-1 grants come from creation (the wizard), not level-up.
        for f in corpus.level_features("fighter", 1) {
            c.add_feature(Feature { roll_triggers: Vec::new(),
                name: f.name.clone(),
                source: Some(Source::Single("SRD (2014)".into())),
                effects: Vec::new(),
            });
        }
        let mut expected: Vec<String> = corpus
            .levels_for("fighter", None)
            .iter()
            .flat_map(|r| r.features.iter())
            .filter_map(|f| corpus.feature(&f.index).map(|f| f.name.clone()))
            .collect();
        expected.sort();
        expected.dedup();

        for _ in 1..20 {
            let lvl = c.classes[0].get_level();
            let sub = c.classes[0].subclass.clone();
            let plan =
                plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(&sub), 2).expect("plan");
            let asi: Vec<(Score, i64)> = if plan.asi_points == 2 {
                vec![(Score::Str, 2)]
            } else {
                vec![]
            };
            let sub_pick = plan
                .subclass_options
                .first()
                .map(|(i, n)| (i.as_str(), n.as_str()));
            assert!(c.apply_level_up(0, &plan, plan.hp_fixed, &asi, sub_pick));
            // Subclass rows keep granting at later levels too (idempotent
            // via has_grant) — e.g. Champion 15 Superior Critical.
            let sub_now = match &sub_pick {
                Some((i, _)) => i.to_string(),
                None => sub.clone(),
            };
            if !sub_now.is_empty() {
                c.grant_subclass_features(0, &corpus, "fighter", &sub_now, plan.new_level);
            }
        }

        assert_eq!(c.classes[0].get_level(), 20);
        assert_eq!(c.classes.total_level(), 20);
        // Six ASIs aimed at STR; the 20 cap (SRD: "You can't increase
        // an ability score above 20 using this feature") lands it at
        // 20 (default base 12 + four +2s, the last two clamped).
        assert_eq!(c.ability_scores.str.base, 20);
        // HP: 12 at 1 + 19 levels x (10/2+1+2=8) = 164.
        assert_eq!(c.health.max, 12 + 19 * 8);

        let mut got: Vec<String> = c.features.inner.iter().map(|f| f.name.clone()).collect();
        got.sort();
        got.dedup();
        // Every Levels.json fighter feature name is granted — except
        // tiered names a higher tier superseded ("Action Surge (1
        // use)" is gone at 17, replaced by "(2 uses)"): expect the
        // highest tier of each tiered base only.
        for name in &expected {
            if let Some((base, tier)) = crate::sheet::feature_tier(name)
                && expected.iter().any(|other| {
                    crate::sheet::feature_tier(other)
                        .is_some_and(|(b, t)| b == base && t > tier)
                })
            {
                continue;
            }
            assert!(got.contains(name), "missing grant: {name}");
        }
        // …and the PHB anchors are all present (Action Surge at its
        // level-17 tier: the 1-use row was superseded).
        for anchor in [
            "Fighting Style",
            "Second Wind",
            "Action Surge (2 uses)",
            "Martial Archetype",
            "Extra Attack",
            "Indomitable (3 uses)",
            "Ability Score Improvement",
            // NB: PHB's Brave (9) and Tactical Awareness (13) are not in
            // the SRD's fighter rows — the corpus is a subset (plan risk
            // note); Improved Critical arrives via Champion.
        ] {
            assert!(got.contains(&anchor.to_string()), "missing {anchor}");
        }
        // Champion picked at 3: its features rode in.
        assert_eq!(c.classes[0].subclass, "champion");
        assert!(got.iter().any(|n| n.contains("Superior Critical")));
    }

    #[test]
    fn subclass_prompted_only_at_archetype_level() {
        let corpus = corpus();
        let p3 = plan_level_up(&corpus, &ClassType::Fighter, 2, Some(""), 0).unwrap();
        assert!(
            p3.subclass_options.iter().any(|(i, _)| i == "champion"),
            "level 3 must prompt the archetype"
        );
        let p4 = plan_level_up(&corpus, &ClassType::Fighter, 3, Some("champion"), 0).unwrap();
        assert!(p4.subclass_options.is_empty(), "already chosen");
    }

    #[test]
    fn asi_points_track_levels_json() {
        let corpus = corpus();
        let p4 = plan_level_up(&corpus, &ClassType::Fighter, 3, Some("champion"), 0).unwrap();
        assert_eq!(p4.asi_points, 2);
        let p5 = plan_level_up(&corpus, &ClassType::Fighter, 4, Some("champion"), 0).unwrap();
        assert_eq!(p5.asi_points, 0);
    }

    #[test]
    fn scaling_dice_features_track_levels_bard_rogue() {
        // Audit: how do scaling dice (bardic inspiration, sneak attack)
        // appear on a leveled sheet? SRD 2014 models the inspiration die
        // as separate per-tier features; sneak attack is one feature
        // with prose-scaled dice.
        let corpus = corpus();
        let mut bard = Character::new(
            "B".into(),
            1,
            crate::sheet::HitPoints::new(8),
            ClassType::Bard,
            AbilityScores::default(),
        );
        bard.classes.classes[0].set_class("bard");
        // Realistic flow: level-1 features granted at creation (the
        // sheet's new-class path does this), then level up to 5.
        for f in corpus.level_features("bard", 1) {
            if !bard.has_grant(&f.name) {
                bard.add_feature(Feature {
                    roll_triggers: Vec::new(),
                    name: f.name.clone(),
                    source: None,
                    effects: Vec::new(),
                });
            }
        }
        for lvl in 2..=5 {
            let plan = plan_level_up(&corpus, &ClassType::Bard, lvl - 1, Some(""), 0).unwrap();
            bard.apply_level_up(0, &plan, plan.hp_fixed, &[], None);
        }
        let insp: Vec<_> = bard
            .features
            .inner
            .iter()
            .filter(|f| f.name.contains("Inspiration"))
            .map(|f| f.name.clone())
            .collect();
        assert!(
            insp.iter().any(|n| n.contains("d8")) && !insp.iter().any(|n| n.contains("d6")),
            "level 5 shows the d8 tier, not the stale d6: {insp:?}"
        );
        // Level 5 -> 4: the ledger re-adds the superseded d6 tier.
        bard.revoke_level_grants(0, 5);
        bard.classes.classes[0].set_level(4);
        let insp4: Vec<_> = bard
            .features
            .inner
            .iter()
            .filter(|f| f.name.contains("Inspiration"))
            .map(|f| f.name.clone())
            .collect();
        assert!(
            insp4.iter().any(|n| n.contains("d6")) && !insp4.iter().any(|n| n.contains("d8")),
            "level-down restores the d6 tier: {insp4:?}"
        );
        let mut rogue = Character::new(
            "R".into(),
            1,
            crate::sheet::HitPoints::new(8),
            ClassType::Rogue,
            AbilityScores::default(),
        );
        rogue.classes.classes[0].set_class("rogue");
        for f in corpus.level_features("rogue", 1) {
            if !rogue.has_grant(&f.name) {
                rogue.add_feature(Feature {
                    roll_triggers: Vec::new(),
                    name: f.name.clone(),
                    source: None,
                    effects: Vec::new(),
                });
            }
        }
        for lvl in 2..=3 {
            let plan = plan_level_up(&corpus, &ClassType::Rogue, lvl - 1, Some(""), 0).unwrap();
            rogue.apply_level_up(0, &plan, plan.hp_fixed, &[], None);
        }
        let sneak: Vec<_> = rogue
            .features
            .inner
            .iter()
            .filter(|f| f.name.contains("Sneak"))
            .map(|f| f.name.clone())
            .collect();
        assert!(
            sneak.iter().any(|n| n == "Sneak Attack"),
            "one Sneak Attack row (dice scale in prose): {sneak:?}"
        );
    }

    #[test]
    fn apply_level_up_resyncs_proficiency_bonus_and_slots() {
        let corpus = corpus();
        let mut wiz = Character::new(
            "W".into(),
            1,
            crate::sheet::HitPoints::new(8),
            ClassType::Wizard,
            AbilityScores::default(),
        );
        wiz.classes.classes[0].set_class("wizard");
        wiz.sync_spell_slots();
        assert_eq!(wiz.meters.meters["spell_slot_1"].slot_number, 2);
        for lvl in 2..=5 {
            let plan =
                plan_level_up(&corpus, &ClassType::Wizard, lvl - 1, Some(""), 1).expect("plan");
            wiz.apply_level_up(0, &plan, plan.hp_fixed, &[], None);
        }
        assert_eq!(wiz.classes.total_level(), 5);
        assert_eq!(wiz.skills.proficiency_bonus, 3, "PB follows total level");
        assert_eq!(wiz.meters.meters["spell_slot_1"].slot_number, 4);
        assert_eq!(wiz.meters.meters["spell_slot_3"].slot_number, 2);
    }

    #[test]
    fn warlock_known_spell_gains_track_levels_json() {
        let corpus = corpus();
        // SRD warlock: 2 known at 1-2, 3 at 3.
        let p3 = plan_level_up(&corpus, &ClassType::Warlock, 2, Some(""), 0).unwrap();
        assert_eq!(p3.spells_known_gain, 1);
        assert_eq!(p3.cantrips_known_gain, 0);
        let p4 = plan_level_up(&corpus, &ClassType::Warlock, 3, Some(""), 0).unwrap();
        assert_eq!(p4.cantrips_known_gain, 1);
    }

    #[test]
    fn multiclass_prerequisites_and_proficiencies_parse() {
        let corpus = corpus();
        let wiz = corpus.class("wizard").expect("wizard");
        let mc = wiz.multi_classing.as_ref().expect("multi_classing");
        assert_eq!(mc.prerequisites.len(), 1);
        assert_eq!(mc.prerequisites[0].ability_score.index, "int");
        assert_eq!(mc.prerequisites[0].minimum_score, 13);
        assert!(
            mc.proficiencies.is_empty(),
            "wizard grants none multiclassing"
        );
        let barb = corpus.class("barbarian").expect("barbarian");
        let profs: Vec<&str> = barb
            .multi_classing
            .as_ref()
            .unwrap()
            .proficiencies
            .iter()
            .map(|p| p.index.as_str())
            .collect();
        assert_eq!(profs, ["shields", "simple-weapons", "martial-weapons"]);
    }

    #[test]
    fn multiclass_prerequisite_checks_follow_the_srd_table() {
        let corpus = corpus();
        let mut scores = AbilityScores::default(); // all base 12
        let wiz = corpus.class("wizard").unwrap();
        assert!(
            !meets_multiclass_prerequisites(&scores, "wizard", wiz.multi_classing.as_ref()),
            "12 INT is not enough"
        );
        scores.int.base = 13;
        assert!(meets_multiclass_prerequisites(
            &scores,
            "wizard",
            wiz.multi_classing.as_ref()
        ));

        // Monk: Dex AND Wis.
        let monk = corpus.class("monk").unwrap();
        scores.int.base = 12;
        scores.dex.base = 13;
        assert!(
            !meets_multiclass_prerequisites(&scores, "monk", monk.multi_classing.as_ref()),
            "Wis still short"
        );
        scores.wis.base = 13;
        assert!(meets_multiclass_prerequisites(
            &scores,
            "monk",
            monk.multi_classing.as_ref()
        ));

        // Fighter: the SRD JSON row is empty, but the table says Str OR
        // Dex 13 — special-cased.
        let fighter = corpus.class("fighter").unwrap();
        scores.dex.base = 12;
        scores.wis.base = 12;
        scores.str.base = 13;
        assert!(
            meets_multiclass_prerequisites(&scores, "fighter", fighter.multi_classing.as_ref()),
            "STR 13 alone qualifies the fighter"
        );
    }

    #[test]
    fn fixed_hp_is_half_die_plus_one_plus_con() {
        let corpus = corpus();
        let p = plan_level_up(&corpus, &ClassType::Fighter, 1, Some(""), 2).unwrap();
        assert_eq!(p.hp_fixed, 8); // d10/2+1+2
        let p = plan_level_up(&corpus, &ClassType::Wizard, 1, Some(""), 2).unwrap();
        assert_eq!(p.hp_fixed, 6); // d6/2+1+2
    }

    #[test]
    fn rolled_hp_stays_in_die_bounds_and_keeps_the_con_mod() {
        let corpus = corpus();
        let p = plan_level_up(&corpus, &ClassType::Fighter, 1, Some(""), 2).unwrap();
        for _ in 0..200 {
            let (raw, total) = roll_hp_gain(&p);
            assert!((1..=10).contains(&raw), "d10 out of bounds: {raw}");
            assert_eq!(total, raw + 2, "CON mod must ride the roll");
        }
        // A negative CON mod can't take the gain below 1.
        let p = plan_level_up(&corpus, &ClassType::Wizard, 1, Some(""), -5).unwrap();
        for _ in 0..200 {
            let (raw, total) = roll_hp_gain(&p);
            assert!(total >= 1, "HP gain floor is 1, got {total} (raw {raw})");
        }
    }
}
