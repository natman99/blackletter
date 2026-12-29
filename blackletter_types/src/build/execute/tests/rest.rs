//! Executor tests: the rest slice.

use super::*;

#[test]
fn rest_cycle_recovers_each_pool_by_its_own_rules() {
    // SRD 2014 play state: a short rest refills NOTHING here
    // (sorcerer slots, racial hellish rebuke, and hit dice are all
    // long-rest resources); the long rest heals to max, refills
    // slots and the racial pool, and regains spent hit dice up to
    // half the total rounded up (4 spent of 5 -> 3 regained).
    let s = spec(
        r#"{
        "name": "Emberling",
        "race": "tiefling",
        "background": "acolyte",
        "classes": [{"class": "sorcerer", "levels": 5, "subclass": "draconic"}],
        "scores": {"str": 8, "dex": 14, "con": 14, "int": 10, "wis": 11, "cha": 16},
        "choices": {"skills": ["arcana", "persuasion"],
                    "equipment": ["crossbow-light", "crossbow-bolt", "component-pouch", "dungeoneers-pack", "emblem"]},
        "spells": {"cantrips": ["fire-bolt", "light", "mage-hand", "prestidigitation", "acid-splash"],
                   "known": ["shield", "mage-armor", "burning-hands", "thunderwave", "web", "haste"]},
        "progression": {"hp": "fixed", "levels": [{"level": 4, "asi": {"cha": 2}}]}
    }"#,
    );
    let mut c = execute_build(&test_corpus(), &s, None).expect("builds");
    c.health.current = 5;
    for _ in 0..4 {
        assert!(c.spend_hit_die(0, false).is_some(), "hit die available");
    }
    assert!(c.spend_spell_slot(1), "one 1st-level slot");
    assert!(c.spend_spell_slot(2), "one 2nd-level slot");
    c.meters
        .meters
        .get_mut("Hellish Rebuke")
        .expect("racial meter")
        .spend();

    c.short_rest();
    assert_eq!(
        c.meters.meters.get("spell_slot_1").map(|m| m.spent),
        Some(1)
    );
    assert_eq!(
        c.meters.meters.get("Hellish Rebuke").map(|m| m.spent),
        Some(1)
    );
    assert_eq!(
        c.classes.classes[0].healing_die_remaining, 1,
        "short rest spends no dice"
    );
    assert_eq!(
        c.health.current, 29,
        "the rest itself heals nothing (5 + 4 dice x 6)"
    );

    c.long_rest();
    assert_eq!(c.health.current, c.health.max, "long rest heals to max");
    assert_eq!(
        c.classes.classes[0].healing_die_remaining, 4,
        "4 spent of 5 regain 3 -> 1 still spent"
    );
    assert_eq!(
        c.meters.meters.get("spell_slot_1").map(|m| m.spent),
        Some(0)
    );
    assert_eq!(
        c.meters.meters.get("spell_slot_2").map(|m| m.spent),
        Some(0)
    );
    assert_eq!(
        c.meters.meters.get("spell_slot_3").map(|m| m.slot_number),
        Some(2)
    );
    assert_eq!(
        c.meters.meters.get("Hellish Rebuke").map(|m| m.spent),
        Some(0)
    );
}

#[test]
fn short_rest_refills_short_rest_pools() {
    // Fighter: Action Surge ("short or long rest") recovers on a
    // short rest; the long-rest-only pools (slots, racial spells,
    // hit dice) do not — checked in the sibling test.
    let s = spec(
        r#"{
        "name": "Drey",
        "race": "human",
        "background": "acolyte",
        "classes": [{"class": "fighter", "levels": 5, "subclass": "champion"}],
        "scores": {"str": 16, "dex": 14, "con": 14, "int": 10, "wis": 12, "cha": 10},
        "choices": {"skills": ["athletics", "intimidation"],
                    "equipment": ["chain-mail", "longsword", "handaxe", "explorers-pack", "emblem"]},
        "progression": {"hp": "fixed", "levels": [{"level": 4, "asi": {"str": 2}}]}
    }"#,
    );
    let mut c = execute_build(&test_corpus(), &s, None).expect("builds");
    let surge = "Action Surge (1 use)";
    for name in [surge] {
        assert!(
            c.meters.meters.contains_key(name),
            "meter {name} missing: {:?}",
            c.meters.meters.keys()
        );
        let m = c.meters.meters.get_mut(name).expect("meter");
        while m.check() {
            m.spend();
        }
        assert_eq!(m.spent, m.slot_number, "{name} fully spent");
    }
    c.short_rest();
    for name in [surge] {
        assert_eq!(
            c.meters.meters.get(name).map(|m| m.spent),
            Some(0),
            "{name} back"
        );
    }
}
