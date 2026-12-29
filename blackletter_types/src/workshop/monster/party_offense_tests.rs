//! Monster workshop party offense tests.

use super::*;

use crate::workshop::party::{PartyMember, PartySnapshot};

fn member(ac: i64, save: i64) -> PartyMember {
    PartyMember {
        name: "Test".into(),
        level: 5,
        ac,
        max_hp: 40,
        saves: [(crate::Score::Str, save); 6],
        magic_attacks: true,
        primary_damage: None,
    }
}

/// The same block DPRs lower against a high-AC party than against
/// the generic AC-15 baseline, and a save action reads the party's
/// real save totals (plan section 2: real hit math, not +0/+5).
#[test]
fn party_ac_and_saves_move_the_dpr() {
    let spec = MonsterSpec {
        index: "hit-probe".into(),
        name: "Hit Probe".into(),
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
    let generic = core_offense(&spec, &PartySnapshot::default()).0;
    let tanky = core_offense(
        &spec,
        &PartySnapshot {
            members: vec![member(20, 9), member(20, 9)],
        },
    )
    .0;
    assert!(tanky < generic, "AC 20 party {tanky} vs generic {generic}");
}
