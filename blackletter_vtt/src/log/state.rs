//! Panel state resources: visibility, highlight/jump, hover, and
//! the tier/token filter.

use bevy::prelude::*;

use blackletter_protocol::ids::TokenId;

use super::entry::EntityKind;

/// Panel visibility (`j` toggles; the tray chip mirrors the state).
#[derive(Resource, Default, Clone, Copy)]
pub struct LogOpen(pub bool);

/// Which entry is highlighted (a reaction row was clicked: scroll
/// to and light up the roll it answered).
#[derive(Resource, Default)]
pub struct LogHighlight(pub Option<u64>);

/// A jump request: the entry to scroll into view. Consumed by
/// `sync_log_panel` AFTER the rebuild — the old row entities are
/// gone by then, so triggering `ScrollIntoView` from the click
/// handler (the first cut) raced the rebuild and scrolled to a
/// despawned entity (the "scrolls to the wrong entry" bug).
#[derive(Resource, Default)]
pub struct LogJump(pub Option<u64>);

/// The hovered row (reticle + tooltip target).
/// anchored absolute node escapes the clip).
#[derive(Resource, Default, Clone, PartialEq, Debug)]
pub struct LogHover {
    pub target: Option<(EntityKind, String)>,
    pub at: Vec2,
}

/// WAL keeps everything; the panel just shows less.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LogTier {
    #[default]
    All,
    /// Combat events: damage/heal, zones, rounds, concentration,
    /// reactions (the exchange of force, not the paperwork).
    Combat,
    /// Rolls only (the dice window).
    Rolls,
    /// Cockpit events: decoys, light, pings, rejections, undos —
    /// the DM's own machinery.
    Dm,
}

/// The panel's filter state: a tier plus an optional selected-token
/// narrowing (the plan's filter-by-selected-token: entries whose
/// actor is the selected token, or which name it in a segment).
#[derive(Resource, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct LogFilter {
    pub tier: LogTier,
    pub token: Option<TokenId>,
}
