//! Shared build tests + the `test_corpus` helper other build tests
//! import (`pub(crate)` on purpose).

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
