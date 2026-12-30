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
        if self.order.len() > self.capacity
            && let Some(old) = self.order.pop_front()
        {
            self.seen.remove(&old);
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
    pub log: blackletter_wal::rusqlite::Connection,
    pub seq: u64,
    /// One ring per session (plan's per-session buffer).
    rings: std::collections::HashMap<SessionId, DedupRing>,
    ring_capacity: usize,
    /// Universal undo (plan §"server-backed undo stack (`u`)"): one
    /// group per undoable command — everything that command touched,
    /// captured before it applied, newest last. Exact snapshots, not
    /// inverted deltas (temp-HP absorption is not invertible by
    /// negation). A group is atomic: `u` restores the whole unit (a
    /// zone placement + its link, a damage tick + its teardown
    /// cascade) in one logged row.
    undo_stack: Vec<UndoGroup>,
    /// The redo side: groups popped by `Undo {}`, newest last. A
    /// `Redo {}` pops this stack and pushes the inverse group back
    /// onto `undo_stack`, so undo and redo walk the same
    /// logged-snapshot mechanism in both directions.
    redo_stack: Vec<UndoGroup>,
    /// The corpus the actor reads zone rows from (plan: tags are
    /// authored on corpus rows, resolved server-side — the client
    /// sends a slug, never tags). Default = empty corpus (headless
    /// sims that never place zones stay honest about it: an unknown
    /// slug lands as a DM-authored zone, see the PlaceZone handler).
    pub corpus: CorpusHandle,
    /// RollCards the actor has resolved, newest last (bounded):
    /// reaction commands address a card by its `spec_op`, and the
    /// actor must be able to verify the card exists and read its
    /// natural before honoring a reaction (a client cannot forge a
    /// "the d20 came up 19" claim — the card is the actor's record).
    pub cards: Vec<blackletter_protocol::rolls::RollCard>,
    /// Deterministic RNG for Digital rolls: seeded in tests (via
    /// `rng_seed`), OS entropy in production (`None` -> seed from
    /// the OS at first use). Replay does NOT re-roll (the WAL row
    /// carries the spec; the card is re-derived from the seed only
    /// in tests — production replay re-derives from the logged
    /// method, see the replay arm).
    rng: Option<rand::rngs::StdRng>,
    pub rng_seed: Option<u64>,
    /// The DM's session (plan §Phase 4.3's undo guardrail): Undo,
    /// Redo, and StarEntry are DM-only commands. `None` means
    /// single-operator (the local cockpit, headless sims): the
    /// guard is inactive. The transport sets it per table.
    pub dm_session: Option<blackletter_protocol::ids::SessionId>,
}

/// The spec's flat bonus (the physical-roll path adds modifiers
/// app-side: the player attests the raw die, the app adds the mod).
#[must_use]
fn spec_bonus(spec: &blackletter_protocol::rolls::RollSpec) -> i64 {
    spec.bonus
}

/// Zone shape sanity clamp (same discipline as light radii: the
/// client's numbers are inputs, not truth). 200 ft is well past the
/// largest SRD spell area (80 ft). Rect corners are cell-aligned by
/// construction (dungeon Region links), so they pass through.
#[must_use]
fn clamp_shape(
    shape: blackletter_protocol::commands::ZoneShape,
) -> blackletter_protocol::commands::ZoneShape {
    use blackletter_protocol::commands::ZoneShape;
    const MAX_FT: u16 = 200;
    match shape {
        ZoneShape::Circle { center, radius_ft } => ZoneShape::Circle {
            center,
            radius_ft: radius_ft.min(MAX_FT),
        },
        ZoneShape::Square { center, side_ft } => ZoneShape::Square {
            center,
            side_ft: side_ft.min(MAX_FT),
        },
        ZoneShape::Rect { min, max } => ZoneShape::Rect { min, max },
    }
}

/// A moving aura is a Self-range spell: its shape centers on the
/// caster's cell, whatever the client sent (the cursor cell is not
/// authoritative for a Self spell). Live and replay both place
/// through this so the two paths cannot drift.
fn center_aura_on_caster(
    shape: &mut blackletter_protocol::commands::ZoneShape,
    tags: &[blackletter_types::sheet::spells::ZoneTag],
    caster_pos: Option<blackletter_table::grid::Pos>,
) {
    if !tags.contains(&blackletter_types::sheet::spells::ZoneTag::MovingAura) {
        return;
    }
    if let Some(pos) = caster_pos
        && let Some(c) = blackletter_table::zones::shape_center_mut(shape)
    {
        *c = (pos.0, pos.1);
    }
}

/// Which zones in `enc` ride `token` as moving auras (tagged
/// `moving-aura`, concentration link anchored to this token). A
/// free function so the live MoveToken arm and replay agree.
fn aura_riders(
    enc: &blackletter_table::state::Encounter,
    token: blackletter_protocol::ids::TokenId,
) -> Vec<blackletter_protocol::ids::ZoneId> {
    enc.zones
        .iter()
        .filter(|z| {
            z.tags
                .contains(&blackletter_types::sheet::spells::ZoneTag::MovingAura)
                && z.link.is_some_and(|lid| {
                    enc.links.iter().any(|l| {
                        l.id == lid
                            && matches!(
                                &l.anchor,
                                blackletter_table::zones::LinkAnchor::Concentration { caster }
                                    if *caster == token
                            )
                    })
                })
        })
        .map(|z| z.id)
        .collect()
}

/// Resolve a PlaceZone slug against the corpus: (label, authored
/// tags, rounds cap, corpus slug). An unresolvable slug is a
/// DM-authored zone: the slug is the label, no tags, untimed.
/// Shared by the live path and WAL replay so both agree. A free
/// function over the corpus handle so the live path can call it
/// while holding a mutable borrow of one encounter.
fn zone_row(
    corpus: &CorpusHandle,
    spell_index: &str,
) -> (
    String,
    Vec<blackletter_types::sheet::spells::ZoneTag>,
    Option<i32>,
    Option<String>,
) {
    let bundle = corpus.get();
    match bundle.corpus.spell(spell_index) {
        Some(sp) => {
            // The corpus row is a DatabaseSpell: normalize its raw
            // duration string (the same grammar the sheet conversion
            // uses).
            let rounds =
                blackletter_types::sheet::spells::duration::normalize_duration(&sp.duration)
                    .and_then(|d| match d {
                        blackletter_types::sheet::spells::DurationNorm::Timed {
                            rounds, ..
                        } => Some(rounds as i32),
                        _ => None,
                    });
            (
                sp.name.clone(),
                sp.zone_tags.clone(),
                rounds,
                Some(spell_index.to_string()),
            )
        }
        None => (spell_index.to_string(), Vec::new(), None, None),
    }
}

/// Tether a zone to a token as a concentration effect (LinkZone).
/// Shared by the live arm and WAL replay so the paths cannot drift
/// (same discipline as `center_aura_on_caster`). 2014 concentration
/// is exclusive: the caster drops whatever they were holding first
/// (its zones tear down), the zone unhooks from any previous anchor
/// (that caster loses the holder flag when nothing else hangs on
/// it), then a fresh anchor binds zone to caster and the caster
/// becomes a holder. Returns the tokens whose `concentrating` flag
/// changed, as (token, new_flag) — the live arm turns these into
/// `ConcentrationSet` bodies; replay only needs the state.
/// Assumes the zone and the caster exist in `enc` (the live arm
/// rejects otherwise; replay skips missing subjects).
fn apply_link(
    enc: &mut blackletter_table::state::Encounter,
    zone: blackletter_protocol::ids::ZoneId,
    caster: blackletter_protocol::ids::TokenId,
) -> (
    Vec<(blackletter_protocol::ids::TokenId, bool)>,
    Vec<blackletter_protocol::ids::ZoneId>,
) {
    use blackletter_table::zones::LinkAnchor;
    let mut flags = Vec::new();
    // The zone's current anchor caster, if tethered at all.
    let old_caster = enc.zone(zone).and_then(|z| z.link).and_then(|lk| {
        enc.links
            .iter()
            .find(|l| l.id == lk)
            .and_then(|l| match &l.anchor {
                LinkAnchor::Concentration { caster: c } => Some(*c),
                _ => None,
            })
    });
    if old_caster == Some(caster) {
        // Already tethered to this token: idempotent no-op.
        return (flags, Vec::new());
    }
    // 1. The new caster drops their old concentration (torn-down
    // zones come back for the log row).
    let broken = if enc.token(caster).is_some_and(|t| t.concentrating) {
        enc.break_concentration(caster)
    } else {
        Vec::new()
    };
    // 2. Unhook the zone from its old anchor; an anchor left holding
    // nothing releases its caster's flag.
    if let Some(lk) = enc.zone(zone).and_then(|z| z.link) {
        enc.links.retain(|l| l.id != lk);
        if let Some(z) = enc.zone_mut(zone) {
            z.link = None;
        }
        if let Some(old) = old_caster {
            let still = enc
                .links
                .iter()
                .any(|l| matches!(&l.anchor, LinkAnchor::Concentration { caster: c } if *c == old));
            if !still
                && let Some(t) = enc.token_mut(old)
                && t.concentrating
            {
                t.concentrating = false;
                flags.push((old, false));
            }
        }
    }
    // 3. Fresh anchor + holder flag.
    let id = blackletter_protocol::ids::EffectLinkId::new_v4();
    enc.links.push(blackletter_table::zones::EffectLink {
        id,
        anchor: LinkAnchor::Concentration { caster },
        zones: vec![zone],
        statuses: vec![],
    });
    if let Some(z) = enc.zone_mut(zone) {
        z.link = Some(id);
    }
    if let Some(t) = enc.token_mut(caster)
        && !t.concentrating
    {
        t.concentrating = true;
        flags.push((caster, true));
    }
    (flags, broken)
}

/// One undoable unit: the pre-mutation state of everything a single
/// command could touch. `tokens` covers the token-subject path;
/// `encounter` covers the spatial slice (zones, links, round) for
/// commands that can mutate it — zone placement/removal, round
/// ticks, concentration teardowns. The group is the unit `u` pops
/// and `Redo` re-applies, and the unit `UndoState`/`RedoState` rows
/// carry, so replay rebuilds both stacks exactly.
#[derive(Debug, Clone, PartialEq)]
struct UndoGroup {
    /// The command this group reverts (the log's audit link: the
    /// `Undone` body names it, the client log strikes its entry).
    /// For a merged tx group, the FIRST member's op (the audit
    /// anchor); every reverted op rides `target_ops`.
    target_op: blackletter_protocol::ids::OpId,
    /// Every op this group reverts (one entry for a lone command;
    /// N for a merged tx group).
    target_ops: Vec<blackletter_protocol::ids::OpId>,
    /// The transaction this group belongs to (None = a lone
    /// command). Consecutive same-tx groups merge on push.
    tx_id: Option<blackletter_protocol::ids::TxId>,
    tokens: Vec<(
        blackletter_protocol::ids::TokenId,
        blackletter_protocol::commands::TokenSnapshot,
    )>,
    encounter: Option<(
        blackletter_protocol::ids::EncounterId,
        blackletter_protocol::commands::EncounterSnapshot,
    )>,
}

/// The Applied ack for a command (echoes the tx group so the
/// client's ledger can collapse an N-command turn under one row).
#[must_use]
fn applied_ack(cmd: &ClientCommand) -> blackletter_protocol::messages::MessageBody {
    blackletter_protocol::messages::MessageBody::Applied {
        op_id: cmd.op_id,
        duplicate: false,
        tx_id: cmd.tx_id,
    }
}

/// Which commands enter the undo stack. The rule: anything that
/// mutates world state. Rolls/reactions' audit rows (`RecordRoll`)
/// and pings don't; restores (`UndoState`/`RedoState`) are handled
/// by their own arms and warm the opposite stack instead.
#[must_use]
fn is_undoable(payload: &CommandPayload) -> bool {
    matches!(
        payload,
        CommandPayload::MoveToken { .. }
            | CommandPayload::ApplySheetDelta { .. }
            | CommandPayload::SetTokenLight { .. }
            | CommandPayload::SetDecoy { .. }
            | CommandPayload::PlaceZone { .. }
            | CommandPayload::EndZone { .. }
            | CommandPayload::LinkZone { .. }
            | CommandPayload::EncounterTurn { .. }
            | CommandPayload::ResolveReaction { .. }
    )
}

/// Do a restore row's subjects match a stack-top group? Replay uses
/// this to carry the original command's op through the synthesized
/// restore rows (which name subjects, not the original op).
#[must_use]
fn same_subjects(
    group: &UndoGroup,
    tokens: &[(
        blackletter_protocol::ids::TokenId,
        blackletter_protocol::commands::TokenSnapshot,
    )],
    encounter: &Option<(
        blackletter_protocol::ids::EncounterId,
        blackletter_protocol::commands::EncounterSnapshot,
    )>,
) -> bool {
    group.tokens.len() == tokens.len()
        && group
            .tokens
            .iter()
            .zip(tokens)
            .all(|((a, _), (b, _))| a == b)
        && match (&group.encounter, encounter) {
            (Some((a, _)), Some((b, _))) => a == b,
            (None, None) => true,
            _ => false,
        }
}

/// The subjects a restore touched (for the `Undone`/`Redone` bodies:
/// the client re-syncs exactly these).
#[must_use]
fn group_subjects(
    group: &UndoGroup,
) -> (
    Vec<blackletter_protocol::ids::TokenId>,
    Vec<blackletter_protocol::ids::EncounterId>,
) {
    (
        group.tokens.iter().map(|(t, _)| *t).collect(),
        group.encounter.iter().map(|(e, _)| *e).collect(),
    )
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
    pub fn new(log: blackletter_wal::rusqlite::Connection, ring_capacity: usize) -> Self {
        let seq = wal::last_seq(&log).unwrap_or(0);
        Self {
            world: World::default(),
            log,
            seq,
            rings: std::collections::HashMap::new(),
            ring_capacity,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            corpus: CorpusHandle::default(),
            cards: Vec::new(),
            rng: None,
            rng_seed: None,
            dm_session: None,
        }
    }

    fn ring(&mut self, session: SessionId) -> &mut DedupRing {
        self.rings
            .entry(session)
            .or_insert_with(|| DedupRing::new(self.ring_capacity))
    }

    /// The table's dice: seeded in tests (`rng_seed`), OS entropy in
    /// production. Digital results are logged as `RecordRoll` rows,
    /// so replay never re-rolls — the RNG only ever runs live.
    fn rng(&mut self) -> &mut rand::rngs::StdRng {
        self.rng.get_or_insert_with(|| {
            use rand::SeedableRng;
            match self.rng_seed {
                Some(s) => rand::rngs::StdRng::seed_from_u64(s),
                None => rand::SeedableRng::try_from_rng(&mut rand::rngs::SysRng)
                    .expect("OS entropy: the table dice need it"),
            }
        })
    }

    /// Remember a resolved card (bounded: the newest 64 — reaction
    /// windows are immediate, an older card is unreactable anyway).
    fn note_card(&mut self, card: blackletter_protocol::rolls::RollCard) {
        self.cards.retain(|c| c.spec_op != card.spec_op);
        self.cards.push(card);
        if self.cards.len() > 64 {
            self.cards.remove(0);
        }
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
        // 1b. The undo guardrail (plan §Phase 4.3): global undo/redo
        // and bookmarks are DM-only. Players undo only their own
        // uncommitted move — a client-side affordance that never
        // sends these commands — so the server refuses them outright
        // for anyone else. dm_session None = single-operator mode
        // (local cockpit, sims): guard inactive.
        if self.dm_session.is_some_and(|dm| dm != session)
            && matches!(
                &cmd.payload,
                CommandPayload::Undo {}
                    | CommandPayload::Redo {}
                    | CommandPayload::StarEntry { .. }
            )
        {
            return Outcome::Rejected {
                kind: RejectKind::NotPermitted,
                reason: "undo/redo and bookmarks are DM-only".into(),
            };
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
            CommandPayload::SetDecoy { token, .. } => {
                let enc = self.find_token_encounter(*token);
                (enc, Some(*token))
            }
            CommandPayload::PlaceZone { encounter, .. } => (Some(*encounter), None),
            CommandPayload::EndZone { zone } => (self.find_zone_encounter(*zone), None),
            // LinkZone touches TWO tokens (the new caster's flag, the
            // old caster's release) plus the spatial slice: the
            // encounter resolves through the zone, and
            // capture_undoable snapshots both casters explicitly.
            CommandPayload::LinkZone { zone, .. } => (self.find_zone_encounter(*zone), None),
            CommandPayload::EncounterTurn { encounter } => (Some(*encounter), None),
            // Undo/Redo/Ping are table-wide: resolve to any encounter
            // is wrong; they bypass the token-subject path. The
            // group-shaped restore rows (UndoState/RedoState) name
            // their encounters inside the payload, so they too skip
            // the subject gate (applied by id in the pre-gate arm).
            CommandPayload::Undo {}
            | CommandPayload::Redo {}
            | CommandPayload::UndoState { .. }
            | CommandPayload::RedoState { .. }
            | CommandPayload::Ping { .. }
            | CommandPayload::StarEntry { .. } => (None, None),
            _ => (None, None),
        };
        // Undo/Ping have no token subject: handle them before the
        // encounter gate.
        match &cmd.payload {
            CommandPayload::RecordRoll { card } => {
                // Server-generated row (the Digital-roll / reroll
                // record). A client could in principle send one; the
                // Phase 4 transport filters this variant inbound.
                // Replay re-inserts the card verbatim — no re-roll.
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
                self.note_card(card.clone());
                return Outcome::Applied {
                    seq,
                    bodies: vec![applied_ack(cmd), MessageBody::Roll(card.clone())],
                };
            }
            CommandPayload::RequestRoll { spec, method } => {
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
                // Digital: the server rolls (its RNG is the table's
                // dice — a client cannot forge a natural 20). The
                // result rides a follow-up RecordRoll WAL row so
                // replay rebuilds the identical card without
                // re-rolling. Physical/AnnounceOnly: the card exists
                // with the value hidden until SubmitPhysicalRoll (or
                // never, for AnnounceOnly).
                let card =
                    match method {
                        blackletter_protocol::rolls::RollMethod::Digital => {
                            let Some(parsed) = spec.dice.as_deref().and_then(|d| {
                                d.parse::<blackletter_types::sheet::roll::Roll>().ok()
                            }) else {
                                return Outcome::Rejected {
                                    kind: RejectKind::UnknownId,
                                    reason: format!("unparseable dice {:?}", spec.dice),
                                };
                            };
                            let parsed = blackletter_types::sheet::roll::Roll {
                                dice: parsed.dice,
                                bonus: parsed.bonus + i32::try_from(spec.bonus).unwrap_or(i32::MAX),
                            };
                            let res = parsed.roll(self.rng(), None);
                            blackletter_protocol::rolls::RollCard {
                                spec_op: cmd.op_id,
                                spec: spec.clone(),
                                method: method.clone(),
                                natural: res.natural,
                                total: Some(res.total),
                                crit: res.is_critical_hit(),
                                fumble: res.is_critical_miss(),
                                outcome: None,
                            }
                        }
                        _ => blackletter_protocol::rolls::RollCard {
                            spec_op: cmd.op_id,
                            spec: spec.clone(),
                            method: method.clone(),
                            natural: None,
                            total: None,
                            crit: false,
                            fumble: false,
                            outcome: None,
                        },
                    };
                self.note_card(card.clone());
                let bodies = vec![applied_ack(cmd), MessageBody::Roll(card.clone())];
                if matches!(method, blackletter_protocol::rolls::RollMethod::Digital) {
                    let record = ClientCommand {
                        op_id: OpId::new_v4(),
                        expected_build_revision: None,
                        expected_combat_revision: None,
                        tx_id: None,
                        payload: CommandPayload::RecordRoll { card },
                    };
                    // The follow-up row is best-effort: if the log
                    // write fails the card still lives in this
                    // process, but replay would lose it — reject
                    // loudly instead of pretending durability.
                    match wal::append(&self.log, &record) {
                        Ok(s) => self.seq = s,
                        Err(e) => {
                            return Outcome::Rejected {
                                kind: RejectKind::UnknownId,
                                reason: format!("roll record write failed: {e}"),
                            };
                        }
                    }
                }
                return Outcome::Applied { seq, bodies };
            }
            CommandPayload::SubmitPhysicalRoll { spec_op, method } => {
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
                // The player attests the number; the app adds
                // modifiers and flags crits (plan §Physical Dice:
                // app-flags, not player-flags).
                let Some(card) = self.cards.iter().find(|c| c.spec_op == *spec_op).cloned() else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("no roll request {spec_op} to answer"),
                    };
                };
                let (natural, total, crit) = match method {
                    blackletter_protocol::rolls::RollMethod::PhysicalRawDie { natural } => {
                        let total = natural + spec_bonus(&card.spec);
                        (*natural, Some(total), *natural == 20)
                    }
                    blackletter_protocol::rolls::RollMethod::PhysicalFinalTotal { total } => {
                        // No breakdown claimed, no crit derived.
                        (0, Some(*total), false)
                    }
                    _ => (0, None, false),
                };
                let card = blackletter_protocol::rolls::RollCard {
                    spec_op: *spec_op,
                    spec: card.spec.clone(),
                    method: method.clone(),
                    natural: (natural != 0).then_some(natural),
                    total,
                    crit,
                    fumble: natural == 1,
                    outcome: card.outcome.clone(),
                };
                self.note_card(card.clone());
                return Outcome::Applied {
                    seq,
                    bodies: vec![applied_ack(cmd), MessageBody::Roll(card)],
                };
            }
            CommandPayload::StarEntry { seq: target } => {
                // A bookmark (plan §4b-2): an audit row like Ping —
                // appended, broadcast, no world effect, not undoable.
                // Re-starring is idempotent (the client marks by
                // seq; a second mark is a no-op). Replay skips it
                // (the `_` arm): the row's durability is the point —
                // the Phase 4b recap reads stars from the WAL.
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
                    bodies: vec![applied_ack(cmd), MessageBody::Starred { seq: *target }],
                };
            }
            CommandPayload::Say { text, whisper_to } => {
                // Chat is table-wide (no encounter subject): logged
                // before the encounter gate, like Ping. Whispers
                // become the internal Whispered routing body — the
                // transport's fan-out delivers it to the addressed
                // sessions (as Chat { whisper: true }) and NOTHING
                // to everyone else (absent, not flagged; plan
                // §Whispers). The local single-viewer app is a DM
                // session, so it sees the whisper line directly.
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
                        applied_ack(cmd),
                        if whisper_to.is_empty() {
                            MessageBody::Chat {
                                from: format!("{session}"),
                                text: text.clone(),
                                whisper: false,
                            }
                        } else {
                            MessageBody::Whispered {
                                to: whisper_to.clone(),
                                from: format!("{session}"),
                                text: text.clone(),
                            }
                        },
                    ],
                };
            }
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
                    bodies: vec![applied_ack(cmd), MessageBody::Pinged { cell: *cell }],
                };
            }
            CommandPayload::ResolveReaction {
                reaction,
                source,
                target_op,
            } => {
                // Corpus-resolved reaction (the client names a slug;
                // the actor verifies the row IS a reaction and reads
                // its level — authored semantics, never client data).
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
                let bundle = self.corpus.get();
                let Some(row) = bundle.corpus.spell(reaction) else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("no corpus row for reaction {reaction:?}"),
                    };
                };
                if !row.casting_time.to_ascii_lowercase().contains("reaction") {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("{} is not a reaction", row.name),
                    };
                }
                let level = row.level.clamp(0, 9) as u8;
                drop(bundle);
                let Some(target) = self.cards.iter().find(|c| c.spec_op == *target_op).cloned()
                else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("no roll card {target_op} to react to"),
                    };
                };
                // Pay the cost: a slot at the row's level from the
                // source token (Silvery Barbs is a 1st-level spell —
                // its cost is a 1st-level-or-higher slot).
                let enc_id = match self.find_token_encounter(*source) {
                    Some(e) => e,
                    None => {
                        return Outcome::Rejected {
                            kind: RejectKind::UnknownId,
                            reason: "reaction source not on the table".into(),
                        };
                    }
                };
                let paid = {
                    let enc = self.world.encounters.get_mut(&enc_id).expect("just found");
                    match enc.token_mut(*source) {
                        Some(t) => {
                            if let Some(slot) =
                                t.slots.iter_mut().find(|(l, n)| *l == level && *n > 0)
                            {
                                slot.1 -= 1;
                                true
                            } else {
                                false
                            }
                        }
                        None => false,
                    }
                };
                if !paid {
                    return Outcome::Rejected {
                        kind: RejectKind::StaleRevision,
                        reason: format!("no level-{level} slot left to pay {reaction}"),
                    };
                }
                // The effect (Silvery Barbs, the exit-gate reaction):
                // "the target must reroll the d20 and use the new
                // roll." The reroll re-uses the target card's spec
                // dice; the outcome line records the compulsion.
                let reroll = {
                    let parsed = target
                        .spec
                        .dice
                        .as_deref()
                        .and_then(|d| d.parse::<blackletter_types::sheet::roll::Roll>().ok())
                        .map(|p| blackletter_types::sheet::roll::Roll {
                            dice: p.dice,
                            bonus: p.bonus + i32::try_from(target.spec.bonus).unwrap_or(i32::MAX),
                        });
                    match parsed {
                        Some(parsed) => {
                            let res = parsed.roll(self.rng(), None);
                            Some(blackletter_protocol::rolls::RollCard {
                                spec_op: target.spec_op,
                                spec: target.spec.clone(),
                                method: target.method.clone(),
                                natural: res.natural,
                                total: Some(res.total),
                                crit: res.is_critical_hit(),
                                fumble: res.is_critical_miss(),
                                outcome: Some("silvery barbs: must use the new roll".to_string()),
                            })
                        }
                        None => None,
                    }
                };
                let mut bodies = vec![applied_ack(cmd)];
                if let Some(card) = reroll {
                    self.note_card(card.clone());
                    bodies.push(MessageBody::Roll(card.clone()));
                    let record = ClientCommand {
                        op_id: OpId::new_v4(),
                        expected_build_revision: None,
                        expected_combat_revision: None,
                        tx_id: None,
                        payload: CommandPayload::RecordRoll { card },
                    };
                    match wal::append(&self.log, &record) {
                        Ok(s) => self.seq = s,
                        Err(e) => {
                            return Outcome::Rejected {
                                kind: RejectKind::UnknownId,
                                reason: format!("reroll record write failed: {e}"),
                            };
                        }
                    }
                }
                return Outcome::Applied { seq, bodies };
            }
            CommandPayload::Undo {} => {
                let Some(group) = self.undo_stack.pop() else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: "nothing to undo".into(),
                    };
                };
                // Capture the CURRENT state of the group's subjects
                // before restoring: that capture is what `Redo`
                // re-applies, and replay derives the same capture
                // from the same row order (the world sits at
                // post-command state when the restore row replays).
                let redo = self.capture_group(&group);
                // The restore is itself a logged command (replay sees
                // it), with a fresh op_id so it dedups independently.
                let restore = ClientCommand {
                    op_id: OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: CommandPayload::UndoState {
                        tokens: group.tokens.clone(),
                        encounter: group.encounter.clone(),
                    },
                };
                let seq = match wal::append(&self.log, &restore) {
                    Ok(s) => s,
                    Err(e) => {
                        // Put the snapshot back: the undo did not happen.
                        self.undo_stack.push(group);
                        return Outcome::Rejected {
                            kind: RejectKind::UnknownId,
                            reason: format!("event log write failed: {e}"),
                        };
                    }
                };
                self.seq = seq;
                // Diff BEFORE restoring: the resync bodies describe
                // the move from current state to the snapshot (the
                // mirror consumes TokenMoved/ZonePlaced/ZoneEnded,
                // so undo needs no new client machinery).
                let resync = self.restore_bodies(&group);
                self.apply_group(&group);
                self.redo_stack.push(redo);
                let (tokens, encounters) = group_subjects(&group);
                let mut bodies = vec![applied_ack(cmd)];
                bodies.extend(resync);
                bodies.push(MessageBody::Undone {
                    op_id: cmd.op_id,
                    target_op: group.target_op,
                    target_ops: group.target_ops.clone(),
                    tokens,
                    encounters,
                });
                return Outcome::Applied { seq, bodies };
            }
            CommandPayload::Redo {} => {
                let Some(group) = self.redo_stack.pop() else {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: "nothing to redo".into(),
                    };
                };
                // Symmetric with Undo: capture the current (post-
                // undo) state so the group is undoable again, then
                // restore the redo group and push the capture back
                // onto the undo stack.
                let undoable = self.capture_group(&group);
                let restore = ClientCommand {
                    op_id: OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: CommandPayload::RedoState {
                        tokens: group.tokens.clone(),
                        encounter: group.encounter.clone(),
                    },
                };
                let seq = match wal::append(&self.log, &restore) {
                    Ok(s) => s,
                    Err(e) => {
                        self.redo_stack.push(group);
                        return Outcome::Rejected {
                            kind: RejectKind::UnknownId,
                            reason: format!("event log write failed: {e}"),
                        };
                    }
                };
                self.seq = seq;
                let resync = self.restore_bodies(&group);
                self.apply_group(&group);
                self.undo_stack.push(undoable);
                let (tokens, encounters) = group_subjects(&group);
                let mut bodies = vec![applied_ack(cmd)];
                bodies.extend(resync);
                bodies.push(MessageBody::Redone {
                    op_id: cmd.op_id,
                    target_op: group.target_op,
                    target_ops: group.target_ops.clone(),
                    tokens,
                    encounters,
                });
                return Outcome::Applied { seq, bodies };
            }
            CommandPayload::UndoState { .. } | CommandPayload::RedoState { .. } => {
                // Server-synthesized rows arriving live (the replay
                // path applies them directly; a client-sent restore
                // is filtered by the Phase 4 transport, and the
                // local session never sends one). Refuse rather than
                // append a second restore row for the same group.
                return Outcome::Rejected {
                    kind: RejectKind::UnknownId,
                    reason: "restore rows are server-synthesized".into(),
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
            let enc = self
                .world
                .encounters
                .get(&encounter_id)
                .expect("just found");
            let cur = token.and_then(|t| enc.token(t)).map(|t| t.combat_revision);
            if cur != Some(expected) {
                return Outcome::Rejected {
                    kind: RejectKind::StaleRevision,
                    reason: format!("expected combat revision {expected}, table is at {cur:?}"),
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
        // 5. Capture the undo group BEFORE applying (undo restores
        // are not themselves undoable — they were handled pre-gate,
        // so this arm only sees world-mutating commands). A new
        // mutation invalidates the redo side: the world has moved
        // past the undone groups (standard undo/redo semantics, and
        // replay mirrors this rule so the stacks rebuild identically).
        if is_undoable(&cmd.payload) {
            self.redo_stack.clear();
            let group = self.capture_undoable(cmd);
            self.push_undo_group(group);
        }
        let enc = self
            .world
            .encounters
            .get_mut(&encounter_id)
            .expect("just found");
        let bodies = match &cmd.payload {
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
                // Capture the HP+temp total BEFORE applying so the
                // HpDelta body carries the EFFECTIVE change (temp
                // absorption makes the raw amount wrong: 5 dmg vs 3
                // temp + 10 current is a -5 resource loss, not -5
                // HP; healing caps at max). Ends the world borrow
                // before apply_delta re-borrows it mutably.
                let before = enc.token(*token).map(|t| t.hp_current + t.temp_hp);
                match enc.apply_delta(*token, delta) {
                    Some(_rev) => {
                        let mut bodies = vec![applied_ack(cmd)];
                        // The effective delta + resulting view: the
                        // mirror re-syncs its token (HP was seed-time
                        // only) and the log records a Delta span.
                        if let Some(before) = before {
                            let after = enc
                                .token(*token)
                                .map(|t| t.hp_current + t.temp_hp)
                                .unwrap_or(before);
                            let effective = after - before;
                            if effective != 0 {
                                let hp = enc.token(*token).map(|t| {
                                    blackletter_protocol::view::HpView::Number {
                                        current: t.hp_current,
                                        max: t.hp_max,
                                    }
                                });
                                if let Some(hp) = hp {
                                    bodies.push(MessageBody::HpDelta {
                                        token: *token,
                                        delta: effective,
                                        hp,
                                    });
                                }
                            }
                        }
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
                                bodies
                                    .push(MessageBody::ConcentrationPrompt { caster: *token, dc });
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
                    applied_ack(cmd),
                    MessageBody::TokenLight {
                        token: *token,
                        radii_ft: clamped,
                    },
                ]
            }
            CommandPayload::SetDecoy { token, decoy } => {
                // Author the mask on the table state. The Zero-Leak
                // invariant lives in the projection (policy.rs): the
                // decoy never crosses the wire AS a mask — non-DM
                // viewers get the same HpView::Number a true value
                // would produce. The body here is DM-cockpit state
                // (the `[decoy: 42/42]` annotation), so it is sent
                // only to the DM viewer by the transport's policy
                // filter; the local app's DM window reads it directly.
                let t = enc.token_mut(*token).expect("found above");
                t.decoy_hp = *decoy;
                vec![
                    applied_ack(cmd),
                    MessageBody::DecoySet {
                        token: *token,
                        decoy: *decoy,
                    },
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
                    // Moving auras ride their caster (plan §3.3
                    // deferred item, user 2026-12-30): a zone tagged
                    // `moving-aura` whose concentration link anchors
                    // to this token re-centers on the destination
                    // cell. The actor owns the re-centering, so WAL
                    // replay and undo (which snapshots whole
                    // encounter slices) reproduce it for free.
                    let mut bodies = vec![MessageBody::TokenMoved {
                        token: *token,
                        from: (from.0, from.1),
                        to: *to,
                    }];
                    let to_pos = blackletter_table::grid::Pos(to.0, to.1);
                    // Pass 1 (immutable): which zones ride this
                    // token. Pass 2 (mutable): re-center them. Two
                    // passes because the link lookup reads enc while
                    // the re-center writes it.
                    let riders = aura_riders(enc, *token);
                    for z in &mut enc.zones {
                        if riders.contains(&z.id)
                            && let Some(c) =
                                blackletter_table::zones::shape_center_mut(&mut z.shape)
                        {
                            *c = (to_pos.0, to_pos.1);
                            bodies.push(MessageBody::ZoneUpdated {
                                zone: z.id,
                                shape: z.shape.clone(),
                            });
                        }
                    }
                    bodies.push(applied_ack(cmd));
                    bodies
                } else {
                    return Outcome::Rejected {
                        kind: RejectKind::IllegalMove,
                        reason: "path invalid".into(),
                    };
                }
            }
            CommandPayload::PlaceZone {
                encounter: _,
                zone,
                spell_index,
                shape,
                caster,
            } => {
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
                let mut shape = clamp_shape(shape.clone());
                // A moving aura is a Self-range spell: at placement
                // the actor centers it on the caster's cell, whatever
                // the client sent. Every later MoveToken re-centers
                // it (see the MoveToken arm).
                let caster_pos = caster.and_then(|c| enc.token(c)).map(|t| t.pos);
                center_aura_on_caster(&mut shape, &tags, caster_pos);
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
                    applied_ack(cmd),
                    MessageBody::ZonePlaced {
                        zone: *zone,
                        encounter: enc.id,
                        label,
                        shape,
                        tags: tag_names,
                        // The tether rides the body: the mirror's
                        // tether map and the effects sidebar name the
                        // caster without a second round-trip.
                        caster: link.and_then(|_| *caster),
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
                vec![applied_ack(cmd), MessageBody::ZoneEnded { zone: z.id }]
            }
            CommandPayload::LinkZone { zone, caster } => {
                // Subjects are validated here (a forged zone/token
                // pair would strand the teardown anchor); the
                // semantics live in apply_link, shared with replay.
                if enc.zone(*zone).is_none() {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("no zone {zone} on the table"),
                    };
                }
                if enc.token(*caster).is_none() {
                    return Outcome::Rejected {
                        kind: RejectKind::UnknownId,
                        reason: format!("no token {caster} in this encounter"),
                    };
                }
                let (flags, broken) = apply_link(enc, *zone, *caster);
                let mut bodies = Vec::new();
                if !broken.is_empty() {
                    // The dropped concentration, logged by name count
                    // (the same row a failed CON save produces).
                    bodies.push(MessageBody::ConcentrationBroken {
                        caster: *caster,
                        zones: broken,
                    });
                }
                for (token, concentrating) in flags {
                    bodies.push(MessageBody::ConcentrationSet {
                        token,
                        concentrating,
                    });
                }
                bodies.push(MessageBody::ZoneLinked {
                    zone: *zone,
                    caster: Some(*caster),
                });
                bodies.push(applied_ack(cmd));
                bodies
            }
            CommandPayload::EncounterTurn { .. } => {
                // Anchors before the tick: casters whose every linked
                // zone expired lose the anchor too (their concentration
                // has nothing left to hold), and viewers clear chips.
                let anchors_before: Vec<_> = enc
                    .links
                    .iter()
                    .filter_map(|l| match &l.anchor {
                        blackletter_table::zones::LinkAnchor::Concentration { caster } => {
                            Some(*caster)
                        }
                        _ => None,
                    })
                    .collect();
                let (round, expired) = enc.advance_round();
                let mut bodies = vec![
                    applied_ack(cmd),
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
                        bodies.push(MessageBody::ConcentrationBroken {
                            caster,
                            zones: vec![],
                        });
                    }
                }
                bodies
            }
            other => {
                // Rolls/chat land with their table-side handlers in
                // the next Phase 3 slice; accepted + logged now.
                vec![
                    applied_ack(cmd),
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

    fn find_token_encounter(
        &self,
        token: TokenId,
    ) -> Option<blackletter_protocol::ids::EncounterId> {
        self.world
            .encounters
            .iter()
            .find(|(_, e)| e.token(token).is_some())
            .map(|(id, _)| *id)
    }

    fn find_zone_encounter(
        &self,
        zone: blackletter_protocol::ids::ZoneId,
    ) -> Option<blackletter_protocol::ids::EncounterId> {
        self.world
            .encounters
            .iter()
            .find(|(_, e)| e.zone(zone).is_some())
            .map(|(id, _)| *id)
    }

    /// Capture the undo group for an undoable command: the token
    /// subject's snapshot plus the subject encounter's whole spatial
    /// slice (zones, links, round). The slice rides even for token
    /// commands because a delta can touch it — `BreakConcentration`
    /// cascades zone teardown — and snapshots are small. Captured
    /// BEFORE the command applies: the group is the exact prior
    /// state of everything the command could touch.
    fn capture_undoable(&self, cmd: &ClientCommand) -> UndoGroup {
        let mut tokens = Vec::new();
        let mut encounter = None;
        // The subject encounter for every undoable shape.
        let subject_enc = match &cmd.payload {
            CommandPayload::MoveToken { token, .. }
            | CommandPayload::ApplySheetDelta { token, .. }
            | CommandPayload::SetTokenLight { token, .. }
            | CommandPayload::SetDecoy { token, .. } => self.find_token_encounter(*token),
            CommandPayload::PlaceZone { encounter: enc, .. }
            | CommandPayload::EncounterTurn { encounter: enc } => Some(*enc),
            CommandPayload::EndZone { zone } => self.find_zone_encounter(*zone),
            // LinkZone resolves its encounter through the zone (the
            // tether mutates the spatial slice); BOTH casters' token
            // snapshots are added below (the new caster's set, the
            // old caster's release).
            CommandPayload::LinkZone { zone, .. } => self.find_zone_encounter(*zone),
            // The slot spend is the undoable part (the forced reroll
            // card is an audit artifact: the log keeps both rolls,
            // and undoing a reaction restores the slot without
            // erasing the reroll from history).
            CommandPayload::ResolveReaction { source, .. } => self.find_token_encounter(*source),
            _ => None,
        };
        // 2024 let-chains: the subject encounter resolves, then the
        // slice snapshot rides with it.
        if let Some(enc) = &subject_enc
            && let Some(e) = self.world.encounters.get(enc)
        {
            encounter = Some((*enc, e.snapshot()));
            // Token subject: snapshot from the same encounter.
            if let CommandPayload::MoveToken { token, .. }
            | CommandPayload::ApplySheetDelta { token, .. }
            | CommandPayload::SetTokenLight { token, .. }
            | CommandPayload::SetDecoy { token, .. }
            | CommandPayload::ResolveReaction { source: token, .. } = &cmd.payload
                && let Some(t) = e.token(*token)
            {
                tokens.push((*token, t.snapshot()));
            }
            // LinkZone flips two tokens' concentration flags: the
            // new caster (set) and the zone's current anchor caster
            // (released). Snapshot both before the mutation.
            if let CommandPayload::LinkZone { zone, caster } = &cmd.payload {
                if let Some(t) = e.token(*caster) {
                    tokens.push((*caster, t.snapshot()));
                }
                let old = e.zone(*zone).and_then(|z| z.link).and_then(|lk| {
                    e.links
                        .iter()
                        .find(|l| l.id == lk)
                        .and_then(|l| match &l.anchor {
                            blackletter_table::zones::LinkAnchor::Concentration { caster: c } => {
                                Some(*c)
                            }
                            _ => None,
                        })
                });
                if let Some(old) = old
                    && old != *caster
                    && let Some(t) = e.token(old)
                {
                    tokens.push((old, t.snapshot()));
                }
            }
        }
        UndoGroup {
            target_op: cmd.op_id,
            target_ops: vec![cmd.op_id],
            tx_id: cmd.tx_id,
            tokens,
            encounter,
        }
    }

    /// Push an undo group, merging consecutive same-tx groups into
    /// ONE unit (plan §2.2): the AoE turn's N damage commands revert
    /// with one `u`. Merge keeps the EARLIEST snapshot per subject
    /// (the first member's pre-state is the group's pre-state) and
    /// the first encounter slice; ops accumulate into target_ops.
    /// tx members must be sent adjacently (the client sends its
    /// bursts as adjacent tx members), so only the stack top is
    /// consulted.
    fn push_undo_group(&mut self, group: UndoGroup) {
        if let (Some(tx), Some(top)) = (group.tx_id, self.undo_stack.last_mut())
            && top.tx_id == Some(tx)
        {
            for (id, snap) in group.tokens {
                if !top.tokens.iter().any(|(t, _)| *t == id) {
                    top.tokens.push((id, snap));
                }
            }
            // The top's encounter slice (earlier) wins; a tx that
            // spans encounters beyond the top's slice is out of
            // scope (one encounter per tactical burst today).
            top.target_ops.push(group.target_op);
            return;
        }
        self.undo_stack.push(group);
    }

    /// Capture the CURRENT state of a group's subjects (the inverse
    /// capture: what an undo/redo is leaving behind, which the
    /// opposite stack re-applies).
    fn capture_group(&self, group: &UndoGroup) -> UndoGroup {
        let mut tokens = Vec::new();
        for (id, _) in &group.tokens {
            if let Some(enc) = self.find_token_encounter(*id)
                && let Some(t) = self.world.encounters[&enc].token(*id)
            {
                tokens.push((*id, t.snapshot()));
            }
        }
        let mut encounter = None;
        if let Some((enc_id, _)) = &group.encounter
            && let Some(e) = self.world.encounters.get(enc_id)
        {
            encounter = Some((*enc_id, e.snapshot()));
        }
        // The inverse capture carries the group's op list (the
        // Redone/Undone bodies name every op again) but rides NO tx:
        // it is a restore's product, and a later same-tx command
        // must not merge into it.
        UndoGroup {
            target_op: group.target_op,
            target_ops: group.target_ops.clone(),
            tx_id: None,
            tokens,
            encounter,
        }
    }

    /// The resync bodies a restore needs: diff the CURRENT world
    /// against the group's snapshot and emit the existing bodies
    /// that describe the difference (TokenMoved for position
    /// changes, ZonePlaced/ZoneEnded for zones that come back or go
    /// away). The mirror already consumes these, so undo needs no
    /// new client machinery — the restore arrives as the same body
    /// shapes the original commands produced. Round differences are
    /// invisible to the mirror (it tracks expiry, not the counter).
    fn restore_bodies(&self, group: &UndoGroup) -> Vec<MessageBody> {
        let mut bodies = Vec::new();
        for (id, snap) in &group.tokens {
            let found = self.world.encounters.values().find_map(|e| e.token(*id));
            if let Some(t) = found {
                let from = (t.pos.0, t.pos.1);
                if from != snap.pos {
                    bodies.push(MessageBody::TokenMoved {
                        token: *id,
                        from,
                        to: snap.pos,
                    });
                }
                // The concentration flag rode the snapshot (LinkZone
                // flips it on two tokens): the rail's pill follows
                // the restore.
                if t.concentrating != snap.concentrating {
                    bodies.push(MessageBody::ConcentrationSet {
                        token: *id,
                        concentrating: snap.concentrating,
                    });
                }
            }
        }
        if let Some((enc_id, snap)) = &group.encounter {
            let Some(enc) = self.world.encounters.get(enc_id) else {
                return bodies;
            };
            // The snapshot's tether for a zone (its link row's
            // concentration caster), shared by the ZonePlaced and
            // ZoneLinked diffs below.
            let snap_caster =
                |zid| {
                    snap.zones
                        .iter()
                        .find(|z| z.id == zid)
                        .and_then(|z| z.link)
                        .and_then(|lk| {
                            snap.links.iter().find(|l| l.id == lk).and_then(|l| {
                                match &l.anchor {
                                blackletter_protocol::commands::LinkAnchorSnapshot::Concentration {
                                    caster,
                                } => Some(*caster),
                                _ => None,
                            }
                            })
                        })
                };
            // Zones the restore brings back (undo of EndZone / of a
            // teardown cascade): in the snapshot, not on the table.
            for z in &snap.zones {
                if enc.zone(z.id).is_none() {
                    bodies.push(MessageBody::ZonePlaced {
                        zone: z.id,
                        encounter: *enc_id,
                        label: z.label.clone(),
                        shape: z.shape.clone(),
                        tags: z.tags.clone(),
                        caster: snap_caster(z.id),
                    });
                }
            }
            // Zones the restore removes (undo of PlaceZone): on the
            // table, not in the snapshot.
            for z in &enc.zones {
                if snap.zones.iter().all(|s| s.id != z.id) {
                    bodies.push(MessageBody::ZoneEnded { zone: z.id });
                }
            }
            // Zones both sides still hold but whose shape differs
            // (undo of a move that re-centered a moving aura): the
            // restore puts the old center back, so the mirror needs
            // the shape, not a full re-place.
            for z in &snap.zones {
                if let Some(cur) = enc.zone(z.id)
                    && cur.shape != z.shape
                {
                    bodies.push(MessageBody::ZoneUpdated {
                        zone: z.id,
                        shape: z.shape.clone(),
                    });
                }
            }
            // Tethers that differ (undo of a LinkZone): the mirror's
            // tether map must converge, so emit ZoneLinked with the
            // snapshot's caster. Zones coming back / going away
            // already carry their tether through ZonePlaced (the
            // mirror re-reads the link from the snapshot row) or
            // despawn via ZoneEnded — only surviving zones need the
            // explicit correction.
            let cur_caster = |zid| {
                enc.zone(zid).and_then(|z| z.link).and_then(|lk| {
                    enc.links
                        .iter()
                        .find(|l| l.id == lk)
                        .and_then(|l| match &l.anchor {
                            blackletter_table::zones::LinkAnchor::Concentration { caster: c } => {
                                Some(*c)
                            }
                            _ => None,
                        })
                })
            };
            for z in &snap.zones {
                if enc.zone(z.id).is_some() && snap_caster(z.id) != cur_caster(z.id) {
                    bodies.push(MessageBody::ZoneLinked {
                        zone: z.id,
                        caster: snap_caster(z.id),
                    });
                }
            }
        }
        bodies
    }

    /// Restore a group wholesale: token snapshots by id, the
    /// encounter slice by id. Subjects that vanished (a token
    /// removed between capture and undo) are skipped — the restore
    /// is best-effort over what still exists.
    fn apply_group(&mut self, group: &UndoGroup) {
        for (id, snap) in &group.tokens {
            for enc in self.world.encounters.values_mut() {
                if let Some(t) = enc.token_mut(*id) {
                    t.restore(snap);
                    break;
                }
            }
        }
        if let Some((enc_id, snap)) = &group.encounter
            && let Some(enc) = self.world.encounters.get_mut(enc_id)
        {
            enc.restore(snap);
        }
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
            //
            // Stack warming (the restart-safe undo history): the
            // same captures the live path makes, in the same order.
            // An undoable row pushes its pre-state onto the undo
            // stack (and clears redo — the world moved past the
            // undone groups, exactly as live does); an UndoState row
            // captures the current (post-command) state onto the
            // redo stack before restoring; a RedoState row captures
            // the post-undo state back onto the undo stack. After a
            // full replay both stacks match what a live run of the
            // same command sequence would hold.
            if is_undoable(&ev.command.payload) {
                self.redo_stack.clear();
                let group = self.capture_undoable(&ev.command);
                self.push_undo_group(group);
            }
            match &ev.command.payload {
                CommandPayload::ApplySheetDelta { token, delta } => {
                    for enc in self.world.encounters.values_mut() {
                        if enc.token(*token).is_some() {
                            enc.apply_delta(*token, delta);
                            // The teardown cascade replays identically
                            // (zones gone in the live run are gone in
                            // replay — the delta row is the trigger).
                            if matches!(
                                delta,
                                blackletter_protocol::deltas::SheetDelta::BreakConcentration
                            ) {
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
                            // Same aura re-centering as the live arm
                            // (shared helper, so the paths agree).
                            let riders = aura_riders(enc, *token);
                            let to_pos = blackletter_table::grid::Pos(to.0, to.1);
                            for z in &mut enc.zones {
                                if riders.contains(&z.id)
                                    && let Some(c) =
                                        blackletter_table::zones::shape_center_mut(&mut z.shape)
                                {
                                    *c = (to_pos.0, to_pos.1);
                                }
                            }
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
                CommandPayload::SetDecoy { token, decoy } => {
                    for enc in self.world.encounters.values_mut() {
                        if let Some(t) = enc.token_mut(*token) {
                            t.decoy_hp = *decoy;
                            applied += 1;
                            break;
                        }
                    }
                }
                CommandPayload::PlaceZone {
                    encounter,
                    zone,
                    spell_index,
                    shape,
                    caster,
                } => {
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
                    let Some(enc) = self.world.encounters.get_mut(encounter) else {
                        continue;
                    };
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
                    let mut shape = clamp_shape(shape.clone());
                    // Same Self-range centering as the live arm
                    // (shared helper, so the paths agree).
                    let caster_pos = caster.and_then(|c| enc.token(c)).map(|t| t.pos);
                    center_aura_on_caster(&mut shape, &tags, caster_pos);
                    enc.zones.push(Zone {
                        id: *zone,
                        encounter: *encounter,
                        spell_index: slug,
                        label,
                        shape,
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
                CommandPayload::LinkZone { zone, caster } => {
                    // Same helper as the live arm (paths cannot
                    // drift). Subjects missing (a token removed
                    // between crash and replay): skip, like the
                    // other zone arms.
                    for enc in self.world.encounters.values_mut() {
                        if enc.zone(*zone).is_some() && enc.token(*caster).is_some() {
                            apply_link(enc, *zone, *caster);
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
                CommandPayload::RecordRoll { card } => {
                    // The Digital result is IN the row: replay
                    // re-inserts the card verbatim, no re-roll.
                    self.note_card(card.clone());
                    applied += 1;
                }
                CommandPayload::RequestRoll { .. } => {
                    // Live path rolled and logged a RecordRoll row;
                    // replay honors the row, not a re-roll. Nothing
                    // to do here.
                }
                CommandPayload::SubmitPhysicalRoll { spec_op, method } => {
                    // Deterministic reconstruction (no RNG): the
                    // player-attested number is in the row.
                    if let Some(card) = self.cards.iter().find(|c| c.spec_op == *spec_op).cloned() {
                        let (natural, total, crit) = match method {
                            blackletter_protocol::rolls::RollMethod::PhysicalRawDie { natural } => {
                                (
                                    *natural,
                                    Some(*natural + spec_bonus(&card.spec)),
                                    *natural == 20,
                                )
                            }
                            blackletter_protocol::rolls::RollMethod::PhysicalFinalTotal {
                                total,
                            } => (0, Some(*total), false),
                            _ => (0, None, false),
                        };
                        self.note_card(blackletter_protocol::rolls::RollCard {
                            spec_op: *spec_op,
                            spec: card.spec.clone(),
                            method: method.clone(),
                            natural: (natural != 0).then_some(natural),
                            total,
                            crit,
                            fumble: natural == 1,
                            outcome: card.outcome.clone(),
                        });
                        applied += 1;
                    }
                }
                CommandPayload::ResolveReaction {
                    reaction,
                    source,
                    target_op,
                } => {
                    // Pay the slot (deterministic) and trust the
                    // RecordRoll row for the reroll result.
                    let bundle = self.corpus.get();
                    let level = bundle
                        .corpus
                        .spell(reaction)
                        .map(|r| r.level.clamp(0, 9) as u8)
                        .unwrap_or(1);
                    drop(bundle);
                    for enc in self.world.encounters.values_mut() {
                        if let Some(t) = enc.token_mut(*source) {
                            if let Some(slot) =
                                t.slots.iter_mut().find(|(l, n)| *l == level && *n > 0)
                            {
                                slot.1 -= 1;
                            }
                            let _ = target_op;
                            applied += 1;
                            break;
                        }
                    }
                }
                CommandPayload::UndoState { tokens, encounter } => {
                    // Warm the redo stack with the state the undo is
                    // leaving behind (the world currently sits at
                    // post-command state — the same capture the live
                    // Undo arm made), then restore the group. The
                    // group's target_op (the ORIGINAL command's op,
                    // which the row itself doesn't carry) comes from
                    // the undo-stack top the live path popped — the
                    // row's subjects must match it (a well-formed
                    // log guarantees it; the check keeps a corrupt
                    // log from mislabeling the redo side).
                    let matched = self
                        .undo_stack
                        .last()
                        .is_some_and(|g| same_subjects(g, tokens, encounter));
                    // The matched stack top IS the group the live
                    // Undo arm popped: reuse it (its target_ops
                    // carry the merged tx list); synthesize only
                    // when the row stands alone.
                    let group = if matched {
                        self.undo_stack.pop().expect("just checked")
                    } else {
                        UndoGroup {
                            target_op: ev.command.op_id,
                            target_ops: vec![ev.command.op_id],
                            tx_id: None,
                            tokens: tokens.clone(),
                            encounter: encounter.clone(),
                        }
                    };
                    let redo = self.capture_group(&group);
                    self.apply_group(&group);
                    self.redo_stack.push(redo);
                    applied += 1;
                }
                CommandPayload::RedoState { tokens, encounter } => {
                    // Mirror image: the redo-stack top is the group
                    // the live Redo arm popped; its target_op carries
                    // through. Capture the post-undo state back onto
                    // the undo stack, then restore forward.
                    let matched = self
                        .redo_stack
                        .last()
                        .is_some_and(|g| same_subjects(g, tokens, encounter));
                    let group = if matched {
                        self.redo_stack.pop().expect("just checked")
                    } else {
                        UndoGroup {
                            target_op: ev.command.op_id,
                            target_ops: vec![ev.command.op_id],
                            tx_id: None,
                            tokens: tokens.clone(),
                            encounter: encounter.clone(),
                        }
                    };
                    let undoable = self.capture_group(&group);
                    self.apply_group(&group);
                    self.undo_stack.push(undoable);
                    applied += 1;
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

    fn reaction_corpus(tag: &str) -> (CorpusHandle, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_roll_corpus_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spell = r#"[{"index":"silvery-barbs","name":"Silvery Barbs","desc":["x"],"range":"60 feet","components":["V"],"material":null,"ritual":false,"casting_time":"1 reaction, which you take when a creature you can see within 60 feet of yourself succeeds on an attack roll, an ability check, or a saving throw","level":1,"school":{"index":"enchantment","name":"Enchantment","url":""},"duration":"Instantaneous","concentration":false,"classes":[],"subclasses":[],"url":""},{"index":"spike-growth","name":"Spike Growth","desc":["x"],"range":"150 feet","components":["V","S","M"],"material":null,"ritual":false,"casting_time":"1 action","level":2,"school":{"index":"transmutation","name":"Transmutation","url":""},"duration":"Up to 10 minutes","concentration":true,"classes":[],"subclasses":[],"url":""}]"#;
        std::fs::write(dir.join("5e-SRD-Spells.json"), spell).unwrap();
        (
            CorpusHandle::load(&dir, blackletter_types::database::reference::Edition::Y2014)
                .unwrap(),
            dir,
        )
    }

    fn roll_spec(token: TokenId) -> blackletter_protocol::rolls::RollSpec {
        blackletter_protocol::rolls::RollSpec {
            label: "1d20+5".into(),
            dice: Some("1d20".into()),
            bonus: 5,
            token,
            against: None,
        }
    }

    #[test]
    fn digital_roll_is_server_rolled_and_replays_identically() {
        let (mut a, dir) = actor("roll");
        a.rng_seed = Some(0xC0FFEE);
        let (enc, tok) = seed_token(&mut a);
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let spec_op = OpId::new_v4();
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: spec_op,
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::RequestRoll {
                    spec: roll_spec(tok),
                    method: blackletter_protocol::rolls::RollMethod::Digital,
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        let card = bodies
            .iter()
            .find_map(|b| match b {
                MessageBody::Roll(c) => Some(c.clone()),
                _ => None,
            })
            .expect("a Roll body");
        let natural = card.natural.expect("digital natural");
        assert!((1..=20).contains(&natural), "d20 face: {natural}");
        assert_eq!(card.total, Some(natural + 5), "the app adds the modifier");
        assert_eq!(card.crit, natural == 20, "crit flag follows the natural");
        assert_eq!(card.fumble, natural == 1);
        // Replay: the RecordRoll row carries the result — the fresh
        // actor (with NO seed) rebuilds the identical card.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.world
            .encounters
            .insert(enc, a.world.encounters[&enc].clone());
        a2.replay().unwrap();
        let replayed = a2
            .cards
            .iter()
            .find(|c| c.spec_op == spec_op)
            .expect("card after replay");
        assert_eq!(replayed.natural, Some(natural), "replay does not re-roll");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn physical_roll_attestation_adds_mods_and_flags_crits() {
        let (mut a, dir) = actor("phys");
        let (_enc, tok) = seed_token(&mut a);
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let spec_op = OpId::new_v4();
        a.handle(
            session,
            &ClientCommand {
                op_id: spec_op,
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::RequestRoll {
                    spec: roll_spec(tok),
                    method: blackletter_protocol::rolls::RollMethod::PhysicalRawDie { natural: 0 },
                },
            },
        );
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::SubmitPhysicalRoll {
                    spec_op,
                    method: blackletter_protocol::rolls::RollMethod::PhysicalRawDie { natural: 20 },
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        let card = bodies
            .iter()
            .find_map(|b| match b {
                MessageBody::Roll(c) => Some(c.clone()),
                _ => None,
            })
            .expect("a Roll body");
        assert_eq!(card.natural, Some(20));
        assert_eq!(
            card.total,
            Some(25),
            "app adds the +5 modifier to the attested face"
        );
        assert!(card.crit, "natural 20 is app-flagged, not player-flagged");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn silvery_barbs_spends_a_slot_and_forces_the_reroll() {
        let (mut a, dir) = actor("barbs");
        a.rng_seed = Some(7);
        let (corpus, corpus_dir) = reaction_corpus("barbs");
        a.corpus = corpus;
        let (enc, tok) = seed_token(&mut a);
        // Give the source a 1st-level slot (Silvery Barbs' cost).
        a.world
            .encounters
            .get_mut(&enc)
            .unwrap()
            .token_mut(tok)
            .unwrap()
            .slots
            .push((1, 1));
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let spec_op = OpId::new_v4();
        a.handle(
            session,
            &ClientCommand {
                op_id: spec_op,
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::RequestRoll {
                    spec: roll_spec(tok),
                    method: blackletter_protocol::rolls::RollMethod::Digital,
                },
            },
        );
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ResolveReaction {
                    reaction: "silvery-barbs".into(),
                    source: tok,
                    target_op: spec_op,
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        let reroll = bodies
            .iter()
            .find_map(|b| match b {
                MessageBody::Roll(c) => Some(c.clone()),
                _ => None,
            })
            .expect("the forced reroll card");
        assert_eq!(reroll.spec_op, spec_op, "the reroll replaces the same card");
        assert!(
            reroll
                .outcome
                .as_deref()
                .unwrap()
                .contains("must use the new roll")
        );
        assert_eq!(
            a.world.encounters[&enc].token(tok).unwrap().slots,
            vec![(1, 0)],
            "the 1st-level slot is spent",
        );
        // A second reaction: no slot left — rejected, and the corpus
        // gate rejects non-reactions too.
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ResolveReaction {
                    reaction: "silvery-barbs".into(),
                    source: tok,
                    target_op: spec_op,
                },
            },
        );
        assert!(
            matches!(&out, Outcome::Rejected { reason, .. } if reason.contains("no level-1 slot")),
            "{out:?}"
        );
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ResolveReaction {
                    reaction: "spike-growth".into(),
                    source: tok,
                    target_op: spec_op,
                },
            },
        );
        assert!(
            matches!(&out, Outcome::Rejected { reason, .. } if reason.contains("not a reaction")),
            "{out:?}"
        );
        // Replay: the slot is spent exactly once (the ResolveReaction
        // row pays; the RecordRoll row carries the reroll result).
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(
            &corpus_dir,
            blackletter_types::database::reference::Edition::Y2014,
        )
        .unwrap();
        a2.world
            .encounters
            .insert(enc, a.world.encounters[&enc].clone());
        // Undo the live slot spend before replay re-pays it.
        a2.world
            .encounters
            .get_mut(&enc)
            .unwrap()
            .token_mut(tok)
            .unwrap()
            .slots = vec![(1, 1)];
        a2.replay().unwrap();
        assert_eq!(
            a2.world.encounters[&enc].token(tok).unwrap().slots,
            vec![(1, 0)]
        );
        let replayed = a2.cards.iter().find(|c| c.spec_op == spec_op).unwrap();
        assert_eq!(
            replayed.natural, reroll.natural,
            "replay lands the same reroll"
        );
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn set_decoy_authors_the_mask_and_replays() {
        let (mut a, dir) = actor("decoy");
        let (enc, tok) = seed_token(&mut a);
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::SetDecoy {
                    token: tok,
                    decoy: Some((42, 42)),
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        assert!(bodies.contains(&MessageBody::DecoySet {
            token: tok,
            decoy: Some((42, 42))
        }));
        assert_eq!(
            a.world.encounters[&enc].token(tok).unwrap().decoy_hp,
            Some((42, 42))
        );
        // Zero-leak spot check: the non-DM HP view is the decoy
        // number, byte-identical to what an Exact(42/42) renders.
        let e = &a.world.encounters[&enc];
        let player = blackletter_table::policy::Viewer::Player(
            blackletter_protocol::ids::SessionId::new_v4(),
        );
        let view = e.hp_view(tok, &player, false).unwrap();
        assert_eq!(
            view,
            blackletter_protocol::view::HpView::Number {
                current: 42,
                max: 42
            },
            "the decoy renders as a plain number",
        );
        // Replay reconstructs the mask.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.world
            .encounters
            .insert(enc, a.world.encounters[&enc].clone());
        a2.world
            .encounters
            .get_mut(&enc)
            .unwrap()
            .token_mut(tok)
            .unwrap()
            .decoy_hp = None;
        a2.replay().unwrap();
        assert_eq!(
            a2.world.encounters[&enc].token(tok).unwrap().decoy_hp,
            Some((42, 42))
        );
        std::fs::remove_dir_all(&dir).ok();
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
            tx_id: None,
            payload: CommandPayload::ApplySheetDelta {
                token,
                delta: SheetDelta::AdjustHp {
                    amount: -4,
                    temp: 0,
                },
            },
        };
        let out = a.handle(session, &cmd);
        assert!(matches!(out, Outcome::Applied { seq: 1, .. }), "{out:?}");
        // Same op_id again: duplicate, no double-apply.
        let out2 = a.handle(session, &cmd);
        assert!(matches!(out2, Outcome::Duplicate { .. }));
        let hp = a
            .world
            .encounters
            .values()
            .next()
            .unwrap()
            .token(token)
            .unwrap()
            .hp_current;
        assert_eq!(hp, 6, "applied exactly once");
        // Stale CAS: expected 0 again after the bump.
        let stale = ClientCommand {
            op_id: OpId::new_v4(),
            expected_combat_revision: Some(0),
            ..cmd.clone()
        };
        let out3 = a.handle(session, &stale);
        assert!(matches!(
            out3,
            Outcome::Rejected {
                kind: RejectKind::StaleRevision,
                ..
            }
        ));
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
                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token,
                    delta: SheetDelta::AdjustHp {
                        amount: amt,
                        temp: 0,
                    },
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
        let (session, enc, token) = (
            SessionId::new_v4(),
            EncounterId::new_v4(),
            TokenId::new_v4(),
        );
        a.world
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
            tx_id: None,
            payload: CommandPayload::ApplySheetDelta {
                token,
                delta: SheetDelta::AdjustHp {
                    amount: -5,
                    temp: 3,
                },
            },
        };
        assert!(matches!(a.handle(session, &dmg), Outcome::Applied { .. }));
        {
            let t = a
                .world
                .encounters
                .values()
                .next()
                .unwrap()
                .token(token)
                .unwrap();
            assert_eq!((t.hp_current, t.temp_hp), (8, 0));
        }
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        let t = a
            .world
            .encounters
            .values()
            .next()
            .unwrap()
            .token(token)
            .unwrap();
        assert_eq!((t.hp_current, t.temp_hp), (10, 0), "exact snapshot restore");
        // Undo with an empty stack rejects.
        let undo2 = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(
            a.handle(session, &undo2),
            Outcome::Rejected { .. }
        ));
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
            tx_id: None,
            payload: CommandPayload::MoveToken { token, to: (4, 2) },
        };
        assert!(matches!(a.handle(session, &mv), Outcome::Applied { .. }));
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        // Live state: back at (0,0) via undo.
        assert_eq!(
            a.world.encounters[&enc].token(token).unwrap().pos,
            blackletter_table::grid::Pos(0, 0)
        );
        // Fresh actor on the same log: move + UndoState replay to the
        // same final state.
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
        assert_eq!(
            a2.world.encounters[&enc].token(token).unwrap().pos,
            blackletter_table::grid::Pos(0, 0),
            "replay: move then restore lands the live state"
        );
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
            id
        };
        // Light it (torch: bright 0, dim 20).
        let out = a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::SetTokenLight {
                    token,
                    radii_ft: Some((0, 20)),
                },
            },
        );
        assert!(matches!(out, Outcome::Applied { .. }));
        assert_eq!(
            a.world.encounters[&enc].token(token).unwrap().light,
            Some((0, 20))
        );
        // Out-of-range radii clamp rather than trusting the client.
        a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::SetTokenLight {
                    token,
                    radii_ft: Some((9999, 9999)),
                },
            },
        );
        assert_eq!(
            a.world.encounters[&enc].token(token).unwrap().light,
            Some((300, 600))
        );
        // Undo (light rides the token snapshot).
        a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::Undo {},
            },
        );
        assert_eq!(
            a.world.encounters[&enc].token(token).unwrap().light,
            Some((0, 20))
        );
        // Replay onto a fresh unlit token: both sets replay, the
        // final state matches the live run.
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
                faction: blackletter_table::state::Faction::Party,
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
        assert_eq!(
            a2.world.encounters[&enc].token(token).unwrap().light,
            Some((0, 20)),
            "replay: light + clamp + undo land the live state"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// A pack dir with one shadowing spike-growth row carrying the
    /// authored zone tags (the Phase 3 seam: tags are pack data).
    fn tagged_corpus(tag: &str) -> (CorpusHandle, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_zone_corpus_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spell = r#"[{"index":"spike-growth","name":"Spike Growth","desc":["x"],"range":"150 feet","components":["V","S","M"],"material":null,"ritual":false,"casting_time":"1 action","level":2,"school":{"index":"transmutation","name":"Transmutation","url":""},"duration":"Up to 10 minutes","concentration":true,"classes":[],"subclasses":[],"url":"","area_of_effect":{"type":"cylinder","size":20},"zone_tags":["difficult-terrain","movement-hazard","hidden"]}]"#;
        std::fs::write(dir.join("5e-SRD-Spells.json"), spell).unwrap();
        (
            CorpusHandle::load(&dir, blackletter_types::database::reference::Edition::Y2014)
                .unwrap(),
            dir,
        )
    }

    /// A pack dir with a *Spirit Guardians*-shaped row carrying the
    /// `moving-aura` tag (the zone rides its caster's cell).
    fn aura_corpus(tag: &str) -> (CorpusHandle, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_aura_corpus_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spell = r#"[{"index":"spirit-guardians","name":"Spirit Guardians","desc":["x"],"range":"Self","components":["V","S","M"],"material":"a wooden staff","ritual":false,"casting_time":"1 action","level":3,"school":{"index":"conjuration","name":"Conjuration","url":""},"duration":"Up to 10 minutes","concentration":true,"classes":[],"subclasses":[],"url":"","area_of_effect":{"type":"sphere","size":15},"zone_tags":["movement-hazard","moving-aura"]}]"#;
        std::fs::write(dir.join("5e-SRD-Spells.json"), spell).unwrap();
        (
            CorpusHandle::load(&dir, blackletter_types::database::reference::Edition::Y2014)
                .unwrap(),
            dir,
        )
    }

    #[test]
    fn moving_aura_zones_ride_their_caster_and_undo_restores_them() {
        let (mut a, dir) = actor("aura");
        let (corpus, corpus_dir) = aura_corpus("move");
        a.corpus = corpus;
        let (enc, caster) = seed_token(&mut a);
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        // Place the aura centered on the caster (0,0), 15 ft radius.
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "spirit-guardians".into(),
                    // A deliberately wrong center: Spirit Guardians
                    // is Self-range, so the actor re-centers the
                    // shape on the caster's cell (0,0) regardless of
                    // what the client sent.
                    shape: blackletter_protocol::commands::ZoneShape::Circle {
                        center: (7, 7),
                        radius_ft: 15,
                    },
                    caster: Some(caster),
                },
            },
        );
        assert!(matches!(out, Outcome::Applied { .. }), "{out:?}");
        // The corpus tags (including moving-aura) ride the body.
        let placed = out_bodies(&out);
        assert!(placed.iter().any(|t| t == "moving-aura"));
        // Self-range centering: the placed shape rides the caster.
        let z = a.world.encounters[&enc].zone(zone).expect("zone");
        assert_eq!(
            z.shape.center_cell(),
            Some((0, 0)),
            "a moving aura centers on its caster at placement"
        );

        // Move the caster: the aura re-centers, and the actor
        // broadcasts a ZoneUpdated carrying the new shape.
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::MoveToken {
                    token: caster,
                    to: (4, 2),
                },
            },
        );
        let updated = match &out {
            Outcome::Applied { bodies, .. } => bodies
                .iter()
                .find_map(|b| match b {
                    MessageBody::ZoneUpdated { zone: z, shape } => Some((*z, shape.clone())),
                    _ => None,
                })
                .expect("ZoneUpdated body on the move"),
            other => panic!("expected applied, got {other:?}"),
        };
        assert_eq!(updated.0, zone);
        assert_eq!(
            updated.1,
            blackletter_protocol::commands::ZoneShape::Circle {
                center: (4, 2),
                radius_ft: 15
            }
        );
        // The world agrees.
        let z = a.world.encounters[&enc].zone(zone).expect("zone");
        assert_eq!(z.shape.center_cell(), Some((4, 2)));

        // Undo the move: the aura center goes back to (0,0) and the
        // restore diff emits the shape correction.
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::Undo {},
            },
        );
        let z = a.world.encounters[&enc].zone(zone).expect("zone");
        assert_eq!(z.shape.center_cell(), Some((0, 0)), "undo re-centers");
        match &out {
            Outcome::Applied { bodies, .. } => assert!(
                bodies
                    .iter()
                    .any(|b| matches!(b, MessageBody::ZoneUpdated { .. })),
                "restore diff carries the shape correction"
            ),
            other => panic!("expected applied, got {other:?}"),
        }

        // WAL replay reproduces the final state (the move's
        // re-centering is part of the logged delta path): a fresh
        // actor seeded at the snapshot state, replaying the same WAL
        // dir, lands on the same world.
        let mut b = TableActor::new(wal::open(&dir.join("events.db")).unwrap(), 8);
        b.corpus = a.corpus.clone();
        b.world
            .encounters
            .entry(enc)
            .or_default()
            .tokens
            .push(a.world.encounters[&enc].token(caster).unwrap().clone());
        let n = b.replay().unwrap();
        assert!(n > 0, "replay applied rows");
        let zone_b = b.world.encounters[&enc]
            .zones
            .iter()
            .find(|z| z.spell_index.as_deref() == Some("spirit-guardians"))
            .expect("aura zone after replay");
        assert_eq!(
            zone_b.shape.center_cell(),
            Some((0, 0)),
            "replay lands on the post-undo center"
        );
        std::mem::drop(a);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    /// Pull the ZonePlaced tags out of an outcome.
    fn out_bodies(out: &Outcome) -> Vec<String> {
        match out {
            Outcome::Applied { bodies, .. } => bodies
                .iter()
                .find_map(|b| match b {
                    MessageBody::ZonePlaced { tags, .. } => Some(tags.clone()),
                    _ => None,
                })
                .unwrap_or_default(),
            _ => Vec::new(),
        }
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
            tx_id: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "spike-growth".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle {
                    center: (3, 3),
                    radius_ft: 999,
                },
                caster: None,
            },
        };
        let out = a.handle(session, &place);
        let bodies = match &out {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        // The ZonePlaced body carries the corpus-resolved tags.
        let placed = bodies
            .iter()
            .find_map(|b| match b {
                MessageBody::ZonePlaced {
                    label, tags, shape, ..
                } => Some((label.clone(), tags.clone(), shape.clone())),
                _ => None,
            })
            .expect("ZonePlaced body");
        assert_eq!(placed.0, "Spike Growth");
        assert_eq!(
            placed.1,
            vec![
                "difficult-terrain".to_string(),
                "movement-hazard".into(),
                "hidden".into()
            ]
        );
        // The client's 999 ft radius clamps to the table max.
        assert_eq!(
            placed.2,
            blackletter_protocol::commands::ZoneShape::Circle {
                center: (3, 3),
                radius_ft: 200
            }
        );
        let z = a.world.encounters[&enc]
            .zone(zone)
            .expect("zone on the table");
        // "Concentration, Up to 10 minutes" -> 100 rounds cap.
        assert_eq!(z.rounds_left, Some(100));
        assert_eq!(z.spell_index.as_deref(), Some("spike-growth"));

        // EndZone removes it.
        let end = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::EndZone { zone },
        };
        assert!(matches!(a.handle(session, &end), Outcome::Applied { .. }));
        assert!(a.world.encounters[&enc].zone(zone).is_none());
        // Ending it twice rejects (unknown id).
        let end2 = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::EndZone { zone },
        };
        assert!(matches!(
            a.handle(session, &end2),
            Outcome::Rejected {
                kind: RejectKind::UnknownId,
                ..
            }
        ));

        // Replay onto a fresh actor + empty encounter: place + end
        // replay to the same (empty) zone set, and a place-only log
        // reconstructs the zone with the same id.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(
            &corpus_dir,
            blackletter_types::database::reference::Edition::Y2014,
        )
        .unwrap();
        a2.world.encounters.entry(enc).or_default();
        a2.replay().unwrap();
        assert!(
            a2.world.encounters[&enc].zone(zone).is_none(),
            "place+end replay to empty"
        );
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    /// LinkZone: the tether-as-concentration flow (user 2026-12-31).
    /// Covers: fresh tether (holder flag + ZoneLinked body), moving
    /// a tether between tokens (old holder released), 2014
    /// exclusivity (a new tether drops the caster's old
    /// concentration and tears down its zones, logged), undo
    /// (restore diff re-tethers and re-places the torn-down zone),
    /// and WAL replay parity.
    #[test]
    fn link_zone_tethers_as_concentration_with_drop_undo_and_replay() {
        let (mut a, dir) = actor("link");
        let (enc, caster) = seed_token(&mut a);
        // A second token in the SAME encounter (the rival holder).
        let rival = {
            let t = Token {
                id: TokenId::new_v4(),
                encounter: enc,
                label: "R".into(),
                pos: blackletter_table::grid::Pos(1, 1),
                faction: blackletter_table::state::Faction::Party,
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
            a.world.encounters.get_mut(&enc).unwrap().tokens.push(t);
            id
        };
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        let place = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "wall-of-force".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle {
                    center: (2, 2),
                    radius_ft: 20,
                },
                caster: None,
            },
        };
        assert!(matches!(a.handle(session, &place), Outcome::Applied { .. }));

        let link = |zone, caster| ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::LinkZone { zone, caster },
        };

        // 1. Fresh tether: the zone gets an anchor, the token
        // becomes a holder, and the bodies name both.
        let bodies = match a.handle(session, &link(zone, caster)) {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        assert!(bodies.iter().any(|b| matches!(
            b,
            MessageBody::ConcentrationSet { token, concentrating: true } if *token == caster
        )));
        assert!(bodies.iter().any(|b| matches!(
            b,
            MessageBody::ZoneLinked { zone: z, caster: Some(c) } if *z == zone && *c == caster
        )));
        assert!(a.world.encounters[&enc].zone(zone).unwrap().link.is_some());
        assert!(
            a.world.encounters[&enc]
                .token(caster)
                .unwrap()
                .concentrating
        );

        // 2. Idempotent re-link: no churn (no flag bodies).
        let bodies = match a.handle(session, &link(zone, caster)) {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        assert!(
            !bodies
                .iter()
                .any(|b| matches!(b, MessageBody::ConcentrationSet { .. }))
        );

        // 3. Move the tether to the rival: the rival becomes the
        // holder, the old caster is released (nothing else hangs on
        // the old anchor).
        let bodies = match a.handle(session, &link(zone, rival)) {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        assert!(bodies.iter().any(|b| matches!(
            b,
            MessageBody::ConcentrationSet { token, concentrating: true } if *token == rival
        )));
        assert!(bodies.iter().any(|b| matches!(
            b,
            MessageBody::ConcentrationSet { token, concentrating: false } if *token == caster
        )));
        assert!(
            !a.world.encounters[&enc]
                .token(caster)
                .unwrap()
                .concentrating
        );
        assert!(a.world.encounters[&enc].token(rival).unwrap().concentrating);

        // 4. 2014 exclusivity: a NEW zone tethered to the rival
        // drops the rival's old concentration — the first zone
        // tears down, and the drop is logged (ConcentrationBroken
        // names it).
        let zone2 = blackletter_protocol::ids::ZoneId::new_v4();
        let place2 = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone: zone2,
                spell_index: "spike-growth".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle {
                    center: (4, 4),
                    radius_ft: 20,
                },
                caster: None,
            },
        };
        assert!(matches!(
            a.handle(session, &place2),
            Outcome::Applied { .. }
        ));
        let bodies = match a.handle(session, &link(zone2, rival)) {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        assert!(bodies.iter().any(|b| matches!(
            b,
            MessageBody::ConcentrationBroken { caster: c, zones } if *c == rival && zones == &vec![zone]
        )), "the dropped concentration must be logged: {bodies:?}");
        assert!(
            a.world.encounters[&enc].zone(zone).is_none(),
            "the old linked zone tears down"
        );
        assert!(a.world.encounters[&enc].zone(zone2).unwrap().link.is_some());
        assert!(a.world.encounters[&enc].token(rival).unwrap().concentrating);

        // 5. Undo the exclusive drop: the torn-down zone comes back
        // (re-tethered to the rival via the snapshot's link), zone2
        // goes away, the rival stays the holder.
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        let bodies = match a.handle(session, &undo) {
            Outcome::Applied { bodies, .. } => bodies.clone(),
            other => panic!("expected applied, got {other:?}"),
        };
        assert!(bodies.iter().any(|b| matches!(
            b,
            MessageBody::ZonePlaced { zone: z, caster: Some(c), .. } if *z == zone && *c == rival
        )), "undo re-places the torn-down zone WITH its tether: {bodies:?}");
        // Undo reverts the LINK group only: zone2 was placed by a
        // separate group, so it stays on the table (untethered).
        let encm = a.world.encounters.get(&enc).unwrap();
        assert!(encm.zone(zone).is_some());
        assert!(encm.zone(zone).unwrap().link.is_some());
        assert!(encm.zone(zone2).is_some());
        assert!(encm.zone(zone2).unwrap().link.is_none());
        assert!(encm.token(rival).unwrap().concentrating);

        // 6. Replay parity: a fresh actor rebuilds the same tether
        // state from the WAL (place, link, link, link, place2, link,
        // undo rows).
        drop(a);
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        // Replay's contract: a freshly SEEDED world (tokens ride the
        // seed snapshot, not the WAL), so both casters exist before
        // the rows re-apply.
        let e2 = a2.world.encounters.entry(enc).or_default();
        for (id, label) in [(caster, "T"), (rival, "R")] {
            e2.tokens.push(Token {
                id,
                encounter: enc,
                label: label.into(),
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
        }
        a2.replay().unwrap();
        let enc2 = a2.world.encounters.get(&enc).unwrap();
        let z = enc2.zone(zone).expect("zone reconstructed");
        assert!(z.link.is_some(), "the tether survives replay");
        let anchor_caster = enc2
            .links
            .iter()
            .find(|l| l.id == z.link.unwrap())
            .and_then(|l| match &l.anchor {
                blackletter_table::zones::LinkAnchor::Concentration { caster } => Some(*caster),
                _ => None,
            });
        assert_eq!(anchor_caster, Some(rival), "replay tethers to the rival");
        assert!(enc2.token(rival).unwrap().concentrating);
        assert!(enc2.zone(zone2).is_some());
        assert!(
            enc2.zone(zone2).unwrap().link.is_none(),
            "the undo row replays too"
        );
        std::fs::remove_dir_all(&dir).ok();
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
                tx_id: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "spike-growth".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Circle {
                        center: (0, 0),
                        radius_ft: 20,
                    },
                    caster: None,
                },
            },
        );
        assert!(matches!(out, Outcome::Applied { .. }));
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(
            &corpus_dir,
            blackletter_types::database::reference::Edition::Y2014,
        )
        .unwrap();
        a2.world.encounters.entry(enc).or_default();
        a2.replay().unwrap();
        let z = a2.world.encounters[&enc]
            .zone(zone)
            .expect("same client-minted id survives replay");
        assert_eq!(z.rounds_left, Some(100));
        assert_eq!(z.tags.len(), 3);
        // An EndZone referencing the replayed id resolves (the
        // encounter lookup goes through find_zone_encounter).
        let end = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::EndZone { zone },
        };
        assert!(matches!(
            a2.handle(blackletter_protocol::ids::SessionId::new_v4(), &end),
            Outcome::Applied { .. }
        ));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn zone_placement_is_undoable_and_redoable() {
        // The gap the group undo closes: PlaceZone has no token
        // subject, so the old token-scoped stack never saw it. The
        // encounter-slice snapshot makes placement undoable as a
        // unit (zone AND its concentration link).
        let (mut a, dir) = actor("zone-undo");
        let (corpus, corpus_dir) = tagged_corpus("zone-undo");
        a.corpus = corpus;
        let enc = EncounterId::new_v4();
        a.world.encounters.entry(enc).or_default();
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        let place = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::PlaceZone {
                encounter: enc,
                zone,
                spell_index: "spike-growth".into(),
                shape: blackletter_protocol::commands::ZoneShape::Circle {
                    center: (2, 2),
                    radius_ft: 20,
                },
                caster: None,
            },
        };
        assert!(matches!(a.handle(session, &place), Outcome::Applied { .. }));
        assert!(a.world.encounters[&enc].zone(zone).is_some());
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        let out = a.handle(session, &undo);
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        assert!(
            a.world.encounters[&enc].zone(zone).is_none(),
            "the placement reverted"
        );
        let undone = bodies
            .iter()
            .find(|b| matches!(b, MessageBody::Undone { .. }))
            .expect("Undone body");
        match undone {
            MessageBody::Undone {
                target_op,
                encounters,
                tokens,
                ..
            } => {
                assert_eq!(
                    *target_op, place.op_id,
                    "the body names the reverted command"
                );
                assert_eq!(encounters.as_slice(), &[enc]);
                assert!(
                    tokens.is_empty(),
                    "a zoneless-token command restores the slice only"
                );
            }
            _ => unreachable!(),
        }
        // Redo walks it forward.
        let redo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Redo {},
        };
        assert!(matches!(a.handle(session, &redo), Outcome::Applied { .. }));
        assert!(
            a.world.encounters[&enc].zone(zone).is_some(),
            "the placement came back"
        );
        // And it is undoable AGAIN (the redo pushed the inverse
        // capture onto the undo stack). Fresh op_id: the ring dedups
        // the first Undo's op, so re-sending it would be a Duplicate.
        let undo2 = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo2), Outcome::Applied { .. }));
        assert!(a.world.encounters[&enc].zone(zone).is_none());
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn undo_guardrail_keeps_undo_redo_and_stars_dm_only() {
        // Plan §Phase 4.3: global u stays DM-only. With dm_session
        // set, any other session's Undo/Redo/StarEntry is refused
        // (NotPermitted) before the dedup ring even matters; the
        // DM's own commands land. dm_session None (the default:
        // local cockpit, sims) keeps the guard inactive.
        let (mut a, dir) = actor("guard");
        let dm = blackletter_protocol::ids::SessionId::new_v4();
        let player = blackletter_protocol::ids::SessionId::new_v4();
        a.dm_session = Some(dm);
        let (_enc, token) = seed_token(&mut a);
        // A DM mutation enters the stack.
        a.handle(
            dm,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token,
                    delta: blackletter_protocol::deltas::SheetDelta::AdjustHp {
                        amount: -3,
                        temp: 0,
                    },
                },
            },
        );
        // The player cannot undo, redo, or star.
        for payload in [
            CommandPayload::Undo {},
            CommandPayload::Redo {},
            CommandPayload::StarEntry { seq: 1 },
        ] {
            let out = a.handle(
                player,
                &ClientCommand {
                    op_id: OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload,
                },
            );
            assert!(
                matches!(
                    &out,
                    Outcome::Rejected {
                        kind: RejectKind::NotPermitted,
                        ..
                    }
                ),
                "player must not send {out:?}"
            );
        }
        // The world is untouched by the refusals: the DM's undo works.
        let out = a.handle(
            dm,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::Undo {},
            },
        );
        assert!(
            matches!(out, Outcome::Applied { .. }),
            "the DM's undo lands"
        );
        assert_eq!(
            a.world
                .encounters
                .values()
                .next()
                .unwrap()
                .token(token)
                .unwrap()
                .hp_current,
            10
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn star_entry_appends_broadcasts_and_survives_replay() {
        // Plan §4b-2: a bookmark is an audit row (like Ping) — it
        // appends, broadcasts Starred, and never touches the world.
        let (mut a, dir) = actor("star");
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let (_enc, _token) = seed_token(&mut a);
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::StarEntry { seq: 1 },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("star must apply, got {o:?}"),
        };
        assert!(
            bodies.iter().any(|b| matches!(
                b,
                blackletter_protocol::messages::MessageBody::Starred { seq: 1 }
            )),
            "the Starred body names the bookmarked seq"
        );
        // Replay: the row is durable but has no world effect — a
        // fresh actor over the same WAL applies zero world deltas
        // and keeps the row (the recap reads stars from the log).
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        let applied = a2.replay().unwrap();
        assert_eq!(applied, 0, "a star changes no world state");
        assert_eq!(a2.seq, 1, "the row is durable");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn grouped_undo_restores_token_and_zones_in_one_key() {
        // One command, one atomic group: BreakConcentration mutates
        // the token (concentrating=false) AND tears down linked
        // zones. A single `u` must restore both — the old stack
        // restored the token and left the zones dead.
        let (mut a, dir) = actor("group-undo");
        let (corpus, corpus_dir) = tagged_corpus("group-undo");
        a.corpus = corpus;
        let enc = EncounterId::new_v4();
        let caster = {
            let t = Token {
                id: blackletter_protocol::ids::TokenId::new_v4(),
                encounter: enc,
                label: "Druid".into(),
                pos: blackletter_table::grid::Pos(0, 0),
                faction: blackletter_table::state::Faction::Party,
                hp_current: 30,
                hp_max: 30,
                temp_hp: 0,
                decoy_hp: None,
                slots: vec![],
                conditions: vec![],
                concentrating: true,
                exhaustion: 0,
                death_saves: (0, 0),
                light: None,
                combat_revision: 0,
                sheet: None,
            };
            let id = t.id;
            a.world.encounters.entry(enc).or_default().tokens.push(t);
            id
        };
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "spike-growth".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Circle {
                        center: (2, 2),
                        radius_ft: 20,
                    },
                    caster: Some(caster),
                },
            },
        );
        let brk = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::ApplySheetDelta {
                token: caster,
                delta: SheetDelta::BreakConcentration,
            },
        };
        assert!(matches!(a.handle(session, &brk), Outcome::Applied { .. }));
        assert!(
            a.world.encounters[&enc].zone(zone).is_none(),
            "the cascade tore it down"
        );
        // ONE undo: token AND zones AND the link come back together.
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        {
            let e = &a.world.encounters[&enc];
            assert!(
                e.token(caster).unwrap().concentrating,
                "the caster concentrates again"
            );
            let z = e.zone(zone).expect("the zone came back in the same undo");
            assert!(z.link.is_some(), "the teardown link came back too");
            assert_eq!(e.links.len(), 1);
        }
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&corpus_dir).ok();
    }

    #[test]
    fn new_mutation_clears_the_redo_stack() {
        let (mut a, session, _enc, token) =
            seed_actor(&std::env::temp_dir().join(format!("bl-redo-clear-{}", OpId::new_v4())));
        let mv = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::MoveToken { token, to: (4, 2) },
        };
        a.handle(session, &mv);
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        assert_eq!(a.redo_stack.len(), 1, "the undo parked one group");
        // A fresh mutation invalidates the redo side.
        a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::MoveToken { token, to: (1, 1) },
            },
        );
        assert!(
            a.redo_stack.is_empty(),
            "the world moved past the undone group"
        );
        let redo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Redo {},
        };
        assert!(
            matches!(a.handle(session, &redo), Outcome::Rejected { .. }),
            "nothing to redo"
        );
    }

    #[test]
    fn replay_warms_undo_and_redo_stacks() {
        // The restart-safe undo history (the session-restore gap):
        // a fresh actor replaying the log holds the SAME stacks a
        // live run holds — undo across a restart works.
        let dir = std::env::temp_dir().join(format!("bl-replay-stacks-{}", OpId::new_v4()));
        let (mut a, session, enc, token) = seed_actor(&dir);
        let mv = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::MoveToken { token, to: (4, 2) },
        };
        a.handle(session, &mv);
        let dmg = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::ApplySheetDelta {
                token,
                delta: SheetDelta::AdjustHp {
                    amount: -3,
                    temp: 0,
                },
            },
        };
        a.handle(session, &dmg);
        let undo = ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::Undo {},
        };
        assert!(matches!(a.handle(session, &undo), Outcome::Applied { .. }));
        // Live stacks: one undoable group (the move) + one redo group.
        assert_eq!(a.undo_stack.len(), 1);
        assert_eq!(a.redo_stack.len(), 1);
        assert_eq!(a.undo_stack[0].target_op, mv.op_id);
        assert_eq!(a.redo_stack[0].target_op, dmg.op_id);

        // Fresh actor, same log: replay rebuilds both stacks.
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
        assert_eq!(
            a2.world.encounters[&enc].token(token).unwrap().pos,
            a.world.encounters[&enc].token(token).unwrap().pos,
            "world state matches"
        );
        assert_eq!(
            a2.undo_stack, a.undo_stack,
            "the undo stack survived the restart"
        );
        assert_eq!(
            a2.redo_stack, a.redo_stack,
            "the redo stack survived the restart"
        );
        // And it is USABLE: undo on the replayed actor reverts the move.
        let s2 = blackletter_protocol::ids::SessionId::new_v4();
        assert!(matches!(a2.handle(s2, &undo), Outcome::Applied { .. }));
        assert_eq!(
            a2.world.encounters[&enc].token(token).unwrap().pos,
            blackletter_table::grid::Pos(0, 0),
            "undo works across a restart"
        );
        std::fs::remove_dir_all(&dir).ok();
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
                hp_current: 30,
                hp_max: 30,
                temp_hp: 0,
                decoy_hp: None,
                slots: vec![],
                conditions: vec![],
                concentrating: true,
                exhaustion: 0,
                death_saves: (0, 0),
                light: None,
                combat_revision: 0,
                sheet: None,
            };
            let id = t.id;
            a.world.encounters.entry(enc).or_default().tokens.push(t);
            id
        };
        let session = blackletter_protocol::ids::SessionId::new_v4();
        let zone = blackletter_protocol::ids::ZoneId::new_v4();
        a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "spike-growth".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Circle {
                        center: (2, 2),
                        radius_ft: 20,
                    },
                    caster: Some(caster),
                },
            },
        );
        // The link exists and binds the zone.
        {
            let e = &a.world.encounters[&enc];
            assert_eq!(e.links.len(), 1);
            let z = e.zone(zone).unwrap();
            assert!(z.link.is_some(), "the zone hangs on the caster's anchor");
        }
        // Damage 18 -> DC max(10, 9) = 10 (2014 PHB: DC 10 or half
        // the damage taken, whichever is higher).
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token: caster,
                    delta: blackletter_protocol::deltas::SheetDelta::AdjustHp {
                        amount: -18,
                        temp: 0,
                    },
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        assert!(
            bodies.contains(&MessageBody::ConcentrationPrompt { caster, dc: 10 }),
            "{bodies:?}"
        );
        // Heavy damage 30 -> DC 15.
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token: caster,
                    delta: blackletter_protocol::deltas::SheetDelta::AdjustHp {
                        amount: -30,
                        temp: 0,
                    },
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        assert!(
            bodies.contains(&MessageBody::ConcentrationPrompt { caster, dc: 15 }),
            "{bodies:?}"
        );
        // One-key teardown (the DM's `y` after a failed save): the
        // delta breaks concentration AND cascades the zones.
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token: caster,
                    delta: blackletter_protocol::deltas::SheetDelta::BreakConcentration,
                },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        assert!(
            bodies.contains(&MessageBody::ConcentrationBroken {
                caster,
                zones: vec![zone]
            }),
            "{bodies:?}"
        );
        {
            let e = &a.world.encounters[&enc];
            assert!(
                e.links.is_empty() && e.zones.is_empty(),
                "one cascade tears it all down"
            );
            assert!(!e.token(caster).unwrap().concentrating);
        }
        // Replay: fresh actor, same log -> still torn down.
        let conn = wal::open(&dir.join("events.db")).unwrap();
        let mut a2 = TableActor::new(conn, 8);
        a2.corpus = CorpusHandle::load(
            &corpus_dir,
            blackletter_types::database::reference::Edition::Y2014,
        )
        .unwrap();
        a2.world
            .encounters
            .entry(enc)
            .or_default()
            .tokens
            .push(Token {
                id: caster,
                encounter: enc,
                label: "Druid".into(),
                pos: blackletter_table::grid::Pos(0, 0),
                faction: blackletter_table::state::Faction::Party,
                hp_current: 30,
                hp_max: 30,
                temp_hp: 0,
                decoy_hp: None,
                slots: vec![],
                conditions: vec![],
                concentrating: true,
                exhaustion: 0,
                death_saves: (0, 0),
                light: None,
                combat_revision: 0,
                sheet: None,
            });
        a2.replay().unwrap();
        let e = &a2.world.encounters[&enc];
        assert!(
            e.zones.is_empty() && e.links.is_empty(),
            "replay lands the torn-down state"
        );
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
                hp_current: 30,
                hp_max: 30,
                temp_hp: 0,
                decoy_hp: None,
                slots: vec![],
                conditions: vec![],
                concentrating: true,
                exhaustion: 0,
                death_saves: (0, 0),
                light: None,
                combat_revision: 0,
                sheet: None,
            };
            let id = t.id;
            a.world.encounters.entry(enc).or_default().tokens.push(t);
            id
        };
        let out = a.handle(
            blackletter_protocol::ids::SessionId::new_v4(),
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::ApplySheetDelta {
                    token: tok,
                    delta: blackletter_protocol::deltas::SheetDelta::AdjustHp {
                        amount: -12,
                        temp: 0,
                    },
                },
            },
        );
        match out {
            Outcome::Applied { bodies, .. } => {
                // The ack + the HpDelta resync body (the effective
                // -12 change): NO ConcentrationPrompt — a
                // concentrating caster with no bound link has no
                // teardown to warn about.
                assert!(
                    !bodies
                        .iter()
                        .any(|b| matches!(b, MessageBody::ConcentrationPrompt { .. })),
                    "{bodies:?}"
                );
                assert!(
                    bodies
                        .iter()
                        .any(|b| matches!(b, MessageBody::HpDelta { delta: -12, .. })),
                    "the effective delta rides: {bodies:?}"
                );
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
        a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "spike-growth".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Circle {
                        center: (0, 0),
                        radius_ft: 20,
                    },
                    caster: None,
                },
            },
        );
        // 100-round cap ("Up to 10 minutes"): 99 ticks leave 1, the
        // 100th expires it.
        for i in 0..99 {
            let out = a.handle(
                session,
                &ClientCommand {
                    op_id: OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: CommandPayload::EncounterTurn { encounter: enc },
                },
            );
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
        let out = a.handle(
            session,
            &ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::EncounterTurn { encounter: enc },
            },
        );
        let bodies = match out {
            Outcome::Applied { bodies, .. } => bodies,
            o => panic!("{o:?}"),
        };
        let real_enc = a.world.encounters[&enc].id;
        assert_eq!(
            bodies[1],
            MessageBody::RoundAdvanced {
                encounter: real_enc,
                round: 100,
                expired: vec![zone]
            }
        );
        assert!(
            a.world.encounters[&enc].zone(zone).is_none(),
            "expiry tears the zone down"
        );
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
                tx_id: None,
                payload: CommandPayload::PlaceZone {
                    encounter: enc,
                    zone,
                    spell_index: "murder-holes".into(),
                    shape: blackletter_protocol::commands::ZoneShape::Rect {
                        min: (0, 0),
                        max: (2, 2),
                    },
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
