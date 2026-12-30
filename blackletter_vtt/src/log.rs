//! The table log (bottom-right panel): a running record of table
//! interactions — moves, zones, rounds, reactions, and every roll
//! card — as the actor confirms them.
//!
//! Two feed points, one truth:
//!
//! * **Server truth** (`record`): every drained `SessionOut` folds
//!   its viewer-resolved bodies into entries. The actor is the
//!   single writer, so a logged entry means the command applied —
//!   nothing is recorded optimistically from the click path.
//! * **Pending intent** (`pending`): the reaction send sites
//!   register their op_id + the roll they target, so the log keeps
//!   the reaction→roll linkage the wire bodies don't carry (the
//!   reroll card reuses the target's `spec_op`, and the reaction
//!   slug never crosses back). A pending row confirms on the
//!   matching `Applied { op_id }` body.
//!
//! Entries are *segment lists*, not flat strings: every named
//! entity (token, spell, later item/creature) is its own segment
//! with an id. That is the substrate for the entity-click system
//! (click a name to inspect it) and the future token-icon pass —
//! the renderer colors entity segments and routes their clicks by
//! kind, and an icon slot is just another segment kind.
//!
//! The entries are also the substrate for the undo/redo path: every
//! entry carries the `op_id` that caused it (and `Undone` strikes
//! the entry an undo reverted).

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;

use blackletter_protocol::ids::{OpId, TokenId};
use blackletter_protocol::messages::MessageBody;

use crate::session::SessionOut;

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

/// Bounded: the panel is a rolling window, not an archive (the WAL
/// is the archive). 200 rows is generous for one table session.
const LOG_CAP: usize = 200;

/// Owns the table log: the entry buffer, panel/filter/hover state,
/// and the log-row observers (pill, star, hover in/out, row click).
pub struct LogPlugin;

impl bevy::app::Plugin for LogPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.init_resource::<TableLog>()
            .init_resource::<LogOpen>()
            .init_resource::<LogHighlight>()
            .init_resource::<LogJump>()
            .init_resource::<LogFilter>()
            .init_resource::<LogHover>()
            .add_observer(on_log_row)
            .add_observer(on_log_pill)
            .add_observer(on_log_star)
            .add_observer(on_log_pointer_over)
            .add_observer(on_log_pointer_out);
    }
}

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
    fn push(&mut self, mut e: LogEntry) {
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
// ---------------------------------------------------------------------------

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

/// `j` (any mode): toggle the log panel.
pub fn log_key(
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<LogOpen>,
    mut commands: Commands,
    inspector: Res<crate::chrome::InspectorOpen>,
    mut panels: Query<&mut Node, With<crate::chrome::InspectorPanel>>,
) {
    if !keys.just_pressed(KeyCode::KeyJ) {
        return;
    }
    open.0 = !open.0;
    toggle_log_insets(&mut commands, open.0, *inspector, &mut panels);
}

/// Keep the two right-rail residents in step: while the inspector
/// is open, an open ledger claims LOG_DOCK_PX at the bottom of the
/// band and the inspector's bottom inset grows to match (and back
/// when the ledger closes or the inspector opens over it).
fn toggle_log_insets(
    commands: &mut Commands,
    log_open: bool,
    inspector: crate::chrome::InspectorOpen,
    panels: &mut Query<&mut Node, With<crate::chrome::InspectorPanel>>,
) {
    if !inspector.0 {
        return;
    }
    for mut node in panels.iter_mut() {
        node.bottom = Val::Px(if log_open {
            crate::chrome::TRAY_PX + LOG_DOCK_PX + 1.0
        } else {
            crate::chrome::TRAY_PX
        });
    }
    // The ledger rebuilds itself via sync_log_panel's change key;
    // the inspector only needs its inset.
    let _ = commands;
}

/// The collapsed-ledger toast strip (plan §2.6): two lines of the
/// newest entries where the dock used to be, so closing the panel
/// does not blind the DM to the table's last beats. Rebuilds only
/// when the newest entry changes.
#[allow(clippy::too_many_arguments)]
pub fn log_toast(
    open: Res<LogOpen>,
    log: Res<TableLog>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut last: Local<Option<u64>>,
    mut commands: Commands,
    toasts: Query<Entity, With<LogToast>>,
) {
    let newest = log.entries.last().map(|e| e.id).unwrap_or(0);
    if open.0 || *last == Some(newest) {
        return;
    }
    *last = Some(newest);
    for e in toasts.iter() {
        commands.entity(e).despawn();
    }
    if newest == 0 {
        return;
    }
    let p = &theme.palette;
    let lines: Vec<String> = log
        .entries
        .iter()
        .rev()
        .take(2)
        .map(|e| {
            let who = match &e.actor {
                Some(LogSegment::Entity { label, .. }) => label.clone(),
                _ => "-".into(),
            };
            let what: String = e
                .segments
                .iter()
                .map(|s| match s {
                    LogSegment::Text(t) => t.clone(),
                    LogSegment::Entity { label, .. } => label.clone(),
                    LogSegment::Coord { x, y } => format!("({x}, {y})"),
                    LogSegment::Delta { amount, unit } => format!("{amount} {unit}"),
                })
                .collect();
            format!("{who} \u{b7} {what}")
        })
        .collect();
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(crate::chrome::TRAY_PX + 6.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface_alt)),
            BorderColor::all(crate::chrome::col(p.border_strong)),
            LogToast,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();
    for line in lines {
        commands.entity(root).with_child((
            Text::new(line),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(10.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.text_dim)),
        ));
    }
}

/// The panel's rect in window px (bottom-right, above the tray),
/// for the geometric guards: the camera's wheel zoom and the
/// table's click handler both need to know the cursor belongs to
/// the log (the chrome band guard does not cover it — the panel
/// floats over the table interior).
#[must_use]
pub fn panel_rect(window: Vec2) -> (f32, f32, f32, f32) {
    const W: f32 = 300.0;
    const H: f32 = 240.0;
    let right = window.x - 12.0;
    let bottom = window.y - crate::chrome::TRAY_PX - 10.0;
    (right - W, bottom - H, right, bottom)
}

#[must_use]
pub fn cursor_in_panel(cursor: Vec2, window: Vec2) -> bool {
    let (x0, y0, x1, y1) = panel_rect(window);
    cursor.x >= x0 && cursor.x <= x1 && cursor.y >= y0 && cursor.y <= y1
}

#[derive(Component)]
pub struct LogPanel;

/// The docked ledger's height in the inspector band (plan §2.6:
/// the log joins the INSPECTOR_PX band under the inspector; the
/// hairline splitter is the log's top border — drag-to-resize is
/// Phase 4 polish, the fixed split ships first).
pub const LOG_DOCK_PX: f32 = 260.0;

/// The collapsed-ledger toast strip (plan §2.6: collapsed -> the
/// RollToast pattern): two lines of the newest entries, transient,
/// pinned above the tray on the right.
#[derive(Component)]
pub struct LogToast;

/// An inline action a ledger entry offers (plan §3b-3). The prompt
/// entry carries the actions it can take; committing one stamps the
/// entry (muted checkmark) and, for command-backed actions, records
/// the action's op_id.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(
    dead_code,
    reason = "Apply/Half/Reveal are reserved for the contested-check + hidden-zone passes"
)]
pub enum LogInlineAction {
    /// Apply full damage (reserved: needs the contested-check card
    /// flow, which the actor does not issue yet).
    Apply,
    /// Apply half damage on a successful save (reserved: same).
    Half,
    /// Reveal a hidden zone (reserved: the hidden-zone detection
    /// pass).
    Reveal,
    /// Break concentration — wire: `ApplySheetDelta { BreakConcentration }`.
    Break,
    /// The subject made the save: dismiss the prompt (no command;
    /// the prompt leaves the mirror's open set).
    MadeSave,
}

/// The button/checkmark label for an action (mono, terse — the
/// ledger's technical voice).
#[must_use]
pub fn action_label(a: LogInlineAction) -> &'static str {
    match a {
        LogInlineAction::Apply => "apply",
        LogInlineAction::Half => "half",
        LogInlineAction::Reveal => "reveal",
        LogInlineAction::Break => "break",
        LogInlineAction::MadeSave => "saved",
    }
}

/// A log row; carries the entry id (click/highlight routing) and,
/// for roll rows, the card's spec_op (reaction targeting).
#[derive(Component)]
pub struct LogRow {
    pub entry: u64,
    pub roll_op: Option<OpId>,
}

/// What the ledger's pointer is over (plan §3b-6): the hover
/// substrate for the reticle + tooltip. The position is the pointer
/// at hover-entry (the tooltip anchors there; popover.rs's Popover
/// needs a ChildOf anchor, which the scroll body clips — a pointer-
/// anchored absolute node escapes the clip).
#[derive(Resource, Default, Clone, PartialEq, Debug)]
pub struct LogHover {
    pub target: Option<(EntityKind, String)>,
    pub at: Vec2,
}

/// Hover entry on an entity segment: arm the reticle/tooltip.
pub fn on_log_pointer_over(
    ev: On<bevy::picking::events::PointerOver>,
    refs: Query<&LogEntityRef>,
    mut hover: ResMut<LogHover>,
) {
    let Ok(r) = refs.get(ev.entity) else { return };
    // Only Token and Spell spans hover-pop (creature/item are
    // reserved variants with no surfaces yet).
    if !matches!(r.kind, EntityKind::Token | EntityKind::Spell) {
        return;
    }
    let next = (r.kind, r.id.clone());
    if hover.target != Some(next.clone()) {
        hover.target = Some(next);
        hover.at = ev.pointer.position;
    }
}

/// Hover exit: clear only if this exact segment is still armed (the
/// entry for the next segment may already have re-armed it).
pub fn on_log_pointer_out(
    ev: On<bevy::picking::events::PointerOut>,
    refs: Query<&LogEntityRef>,
    mut hover: ResMut<LogHover>,
) {
    let Ok(r) = refs.get(ev.entity) else { return };
    if hover
        .target
        .as_ref()
        .is_some_and(|(k, id)| *k == r.kind && *id == r.id)
    {
        hover.target = None;
    }
}

/// The hover reticle: a static ring at the hovered token's cell
/// (the plan's cross-highlight, reusing the Ping's visual voice —
/// warning-colored, DM_LAYER only: hover is the DM's pointer).
#[derive(Component)]
pub struct LogReticle;

/// The hover tooltip (pointer-anchored; see LogHover).
#[derive(Component)]
pub struct LogTooltip;

/// The hover visuals' despawn query (clippy's type_complexity: the
/// Or-filter is the whole point, name it once).
type HoverVisualQuery<'w, 's> = Query<'w, 's, Entity, Or<(With<LogReticle>, With<LogTooltip>)>>;

/// Rebuild the reticle + tooltip when the hover target changes.
#[allow(clippy::too_many_arguments)]
pub fn log_hover_visuals(
    hover: Res<LogHover>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    windows: Query<&Window>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    corpus: Res<crate::rolls::CorpusRes>,
    mut last: Local<Option<(EntityKind, String)>>,
    mut commands: Commands,
    old: HoverVisualQuery,
) {
    if *last == hover.target {
        return;
    }
    *last = hover.target.clone();
    for e in old.iter() {
        commands.entity(e).despawn();
    }
    let Some((kind, id)) = hover.target.clone() else {
        return;
    };
    let p = &theme.palette;
    match kind {
        EntityKind::Token => {
            let Ok(id) = id.parse::<TokenId>() else {
                return;
            };
            let Some((view, t)) = tokens.iter().find(|(v, _)| v.id == id) else {
                return;
            };
            // Reticle: a warning-colored outline square one ring
            // larger than the cell, just above the token stack.
            let mut ring = crate::chrome::col(p.warning);
            ring.set_alpha(0.85);
            commands.spawn((
                Sprite::from_color(ring, Vec2::splat(crate::mirror::CELL_PX * 1.12)),
                Transform::from_translation(t.translation + Vec3::Z * 0.02),
                LogReticle,
                crate::app::DM_LAYER,
            ));
            // Status tooltip: the DM's own view of the token (the
            // mirror holds viewer-resolved values; this window is
            // the DM cockpit).
            let hp = match view.decoy_hp {
                Some((c, m)) => format!("{c}/{m} [decoy]"),
                None => format!("{}/{}", view.hp_current, view.hp_max),
            };
            let mut lines = vec![
                format!(
                    "{} \u{b7} {}",
                    view.label,
                    crate::mirror::faction_str(view.faction)
                ),
                format!("HP {hp}"),
            ];
            if !view.conditions.is_empty() {
                lines.push(view.conditions.join(", "));
            }
            if let Some((b, d)) = view.light {
                lines.push(format!("light {b}/{d} ft"));
            }
            spawn_tooltip(
                &mut commands,
                &fonts,
                p,
                cams,
                hover.at,
                windows.single().ok(),
                lines,
            );
        }
        EntityKind::Spell => {
            let bundle = corpus.0.get();
            let Some(sp) = bundle.corpus.spell(&id) else {
                return;
            };
            let head = format!(
                "{} \u{b7} {}{}",
                sp.name,
                if sp.level == 0 {
                    "cantrip".to_string()
                } else {
                    format!("level {}", sp.level)
                },
                if sp.concentration {
                    " \u{b7} concentration"
                } else {
                    ""
                },
            );
            let mut lines = vec![
                head,
                format!(
                    "{} \u{b7} {} \u{b7} {}",
                    sp.casting_time, sp.range, sp.duration
                ),
            ];
            if let Some(first) = sp.desc.first() {
                // Truncate: the popover is a summary, not the page.
                let cut: String = first.chars().take(220).collect();
                lines.push(
                    cut + if first.chars().count() > 220 {
                        "\u{2026}"
                    } else {
                        ""
                    },
                );
            }
            spawn_tooltip(
                &mut commands,
                &fonts,
                p,
                cams,
                hover.at,
                windows.single().ok(),
                lines,
            );
        }
        _ => {}
    }
}

fn spawn_tooltip(
    commands: &mut Commands,
    fonts: &crate::theme::UiFonts,
    p: &blackletter_theme::Palette,
    cams: Res<crate::chrome::TableCameras>,
    at: Vec2,
    window: Option<&Window>,
    lines: Vec<String>,
) {
    // Pointer-anchored, clamped inside the window (the ledger's
    // scroll body clips ChildOf-anchored popovers, so the tooltip
    // rides the window root instead; Bevy UI's Absolute bottom is
    // measured from the window's bottom edge).
    let (Some(win), width) = (window, 260.0f32) else {
        return;
    };
    let x = (at.x + 14.0).min(win.width() - width - 8.0).max(8.0);
    let bottom_from_top = at.y + 14.0; // tooltip top near the pointer
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(x),
                top: Val::Px(bottom_from_top),
                width: Val::Px(width),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(2.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface_alt)),
            BorderColor::all(crate::chrome::col(p.border_strong)),
            LogTooltip,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();
    for (i, line) in lines.iter().enumerate() {
        commands.entity(root).with_child((
            Text::new(line),
            TextFont {
                font: if i == 0 {
                    fonts.bold.clone()
                } else {
                    fonts.regular.clone()
                }
                .into(),
                font_size: FontSize::Px(if i == 0 { 11.0 } else { 10.0 }),
                ..default()
            },
            TextColor(crate::chrome::col(if i == 0 { p.text } else { p.text_dim })),
        ));
    }
}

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

/// The ledger's filter tier (plan §3b-4). Client-side only — the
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

/// A dimmer shade of a palette color (the continuation track).
fn dim(c: blackletter_theme::Rgb) -> blackletter_theme::Rgb {
    blackletter_theme::Rgb(c.0 / 2, c.1 / 2, c.2 / 2)
}

/// The panel's rebuild change key (clippy's type_complexity: name
/// the tuple once).
type PanelKey = (bool, bool, u64, u64, Option<u64>, usize, LogFilter);

/// Rebuild the panel when its content or visibility changes. The
/// change key is (open, entry count, newest id, newest seq,
/// highlight, the reaction window) — rows are static once built, so
/// a rebuild is the whole list (bounded at LOG_CAP; cheap).
#[allow(clippy::too_many_arguments)]
pub fn sync_log_panel(
    open: Res<LogOpen>,
    inspector: Res<crate::chrome::InspectorOpen>,
    log: Res<TableLog>,
    filter: Res<LogFilter>,
    highlight: Res<LogHighlight>,
    mut jump: ResMut<LogJump>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    selection: Res<crate::input::Selection>,
    mut last: Local<PanelKey>,
    mut commands: Commands,
    panels: Query<Entity, With<LogPanel>>,
) {
    let newest = log.entries.last().map(|e| e.id).unwrap_or(0);
    let newest_seq = log.entries.last().map(|e| e.seq).unwrap_or(0);
    let window = log.recent_roll_ops(5).len();
    let key = (
        open.0,
        inspector.0,
        newest,
        newest_seq,
        highlight.0,
        window,
        *filter,
    );
    if *last == key {
        return;
    }
    *last = key;
    for e in panels.iter() {
        // 0.20: despawn takes the subtree with the parent.
        commands.entity(e).despawn();
    }
    if !open.0 {
        return;
    }
    let p = &theme.palette;
    let reactable: Vec<OpId> = log.recent_roll_ops(5);

    // Docked (inspector open): the ledger joins the right rail,
    // full-width INSPECTOR_PX, pinned to the tray; the inspector
    // shrinks its bottom inset to match (toggle_inspector /
    // log_open_toggle keep the two in step). The top border IS the
    // hairline splitter. Floating (inspector closed): the old
    // bottom-right card.
    let docked = inspector.0;
    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: if docked { Val::ZERO } else { Val::Px(12.0) },
                bottom: Val::Px(crate::chrome::TRAY_PX),
                width: if docked {
                    Val::Px(crate::chrome::INSPECTOR_PX)
                } else {
                    Val::Px(300.0)
                },
                height: if docked {
                    Val::Px(LOG_DOCK_PX)
                } else {
                    Val::Px(240.0)
                },
                flex_direction: FlexDirection::Column,
                border: if docked {
                    UiRect::top(Val::Px(1.0))
                } else {
                    UiRect::all(Val::Px(1.0))
                },
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface)),
            BorderColor::all(crate::chrome::col(p.border_strong)),
            LogPanel,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();

    // Header: caps mono label + the filter pills + the hide hint.
    let header = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                column_gap: Val::Px(6.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            },
            ChildOf(panel),
        ))
        .id();
    commands.entity(header).with_child((
        Text::new("TABLE LOG"),
        TextFont {
            font: fonts.bold.clone().into(),
            font_size: FontSize::Px(11.0),
            ..default()
        },
        TextColor(crate::chrome::col(p.text_faint)),
    ));
    // The tier pills (plan §3b-4): the active one reads accent,
    // the rest faint. Clicking switches the tier (client-side only
    // — the WAL keeps everything).
    for tier in [LogTier::All, LogTier::Combat, LogTier::Rolls, LogTier::Dm] {
        let active = filter.tier == tier;
        commands.entity(header).with_child((
            Node {
                padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(if active {
                p.accent_dim
            } else {
                p.surface
            })),
            Text::new(match tier {
                LogTier::All => "ALL",
                LogTier::Combat => "CMB",
                LogTier::Rolls => "ROL",
                LogTier::Dm => "DM",
            }),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(9.0),
                ..default()
            },
            TextColor(crate::chrome::col(if active {
                p.accent
            } else {
                p.text_faint
            })),
            bevy::ui_widgets::Button,
            bevy::ui_widgets::ActivateOnPress,
            LogPill(tier),
        ));
    }
    // The selected-token pill: appears when a token is selected,
    // toggles the narrowing (the plan's filter-by-selected-token).
    if let Some(sel) = selection.token {
        let on = filter.token == Some(sel);
        commands.entity(header).with_child((
            Node {
                padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(if on {
                p.accent_dim
            } else {
                p.surface
            })),
            Text::new("TOK"),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(9.0),
                ..default()
            },
            TextColor(crate::chrome::col(if on { p.accent } else { p.text_faint })),
            bevy::ui_widgets::Button,
            bevy::ui_widgets::ActivateOnPress,
            LogTokenPill,
        ));
    }
    commands.entity(header).with_child((
        Node {
            // The hide hint rides the header's right edge.
            margin: UiRect::left(Val::Px(6.0)),
            ..default()
        },
        Text::new("[j] hide"),
        TextFont {
            font: fonts.regular.clone().into(),
            font_size: FontSize::Px(10.0),
            ..default()
        },
        TextColor(crate::chrome::col(p.text_faint)),
    ));

    // Scrollable body (0.20-native: Overflow::scroll_y + the
    // ScrollArea marker makes wheel/trackpad scrolling work;
    // ScrollIntoView scrolls rows into view).
    let body = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                overflow: Overflow::scroll_y(),
                padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                row_gap: Val::Px(2.0),
                ..default()
            },
            bevy::ui_widgets::ScrollArea,
            ChildOf(panel),
        ))
        .id();

    // entry id -> row entity, for the post-rebuild jump.
    let mut row_of: std::collections::HashMap<u64, Entity> = default();

    // Round headers (plan §2 "round headers"): a hairline mono label
    // where the entries cross into a new round. Entries before the
    // first EncounterTurn carry no round and get no header.
    let mut shown_round: Option<u32> = None;
    // The tx grouping (plan §2.2): entries after the first in a
    // tx group render indented under it, with a dimmer rubric track
    // — one turn's N commands read as one block without hiding any
    // of them (the WAL and the ledger keep every entry).
    let mut prev_tx: Option<blackletter_protocol::ids::TxId> = None;

    for e in &log.entries {
        // The filter narrows what the panel shows (the WAL and the
        // in-memory log keep everything).
        if !entry_passes(e, filter.tier, filter.token) {
            continue;
        }
        if let Some(r) = e.round
            && shown_round != Some(r)
        {
            shown_round = Some(r);
            commands
                .spawn((
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::Center,
                        ..default()
                    },
                    ChildOf(body),
                ))
                .with_child((
                    Text::new(format!("\u{2014} round {r} \u{2014}")),
                    TextFont {
                        font: fonts.regular.clone().into(),
                        font_size: FontSize::Px(9.0),
                        ..default()
                    },
                    TextColor(crate::chrome::col(p.text_faint)),
                ));
        }
        let cont = e.tx_id.is_some() && e.tx_id == prev_tx;
        prev_tx = e.tx_id;
        let pending = e.seq == u64::MAX;
        let is_roll = e.kind == LogKind::Roll;
        let reactable_row = is_roll && e.target_op.is_some_and(|op| reactable.contains(&op));
        let highlighted = highlight.0 == Some(e.id);
        let bg = if highlighted {
            p.accent_dim
        } else if is_roll {
            p.surface_alt
        } else {
            p.surface
        };
        let hh = (e.at / 3600) % 24;
        let mm = (e.at / 60) % 60;
        let ss = e.at % 60;
        let time = if cont {
            format!(" \u{2514} {hh:02}:{mm:02}")
        } else {
            format!("{hh:02}:{mm:02}:{ss:02}")
        };
        let react_hint = if reactable_row { " \u{b7} x" } else { "" };
        let strike = if e.undone { "\u{21a9} " } else { "" };

        // Segment children: prose in the entry's body color, entity
        // refs in accent (the clickable affordance) with their own
        // click component. The actor name is an entity segment too.
        let mut kids: Vec<LogSegment> = Vec::new();
        if let Some(LogSegment::Entity { id, label, kind }) = e.actor.clone() {
            kids.push(LogSegment::Entity { id, label, kind });
            kids.push(LogSegment::text(" \u{b7} "));
        } else {
            kids.push(LogSegment::text("- \u{b7} "));
        }
        kids.extend(e.segments.clone());

        // The 2px left rubrication bar (design-language §colors
        // vocabulary, not an ad-hoc set): danger = loss, arcane =
        // spellcasting/zones, accent = rolls/action, warning =
        // attention (rounds, concentration), text_faint = movement.
        // A child node, not a border — the gpui lesson the design
        // language records (no border_l_* helpers; same pattern in
        // Bevy: a thin child with a background).
        let rubric = match e.kind {
            LogKind::Damage => p.danger,
            LogKind::Heal => p.success,
            LogKind::Zone => p.arcane,
            LogKind::Roll | LogKind::Reaction => p.accent,
            LogKind::Round | LogKind::Conc => p.warning,
            LogKind::Undo | LogKind::Rejected => p.danger,
            LogKind::Move | LogKind::Ping => p.text_faint,
            LogKind::Decoy | LogKind::Light => p.info,
            LogKind::Other => p.border_strong,
        };
        let rubric = if cont { dim(rubric) } else { rubric };
        let mut row = commands.spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(0.0),
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(bg)),
            LogRow {
                entry: e.id,
                roll_op: if is_roll { e.target_op } else { None },
            },
            // Rows are buttons: roll rows open the reaction menu for
            // their card, reaction rows jump to the roll they
            // answered, others no-op (the entity segments inside
            // handle their own clicks).
            bevy::ui_widgets::Button,
            bevy::ui_widgets::ActivateOnPress,
        ));
        row.with_child((
            Node {
                width: Val::Px(2.0),
                // The row centers its children, so the bar must
                // opt into stretching: it reads as a track down the
                // ledger's edge, not a dash.
                align_self: AlignSelf::Stretch,
                ..default()
            },
            BackgroundColor(crate::chrome::col(rubric)),
        ));
        // The bookmark affordance (plan §4b-2): a star slot on the
        // row's left edge. Confirmed rows only — a pending entry has
        // no WAL seq to reference yet. The slot is always present
        // (dim when unset) so rows don't reflow as bookmarks land.
        if e.seq != u64::MAX {
            let starred = log.starred.contains(&e.seq);
            row.with_child((
                Node {
                    padding: UiRect::right(Val::Px(3.0)),
                    ..default()
                },
                Text::new(if starred { "\u{2605}" } else { "\u{2606}" }),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(10.0),
                    ..default()
                },
                TextColor(crate::chrome::col(if starred {
                    p.warning
                } else {
                    p.text_faint
                })),
                bevy::ui_widgets::Button,
                bevy::ui_widgets::ActivateOnPress,
                LogStar { seq: e.seq },
            ));
        }
        row.with_child((
            Text::new(time),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(10.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.text_faint)),
        ));
        for seg in kids {
            match seg {
                LogSegment::Text(t) => {
                    let color = if e.undone || pending {
                        p.text_faint
                    } else if e.kind == LogKind::Rejected {
                        p.danger
                    } else if is_roll {
                        p.text
                    } else {
                        p.text_dim
                    };
                    row.with_child((
                        Text::new(format!("{strike}{t}")),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(color)),
                    ));
                }
                LogSegment::Entity { kind, id, label } => {
                    row.with_child((
                        Text::new(label),
                        TextFont {
                            font: fonts.bold.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(p.accent)),
                        LogEntityRef {
                            kind,
                            id,
                            entry: e.id,
                        },
                    ));
                }
                LogSegment::Coord { x, y } => {
                    // Mono, like every technical surface (the
                    // design language's rule for numbers/coords).
                    row.with_child((
                        Text::new(format!("({x}, {y})")),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(p.text_dim)),
                    ));
                }
                LogSegment::Delta { amount, unit } => {
                    // Signed and tone-colored: damage reads red,
                    // heal green, at a glance (2px of semantics in
                    // a flat ledger).
                    let sign = if amount > 0 { "+" } else { "" };
                    let color = if amount < 0 { p.danger } else { p.success };
                    row.with_child((
                        Text::new(format!("{sign}{amount} {unit}")),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(color)),
                    ));
                }
            }
        }
        if !react_hint.is_empty() {
            row.with_child((
                Text::new(react_hint),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(crate::chrome::col(p.accent)),
            ));
        }
        // Inline actions (plan §3b-3): an open prompt entry offers
        // its choices as small buttons; a resolved one shows a muted
        // checkmark instead (the record of what was done).
        if let Some((taken, _)) = e.action_taken {
            row.with_child((
                Text::new(format!(" \u{2713} {}", action_label(taken))),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(10.0),
                    ..default()
                },
                TextColor(crate::chrome::col(p.text_faint)),
            ));
        } else if !e.actions.is_empty() {
            // The command target is the entry's actor (a prompt's
            // caster); baked into the button so the click handler
            // needs no lookup.
            let caster = e.actor.as_ref().and_then(|a| match a {
                LogSegment::Entity { id, .. } => id.parse::<TokenId>().ok(),
                _ => None,
            });
            if let Some(caster) = caster {
                for &a in &e.actions {
                    row.with_child((
                        Node {
                            padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                            margin: UiRect::left(Val::Px(6.0)),
                            ..default()
                        },
                        BackgroundColor(crate::chrome::col(p.surface_alt)),
                        Text::new(action_label(a)),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(p.warning)),
                        bevy::ui_widgets::Button,
                        bevy::ui_widgets::ActivateOnPress,
                        LogAction {
                            entry: e.id,
                            action: a,
                            caster,
                        },
                    ));
                }
            }
        }
        let row = row.id();
        commands.entity(body).add_child(row);
        row_of.insert(e.id, row);
    }

    // Post-rebuild jump: the click handler set LogJump; the fresh
    // row entity exists now, so ScrollIntoView lands on it.
    if let Some(entry_id) = jump.0.take()
        && let Some(&entity) = row_of.get(&entry_id)
    {
        commands.trigger(bevy::ui_widgets::ScrollIntoView { entity });
    }
}

/// Click routing, two tiers:
///
/// * an entity segment (accent text) routes by kind — token names
///   select the token, spell names are inert until the spell
///   inspector lands (the dynamic-text system's first hook);
/// * a row routes by kind — roll rows open the reaction menu
///   targeted at THAT card (only the last 5 rolls are reactable);
///   reaction rows request the jump to the roll they answered.
#[allow(clippy::too_many_arguments)]
pub fn on_log_row(
    ev: On<bevy::ui_widgets::Activate>,
    rows: Query<&LogRow>,
    refs: Query<&LogEntityRef>,
    actions: Query<&LogAction>,
    mut table_log: ResMut<TableLog>,
    mut highlight: ResMut<LogHighlight>,
    mut jump: ResMut<LogJump>,
    mut menu: ResMut<crate::rolls::ReactionMenu>,
    mut target: ResMut<crate::rolls::ReactionTarget>,
    mut selection: ResMut<crate::input::Selection>,
    mut mirror: ResMut<crate::mirror::ZoneMirror>,
    session: Res<crate::session::LocalSession>,
) {
    // Action buttons first: they sit inside a row, and the click
    // lands on the deepest picked entity (the button).
    if let Ok(a) = actions.get(ev.entity) {
        let (a, caster, entry_id) = (a.action, a.caster, a.entry);
        let op = match a {
            LogInlineAction::Break => {
                let op_id = OpId::new_v4();
                session.send(crate::session::SessionIn::Command(
                    session.dm_session,
                    blackletter_protocol::commands::ClientCommand {
                        op_id,
                        expected_build_revision: None,
                        expected_combat_revision: None,
                        tx_id: None,
                        payload: blackletter_protocol::commands::CommandPayload::ApplySheetDelta {
                            token: caster,
                            delta: blackletter_protocol::deltas::SheetDelta::BreakConcentration,
                        },
                    },
                ));
                // The prompt leaves the mirror's open set now (the
                // ConcentrationBroken body would remove it too, but
                // the banner should drop with the click, not the
                // round-trip).
                mirror.prompts.retain(|p| p.caster != caster);
                Some(op_id)
            }
            LogInlineAction::MadeSave => {
                // Dismiss only: no command, the save was made.
                mirror.prompts.retain(|p| p.caster != caster);
                None
            }
            // Reserved until their flows land (contested-check cards,
            // hidden-zone detection): the buttons are not rendered
            // for these today, so this arm is a guard.
            LogInlineAction::Apply | LogInlineAction::Half | LogInlineAction::Reveal => None,
        };
        if let Some(e) = table_log.entries.iter_mut().find(|e| e.id == entry_id) {
            e.action_taken = Some((a, op));
        }
        return;
    }
    // Entity segment first: the click lands on the deepest picked
    // entity, and the segment Text nodes carry LogEntityRef.
    if let Ok(r) = refs.get(ev.entity) {
        // Token names select the token; spell/creature/item names
        // are inert until their inspector surfaces land (the
        // dynamic-text pass).
        if r.kind == EntityKind::Token
            && let Ok(id) = r.id.parse::<TokenId>()
        {
            selection.token = Some(id);
        }
        return;
    }
    let Ok(row) = rows.get(ev.entity) else { return };
    if let Some(op) = row.roll_op {
        // A roll row: open reactions against THIS card.
        if !table_log.recent_roll_ops(5).contains(&op) {
            return; // outside the reaction window
        }
        target.0 = Some(op);
        menu.0 = true;
        return;
    }
    // A reaction row: jump to the roll it answered (the jump is
    // consumed by sync_log_panel after the rebuild).
    let Some(entry) = table_log.entries.iter().find(|e| e.id == row.entry) else {
        return;
    };
    let Some(tgt) = entry.target_op else { return };
    let Some(roll) = table_log.roll_entry_for(tgt) else {
        return;
    };
    highlight.0 = Some(roll.id);
    jump.0 = Some(roll.id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_protocol::ids::ZoneId;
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
}
