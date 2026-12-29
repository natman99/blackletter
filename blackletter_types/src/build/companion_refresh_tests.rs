//! Companion refresh tests.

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
    resolve_companion_choices(&corpus, &mut war, &pick(&["familiar-imp"])).expect("the pick seeds");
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

    resolve_companion_choices(&corpus, &mut c, &pick(&["familiar-owl"])).expect("the pick seeds");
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
    for (index, level, concentration) in [("animate-dead", 3, false), ("bind-spirit", 3, true)] {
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
