//! Modal input (plan §"InputMode/InputFocus"): the cockpit has a
//! modal keymap — `Table` mode drives the board (select, move, pan,
//! zoom); `Inspect` mode (Tab) freezes board hotkeys so a later
//! inspector panel can take typing without stealing keys. Text-focus
//! windows (chat) land with Phase 3's chat bar via `InputFocus`.
//!
//! Click-to-move: click a token to select it (DM authority — the
//! local cockpit IS the DM session), hover the ground to see the
//! live A* preview (path quads + per-5ft pips), click the ground to
//! commit the move as a `MoveToken` command through the actor. The
//! preview is computed client-side against the mirror's grid; the
//! actor re-validates on commit (single-writer: the mirror never
//! mutates table state).

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use blackletter_protocol::commands::{ClientCommand, CommandPayload};
use blackletter_protocol::ids::TokenId;
use blackletter_table::grid::{DiagonalMode, Pos};
use blackletter_table::path::{find_path, GridMap};

use crate::mirror::{cell_to_world, CELL_PX};
use crate::session::{LocalSession, LocalTable};

#[derive(Resource, Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum InputMode {
    #[default]
    Table,
    Inspect,
}

/// The DM's selected token (cockpit-side selection state).
#[derive(Resource, Default)]
pub struct Selection {
    pub token: Option<TokenId>,
}

/// The live move preview: path cells + total cost, recomputed on
/// hover; rendered as quads by `draw_preview`.
#[derive(Resource, Default)]
pub struct MovePreview {
    pub path: Vec<Pos>,
    pub cost_ft: u32,
    /// Hover target (ground cell), if the pointer is over the board.
    pub hover: Option<Pos>,
}

pub const SPEED_FT: u32 = 30;

/// Tab toggles the modal mode (Table <-> Inspect).
pub fn mode_keys(mut mode: ResMut<InputMode>, keys: Res<ButtonInput<KeyCode>>) {
    if keys.just_pressed(KeyCode::Tab) {
        *mode = if *mode == InputMode::Table {
            InputMode::Inspect
        } else {
            InputMode::Table
        };
    }
}

/// Build the pathfinder grid from the mirror: an open field around
/// the tokens; other tokens' cells are difficult terrain (SRD: "The
/// space of another creature... counts as difficult terrain"). The
/// actor holds the authoritative copy and re-validates on commit —
/// the preview is advisory.
#[must_use]
pub fn table_grid(map: &crate::mapload::TableMap, tokens: &[(TokenId, Pos)], from: Pos) -> GridMap {
    let mut m = GridMap { cells: map.cells.clone(), mode: DiagonalMode::FiveTenFive };
    for (_id, p) in tokens {
        if *p != from {
            if let Some(c) = m.cells.get_mut(p) {
                c.difficult = true;
            }
        }
    }
    m
}

/// Pointer -> grid cell, via the primary window's cursor position
/// and the DM's private camera (window px -> world px -> cell).
/// Hover/preview is DM-side only, so it reads `DmCamera`, not the
/// broadcast view.
#[must_use]
fn pointer_cell(
    windows: &Single<&Window, With<PrimaryWindow>>,
    cam: &crate::cam::DmCamera,
) -> Option<Pos> {
    let cursor = windows.cursor_position()?;
    let w = windows.resolution.width();
    let h = windows.resolution.height();
    Some(window_px_to_cell(cursor.x, cursor.y, w, h, cam))
}

/// The pure math: window px (origin top-left) -> grid cell under the
/// shared camera. Split out so it is unit-testable headlessly.
#[must_use]
pub fn window_px_to_cell(cx: f32, cy: f32, w: f32, h: f32, cam: &crate::cam::DmCamera) -> Pos {
    // Window px -> world px around the camera center (zoom scales the
    // visible world extent: window px * zoom = world px).
    let wx = cam.center.x + (cx - w / 2.0) * cam.zoom;
    let wy = cam.center.y - (cy - h / 2.0) * cam.zoom;
    Pos(
        (wx / CELL_PX).floor() as i32,
        (wy / CELL_PX).floor() as i32,
    )
}

/// Hover: recompute the A* preview when the hovered cell changes.
pub fn hover_preview(
    mode: Res<InputMode>,
    selection: Res<Selection>,
    windows: Single<&Window, With<PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    map: Res<crate::mapload::TableMap>,
    mut preview: ResMut<MovePreview>,
    mut flag: ResMut<PreviewChanged>,
    mut last_cell: Local<Option<Pos>>,
) {
    if *mode != InputMode::Table {
        return;
    }
    let Some(cell) = pointer_cell(&windows, &cam) else { return };
    if *last_cell == Some(cell) {
        return; // same cell: preview unchanged
    }
    *last_cell = Some(cell);
    flag.0 = true;
    preview.hover = Some(cell);
    let Some(sel) = selection.token else {
        preview.path.clear();
        preview.cost_ft = 0;
        return;
    };
    // Selected token's current cell from the mirror.
    let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) else { return };
    let from = Pos(
        (t.translation.x / CELL_PX).round() as i32,
        (t.translation.y / CELL_PX).round() as i32,
    );
    let others: Vec<(TokenId, Pos)> = tokens
        .iter()
        .filter(|(v, _)| v.id != sel)
        .map(|(v, t)| {
            (
                v.id,
                Pos(
                    (t.translation.x / CELL_PX).round() as i32,
                    (t.translation.y / CELL_PX).round() as i32,
                ),
            )
        })
        .collect();
    let grid = table_grid(&map, &others, from);
    match find_path(&grid, DiagonalMode::FiveTenFive, from, cell, u32::MAX) {
        Ok((path, cost)) => {
            preview.path = path;
            preview.cost_ft = cost;
        }
        Err(_) => {
            preview.path.clear();
            preview.cost_ft = 0;
        }
    }
}

/// Click: on a token -> select it; on the ground with a selection ->
/// commit the previewed move as a MoveToken command through the
/// actor (which re-validates and broadcasts TokenMoved).
pub fn click_actions(
    mode: Res<InputMode>,
    mut selection: ResMut<Selection>,
    mut clicked: MessageReader<PointerClick>,
    tokens: Query<&crate::mirror::TokenView>,
    preview: Res<MovePreview>,
    session: Res<LocalSession>,
    table: Res<LocalTable>,
) {
    if *mode != InputMode::Table {
        return;
    }
    for ev in clicked.read() {
        if ev.button != PointerButton::Primary {
            continue;
        }
        // Token under the cursor? (picking hit the entity itself)
        if let Ok(view) = tokens.get(ev.entity) {
            selection.token = Some(view.id);
            continue;
        }
        // Otherwise: ground click with a selection and a valid path.
        let (Some(sel), Some(hover)) = (selection.token, preview.hover) else {
            continue;
        };
        if preview.path.is_empty() || hover == preview.path[preview.path.len() - 1] {
            continue;
        }
        let dest = preview.path[preview.path.len() - 1];
        session.send(crate::session::SessionIn::Command(
            session.dm_session,
            ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::MoveToken {
                    token: sel,
                    to: (dest.0, dest.1),
                },
            },
        ));
        let _ = table;
    }
}

use bevy::picking::events::PointerClick;
use bevy::picking::pointer::PointerButton;

/// Render the preview: one quad per path cell (dim), the destination
/// brighter. Layer 1: DM-only preview — the players' window never
/// shows the DM's hover state. Rebuilt wholesale on change
/// (`despawn_all` is the 0.20 command idiom).
pub fn draw_preview(
    preview: Res<MovePreview>,
    theme: Res<crate::theme::ActiveTheme>,
    mut commands: Commands,
    changed: Res<PreviewChanged>,
) {
    if !changed.0 {
        return;
    }
    commands.despawn_all::<With<PreviewQuad>>();
    if preview.path.is_empty() {
        return;
    }
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let over_speed = preview.cost_ft > SPEED_FT;
    for (i, pth) in preview.path.iter().enumerate() {
        if i == 0 {
            continue; // skip the origin cell
        }
        let last = i == preview.path.len() - 1;
        // Theme tokens: preview_ok / preview_bad, destination in
        // accent; every quad carries the 1px bg casing (§3.7).
        let fill = if last {
            crate::chrome::col(m.ping).with_alpha(0.85)
        } else if over_speed {
            crate::chrome::col(m.preview_bad).with_alpha(0.45)
        } else {
            crate::chrome::col(m.preview_ok).with_alpha(0.45)
        };
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.9),
                fill,
                crate::chrome::col(p.bg),
            ),
            Transform::from_translation(cell_to_world(*pth) + Vec3::Z),
            PreviewQuad,
            crate::DM_LAYER,
        ));
    }
}

/// Marker for preview quads.
#[derive(Component)]
pub struct PreviewQuad;

/// Change flag so `draw_preview` only rebuilds when the preview
/// actually changed (event-driven windows: no per-frame churn).
#[derive(Resource, Default)]
pub struct PreviewChanged(pub bool);

#[cfg(test)]
mod tests {
    use super::*;

    fn cam() -> crate::cam::DmCamera {
        crate::cam::DmCamera { center: Vec2::ZERO, zoom: 1.0 }
    }

    #[test]
    fn window_px_maps_to_cells_at_zoom_1() {
        // 1920x1080 window, camera at origin: center px -> cell (0,0).
        let c = cam();
        assert_eq!(window_px_to_cell(960., 540., 1920., 1080., &c), Pos(0, 0));
        // One cell right of center.
        assert_eq!(window_px_to_cell(960. + CELL_PX, 540., 1920., 1080., &c), Pos(1, 0));
        // Window y is top-down: below center is grid -y (south).
        assert_eq!(window_px_to_cell(960., 540. + CELL_PX, 1920., 1080., &c), Pos(0, -1));
    }

    #[test]
    fn zoom_and_pan_shift_the_mapping() {
        // Zoom 2: one window px is half a world px.
        let c = crate::cam::DmCamera { center: Vec2::ZERO, zoom: 2.0 };
        assert_eq!(window_px_to_cell(960. + CELL_PX / 2.0, 540., 1920., 1080., &c), Pos(1, 0));
        // Pan the camera 2 cells right: screen center now shows cell 2.
        let c = crate::cam::DmCamera { center: Vec2::new(2.0 * CELL_PX, 0.0), zoom: 1.0 };
        assert_eq!(window_px_to_cell(960., 540., 1920., 1080., &c), Pos(2, 0));
    }

    #[test]
    fn preview_path_respects_speed_and_other_tokens() {
        // Straight line of 3 cells = 15 ft (within the 30-ft speed).
        let grid = table_grid(&crate::mapload::TableMap::sketch(), &[], Pos(0, 0));
        let (path, cost) =
            find_path(&grid, DiagonalMode::FiveTenFive, Pos(0, 0), Pos(3, 0), u32::MAX).unwrap();
        assert_eq!(cost, 15);
        assert_eq!(path.len(), 4);
        // Another token's cell is difficult (SRD: another creature's
        // space counts as difficult terrain): straight through it
        // costs 5+10+5 = 20; A* may route around at 15 — either is
        // legal, both are within speed.
        let grid = table_grid(&crate::mapload::TableMap::sketch(), &[(TokenId::new_v4(), Pos(1, 0))], Pos(0, 0));
        let (_, cost) =
            find_path(&grid, DiagonalMode::FiveTenFive, Pos(0, 0), Pos(2, 0), u32::MAX).unwrap();
        assert!(cost <= 15, "A* routes around the difficult cell: {cost}");
    }
}

/// `u` = universal undo (sends the Undo command; the actor pops its
/// stack). `c` = camera pull: copy the DM's private view (centered
/// on the selected token) into the broadcast view the players see.
/// token (the DM's hand on the shared camera — both windows move).
pub fn undo_and_pull(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    selection: Res<Selection>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    session: Res<LocalSession>,
    cams: Res<crate::chrome::TableCameras>,
    live: Query<(), With<Camera>>,
    player_windows: Query<&Window, With<crate::PlayerWindow>>,
    mut dm: ResMut<crate::cam::DmCamera>,
    mut broadcast: ResMut<crate::cam::TableCamera>,
    mut anchor: ResMut<crate::cam::FocusAnchor>,
) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::KeyU) {
        session.send(crate::session::SessionIn::Command(
            session.dm_session,
            ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::Undo {},
            },
        ));
    }
    if keys.just_pressed(KeyCode::KeyC) {
        // Pull, by window focus:
        // - DM window: center the DM view on the selection (if
        //   any), record that as the scene's focus anchor, and
        //   broadcast it to the players.
        // - Player window (or solo, DM camera gone): snap the
        //   shared view back to the anchor — rejoin the scene.
        let player_focused = player_windows.single().is_ok_and(|w| w.focused);
        let dm_alive = live.get(cams.dm).is_ok();
        if !player_focused && dm_alive {
            if let Some(sel) = selection.token {
                if let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) {
                    dm.center = Vec2::new(t.translation.x, t.translation.y);
                }
            }
            anchor.center = dm.center;
            anchor.zoom = dm.zoom;
        }
        broadcast.center = anchor.center;
        broadcast.zoom = anchor.zoom;
    }
}

/// `x` pings the hovered cell (attention ring for both windows).
pub fn ping_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    preview: Res<MovePreview>,
    session: Res<LocalSession>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyX) {
        return;
    }
    if let Some(cell) = preview.hover {
        session.send(crate::session::SessionIn::Command(
            session.dm_session,
            ClientCommand {
                op_id: blackletter_protocol::ids::OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                payload: CommandPayload::Ping { cell: (cell.0, cell.1) },
            },
        ));
    }
}
