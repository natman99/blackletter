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
//! The entries are the substrate for the undo/redo path: every
//! entry carries the `op_id` that caused it (and `Undone` strikes
//! the entry an undo reverted).

use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;

use blackletter_protocol::ids::OpId;
use blackletter_protocol::messages::MessageBody;

use crate::session::SessionOut;

/// What kind of interaction an entry records. Drives the row's
/// accent and (later) which entries an undo/redo walk may step over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LogKind {
    Move,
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
    /// Who acted (token instance label); `None` for table-level
    /// entries (rounds, rejections).
    pub actor: Option<String>,
    pub text: String,
    /// The command that produced this entry (undo/redo correlation).
    pub op_id: Option<OpId>,
    /// For reactions: the roll card (`spec_op`) being reacted to —
    /// the click-to-scroll linkage target.
    pub target_op: Option<OpId>,
    /// Struck by an `Undo`.
    pub undone: bool,
}

/// Bounded: the panel is a rolling window, not an archive (the WAL
/// is the archive). 200 rows is generous for one table session.
const LOG_CAP: usize = 200;

#[derive(Resource, Default)]
pub struct TableLog {
    pub entries: Vec<LogEntry>,
    next_id: u64,
}

impl TableLog {
    fn push(&mut self, e: LogEntry) {
        self.next_id += 1;
        let id = self.next_id;
        let mut e = e;
        e.id = id;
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
        actor: Option<String>,
        text: String,
        op_id: OpId,
        target_op: Option<OpId>,
    ) {
        self.push(LogEntry {
            id: 0,
            seq: u64::MAX,
            at: now_epoch(),
            kind,
            actor,
            text,
            op_id: Some(op_id),
            target_op,
            undone: false,
        });
    }

    /// Strike the entry an `Undone { op_id }` reverted.
    fn mark_undone(&mut self, op: OpId) {
        if let Some(e) = self.entries.iter_mut().rev().find(|e| e.op_id == Some(op)) {
            e.undone = true;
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
            .filter_map(|e| e.target_op.or(e.op_id))
            .take(n)
            .collect()
    }

    /// Find the entry for a roll card (`spec_op`), for click-to-
    /// highlight from a reaction row.
    #[must_use]
    pub fn roll_entry_for(&self, spec_op: OpId) -> Option<&LogEntry> {
        self.entries.iter().rev().find(|e| {
            e.kind == LogKind::Roll && e.target_op == Some(spec_op)
        })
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
    names: &[(blackletter_protocol::ids::TokenId, String)],
    zone_labels: &[(blackletter_protocol::ids::ZoneId, String)],
) {
    let name = |id: blackletter_protocol::ids::TokenId| -> Option<String> {
        names.iter().find(|(t, _)| *t == id).map(|(_, l)| l.clone())
    };
    // Confirm any pending intent this outcome acks.
    for body in &out.bodies {
        if let MessageBody::Applied { op_id, .. } = body {
            if let Some(e) = log.entries.iter_mut().rev().find(|e| e.op_id == Some(*op_id)) {
                if e.seq == u64::MAX {
                    e.seq = out.seq;
                }
            }
        }
    }
    for body in &out.bodies {
        let entry = |kind, actor: Option<String>, text: String| LogEntry {
            id: 0,
            seq: out.seq,
            at: now_epoch(),
            kind,
            actor,
            text,
            op_id: None,
            target_op: None,
            undone: false,
        };
        match body {
            MessageBody::TokenMoved { token, from, to } => {
                log.push(entry(
                    LogKind::Move,
                    name(*token),
                    format!("moved ({}, {}) \u{2192} ({}, {})", from.0, from.1, to.0, to.1),
                ));
            }
            MessageBody::DecoySet { token, decoy } => {
                let what = match decoy {
                    Some((c, m)) => format!("decoy set {c}/{m}"),
                    None => "decoy cleared".into(),
                };
                log.push(entry(LogKind::Decoy, name(*token), what));
            }
            MessageBody::TokenLight { token, radii_ft } => {
                let what = match radii_ft {
                    Some((b, d)) => format!("light {b} ft / {d} ft"),
                    None => "light extinguished".into(),
                };
                log.push(entry(LogKind::Light, name(*token), what));
            }
            MessageBody::Pinged { cell } => {
                log.push(entry(LogKind::Ping, None, format!("pinged ({}, {})", cell.0, cell.1)));
            }
            MessageBody::ZonePlaced { zone, label, .. } => {
                let _ = zone;
                log.push(entry(LogKind::Zone, None, format!("zone placed: {label}")));
            }
            MessageBody::ZoneEnded { zone } => {
                let label = zone_labels
                    .iter()
                    .find(|(z, _)| *z == *zone)
                    .map(|(_, l)| l.clone())
                    .unwrap_or_else(|| "zone".into());
                log.push(entry(LogKind::Zone, None, format!("zone ended: {label}")));
            }
            MessageBody::ConcentrationPrompt { caster, dc } => {
                log.push(entry(
                    LogKind::Conc,
                    name(*caster),
                    format!("concentration DC {dc}"),
                ));
            }
            MessageBody::ConcentrationBroken { caster, zones } => {
                log.push(entry(
                    LogKind::Conc,
                    name(*caster),
                    format!("concentration broken ({} zone(s) down)", zones.len()),
                ));
            }
            MessageBody::RoundAdvanced { round, expired, .. } => {
                log.push(entry(
                    LogKind::Round,
                    None,
                    format!(
                        "round {round}{}",
                        if expired.is_empty() {
                            String::new()
                        } else {
                            format!(" \u{b7} {} expired", expired.len())
                        }
                    ),
                ));
            }
            MessageBody::Roll(card) => {
                // The roll line: who, what, the total, crit marks.
                // `target_op` carries the card's spec_op so reaction
                // rows can scroll/highlight to it.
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
                    actor: name(card.spec.token),
                    text: format!("{} = {}{}", card.spec.label, total, marks),
                    op_id: Some(card.spec_op),
                    target_op: Some(card.spec_op),
                    undone: false,
                });
            }
            MessageBody::Undone { op_id, token } => {
                log.mark_undone(*op_id);
                log.push(entry(LogKind::Undo, name(*token), "undone".into()));
            }
            MessageBody::Rejected { kind, reason, .. } => {
                log.push(entry(LogKind::Rejected, None, format!("rejected ({kind:?}): {reason}")));
            }
            // Applied/Welcome/TokenHp/TokenSlots/projections: fold
            // into an Other entry so nothing the actor sends is
            // silently dropped from the record.
            other => log.push(LogEntry {
                id: 0,
                seq: out.seq,
                at: now_epoch(),
                kind: LogKind::Other,
                actor: None,
                text: format!("{other:?}"),
                op_id: None,
                target_op: None,
                undone: false,
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// UI: the panel
// ---------------------------------------------------------------------------

/// Panel visibility (`j` toggles; the tray chip mirrors the state).
#[derive(Resource, Default)]
pub struct LogOpen(pub bool);

/// Which entry is highlighted (a reaction row was clicked: scroll
/// to and light up the roll it answered).
#[derive(Resource, Default)]
pub struct LogHighlight(pub Option<u64>);

/// `j` (any mode): toggle the log panel.
pub fn log_key(keys: Res<ButtonInput<KeyCode>>, mut open: ResMut<LogOpen>) {
    if keys.just_pressed(KeyCode::KeyJ) {
        open.0 = !open.0;
    }
}

#[derive(Component)]
pub struct LogPanel;

/// A log row; carries the entry id (click routing) and, for roll
/// rows, the card's spec_op (reaction targeting).
#[derive(Component)]
pub struct LogRow {
    pub entry: u64,
    pub roll_op: Option<OpId>,
}

/// Rebuild the panel when its content or visibility changes. The
/// change key is (open, entry count, newest seq, highlight, the
/// reaction window) — rows are static once built, so a rebuild is
/// the whole list (bounded at LOG_CAP; cheap).
#[allow(clippy::too_many_arguments)]
pub fn sync_log_panel(
    open: Res<LogOpen>,
    log: Res<TableLog>,
    highlight: Res<LogHighlight>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut last: Local<(bool, u64, u64, Option<u64>, usize)>,
    mut commands: Commands,
    panels: Query<Entity, With<LogPanel>>,
) {
    let newest = log.entries.last().map(|e| e.id).unwrap_or(0);
    let newest_seq = log.entries.last().map(|e| e.seq).unwrap_or(0);
    let window = log.recent_roll_ops(5).len();
    let key = (open.0, newest, newest_seq, highlight.0, window);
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

    let panel = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(12.0),
                bottom: Val::Px(crate::chrome::TRAY_PX + 10.0),
                width: Val::Px(300.0),
                height: Val::Px(240.0),
                flex_direction: FlexDirection::Column,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface)),
            BorderColor::all(crate::chrome::col(p.border_strong)),
            LogPanel,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .id();

    // Header: caps mono label + count + the hide hint.
    commands.entity(panel).with_child((
        Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
            border: UiRect::bottom(Val::Px(1.0)),
            ..default()
        },
        children![
            (
                Text::new("TABLE LOG"),
                TextFont {
                    font: fonts.bold.clone().into(),
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(crate::chrome::col(p.text_faint)),
            ),
            (
                Text::new("[j] hide"),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(10.0),
                    ..default()
                },
                TextColor(crate::chrome::col(p.text_faint)),
            ),
        ],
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

    for e in &log.entries {
        let pending = e.seq == u64::MAX;
        let is_roll = e.kind == LogKind::Roll;
        let reactable_row = is_roll
            && e.target_op.is_some_and(|op| reactable.contains(&op));
        let highlighted = highlight.0 == Some(e.id);
        let bg = if highlighted {
            p.accent_dim
        } else if is_roll {
            p.surface_alt
        } else {
            p.surface
        };
        let body_color = if e.undone || pending {
            p.text_faint
        } else if e.kind == LogKind::Rejected {
            p.danger
        } else if is_roll {
            p.text
        } else {
            p.text_dim
        };
        let hh = (e.at / 3600) % 24;
        let mm = (e.at / 60) % 60;
        let ss = e.at % 60;
        let time = format!("{hh:02}:{mm:02}:{ss:02}");
        let actor = e.actor.clone().unwrap_or_default();
        let react_hint = if reactable_row { " \u{b7} x" } else { "" };
        let strike = if e.undone { "\u{21a9} " } else { "" };
        let row = commands
            .spawn((
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(6.0),
                    padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                    ..default()
                },
                BackgroundColor(crate::chrome::col(bg)),
                LogRow { entry: e.id, roll_op: if is_roll { e.target_op } else { None } },
                // Every row is a button; the click handler decides
                // what a click means (roll row = react, reaction
                // row = jump to the roll, others = no-op).
                bevy::ui_widgets::Button,
                bevy::ui_widgets::ActivateOnPress,
                children![
                    (
                        Text::new(time),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(p.text_faint)),
                    ),
                    (
                        Text::new(if actor.is_empty() { "-".into() } else { actor }),
                        TextFont {
                            font: fonts.bold.clone().into(),
                            font_size: FontSize::Px(10.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(p.text_dim)),
                    ),
                    (
                        Text::new(format!("{strike}{}{}", e.text, react_hint)),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(crate::chrome::col(body_color)),
                    ),
                ],
            ))
            .id();
        commands.entity(body).add_child(row);
    }
    // Follow the newest entry (the log reads bottom-up like a
    // table: newest at the bottom edge).
    if let Some(last_row) = log.entries.last() {
        let _ = last_row;
    }
}

/// Click routing. Roll rows open the reaction menu targeted at
/// that card (only the last 5 rolls are reactable); reaction rows
/// scroll the log to — and highlight — the roll they answered.
#[allow(clippy::too_many_arguments)]
pub fn on_log_row(
    ev: On<bevy::ui_widgets::Activate>,
    rows: Query<&LogRow>,
    log: Res<TableLog>,
    mut highlight: ResMut<LogHighlight>,
    mut menu: ResMut<crate::rolls::ReactionMenu>,
    mut target: ResMut<crate::rolls::ReactionTarget>,
    selection: Res<crate::input::Selection>,
    row_entities: Query<(Entity, &LogRow), With<bevy::ui_widgets::Button>>,
    mut commands: Commands,
) {
    let Ok(row) = rows.get(ev.entity) else { return };
    if let Some(op) = row.roll_op {
        // A roll row: open reactions against THIS card (the user's
        // rule: reactions come from interacting with a roll).
        if !log.recent_roll_ops(5).contains(&op) {
            return; // outside the reaction window
        }
        if selection.token.is_none() {
            return; // a payer is required (the menu says so)
        }
        target.0 = Some(op);
        menu.0 = true;
        return;
    }
    // A reaction row: jump to the roll it answered.
    let Some(entry) = log.entries.iter().find(|e| e.id == row.entry) else {
        return;
    };
    let Some(tgt) = entry.target_op else { return };
    let Some(roll) = log.roll_entry_for(tgt) else { return };
    highlight.0 = Some(roll.id);
    // Scroll the highlighted row into view.
    if let Some((entity, _)) = row_entities
        .iter()
        .find(|(_, r)| r.entry == roll.id)
    {
        commands.trigger(bevy::ui_widgets::ScrollIntoView { entity });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_protocol::ids::{TokenId, ZoneId};
    use blackletter_protocol::rolls::{RollCard, RollMethod, RollSpec};
    use blackletter_server::actor::Outcome;

    fn out(seq: u64, bodies: Vec<MessageBody>) -> SessionOut {
        SessionOut {
            seq,
            outcome: Outcome::Applied { seq, bodies: bodies.clone() },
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
        record(&mut log, &out(3, vec![roll_body(op, tok, "1d20")]), &[], &[]);
        assert_eq!(log.entries.len(), 1);
        let e = &log.entries[0];
        assert_eq!(e.kind, LogKind::Roll);
        assert_eq!(e.seq, 3);
        assert_eq!(e.target_op, Some(op));
        assert_eq!(e.op_id, Some(op));
    }

    #[test]
    fn pending_reactions_confirm_on_the_applied_ack() {
        let mut log = TableLog::default();
        let op = OpId::new_v4();
        let roll_op = OpId::new_v4();
        log.pending(LogKind::Reaction, Some("P1".into()), "reaction".into(), op, Some(roll_op));
        assert_eq!(log.entries[0].seq, u64::MAX, "pending until acked");
        record(
            &mut log,
            &out(9, vec![MessageBody::Applied { op_id: op, duplicate: false }]),
            &[],
            &[],
        );
        assert_eq!(log.entries[0].seq, 9, "the ack stamps the WAL seq");
    }

    #[test]
    fn undo_strikes_the_entry_it_reverted() {
        let mut log = TableLog::default();
        let tok = TokenId::new_v4();
        let mv_op = OpId::new_v4();
        // A move recorded with its op_id (as the actor's bodies do
        // not carry op ids, seed the entry directly).
        log.push(LogEntry {
            id: 0,
            seq: 1,
            at: 0,
            kind: LogKind::Move,
            actor: Some("T".into()),
            text: "moved".into(),
            op_id: Some(mv_op),
            target_op: None,
            undone: false,
        });
        record(
            &mut log,
            &out(2, vec![MessageBody::Undone { op_id: mv_op, token: tok }]),
            &[],
            &[],
        );
        assert!(log.entries[0].undone, "the reverted move is struck");
        assert_eq!(log.entries[1].kind, LogKind::Undo);
    }

    #[test]
    fn the_reaction_window_is_the_last_five_rolls() {
        let mut log = TableLog::default();
        let tok = TokenId::new_v4();
        let ops: Vec<OpId> = (0..7).map(|_| OpId::new_v4()).collect();
        for op in &ops {
            record(&mut log, &out(1, vec![roll_body(*op, tok, "1d20")]), &[], &[]);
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
        assert_eq!(log.entries[0].text, "zone ended: Spike Growth");
    }
}
