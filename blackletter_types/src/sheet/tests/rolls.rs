//! Character engine tests: the rolls slice.

use super::*;

#[test]
fn test_roll_save_auto_fail_and_disadvantage() {
    use crate::sheet::roll::Advantage;
    let mut sheet = Character::default();
    let mut rng = rand::rng();

    // Stunned: Str and Dex saves auto-fail (SRD).
    sheet.add_condition(Condition::new("Stunned", 2));
    let out = sheet.roll_save(&mut rng, Score::Dex, Advantage::Normal);
    assert!(out.auto_failed);
    // Stunned auto-fails but adds no disadvantage die.
    assert!(out.result.failures.is_empty());

    // Restrained: disadvantage on Dex saves only.
    sheet.remove_grant("stunned");
    sheet.add_condition(Condition::new("Restrained", 2));
    let out = sheet.roll_save(&mut rng, Score::Dex, Advantage::Normal);
    assert_eq!(out.advantage, Advantage::Disadvantage);
    assert!(!out.auto_failed);
    assert_eq!(out.result.failures.len(), 1);
    let out = sheet.roll_save(&mut rng, Score::Wis, Advantage::Normal);
    assert_eq!(out.advantage, Advantage::Normal);
}

#[test]
fn test_roll_attack_advantage_cancels() {
    use crate::sheet::roll::Advantage;
    let mut sheet = Character::default();
    let mut rng = rand::rng();

    // Poisoned: disadvantage on the sheet's attack rolls.
    sheet.add_condition(Condition::new("Poisoned", 2));
    let out = sheet.roll_attack(&mut rng, Advantage::Normal);
    assert_eq!(out.advantage, Advantage::Disadvantage);
    assert_eq!(out.result.failures.len(), 1);

    // Invisible grants own-attack advantage: cancels Poisoned.
    sheet.add_condition(Condition::new("Invisible", 2));
    let out = sheet.roll_attack(&mut rng, Advantage::Normal);
    assert_eq!(out.advantage, Advantage::Normal);
    assert!(out.result.failures.is_empty());

    // Remove the disadvantage: advantage shows through.
    sheet.remove_grant("poisoned");
    let out = sheet.roll_attack(&mut rng, Advantage::Normal);
    assert_eq!(out.advantage, Advantage::Advantage);
}

#[test]
fn test_roll_check_uses_granted_bonuses() {
    use crate::feature::{Effect, Feature};
    use crate::sheet::roll::Advantage;
    let mut sheet = Character::default();
    sheet.add_feature(Feature {
        roll_triggers: Vec::new(),
        name: "Expert".to_string(),
        source: None,
        effects: vec![
            Effect::AddProficiency(skills::Skill::Perception),
            Effect::Expertise(skills::Skill::Perception),
        ],
    });
    let mut rng = rand::rng();
    let out = sheet.roll_check(&mut rng, &skills::Skill::Perception, Advantage::Normal);
    assert_eq!(out.bonus, 4); // PB +2 doubled by expertise
    let nat = out.result.natural.expect("d20 natural exposed");
    assert_eq!(out.result.total, nat + 4);
}

#[test]
fn test_auto_critical_against() {
    let mut sheet = Character::default();
    assert!(!sheet.auto_critical_against());
    sheet.add_condition(Condition::new("Unconscious", -1));
    assert!(sheet.auto_critical_against());
    sheet.remove_grant("unconscious");
    assert!(!sheet.auto_critical_against());
}
