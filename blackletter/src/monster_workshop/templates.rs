//! The quick-start template blocks.

use super::*;

/// Quick-start templates (the mockup's left rail). Each is a legal
/// block the author mutates; the numbers are starting points, not
/// claims — the telemetry rail grades them immediately.
/// A fresh block from a template archetype. If the name is taken by
/// the open block or a pending draft, the next number is appended
/// ("Brute", "Brute 2", "Brute 3").
#[must_use]
pub fn template(name: &str, taken: impl Fn(&str) -> bool) -> MonsterSpec {
    let mut n = 1;
    let (name, index) = loop {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let candidate_name = format!("{name}{suffix}");
        let candidate_index = format!(
            "workshop-{}{}",
            name.to_lowercase(),
            if n == 1 {
                String::new()
            } else {
                format!("-{n}")
            }
        );
        if !taken(&candidate_name) && !taken(&candidate_index) {
            break (candidate_name, candidate_index);
        }
        n += 1;
    };
    template_named(name, index)
}

pub(super) fn template_named(name: String, index: String) -> MonsterSpec {
    let archetype = name.clone();
    use blackletter_types::sheet::ability_score::AbilityScore;
    let mut spec = MonsterSpec {
        index,
        name,
        target_cr: 3.0,
        size: "Medium".into(),
        creature_type: "beast".into(),
        abilities: blackletter_types::sheet::AbilityScores {
            str: AbilityScore::new(16, 0),
            dex: AbilityScore::new(12, 0),
            con: AbilityScore::new(14, 0),
            int: AbilityScore::new(6, 0),
            wis: AbilityScore::new(10, 0),
            cha: AbilityScore::new(8, 0),
        },
        ac: 15,
        ac_source: "natural armor".into(),
        hp_dice: "10d10+30".parse().unwrap_or_default(),
        speeds: blackletter_types::workshop::monster::Speeds {
            walk: Some(30),
            climb: None,
            swim: None,
            fly: None,
            burrow: None,
            hover: false,
        },
        defenses: blackletter_types::workshop::monster::DefenseProfile::default(),
        traits: Vec::new(),
        actions: vec![MonsterAction {
            name: "Claw".into(),
            kind: ActionKind::MeleeAttack,
            to_hit: Some(7),
            save: None,
            damage: "2d10+5".parse().ok(),
            damage_type: Some(DamageType::Slashing),
            recharge: None,
            targets_assumed: 1.0,
            rider: None,
            components: Vec::new(),
        }],
        legendary_actions: 0,
    };
    match archetype.as_str() {
        "Skirmisher" => {
            spec.target_cr = 2.0;
            spec.ac = 15;
            spec.abilities.dex.base = 16;
            spec.abilities.str.base = 12;
            spec.hp_dice = "9d8+18".parse().unwrap_or_default();
            spec.speeds.walk = Some(40);
            spec.actions[0].to_hit = Some(6);
            spec.actions[0].damage = "1d8+4".parse().ok();
            spec.traits.push(MonsterTrait {
                name: "Nimble Escape".into(),
                desc: String::new(),
                effects: vec![TraitEffect::EffectiveAcBonus(2.0)],
            });
        }
        "Controller" => {
            spec.target_cr = 4.0;
            spec.abilities.con.base = 18;
            spec.abilities.cha.base = 18;
            spec.abilities.str.base = 12;
            spec.hp_dice = "13d8+39".parse().unwrap_or_default();
            spec.ac = 15;
            spec.traits.push(MonsterTrait {
                name: "Magic Resistance".into(),
                desc: String::new(),
                effects: vec![TraitEffect::MagicResistance],
            });
            spec.actions.push(MonsterAction {
                name: "Command Pulse".into(),
                kind: ActionKind::SaveAoe,
                to_hit: None,
                save: Some((Score::Wis, 15)),
                damage: "6d6".parse().ok(),
                damage_type: Some(DamageType::Psychic),
                recharge: None,
                targets_assumed: 2.0,
                rider: Some(ConditionKind::Frightened),
                components: Vec::new(),
            });
        }
        "Boss" => {
            spec.target_cr = 8.0;
            spec.size = "Large".into();
            spec.ac = 17;
            spec.abilities.str.base = 20;
            spec.abilities.con.base = 20;
            spec.hp_dice = "24d12+72".parse().unwrap_or_default();
            spec.legendary_actions = 3;
            spec.defenses.save_proficiencies = vec![Score::Str, Score::Con];
            spec.traits.push(MonsterTrait {
                name: "Legendary Resistance".into(),
                desc: String::new(),
                effects: vec![TraitEffect::LegendaryResistance(3)],
            });
        }
        _ => {} // Brute is the base shape.
    }
    spec
}
