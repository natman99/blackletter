//! Character engine tests: the death slice.

use super::*;
use crate::damage::{DamageType, ResistanceState};

#[test]
fn test_damage_while_down() {
    let mut sheet = leveled(ClassType::Fighter, 1);
    sheet.health.current = 0;
    sheet.damage_while_down(1, false);
    assert_eq!(sheet.death_saves.failures, 1);
    sheet.damage_while_down(1, true); // crit: two failures
    assert_eq!(sheet.death_saves.failures, 3);
    assert!(sheet.is_dead());

    // SRD instant death from FULL HP: overflow >= max HP kills outright
    // (Wiki/07 combat.md:434 example: 12 max, at 6, takes 18 -> dead).
    let mut c = leveled(ClassType::Fighter, 1);
    c.health.max = 12;
    c.health.current = 6;
    assert!(c.check_instant_death(18));
    assert!(c.is_dead());
    let mut c = leveled(ClassType::Fighter, 1);
    c.health.max = 12;
    c.health.current = 6;
    assert!(
        !c.check_instant_death(17),
        "overflow 11 < max 12: down, not dead"
    );
    assert_eq!(c.health.current, 6, "non-lethal check mutates nothing");

    // Massive damage (>= max HP): instant death.
    let mut sheet2 = leveled(ClassType::Fighter, 1);
    sheet2.health.current = 0;
    sheet2.damage_while_down(30, false);
    assert!(sheet2.is_dead());
}

#[test]
fn test_death_saves_terminate() {
    use crate::death::DeathSaveOutcome::*;
    use rand::SeedableRng;
    // Deterministic seeds: every run of saves must end in one of the
    // terminal outcomes, and counts must stay SRD-consistent.
    let mut saw_dead = false;
    let mut saw_stable = false;
    let mut saw_revived = false;
    for seed in 0..40u64 {
        let mut sheet = Character::default();
        sheet.health.current = 0;
        let mut rng = rand::rngs::StdRng::seed_from_u64(seed);
        for _ in 0..40 {
            let (r, o) = sheet.roll_death_save(&mut rng);
            match o {
                Dead => {
                    assert!(sheet.is_dead());
                    saw_dead = true;
                    break;
                }
                Stable => {
                    assert!(sheet.death_saves.stable);
                    saw_stable = true;
                    break;
                }
                Revived => {
                    assert_eq!(r.natural, Some(20));
                    assert_eq!(sheet.health.current, 1);
                    saw_revived = true;
                    break;
                }
                Success | Failure => {
                    assert!(sheet.death_saves.failures < 3);
                    assert!(sheet.death_saves.successes < 3);
                }
            }
        }
    }
    assert!(saw_dead && saw_stable && saw_revived);
}

#[test]
fn test_exhaustion_srd_ladder() {
    let mut sheet = leveled(ClassType::Fighter, 1); // max HP 30, speed 30
    assert_eq!(sheet.speed_total(), 30);

    sheet.set_exhaustion(1);
    assert!(sheet.modifiers().check_disadvantage);
    assert!(!sheet.modifiers().attack_disadvantage);

    sheet.set_exhaustion(2);
    assert_eq!(sheet.speed_total(), 15); // halved

    sheet.set_exhaustion(3);
    assert!(sheet.modifiers().attack_disadvantage);
    assert!(sheet.modifiers().all_saves_disadvantaged);
    assert_eq!(
        sheet.modifiers().save_advantage(Score::Con),
        crate::sheet::roll::Advantage::Disadvantage
    );

    sheet.set_exhaustion(4);
    assert_eq!(sheet.max_health_total(), 15); // halved

    sheet.set_exhaustion(5);
    assert_eq!(sheet.speed_total(), 0);

    sheet.set_exhaustion(6);
    assert!(sheet.is_dead()); // level 6: death

    // Long rest reduces by 1 (SRD, with food/drink assumed).
    sheet.set_exhaustion(3);
    sheet.long_rest();
    assert_eq!(sheet.exhaustion, 2);

    // add_exhaustion stacks and clamps at 6.
    sheet.set_exhaustion(0);
    sheet.add_exhaustion(2);
    sheet.add_exhaustion(10);
    assert_eq!(sheet.exhaustion, 6);
}

fn res_feat(name: &str, effects: Vec<Effect>) -> Feat {
    Feat {
        name: name.to_string(),
        desc: String::new(),
        feature: Some(Feature {
            name: name.to_string(),
            effects,
            ..Feature::default()
        }),
        source: None,
    }
}

#[test]
fn test_resistance_grant_remove_lossless() {
    let mut sheet = Character::default();
    assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 11), 11);
    sheet.add_feat(res_feat(
        "Fire Resistance",
        vec![Effect::Resistance(DamageType::Fire)],
    ));
    assert_eq!(
        sheet.resistance_state(DamageType::Fire, true),
        ResistanceState::Resistant
    );
    assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 11), 5); // halved, floor
    assert_eq!(sheet.apply_resistance(DamageType::Cold, true, 11), 11);
    sheet.remove_grant("fire resistance");
    assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 11), 11);
}

#[test]
fn test_immunity_and_vulnerability() {
    let mut sheet = Character::default();
    sheet.add_feat(res_feat(
        "Bait",
        vec![
            Effect::Immunity(DamageType::Poison),
            Effect::Vulnerability(DamageType::Radiant),
        ],
    ));
    assert_eq!(sheet.apply_resistance(DamageType::Poison, false, 20), 0);
    assert_eq!(sheet.apply_resistance(DamageType::Radiant, false, 7), 14);
}

#[test]
fn test_nonmagical_weapon_resistance() {
    let mut sheet = Character::default();
    sheet.add_feat(res_feat(
        "Werewolf-ish",
        vec![Effect::NonmagicalWeaponResistance],
    ));
    assert_eq!(sheet.apply_resistance(DamageType::Slashing, false, 9), 4); // nonmagical
    assert_eq!(sheet.apply_resistance(DamageType::Slashing, true, 9), 9); // magical: full
    assert_eq!(sheet.apply_resistance(DamageType::Fire, false, 9), 9); // not weapon damage
}

#[test]
fn test_petrified_resists_all_damage() {
    let mut sheet = Character::default();
    sheet.add_condition(Condition::new("Petrified", -1));
    assert_eq!(
        sheet.resistance_state(DamageType::Acid, true),
        ResistanceState::Resistant
    );
    assert_eq!(sheet.apply_resistance(DamageType::Acid, true, 8), 4);
    assert_eq!(
        sheet.resistance_state(DamageType::Poison, false),
        ResistanceState::Immune
    );
    sheet.remove_grant("petrified");
    assert_eq!(sheet.apply_resistance(DamageType::Acid, true, 8), 8);
}

#[test]
fn test_resistance_and_vulnerability_cancel() {
    let mut sheet = Character::default();
    sheet.add_feat(res_feat(
        "Mixed",
        vec![
            Effect::Resistance(DamageType::Fire),
            Effect::Vulnerability(DamageType::Fire),
        ],
    ));
    assert_eq!(
        sheet.resistance_state(DamageType::Fire, true),
        ResistanceState::Normal
    );
    assert_eq!(sheet.apply_resistance(DamageType::Fire, true, 10), 10);
}
