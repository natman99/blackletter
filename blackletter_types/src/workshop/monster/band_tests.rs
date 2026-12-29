//! Monster workshop band tests.

use super::*;

use crate::workshop::PartySnapshot;

/// A CR 5 block with 300 HP sits far above the corpus's CR-5 HP
/// band (q3 ~114): the telemetry must say so (plan Step A).
#[test]
fn out_of_band_hp_is_flagged_with_the_fitted_bands() {
    let w = crate::workshop::fitted_weights();
    assert!(!w.cr_bands.is_empty(), "fitted table carries bands");
    let mut spec = MonsterSpec {
        index: "band-probe".into(),
        name: "Band Probe".into(),
        target_cr: 5.0,
        size: "Medium".into(),
        creature_type: "beast".into(),
        abilities: crate::sheet::AbilityScores::default(),
        ac: 15,
        ac_source: "natural armor".into(),
        hp_dice: "30d10+90".parse().unwrap(),
        speeds: Speeds {
            walk: Some(30),
            climb: None,
            swim: None,
            fly: None,
            burrow: None,
            hover: false,
        },
        defenses: DefenseProfile::default(),
        traits: Vec::new(),
        actions: Vec::new(),
        legendary_actions: 0,
    };
    let _ = &mut spec;
    let r = evaluate_monster(&spec, &w, &PartySnapshot::default());
    assert!(
        r.warnings
            .iter()
            .any(|x| matches!(x, BalanceWarning::OutOfBand { which: "hp", .. })),
        "warnings: {:?}",
        r.warnings
    );
}

/// The DPR band grades the GENERIC baseline (AC 15), the same
/// basis the bands were fit on — never the party-adjusted DPR.
/// A block whose matchup DPR lands inside the band but whose
/// baseline DPR sits above q3 must still be flagged.
#[test]
fn dpr_band_grades_the_baseline_not_the_party_matchup() {
    let w = crate::workshop::fitted_weights();
    // CR 5, +8 to hit, 3d12+5: baseline DPR ~18 (above the CR-5
    // q3 ~14.5); against an AC-20 party it drops to ~12, inside
    // the band.
    let spec = MonsterSpec {
        index: "dpr-band-probe".into(),
        name: "DPR Band Probe".into(),
        target_cr: 5.0,
        size: "Medium".into(),
        creature_type: "beast".into(),
        abilities: crate::sheet::AbilityScores::default(),
        ac: 15,
        ac_source: "natural armor".into(),
        hp_dice: "10d10".parse().unwrap(),
        speeds: Speeds {
            walk: Some(30),
            climb: None,
            swim: None,
            fly: None,
            burrow: None,
            hover: false,
        },
        defenses: DefenseProfile::default(),
        traits: Vec::new(),
        actions: vec![MonsterAction {
            name: "Greataxe".into(),
            kind: ActionKind::MeleeAttack,
            to_hit: Some(8),
            save: None,
            damage: "3d12+5".parse().ok(),
            damage_type: Some(crate::sheet::damage::DamageType::Slashing),
            recharge: None,
            targets_assumed: 1.0,
            rider: None,
            components: Vec::new(),
        }],
        legendary_actions: 0,
    };
    let tanky_party = PartySnapshot {
        members: vec![crate::workshop::party::PartyMember {
            name: "Tank".into(),
            level: 5,
            ac: 20,
            max_hp: 60,
            saves: [(crate::Score::Str, 2); 6],
            magic_attacks: true,
            primary_damage: None,
        }],
    };
    let r = evaluate_monster(&spec, &w, &tanky_party);
    let band = w.band_at(5.0).expect("CR 5 carries a band");
    assert!(
        r.dpr_3_round < band.dpr[2],
        "the matchup DPR ({}) should sit inside the band (q3 {})",
        r.dpr_3_round,
        band.dpr[2]
    );
    assert!(
        r.warnings
            .iter()
            .any(|x| matches!(x, BalanceWarning::OutOfBand { which: "dpr", .. })),
        "the baseline DPR must still be flagged: {:?}",
        r.warnings
    );
}
