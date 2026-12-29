//! Character engine tests: the armor slice.

use super::*;

fn armored_item(name: &str, effects: Vec<Effect>) -> Item {
    let mut item = Item::new(name.to_string());
    for e in effects {
        item.add(e);
    }
    item
}

#[test]
fn test_armor_class_derivation_srd() {
    let mut sheet = Character::default(); // Dex 10 (+0)
    sheet.ability_scores.dex = AbilityScore::new(14, 0); // +2
    // Unarmored: 10 + Dex.
    assert_eq!(sheet.armor_class_total(), 12);

    // Leather: 11 + Dex (uncapped).
    sheet.inventory.0.insert(
        "Leather Armor".to_string(),
        armored_item(
            "Leather Armor",
            vec![Effect::ArmorClassBase {
                base: 11,
                dex_cap: None,
            }],
        ),
    );
    sheet.equip("Leather Armor");
    assert_eq!(sheet.armor_class_total(), 13);

    // Shield: +2 flat, stacks with armor.
    sheet.inventory.0.insert(
        "Shield".to_string(),
        armored_item("Shield", vec![Effect::AcBonus(2)]),
    );
    sheet.equip("Shield");
    assert_eq!(sheet.armor_class_total(), 15);

    // Chain mail: 16, no Dex (heavy). Highest base wins over leather.
    sheet.inventory.0.insert(
        "Chain Mail".to_string(),
        armored_item(
            "Chain Mail",
            vec![Effect::ArmorClassBase {
                base: 16,
                dex_cap: Some(0),
            }],
        ),
    );
    sheet.equip("Chain Mail");
    assert_eq!(sheet.armor_class_total(), 18); // 16 + 0 + 2

    // Unequipping chain falls back to leather's formula.
    sheet.remove_grant("chain mail");
    assert_eq!(sheet.armor_class_total(), 15);

    // Flat override (statblock/house rule): formula bypassed, bonuses
    // still apply.
    sheet.armor_class.set(15);
    assert_eq!(sheet.armor_class_total(), 17); // 15 + shield 2
    sheet.armor_class.flat = None; // back to derived
    assert_eq!(sheet.armor_class_total(), 15);
}

#[test]
fn test_unarmored_defense_features() {
    // Monk-style: 10 + Dex + Wis.
    let mut sheet = Character::default();
    sheet.ability_scores.dex = AbilityScore::new(16, 0); // +3
    sheet.ability_scores.wis = AbilityScore::new(14, 0); // +2
    assert_eq!(sheet.armor_class_total(), 13); // unarmored 10 + Dex
    sheet.add_feature(Feature {
        name: "Unarmored Defense".to_string(),
        effects: vec![Effect::AbilityAcBonus(Score::Wis)],
        ..Feature::default()
    });
    assert_eq!(sheet.armor_class_total(), 15); // + Wis
    sheet.remove_grant("unarmored defense");
    assert_eq!(sheet.armor_class_total(), 13);
}

#[test]
fn test_unarmored_defense_suppressed_by_worn_armor() {
    // Barbarian-style UD (10 + Dex + Con) applies only while NOT
    // wearing armor; worn armor's formula wins outright.
    let mut sheet = Character::default();
    sheet.ability_scores.dex = AbilityScore::new(16, 0); // +3
    sheet.ability_scores.con = AbilityScore::new(16, 0); // +3
    sheet.add_feature(Feature {
        name: "Unarmored Defense".to_string(),
        effects: vec![Effect::AbilityAcBonus(Score::Con)],
        ..Feature::default()
    });
    assert_eq!(sheet.armor_class_total(), 16); // 10 + 3 + 3
    let mut chain = crate::Item::new("Chain Mail".to_string());
    chain.equipped = true;
    chain.feature = Some(Feature {
        name: "Armor Class: Chain Mail".to_string(),
        effects: vec![Effect::ArmorClassBase {
            base: 16,
            dex_cap: Some(0),
        }],
        ..Feature::default()
    });
    sheet.inventory.0.insert("chain-mail".to_string(), chain);
    assert_eq!(sheet.armor_class_total(), 16); // plate formula, no Con
}

#[test]
fn test_mage_armor_and_unarmored_defense_do_not_stack() {
    // Both are unarmored formulas; the better one wins, they never
    // add together (monk with Mage Armor: max(13, 10+Wis) + Dex).
    let mut sheet = Character::default();
    sheet.ability_scores.dex = AbilityScore::new(16, 0); // +3
    sheet.ability_scores.wis = AbilityScore::new(20, 0); // +5
    sheet.add_feature(Feature {
        name: "Mage Armor".to_string(),
        effects: vec![Effect::ArmorClassBase {
            base: 13,
            dex_cap: None,
        }],
        ..Feature::default()
    });
    sheet.add_feature(Feature {
        name: "Unarmored Defense".to_string(),
        effects: vec![Effect::AbilityAcBonus(Score::Wis)],
        ..Feature::default()
    });
    assert_eq!(sheet.armor_class_total(), 18); // max(13, 15) + 3
}
