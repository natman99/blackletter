//! Executor tests: the validation slice.

use super::*;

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
