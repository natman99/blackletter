//! Executor tests: the levels slice.

use super::*;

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
    let mk =
        |levels: &str, order: &str| spec(&base.replace("LEVELS", levels).replace("ORDER", order));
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
