//! The Room Inspector drawer: real table state (map, fog,
//! tokens, zones) and the toggle paths (button, key).

use bevy::ui::UiTargetCamera;
use bevy::ui_widgets::Activate;

use blackletter_table::state::Faction;

use crate::input::InputMode;
use crate::mirror::TokenView;
use crate::theme::{ActiveTheme, UiFonts};

use super::*;

/// skeleton is built once per open/theme.
pub fn sync_inspector(
    theme: Res<ActiveTheme>,
    map: Res<crate::mapload::TableMap>,
    fog: Res<crate::fog::FogState>,
    tokens: Query<&TokenView>,
    selection: Res<crate::input::Selection>,
    view_as: Res<crate::viewas::ViewAs>,
    mirror: Res<crate::mirror::ZoneMirror>,
    mut lines: Query<(&mut Text, &InspectorLine)>,
    mut last: Local<String>,
) {
    // Change gate: rebuild only when an input actually moved.
    let token_sig: Vec<String> = tokens
        .iter()
        .map(|v| format!("{}{}{:?}", v.label, v.hp_current, v.decoy_hp))
        .collect();
    // The LAST ROLL row reads the newest card, so the card must be
    // in the signature — a new roll changes nothing else (the bug:
    // rolling left the row showing the previous roll). The card's
    // spec_op is its identity, so a reroll of the same spec counts
    // as a change too.
    let roll_sig = mirror
        .cards
        .last()
        .map(|c| format!("{:?}", c.spec_op))
        .unwrap_or_default();
    let sig = format!(
        "{}|{}|{}|{}|{:?}|{:?}|{}|{}",
        map.cells_x,
        map.cells_y,
        map.format.unwrap_or("sketch"),
        fog.fogged.iter().filter(|f| !**f).count(),
        selection.token,
        *view_as,
        token_sig.join(","),
        roll_sig,
    );
    if sig == *last {
        return;
    }
    *last = sig;
    let _ = theme;

    let blocked = map.cells.values().filter(|c| c.blocked).count();
    let difficult = map.cells.values().filter(|c| c.difficult).count();
    let open = map.cells.len() - blocked;
    let explored = fog.fogged.iter().filter(|f| !**f).count();
    let total = fog.fogged.len();

    let mut party = 0;
    let mut hostile = 0;
    let mut neutral = 0;
    for v in tokens.iter() {
        match v.faction {
            Faction::Party => party += 1,
            Faction::Hostile => hostile += 1,
            Faction::Neutral => neutral += 1,
        }
    }

    // Values only: the label column (EXTENT, TERRAIN, ...) is
    // static per row; the value carries no "key:" prefix.
    let selected = selection
        .token
        .and_then(|id| tokens.iter().find(|v| v.id == id));
    let texts = [
        ("scene", map.format.unwrap_or("tactical-sketch").to_string()),
        (
            "extent",
            format!(
                "{} x {} \u{b7} {} x {} ft",
                map.cells_x,
                map.cells_y,
                map.cells_x * 5,
                map.cells_y * 5
            ),
        ),
        (
            "terrain",
            format!("{blocked} blocked \u{b7} {open} open \u{b7} {difficult} difficult"),
        ),
        (
            "fog",
            format!(
                "{explored}/{total} explored ({}%)",
                if total == 0 {
                    0
                } else {
                    explored * 100 / total
                }
            ),
        ),
        (
            "census",
            format!("party {party} \u{b7} hostile {hostile} \u{b7} neutral {neutral}"),
        ),
        (
            "selected",
            match selected {
                Some(v) => format!("{} \u{b7} {}", v.label, v.faction_str),
                None => "none".into(),
            },
        ),
        // The inline HP/status widget (reviewer): the selected
        // token's tier-resolved HP plus its conditions, so the
        // panel is interactive rather than read-only prose.
        (
            "hp",
            match selected {
                Some(v) => {
                    let mut s = crate::viewas::selected_hp_text(*view_as, v);
                    if !v.conditions.is_empty() {
                        s.push_str(&format!(" \u{b7} {}", v.conditions.join(", ")));
                    }
                    s
                }
                None => "-".into(),
            },
        ),
        // The newest roll card (moved out of the floating pill).
        (
            "roll",
            mirror
                .cards
                .last()
                .map(|c| {
                    format!(
                        "{}: {}{}",
                        c.spec.label,
                        c.total
                            .map(|t| t.to_string())
                            .unwrap_or_else(|| "pending".into()),
                        if c.crit { " CRIT" } else { "" }
                    )
                })
                .unwrap_or_else(|| "-".into()),
        ),
    ];
    for (mut text, line) in lines.iter_mut() {
        if let Some((_, t)) = texts.iter().find(|(k, _)| *k == line.0) {
            *text = Text::new(t.clone());
        }
    }
}

/// Flip the inspector drawer: spawn/despawn just the panel
/// subtree, relabel the toggle button, and re-inset the top coord
/// rail (its `trail_px` decides where the rail stops). A full
/// chrome-root rebuild per toggle was the old path: it churned
/// every rail plan and raced the UI extractor on the same-frame
/// despawn/respawn of the whole tree.
#[allow(clippy::too_many_arguments)]
fn toggle_inspector(
    open: &mut InspectorOpen,
    log_open: Res<crate::log::LogOpen>,
    mut commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    roots: Query<(Entity, &UiTargetCamera), With<ChromeRoot>>,
    panels: Query<Entity, With<InspectorPanel>>,
    toggles: Query<&Children, With<PanelToggle>>,
    mut texts: Query<&mut Text>,
    mut bars: Query<&mut RailBar>,
) {
    open.0 = !open.0;
    // Button label tracks the drawer state.
    for children in toggles.iter() {
        for child in children.iter() {
            if let Ok(mut t) = texts.get_mut(child) {
                *t = Text::new(if open.0 { "panel x" } else { "panel" });
            }
        }
    }
    // The top coord rail stops at the drawer: swap the inset and
    // let sync_rails re-plan.
    for mut bar in bars.iter_mut() {
        if bar.axis == Axis::X {
            bar.trail_px = if open.0 { INSPECTOR_PX } else { 0.0 };
        }
    }
    if open.0 {
        if panels.is_empty() {
            if let Some((root, _)) = roots.iter().find(|(_, ui)| ui.entity() == cams.dm) {
                // An open ledger docks at the band's bottom: the
                // drawer stops above it (the ledger's top border is
                // the hairline splitter).
                let bottom = if log_open.0 {
                    TRAY_PX + crate::log::LOG_DOCK_PX + 1.0
                } else {
                    TRAY_PX
                };
                let panel = spawn_inspector(&mut commands, &theme.palette, &fonts, bottom);
                commands.entity(root).add_child(panel);
            }
        }
    } else {
        for e in panels.iter() {
            commands.entity(e).despawn();
        }
    }
}

/// The panel-toggle button flips the drawer.
pub fn on_panel_toggle(
    ev: On<Activate>,
    buttons: Query<(), With<PanelToggle>>,
    mut open: ResMut<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
    commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    roots: Query<(Entity, &UiTargetCamera), With<ChromeRoot>>,
    panels: Query<Entity, With<InspectorPanel>>,
    toggles: Query<&Children, With<PanelToggle>>,
    texts: Query<&mut Text>,
    bars: Query<&mut RailBar>,
) {
    if buttons.get(ev.entity).is_err() {
        return; // some other widget's Activate
    }
    toggle_inspector(
        &mut open, log_open, commands, cams, theme, fonts, roots, panels, toggles, texts, bars,
    );
}

/// `i` toggles the inspector drawer (DM cockpit).
pub fn inspector_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
    commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    roots: Query<(Entity, &UiTargetCamera), With<ChromeRoot>>,
    panels: Query<Entity, With<InspectorPanel>>,
    toggles: Query<&Children, With<PanelToggle>>,
    texts: Query<&mut Text>,
    bars: Query<&mut RailBar>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyI) {
        return;
    }
    toggle_inspector(
        &mut open, log_open, commands, cams, theme, fonts, roots, panels, toggles, texts, bars,
    );
}
