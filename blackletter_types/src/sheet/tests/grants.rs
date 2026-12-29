//! Character engine tests: the grants slice.

use super::*;

#[test]
fn background_grants_skill_proficiencies() {
    use crate::background::Background;
    use crate::skills::Skill;
    let mut sheet = Character::default();
    let before = sheet.skill_check(&Skill::Insight);
    sheet.background = Some(Background {
        name: "Acolyte".into(),
        skill_proficiencies: vec![Skill::Insight, Skill::Religion],
        gold: 15,
        ..Default::default()
    });
    let after = sheet.skill_check(&Skill::Insight);
    assert_eq!(
        after,
        before + sheet.skills.proficiency_bonus as i64,
        "proficient"
    );
    // Lossless removal.
    sheet.background = None;
    assert_eq!(sheet.skill_check(&Skill::Insight), before);
}

#[test]
fn test_grant_apply_remove_is_lossless() {
    use crate::feature::Effect;
    let mut sheet = Character::default();
    let snapshot = sheet.clone();

    sheet.add_feat(granted_feat(
        "Alertness",
        vec![
            Effect::InitiativeBonus(2),
            Effect::AcBonus(1),
            Effect::AddProficiency(skills::Skill::Perception),
            Effect::SkillBonus {
                skill: skills::Skill::Athletics,
                bonus: 1,
            },
            Effect::AbilityScoreBonus(crate::feature::AbilityScoreBonus {
                score: Score::Wis,
                bonus: 2,
            }),
        ],
    ));

    // All default scores 10 (+0), PB +2.
    assert_eq!(sheet.initiative(), 2);
    // PB +2 from granted proficiency, +1 from the granted Wis bonus.
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 3);
    assert_eq!(sheet.skill_check(&skills::Skill::Athletics), 1);
    assert_eq!(sheet.passive_senses().perception, 13); // 10 + 3
    assert_eq!(sheet.ability_modifier_for(Score::Wis), 1); // Wis 12
    assert_eq!(sheet.modifiers().meters.len(), 0);

    assert!(sheet.has_grant("alertness")); // case-insensitive
    assert!(sheet.remove_grant("alertness"));

    // The sheet is byte-identical to before: no residue, no side effects.
    assert_eq!(sheet, snapshot);
    assert_eq!(sheet.initiative(), 0);
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 0);
    assert_eq!(sheet.passive_senses().perception, 10);
}

#[test]
fn test_granted_proficiency_is_a_union() {
    use crate::feature::{Effect, Feature};
    let mut sheet = Character::default();
    sheet.add_feature(Feature {
        roll_triggers: Vec::new(),
        name: "Feature A".to_string(),
        source: None,
        effects: vec![Effect::AddProficiency(skills::Skill::Perception)],
    });
    sheet.add_feature(Feature {
        roll_triggers: Vec::new(),
        name: "Feature B".to_string(),
        source: None,
        effects: vec![Effect::AddProficiency(skills::Skill::Perception)],
    });
    // Two sources, one proficiency: counted once (PB +2, not +4).
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 2);
    // Removing one still leaves the other.
    assert!(sheet.remove_grant("Feature A"));
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 2);
    assert!(sheet.remove_grant("Feature B"));
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 0);
}

#[test]
fn test_granted_expertise_doubles() {
    use crate::feature::{Effect, Feature};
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
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 4);
    assert!(sheet.remove_grant("Expert"));
    assert_eq!(sheet.skill_check(&skills::Skill::Perception), 0);
}

#[test]
fn test_condition_effects_and_removal() {
    let mut sheet = Character::default();
    let snapshot = sheet.clone();

    assert!(sheet.add_condition(Condition::new("Stunned", 2)));
    assert!(sheet.auto_fails_save(Score::Dex));
    assert!(sheet.auto_fails_save(Score::Str));
    assert!(!sheet.auto_fails_save(Score::Con));
    assert!(!sheet.can_take_actions());
    // SRD: Stunned gives advantage vs attacks, but melee auto-crits
    // apply only to Paralyzed/Unconscious.
    assert!(!sheet.modifiers().melee_auto_critical);
    assert!(sheet.modifiers().attacks_against_advantage);

    assert!(sheet.remove_grant("stunned")); // case-insensitive
    assert!(!sheet.auto_fails_save(Score::Dex));
    assert!(sheet.can_take_actions());
    assert_eq!(sheet, snapshot);
}

#[test]
fn test_condition_immunity_blocks_condition() {
    use crate::feature::Effect;
    let mut sheet = Character::default();
    sheet.add_feat(granted_feat(
        "Brave Heart",
        vec![Effect::ConditionImmunity(
            crate::condition::ConditionKind::Frightened,
        )],
    ));
    assert!(!sheet.add_condition(Condition::new("Frightened", 3)));
    assert!(sheet.add_condition(Condition::new("Poisoned", 3)));
    assert_eq!(sheet.conditions.conditions.len(), 1);
}

#[test]
fn test_item_equip_unequip_is_lossless() {
    use crate::feature::Effect;
    let mut sheet = Character::default();
    let base_ac = sheet.armor_class_total();

    let mut cloak = Item::new("Cloak of Protection".to_string());
    cloak.add(Effect::AcBonus(1));
    sheet
        .inventory
        .0
        .insert("Cloak of Protection".to_string(), cloak);

    // In the backpack: no effect.
    assert_eq!(sheet.armor_class_total(), base_ac);
    assert!(sheet.equip("Cloak of Protection"));
    assert_eq!(sheet.armor_class_total(), base_ac + 1);
    // "Removing" the grant unequips rather than deleting.
    assert!(sheet.remove_grant("cloak of protection"));
    assert_eq!(sheet.armor_class_total(), base_ac);
    assert!(sheet.inventory.0.contains_key("Cloak of Protection"));
}

#[test]
fn test_tick_conditions_removes_expired() {
    let mut sheet = Character::default();
    sheet.add_condition(Condition::new("Stunned", 1));
    sheet.add_condition(Condition::new("Poisoned", -1)); // permanent
    sheet.tick_conditions();
    assert_eq!(sheet.conditions.conditions.len(), 1);
    assert_eq!(sheet.conditions.conditions[0].kind.to_string(), "Poisoned");
    sheet.tick_conditions();
    assert_eq!(sheet.conditions.conditions.len(), 1);
}

#[test]
fn test_speed_and_save_bonuses() {
    use crate::feature::Effect;
    let mut sheet = Character::default();
    let base_speed = sheet.speed_total();
    let base_save = sheet.save_total(&Score::Str);

    sheet.add_feat(granted_feat(
        "Swift",
        vec![
            Effect::SpeedBonus(10),
            Effect::SaveBonus {
                score: Score::Str,
                bonus: 2,
            },
        ],
    ));
    assert_eq!(sheet.speed_total(), base_speed + 10);
    assert_eq!(sheet.save_total(&Score::Str), base_save + 2);
    assert!(sheet.remove_grant("Swift"));
    assert_eq!(sheet.speed_total(), base_speed);
    assert_eq!(sheet.save_total(&Score::Str), base_save);
}

#[test]
fn the_grant_layers_score_bonuses_reach_every_derived_number() {
    // A mountain dwarf barbarian: STR 16 written on the sheet, the
    // +2 racial riding the race row (build/mod.rs:220 keeps racial
    // out of the base). Every derived number must see 18. The Skills
    // section used to read the base and print +5 while the roll
    // itself returned +6 (live check 2026-12-12).
    let mut c = Character::new(
        "Test".into(),
        3,
        HitPoints {
            current: 35,
            max: 35,
            level_bonus: 0,
            bonus: 0,
            health_bonus_applied: 0,
        },
        ClassType::Barbarian,
        AbilityScores::default(),
    );
    c.ability_scores.str = AbilityScore::new(16, 0);
    c.ability_scores.con = AbilityScore::new(15, 0);
    c.skills.proficiency_bonus = 2;
    c.skills.proficiencies.insert(Skill::Athletics);
    c.saving_throws.con = true;
    let mut race = crate::sheet::race::Race::new("Mountain Dwarf");
    race.ability_bonuses = vec![
        crate::sheet::feature::AbilityScoreBonus {
            score: Score::Str,
            bonus: 2,
        },
        crate::sheet::feature::AbilityScoreBonus {
            score: Score::Con,
            bonus: 2,
        },
    ];
    c.race = Some(race);

    assert_eq!(c.effective_scores().get(&Score::Str).get(), 18);
    assert_eq!(c.skill_check(&Skill::Athletics), 6, "STR 18 (+4) + PB 2");
    assert_eq!(c.save_total(&Score::Con), 5, "CON 17 (+3) + prof 2");
    assert_eq!(c.passive_senses().perception, 10, "WIS 10, not proficient");
    // Short-rest hit die: average (12/2+1 = 7) plus the CON 17 mod.
    c.health.current = 20;
    c.classes.classes[0].healing_die_remaining = 1;
    let healed = c.spend_hit_die(0, false).expect("a die");
    assert_eq!(healed, 10, "7 + CON 17 (+3), not 7 + CON 15 (+2)");
}

#[test]
fn test_race_grants_are_lossless() {
    let mut sheet = Character::default();
    assert_eq!(sheet.ability_modifier_for(Score::Dex), 0);
    sheet.race = Some(Race {
        name: "Elf".to_string(),
        ability_bonuses: vec![AbilityScoreBonus {
            score: Score::Dex,
            bonus: 2,
        }],
        feature: Some(Feature {
            name: "Darkvision".to_string(),
            effects: vec![Effect::Sense(Sense::DarkVision)],
            ..Feature::default()
        }),
        ..Race::default()
    });
    assert_eq!(sheet.ability_modifier_for(Score::Dex), 1); // +2 score = +1 mod
    assert!(sheet.modifiers().has_sense(&Sense::DarkVision));

    // Racial speed overrides the sheet default.
    sheet.race = Some(Race {
        name: "Dwarf".to_string(),
        speed: Some(25),
        ..Race::default()
    });
    assert_eq!(sheet.speed_total(), 25);
    assert!(!sheet.modifiers().has_sense(&Sense::DarkVision));

    // Removing the race removes everything.
    sheet.race = None;
    assert_eq!(sheet.ability_modifier_for(Score::Dex), 0);
    assert_eq!(sheet.speed_total(), 30);
}
