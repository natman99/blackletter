//! Offense math: DPR, hit/save chances, and the core-offense
//! budget (root: `workshop/monster.rs`).

use super::*;

pub fn average_roll(roll: &Roll) -> f32 {
    let faces: f32 = roll.dice.iter().map(|d| (d.max() as f32 + 1.0) / 2.0).sum();
    faces + roll.bonus as f32
}

/// Expected damage of one attack action: hit chance against `ac`
/// (the party's real AC when a snapshot is attached, else AC 15, the
/// SRD-median effective AC), a crit on 20 doubling the dice, times
/// assumed targets.
#[must_use]
pub(super) fn attack_dpr(action: &MonsterAction, ac: f32) -> f32 {
    let to_hit = f32::from(action.to_hit.unwrap_or(0));
    let avg_dmg = action.damage.as_ref().map_or(0.0, |d| average_roll(d));
    if avg_dmg == 0.0 {
        return 0.0;
    }
    let hit = hit_chance(to_hit, ac);
    let crit = 0.05 * avg_dmg; // dice doubled on 20: +1x dice average
    (hit * avg_dmg + crit) * action.targets_assumed.max(1.0)
}

/// P(hit) for `to_hit` vs AC on a d20 (natural 20 always hits).
#[must_use]
pub fn hit_chance(to_hit: f32, ac: f32) -> f32 {
    let needed = (ac - to_hit).clamp(2.0, 20.0);
    let faces = (21.0 - needed).max(1.0);
    (faces / 20.0).clamp(0.05, 0.95)
}

/// P(save) for a creature at the assumed save bonus.
#[must_use]
pub(super) fn save_chance(dc: u8, assumed_save: f32) -> f32 {
    let needed = (f32::from(dc) - assumed_save).clamp(2.0, 20.0);
    ((21.0 - needed) / 20.0).clamp(0.05, 0.95)
}

/// The core offensive stats: 3-round average DPR (peak rotation: the
/// best single-action round, with recharge abilities at expected
/// uptime and multiattacks summed over their components) and the best
/// attack bonus / save DC. The calibration pipeline calls this with an
/// EMPTY party (so the fit sees the generic AC-15 / +0-save baseline),
/// and the live evaluator calls it with the real snapshot: hit chances
/// use the party's actual ACs and save actions use the party's actual
/// save totals (`PartySnapshot::save_fail_rate`).
#[must_use]
pub fn core_offense(
    spec: &MonsterSpec,
    party: &crate::workshop::party::PartySnapshot,
) -> (f32, f32, f32) {
    let ac = party.average_ac().unwrap_or(15.0);
    let mut best_attack = 0.0f32;
    let mut best_dc = 0.0f32;
    // Per-round expected damage for each action, keyed by name.
    let mut per_action: Vec<(String, f32)> = Vec::new();

    for action in &spec.actions {
        match action.kind {
            ActionKind::Multiattack => {
                let total: f32 = action
                    .components
                    .iter()
                    .filter_map(|name| {
                        spec.actions.iter().find(|a| &a.name == name).map(|c| {
                            best_attack = best_attack.max(f32::from(c.to_hit.unwrap_or(0)));
                            attack_dpr(c, ac)
                        })
                    })
                    .sum();
                if total > 0.0 {
                    per_action.push((action.name.clone(), total));
                }
            }
            ActionKind::MeleeAttack | ActionKind::RangedAttack => {
                best_attack = best_attack.max(f32::from(action.to_hit.unwrap_or(0)));
                per_action.push((action.name.clone(), attack_dpr(action, ac)));
            }
            ActionKind::SaveAoe => {
                if let Some((ability, dc)) = action.save {
                    best_dc = best_dc.max(f32::from(dc));
                    let avg = action.damage.as_ref().map_or(0.0, |d| average_roll(d));
                    // Half on a successful save (the SRD default for
                    // breath weapons and most riders). With a party,
                    // the fail rate comes from the members' real save
                    // totals; without, the assumed +0.
                    let p_fail = match party.save_fail_rate(dc, ability) {
                        Some(rate) => rate,
                        None => 1.0 - save_chance(dc, 3.0),
                    };
                    let expected = avg * (p_fail + 0.5 * (1.0 - p_fail));
                    // "Recharge 5-6" (SRD min_value 5 on 1d6): usable
                    // with probability (7 - min)/6 per round.
                    let uptime = action
                        .recharge
                        .map_or(1.0, |min| (7.0 - f32::from(min.min(6))) / 6.0);
                    per_action.push((action.name.clone(), expected * uptime));
                }
            }
            ActionKind::Control => {}
        }
    }

    // Legendary actions add roughly one extra action's worth of damage
    // per round at the block's average (2 legendary = +1 action).
    let legendary_bonus: f32 = if spec.legendary_actions > 0 {
        per_action
            .iter()
            .map(|(_, d)| *d)
            .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or(0.0)
            * (f32::from(spec.legendary_actions) / 2.0)
    } else {
        0.0
    };

    // Peak 3-round rotation: the best action every round (the DMG's
    // "average damage per round" convention for multi-round fights).
    let peak: f32 = per_action
        .iter()
        .map(|(_, d)| *d)
        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or(0.0)
        * 3.0;

    ((peak / 3.0) + legendary_bonus, best_attack, best_dc)
}
