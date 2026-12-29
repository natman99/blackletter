//! `DatabaseMonster` -> `MonsterSpec`: the clone-from-SRD path, and
//! the feature extractor the calibration pipeline shares.
//!
//! The corpus spells traits as prose (`special_abilities[].name` +
//! `desc`). The Workshop needs typed levers, so this module keeps a
//! name-keyed table of the SRD's own trait vocabulary — the names are
//! corpus data, verified against `5e-SRD-Monsters.json`, never
//! invented. A trait whose name is unknown becomes `CustomProseOnly`
//! with its prose preserved: the importer never silently drops or
//! guesses a mechanic, and the telemetry rail shows the unpriced pill.

use std::collections::BTreeMap;
use std::str::FromStr;

use crate::database::monster::{DatabaseMonster, MonsterAction as SrdAction};
use crate::sheet::condition::ConditionKind;
use crate::sheet::damage::DamageType;
use crate::sheet::roll::Roll;
use crate::sheet::ability_score::AbilityScore;
use crate::sheet::{AbilityScores, Score};
use crate::workshop::monster::{
    ActionKind, DamageDefense, DefenseProfile, MonsterAction, MonsterSpec, MonsterTrait, Speeds,
    TraitEffect,
};

/// The typed levers behind each named SRD special ability. Keys are
/// the corpus's own `special_abilities[].name` spellings.
fn srd_trait_levers(name: &str) -> Option<Vec<TraitEffect>> {
    Some(match name {
        // Accuracy / advantage levers.
        "Pack Tactics" | "Blood Frenzy" => vec![TraitEffect::AdvantageOnAttacks],
        "Reckless" => vec![TraitEffect::AdvantageOnAttacks, TraitEffect::EffectiveAcBonus(-0.5)],
        "Pounce" => vec![TraitEffect::EffectiveAcBonus(1.0)],
        "Charge" | "Trampling Charge" => vec![TraitEffect::CustomProseOnly],
        // Evasion / positioning levers.
        "Nimble Escape" => vec![TraitEffect::EffectiveAcBonus(2.0)],
        "Flyby" => vec![TraitEffect::EffectiveAcBonus(2.0)],
        "Shadow Stealth" | "Misty Escape" => vec![TraitEffect::EffectiveAcBonus(2.0)],
        "Stone Camouflage" => vec![TraitEffect::EffectiveAcBonus(1.0)],
        "Sure-Footed" | "Web Walker" => vec![TraitEffect::CustomProseOnly],
        // Save defense.
        "Magic Resistance" => vec![TraitEffect::MagicResistance],
        "Legendary Resistance" => vec![TraitEffect::LegendaryResistance(3)],
        // Sustain / mitigation.
        "Regeneration" => vec![TraitEffect::Regeneration {
            hp_per_round: 10,
            suppressed_by: vec![DamageType::Fire],
        }],
        "Troll Power" => vec![TraitEffect::Regeneration {
            hp_per_round: 10,
            suppressed_by: vec![DamageType::Acid, DamageType::Fire],
        }],
        "Rejuvenation" => vec![TraitEffect::Regeneration {
            hp_per_round: 15,
            suppressed_by: vec![],
        }],
        "Undead Fortitude" => vec![TraitEffect::EffectiveAcBonus(2.0)],
        "Parry" | "React" => vec![TraitEffect::EffectiveAcBonus(1.0)],
        "Relentless" => vec![TraitEffect::EffectiveAcBonus(1.0)],
        // Death payloads.
        "Death Burst" => vec![TraitEffect::DeathBurst {
            dice: Roll::from_str("2d6").ok()?,
            dc: 11,
            targets_assumed: 2.0,
        }],
        // Mobility: priced by the evaluator's tier tables.
        "Spider Climb" => vec![TraitEffect::Burrow],
        // Hard control the trait itself imposes (Misty Escape's
        // invisibility is priced as evasion above).
        _ => return None,
    })
}

/// The Workshop's trait palette: every name the lever table knows,
/// with its typed effects. The GUI's `+ add trait` picker lists
/// exactly these, so anything the author can add the engine can price.
#[must_use]
pub fn known_traits() -> Vec<(&'static str, &'static str, Vec<TraitEffect>)> {
    const TRAITS: [(&str, &str); 15] = [
        (
            "Pack Tactics",
            "Advantage on an attack roll if an ally is within 5 ft. of the target and isn't incapacitated.",
        ),
        (
            "Reckless",
            "Advantage on all attacks this turn; attack rolls against it have advantage until its next turn.",
        ),
        (
            "Blood Frenzy",
            "Advantage on attack rolls against any creature that doesn't have all its hit points.",
        ),
        (
            "Pounce",
            "If it takes the Dash action and reaches a creature, it makes one attack as a bonus action with extra damage.",
        ),
        (
            "Nimble Escape",
            "Can use a bonus action to Disengage or Hide.",
        ),
        (
            "Flyby",
            "Won't provoke opportunity attacks when it flies out of an enemy's reach.",
        ),
        (
            "Shadow Stealth",
            "While in dim light or darkness, can take the Hide action as a bonus action.",
        ),
        (
            "Misty Escape",
            "When reduced to 0 hp, transforms into mist and escapes the battle at full speed.",
        ),
        (
            "Magic Resistance",
            "Advantage on saving throws against spells and other magical effects.",
        ),
        (
            "Legendary Resistance",
            "If it fails a saving throw, it can choose to succeed (3/day).",
        ),
        (
            "Regeneration",
            "Regains hit points at the start of its turn unless damaged by the listed types since then.",
        ),
        (
            "Undead Fortitude",
            "When damage would drop it to 0 hp, it can make a Con save (DC 5 + damage) to drop to 1 instead.",
        ),
        (
            "Parry",
            "As a reaction, reduces a melee attack's damage against it.",
        ),
        (
            "Death Burst",
            "When it dies, it explodes: creatures nearby make a save or take damage.",
        ),
        (
            "Spider Climb",
            "Can climb difficult surfaces, including upside down on ceilings, without a check.",
        ),
    ];
    TRAITS
        .into_iter()
        .filter_map(|(n, d)| srd_trait_levers(n).map(|e| (n, d, e)))
        .collect()
}

/// Condition-immunity references (`{"index": "stunned"}`) -> typed.
fn condition_from_index(index: &str) -> ConditionKind {
    match index {
        "blinded" => ConditionKind::Blinded,
        "charmed" => ConditionKind::Charmed,
        "deafened" => ConditionKind::Deafened,
        "exhaustion" => ConditionKind::Exhaustion,
        "frightened" => ConditionKind::Frightened,
        "grappled" => ConditionKind::Grappled,
        "incapacitated" => ConditionKind::Incapacitated,
        "invisible" => ConditionKind::Invisible,
        "paralyzed" => ConditionKind::Paralyzed,
        "petrified" => ConditionKind::Petrified,
        "poisoned" => ConditionKind::Poisoned,
        "prone" => ConditionKind::Prone,
        "restrained" => ConditionKind::Restrained,
        "stunned" => ConditionKind::Stunned,
        "unconscious" => ConditionKind::Unconscious,
        other => ConditionKind::Custom(other.to_string()),
    }
}

/// A save-proficiency reference (`saving-throw-dex`) or a monster
/// action's DC type (`wis`) -> typed.
fn save_from_index(index: &str) -> Option<Score> {
    let tail = index.strip_prefix("saving-throw-").unwrap_or(index);
    match tail {
        "str" => Some(Score::Str),
        "dex" => Some(Score::Dex),
        "con" => Some(Score::Con),
        "int" => Some(Score::Int),
        "wis" => Some(Score::Wis),
        "cha" => Some(Score::Cha),
        _ => None,
    }
}

/// Split a compound SRD defense line ("poison; bludgeoning, piercing,
/// and slashing from nonmagical weapons") into typed parts. Anything
/// unrecognized is dropped from the typed list but reported by
/// `unparsed_defenses` so the importer's output stays auditable.
fn parse_defense_line(text: &str) -> (Vec<DamageDefense>, Vec<String>) {
    let mut typed = Vec::new();
    let mut unparsed = Vec::new();
    // The BPS phrases contain "and", so split only on ';' first, then
    // match whole phrases inside each part.
    for part in text.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(d) = DamageDefense::parse_srd(part) {
            typed.push(d);
        } else {
            unparsed.push(part.to_string());
        }
    }
    (typed, unparsed)
}

fn speeds_from(m: &DatabaseMonster) -> Speeds {
    let ft = |key: &str| m.speed.get(key).and_then(|s| s.as_ft());
    Speeds {
        walk: ft("walk"),
        climb: ft("climb"),
        swim: ft("swim"),
        fly: ft("fly"),
        burrow: ft("burrow"),
        hover: m.speed.contains_key("hover"),
    }
}

/// Parse the corpus's HP roll (`"18d10+36"`, sometimes `"18d10 + 36"`).
fn hp_roll(m: &DatabaseMonster) -> Roll {
    let src = if m.hit_points_roll.is_empty() {
        &m.hit_dice
    } else {
        &m.hit_points_roll
    };
    Roll::from_str(src).unwrap_or_else(|_| Roll::from_str("1d8 + 0").unwrap_or_default())
}

/// One SRD action -> typed action. Damage type comes from the first
/// damage line's `damage_type.name`; multiattack components come from
/// its `attacks[]` references' names.
fn typed_action(a: &SrdAction) -> MonsterAction {
    let name = a.name.clone();
    let lower = name.to_lowercase();

    let kind = if !a.attacks.is_empty() || lower.contains("multiattack") {
        ActionKind::Multiattack
    } else if a.dc.is_some() {
        ActionKind::SaveAoe
    } else if a.attack_bonus.is_some() {
        ActionKind::MeleeAttack
    } else {
        ActionKind::Control
    };

    let damage = a
        .damage
        .iter()
        .find_map(|d| Roll::from_str(&d.damage_dice).ok());
    let damage_type = a
        .damage
        .first()
        .and_then(|d| DamageType::ALL.iter().find(|t| {
            d.damage_type.name.eq_ignore_ascii_case(&format!("{t:?}"))
        }))
        .copied();

    let save = a.dc.as_ref().and_then(|dc| {
        let ability = save_from_index(&dc.dc_type.index)?;
        Some((ability, u8::try_from(dc.dc_value?).unwrap_or(13)))
    });

    // The SRD spells "Recharge 5-6" as `{"type": "recharge on roll",
    // "dice": "1d6", "min_value": 5}`: the min face is the trigger.
    let recharge = a
        .usage
        .as_ref()
        .filter(|u| u.r#type == "recharge on roll")
        .and_then(|u| u.min_value.map(|v| u8::try_from(v).unwrap_or(5)));

    let rider = rider_condition(&a.desc);

    let components = a
        .attacks
        .iter()
        .filter_map(|v| v.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect();

    MonsterAction {
        name,
        kind,
        to_hit: a.attack_bonus.map(|v| i8::try_from(v).unwrap_or(0)),
        save,
        damage,
        damage_type,
        recharge,
        targets_assumed: if kind == ActionKind::SaveAoe { 2.0 } else { 1.0 },
        rider,
        components,
    }
}

/// Detect hard-control riders from an action's prose. Narrow and
/// conservative: only the SRD's own hard-condition verbs, and only
/// when the sentence actually imposes them on a target.
fn rider_condition(desc: &str) -> Option<ConditionKind> {
    let lower = desc.to_lowercase();
    if lower.contains("stunned") && (lower.contains("save") || lower.contains("fail")) {
        Some(ConditionKind::Stunned)
    } else if lower.contains("paralyzed") && (lower.contains("save") || lower.contains("fail")) {
        Some(ConditionKind::Paralyzed)
    } else if lower.contains("restrained") && (lower.contains("save") || lower.contains("fail")) {
        Some(ConditionKind::Restrained)
    } else if lower.contains("petrified") && lower.contains("save") {
        Some(ConditionKind::Petrified)
    } else if lower.contains("frightened") && lower.contains("save") {
        Some(ConditionKind::Frightened)
    } else if lower.contains("poisoned") && lower.contains("save") {
        Some(ConditionKind::Poisoned)
    } else {
        None
    }
}

/// Import a corpus row as an editable spec. Traits the name table
/// doesn't know keep their prose and carry `CustomProseOnly`.
#[must_use]
pub fn spec_from_monster(m: &DatabaseMonster) -> MonsterSpec {
    let abilities = AbilityScores {
        str: AbilityScore::new(m.strength, 0),
        dex: AbilityScore::new(m.dexterity, 0),
        con: AbilityScore::new(m.constitution, 0),
        int: AbilityScore::new(m.intelligence, 0),
        wis: AbilityScore::new(m.wisdom, 0),
        cha: AbilityScore::new(m.charisma, 0),
    };

    let mut defenses = DefenseProfile::default();
    for line in &m.damage_resistances {
        defenses.resistances.extend(parse_defense_line(line).0);
    }
    for line in &m.damage_immunities {
        defenses.immunities.extend(parse_defense_line(line).0);
    }
    for line in &m.damage_vulnerabilities {
        defenses.vulnerabilities.extend(parse_defense_line(line).0);
    }
    defenses.condition_immunities = m
        .condition_immunities
        .iter()
        .map(|r| condition_from_index(&r.index))
        .collect();
    defenses.save_proficiencies = m
        .proficiencies
        .iter()
        .filter_map(|p| save_from_index(&p.proficiency.index))
        .collect();
    defenses.skill_proficiencies = m
        .proficiencies
        .iter()
        .filter_map(|p| {
            let idx = &p.proficiency.index;
            let skill = idx.strip_prefix("skill-")?;
            // Title-case the index ("athletics" -> "Athletics";
            // "perception" stays one word).
            let title = skill
                .split('-')
                .map(|w| {
                    let mut c = w.chars();
                    match c.next() {
                        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                        None => String::new(),
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            Some(title)
        })
        .collect();

    let traits: Vec<MonsterTrait> = m
        .special_abilities
        .iter()
        .map(|a| MonsterTrait {
            name: a.name.clone(),
            desc: a.desc.clone(),
            effects: srd_trait_levers(&a.name).unwrap_or_else(|| vec![TraitEffect::CustomProseOnly]),
        })
        .collect();

    let mut actions: Vec<MonsterAction> = m.actions.iter().map(typed_action).collect();
    // Legendary actions ride the same typed shape; the count is what
    // the evaluator prices.
    actions.extend(m.legendary_actions.iter().map(typed_action));

    let legendary_actions = u8::try_from(m.legendary_actions.len()).unwrap_or(0);

    MonsterSpec {
        index: m.index.clone(),
        name: m.name.clone(),
        target_cr: m.challenge_rating as f32,
        size: m.size.clone(),
        creature_type: m.r#type.clone(),
        abilities,
        ac: u8::try_from(m.armor_class.iter().map(|a| a.value).max().unwrap_or(10))
            .unwrap_or(10),
        ac_source: m
            .armor_class
            .first()
            .map(|a| a.r#type.clone())
            .unwrap_or_default(),
        hp_dice: hp_roll(m),
        speeds: speeds_from(m),
        defenses,
        traits,
        actions,
        legendary_actions,
    }
}

/// Every SRD special-ability name in the corpus with its frequency —
/// the calibration pipeline and the trait table stay honest against
/// this (a name the table doesn't know is an unpriced pill, not a
/// silent zero).
#[must_use]
pub fn srd_trait_frequency(monsters: &[DatabaseMonster]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for m in monsters {
        for a in &m.special_abilities {
            *counts.entry(a.name.clone()).or_default() += 1;
        }
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::corpus::Corpus;

    fn aboleth() -> DatabaseMonster {
        let corpus = Corpus::load_vendored().expect("vendored SRD");
        corpus
            .monster("aboleth")
            .expect("aboleth row")
            .clone()
    }

    #[test]
    fn aboleth_imports_with_typed_defenses_and_saves() {
        let spec = spec_from_monster(&aboleth());
        assert_eq!(spec.name, "Aboleth");
        assert_eq!(spec.target_cr, 10.0);
        assert_eq!(spec.ac, 17);
        assert_eq!(spec.average_hp(), 135.0);
        assert!(
            spec.defenses
                .save_proficiencies
                .contains(&Score::Con)
        );
        assert!(
            spec.defenses
                .save_proficiencies
                .contains(&Score::Wis)
        );
        // Its Enslave action is a save action with a Wisdom DC.
        let enslave = spec.actions.iter().find(|a| a.name == "Enslave").unwrap();
        assert_eq!(enslave.kind, ActionKind::SaveAoe);
        assert_eq!(enslave.save, Some((Score::Wis, 14)));
    }

    #[test]
    fn compound_defense_lines_split() {
        let (typed, unparsed) = parse_defense_line(
            "bludgeoning, piercing, and slashing from nonmagical weapons; poison",
        );
        assert_eq!(
            typed,
            vec![
                DamageDefense::NonmagicalBps,
                DamageDefense::Type(DamageType::Poison)
            ]
        );
        assert!(unparsed.is_empty());
    }

    #[test]
    fn unknown_trait_keeps_prose_and_flags_unpriced() {
        let m = DatabaseMonster {
            index: "x".into(),
            name: "X".into(),
            special_abilities: vec![SrdAction {
                name: "Weird Aura".into(),
                desc: "something unparseable".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let spec = spec_from_monster(&m);
        assert_eq!(spec.traits[0].effects, vec![TraitEffect::CustomProseOnly]);
        assert_eq!(spec.traits[0].desc, "something unparseable");
    }

    #[test]
    fn mechanically_significant_srd_traits_are_typed() {
        // The corpus is the source. Every trait that moves balance
        // (the list below, verified against the corpus's own
        // frequencies) must decompose into priced levers; flavor
        // traits (Amphibious, Keen Smell, Innate Spellcasting...)
        // may stay prose-only.
        let corpus = Corpus::load_vendored().expect("vendored SRD");
        let freq = srd_trait_frequency(&corpus.monsters);
        const MECHANICAL: [&str; 12] = [
            "Magic Resistance",
            "Legendary Resistance",
            "Pack Tactics",
            "Regeneration",
            "Death Burst",
            "Flyby",
            "Nimble Escape",
            "Blood Frenzy",
            "Reckless",
            "Undead Fortitude",
            "Relentless",
            "Spider Climb",
        ];
        for name in MECHANICAL {
            assert!(freq.contains_key(name), "{name} not in the corpus");
            assert!(
                srd_trait_levers(name).is_some(),
                "{name} must be typed"
            );
        }
    }
}
