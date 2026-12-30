//! Log tests: the record path (server truth + pending intents),
//! undo/redo strikes, filters, and the reaction window.

use super::actions::LogInlineAction;
use super::*;
use crate::session::SessionOut;
use blackletter_protocol::ids::{OpId, TokenId, ZoneId};
use blackletter_protocol::messages::MessageBody;
use blackletter_protocol::rolls::{RollCard, RollMethod, RollSpec};
use blackletter_server::actor::Outcome;

fn out(seq: u64, bodies: Vec<MessageBody>) -> SessionOut {
    SessionOut {
        seq,
        outcome: Outcome::Applied {
            seq,
            bodies: bodies.clone(),
        },
        bodies,
    }
}

fn roll_body(op: OpId, token: TokenId, label: &str) -> MessageBody {
    MessageBody::Roll(RollCard {
        spec_op: op,
        spec: RollSpec {
            label: label.into(),
            dice: Some("1d20".into()),
            bonus: 0,
            token,
            against: None,
        },
        method: RollMethod::Digital,
        natural: Some(17),
        total: Some(17),
        crit: false,
        fumble: false,
        outcome: None,
    })
}

#[test]
fn rolls_land_in_the_log_with_their_spec_op() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let op = OpId::new_v4();
    record(
        &mut log,
        &out(3, vec![roll_body(op, tok, "1d20")]),
        &[],
        &[],
    );
    assert_eq!(log.entries.len(), 1);
    let e = &log.entries[0];
    assert_eq!(e.kind, LogKind::Roll);
    assert_eq!(e.seq, 3);
    assert_eq!(e.target_op, Some(op));
    assert_eq!(e.op_id, Some(op));
}

#[test]
fn starred_bodies_mark_entries_by_wal_seq() {
    // Plan §4b-2: the Starred body stars every entry sharing
    // the WAL seq (a command's entries share its seq), and the
    // starred set survives as client view state.
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    record(
        &mut log,
        &out(
            7,
            vec![
                MessageBody::Applied {
                    op_id: OpId::new_v4(),
                    duplicate: false,
                    tx_id: None,
                },
                MessageBody::TokenMoved {
                    token: tok,
                    from: (1, 1),
                    to: (2, 2),
                },
            ],
        ),
        &[(tok, "Rell".into())],
        &[],
    );
    assert_eq!(log.entries[0].seq, 7, "the move entry carries WAL seq 7");
    record(
        &mut log,
        &out(8, vec![MessageBody::Starred { seq: 7 }]),
        &[(tok, "Rell".into())],
        &[],
    );
    assert!(log.starred.contains(&7), "the seq is bookmarked");
    // A star for an unknown seq is a harmless no-op (the WAL is
    // the record; the view just has nothing to mark).
    record(
        &mut log,
        &out(9, vec![MessageBody::Starred { seq: 99 }]),
        &[],
        &[],
    );
    assert!(log.starred.contains(&99));
}

#[test]
fn body_derived_entries_carry_the_command_op_and_tx() {
    // The strike linkage in the REAL flow: a move entry is
    // body-derived, and the Applied ack riding the same outcome
    // stamps its op (and tx) onto the entry — so a later Undo
    // can strike it. (The hand-stamped literals in the other
    // tests assert the strike; this asserts the stamping.)
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let mv_op = OpId::new_v4();
    let tx = blackletter_protocol::ids::TxId::new_v4();
    record(
        &mut log,
        &out(
            1,
            vec![
                MessageBody::Applied {
                    op_id: mv_op,
                    duplicate: false,
                    tx_id: Some(tx),
                },
                MessageBody::TokenMoved {
                    token: tok,
                    from: (5, 5),
                    to: (1, 1),
                },
            ],
        ),
        &[(tok, "Rell".into())],
        &[],
    );
    let e = &log.entries[0];
    assert_eq!(
        e.op_id,
        Some(mv_op),
        "the move entry carries the command op"
    );
    assert_eq!(e.tx_id, Some(tx), "and the transaction group");
    // The merged group's Undone strikes it by target_ops.
    record(
        &mut log,
        &out(
            2,
            vec![MessageBody::Undone {
                op_id: OpId::new_v4(),
                target_op: mv_op,
                target_ops: vec![mv_op],
                tokens: vec![tok],
                encounters: vec![],
            }],
        ),
        &[(tok, "Rell".into())],
        &[],
    );
    assert!(log.entries[0].undone, "the body-derived entry is struck");
}

#[test]
fn a_tx_group_strikes_every_member_entry() {
    // An AoE turn: three commands share a tx; the merged group's
    // Undone names all three ops and all three entries go stale.
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let (a, b, c) = (OpId::new_v4(), OpId::new_v4(), OpId::new_v4());
    for op in [a, b, c] {
        log.pending(
            LogKind::Damage,
            None,
            vec![LogSegment::text("hit")],
            op,
            None,
        );
    }
    record(
        &mut log,
        &out(
            9,
            vec![MessageBody::Undone {
                op_id: OpId::new_v4(),
                target_op: a,
                target_ops: vec![a, b, c],
                tokens: vec![tok],
                encounters: vec![],
            }],
        ),
        &[],
        &[],
    );
    assert!(
        log.entries.iter().take(3).all(|e| e.undone),
        "all three struck"
    );
}

#[test]
fn pending_reactions_confirm_on_the_applied_ack() {
    let mut log = TableLog::default();
    let op = OpId::new_v4();
    let roll_op = OpId::new_v4();
    log.pending(
        LogKind::Reaction,
        None,
        vec![LogSegment::text("reaction")],
        op,
        Some(roll_op),
    );
    assert_eq!(log.entries[0].seq, u64::MAX, "pending until acked");
    record(
        &mut log,
        &out(
            9,
            vec![MessageBody::Applied {
                op_id: op,
                duplicate: false,
                tx_id: None,
            }],
        ),
        &[],
        &[],
    );
    assert_eq!(log.entries[0].seq, 9, "the ack stamps the WAL seq");
}

#[test]
fn filter_tiers_and_token_narrowing() {
    let tok = TokenId::new_v4();
    let mk = |kind: LogKind, actor: Option<LogSegment>| LogEntry {
        id: 0,
        seq: 1,
        at: 0,
        kind,
        round: None,
        actor,
        segments: vec![],
        op_id: None,
        tx_id: None,
        target_op: None,
        undone: false,
        actions: Vec::new(),
        action_taken: None,
    };
    let dmg = mk(LogKind::Damage, Some(LogSegment::token(tok, "Goblin")));
    let roll = mk(LogKind::Roll, None);
    let decoy = mk(LogKind::Decoy, Some(LogSegment::token(tok, "Goblin")));

    assert!(entry_passes(&dmg, LogTier::All, None));
    assert!(entry_passes(&dmg, LogTier::Combat, None));
    assert!(!entry_passes(&dmg, LogTier::Rolls, None));
    assert!(entry_passes(&roll, LogTier::Rolls, None));
    assert!(!entry_passes(&roll, LogTier::Combat, None));
    assert!(entry_passes(&decoy, LogTier::Dm, None));

    // Token narrowing: entries naming the token pass (actor or
    // segment), others drop.
    assert!(entry_passes(&dmg, LogTier::All, Some(tok)));
    assert!(!entry_passes(&roll, LogTier::All, Some(tok)));
    // Tier and token compose.
    assert!(entry_passes(&dmg, LogTier::Combat, Some(tok)));
    assert!(!entry_passes(&decoy, LogTier::Combat, Some(tok)));
}

#[test]
fn concentration_prompts_carry_actions_and_resolve_with_a_checkmark() {
    let mut log = TableLog::default();
    let caster = TokenId::new_v4();
    record(
        &mut log,
        &out(1, vec![MessageBody::ConcentrationPrompt { caster, dc: 12 }]),
        &[(caster, "Druid".into())],
        &[],
    );
    let e = &log.entries[0];
    assert_eq!(
        e.actions,
        vec![LogInlineAction::Break, LogInlineAction::MadeSave]
    );
    assert!(e.action_taken.is_none());
    // The cascade (or the y key) resolves the prompt: the entry
    // records what happened as a taken action, not new buttons.
    record(
        &mut log,
        &out(
            2,
            vec![MessageBody::ConcentrationBroken {
                caster,
                zones: vec![],
            }],
        ),
        &[(caster, "Druid".into())],
        &[],
    );
    assert_eq!(
        log.entries[0].action_taken,
        Some((LogInlineAction::Break, None)),
        "the open prompt entry is stamped"
    );
}

#[test]
fn hp_delta_records_a_signed_damage_entry() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    record(
        &mut log,
        &out(
            1,
            vec![
                MessageBody::Applied {
                    op_id: OpId::new_v4(),
                    duplicate: false,
                    tx_id: None,
                },
                MessageBody::HpDelta {
                    token: tok,
                    delta: -12,
                    hp: blackletter_protocol::view::HpView::Number {
                        current: 18,
                        max: 30,
                    },
                },
            ],
        ),
        &[(tok, "Goblin".into())],
        &[],
    );
    // The Applied ack is plumbing: exactly one entry, the damage.
    assert_eq!(log.entries.len(), 1);
    let e = &log.entries[0];
    assert_eq!(e.kind, LogKind::Damage);
    assert!(matches!(
        e.segments.as_slice(),
        [LogSegment::Delta {
            amount: -12,
            unit: "HP"
        }]
    ));
    assert!(e.actor.is_some(), "the victim is an entity segment");
}

#[test]
fn round_ticks_stamp_later_entries() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    record(
        &mut log,
        &out(
            1,
            vec![MessageBody::RoundAdvanced {
                encounter: blackletter_protocol::ids::EncounterId::new_v4(),
                round: 2,
                expired: vec![],
            }],
        ),
        &[],
        &[],
    );
    assert_eq!(
        log.entries[0].round,
        Some(2),
        "the round header carries its own round"
    );
    record(
        &mut log,
        &out(
            2,
            vec![MessageBody::TokenMoved {
                token: tok,
                from: (0, 0),
                to: (1, 1),
            }],
        ),
        &[(tok, "T".into())],
        &[],
    );
    assert_eq!(
        log.entries[1].round,
        Some(2),
        "later entries inherit the round"
    );
    // The move renders as Coord spans, not a formatted string.
    assert!(
        log.entries[1]
            .segments
            .iter()
            .any(|s| matches!(s, LogSegment::Coord { x: 1, y: 1 }))
    );
}

#[test]
fn undo_strikes_the_entry_it_reverted() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let mv_op = OpId::new_v4();
    log.push(LogEntry {
        id: 0,
        seq: 1,
        at: 0,
        kind: LogKind::Move,
        round: None,
        actor: None,
        segments: vec![LogSegment::text("moved")],
        op_id: Some(mv_op),
        tx_id: None,
        target_op: None,
        undone: false,
        actions: Vec::new(),
        action_taken: None,
    });
    record(
        &mut log,
        &out(
            2,
            vec![MessageBody::Undone {
                op_id: OpId::new_v4(),
                target_ops: vec![],
                target_op: mv_op,
                tokens: vec![tok],
                encounters: vec![],
            }],
        ),
        &[],
        &[],
    );
    assert!(log.entries[0].undone, "the reverted move is struck");
    assert_eq!(log.entries[1].kind, LogKind::Undo);
}

#[test]
fn restore_resync_bodies_are_not_recorded_as_new_actions() {
    // A restore outcome carries TokenMoved/ZonePlaced/ZoneEnded
    // resync diffs next to the Undone body: the ledger records
    // ONE Undo entry, not a fresh "moved" for the revert.
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let mv_op = OpId::new_v4();
    log.push(LogEntry {
        id: 0,
        seq: 1,
        at: 0,
        kind: LogKind::Move,
        round: None,
        actor: None,
        segments: vec![LogSegment::text("moved")],
        op_id: Some(mv_op),
        tx_id: None,
        target_op: None,
        undone: false,
        actions: Vec::new(),
        action_taken: None,
    });
    record(
        &mut log,
        &out(
            2,
            vec![
                MessageBody::Applied {
                    op_id: OpId::new_v4(),
                    duplicate: false,
                    tx_id: None,
                },
                MessageBody::TokenMoved {
                    token: tok,
                    from: (4, 2),
                    to: (0, 0),
                },
                MessageBody::Undone {
                    op_id: OpId::new_v4(),
                    target_ops: vec![],
                    target_op: mv_op,
                    tokens: vec![tok],
                    encounters: vec![],
                },
            ],
        ),
        &[],
        &[],
    );
    assert_eq!(log.entries.len(), 2, "the move + the undo, no phantom move");
    assert!(log.entries[0].undone);
    assert_eq!(log.entries[1].kind, LogKind::Undo);
}

#[test]
fn redo_unstrikes_the_entry_it_relives() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let mv_op = OpId::new_v4();
    log.push(LogEntry {
        id: 0,
        seq: 1,
        at: 0,
        kind: LogKind::Move,
        round: None,
        actor: None,
        segments: vec![LogSegment::text("moved")],
        op_id: Some(mv_op),
        tx_id: None,
        target_op: None,
        undone: true, // already struck by an undo
        actions: Vec::new(),
        action_taken: None,
    });
    record(
        &mut log,
        &out(
            3,
            vec![MessageBody::Redone {
                op_id: OpId::new_v4(),
                target_ops: vec![],
                target_op: mv_op,
                tokens: vec![tok],
                encounters: vec![],
            }],
        ),
        &[],
        &[],
    );
    assert!(!log.entries[0].undone, "the redo re-lives the entry");
    assert_eq!(log.entries[1].kind, LogKind::Undo);
    assert_eq!(log.entries[1].segments.len(), 1);
}

#[test]
fn the_reaction_window_is_the_last_five_rolls() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let ops: Vec<OpId> = (0..7).map(|_| OpId::new_v4()).collect();
    for op in &ops {
        record(
            &mut log,
            &out(1, vec![roll_body(*op, tok, "1d20")]),
            &[],
            &[],
        );
    }
    let window = log.recent_roll_ops(5);
    assert_eq!(window.len(), 5);
    assert_eq!(window[0], *ops.last().unwrap(), "newest first");
    assert!(!window.contains(&ops[0]), "the oldest two fall out");
}

#[test]
fn zone_end_labels_resolve_from_the_snapshot() {
    let mut log = TableLog::default();
    let z = ZoneId::new_v4();
    record(
        &mut log,
        &out(4, vec![MessageBody::ZoneEnded { zone: z }]),
        &[],
        &[(z, "Spike Growth".into())],
    );
    let segs = &log.entries[0].segments;
    assert!(
        matches!(&segs[1], LogSegment::Entity { kind: EntityKind::Spell, label, .. }
            if label == "Spike Growth")
    );
}

#[test]
fn rerolled_cards_resolve_to_the_newest_entry() {
    // The reroll reuses the target's spec_op: two entries share
    // it, and the jump must land on the newest (current truth).
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let op = OpId::new_v4();
    record(
        &mut log,
        &out(1, vec![roll_body(op, tok, "1d20")]),
        &[],
        &[],
    );
    record(
        &mut log,
        &out(2, vec![roll_body(op, tok, "1d20")]),
        &[],
        &[],
    );
    let e = log.roll_entry_for(op).unwrap();
    assert_eq!(e.seq, 2, "the reroll entry wins");
}

#[test]
fn actor_names_are_token_entity_segments() {
    let mut log = TableLog::default();
    let tok = TokenId::new_v4();
    let op = OpId::new_v4();
    record(
        &mut log,
        &out(3, vec![roll_body(op, tok, "1d20")]),
        &[(tok, "S1".into())],
        &[],
    );
    match &log.entries[0].actor {
        Some(LogSegment::Entity { kind, id, label }) => {
            assert_eq!(*kind, EntityKind::Token);
            assert_eq!(id, &tok.to_string());
            assert_eq!(label, "S1");
        }
        other => panic!("expected a token entity segment, got {other:?}"),
    }
}
