//! Executor tests: the grants slice.

use super::*;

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
