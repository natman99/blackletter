//! Character engine tests: the slots slice.

use super::*;

#[test]
fn spell_ability_resolves_class_ability_then_per_spell_override() {
    let mut sheet = leveled(ClassType::Wizard, 1);
    sheet.ability_scores.int.base = 16; // +3
    sheet.ability_scores.dex.base = 10; // +0
    sheet.skills.proficiency_bonus = 2;
    sheet.classes.classes[0].spellcasting_ability = Some(Score::Int);
    let mut spell = crate::spells::Spell {
        name: "Fire Bolt".into(),
        classes: vec![ClassType::Wizard],
        ..Default::default()
    };
    assert_eq!(sheet.spell_ability(&spell), Score::Int);
    assert_eq!(sheet.spell_save_dc(&spell), 8 + 2 + 3);
    assert_eq!(sheet.spell_attack_bonus(&spell), 2 + 3);
    // A feat/homebrew override pinned on the spell wins.
    spell.casting_ability = Some(Score::Dex);
    assert_eq!(sheet.spell_save_dc(&spell), 10); // DEX +0, no INT
    // Unknown class + no override: falls back to the sheet's general
    // attack ability rather than guessing.
    let orphan = crate::spells::Spell {
        name: "Mystery".into(),
        ..Default::default()
    };
    assert_eq!(sheet.spell_ability(&orphan), sheet.ability_modifier);
}

#[test]
fn multiclass_slot_math_2014() {
    // SRD multiclass spellcasting: half-caster levels contribute
    // HALF ROUNDED DOWN; a single Spellcasting class uses its own
    // table. Sorcadin (paladin 3 / sorcerer 17) = caster 18, not 19.
    let mut c = Character::new(
        "Test".into(),
        20,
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
    // Single-class paladin 3: own table (3x1st).
    c.classes.classes[0].level = Level(3);
    assert_eq!(c.spell_slots().get(&1), Some(&3));
    assert_eq!(c.spell_slots().get(&2), None);
    // Add sorcerer 17: caster level 17 + floor(3/2) = 18.
    c.classes.classes.push(crate::sheet::class::Class {
        class: ClassType::Sorcerer,
        subclass: String::new(),
        spellcasting_ability: Some(Score::Cha),
        level: Level(17),
        hit_dice: ClassType::Sorcerer.get_hit_dice(),
        health_bonus_per_level: 0,
        healing_die_remaining: 17,
        max_healing_die: 17,
    });
    assert_eq!(c.caster_level(), 18);
    let slots = c.spell_slots();
    assert_eq!(slots.get(&5), Some(&3), "18th-level row");
    assert_eq!(slots.get(&6), Some(&1));
    assert_eq!(slots.get(&9), Some(&1));
    // Ranger 5 / cleric 1: floor(5/2) + 1 = 3 -> 4x1st, 2x2nd.
    let mut r = Character::new(
        "Test".into(),
        6,
        HitPoints {
            current: 50,
            max: 50,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Ranger,
        AbilityScores::default(),
    );
    r.classes.classes[0].level = Level(5);
    r.classes.classes.push(crate::sheet::class::Class {
        class: ClassType::Cleric,
        subclass: String::new(),
        spellcasting_ability: Some(Score::Wis),
        level: Level(1),
        hit_dice: ClassType::Cleric.get_hit_dice(),
        health_bonus_per_level: 0,
        healing_die_remaining: 1,
        max_healing_die: 1,
    });
    assert_eq!(r.caster_level(), 3);
    assert_eq!(r.spell_slots().get(&2), Some(&2));
    assert_eq!(r.spell_slots().get(&3), None);
}

#[test]
fn artificer_uses_own_table_single_class() {
    // TCE artificer 20: 4/3/3/3/2 — ahead of the full table at
    // ceil(20/3)=7 the engine used to apply.
    let mut c = Character::new(
        "Test".into(),
        20,
        HitPoints {
            current: 100,
            max: 100,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Artificer,
        AbilityScores::default(),
    );
    let slots = c.spell_slots();
    assert_eq!(slots.get(&5), Some(&2));
    assert_eq!(slots.get(&4), Some(&3));
    assert_eq!(slots.get(&3), Some(&3));
    c.classes.classes[0].level = Level(11);
    assert_eq!(c.spell_slots().get(&3), Some(&3), "11th: 4/3/3");
}

#[test]
fn test_spell_slots_full_caster() {
    let sheet = leveled(ClassType::Cleric, 5);
    assert_eq!(sheet.caster_level(), 5);
    let slots = sheet.spell_slots();
    assert_eq!(slots.get(&1), Some(&4));
    assert_eq!(slots.get(&2), Some(&3));
    assert_eq!(slots.get(&3), Some(&2));
    assert_eq!(slots.get(&4), None);
}

#[test]
fn test_spell_slots_half_and_multiclass() {
    // Paladin 5: caster_level() is the multiclass formula (floor);
    // slots come from the paladin's OWN table (4x1st, 2x2nd).
    let sheet = leveled(ClassType::Paladin, 5);
    assert_eq!(sheet.caster_level(), 2);
    assert_eq!(sheet.spell_slots().get(&2), Some(&2));
    assert_eq!(sheet.spell_slots().get(&3), None);

    // Wizard 3 + Paladin 3: 3 + floor(3/2) = 4 (SRD: half levels
    // round DOWN), so 3rd-level slots are still out of reach.
    let mut sheet = leveled(ClassType::Wizard, 3);
    sheet.classes.classes.push(Class {
        level: Level(3),
        spellcasting_ability: None,
        hit_dice: ClassType::Paladin.get_hit_dice(),
        health_bonus_per_level: 0,
        class: ClassType::Paladin,
        healing_die_remaining: 3,
        subclass: String::new(),
        max_healing_die: 3,
    });
    assert_eq!(sheet.caster_level(), 4);
    assert_eq!(sheet.spell_slots().get(&3), None);
    assert_eq!(sheet.spell_slots().get(&2), Some(&3));
}

#[test]
fn test_spell_slots_sync_spend_rest() {
    let mut sheet = leveled(ClassType::Cleric, 5);
    sheet.sync_spell_slots();
    assert_eq!(sheet.meters.meters["spell_slot_1"].slot_number, 4);
    assert!(sheet.spend_spell_slot(1));
    assert_eq!(sheet.meters.meters["spell_slot_1"].spent, 1);
    assert!(sheet.spend_spell_slot(3));
    // No 9th-level slots at level 5.
    assert!(!sheet.spend_spell_slot(9));
    sheet.long_rest();
    assert_eq!(sheet.meters.meters["spell_slot_1"].spent, 0);
    assert_eq!(sheet.meters.meters["spell_slot_3"].spent, 0);
}

#[test]
fn test_spell_slots_override_roundtrip() {
    let mut sheet = leveled(ClassType::Cleric, 5);
    // House rule: one 1st-level slot, nothing else.
    sheet.spell_slots_override = Some(vec![1, 0, 0, 0, 0, 0, 0, 0, 0]);
    sheet.sync_spell_slots();
    assert_eq!(sheet.meters.meters["spell_slot_1"].slot_number, 1);
    assert!(!sheet.meters.meters.contains_key("spell_slot_2"));
    // Clearing the override restores the SRD table on next sync.
    sheet.spell_slots_override = None;
    sheet.sync_spell_slots();
    assert_eq!(sheet.meters.meters["spell_slot_1"].slot_number, 4);
    assert_eq!(sheet.meters.meters["spell_slot_2"].slot_number, 3);
}

#[test]
fn test_pact_magic_short_rest() {
    let mut sheet = leveled(ClassType::Warlock, 5);
    assert_eq!(sheet.pact_slots(), Some((2, 3)));
    assert_eq!(sheet.caster_level(), 0); // Pact doesn't combine
    sheet.sync_spell_slots();
    let m = &sheet.meters.meters["pact_slot_3"];
    assert_eq!(m.slot_number, 2);
    assert!(m.restore.short_rest);
    assert!(sheet.spend_spell_slot(3));
    assert!(sheet.spend_spell_slot(3));
    assert!(!sheet.spend_spell_slot(3));
    sheet.short_rest();
    assert_eq!(sheet.meters.meters["pact_slot_3"].spent, 0);
}
