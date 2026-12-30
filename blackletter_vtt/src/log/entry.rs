//! Entry model: kinds, segments, and the entry record.

use bevy::prelude::*;

use blackletter_protocol::ids::{OpId, TokenId};

use super::actions::LogInlineAction;

/// What kind of interaction an entry records. Drives the row's
/// accent and (later) which entries an undo/redo walk may step over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogKind {
    Move,
    Damage,
    Heal,
    Zone,
    Round,
    Reaction,
    Roll,
    Decoy,
    Light,
    Ping,
    Undo,
    Conc,
    Rejected,
    Other,
}

/// The kind of a named entity inside a log segment. The click
/// router dispatches on this; icons (later) key off it too.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(
    dead_code,
    reason = "Creature/Item are reserved for the item + creature click pass"
)]
pub enum EntityKind {
    Token,
    Spell,
    /// Reserved for the item/creature pass: corpus monster rows and
    /// inventory items land here.
    Creature,
    Item,
}

/// One renderable piece of an entry's text. `Entity` segments are
/// clickable (and later icon-bearing); `Text` is prose. `Coord` and
/// `Delta` are the ledger's structured spans (plan §2): coordinates
/// render mono and (later) click to ping the cell; deltas render
/// signed and tone-colored so damage/heal read at a glance.
#[derive(Clone, Debug)]
pub enum LogSegment {
    Text(String),
    Entity {
        kind: EntityKind,
        /// Token id or corpus slug — whatever the kind names.
        id: String,
        label: String,
    },
    Coord {
        x: i32,
        y: i32,
    },
    Delta {
        amount: i32,
        /// "HP" today; temp/heal share the span (tone carries the
        /// sign's meaning, unit carries the resource).
        unit: &'static str,
    },
}

impl LogSegment {
    #[must_use]
    pub fn text(s: impl Into<String>) -> Self {
        LogSegment::Text(s.into())
    }
    #[must_use]
    pub fn token(id: TokenId, label: &str) -> Self {
        LogSegment::Entity {
            kind: EntityKind::Token,
            id: id.to_string(),
            label: label.to_string(),
        }
    }
    #[must_use]
    pub fn spell(slug: &str, label: &str) -> Self {
        LogSegment::Entity {
            kind: EntityKind::Spell,
            id: slug.to_string(),
            label: label.to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    /// Stable id (row identity for click/highlight; not the WAL seq).
    pub id: u64,
    /// WAL seq once confirmed; `u64::MAX` while pending.
    pub seq: u64,
    /// Wall-clock seconds since the epoch at record time (the log
    /// is a table record — real time, not the app's frame clock).
    pub at: u64,
    pub kind: LogKind,
    /// The combat round this entry happened in (`None` before the
    /// first `EncounterTurn`, and for out-of-combat entries). The
    /// ledger's round headers group by this.
    pub round: Option<u32>,
    /// Who acted, as an entity segment (`None` for table-level
    /// entries: rounds, rejections, pings).
    pub actor: Option<LogSegment>,
    pub segments: Vec<LogSegment>,
    /// The command that produced this entry (undo/redo correlation).
    pub op_id: Option<OpId>,
    /// The transaction group this entry belongs to (the plan's
    /// parent_seq, client-side): N entries sharing a tx render as
    /// one group (the continuation marker on all but the first).
    pub tx_id: Option<blackletter_protocol::ids::TxId>,
    /// For reactions: the roll card (`spec_op`) being reacted to —
    /// the click-to-scroll linkage target. For rolls: the card's
    /// own spec_op (the reaction targeting key).
    pub target_op: Option<OpId>,
    /// Struck by an `Undo`.
    pub undone: bool,
    /// Inline actions this entry offers (plan §3b-3): concentration
    /// prompts carry Break/MadeSave; entries that offer nothing
    /// leave this empty.
    pub actions: Vec<LogInlineAction>,
    /// The action the DM took, with the command op it sent (None for
    /// MadeSave, which sends nothing). A taken action renders as a
    /// muted checkmark instead of the buttons.
    pub action_taken: Option<(LogInlineAction, Option<OpId>)>,
}
