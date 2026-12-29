//! Character engine tests: the rest slice.

use super::*;

#[test]
fn casting_mechanic_per_class_srd() {
    // SRD "Known and Prepared Spells" (Wiki/08 spellcasting.md:23-25).
    use crate::sheet::class::CastingMechanic::*;
    assert_eq!(ClassType::Cleric.casting_mechanic(), Some(Prepared));
    assert_eq!(ClassType::Paladin.casting_mechanic(), Some(Prepared));
    assert_eq!(ClassType::Ranger.casting_mechanic(), Some(Prepared));
    assert_eq!(ClassType::Druid.casting_mechanic(), Some(Prepared));
    assert_eq!(
        ClassType::Wizard.casting_mechanic(),
        Some(PreparedWithSpellbook)
    );
    assert_eq!(ClassType::Bard.casting_mechanic(), Some(Known));
    assert_eq!(ClassType::Sorcerer.casting_mechanic(), Some(Known));
    assert_eq!(ClassType::Warlock.casting_mechanic(), Some(Known));
    assert_eq!(ClassType::Fighter.casting_mechanic(), None);
    // Multiclass: the first casting class decides the UI mechanic.
    let mut sheet = Character::default();
    sheet.classes.classes[0].class = ClassType::Fighter;
    sheet.classes.classes.push(Class {
        class: ClassType::Cleric,
        ..Default::default()
    });
    assert_eq!(
        sheet.casting_mechanic(),
        Some(crate::sheet::class::CastingMechanic::Prepared)
    );
}

#[test]
fn long_rest_flags_prepared_casters_for_prep() {
    // SRD: a long rest restores slots (:35) and prepared casters pick a
    // fresh list; the flag drives the UI prompt, nothing else.
    let mut cleric = Character::new(
        "C".to_string(),
        1,
        HitPoints::new(8),
        ClassType::Cleric,
        AbilityScores::default(),
    );
    assert!(!cleric.needs_spell_prep);
    cleric.long_rest();
    assert!(cleric.needs_spell_prep);
    cleric.finish_spell_prep();
    assert!(!cleric.needs_spell_prep);

    let mut fighter = Character::new(
        "F".to_string(),
        1,
        HitPoints::new(10),
        ClassType::Fighter,
        AbilityScores::default(),
    );
    fighter.long_rest();
    assert!(!fighter.needs_spell_prep, "non-casters get no prompt");
}

#[test]
fn concentration_rules_srd_2014() {
    // Wiki/08 spellcasting.md:120-129.
    use rand::SeedableRng;
    let mut sheet = Character::default();
    sheet.ability_scores.con.base = 20;

    // One concentration at a time: the old one breaks and is reported.
    assert_eq!(sheet.start_concentration("Haste", 13), None);
    assert_eq!(
        sheet.start_concentration("Fly", 13),
        Some("Haste".to_string())
    );
    assert_eq!(sheet.concentrating.as_ref().unwrap().spell_name, "Fly");

    // DC is 10 or half the damage, whichever is higher.
    let mut rng = rand::rngs::StdRng::seed_from_u64(7);
    let light = sheet.concentration_save(&mut rng, 5).unwrap();
    assert_eq!(light.dc, 10, "half of 5 is below the floor");
    let heavy = sheet.concentration_save(&mut rng, 30).unwrap();
    assert_eq!(heavy.dc, 15, "half of 30 beats the floor");

    // State agrees with the roll either way.
    assert_eq!(heavy.broken, heavy.outcome.result.total < 15);
    assert_eq!(
        sheet.concentrating.is_none(),
        heavy.broken,
        "a failed save ends it, a saved one keeps it",
    );

    // Voluntary end, and no save when nothing is up.
    assert!(sheet.end_concentration().is_some() || heavy.broken);
    assert!(sheet.concentration_save(&mut rng, 10).is_none());
}

#[test]
fn prepared_flag_toggles() {
    let mut sheet = Character::default();
    let spell = crate::spells::Spell {
        name: "Shield of Faith".to_string(),
        ..Default::default()
    };
    sheet.spells.spells.insert(spell.name.clone(), spell);
    assert_eq!(sheet.toggle_prepared("Shield of Faith"), Some(true));
    assert!(sheet.spells.spells["Shield of Faith"].prepared);
    assert_eq!(sheet.toggle_prepared("Shield of Faith"), Some(false));
    assert_eq!(sheet.toggle_prepared("Not a Spell"), None);
}

/// A save written before `prepared` existed still loads (serde default).
#[cfg(feature = "serde")]
#[test]
fn prepared_flag_survives_old_saves() {
    let mut sheet = Character::default();
    let spell = crate::spells::Spell {
        name: "Shield of Faith".to_string(),
        ..Default::default()
    };
    sheet.spells.spells.insert(spell.name.clone(), spell);
    sheet.toggle_prepared("Shield of Faith");
    let json = serde_json::to_string(&sheet).unwrap();
    let stripped = json.replace("\"prepared\":true,", "");
    assert_ne!(json, stripped, "the field was in the save to strip");
    let back: Character = serde_json::from_str(&stripped).unwrap();
    assert!(!back.spells.spells["Shield of Faith"].prepared);
}

#[test]
fn test_long_rest_srd_2014() {
    let mut sheet = Character::new(
        "A".to_string(),
        5,
        HitPoints::new(50),
        ClassType::Fighter,
        AbilityScores::default(),
    );
    for _ in 0..5 {
        sheet.spend_hit_die(0, false);
    }
    sheet.health.hit(30);
    assert_eq!(sheet.health.current, 20);
    assert_eq!(sheet.classes[0].healing_die_remaining, 0);

    sheet.meters.meters.insert(
        "ki".to_string(),
        Meter::new(
            "ki".to_string(),
            3,
            RestoreTime {
                short_rest: true,
                long_rest: false,
            },
        ),
    );
    sheet.meters.meters.insert(
        "slots".to_string(),
        Meter::new("slots".to_string(), 4, RestoreTime::default()),
    );
    for _ in 0..3 {
        sheet.meters.meters.get_mut("ki").unwrap().spend();
    }
    for _ in 0..4 {
        sheet.meters.meters.get_mut("slots").unwrap().spend();
    }

    sheet.long_rest();
    assert_eq!(sheet.health.current, 50); // full HP
    // Half of 5 total dice, rounded up: 3 regained.
    assert_eq!(sheet.classes[0].healing_die_remaining, 3);
    // Both meters refill (ki is a "short or long rest" resource).
    assert_eq!(sheet.meters.meters["ki"].spent, 0);
    assert_eq!(sheet.meters.meters["slots"].spent, 0);
}

#[test]
fn test_short_rest_only_refills_short_meters() {
    let mut sheet = Character::default();
    sheet.meters.meters.insert(
        "ki".to_string(),
        Meter::new(
            "ki".to_string(),
            1,
            RestoreTime {
                short_rest: true,
                long_rest: false,
            },
        ),
    );
    sheet.meters.meters.insert(
        "slots".to_string(),
        Meter::new(
            "slots".to_string(),
            1,
            RestoreTime {
                short_rest: false,
                long_rest: true,
            },
        ),
    );
    sheet.meters.meters.get_mut("ki").unwrap().spend();
    sheet.meters.meters.get_mut("slots").unwrap().spend();

    sheet.short_rest();
    assert_eq!(sheet.meters.meters["ki"].spent, 0);
    assert_eq!(sheet.meters.meters["slots"].spent, 1);
}
