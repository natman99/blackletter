//! The two feed points: server truth (`record`) and pending intent
//! (`TableLog::pending`), plus the bounded entry buffer.

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;

use blackletter_protocol::ids::{OpId, TokenId};
use blackletter_protocol::messages::MessageBody;

use crate::session::SessionOut;

use super::actions::LogInlineAction;
use super::entry::{LogEntry, LogKind, LogSegment};

/// Bounded: the panel is a rolling window, not an archive (the WAL
/// is the archive). 200 rows is generous for one table session.
const LOG_CAP: usize = 200;

#[derive(Resource, Default)]
pub struct TableLog {
    pub entries: Vec<LogEntry>,
    /// Bookmarked WAL seqs (plan §4b-2): a star marks every entry
    /// sharing the seq (a command's entries share its WAL seq).
    /// Client-side view state — the WAL row (StarEntry) is the
    /// record; replay of the log re-stars.
    pub starred: std::collections::HashSet<u64>,
    next_id: u64,
    /// The round the newest entry landed in (fed by RoundAdvanced;
    /// stamped onto every entry recorded after).
    pub round: Option<u32>,
}

impl TableLog {
    pub(super) fn push(&mut self, mut e: LogEntry) {
        self.next_id += 1;
        e.id = self.next_id;
        self.entries.push(e);
        if self.entries.len() > LOG_CAP {
            self.entries.remove(0);
        }
    }

    /// Register a client-side intent (reaction sends): the row shows
    /// immediately, dim, and confirms when the actor acks the op.
    pub fn pending(
        &mut self,
        kind: LogKind,
        actor: Option<LogSegment>,
        segments: Vec<LogSegment>,
        op_id: OpId,
        target_op: Option<OpId>,
    ) {
        self.push(LogEntry {
            id: 0,
            seq: u64::MAX,
            at: now_epoch(),
            kind,
            round: self.round,
            actor,
            segments,
            op_id: Some(op_id),
            tx_id: None,
            target_op,
            undone: false,
            actions: Vec::new(),
            action_taken: None,
        });
    }

    /// Strike the entries an `Undone` reverted: the ack's target
    /// plus every op of a merged tx group (an AoE turn's N commands
    /// all go stale together).
    fn mark_undone(&mut self, ops: &[OpId]) {
        for op in ops {
            if let Some(e) = self.entries.iter_mut().rev().find(|e| e.op_id == Some(*op)) {
                e.undone = true;
            }
        }
    }

    /// Un-strike (a redo re-lives the same ops).
    fn mark_redone(&mut self, ops: &[OpId]) {
        for op in ops {
            if let Some(e) = self.entries.iter_mut().rev().find(|e| e.op_id == Some(*op)) {
                e.undone = false;
            }
        }
    }

    /// The newest `n` roll entries (the reaction window: only the
    /// last few rolls are reactable).
    #[must_use]
    pub fn recent_roll_ops(&self, n: usize) -> Vec<OpId> {
        self.entries
            .iter()
            .rev()
            .filter(|e| e.kind == LogKind::Roll && !e.undone)
            .filter_map(|e| e.target_op)
            .take(n)
            .collect()
    }

    /// Find the newest roll entry for a card (`spec_op`). The
    /// reroll reuses the target's spec_op, so a reacted roll has
    /// two entries — the newest is the current truth.
    #[must_use]
    pub fn roll_entry_for(&self, spec_op: OpId) -> Option<&LogEntry> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.kind == LogKind::Roll && e.target_op == Some(spec_op))
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Fold one drained outcome into the log. Called from the mirror
/// applier (the single drain site). Name/label lookups arrive as
/// snapshots built before the loop — the applier's own queries are
/// mutable, so borrowing them inside would fight the borrow checker.
pub fn record(
    log: &mut TableLog,
    out: &SessionOut,
    names: &[(TokenId, String)],
    zone_labels: &[(blackletter_protocol::ids::ZoneId, String)],
) {
    let actor = |id: TokenId| -> Option<LogSegment> {
        names
            .iter()
            .find(|(t, _)| *t == id)
            .map(|(_, l)| LogSegment::token(id, l))
    };
    // Confirm any pending intent this outcome acks, and remember
    // the ack's op: body-derived entries (moves, damage, zones)
    // ride the SAME command, so they carry its op_id — the undo
    // strike's linkage. (Without this, only pending entries —
    // rolls — could ever be struck.)
    let mut ack_op: Option<OpId> = None;
    let mut ack_tx: Option<blackletter_protocol::ids::TxId> = None;
    for body in &out.bodies {
        if let MessageBody::Applied { op_id, tx_id, .. } = body {
            ack_tx = *tx_id;
            if let Some(e) = log
                .entries
                .iter_mut()
                .rev()
                .find(|e| e.op_id == Some(*op_id))
                && e.seq == u64::MAX
            {
                e.seq = out.seq;
            }
            ack_op = Some(*op_id);
        }
    }
    // A restore outcome carries resync bodies (TokenMoved /
    // ZonePlaced / ZoneEnded diffs describing the revert) alongside
    // the Undone/Redone body. Those resync bodies are state
    // plumbing, not new table actions — recording them would double
    // the ledger (a "moved" entry for every undone move). The Undo
    // entry is the event; the resync bodies are skipped.
    let restore = out
        .bodies
        .iter()
        .any(|b| matches!(b, MessageBody::Undone { .. } | MessageBody::Redone { .. }));
    // The round rides a local Copy: the entry closure would
    // otherwise borrow log while arms mutate it. Written back after
    // the loop (RoundAdvanced updates it mid-loop).
    let mut round = log.round;
    for body in &out.bodies {
        // A round tick updates the stamp BEFORE the entry closure is
        // built, so the round header carries its own round.
        if let MessageBody::RoundAdvanced { round: r, .. } = body {
            round = Some(*r);
        }
        // The inner `let round = round` + move forces a by-value
        // capture of the Copy local, so the RoundAdvanced arm can
        // update it mid-loop without fighting the closure's borrow.
        let entry = {
            let round = round;
            move |kind, actor: Option<LogSegment>, segs: Vec<LogSegment>| LogEntry {
                id: 0,
                seq: out.seq,
                at: now_epoch(),
                kind,
                round,
                actor,
                segments: segs,
                op_id: ack_op,
                tx_id: ack_tx,
                target_op: None,
                undone: false,
                actions: Vec::new(),
                action_taken: None,
            }
        };
        if restore
            && matches!(
                body,
                MessageBody::TokenMoved { .. }
                    | MessageBody::ZonePlaced { .. }
                    | MessageBody::ZoneEnded { .. }
            )
        {
            continue;
        }
        match body {
            MessageBody::TokenMoved { token, from, to } => {
                log.push(entry(
                    LogKind::Move,
                    actor(*token),
                    vec![
                        LogSegment::text("moved "),
                        LogSegment::Coord {
                            x: from.0,
                            y: from.1,
                        },
                        LogSegment::text(" \u{2192} "),
                        LogSegment::Coord { x: to.0, y: to.1 },
                    ],
                ));
            }
            MessageBody::HpDelta { token, delta, .. } => {
                // The ledger's damage/heal line: the effective
                // change (temp absorption already folded in by the
                // actor), as a signed Delta span.
                log.push(entry(
                    if *delta < 0 {
                        LogKind::Damage
                    } else {
                        LogKind::Heal
                    },
                    actor(*token),
                    vec![LogSegment::Delta {
                        amount: *delta,
                        unit: "HP",
                    }],
                ));
            }
            MessageBody::DecoySet { token, decoy } => {
                let what = match decoy {
                    Some((c, m)) => format!("decoy set {c}/{m}"),
                    None => "decoy cleared".into(),
                };
                log.push(entry(
                    LogKind::Decoy,
                    actor(*token),
                    vec![LogSegment::text(what)],
                ));
            }
            MessageBody::TokenLight { token, radii_ft } => {
                let what = match radii_ft {
                    Some((b, d)) => format!("light {b} ft / {d} ft"),
                    None => "light extinguished".into(),
                };
                log.push(entry(
                    LogKind::Light,
                    actor(*token),
                    vec![LogSegment::text(what)],
                ));
            }
            MessageBody::Pinged { cell } => {
                log.push(entry(
                    LogKind::Ping,
                    None,
                    vec![LogSegment::text(format!("pinged ({}, {})", cell.0, cell.1))],
                ));
            }
            MessageBody::ZonePlaced { zone, label, .. } => {
                let _ = zone;
                log.push(entry(
                    LogKind::Zone,
                    None,
                    vec![
                        LogSegment::text("zone placed: "),
                        LogSegment::spell(label, label),
                    ],
                ));
            }
            MessageBody::ZoneEnded { zone } => {
                let label = zone_labels
                    .iter()
                    .find(|(z, _)| *z == *zone)
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| "zone".into());
                log.push(entry(
                    LogKind::Zone,
                    None,
                    vec![
                        LogSegment::text("zone ended: "),
                        LogSegment::spell(&label, &label),
                    ],
                ));
            }
            MessageBody::ZoneLinked { zone, caster } => {
                // The tether (drag a zone badge onto a token): names
                // both sides so the ledger reads as a rule event, not
                // a UI action. `None` caster = the tether was cut.
                let zlabel = zone_labels
                    .iter()
                    .find(|(z, _)| *z == *zone)
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| "zone".into());
                let who = caster
                    .and_then(|c| names.iter().find(|(t, _)| *t == c).map(|(_, l)| l.clone()));
                let text = match who {
                    Some(w) => format!("{zlabel} tethered to {w} (concentration)"),
                    None => format!("{zlabel} tether cut"),
                };
                log.push(entry(
                    LogKind::Zone,
                    caster.and_then(actor),
                    vec![LogSegment::text(text)],
                ));
            }
            MessageBody::ConcentrationSet { .. } => {
                // Not its own row: the flag is a consequence, and the
                // tether/broken rows already carry the story. The
                // rail's status pill is the surface for this one.
            }
            MessageBody::ConcentrationPrompt { caster, dc } => {
                let mut e = entry(
                    LogKind::Conc,
                    actor(*caster),
                    vec![LogSegment::text(format!("concentration DC {dc}"))],
                );
                // The prompt is an actionable entry (plan §3b-3):
                // the ledger row carries the same choices the `y`
                // key and the banner offer.
                e.actions = vec![LogInlineAction::Break, LogInlineAction::MadeSave];
                log.push(e);
            }
            MessageBody::ConcentrationBroken { caster, zones } => {
                // The prompt resolved by breaking: stamp any open
                // prompt entry for this caster (the checkmark, not
                // another button set).
                if let Some(e) = log.entries.iter_mut().rev().find(|e| {
                    e.kind == LogKind::Conc
                        && e.action_taken.is_none()
                        && !e.actions.is_empty()
                        && e.actor.as_ref().is_some_and(|a| {
                            matches!(a, LogSegment::Entity { id, .. } if id == &caster.to_string())
                        })
                }) {
                    e.action_taken = Some((LogInlineAction::Break, None));
                }
                log.push(entry(
                    LogKind::Conc,
                    actor(*caster),
                    vec![LogSegment::text(format!(
                        "concentration broken ({} zone(s) down)",
                        zones.len()
                    ))],
                ));
            }
            MessageBody::RoundAdvanced {
                round: r, expired, ..
            } => {
                log.push(entry(
                    LogKind::Round,
                    None,
                    vec![LogSegment::text(format!(
                        "round {r}{}",
                        if expired.is_empty() {
                            String::new()
                        } else {
                            format!(" \u{b7} {} expired", expired.len())
                        }
                    ))],
                ));
            }
            MessageBody::Roll(card) => {
                // The roll line: what, the total, crit marks.
                // `target_op` carries the card's spec_op so reaction
                // rows can scroll/highlight to it (and roll rows are
                // the reaction entry point).
                let total = card
                    .total
                    .map(|t| t.to_string())
                    .unwrap_or_else(|| "\u{2014}".into());
                let marks = match (card.crit, card.fumble) {
                    (true, _) => " \u{2717}!",
                    (false, true) => " !",
                    _ => "",
                };
                log.push(LogEntry {
                    id: 0,
                    seq: out.seq,
                    at: now_epoch(),
                    kind: LogKind::Roll,
                    round,
                    actor: actor(card.spec.token),
                    segments: vec![LogSegment::text(format!(
                        "{} = {}{}",
                        card.spec.label, total, marks
                    ))],
                    op_id: Some(card.spec_op),
                    tx_id: None,
                    target_op: Some(card.spec_op),
                    undone: false,
                    actions: Vec::new(),
                    action_taken: None,
                });
            }
            MessageBody::Undone {
                target_op,
                target_ops,
                tokens,
                ..
            } => {
                // Strike every entry the restore reverted (a merged
                // tx group names all its ops; pre-tx rows carry only
                // target_op).
                if target_ops.is_empty() {
                    log.mark_undone(std::slice::from_ref(target_op));
                } else {
                    log.mark_undone(target_ops);
                }
                let who = tokens.first().and_then(|t| actor(*t));
                log.push(entry(LogKind::Undo, who, vec![LogSegment::text("undone")]));
            }
            MessageBody::Redone {
                target_op,
                target_ops,
                tokens,
                ..
            } => {
                // The redo re-lives the entries: un-strike them.
                if target_ops.is_empty() {
                    log.mark_redone(std::slice::from_ref(target_op));
                } else {
                    log.mark_redone(target_ops);
                }
                let who = tokens.first().and_then(|t| actor(*t));
                log.push(entry(LogKind::Undo, who, vec![LogSegment::text("redone")]));
            }
            MessageBody::Starred { seq } => {
                // A bookmark (plan §4b-2): mark every entry with
                // this WAL seq (a command's entries share its seq).
                log.starred.insert(*seq);
            }
            MessageBody::Rejected { kind, reason, .. } => {
                log.push(entry(
                    LogKind::Rejected,
                    None,
                    vec![LogSegment::text(format!("rejected ({kind:?}): {reason}"))],
                ));
            }
            // Ack + projection plumbing: not table actions. Applied
            // confirms an op (the pending-confirm pass above already
            // consumed it); Welcome/TokenHp/TokenSlots are viewer
            // state, not events. Skipping them explicitly matters:
            // the catch-all below would otherwise record a phantom
            // "Other" row for every single action.
            MessageBody::Applied { .. }
            | MessageBody::Welcome(_)
            | MessageBody::TokenHp { .. }
            | MessageBody::TokenSlots { .. } => {}
            // Anything else (Chat, TokenPlaced/Removed once they
            // ride, future bodies): fold into an Other entry so
            // nothing the actor sends is silently dropped.
            other => log.push(LogEntry {
                id: 0,
                seq: out.seq,
                at: now_epoch(),
                kind: LogKind::Other,
                round,
                actor: None,
                segments: vec![LogSegment::text(format!("{other:?}"))],
                op_id: None,
                tx_id: None,
                target_op: None,
                undone: false,
                actions: Vec::new(),
                action_taken: None,
            }),
        }
    }
    log.round = round;
}

// ---------------------------------------------------------------------------
// UI: the panel
