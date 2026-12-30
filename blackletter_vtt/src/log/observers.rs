//! Click observers for the ledger's interactive parts (star, tier
//! pills) and the components they route by; the filter predicate.

use bevy::prelude::*;

use blackletter_protocol::ids::TokenId;

use blackletter_protocol::ids::OpId;

use super::actions::LogInlineAction;
use super::entry::{EntityKind, LogEntry, LogKind, LogSegment};
use super::record::TableLog;
use super::state::{LogFilter, LogJump, LogTier};

/// A row's star button: send the `StarEntry` WAL command (plan
/// §4b-2) and mark the seq locally so the star lands on the click,
/// not the round-trip (the `Starred` body re-confirms idempotently).
pub fn on_log_star(
    ev: On<bevy::ui_widgets::Activate>,
    stars: Query<&LogStar>,
    mut table_log: ResMut<TableLog>,
    session: Res<crate::session::LocalSession>,
) {
    let Ok(star) = stars.get(ev.entity) else {
        return;
    };
    let seq = star.seq;
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        blackletter_protocol::commands::ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: blackletter_protocol::commands::CommandPayload::StarEntry { seq },
        },
    ));
    table_log.starred.insert(seq);
}

/// Pill clicks: tier pills switch the tier; the TOK pill toggles the
/// selected-token narrowing (on while it matches the current
/// selection, off otherwise).
pub fn on_log_pill(
    ev: On<bevy::ui_widgets::Activate>,
    pills: Query<&LogPill>,
    tok_pill: Query<&LogTokenPill>,
    selection: Res<crate::input::Selection>,
    mut filter: ResMut<LogFilter>,
) {
    if let Ok(p) = pills.get(ev.entity) {
        filter.tier = p.0;
        return;
    }
    if tok_pill.get(ev.entity).is_ok() {
        filter.token = match (filter.token, selection.token) {
            (Some(cur), Some(sel)) if cur == sel => None,
            (_, Some(sel)) => Some(sel),
            _ => None,
        };
    }
}

/// An inline-action button inside a row: which entry it acts on,
/// which action, and the caster the command targets (baked at spawn
/// from the entry's actor segment, so the click handler needs no
/// lookup).
#[derive(Component)]
pub struct LogAction {
    pub entry: u64,
    pub action: LogInlineAction,
    pub caster: TokenId,
}

/// A clickable named-entity segment inside a row (the entity-click
/// substrate: click a token name to select it, a spell name to
/// inspect it — the router dispatches on kind).
#[derive(Component)]
pub struct LogEntityRef {
    pub kind: EntityKind,
    pub id: String,
    /// The row this segment sits in (reserved: the spell/creature
    /// inspector pass will want the source entry).
    #[allow(dead_code, reason = "reserved for the entity-inspector pass")]
    pub entry: u64,
}

/// A log row; carries the entry id (click/highlight routing) and,
/// for roll rows, the card's spec_op (reaction targeting).
#[derive(Component)]
pub struct LogRow {
    pub entry: u64,
    pub roll_op: Option<OpId>,
}

/// Does an entry pass the filter? Tier first (kind), then the token
/// narrowing (actor or any entity segment naming the token).
#[must_use]
pub fn entry_passes(e: &LogEntry, tier: LogTier, token: Option<TokenId>) -> bool {
    let tier_ok = match tier {
        LogTier::All => true,
        LogTier::Combat => matches!(
            e.kind,
            LogKind::Damage
                | LogKind::Heal
                | LogKind::Zone
                | LogKind::Round
                | LogKind::Conc
                | LogKind::Reaction
        ),
        LogTier::Rolls => e.kind == LogKind::Roll,
        LogTier::Dm => matches!(
            e.kind,
            LogKind::Decoy | LogKind::Light | LogKind::Ping | LogKind::Rejected | LogKind::Undo
        ),
    };
    if !tier_ok {
        return false;
    }
    if let Some(tok) = token {
        let id = tok.to_string();
        let named = e
            .actor
            .as_ref()
            .is_some_and(|a| matches!(a, LogSegment::Entity { id: aid, .. } if *aid == id))
            || e.segments
                .iter()
                .any(|s| matches!(s, LogSegment::Entity { id: sid, .. } if *sid == id));
        if !named {
            return false;
        }
    }
    true
}

/// A row's bookmark button (plan §4b-2): stars the entry's WAL seq.
#[derive(Component)]
pub struct LogStar {
    pub seq: u64,
}

/// A pill button in the header (tier switch or the token toggle).
#[derive(Component)]
pub struct LogPill(pub LogTier);

#[derive(Component)]
pub struct LogTokenPill;
