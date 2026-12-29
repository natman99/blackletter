//! Monster workshop tests.

use super::*;

use crate::workshop::party::PartySnapshot;
use crate::workshop::weights::BalanceWeights;

fn spec() -> MonsterSpec {
    MonsterSpec {
        index: "test".into(),
        name: "Test".into(),
        target_cr: 1.0,
        ac: 13,
        hp_dice: Roll::from_str("8d8+8").unwrap(),
        actions: vec![MonsterAction {
            name: "Claw".into(),
            kind: ActionKind::MeleeAttack,
            to_hit: Some(4),
            save: None,
            damage: Roll::from_str("1d6+2").ok(),
            damage_type: Some(DamageType::Slashing),
            recharge: None,
            targets_assumed: 1.0,
            rider: None,
            components: vec![],
        }],
        ..Default::default()
    }
}

#[test]
fn average_hp_matches_srd_convention() {
    // SRD: 8d8+8 -> 44 (half of dice + bonus).
    let s = spec();
    assert_eq!(s.average_hp(), 44.0);
}

#[test]
fn parse_srd_defense_strings() {
    assert_eq!(
        DamageDefense::parse_srd("bludgeoning, piercing, and slashing from nonmagical weapons"),
        Some(DamageDefense::NonmagicalBps)
    );
    assert_eq!(
        DamageDefense::parse_srd(
            "bludgeoning, piercing, and slashing from nonmagical weapons that aren't silvered"
        ),
        Some(DamageDefense::NonmagicalBpsUnsilvered)
    );
    assert_eq!(
        DamageDefense::parse_srd("poison"),
        Some(DamageDefense::Type(DamageType::Poison))
    );
    assert_eq!(
        DamageDefense::parse_srd("damage from spells"),
        Some(DamageDefense::DamageFromSpells)
    );
    assert_eq!(DamageDefense::parse_srd("chaotic vibes"), None);
}

#[test]
fn evaluation_is_deterministic_and_sane() {
    let w = BalanceWeights::default();
    let p = PartySnapshot::default();
    let a = evaluate_monster(&spec(), &w, &p);
    let b = evaluate_monster(&spec(), &w, &p);
    assert_eq!(a, b);
    assert!((0.0..=30.0).contains(&a.computed_cr));
    assert!((a.dpr_3_round - 3.025).abs() < 1e-3); // 0.5*5.5 + 0.05*5.5 (+4 vs AC 15)
}

#[test]
fn more_hp_and_ac_raise_defensive_cr() {
    let w = BalanceWeights::default();
    let p = PartySnapshot::default();
    let base = evaluate_monster(&spec(), &w, &p);
    let beefy = MonsterSpec {
        ac: 18,
        hp_dice: Roll::from_str("20d10+40").unwrap(),
        ..spec()
    };
    let tuned = evaluate_monster(&beefy, &w, &p);
    assert!(tuned.defensive_cr > base.defensive_cr);
    assert!(tuned.computed_cr > base.computed_cr);
}

#[test]
fn recharge_uptime_discounts_dpr() {
    let w = BalanceWeights::default();
    let p = PartySnapshot::default();
    let always = MonsterSpec {
        actions: vec![MonsterAction {
            name: "Breath".into(),
            kind: ActionKind::SaveAoe,
            to_hit: None,
            save: Some((Score::Dex, 13)),
            damage: Roll::from_str("8d6").ok(),
            damage_type: Some(DamageType::Fire),
            recharge: None,
            targets_assumed: 2.0,
            rider: None,
            components: vec![],
        }],
        ..spec()
    };
    let recharge = MonsterSpec {
        actions: vec![MonsterAction {
            recharge: Some(6),
            ..always.actions[0].clone()
        }],
        ..spec()
    };
    let a = evaluate_monster(&always, &w, &p);
    let b = evaluate_monster(&recharge, &w, &p);
    assert!(b.dpr_3_round < a.dpr_3_round);
}
