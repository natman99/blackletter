//! Character engine tests: the meters slice.

use super::*;

#[test]
fn grant_meters_materialize_and_scale_with_pb() {
    use crate::sheet::meter::RestoreTime;
    let mut c = Character::new(
        "Test".into(),
        5,
        HitPoints {
            current: 34,
            max: 34,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Sorcerer,
        AbilityScores::default(),
    );
    c.sync_proficiency_bonus();
    let mut meter = Meter::new("restore_balance".into(), 0, RestoreTime::default());
    meter.pb_scaled = true;
    c.add_feature(crate::feature::Feature {
        roll_triggers: Vec::new(),
        name: "Restore Balance".into(),
        source: None,
        effects: vec![crate::feature::Effect::Meter(meter)],
    });
    // PB-scaled: 3 uses at level 5, and the long-rest restore flag rides.
    let m = c.meters.meters.get("restore_balance").unwrap();
    assert_eq!(m.slot_number, 3);
    assert!(m.restore.long_rest);
    // Spend all three, long rest refills them.
    for _ in 0..3 {
        assert!(c.meters.meters["restore_balance"].check());
        c.meters.meters.get_mut("restore_balance").unwrap().spend();
    }
    assert!(!c.meters.meters["restore_balance"].check());
    c.long_rest();
    assert_eq!(c.meters.meters.get("restore_balance").unwrap().spent, 0);
    // Level 9: PB rises to +4, the meter follows, spent state survives.
    c.classes.classes[0].level = Level(9);
    c.sync_proficiency_bonus();
    assert_eq!(
        c.meters.meters.get("restore_balance").unwrap().slot_number,
        4
    );
}

#[test]
fn tiered_scale_table_meters() {
    // Barbarian Rage: 2 uses at 1st, 4 at 5th, 5 at 11th, 6 at 17th —
    // a tiered level_scaled pool, not one-per-level.
    use crate::sheet::meter::{LevelTier, RestoreTime};
    let mut c = Character::new(
        "Test".into(),
        6,
        HitPoints {
            current: 60,
            max: 60,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Barbarian,
        AbilityScores::default(),
    );
    let mut meter = Meter::new("Rage".into(), 2, RestoreTime::default());
    meter.level_scaled = Some("barbarian".into());
    meter.scale_table = vec![
        LevelTier {
            at_level: 1,
            uses: 2,
        },
        LevelTier {
            at_level: 5,
            uses: 4,
        },
        LevelTier {
            at_level: 11,
            uses: 5,
        },
        LevelTier {
            at_level: 17,
            uses: 6,
        },
    ];
    c.add_feature(crate::feature::Feature {
        roll_triggers: Vec::new(),
        name: "Rage".into(),
        source: None,
        effects: vec![crate::feature::Effect::Meter(meter)],
    });
    assert_eq!(c.meters.meters.get("Rage").unwrap().slot_number, 4);
    c.classes.classes[0].level = Level(11);
    c.sync_grant_meters();
    assert_eq!(c.meters.meters.get("Rage").unwrap().slot_number, 5);
    c.classes.classes[0].level = Level(20);
    c.sync_grant_meters();
    assert_eq!(c.meters.meters.get("Rage").unwrap().slot_number, 6);
}

#[test]
fn ability_scaled_meter_tracks_ability_modifier() {
    // Bardic Inspiration: "a number of times equal to your Charisma
    // modifier (a minimum of once)".
    use crate::sheet::meter::RestoreTime;
    let mut c = Character::new(
        "Test".into(),
        5,
        HitPoints {
            current: 30,
            max: 30,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Bard,
        AbilityScores::default(),
    );
    c.ability_scores.get_mut(&Score::Cha).base = 16;
    let mut meter = Meter::new("Bardic Inspiration".into(), 1, RestoreTime::default());
    meter.ability_scaled = Some(Score::Cha);
    c.add_feature(crate::feature::Feature {
        roll_triggers: Vec::new(),
        name: "Bardic Inspiration (d6)".into(),
        source: None,
        effects: vec![crate::feature::Effect::Meter(meter)],
    });
    assert_eq!(
        c.meters
            .meters
            .get("Bardic Inspiration")
            .unwrap()
            .slot_number,
        3
    );
    // Minimum one use even with a negative modifier.
    c.ability_scores.get_mut(&Score::Cha).base = 8;
    c.sync_grant_meters();
    assert_eq!(
        c.meters
            .meters
            .get("Bardic Inspiration")
            .unwrap()
            .slot_number,
        1
    );
}

#[test]
fn multiclass_same_name_meters_do_not_stack() {
    // SRD multiclass Channel Divinity: "getting the feature again
    // doesn't give you an additional use of it. You gain additional
    // uses only when you reach a class level that explicitly grants
    // them." Cleric 6 / paladin 4 = 2 uses (the cleric tier), in
    // either grant order — never 2+1, never last-wins.
    use crate::sheet::meter::{LevelTier, RestoreTime};
    fn cleric_cd() -> crate::feature::Feature {
        let mut m = Meter::new("Channel Divinity".into(), 1, RestoreTime::default());
        m.level_scaled = Some("cleric".into());
        m.scale_table = vec![
            LevelTier {
                at_level: 2,
                uses: 1,
            },
            LevelTier {
                at_level: 6,
                uses: 2,
            },
            LevelTier {
                at_level: 17,
                uses: 3,
            },
        ];
        crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Channel Divinity (Cleric)".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(m)],
        }
    }
    fn paladin_cd() -> crate::feature::Feature {
        let mut m = Meter::new("Channel Divinity".into(), 1, RestoreTime::default());
        m.level_scaled = Some("paladin".into());
        m.scale_table = vec![
            LevelTier {
                at_level: 2,
                uses: 1,
            },
            LevelTier {
                at_level: 10,
                uses: 2,
            },
            LevelTier {
                at_level: 17,
                uses: 3,
            },
        ];
        crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: "Channel Divinity (Paladin)".into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(m)],
        }
    }
    let mk = |first: &dyn Fn() -> crate::feature::Feature,
              second: &dyn Fn() -> crate::feature::Feature| {
        let mut c = Character::new(
            "Test".into(),
            10,
            HitPoints {
                current: 90,
                max: 90,
                level_bonus: 0,
                bonus: 0,
                health_bonus_applied: 0,
            },
            ClassType::Cleric,
            AbilityScores::default(),
        );
        c.classes.classes[0].level = Level(6);
        c.classes.classes.push(crate::sheet::class::Class {
            class: ClassType::Paladin,
            subclass: String::new(),
            spellcasting_ability: Some(Score::Cha),
            level: Level(4),
            hit_dice: ClassType::Paladin.get_hit_dice(),
            health_bonus_per_level: 0,
            healing_die_remaining: 4,
            max_healing_die: 4,
        });
        c.add_feature(first());
        c.add_feature(second());
        c.sync_grant_meters();
        c
    };
    let a = mk(&cleric_cd, &paladin_cd);
    assert_eq!(
        a.meters.meters.get("Channel Divinity").unwrap().slot_number,
        2
    );
    let b = mk(&paladin_cd, &cleric_cd);
    assert_eq!(
        b.meters.meters.get("Channel Divinity").unwrap().slot_number,
        2
    );
    // Paladin 10 / cleric 1: the paladin tier owns the pool.
    let mut c = Character::new(
        "Test".into(),
        11,
        HitPoints {
            current: 100,
            max: 100,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Paladin,
        AbilityScores::default(),
    );
    c.classes.classes[0].level = Level(10);
    c.classes.classes.push(crate::sheet::class::Class {
        class: ClassType::Cleric,
        subclass: String::new(),
        spellcasting_ability: Some(Score::Wis),
        level: Level(1),
        hit_dice: ClassType::Cleric.get_hit_dice(),
        health_bonus_per_level: 0,
        healing_die_remaining: 1,
        max_healing_die: 1,
    });
    c.add_feature(paladin_cd());
    c.add_feature(cleric_cd());
    c.sync_grant_meters();
    assert_eq!(
        c.meters.meters.get("Channel Divinity").unwrap().slot_number,
        2
    );
}

#[test]
fn tiered_charge_meters_collapse_to_highest() {
    // Fighter 3 grants "Combat Superiority (4 uses)", fighter 7
    // upgrades it to "(5 uses)": one resource, one meter.
    use crate::sheet::meter::RestoreTime;
    let mut c = Character::new(
        "Test".into(),
        8,
        HitPoints {
            current: 70,
            max: 70,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Fighter,
        AbilityScores::default(),
    );
    for (name, uses) in [
        ("Combat Superiority (4 uses)", 4),
        ("Combat Superiority (5 uses)", 5),
    ] {
        c.add_feature(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: name.into(),
            source: None,
            effects: vec![crate::feature::Effect::Meter(Meter::new(
                name.into(),
                uses,
                RestoreTime::default(),
            ))],
        });
    }
    let names: Vec<String> = c
        .meters
        .meters
        .keys()
        .filter(|k| k.starts_with("Combat Superiority"))
        .cloned()
        .collect();
    assert_eq!(names, vec!["Combat Superiority (5 uses)".to_string()]);
}

#[test]
fn pact_slot_meters_collapse_as_warlock_levels() {
    // Pact Magic is ONE shared-level pool: a level-14 warlock has
    // 3x5th, not a museum of pact_slot_1..pact_slot_5 meters.
    let mut c = Character::new(
        "Test".into(),
        14,
        HitPoints {
            current: 90,
            max: 90,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Warlock,
        AbilityScores::default(),
    );
    c.sync_spell_slots();
    let pact: Vec<String> = c
        .meters
        .meters
        .keys()
        .filter(|k| k.starts_with("pact_slot_"))
        .cloned()
        .collect();
    assert_eq!(pact, vec!["pact_slot_5".to_string()], "one pool");
    assert_eq!(c.meters.meters["pact_slot_5"].slot_number, 3);
    assert_eq!(c.pact_slots(), Some((3, 5)));
}

#[test]
fn grant_meters_scale_with_class_levels() {
    // `level_scaled` meters (sorcery points: points equal to sorcerer
    // level) track levels in the named class — multiclass-correct,
    // unlike pb_scaled or a static slot_number.
    use crate::sheet::meter::RestoreTime;
    let mut c = Character::new(
        "Test".into(),
        5,
        HitPoints {
            current: 37,
            max: 37,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Sorcerer,
        AbilityScores::default(),
    );
    let mut meter = Meter::new("Sorcery Point".into(), 2, RestoreTime::default());
    meter.level_scaled = Some("sorcerer".into());
    c.add_feature(crate::feature::Feature {
        roll_triggers: Vec::new(),
        name: "Font of Magic".into(),
        source: None,
        effects: vec![crate::feature::Effect::Meter(meter)],
    });
    assert_eq!(c.meters.meters.get("Sorcery Point").unwrap().slot_number, 5);
    // Two warlock levels must NOT add sorcery points.
    c.classes.classes.push(crate::sheet::class::Class {
        class: ClassType::Warlock,
        subclass: String::new(),
        spellcasting_ability: Some(Score::Cha),
        level: Level(2),
        hit_dice: Default::default(),
        health_bonus_per_level: 0,
        healing_die_remaining: 0,
        max_healing_die: 0,
    });
    c.sync_grant_meters();
    assert_eq!(c.meters.meters.get("Sorcery Point").unwrap().slot_number, 5);
}

#[test]
fn grant_meters_pb_multiple_and_scale_offset() {
    // "Twice your proficiency bonus" pools (Psionic Energy dice) use
    // pb_multiple; `scale_offset` rides on top of either scaling mode
    // (Healing Light's pool is 1 + levels).
    use crate::sheet::meter::RestoreTime;
    let mut c = Character::new(
        "Test".into(),
        5,
        HitPoints {
            current: 34,
            max: 34,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Fighter,
        AbilityScores::default(),
    );
    c.sync_proficiency_bonus();
    let mut dice = Meter::new("Psionic Energy Die".into(), 0, RestoreTime::default());
    dice.pb_scaled = true;
    dice.pb_multiple = 2;
    c.add_feature(crate::feature::Feature {
        roll_triggers: Vec::new(),
        name: "Psionic Power".into(),
        source: None,
        effects: vec![crate::feature::Effect::Meter(dice)],
    });
    // Level 5: PB +3, twice that is 6 dice.
    assert_eq!(
        c.meters
            .meters
            .get("Psionic Energy Die")
            .unwrap()
            .slot_number,
        6
    );
    let mut light = Meter::new("Healing Light".into(), 2, RestoreTime::default());
    light.level_scaled = Some("the-celestial".into());
    light.scale_offset = 1;
    c.add_feature(crate::feature::Feature {
        roll_triggers: Vec::new(),
        name: "Healing Light".into(),
        source: None,
        effects: vec![crate::feature::Effect::Meter(light)],
    });
    // No levels in the subclass yet: slot_number stays the base (2)
    // plus the offset.
    assert_eq!(c.meters.meters.get("Healing Light").unwrap().slot_number, 3);
    // A warlock level in the Celestial subclass feeds the pool.
    c.classes.classes.push(crate::sheet::class::Class {
        class: ClassType::Warlock,
        subclass: "the-celestial".into(),
        spellcasting_ability: Some(Score::Cha),
        level: Level(2),
        hit_dice: Default::default(),
        health_bonus_per_level: 0,
        healing_die_remaining: 0,
        max_healing_die: 0,
    });
    c.sync_grant_meters();
    assert_eq!(c.meters.meters.get("Healing Light").unwrap().slot_number, 3);
    c.classes.classes[1].level = Level(8);
    c.sync_grant_meters();
    assert_eq!(c.meters.meters.get("Healing Light").unwrap().slot_number, 9);
}
