//! Executor tests: the gear slice.

use super::*;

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
