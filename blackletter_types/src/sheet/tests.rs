//! Character engine tests.

use super::*;
use crate::feature::{AbilityScoreBonus, Effect, Feature};
use crate::meter::{Meter, RestoreTime};
use crate::senses::Sense;
use std::str::FromStr;

#[test]
fn test_scores() {
    Score::from_str("str").unwrap();
    Score::from_str("Str").unwrap();
}

#[test]
fn test_passive_senses_srd_example() {
    // PHB passive checks: 10 + all applicable modifiers.
    // Wis 15, proficient in Perception -> passive 14.
    let mut sheet = Character::default();
    sheet.ability_scores.wis.base = 15;
    sheet
        .skills
        .proficiencies
        .set(skills::Skill::Perception, true);
    assert_eq!(sheet.passive_senses().perception, 14);
    // Investigation scales from Intelligence, not Perception.
    sheet.ability_scores.int.base = 12;
    assert_eq!(sheet.passive_senses().investigation, 11);
}

#[test]
fn test_sync_proficiency_bonus() {
    let mut sheet = Character::new(
        "A".to_string(),
        5,
        HitPoints::new(10),
        ClassType::Fighter,
        AbilityScores::default(),
    );
    assert_eq!(sheet.skills.proficiency_bonus, 3); // level 5 -> +3
    sheet.classes[0].level = Level(17);
    sheet.sync_proficiency_bonus();
    assert_eq!(sheet.skills.proficiency_bonus, 6);
}
#[cfg(feature = "serde")]
#[test]
fn sheets_predate_the_vtt_revisions() {
    // VTT plan Phase 0 back-compat contract: sheet JSON written
    // before combat_revision/build_revision existed must load with
    // both at 0 (serde(default)), and round-trip must not change
    // any pre-existing field.
    let base = Character::default();
    let mut json = serde_json::to_value(&base).expect("sheet serializes");
    let obj = json.as_object_mut().expect("sheet is an object");
    obj.remove("combat_revision");
    obj.remove("build_revision");
    let loaded: Character = serde_json::from_value(json).expect("pre-revision sheet loads");
    assert_eq!(loaded.combat_revision, 0);
    assert_eq!(loaded.build_revision, 0);
    assert_eq!(loaded.name, base.name);
    assert_eq!(loaded.health.current, base.health.current);
}
#[cfg(feature = "serde")]
#[test]
fn sheets_predate_token_defaults() {
    // Phase 0 back-compat: a sheet without the token field loads
    // with empty defaults (art/footprint/light all unset — the
    // table falls back to race size and a generated portrait).
    let mut json = serde_json::to_value(Character::default()).expect("sheet serializes");
    let obj = json.as_object_mut().expect("sheet is an object");
    obj.remove("token");
    let loaded: Character = serde_json::from_value(json).expect("pre-token sheet loads");
    assert_eq!(loaded.token.art_hash, None);
    assert_eq!(loaded.token.footprint_squares, None);
    assert_eq!(loaded.token.light, None);
    // And a configured token round-trips.
    let mut sheet = Character::default();
    sheet.token.art_hash = Some(blake3::hash(b"portrait").to_hex().to_string());
    sheet.token.light = Some(TokenLight {
        bright_ft: 20,
        dim_ft: 40,
    });
    let back: Character = serde_json::from_value(serde_json::to_value(&sheet).unwrap()).unwrap();
    assert_eq!(back.token, sheet.token);
}
fn leveled(class: ClassType, level: i64) -> Character {
    Character::new(
        "A".to_string(),
        level,
        HitPoints::new(30),
        class,
        AbilityScores::default(),
    )
}
#[test]
fn xp_advancement_table_matches_srd_and_only_suggests() {
    // Wiki/03:16-37 anchors.
    assert_eq!(Character::xp_for_level(1), Some(0));
    assert_eq!(Character::xp_for_level(5), Some(6_500));
    assert_eq!(Character::xp_for_level(20), Some(355_000));
    assert_eq!(Character::xp_for_level(21), None);
    let mut c = leveled(ClassType::Wizard, 4);
    assert_eq!(c.xp_next_threshold(), Some(6_500));
    assert!(!c.xp_ready_to_level(), "0 XP never nags");
    c.xp = 6_499;
    assert!(!c.xp_ready_to_level());
    c.xp = 6_500;
    assert!(c.xp_ready_to_level(), "suggestion only — no auto-level");
    // XP below the level's threshold is legal (XP-less tables).
    c.xp = 0;
    assert_eq!(c.classes.total_level(), 4, "no enforcement either way");
}
#[test]
fn extra_attack_does_not_stack_strongest_wins() {
    // Wiki/03:114: versions don't add together; fighter's does.
    let mut c = leveled(ClassType::Fighter, 4);
    assert_eq!(c.extra_attacks(), 0);
    c.classes.classes[0].level = Level(5);
    assert_eq!(c.extra_attacks(), 1);
    c.classes.classes[0].level = Level(11);
    assert_eq!(c.extra_attacks(), 2);
    c.classes.classes[0].level = Level(20);
    assert_eq!(c.extra_attacks(), 3);
    // Fighter 5 / rogue 5: rogue's Extra Attack grant exists but
    // must NOT add — strongest source wins.
    let mut multi = leveled(ClassType::Fighter, 5);
    multi.classes.classes.push(Class {
        class: ClassType::Rogue,
        spellcasting_ability: None,
        level: Level(5),
        hit_dice: ClassType::Rogue.get_hit_dice(),
        health_bonus_per_level: 0,
        healing_die_remaining: 5,
        subclass: String::new(),
        max_healing_die: 5,
    });
    multi.add_feature(Feature {
        name: "Extra Attack".into(),
        ..Default::default()
    });
    assert_eq!(multi.extra_attacks(), 1, "no stacking");
}
#[test]
fn test_material_component_costs() {
    use crate::spells::{MaterialComponent, Spell};
    let mut sheet = Character::default();
    assert_eq!(sheet.purse.total_cp(), 0);

    // Identify-style: 100 gp pearl, consumed.
    let identify = Spell {
        name: "identify".to_string(),
        material: Some(MaterialComponent {
            name: "a pearl worth at least 100 gp".to_string(),
            cost: 100,
            consumed: true,
        }),
        ..Spell::default()
    };
    assert!(!sheet.can_afford_material(&identify));
    assert!(!sheet.pay_material_cost(&identify));
    assert_eq!(sheet.purse.total_cp(), 0); // failed payment pays nothing
    sheet.purse.gp = 150;
    assert!(sheet.can_afford_material(&identify));
    assert!(sheet.pay_material_cost(&identify));
    assert_eq!(sheet.purse.total_cp(), 50 * 100);

    // Pouch components (cost 0 / not consumed) are free by design.
    let fireball = Spell {
        name: "fireball".to_string(),
        material: Some(MaterialComponent {
            name: "a tiny ball of bat guano and sulfur".to_string(),
            cost: 0,
            consumed: false,
        }),
        ..Spell::default()
    };
    assert!(sheet.pay_material_cost(&fireball));
    assert_eq!(sheet.purse.total_cp(), 50 * 100);
}
#[test]
fn legacy_gold_migrates_into_the_purse() {
    // A pre-purse save: {"gold": 15} with no purse.
    #[cfg(feature = "serde")]
    {
        let mut c: Character = serde_json::from_str(r#"{"name":"Old","gold":15}"#).unwrap();
        assert_eq!(c.purse.gp, 0);
        c.migrate_currency();
        assert_eq!(c.purse.gp, 15);
        assert_eq!(c.legacy_gold, 0);
        // The compat field never round-trips back out.
        let out = serde_json::to_string(&c).unwrap();
        assert!(!out.contains("legacy_gold"));
        assert!(out.contains("\"purse\""));
    }
}
fn granted_feat(name: &str, effects: Vec<crate::feature::Effect>) -> Feat {
    Feat {
        name: name.to_string(),
        desc: String::new(),
        feature: Some(crate::feature::Feature {
            roll_triggers: Vec::new(),
            name: name.to_string(),
            source: None,
            effects,
        }),
        source: None,
    }
}

mod armor;
mod death;
mod grants;
mod meters;
mod rest;
mod rolls;
mod slots;
