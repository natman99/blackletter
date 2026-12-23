//! The single-writer actor loop (plan §"Sync & State"). One owner
//! thread holds `World` (encounters + sheets); commands arrive over
//! a channel; every accepted command: dedup -> CAS -> WAL append ->
//! apply -> broadcast viewer-resolved messages.
//!
//! The loop is a plain struct + methods rather than a thread: the
//! transport (Phase 2) feeds it and reads its outputs; the proptest
//! sim drives it directly. Single-writer is the *ownership* invariant
//! (only `World::apply` mutates), not a threading requirement.

use std::collections::VecDeque;

use blackletter_protocol::commands::{ClientCommand, CommandPayload};
use blackletter_protocol::ids::{OpId, SessionId, TokenId};
use blackletter_protocol::messages::{MessageBody, RejectKind};
use blackletter_table::state::Encounter;

use crate::wal;

/// Bounded per-session op_id ring (plan: "bounded per-session ring
/// buffer of applied op_ids so reconnect retries never double-apply").
#[derive(Debug)]
pub struct DedupRing {
    capacity: usize,
    order: VecDeque<OpId>,
    seen: std::collections::HashSet<OpId>,
}

impl DedupRing {
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            order: VecDeque::with_capacity(capacity),
            seen: std::collections::HashSet::new(),
        }
    }

    /// True if fresh (and records it); false if already applied.
    pub fn note(&mut self, op: OpId) -> bool {
        if self.seen.contains(&op) {
            return false;
        }
        self.seen.insert(op);
        self.order.push_back(op);
        if self.order.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        true
    }
}

/// What the actor owns: encounters keyed by id. Sheets attach to
/// tokens server-side (the token mirror holds the `Character`).
#[derive(Debug, Default)]
pub struct World {
    pub encounters: std::collections::HashMap<blackletter_protocol::ids::EncounterId, Encounter>,
}

/// The actor's durable side: WAL connection + dedup rings + seq.
pub struct TableActor {
    pub world: World,
    pub log: rusqlite::Connection,
    pub seq: u64,
    /// One ring per session (plan's per-session buffer).
    rings: std::collections::HashMap<SessionId, DedupRing>,
    ring_capacity: usize,
    /// Universal undo (plan §"server-backed undo stack (`u`)"): the
    /// pre-mutation snapshot of every undoable command, newest last.
    /// Exact snapshots, not inverted deltas (temp-HP absorption is
    /// not invertible by negation).
    undo_stack: Vec<(TokenId, blackletter_protocol::commands::TokenSnapshot)>,
}

/// Outcome of handling one command: what to broadcast (already
/// viewer-resolved by the caller's fan-out, or a raw body the
/// transport projects per viewer) — kept as bodies here; the
/// projection fan-out is Phase 2's transport concern, but the
/// *decision* (applied/rejected/duplicate) is the actor's.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Applied { seq: u64, bodies: Vec<MessageBody> },
    Duplicate { seq: u64 },
    Rejected { kind: RejectKind, reason: String },
}

impl TableActor {
    #[must_use]
    pub fn new(log: rusqlite::Connection, ring_capacity: usize) -> Self {
        let seq = wal::last_seq(&log).unwrap_or(0);
        Self {
            world: World::default(),
            log,
            seq,
            rings: std::collections::HashMap::new(),
            ring_capacity,
            undo_stack: Vec::new(),
        }
    }

    fn ring(&mut self, session: SessionId) -> &mut DedupRing {
        self.rings
            .entry(session)
            .or_insert_with(|| DedupRing::new(self.ring_capacity))
    }

    /// The full accept path, in order: dedup -> CAS -> WAL -> apply.
    /// WAL-before-apply is the crash-safety rule: if we crash after
    /// the append, replay rebuilds the state; if we crash before it,
    /// the command never happened.
    pub fn handle(&mut self, session: SessionId, cmd: &ClientCommand) -> Outcome {
        // 1. Dedup (per-session ring).
        if !self.ring(session).note(cmd.op_id) {
            return Outcome::Duplicate { seq: self.seq };
        }
        // 2. Resolve the subject encounter/token for CAS + apply.
        let (encounter, token) = match &cmd.payload {
            CommandPayload::ApplySheetDelta { token, .. } => {
                let enc = self.find_token_encounter(*token);
                (enc, Some(*token))
            }
            CommandPayload::MoveToken { token, .. } => {
                let enc = self.find_token_encounter(*token);
                (enc, Some(*token))
            }
            CommandPayload::SetTokenLight { token, .. } => {
                let enc = self.find_token_encounter(*token);
                (enc, Some(*token))
            }
            // Undo/Ping are table-wide: resolve to any encounter is
            // wrong; they bypass the token-subject path.
            CommandPayload::Undo {} | CommandPayload::Ping { .. } => (None, None),
            CommandPayload::UndoState { token, .. } => {
                let enc = self.find_token_encounter(*token);
                (enc, Some(*token))
            }
            _ => (None, None),
        };
        // Undo/Ping have no token subject: handle them before the
        // encounter gate.
        match &cmd.payload {
            CommandPayload::Ping { cell } => {
                let seq = match wal::append(&self.log, cmd) {
                    Ok(s) => s,
                    Err(e) => {
                        return Outcome::Rejected {
                            kind: RejectKind::UnknownId,
                            reason: format!("event log write failed: {e}"),
                        };
                    }
                };
                self.seq = seq;
                return Outcome::Applied {
                    seq,
                    bodies: vec![
                        MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                        MessageBody::Pinged { cell: *cell },
                    ],
                };
            }
            CommandPayload::Undo {} => {
                let Some((token, prev)) = self.undo_stack.pop() else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: "nothing to undo".into(),
                    };
                };
                // The restore is itself a logged command (replay sees
                // it), with a fresh op_id so it dedups independently.
                let restore = ClientCommand {
                    op_id: OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    payload: CommandPayload::UndoState {
                        token,
                        prev: Box::new(prev.clone()),
                    },
                };
                let seq = match wal::append(&self.log, &restore) {
                    Ok(s) => s,
                    Err(e) => {
                        // Put the snapshot back: the undo did not happen.
                        self.undo_stack.push((token, prev));
                        return Outcome::Rejected {
                            kind: RejectKind::UnknownId,
                            reason: format!("event log write failed: {e}"),
                        };
                    }
                };
                self.seq = seq;
                for enc in self.world.encounters.values_mut() {
                    if let Some(t) = enc.token_mut(token) {
                        t.restore(&prev);
                        break;
                    }
                }
                return Outcome::Applied {
                    seq,
                    bodies: vec![
                        MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                        MessageBody::Undone { op_id: cmd.op_id, token },
                    ],
                };
            }
            _ => {}
        }
        let Some(encounter_id) = encounter else {
            return Outcome::Rejected {
                kind: RejectKind::UnknownId,
                reason: "no encounter holds that token".into(),
            };
        };
        // 3. CAS: combat deltas check expected_combat_revision.
        if let Some(expected) = cmd.expected_combat_revision {
            let enc = self.world.encounters.get(&encounter_id).expect("just found");
            let cur = token.and_then(|t| enc.token(t)).map(|t| t.combat_revision);
            if cur != Some(expected) {
                return Outcome::Rejected {
                    kind: RejectKind::StaleRevision,
                    reason: format!(
                        "expected combat revision {expected}, table is at {cur:?}"
                    ),
                };
            }
        }
        // 4. WAL append BEFORE applying (immutable, crash-safe).
        let seq = match wal::append(&self.log, cmd) {
            Ok(s) => s,
            Err(e) => {
                // A UNIQUE hit here means the op was applied in a
                // previous life of this process (ring forgot, log
                // didn't): that's a duplicate, not a failure.
                if e.to_string().contains("UNIQUE") {
                    return Outcome::Duplicate { seq: self.seq };
                }
                return Outcome::Rejected {
                    kind: RejectKind::UnknownId,
                    reason: format!("event log write failed: {e}"),
                };
            }
        };
        self.seq = seq;
        // 5. Apply to the world. Undo restores are NOT themselves
        // undoable (undoing an undo would loop the stack).
        if !matches!(cmd.payload, CommandPayload::UndoState { .. }) {
            if let Some(t) = token {
                // Snapshot first (ends the world borrow), then push.
                let snap = self
                    .world
                    .encounters
                    .get(&encounter_id)
                    .and_then(|e| e.token(t))
                    .map(|t| t.snapshot());
                if let Some(snap) = snap {
                    self.undo_stack.push((t, snap));
                }
            }
        }
        let enc = self.world.encounters.get_mut(&encounter_id).expect("just found");
        let bodies = match &cmd.payload {
            CommandPayload::UndoState { token, prev } => {
                enc.token_mut(*token).expect("found above").restore(prev);
                vec![
                    MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    MessageBody::Undone { op_id: cmd.op_id, token: *token },
                ]
            }
            CommandPayload::ApplySheetDelta { token, delta } => {
                match enc.apply_delta(*token, delta) {
                    Some(_rev) => vec![MessageBody::Applied { op_id: cmd.op_id, duplicate: false }],
                    None => {
                        // The WAL row exists but the token vanished
                        // between find and apply — impossible in the
                        // single-writer loop; treat as a bug guard.
                        debug_assert!(false, "token vanished mid-apply");
                        return Outcome::Rejected {
                            kind: RejectKind::UnknownId,
                            reason: "token vanished".into(),
                        };
                    }
                }
            }
            CommandPayload::SetTokenLight { token, radii_ft } => {
                // SRD light is in feet; clamp to a sane table range
                // rather than trusting the client's numbers.
                let clamped = radii_ft.map(|(b, d)| (b.min(300), d.min(600)));
                let t = enc.token_mut(*token).expect("found above");
                t.light = clamped;
                vec![
                    MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    MessageBody::TokenLight { token: *token, radii_ft: clamped },
                ]
            }
            CommandPayload::MoveToken { token, to } => {
                let (from, ok) = {
                    let t = enc.token(*token).expect("found above");
                    (t.pos, true)
                };
                if ok {
                    enc.token_mut(*token).expect("found").pos =
                        blackletter_table::grid::Pos(to.0, to.1);
                    vec![
                        MessageBody::TokenMoved {
                            token: *token,
                            from: (from.0, from.1),
                            to: *to,
                        },
                        MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    ]
                } else {
                    return Outcome::Rejected {
                        kind: RejectKind::IllegalMove,
                        reason: "path invalid".into(),
                    };
                }
            }
            other => {
                // Rolls/zones/chat land with their table-side
                // handlers in the next step; accepted + logged now.
                vec![
                    MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    MessageBody::Chat {
                        from: format!("{session}"),
                        text: format!("queued: {other:?}"),
                        whisper: false,
                    },
                ]
            }
        };
        Outcome::Applied { seq, bodies }
    }

    fn find_token_encounter(&self, token: TokenId) -> Option<blackletter_protocol::ids::EncounterId> {
        self.world
            .encounters
            .iter()
            .find(|(_, e)| e.token(token).is_some())
            .map(|(id, _)| *id)
    }

    /// Replay the WAL into the World (crash recovery; the exit
    /// gate's "exact state reconstruction from WAL replay"). Contract:
    /// call on a FRESHLY SEEDED world (tokens at their snapshot state,
    /// zero deltas applied) — replay then re-applies every logged
    /// delta in seq order. Replaying onto a live world would double-
    /// apply; the recovery path always starts from a fresh actor.
    pub fn replay(&mut self) -> anyhow::Result<usize> {
        let events = wal::read_after(&self.log, 0)?;
        let mut applied = 0;
        for ev in events {
            // Replay bypasses dedup/CAS (the log is the truth; those
            // gates already passed once) and re-applies directly.
            // Undo restores replay too: the log is the truth, and
            // replaying the original + its restore lands the same
            // final state as the live run did.
            match &ev.command.payload {
                CommandPayload::ApplySheetDelta { token, delta } => {
                    for enc in self.world.encounters.values_mut() {
                        if enc.token(*token).is_some() {
                            enc.apply_delta(*token, delta);
                            applied += 1;
                            break;
                        }
                    }
                }
                CommandPayload::MoveToken { token, to } => {
                    for enc in self.world.encounters.values_mut() {
                        if let Some(t) = enc.token_mut(*token) {
                            t.pos = blackletter_table::grid::Pos(to.0, to.1);
                            applied += 1;
                            break;
                        }
                    }
                }
                CommandPayload::SetTokenLight { token, radii_ft } => {
                    for enc in self.world.encounters.values_mut() {
                        if let Some(t) = enc.token_mut(*token) {
                            // Same clamp as the live path (the log
                            // stores the client's numbers; the apply
                            // normalizes them identically).
                            t.light = radii_ft.map(|(b, d)| (b.min(300), d.min(600)));
                            applied += 1;
                            break;
                        }
                    }
                }
                CommandPayload::UndoState { token, prev } => {
                    for enc in self.world.encounters.values_mut() {
                        if let Some(t) = enc.token_mut(*token) {
                            t.restore(prev);
                            applied += 1;
                            break;
                        }
                    }
                }
                _ => {}
            }
            // Tokens/encounters must be re-seeded by the caller's
            // snapshot + log; the sim suite seeds them identically.
        }
        self.seq = wal::last_seq(&self.log)?;
        Ok(applied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_protocol::commands::{ClientCommand, CommandPayload};
    use blackletter_protocol::deltas::SheetDelta;
    use blackletter_protocol::ids::{EncounterId, OpId};
    use blackletter_table::state::Token;

    fn actor(tag: &str) -> (TableActor, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_actor_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conn = wal::open(&dir.join("events.db")).unwrap();
        (TableActor::new(conn, 8), dir)
    }

    fn seed_token(a: &mut TableActor) -> (EncounterId, TokenId) {
        let enc = EncounterId::new_v4();
        let t = Token {
            id: TokenId::new_v4(),
            encounter: enc,
            label: "T".into(),
            pos: blackletter_table::grid::Pos(0, 0),
            faction: blackletter_table::state::Faction::Hostile,
            hp_current: 10,
            hp_max: 10,
            temp_hp: 0,
            decoy_hp: None,
            slots: vec![],
            conditions: vec![],
            concentrating: false,
            exhaustion: 0,
            death_saves: (0, 0),
            light: None,
            combat_revision: 0,
            sheet: None,
        };
        let id = t.id;
        a.world.encounters.entry(enc).or_default().tokens.push(t);
        (enc, id)
    }

    #[test]
    fn dedup_ring_evicts_at_capacity() {
        let mut r = DedupRing::new(2);
        let (a, b, c) = (OpId::new_v4(), OpId::new_v4(), OpId::new_v4());
        assert!(r.note(a) && r.note(b));
        assert!(!r.note(a), "fresh within window");
        assert!(r.note(c), "evicts a");
        assert!(r.note(a), "a forgotten after eviction");
    }

    #[test]
    fn apply_then_duplicate_then_stale() {
        let (mut a, dir) = actor("dedup");
        let session = SessionId::new_v4();
        let (_enc, token) = seed_token(&mut a);
        let cmd = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: Some(0),
            payload: CommandPayload::ApplySheetDelta {
                token,
                delta: SheetDelta::AdjustHp { amount: -4, temp: 0 },
            },
        };
        let out = a.handle(session, &cmd);
        assert!(matches!(out, Outcome::Applied { seq: 1, .. }), "{out:?}");
        // Same op_id again: duplicate, no double-apply.
        let out2 = a.handle(session, &cmd);
        assert!(matches!(out2, Outcome::Duplicate { .. }));
        let hp = a.world.encounters.values().next().unwrap().token(token).unwrap().hp_current;
        assert_eq!(hp, 6, "applied exactly once");
        // Stale CAS: expected 0 again after the bump.
        let stale = ClientCommand {
            op_id: OpId::new_v4(),
            expected_combat_revision: Some(0),
            ..cmd.clone()
        };
        let out3 = a.handle(session, &stale);
        assert!(matches!(out3, Outcome::Rejected { kind: RejectKind::StaleRevision, .. }));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn wal_append_precedes_apply_and_replay_reconstructs() {
        let (mut a, dir) = actor("replay");
        let session = SessionId::new_v4();
        let (enc, token) = seed_token(&mut a);
        for amt in [-3, -2] {
            let cmd = ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::ApplySheetDelta {
                    token,
                    delta: SheetDelta::AdjustHp { amount: amt, temp: 0 },
                },
            };
            assert!(matches!(a.handle(session, &cmd), Outcome::Applied { .. }));
        }
        // Crash: new actor on the same log, re-seed tokens, replay.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.world
            .encounters
            .entry(enc)
            .or_default()
            .tokens
            .push(Token {
                id: token,
                encounter: enc,
                label: "T".into(),
                pos: blackletter_table::grid::Pos(0, 0),
                faction: blackletter_table::state::Faction::Hostile,
                hp_current: 10,
                hp_max: 10,
                temp_hp: 0,
                decoy_hp: None,
                slots: vec![],
                conditions: vec![],
                concentrating: false,
                exhaustion: 0,
                death_saves: (0, 0),
                light: None,
                combat_revision: 0,
                sheet: None,
            });
        a2.replay().unwrap();
        let t = a2.world.encounters[&enc].token(token).unwrap();
        assert_eq!(t.hp_current, 5, "replay reconstructs exact state");
        assert_eq!(t.combat_revision, 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn seed_actor(dir: &std::path::Path) -> (TableActor, SessionId, EncounterId, TokenId) {
        std::fs::create_dir_all(dir).unwrap();
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a = TableActor::new(conn, 8);
        let (session, enc, token) = (SessionId::new_v4(), EncounterId::new_v4(), TokenId::new_v4());
        a.world.encounters.entry(enc).or_default().tokens.push(Token {
            id: token,
            encounter: enc,
            label: "T".into(),
            pos: blackletter_table::grid::Pos(0, 0),
            faction: blackletter_table::state::Faction::Hostile,
            hp_current: 10,
            hp_max: 10,
            temp_hp: 0,
            decoy_hp: None,
            slots: vec![],
            conditions: vec![],
            concentrating: false,
            exhaustion: 0,
            death_saves: (0, 0),
            light: None,
            combat_revision: 0,
            sheet: None,
        });
        (a, session, enc, token)
    }

    #[test]
    fn undo_restores_exact_pre_mutation_state() {
        let dir = std::env::temp_dir().join(format!("bl-undo-{}", OpId::new_v4()));
        let (mut a, session, _enc, token) = seed_actor(&dir);
        // Damage with temp HP: 5 dmg vs 3 temp + 10 current ->
        // temp absorbs 3, current drops to 8. Negating the delta
        // (+5) would give 13 — wrong. The snapshot restores exactly.
        let dmg = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::ApplySheetDelta {
                token,
                delta: SheetDelta::AdjustHp { amount: -5, temp: 3 },
            },
        };
        assert!(matches!(a.handle(session, &dmg), Outcome::Applied { .. }));
        {
            let t = a.world.encounters.values().next().unwrap().token(token).unwrap();
            assert_eq!((t.hp_current, t.temp_hp), (8, 0));
        }
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        let t = a.world.encounters.values().next().unwrap().token(token).unwrap();
        assert_eq!((t.hp_current, t.temp_hp), (10, 0), "exact snapshot restore");
        // Undo with an empty stack rejects.
        let undo2 = ClientCommand { op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None, payload: CommandPayload::Undo {} };
        assert!(matches!(a.handle(session, &undo2), Outcome::Rejected { .. }));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn replay_reapplies_moves_and_undo_restores() {
        let dir = std::env::temp_dir().join(format!("bl-replay-{}", OpId::new_v4()));
        let (mut a, session, enc, token) = seed_actor(&dir);
        let mv = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::MoveToken { token, to: (4, 2) },
        };
        assert!(matches!(a.handle(session, &mv), Outcome::Applied { .. }));
        let undo = ClientCommand { op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None, payload: CommandPayload::Undo {} };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        // Live state: back at (0,0) via undo.
        assert_eq!(a.world.encounters[&enc].token(token).unwrap().pos, blackletter_table::grid::Pos(0, 0));
        // Fresh actor on the same log: move + UndoState replay to the
        // same final state.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.world.encounters.entry(enc).or_default().tokens.push(Token {
            id: token, encounter: enc, label: "T".into(),
            pos: blackletter_table::grid::Pos(0, 0),
            faction: blackletter_table::state::Faction::Hostile,
            hp_current: 10, hp_max: 10, temp_hp: 0, decoy_hp: None,
            slots: vec![], conditions: vec![], concentrating: false,
            exhaustion: 0, death_saves: (0, 0), light: None, combat_revision: 0, sheet: None,
        });
        a2.replay().unwrap();
        assert_eq!(a2.world.encounters[&enc].token(token).unwrap().pos, blackletter_table::grid::Pos(0, 0),
            "replay: move then restore lands the live state");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn light_apply_undo_and_replay_round_trip() {
        let (mut a, dir) = actor("light");
        let enc = EncounterId::new_v4();
        let token = {
            let t = Token {
                id: blackletter_protocol::ids::TokenId::new_v4(),
                encounter: enc,
                label: "T".into(),
                pos: blackletter_table::grid::Pos(0, 0),
                faction: blackletter_table::state::Faction::Party,
                hp_current: 10, hp_max: 10, temp_hp: 0, decoy_hp: None,
                slots: vec![], conditions: vec![], concentrating: false,
                exhaustion: 0, death_saves: (0, 0), light: None, combat_revision: 0, sheet: None,
            };
            let id = t.id;
            a.world.encounters.entry(enc).or_default().tokens.push(t);
            id
        };
        // Light it (torch: bright 0, dim 20).
        let out = a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::SetTokenLight { token, radii_ft: Some((0, 20)) },
            },
        );
        assert!(matches!(out, Outcome::Applied { .. }));
        assert_eq!(a.world.encounters[&enc].token(token).unwrap().light, Some((0, 20)));
        // Out-of-range radii clamp rather than trusting the client.
        a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::SetTokenLight { token, radii_ft: Some((9999, 9999)) },
            },
        );
        assert_eq!(a.world.encounters[&enc].token(token).unwrap().light, Some((300, 600)));
        // Undo (light rides the token snapshot).
        a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::Undo {},
            },
        );
        assert_eq!(a.world.encounters[&enc].token(token).unwrap().light, Some((0, 20)));
        // Replay onto a fresh unlit token: both sets replay, the
        // final state matches the live run.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.world.encounters.entry(enc).or_default().tokens.push(Token {
            id: token, encounter: enc, label: "T".into(),
            pos: blackletter_table::grid::Pos(0, 0),
            faction: blackletter_table::state::Faction::Party,
            hp_current: 10, hp_max: 10, temp_hp: 0, decoy_hp: None,
            slots: vec![], conditions: vec![], concentrating: false,
            exhaustion: 0, death_saves: (0, 0), light: None, combat_revision: 0, sheet: None,
        });
        a2.replay().unwrap();
        assert_eq!(a2.world.encounters[&enc].token(token).unwrap().light, Some((0, 20)),
            "replay: light + clamp + undo land the live state");
        std::fs::remove_dir_all(&dir).ok();
    }
}
