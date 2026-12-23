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
use blackletter_protocol::deltas::SheetDelta;
use blackletter_protocol::ids::{OpId, SessionId, TokenId};
use blackletter_protocol::messages::{MessageBody, RejectKind};
use blackletter_table::state::Encounter;
use blackletter_table::zones::Zone;

use crate::reload::CorpusHandle;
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
    /// The corpus the actor reads zone rows from (plan: tags are
    /// authored on corpus rows, resolved server-side — the client
    /// sends a slug, never tags). Default = empty corpus (headless
    /// sims that never place zones stay honest about it: an unknown
    /// slug lands as a DM-authored zone, see the PlaceZone handler).
    pub corpus: CorpusHandle,
}

/// Zone shape sanity clamp (same discipline as light radii: the
/// client's numbers are inputs, not truth). 200 ft is well past the
/// largest SRD spell area (80 ft). Rect corners are cell-aligned by
/// construction (dungeon Region links), so they pass through.
#[must_use]
fn clamp_shape(shape: blackletter_protocol::commands::ZoneShape) -> blackletter_protocol::commands::ZoneShape {
    use blackletter_protocol::commands::ZoneShape;
    const MAX_FT: u16 = 200;
    match shape {
        ZoneShape::Circle { center, radius_ft } => ZoneShape::Circle { center, radius_ft: radius_ft.min(MAX_FT) },
        ZoneShape::Square { center, side_ft } => ZoneShape::Square { center, side_ft: side_ft.min(MAX_FT) },
        ZoneShape::Rect { min, max } => ZoneShape::Rect { min, max },
    }
}

/// Resolve a PlaceZone slug against the corpus: (label, authored
/// tags, rounds cap, corpus slug). An unresolvable slug is a
/// DM-authored zone: the slug is the label, no tags, untimed.
/// Shared by the live path and WAL replay so both agree. A free
/// function over the corpus handle so the live path can call it
/// while holding a mutable borrow of one encounter.
fn zone_row(corpus: &CorpusHandle, spell_index: &str) -> (String, Vec<blackletter_types::sheet::spells::ZoneTag>, Option<i32>, Option<String>) {
    let bundle = corpus.get();
    match bundle.corpus.spell(spell_index) {
        Some(sp) => {
            // The corpus row is a DatabaseSpell: normalize its raw
            // duration string (the same grammar the sheet conversion
            // uses).
            let rounds =
                blackletter_types::sheet::spells::duration::normalize_duration(&sp.duration)
                    .and_then(|d| match d {
                        blackletter_types::sheet::spells::DurationNorm::Timed { rounds, .. } =>
                            Some(rounds as i32),
                        _ => None,
                    });
            (sp.name.clone(), sp.zone_tags.clone(), rounds, Some(spell_index.to_string()))
        }
        None => (spell_index.to_string(), Vec::new(), None, None),
    }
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
            corpus: CorpusHandle::default(),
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
            CommandPayload::PlaceZone { encounter, .. } => (Some(*encounter), None),
            CommandPayload::EndZone { zone } => (self.find_zone_encounter(*zone), None),
            CommandPayload::EncounterTurn { encounter } => (Some(*encounter), None),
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
                // Damage is the NEGATIVE amount (apply_delta's
                // convention: -7 deals 7). Concentration holders get
                // the 2014 PHB prompt on damage: DC 10 or half the
                // damage, whichever is higher.
                let dmg = match delta {
                    SheetDelta::AdjustHp { amount, .. } if *amount < 0 => -*amount,
                    _ => 0,
                };
                let broke = matches!(delta, SheetDelta::BreakConcentration);
                match enc.apply_delta(*token, delta) {
                    Some(_rev) => {
                        let mut bodies = vec![MessageBody::Applied {
                            op_id: cmd.op_id,
                            duplicate: false,
                        }];
                        if broke {
                            let gone = enc.break_concentration(*token);
                            bodies.push(MessageBody::ConcentrationBroken {
                                caster: *token,
                                zones: gone,
                            });
                        } else if dmg > 0 {
                            let prompt = enc
                                .token(*token)
                                .filter(|t| t.concentrating)
                                .filter(|_| {
                                    // Only prompt when a link actually
                                    // hangs on this caster — a
                                    // concentration with nothing bound
                                    // has no teardown to warn about.
                                    use blackletter_table::zones::LinkAnchor;
                                    enc.links.iter().any(|l| {
                                        matches!(&l.anchor, LinkAnchor::Concentration { caster: c } if *c == *token)
                                    })
                                })
                                .map(|_| (10u8).max((dmg as i64 / 2).min(255) as u8));
                            if let Some(dc) = prompt {
                                bodies.push(MessageBody::ConcentrationPrompt {
                                    caster: *token,
                                    dc,
                                });
                            }
                        }
                        bodies
                    }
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
            CommandPayload::PlaceZone { encounter: _, zone, spell_index, shape, caster } => {
                // Tags are resolved SERVER-side from the corpus row
                // (the client sends a slug, never tags — authored
                // semantics can't be client-forged). Same helper WAL
                // replay uses, so live and replay agree.
                if enc.zone(*zone).is_some() {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("zone {zone} already on the table"),
                    };
                }
                // A caster must exist in this encounter for the
                // concentration link (a forged slug-token pair would
                // strand the teardown anchor).
                let link = match caster {
                    Some(c) if enc.token(*c).is_some() => {
                        let id = blackletter_protocol::ids::EffectLinkId::new_v4();
                        enc.links.push(blackletter_table::zones::EffectLink {
                            id,
                            anchor: blackletter_table::zones::LinkAnchor::Concentration {
                                caster: *c,
                            },
                            zones: vec![*zone],
                            statuses: vec![],
                        });
                        Some(id)
                    }
                    _ => None,
                };
                let (label, tags, rounds_left, slug) = zone_row(&self.corpus, spell_index);
                // Clamp shape sizes to a sane table range rather than
                // trusting client numbers (same discipline as light).
                let shape = clamp_shape(shape.clone());
                enc.zones.push(Zone {
                    id: *zone,
                    encounter: enc.id,
                    spell_index: slug,
                    label: label.clone(),
                    shape: shape.clone(),
                    tags: tags.clone(),
                    rounds_left,
                    link,
                });
                let tag_names = tags.iter().map(|t| t.to_string()).collect();
                vec![
                    MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    MessageBody::ZonePlaced {
                        zone: *zone,
                        encounter: enc.id,
                        label,
                        shape,
                        tags: tag_names,
                    },
                ]
            }
            CommandPayload::EndZone { zone } => {
                let Some(z) = enc.remove_zone(*zone) else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("no zone {zone} on the table"),
                    };
                };
                // An explicitly ended zone also drops its link row
                // (the anchor may still hold other zones).
                if let Some(lk) = z.link {
                    enc.links.retain(|l| l.id != lk);
                }
                vec![
                    MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    MessageBody::ZoneEnded { zone: z.id },
                ]
            }
            CommandPayload::EncounterTurn { .. } => {
                // Anchors before the tick: casters whose every linked
                // zone expired lose the anchor too (their concentration
                // has nothing left to hold), and viewers clear chips.
                let anchors_before: Vec<_> = enc
                    .links
                    .iter()
                    .filter_map(|l| match &l.anchor {
                        blackletter_table::zones::LinkAnchor::Concentration { caster } =>
                            Some(*caster),
                        _ => None,
                    })
                    .collect();
                let (round, expired) = enc.advance_round();
                let mut bodies = vec![
                    MessageBody::Applied { op_id: cmd.op_id, duplicate: false },
                    MessageBody::RoundAdvanced {
                        encounter: enc.id,
                        round,
                        expired: expired.clone(),
                    },
                ];
                for caster in anchors_before {
                    let still_held = enc.links.iter().any(|l| {
                        matches!(&l.anchor, blackletter_table::zones::LinkAnchor::Concentration { caster: c } if *c == caster)
                    });
                    if !still_held {
                        bodies.push(MessageBody::ConcentrationBroken { caster, zones: vec![] });
                    }
                }
                bodies
            }
            other => {
                // Rolls/chat land with their table-side handlers in
                // the next Phase 3 slice; accepted + logged now.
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

    fn find_zone_encounter(&self, zone: blackletter_protocol::ids::ZoneId) -> Option<blackletter_protocol::ids::EncounterId> {
        self.world
            .encounters
            .iter()
            .find(|(_, e)| e.zone(zone).is_some())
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
                            // The teardown cascade replays identically
                            // (zones gone in the live run are gone in
                            // replay — the delta row is the trigger).
                            if matches!(delta, blackletter_protocol::deltas::SheetDelta::BreakConcentration)
                            {
                                enc.break_concentration(*token);
                            }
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
                CommandPayload::PlaceZone { encounter, zone, spell_index, shape, caster } => {
                    // Replay resolves tags from the CURRENT corpus
                    // (authored semantics are pack truth, and a pack
                    // edit between crash and replay re-tags the zone
                    // the same way a hot-reload would — the WAL row
                    // carries the slug, not the tags). The link is
                    // re-minted with a FRESH id: the id is internal
                    // (EndZone addresses zones, never links), and
                    // live/replay only need link<->zone consistency
                    // within one actor.
                    let (label, tags, rounds_left, slug) = zone_row(&self.corpus, spell_index);
                    let Some(enc) = self.world.encounters.get_mut(encounter) else { continue };
                    if enc.zone(*zone).is_some() {
                        continue;
                    }
                    let link = match caster {
                        Some(c) if enc.token(*c).is_some() => {
                            let id = blackletter_protocol::ids::EffectLinkId::new_v4();
                            enc.links.push(blackletter_table::zones::EffectLink {
                                id,
                                anchor: blackletter_table::zones::LinkAnchor::Concentration {
                                    caster: *c,
                                },
                                zones: vec![*zone],
                                statuses: vec![],
                            });
                            Some(id)
                        }
                        _ => None,
                    };
                    enc.zones.push(Zone {
                        id: *zone,
                        encounter: *encounter,
                        spell_index: slug,
                        label,
                        shape: clamp_shape(shape.clone()),
                        tags,
                        rounds_left,
                        link,
                    });
                    applied += 1;
                }
                CommandPayload::EndZone { zone } => {
                    for enc in self.world.encounters.values_mut() {
                        if let Some(z) = enc.remove_zone(*zone) {
                            if let Some(lk) = z.link {
                                enc.links.retain(|l| l.id != lk);
                            }
                            applied += 1;
                            break;
                        }
                    }
                }
                CommandPayload::EncounterTurn { encounter } => {
                    if let Some(enc) = self.world.encounters.get_mut(encounter) {
                        enc.advance_round();
                        applied += 1;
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

    /// A pack dir with one shadowing spike-growth row carrying the
    /// authored zone tags (the Phase 3 seam: tags are pack data).
    fn tagged_corpus(tag: &str) -> (CorpusHandle, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_zone_corpus_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spell = r#"[{"index":"spike-growth","name":"Spike Growth","desc":["x"],"range":"150 feet","components":["V","S","M"],"material":null,"ritual":false,"casting_time":"1 action","level":2,"school":{"index":"transmutation","name":"Transmutation","url":""},"duration":"Up to 10 minutes","concentration":true,"classes":[],"subclasses":[],"url":"","area_of_effect":{"type":"cylinder","size":20},"zone_tags":["difficult-terrain","movement-hazard","hidden"]}]"#;
        std::fs::write(dir.join("5e-SRD-Spells.json"), spell).unwrap();
        (CorpusHandle::load(&dir, blackletter_types::database::reference::Edition::Y2014).unwrap(), dir)
    }

    #[test]
    fn place_zone_resolves_tags_from_corpus_and_replays() {
        let (mut a, dir) = actor("zone");
        let (corpus, corpus_dir) = tagged_corpus("place");
        a.corpus = corpus;
        let enc = EncounterId::new_v4();
        a.world.encounters.entry(enc).or_default();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let place = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "spike-growth".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle { center: (3, 3), radius_ft: 999 },
                caster: None,
            },
        };
        let out = a.handle(session, &place);
        let bodies = match &out {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        // The ZonePlaced body carries the corpus-resolved tags.
        let placed = bodies.iter().find_map(|b| match b {
            MessageBody::ZonePlaced { label, tags, shape, .. } => Some((label.clone(), tags.clone(), shape.clone())),
            _ => None,
        })
        .expect("ZonePlaced body");
        assert_eq!(placed.0, "Spike Growth");
        assert_eq!(
            placed.1,
            vec!["difficult-terrain".to_string(), "movement-hazard".into(), "hidden".into()]
        );
        // The client's 999 ft radius clamps to the table max.
        assert_eq!(
            placed.2,
            blackletter_protocol::commands::ZoneShape::Circle { center: (3, 3), radius_ft: 200 }
        );
        let z = a.world.encounters[&enc].zone(zone).expect("zone on the table");
        // "Concentration, Up to 10 minutes" -> 100 rounds cap.
        assert_eq!(z.rounds_left, Some(100));
        assert_eq!(z.spell_index.as_deref(), Some("spike-growth"));

        // EndZone removes it.
        let end = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::EndZone { zone },
        };
        assert!(matches!(a.handle(session, &end), Outcome::Applied { .. }));
        assert!(a.world.encounters[&enc].zone(zone).is_none());
        // Ending it twice rejects (unknown id).
        let end2 = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::EndZone { zone },
        };
        assert!(matches!(a.handle(session, &end2), Outcome::Rejected { kind: RejectKind::UnknownId, .. }));

        // Replay onto a fresh actor + empty encounter: place + end
        // replay to the same (empty) zone set, and a place-only log
        // reconstructs the zone with the same id.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(&corpus_dir, blackletter_types::database::reference::Edition::Y2014).unwrap();
        a2.world.encounters.entry(enc).or_default();
        a2.replay().unwrap();
        assert!(a2.world.encounters[&enc].zone(zone).is_none(), "place+end replay to empty");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn place_zone_replay_reconstructs_the_zone_with_same_id() {
        let (mut a, dir) = actor("zone2");
        let (corpus, corpus_dir) = tagged_corpus("replay");
        a.corpus = corpus;
        let enc = EncounterId::new_v4();
        a.world.encounters.entry(enc).or_default();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        let out = a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "spike-growth".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Circle { center: (0, 0), radius_ft: 20 },
                    caster: None,
                },
            },
        );
        assert!(matches!(out, Outcome::Applied { .. }));
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(&corpus_dir, blackletter_types::database::reference::Edition::Y2014).unwrap();
        a2.world.encounters.entry(enc).or_default();
        a2.replay().unwrap();
        let z = a2.world.encounters[&enc].zone(zone).expect("same client-minted id survives replay");
        assert_eq!(z.rounds_left, Some(100));
        assert_eq!(z.tags.len(), 3);
        // An EndZone referencing the replayed id resolves (the
        // encounter lookup goes through find_zone_encounter).
        let end = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            payload: CommandPayload::EndZone { zone },
        };
        assert!(matches!(a2.handle(blackletter_protocol::ids::SessionId::new_v4(), &end), Outcome::Applied { .. }));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn concentration_prompt_and_one_key_teardown_cascade() {
        // The Phase 3b exit-gate flow, headless: place Spike Growth
        // anchored to a concentrating caster, damage them -> the 2014
        // CON-save prompt (DC 10 or half damage), BreakConcentration
        // -> every linked zone tears down in one cascade, and WAL
        // replay reconstructs the torn-down state.
        let (mut a, dir) = actor("conc");
        let (corpus, corpus_dir) = tagged_corpus("conc");
        a.corpus = corpus;
        let enc = EncounterId::new_v4();
        let caster = {
            let t = Token {
                id: blackletter_protocol::ids::TokenId::new_v4(),
                encounter: enc,
                label: "Druid".into(),
                pos: blackletter_table::grid::Pos(0, 0),
                faction: blackletter_table::state::Faction::Party,
                hp_current: 30, hp_max: 30, temp_hp: 0, decoy_hp: None,
                slots: vec![], conditions: vec![], concentrating: true,
                exhaustion: 0, death_saves: (0, 0), light: None, combat_revision: 0, sheet: None,
            };
            let id = t.id;
            a.world.encounters.entry(enc).or_default().tokens.push(t);
            id
        };
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        a.handle(session, &ClientCommand {
            op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "spike-growth".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle { center: (2, 2), radius_ft: 20 },
                caster: Some(caster),
            },
        });
        // The link exists and binds the zone.
        {
            let e = &a.world.encounters[&enc];
            assert_eq!(e.links.len(), 1);
            let z = e.zone(zone).unwrap();
            assert!(z.link.is_some(), "the zone hangs on the caster's anchor");
        }
        // Damage 18 -> DC max(10, 9) = 10 (2014 PHB: DC 10 or half
        // the damage taken, whichever is higher).
        let out = a.handle(session, &ClientCommand {
            op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
            payload: CommandPayload::ApplySheetDelta {
                token: caster,
                delta: blackletter_protocol::deltas::SheetDelta::AdjustHp { amount: -18, temp: 0 },
            },
        });
        let bodies = match out { Outcome::Applied { bodies, .. } => bodies, o => panic!("{o:?}") };
        assert!(bodies.contains(&MessageBody::ConcentrationPrompt { caster, dc: 10 }), "{bodies:?}");
        // Heavy damage 30 -> DC 15.
        let out = a.handle(session, &ClientCommand {
            op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
            payload: CommandPayload::ApplySheetDelta {
                token: caster,
                delta: blackletter_protocol::deltas::SheetDelta::AdjustHp { amount: -30, temp: 0 },
            },
        });
        let bodies = match out { Outcome::Applied { bodies, .. } => bodies, o => panic!("{o:?}") };
        assert!(bodies.contains(&MessageBody::ConcentrationPrompt { caster, dc: 15 }), "{bodies:?}");
        // One-key teardown (the DM's `y` after a failed save): the
        // delta breaks concentration AND cascades the zones.
        let out = a.handle(session, &ClientCommand {
            op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
            payload: CommandPayload::ApplySheetDelta {
                token: caster,
                delta: blackletter_protocol::deltas::SheetDelta::BreakConcentration,
            },
        });
        let bodies = match out { Outcome::Applied { bodies, .. } => bodies, o => panic!("{o:?}") };
        assert!(
            bodies.contains(&MessageBody::ConcentrationBroken { caster, zones: vec![zone] }),
            "{bodies:?}"
        );
        {
            let e = &a.world.encounters[&enc];
            assert!(e.links.is_empty() && e.zones.is_empty(), "one cascade tears it all down");
            assert!(!e.token(caster).unwrap().concentrating);
        }
        // Replay: fresh actor, same log -> still torn down.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(&corpus_dir, blackletter_types::database::reference::Edition::Y2014).unwrap();
        a2.world.encounters.entry(enc).or_default().tokens.push(Token {
            id: caster, encounter: enc, label: "Druid".into(),
            pos: blackletter_table::grid::Pos(0, 0),
            faction: blackletter_table::state::Faction::Party,
            hp_current: 30, hp_max: 30, temp_hp: 0, decoy_hp: None,
            slots: vec![], conditions: vec![], concentrating: true,
            exhaustion: 0, death_saves: (0, 0), light: None, combat_revision: 0, sheet: None,
        });
        a2.replay().unwrap();
        let e = &a2.world.encounters[&enc];
        assert!(e.zones.is_empty() && e.links.is_empty(), "replay lands the torn-down state");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn damage_to_a_non_link_holder_prompts_nothing() {
        // A concentrating token with no EffectLink bound has no
        // teardown to warn about: no prompt body.
        let (mut a, dir) = actor("noprompt");
        let enc = EncounterId::new_v4();
        let tok = {
            let t = Token {
                id: blackletter_protocol::ids::TokenId::new_v4(),
                encounter: enc,
                label: "Cleric".into(),
                pos: blackletter_table::grid::Pos(0, 0),
                faction: blackletter_table::state::Faction::Party,
                hp_current: 30, hp_max: 30, temp_hp: 0, decoy_hp: None,
                slots: vec![], conditions: vec![], concentrating: true,
                exhaustion: 0, death_saves: (0, 0), light: None, combat_revision: 0, sheet: None,
            };
            let id = t.id;
            a.world.encounters.entry(enc).or_default().tokens.push(t);
            id
        };
        let out = a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
                payload: CommandPayload::ApplySheetDelta {
                    token: tok,
                    delta: blackletter_protocol::deltas::SheetDelta::AdjustHp { amount: -12, temp: 0 },
                },
            },
        );
        match out {
            Outcome::Applied { bodies, .. } => {
                assert_eq!(bodies.len(), 1, "just the Applied ack: {bodies:?}");
            }
            o => panic!("{o:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn round_ticks_expire_zones_at_their_cap() {
        let (mut a, dir) = actor("rounds");
        let (corpus, corpus_dir) = tagged_corpus("rounds");
        a.corpus = corpus;
        let enc = EncounterId::new_v4();
        a.world.encounters.entry(enc).or_default();
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        a.handle(session, &ClientCommand {
            op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "spike-growth".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle { center: (0, 0), radius_ft: 20 },
                caster: None,
            },
        });
        // 100-round cap ("Up to 10 minutes"): 99 ticks leave 1, the
        // 100th expires it.
        for i in 0..99 {
            let out = a.handle(session, &ClientCommand {
                op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
                payload: CommandPayload::EncounterTurn { encounter: enc },
            });
            match out {
                Outcome::Applied { bodies, .. } => {
                    let MessageBody::RoundAdvanced { round, expired, .. } = &bodies[1] else {
                        panic!("expected RoundAdvanced, got {bodies:?}");
                    };
                    assert_eq!(*round, i + 1);
                    assert!(expired.is_empty(), "zone alive at round {}", i + 1);
                }
                o => panic!("{o:?}"),
            }
        }
        let out = a.handle(session, &ClientCommand {
            op_id: OpId::new_v4(), expected_build_revision: None, expected_combat_revision: None,
            payload: CommandPayload::EncounterTurn { encounter: enc },
        });
        let bodies = match out { Outcome::Applied { bodies, .. } => bodies, o => panic!("{o:?}") };
        let real_enc = a.world.encounters[&enc].id;
        assert_eq!(bodies[1], MessageBody::RoundAdvanced { encounter: real_enc, round: 100, expired: vec![zone] });
        assert!(a.world.encounters[&enc].zone(zone).is_none(), "expiry tears the zone down");
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn unknown_slug_lands_as_dm_authored_zone() {
        let (mut a, dir) = actor("zone3");
        let enc = EncounterId::new_v4();
        a.world.encounters.entry(enc).or_default();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        let out = a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "murder-holes".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Rect { min: (0, 0), max: (2, 2) },
                    caster: None,
                },
            },
        );
        assert!(matches!(out, Outcome::Applied { .. }));
        let z = a.world.encounters[&enc].zone(zone).unwrap();
        assert_eq!(z.label, "murder-holes", "the slug is the label");
        assert!(z.tags.is_empty() && z.rounds_left.is_none() && z.spell_index.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
