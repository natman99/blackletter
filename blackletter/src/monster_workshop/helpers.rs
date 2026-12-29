//! Free helpers: bonus lookups, word parsers, formatters.

use super::*;

// ---- display helpers ----

/// The printed save bonus: ability modifier + the CR's proficiency
/// bonus (the SRD's convention; derived, never stored).
pub(super) fn save_bonus(spec: &MonsterSpec, sc: Score) -> i64 {
    let base = match sc {
        Score::Str => spec.abilities.str.base,
        Score::Dex => spec.abilities.dex.base,
        Score::Con => spec.abilities.con.base,
        Score::Int => spec.abilities.int.base,
        Score::Wis => spec.abilities.wis.base,
        Score::Cha => spec.abilities.cha.base,
    };
    (base - 10).div_euclid(2) + i64::from(MonsterSpec::proficiency_for_cr(spec.target_cr))
}

/// The printed skill bonus: the ability modifier most associated
/// with the skill + the CR's proficiency bonus.
pub(super) fn skill_bonus(spec: &MonsterSpec, skill: &str) -> i64 {
    let sc = match skill.to_lowercase().as_str() {
        "athletics" => Score::Str,
        "acrobatics" | "sleight of hand" | "stealth" => Score::Dex,
        "arcana" | "history" | "investigation" | "nature" | "religion" => Score::Int,
        "animal handling" | "insight" | "medicine" | "perception" | "survival" => Score::Wis,
        "deception" | "intimidation" | "performance" | "persuasion" => Score::Cha,
        _ => Score::Wis,
    };
    let base = match sc {
        Score::Str => spec.abilities.str.base,
        Score::Dex => spec.abilities.dex.base,
        Score::Con => spec.abilities.con.base,
        Score::Int => spec.abilities.int.base,
        Score::Wis => spec.abilities.wis.base,
        Score::Cha => spec.abilities.cha.base,
    };
    (base - 10).div_euclid(2) + i64::from(MonsterSpec::proficiency_for_cr(spec.target_cr))
}

/// "perception" / "PERCEPTION" / "animal handling" -> "Animal Handling".
pub(super) fn skill_title(text: &str) -> String {
    text.trim()
        .split([' ', '-'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The 18 SRD skills, for the `p` picker.
pub(super) const SKILLS: [&str; 18] = [
    "Acrobatics",
    "Animal Handling",
    "Arcana",
    "Athletics",
    "Deception",
    "History",
    "Insight",
    "Intimidation",
    "Investigation",
    "Medicine",
    "Nature",
    "Perception",
    "Performance",
    "Persuasion",
    "Religion",
    "Sleight of Hand",
    "Stealth",
    "Survival",
];

pub(super) fn load_drafts(path: &std::path::Path) -> Vec<MonsterSpec> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub(super) fn save_drafts(drafts: &[MonsterSpec], path: &std::path::Path) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(drafts) {
        let _ = std::fs::write(path, text);
    }
}

/// HP displays round (27.5 -> 28), consistently in the header, the
/// telemetry rail, and the band pills — truncation made the header
/// and the warnings disagree.
pub(super) fn hp_display(hp: f32) -> String {
    format!("{}", (hp + 0.5) as i64)
}

pub(super) fn fmt_cr(cr: f32) -> String {
    if cr == cr.trunc() {
        format!("{}", cr as i64)
    } else {
        format!("{cr:.1}")
    }
}

pub(super) fn dice_text(roll: &Roll) -> String {
    // Display prints "6d10 + 12"; the ledger shows the compact form.
    roll.to_string().trim().replace(' ', "")
}

pub(super) fn defense_text(d: &DamageDefense) -> String {
    match d {
        DamageDefense::NonmagicalBps => "bludgeoning/piercing/slashing (nonmagical)".into(),
        DamageDefense::NonmagicalBpsUnsilvered => {
            "bludgeoning/piercing/slashing (nonmagical, non-silvered)".into()
        }
        DamageDefense::NonmagicalBpsUnadamantine => {
            "bludgeoning/piercing/slashing (nonmagical, non-adamantine)".into()
        }
        DamageDefense::DamageFromSpells => "damage from spells".into(),
        DamageDefense::Type(t) => format!("{t:?}").to_lowercase(),
    }
}

pub(super) fn condition_text(c: &ConditionKind) -> String {
    match c {
        ConditionKind::Custom(s) => s.clone(),
        other => format!("{other:?}").to_lowercase(),
    }
}

pub(super) fn condition_from_word(text: &str) -> ConditionKind {
    let w = text.to_lowercase();
    match w.as_str() {
        "blinded" => ConditionKind::Blinded,
        "charmed" => ConditionKind::Charmed,
        "deafened" => ConditionKind::Deafened,
        "exhaustion" | "exhausted" => ConditionKind::Exhaustion,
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
        _ => ConditionKind::Custom(w),
    }
}

pub(super) fn score_from_word(text: &str) -> Option<Score> {
    match text.to_lowercase().as_str() {
        "str" | "strength" => Some(Score::Str),
        "dex" | "dexterity" => Some(Score::Dex),
        "con" | "constitution" => Some(Score::Con),
        "int" | "intelligence" => Some(Score::Int),
        "wis" | "wisdom" => Some(Score::Wis),
        "cha" | "charisma" => Some(Score::Cha),
        _ => None,
    }
}

pub(super) fn kind_from_word(text: &str) -> Option<ActionKind> {
    match text.to_lowercase().as_str() {
        "melee" | "meleeattack" | "melee attack" => Some(ActionKind::MeleeAttack),
        "ranged" | "rangedattack" | "ranged attack" => Some(ActionKind::RangedAttack),
        "save" | "saveaoe" | "save aoe" => Some(ActionKind::SaveAoe),
        "multiattack" => Some(ActionKind::Multiattack),
        "control" => Some(ActionKind::Control),
        _ => None,
    }
}

pub(super) fn kind_label(k: ActionKind) -> &'static str {
    match k {
        ActionKind::MeleeAttack => "melee",
        ActionKind::RangedAttack => "ranged",
        ActionKind::SaveAoe => "save aoe",
        ActionKind::Multiattack => "multiattack",
        ActionKind::Control => "control",
    }
}

pub(super) fn effect_pill(e: &TraitEffect) -> String {
    match e {
        TraitEffect::AdvantageOnAttacks => "adv-on-attacks".into(),
        TraitEffect::EffectiveAcBonus(b) => format!("eff AC {b:+}"),
        TraitEffect::MagicResistance => "magic-resist".into(),
        TraitEffect::LegendaryResistance(n) => format!("leg-res x{n}"),
        TraitEffect::Regeneration { hp_per_round, .. } => format!("regen {hp_per_round}/rd"),
        TraitEffect::DeathBurst { dice, .. } => format!("death burst {}", dice_text(dice)),
        TraitEffect::Flight => "flight".into(),
        TraitEffect::Burrow => "burrow".into(),
        TraitEffect::Swim => "swim".into(),
        TraitEffect::HardControlRider => "hard rider".into(),
        TraitEffect::CustomProseOnly => "UNPRICED".into(),
    }
}
