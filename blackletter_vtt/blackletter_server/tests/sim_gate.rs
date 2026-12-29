//! Phase 1 exit gate (plan): deterministic simulation verifying
//! ZERO lost updates, ZERO duplicate ops, ZERO decoy wire leaks, and
//! EXACT state reconstruction from WAL replay.

use std::path::PathBuf;

use proptest::prelude::*;

use blackletter_protocol::commands::{ClientCommand, CommandPayload};
use blackletter_protocol::deltas::SheetDelta;
use blackletter_protocol::ids::{EncounterId, OpId, SessionId, TokenId};
use blackletter_protocol::view::HpView;
use blackletter_server::actor::{Outcome, TableActor};
use blackletter_server::wal;
use blackletter_table::grid::Pos;
use blackletter_table::policy::Viewer;
use blackletter_table::state::{Encounter, Token};

fn delta_strategy() -> BoxedStrategy<SheetDelta> {
    prop_oneof![
        any::<i32>().prop_map(|a| SheetDelta::AdjustHp {
            amount: a % 50,
            temp: a % 10
        }),
        (1u8..=5u8).prop_map(|l| SheetDelta::SpendSlot { level: l }),
        "[Blinded|Poisoned|Restrained]".prop_map(|n| SheetDelta::AddCondition { name: n }),
        "[Blinded|Poisoned|Restrained]".prop_map(|n| SheetDelta::RemoveCondition { name: n }),
        Just(SheetDelta::BreakConcentration),
        any::<bool>().prop_map(|s| SheetDelta::DeathSave {
            success: s,
            natural_20: false,
            natural_1: false,
        }),
    ]
    .boxed()
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "bl_sim_{tag}_{}_{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn seed_actor(
    dir: &PathBuf,
    n_tokens: usize,
    decoy: bool,
) -> (TableActor, EncounterId, Vec<TokenId>) {
    let conn = wal::open(&dir.join("events.db")).unwrap();
    let mut a = TableActor::new(conn, 64);
    let enc = EncounterId::new_v4();
    let mut ids = Vec::new();
    let mut e = Encounter {
        id: enc,
        tokens: vec![],
        zones: vec![],
        ..Default::default()
    };
    for i in 0..n_tokens {
        let t = Token {
            id: TokenId::new_v4(),
            encounter: enc,
            label: format!("T{i}"),
            pos: Pos(i as i32, 0),
            faction: blackletter_table::state::Faction::Hostile,
            hp_current: 30,
            hp_max: 30,
            temp_hp: 0,
            decoy_hp: if decoy { Some((99, 99)) } else { None },
            slots: vec![(1, 4), (2, 3)],
            conditions: vec![],
            concentrating: true,
            exhaustion: 0,
            death_saves: (0, 0),
            light: None,
            combat_revision: 0,
            sheet: None,
        };
        ids.push(t.id);
        e.tokens.push(t);
    }
    a.world.encounters.insert(enc, e);
    (a, enc, ids)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Zero lost updates + zero duplicate ops.
    #[test]
    fn no_lost_updates_no_double_apply(
        deltas in prop::collection::vec(delta_strategy(), 5..40),
        replay_frac in 0usize..4,
    ) {
        let dir = temp_dir("lost");
        let (mut a, enc, tokens) = seed_actor(&dir, 3, false);
        let session = SessionId::new_v4();

        let mut applied_ops: Vec<ClientCommand> = Vec::new();
        for (i, d) in deltas.iter().enumerate() {
            let token = tokens[i % tokens.len()];
            let cmd = ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                                tx_id: None,
                payload: CommandPayload::ApplySheetDelta { token, delta: d.clone() },
            };
            let out = a.handle(session, &cmd);
            prop_assert!(matches!(out, Outcome::Applied { .. }), "fresh op must apply: {out:?}");
            applied_ops.push(cmd);
        }

        // Replays of applied op_ids: Duplicate, zero state movement.
        let snapshot: Vec<_> = a.world.encounters[&enc].tokens.clone();
        for i in 0..replay_frac.min(applied_ops.len()) {
            let out = a.handle(session, &applied_ops[i]);
            prop_assert!(matches!(out, Outcome::Duplicate { .. }), "replay must dedup: {out:?}");
        }
        let after: Vec<_> = a.world.encounters[&enc].tokens.clone();
        prop_assert_eq!(snapshot, after, "replays changed state");

        // Each token's combat_revision counts its applied deltas
        // exactly: no lost update, no double-apply.
        for token in &tokens {
            let t = a.world.encounters[&enc].token(*token).unwrap();
            let expected = applied_ops.iter().filter(|c| matches!(&c.payload,
                CommandPayload::ApplySheetDelta { token: tk, .. } if tk == token)).count();
            prop_assert_eq!(
                t.combat_revision as usize,
                expected,
                "lost or double-applied update on token {}: rev {} vs {} deltas",
                token,
                t.combat_revision,
                expected
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Zero decoy wire leaks: non-DM viewers only ever see the
    /// decoy pair; the true HP never appears in serialized messages.
    #[test]
    fn no_decoy_leaks_on_the_wire(amounts in prop::collection::vec(-25i32..25, 1..10)) {
        let dir = temp_dir("leak");
        let (mut a, enc, tokens) = seed_actor(&dir, 2, true); // decoy (99,99)
        let session = SessionId::new_v4();
        let token = tokens[0];

        for amt in &amounts {
            let cmd = ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token,
                    delta: SheetDelta::AdjustHp { amount: *amt, temp: 0 },
                },
            };
            a.handle(session, &cmd);
        }

        let e = &a.world.encounters[&enc];
        let truth = e.token(token).unwrap();
        for viewer in [Viewer::Player(SessionId::new_v4()), Viewer::PublicScreen] {
            let view = e.hp_view(token, &viewer, false).unwrap();
            if let HpView::Number { current, max } = view {
                prop_assert_eq!((current, max), (99, 99), "decoy must render, truth leaked");
            }
            let msg = blackletter_protocol::messages::MessageBody::TokenHp { token, hp: view };
            let wire: serde_json::Value = serde_json::to_value(&msg).unwrap();
            if truth.hp_current != 99 {
                // Numeric comparison on the parsed wire — a substring
                // check would false-positive ("current":9 inside
                // "current":99).
                let leaked = wire
                    .pointer("/hp/current")
                    .and_then(|v| v.as_i64())
                    .is_some_and(|c| c == truth.hp_current as i64);
                prop_assert!(
                    !leaked,
                    "true HP {}/{} leaked to {viewer:?}",
                    truth.hp_current,
                    truth.hp_max
                );
            }
        }
        // The DM's view is the truth (the only viewer role that ever
        // receives it).
        let dm_view = e.hp_view(token, &Viewer::Dm, false).unwrap();
        prop_assert_eq!(
            dm_view,
            HpView::Number { current: truth.hp_current, max: truth.hp_max }
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Exact state reconstruction from WAL replay: crash (drop the
    /// actor), reopen the log, re-seed tokens at their snapshot
    /// state, replay — the world must match the pre-crash world.
    #[test]
    fn wal_replay_reconstructs_exactly(
        deltas in prop::collection::vec(delta_strategy(), 5..40),
    ) {
        let dir = temp_dir("replay");
        let (mut a, enc, tokens) = seed_actor(&dir, 3, false);
        let session = SessionId::new_v4();

        for (i, d) in deltas.iter().enumerate() {
            let token = tokens[i % tokens.len()];
            let cmd = ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                                tx_id: None,
                payload: CommandPayload::ApplySheetDelta { token, delta: d.clone() },
            };
            a.handle(session, &cmd);
        }
        let before = a.world.encounters[&enc].tokens.clone();
        let before_seq = a.seq;

        // Crash: fresh actor on the same file, re-seed at snapshot,
        // replay the log.
        drop(a);
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 64);
        let mut e = Encounter { id: enc, tokens: vec![], zones: vec![], ..Default::default() };
        for t in before.iter() {
            e.tokens.push(Token {
                hp_current: 30,
                hp_max: 30,
                temp_hp: 0,
                combat_revision: 0,
                conditions: vec![],
                slots: vec![(1, 4), (2, 3)],
                concentrating: true,
                death_saves: (0, 0),
                light: None,
                ..t.clone()
            });
        }
        a2.world.encounters.insert(enc, e);
        a2.replay().unwrap();
        let after = &a2.world.encounters[&enc].tokens;
        prop_assert!(before == *after, "WAL replay must reconstruct exactly");
        prop_assert_eq!(a2.seq, before_seq);
        std::fs::remove_dir_all(&dir).ok();
    }
}
