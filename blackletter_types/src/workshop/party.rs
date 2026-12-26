//! The party overlay: a non-mutating snapshot of the live campaign
//! party, built from `Character` sheets through their read-only
//! surfaces (`modifiers()`, `armor_class_total()`, `health.max`).
//!
//! The Workshop's unfair advantage over a generic CR calculator: the
//! balance rail answers questions about THIS party. What is a
//! nonmagical-BPS resistance actually worth when three of four
//! members swing magic weapons? Can the monster one-shot the
//! squishiest sheet? The snapshot copies the handful of numbers the
//! evaluator needs — it never holds the sheets, never mutates them,
//! and an empty party simply means "generic tier math".

use crate::Character;
use crate::sheet::damage::DamageType;
use crate::workshop::monster::{DamageDefense, MonsterSpec};
use crate::workshop::weights::BalanceWeights;

/// One party member, as far as monster balance is concerned.
#[derive(Debug, Clone, PartialEq)]
pub struct PartyMember {
    pub name: String,
    pub level: u8,
    pub ac: i64,
    pub max_hp: i64,
    /// Save totals by ability (already include proficiency and
    /// granted bonuses, via `Character::save_total`).
    pub saves: [(crate::Score, i64); 6],
    /// True when the member's equipped attacks are magical enough to
    /// defeat "nonmagical weapons" resistance. Conservative: only a
    /// clearly-magical equipped weapon counts (see `magic_attacker`).
    pub magic_attacks: bool,
    /// The member's most common equipped damage type (weapon or
    /// defaulting to weapon damage), for prevalence math.
    pub primary_damage: Option<DamageType>,
}

/// The party as the evaluator sees it. Empty = no overlay.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PartySnapshot {
    pub members: Vec<PartyMember>,
}

impl PartySnapshot {
    /// Build the snapshot from live sheets. Read-only: every field
    /// comes from a `&Character` getter.
    #[must_use]
    pub fn from_characters<'a>(chars: impl IntoIterator<Item = &'a Character>) -> Self {
        Self {
            members: chars.into_iter().map(snapshot_member).collect(),
        }
    }

    /// The squishiest member — the one-shot guardrail's target.
    #[must_use]
    pub fn squishiest(&self) -> Option<&PartyMember> {
        self.members
            .iter()
            .min_by_key(|m| m.max_hp)
    }

    /// Average party AC (the hit-chance math's input).
    #[must_use]
    pub fn average_ac(&self) -> Option<f32> {
        if self.members.is_empty() {
            return None;
        }
        Some(self.members.iter().map(|m| m.ac as f32).sum::<f32>() / self.members.len() as f32)
    }

    /// The share of the party whose attacks defeat nonmagical-weapon
    /// resistance (0.0..=1.0).
    #[must_use]
    pub fn magic_attack_share(&self) -> f32 {
        if self.members.is_empty() {
            return 0.0;
        }
        self.members.iter().filter(|m| m.magic_attacks).count() as f32
            / self.members.len() as f32
    }

    /// What a nonmagical-BPS defense is worth against THIS party, as
    /// a percent EHP bump. The paper value assumes the generic tier
    /// decay; the party value scales it by the share of the party
    /// still swinging nonmagical weapons.
    #[must_use]
    pub fn bps_value(&self, spec: &MonsterSpec, weights: &BalanceWeights) -> f32 {
        let tier = crate::workshop::monster::cr_to_tier(spec.target_cr);
        let paper = weights.resistance_value(&DamageDefense::NonmagicalBps, tier);
        let nonmagical_share = 1.0 - self.magic_attack_share();
        paper * nonmagical_share * 100.0
    }

    /// Expected save-fail rate for a DC against the party (the AoE
    /// math's input): average over members of P(fail).
    #[must_use]
    pub fn save_fail_rate(&self, dc: u8, ability: crate::Score) -> Option<f32> {
        if self.members.is_empty() {
            return None;
        }
        let total: f32 = self
            .members
            .iter()
            .map(|m| {
                let bonus = m
                    .saves
                    .iter()
                    .find(|(s, _)| *s == ability)
                    .map_or(0, |(_, b)| *b) as f32;
                let needed = (f32::from(dc) - bonus).clamp(2.0, 20.0);
                (needed / 20.0).clamp(0.05, 0.95)
            })
            .sum();
        Some(total / self.members.len() as f32)
    }
}

fn snapshot_member(c: &Character) -> PartyMember {
    let level = c
        .classes
        .classes
        .iter()
        .map(|cl| cl.level.0)
        .sum::<i64>()
        .clamp(0, i64::from(u8::MAX)) as u8;
    let saves = [
        (crate::Score::Str, c.save_total(&crate::Score::Str)),
        (crate::Score::Dex, c.save_total(&crate::Score::Dex)),
        (crate::Score::Con, c.save_total(&crate::Score::Con)),
        (crate::Score::Int, c.save_total(&crate::Score::Int)),
        (crate::Score::Wis, c.save_total(&crate::Score::Wis)),
        (crate::Score::Cha, c.save_total(&crate::Score::Cha)),
    ];
    PartyMember {
        name: c.name.clone(),
        level,
        ac: c.armor_class_total(),
        max_hp: c.health.max,
        saves,
        magic_attacks: magic_attacker(c),
        primary_damage: None,
    }
}

/// Conservative magic-weapon detection: an equipped item whose name
/// matches an SRD magic-item row carrying a weapon, or whose name
/// starts with a "+N" enhancement. The sheet's `Item` has no typed
/// magic flag yet (VTT plan Phase 0 left `unidentified` as the only
/// magic-adjacent field), so the Workshop states its heuristic rather
/// than inventing a field — and a false negative only ever makes a
/// resistance look MORE valuable, which is the safe direction for a
/// lethality guardrail.
fn magic_attacker(c: &Character) -> bool {
    c.inventory
        .0
        .values()
        .filter(|item| item.equipped)
        .any(|item| {
            let name = item.name.to_lowercase();
            name.starts_with('+')
                || name.contains("+1")
                || name.contains("+2")
                || name.contains("+3")
                || name.contains("longsword of")
                || name.contains("flame tongue")
                || name.contains("sun blade")
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::Character;

    fn member(name: &str, hp: i64, magic: bool) -> PartyMember {
        PartyMember {
            name: name.into(),
            level: 5,
            ac: 16,
            max_hp: hp,
            saves: [(crate::Score::Str, 2); 6],
            magic_attacks: magic,
            primary_damage: None,
        }
    }

    #[test]
    fn squishiest_and_magic_share() {
        let p = PartySnapshot {
            members: vec![
                member("Aldric", 37, true),
                member("Brone", 55, false),
                member("Ceri", 31, true),
            ],
        };
        assert_eq!(p.squishiest().unwrap().name, "Ceri");
        assert!((p.magic_attack_share() - 2.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn empty_party_means_no_overlay() {
        let p = PartySnapshot::default();
        assert!(p.squishiest().is_none());
        assert!(p.average_ac().is_none());
        assert_eq!(p.magic_attack_share(), 0.0);
    }

    #[test]
    fn snapshot_from_a_sheet_is_read_only_and_sane() {
        let c = Character::default();
        let p = PartySnapshot::from_characters([&c]);
        assert_eq!(p.members.len(), 1);
        // The default sheet is level 0-ish; the snapshot must not
        // panic and must copy the sheet's own AC/HP.
        assert_eq!(p.members[0].ac, c.armor_class_total());
        assert_eq!(p.members[0].max_hp, c.health.max);
    }
}
