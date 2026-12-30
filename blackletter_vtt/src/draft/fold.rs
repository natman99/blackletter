//! Draft-mode input (brush keys, drags, polygon clicks, undo, Esc)
//! and the fold that commits carved cells into the table map.

use bevy::prelude::*;

use blackletter_table::grid::Pos;

use super::geometry::*;
use super::ghost::DraftChanged;
use super::state::*;
use crate::input::InputMode;
use crate::mapload::TableMap;

/// Draft-mode input: brush keys, drags, polygon clicks, undo, Esc.
pub fn draft_input(
    mut mode: ResMut<InputMode>,
    mut keys: ResMut<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Single<&Window, With<bevy::window::PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    mut draft: ResMut<DraftState>,
    mut map: ResMut<TableMap>,
    mut changed: ResMut<DraftChanged>,
    // The ? cheat sheet owns Escape with top priority: while it is
    // open, Esc closes the help instead of leaving Draft.
    cheat: Res<crate::chrome::CheatSheet>,
) {
    if *mode != InputMode::Draft {
        return;
    }
    let size = windows.size();
    // Chrome bands (top bar, rails, tray) sit over the table: a
    // click on a tray brush button must not also punch a brush at
    // the cell under the tray. Same geometric guard as Table mode.
    let over_chrome = windows.cursor_position().is_some_and(|c| {
        c.y < crate::chrome::TOP_BAR_PX + crate::chrome::RAIL_PX
            || c.y > size.y - crate::chrome::TRAY_PX
            || c.x < crate::chrome::INIT_RAIL_PX + crate::chrome::LEFT_RAIL_PX
    });
    let hover_now = windows
        .cursor_position()
        .map(|c| crate::input::window_px_to_cell(c.x, c.y, size.x, size.y, cam.center, cam.zoom));
    if hover_now != draft.hover {
        draft.hover = hover_now;
        changed.0 = true;
    }

    // Brush selection. Every branch sets the change flag: the ghost
    // quads and the brush pill rebuild only when DraftChanged is
    // raised, so switching brushes with a stationary cursor used to
    // leave the pill reading the OLD brush (and the ghost the old
    // shape) until the mouse moved. An explicit brush key also
    // clears the eyedropper note (it describes the last pick, not
    // the current brush).
    if keys.just_pressed(KeyCode::KeyR) {
        draft.brush = Brush::Room;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyC) {
        draft.brush = Brush::Corridor;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyP) {
        draft.brush = Brush::Polygon;
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyD) {
        draft.brush = Brush::Door;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    // Tab cycles the portal kind while the door brush is active
    // (the plan's Portal Snap set).
    if keys.just_pressed(KeyCode::Tab) && draft.brush == Brush::Door {
        draft.door_kind = draft.door_kind.next();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyZ) {
        draft.brush = Brush::Zone;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyE) {
        draft.brush = Brush::Elevate;
        draft.poly.clear();
        draft.pick_note = None;
        changed.0 = true;
    }
    // `i` Eyedropper (plan §3.3): sample the hover cell and adopt
    // what's there as brush state (portal kind, zone, or room).
    // Walls/empty report only — no brush paints a wall directly
    // (walls are the carve perimeter). `i` is the Table-mode
    // inspector toggle; Draft mode claims it here first (the mode
    // gate above returns early outside Draft).
    if keys.just_pressed(KeyCode::KeyI) {
        if let Some(hover) = draft.hover {
            let pick = sample_cell(hover, &draft, &map);
            draft.pick_note = Some(pick.label());
            match pick {
                Pick::Portal(kind) => {
                    draft.brush = Brush::Door;
                    draft.door_kind = kind;
                }
                Pick::Zone => draft.brush = Brush::Zone,
                Pick::Floor => draft.brush = Brush::Room,
                Pick::Wall | Pick::Empty => {}
            }
            draft.poly.clear();
            changed.0 = true;
        }
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        draft.width_cells = (draft.width_cells - 1).max(1);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        draft.width_cells = (draft.width_cells + 1).min(6);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyU) {
        draft.undo_last();
        fold_into_table(&mut map, &mut draft);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::KeyY) {
        draft.redo_last();
        fold_into_table(&mut map, &mut draft);
        changed.0 = true;
    }
    if keys.just_pressed(KeyCode::Escape) && !cheat.0 {
        *mode = InputMode::Table;
        draft.drag = None;
        draft.poly.clear();
        // Consume so Esc does not also hit other handlers.
        keys.reset(KeyCode::Escape);
        return;
    }

    let Some(hover) = draft.hover else { return };
    if over_chrome {
        // A press that started over chrome never starts a brush
        // drag; an in-flight drag ending over chrome commits at its
        // last table cell (hover still tracks the grid).
        return;
    }
    let subtract = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    match draft.brush {
        Brush::Zone => {
            // Drag a rectangle of difficult terrain; Alt-drag
            // erases. Zones never touch the carver (no SDF bake).
            if buttons.just_pressed(MouseButton::Left) {
                draft.drag = Some(Drag {
                    start: hover,
                    subtract,
                });
            } else if draft.drag.is_some() && buttons.just_released(MouseButton::Left) {
                let drag_state = draft.drag.take().expect("checked above");
                let cells = rect_cells(drag_state.start, hover);
                draft.commit_zones(|z| {
                    if drag_state.subtract {
                        z.retain(|p| !cells.contains(p));
                    } else {
                        for p in cells {
                            if !z.contains(&p) {
                                z.push(p);
                            }
                        }
                    }
                });
                fold_into_table(&mut map, &mut draft);
                changed.0 = true;
            }
        }
        Brush::Elevate => {
            if buttons.just_pressed(MouseButton::Left) {
                draft.drag = Some(Drag {
                    start: hover,
                    subtract,
                });
            } else if draft.drag.is_some() && buttons.just_released(MouseButton::Left) {
                let drag_state = draft.drag.take().expect("checked above");
                let cells = rect_cells(drag_state.start, hover);
                // Alt-drag lowers one level; plain drag raises. A
                // level that returns to 0 is removed (the cell is
                // back on the table plane, not stored at z=0).
                let delta: i16 = if drag_state.subtract { -1 } else { 1 };
                draft.commit_elev(move |e| {
                    for p in cells {
                        let nz = *e.get(&p).unwrap_or(&0) + delta;
                        if nz == 0 {
                            e.remove(&p);
                        } else {
                            e.insert(p, nz);
                        }
                    }
                });
                fold_into_table(&mut map, &mut draft);
                changed.0 = true;
            }
        }
        Brush::Room | Brush::Corridor | Brush::Door => {
            if buttons.just_pressed(MouseButton::Left) {
                draft.drag = Some(Drag {
                    start: hover,
                    subtract,
                });
            } else if draft.drag.is_some() && buttons.just_released(MouseButton::Left) {
                let drag_state = draft.drag.take().expect("checked above");
                let start = drag_state.start;
                let sub = drag_state.subtract;
                if draft.brush == Brush::Door {
                    let kind = draft.door_kind;
                    draft.commit_portal(Portal { cell: hover, kind });
                } else {
                    let cells = if draft.brush == Brush::Corridor {
                        corridor_cells(start, hover, draft.width_cells)
                    } else {
                        rect_cells(start, hover)
                    };
                    let (x0, y0, x1, y1) =
                        cells
                            .iter()
                            .fold((i32::MAX, i32::MAX, i32::MIN, i32::MIN), |acc, p| {
                                (
                                    acc.0.min(p.0),
                                    acc.1.min(p.1),
                                    acc.2.max(p.0),
                                    acc.3.max(p.1),
                                )
                            });
                    draft.commit(move |c| {
                        let (a, b) = (f64::from(x0), f64::from(y0));
                        let (e, f) = (f64::from(x1 + 1), f64::from(y1 + 1));
                        if sub {
                            c.subtract_polygon(&vec![[a, b], [e, b], [e, f], [a, f]]);
                        } else {
                            c.union_rect(a, b, e, f);
                        }
                    });
                }
                fold_into_table(&mut map, &mut draft);
                changed.0 = true;
            }
        }
        Brush::Polygon => {
            if buttons.just_pressed(MouseButton::Left) {
                draft.poly.push(hover);
                changed.0 = true;
            }
            if keys.just_pressed(KeyCode::Enter) || buttons.just_pressed(MouseButton::Right) {
                if draft.poly.len() >= 3 {
                    let cells = std::mem::take(&mut draft.poly);
                    // Rasterize with the ghost's own rule, then
                    // carve those cells as unit rects: preview ==
                    // commit by construction (the polygon is
                    // cell-snapped, so the rect raster IS the
                    // polygon — no continuous/raster boundary drift).
                    let filled = fill_cells(&cells);
                    draft.commit(move |c| {
                        for p in filled {
                            c.union_rect(
                                f64::from(p.0),
                                f64::from(p.1),
                                f64::from(p.0 + 1),
                                f64::from(p.1 + 1),
                            );
                        }
                    });
                    fold_into_table(&mut map, &mut draft);
                } else {
                    draft.poly.clear();
                }
                changed.0 = true;
            }
            if keys.just_pressed(KeyCode::Backspace) {
                draft.poly.pop();
                changed.0 = true;
            }
        }
    }
}

/// Fold the carving into the pathfinder grid: reset the previously
/// folded bounds to open, then write the carving's cells. Draft
/// only touches its own bounds; imported walls inside a carve are
/// replaced by design (the plan: the carving IS the wall).
pub(super) fn fold_into_table(map: &mut TableMap, draft: &mut DraftState) {
    if let Some((x0, y0, x1, y1)) = draft.last_bounds.take() {
        // Match to_cells' grown scan box (bounds grown one cell).
        for y in y0 - 1..=y1 {
            for x in x0 - 1..=x1 {
                map.cells
                    .insert(Pos(x, y), blackletter_table::grid::Cell::default());
            }
        }
    }
    // Zone cells outside the carver's bounds never get reset by the
    // scan box above: clear the previously folded zones first so
    // undoing a paint (or an erase) lands correctly everywhere.
    for p in draft.last_zones.drain(..) {
        if let Some(c) = map.cells.get_mut(&p) {
            c.difficult = false;
        }
    }
    let cells = draft.carver.to_cells();
    draft.last_bounds = draft.carver.bounds();
    for (p, cell) in cells {
        map.cells.insert(p, cell);
    }
    // Zones ride on top of the carved floor: difficult terrain
    // (A* crossing cost x2, SRD). Painted over walls stays painted
    // (a zone on a blocked cell is inert until the wall moves).
    for p in &draft.zones {
        if let Some(c) = map.cells.get_mut(p) {
            c.difficult = true;
        }
    }
    draft.last_zones = draft.zones.clone();
    // Elevation rides on top of the carved floor too: the level is
    // a property of the cell, and the relative-Δz step cost makes
    // raised spans plateaus and their edges cliffs (A* routes to
    // gaps/stairs on its own). Reset the previously folded cells
    // first so undoing a raise clears the level even outside the
    // carver's scan box.
    for p in draft.last_elev.drain(..) {
        if let Some(c) = map.cells.get_mut(&p) {
            c.z = 0;
        }
    }
    for (&p, &z) in &draft.elev {
        if let Some(c) = map.cells.get_mut(&p) {
            c.z = z;
        }
    }
    draft.last_elev = draft.elev.keys().copied().collect();
    // Portals: the punched cell is open floor for door/double/
    // secret/archway; window and portcullis block movement (they
    // pass light, not tokens — the fog mask keeps them open).
    for q in &draft.portals {
        if let Some(c) = map.cells.get_mut(&q.cell) {
            c.blocked = q.kind.blocks_movement();
        }
    }
}
