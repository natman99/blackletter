//! Level-up tests.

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
        c.add_feature(Feature {
            roll_triggers: Vec::new(),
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
        let plan = plan_level_up(&corpus, &ClassType::Fighter, lvl, Some(&sub), 2).expect("plan");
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
                crate::sheet::feature_tier(other).is_some_and(|(b, t)| b == base && t > tier)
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
        let plan = plan_level_up(&corpus, &ClassType::Wizard, lvl - 1, Some(""), 1).expect("plan");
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
