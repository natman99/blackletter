//! The panel rebuild (the whole list, keyed on content changes)
//! and the row-click observer (highlight + reaction targeting).

use bevy::prelude::*;
use bevy::ui::widget::ImageNode;
use bevy::ui::{BackgroundColor, BorderColor, BorderRadius, CornerRadius, UiTargetCamera};
use bevy::ui_widgets::Button;

use blackletter_protocol::ids::{OpId, TokenId};

use super::actions::{LogInlineAction, action_label};
use super::entry::{EntityKind, LogEntry, LogKind, LogSegment};
use super::geometry::{LOG_DOCK_PX, LogPanel};
use super::observers::{
    LogAction, LogEntityRef, LogPill, LogRow, LogStar, LogTokenPill, entry_passes,
};
use super::record::TableLog;
use super::state::{LogFilter, LogHighlight, LogHover, LogJump, LogOpen, LogTier};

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
