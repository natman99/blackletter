//! Executor tests.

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
    let err = execute_build(&test_corpus(), &bad, None).expect_err("unknown purchase must fail");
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
