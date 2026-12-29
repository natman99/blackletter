//! Modifier/list diffing helpers: what an edit changed, for the
//! report line and the wiki preview.

use super::*;

pub(super) fn diff_list<T: PartialEq + std::fmt::Debug>(
    out: &mut Vec<String>,
    label: &str,
    before: &[T],
    after: &[T],
) {
    for x in after.iter().filter(|x| !before.contains(x)) {
        out.push(format!("+{label} {x:?}"));
    }
    for x in before.iter().filter(|x| !after.contains(x)) {
        out.push(format!("-{label} {x:?}"));
    }
}

/// One Abilities row: the EFFECTIVE score beside the effective modifier,
/// with provenance tags. The row used to print `base` beside the
/// effective modifier, so a Human's +1 (a `modifiers()` bonus, never in
/// base) read as "19 (+5)" — score and bonus disagreed on screen
/// (2026-12-04, Aldric's sheet). `[ASI +n]` marks level-up bumps baked
/// into base; `[+m bonus]` marks the modifiers() layer (racial, item,
/// feature) that base does not show.
pub(super) fn ability_row_text(c: &blackletter_types::Character, score: Score) -> String {
    let from_asi: i64 = c
        .level_grants
        .iter()
        .flat_map(|g| g.deltas.iter())
        .filter(|(s, _)| *s == score)
        .map(|(_, n)| *n)
        .sum();
    let bonus = c.modifiers().score_bonus(score);
    let effective = c.ability_scores.get(&score).get() + bonus;
    let mut tag = String::new();
    if from_asi > 0 {
        tag.push_str(&format!("  [ASI +{from_asi}]"));
    }
    if bonus != 0 {
        tag.push_str(&format!("  [{bonus:+} bonus]"));
    }
    format!(
        "{:<14} {:>3}  ({:+}){tag}",
        format!("{score}"),
        effective,
        c.ability_modifier_for(score),
    )
}

/// Human-readable diff of two modifier aggregates: only what changed.
/// Text-first lines; `{:?}` on the list entries is deliberate (Score and
/// Skill debug forms read fine).
pub(super) fn diff_modifiers(before: &Modifiers, after: &Modifiers) -> Vec<String> {
    let mut out = Vec::new();
    for (label, b, a) in [
        ("AC", before.ac, after.ac),
        ("initiative", before.initiative, after.initiative),
        ("speed", before.speed, after.speed),
        (
            "HP per level",
            before.health_bonus_per_level,
            after.health_bonus_per_level,
        ),
        (
            "exhaustion",
            i64::from(before.exhaustion_level),
            i64::from(after.exhaustion_level),
        ),
    ] {
        if a != b {
            out.push(format!("{label} {:+}", a - b));
        }
    }
    diff_list(
        &mut out,
        "score bonus",
        &before.score_bonuses,
        &after.score_bonuses,
    );
    diff_list(
        &mut out,
        "skill bonus",
        &before.skill_bonuses,
        &after.skill_bonuses,
    );
    diff_list(
        &mut out,
        "save bonus",
        &before.save_bonuses,
        &after.save_bonuses,
    );
    diff_list(
        &mut out,
        "proficiency",
        &before.proficiencies,
        &after.proficiencies,
    );
    diff_list(&mut out, "expertise", &before.expertise, &after.expertise);
    diff_list(&mut out, "sense", &before.senses, &after.senses);
    diff_list(&mut out, "meter", &before.meters, &after.meters);
    diff_list(&mut out, "granted spell", &before.spells, &after.spells);
    diff_list(
        &mut out,
        "condition immunity",
        &before.condition_immunities,
        &after.condition_immunities,
    );
    diff_list(
        &mut out,
        "resistance",
        &before.resistances,
        &after.resistances,
    );
    diff_list(&mut out, "immunity", &before.immunities, &after.immunities);
    diff_list(
        &mut out,
        "vulnerability",
        &before.vulnerabilities,
        &after.vulnerabilities,
    );
    diff_list(
        &mut out,
        "armor base",
        &before.armor_bases,
        &after.armor_bases,
    );
    diff_list(
        &mut out,
        "ability adds to AC",
        &before.ability_ac_bonuses,
        &after.ability_ac_bonuses,
    );
    for (label, b, a) in [
        (
            "check disadvantage",
            before.check_disadvantage,
            after.check_disadvantage,
        ),
        (
            "attack disadvantage",
            before.attack_disadvantage,
            after.attack_disadvantage,
        ),
        (
            "attacks against you: advantage",
            before.attacks_against_advantage,
            after.attacks_against_advantage,
        ),
        (
            "attacks against you: disadvantage",
            before.attacks_against_disadvantage,
            after.attacks_against_disadvantage,
        ),
        (
            "can't take actions",
            before.cant_take_actions,
            after.cant_take_actions,
        ),
        ("speed zero", before.speed_zero, after.speed_zero),
        (
            "melee auto-critical",
            before.melee_auto_critical,
            after.melee_auto_critical,
        ),
        (
            "own attacks: advantage",
            before.own_attack_advantage,
            after.own_attack_advantage,
        ),
        ("speed halved", before.speed_halved, after.speed_halved),
        (
            "all saves disadvantaged",
            before.all_saves_disadvantaged,
            after.all_saves_disadvantaged,
        ),
        ("max HP halved", before.max_hp_halved, after.max_hp_halved),
        (
            "nonmagical weapon resistance",
            before.nonmagical_weapon_resistance,
            after.nonmagical_weapon_resistance,
        ),
        (
            "all damage resistant",
            before.all_damage_resistant,
            after.all_damage_resistant,
        ),
    ] {
        if a != b {
            out.push(format!("{}{label}", if a { "+" } else { "-" }));
        }
    }
    out
}
