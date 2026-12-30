//! Draft tests: brush geometry, the fold, the eyedropper, undo,
//! and the texture encodings.

use super::geometry::*;
use super::*;

use blackletter_map::csg::FloorCarver;
use blackletter_table::grid::Pos;

use crate::mapload::TableMap;

fn empty_map() -> TableMap {
    TableMap {
        cells_x: 0,
        cells_y: 0,
        origin: Pos(0, 0),
        cells: std::collections::HashMap::new(),
        format: None,
    }
}

#[test]
fn eyedropper_priority_is_portal_then_zone_then_floor() {
    let mut draft = DraftState::default();
    let mut map = empty_map();
    // Carve a 3x3 floor at (0..3, 0..3), paint a zone at (1,1),
    // portal at (2,2).
    draft.carver.union_rect(0.0, 0.0, 3.0, 3.0);
    draft.zones.push(Pos(1, 1));
    draft.portals.push(Portal {
        cell: Pos(2, 2),
        kind: DoorKind::Secret,
    });
    fold_into_table(&mut map, &mut draft);

    assert_eq!(
        sample_cell(Pos(2, 2), &draft, &map),
        Pick::Portal(DoorKind::Secret)
    );
    assert_eq!(sample_cell(Pos(1, 1), &draft, &map), Pick::Zone);
    assert_eq!(sample_cell(Pos(0, 0), &draft, &map), Pick::Floor);
    // The wall ring just outside the carve (to_cells grows the
    // scan box one cell): blocked, so Wall.
    assert_eq!(sample_cell(Pos(3, 3), &draft, &map), Pick::Wall);
    // Far outside everything.
    assert_eq!(sample_cell(Pos(10, 10), &draft, &map), Pick::Empty);
}

#[test]
fn elevation_brush_raises_folds_and_undoes() {
    let mut d = DraftState::default();
    let mut map = empty_map();
    // Carve a 4x4 room first so the cells exist to fold onto.
    d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
    fold_into_table(&mut map, &mut d);
    // Raise a 2x2 span one level.
    d.commit_elev(|e| {
        for p in rect_cells(Pos(1, 1), Pos(2, 2)) {
            *e.entry(p).or_insert(0) += 1;
        }
    });
    fold_into_table(&mut map, &mut d);
    assert_eq!(map.cells[&Pos(1, 1)].z, 1);
    assert_eq!(map.cells[&Pos(0, 0)].z, 0);
    // Undo: the level is gone from the grid AND the state.
    d.undo_last();
    fold_into_table(&mut map, &mut d);
    assert_eq!(map.cells[&Pos(1, 1)].z, 0);
    assert!(d.elev.is_empty());
    // Redo puts it back.
    d.redo_last();
    fold_into_table(&mut map, &mut d);
    assert_eq!(map.cells[&Pos(2, 2)].z, 1);
}

#[test]
fn elev_texels_bias_z_by_64_and_wrap_at_the_extent() {
    let mut e = std::collections::HashMap::new();
    e.insert(Pos(TEX_ORIGIN, TEX_ORIGIN), 2); // first texel
    e.insert(
        Pos(TEX_ORIGIN + TEX_CELLS - 1, TEX_ORIGIN + TEX_CELLS - 1),
        -3,
    ); // last
    e.insert(Pos(TEX_ORIGIN - 1, 0), 5); // outside: dropped
    let d = elev_texel_data(&e);
    assert_eq!(d.len(), (TEX_CELLS as usize) * (TEX_CELLS as usize));
    assert_eq!(d[0], 64 + 2);
    assert_eq!(d[d.len() - 1], 64 - 3);
    assert_eq!(d[1], 64); // untouched texels read level 0
}

#[test]
fn elevation_cliff_lands_in_the_grid_for_the_a_star() {
    // The end-to-end contract: an elevation drag lands in
    // TableMap.cells with z set, so the table's relative-Δz A*
    // (tested in blackletter_table) sees the cliff.
    let mut d = DraftState::default();
    let mut map = empty_map();
    d.commit(|c| c.union_rect(0.0, 0.0, 3.0, 3.0));
    d.commit_elev(|e| {
        for y in 0..3 {
            e.insert(Pos(1, y), 4); // a 20-ft cliff wall at x=1
        }
    });
    fold_into_table(&mut map, &mut d);
    assert_eq!(map.cells[&Pos(1, 0)].z, 4);
    assert_eq!(map.cells[&Pos(1, 1)].z, 4);
}

#[test]
fn eyedropper_reads_imported_walls_without_draft_state() {
    let draft = DraftState::default();
    let mut map = empty_map();
    map.cells.insert(
        Pos(4, 4),
        blackletter_table::grid::Cell {
            blocked: true,
            ..default()
        },
    );
    assert_eq!(sample_cell(Pos(4, 4), &draft, &map), Pick::Wall);
}

#[test]
fn rect_cells_is_inclusive() {
    let c = rect_cells(Pos(2, 3), Pos(0, 1));
    assert_eq!(c.len(), 9);
    assert!(c.contains(&Pos(0, 1)) && c.contains(&Pos(2, 3)));
}

#[test]
fn corridor_is_width_thick_on_the_dominant_axis() {
    let c = corridor_cells(Pos(0, 5), Pos(6, 6), 3);
    // dx=6 > dy=1: horizontal, 3 rows centered on y=5.
    assert!(c.iter().all(|p| (4..=6).contains(&p.1)));
    assert_eq!(c.iter().filter(|p| p.1 == 4).count(), 7);
    // Vertical corridor.
    let c = corridor_cells(Pos(5, 0), Pos(6, 7), 2);
    assert!(c.iter().all(|p| (4..=5).contains(&p.0)));
}

#[test]
fn ghost_tracks_brush_state() {
    let mut d = DraftState::default();
    d.hover = Some(Pos(3, 3));
    assert_eq!(ghost_cells(&d), vec![Pos(3, 3)]);
    d.brush = Brush::Corridor;
    d.width_cells = 3;
    assert_eq!(ghost_cells(&d).len(), 3);
    d.brush = Brush::Polygon;
    d.poly = vec![Pos(0, 0), Pos(4, 0), Pos(4, 4)];
    d.hover = Some(Pos(2, 2));
    let g = ghost_cells(&d);
    // The provisional polygon fills its interior from the FIRST
    // preview (hover joins the contour), not just the last line.
    assert!(g.contains(&Pos(1, 1)) && g.contains(&Pos(3, 1)));
    assert!(g.contains(&Pos(0, 0)), "clicked cells are inside");
    assert!(!g.contains(&Pos(0, 4)), "outside the hypotenuse");
    // One vertex: the clicked cell + hover (no empty ghost).
    d.poly = vec![Pos(7, 7)];
    assert_eq!(ghost_cells(&d), vec![Pos(7, 7), Pos(2, 2)]);
}

#[test]
fn polygon_ghost_matches_the_commit() {
    // The ghost fill (cell centers inside the EXPANDED contour)
    // must equal what the commit carves (to_cells floor cells).
    let poly = [Pos(0, 0), Pos(4, 0), Pos(4, 4), Pos(0, 4)];
    // Hover parked on the last vertex: deduped, so the ghost
    // contour == the commit contour exactly.
    let ghost: std::collections::HashSet<Pos> =
        poly_fill_cells(&poly, Pos(0, 4)).into_iter().collect();
    let mut c = FloorCarver::empty();
    for p in fill_cells(&poly) {
        c.union_rect(
            f64::from(p.0),
            f64::from(p.1),
            f64::from(p.0 + 1),
            f64::from(p.1 + 1),
        );
    }
    let carved: std::collections::HashSet<Pos> = c
        .to_cells()
        .iter()
        .filter(|(_, cell)| !cell.blocked)
        .map(|(p, _)| *p)
        .collect();
    assert_eq!(ghost, carved, "preview == commit");
    // Clicking the four corners of a 5x5 area fills all 25
    // cells: the polygon runs through the clicked cells'
    // centers and boundary cells count.
    assert_eq!(ghost.len(), 25, "a 5x5 cell interior");
    assert!(ghost.contains(&Pos(4, 4)) && ghost.contains(&Pos(0, 0)));
    assert!(
        !ghost.contains(&Pos(-1, 0)) && !ghost.contains(&Pos(5, 0)),
        "outside stays wall"
    );
}

#[test]
fn undo_restores_the_carving() {
    let mut d = DraftState::default();
    d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
    assert!(!d.carver.is_empty());
    d.undo_last();
    assert!(d.carver.is_empty());
}

#[test]
fn fold_then_undo_leaves_no_walls() {
    let mut map = TableMap::sketch();
    let mut d = DraftState::default();
    d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
    fold_into_table(&mut map, &mut d);
    assert!(!map.cells[&Pos(0, 0)].blocked, "interior floor");
    assert!(
        map.cells[&Pos(-1, 0)].blocked,
        "wall ring outside the perimeter"
    );
    d.undo_last();
    fold_into_table(&mut map, &mut d);
    assert!(
        !map.cells[&Pos(-1, 0)].blocked,
        "undo reset the folded bounds"
    );
}

#[test]
fn zone_paint_folds_difficult_and_undo_clears_it() {
    let mut map = TableMap::sketch();
    let mut d = DraftState::default();
    // Paint a 2x1 zone, then carve a room under it.
    d.commit_zones(|z| z.extend([Pos(3, 3), Pos(4, 3)]));
    d.commit(|c| c.union_rect(0.0, 0.0, 6.0, 6.0));
    fold_into_table(&mut map, &mut d);
    assert!(map.cells[&Pos(3, 3)].difficult && map.cells[&Pos(4, 3)].difficult);
    assert!(
        !map.cells[&Pos(0, 0)].difficult,
        "unpainted floor stays normal"
    );
    // Undo the room carve (zones survive: they were committed
    // first, and undo pops the newest snapshot).
    d.undo_last();
    fold_into_table(&mut map, &mut d);
    assert!(
        map.cells[&Pos(3, 3)].difficult,
        "the zone outlives the carve undo"
    );
    assert!(
        !map.cells[&Pos(3, 3)].blocked,
        "the carve's bounds reset to open"
    );
    // Undo the zone paint too.
    d.undo_last();
    fold_into_table(&mut map, &mut d);
    assert!(!map.cells[&Pos(3, 3)].difficult, "undo cleared the zone");
    // Redo puts the zone back.
    d.redo_last();
    fold_into_table(&mut map, &mut d);
    assert!(map.cells[&Pos(3, 3)].difficult, "redo restored the zone");
}

#[test]
fn door_kinds_cycle_and_block_movement_per_kind() {
    // Tab cycle order covers the plan's Portal Snap set.
    let mut k = DoorKind::default();
    let mut seen = vec![k.label()];
    for _ in 0..5 {
        k = k.next();
        seen.push(k.label());
    }
    assert_eq!(
        seen,
        vec![
            "door",
            "double",
            "window",
            "portcullis",
            "secret",
            "archway"
        ]
    );
    assert_eq!(k.next(), DoorKind::Door, "wraps");
    // Foundry semantics: windows/portcullises stop tokens, not
    // sight; the rest are passable.
    assert!(DoorKind::Window.blocks_movement() && DoorKind::Portcullis.blocks_movement());
    assert!(!DoorKind::Door.blocks_movement() && !DoorKind::Secret.blocks_movement());
}

#[test]
fn portal_commit_punches_folds_and_undoes() {
    let mut map = TableMap::sketch();
    let mut d = DraftState::default();
    // Carve a room, then punch a door in its wall.
    d.commit(|c| c.union_rect(0.0, 0.0, 4.0, 4.0));
    d.commit_portal(Portal {
        cell: Pos(-1, 1),
        kind: DoorKind::Door,
    });
    fold_into_table(&mut map, &mut d);
    assert!(
        !map.cells[&Pos(-1, 1)].blocked,
        "a door opens the wall cell"
    );
    // A window in the same cell flips it back to blocked.
    d.commit_portal(Portal {
        cell: Pos(-1, 1),
        kind: DoorKind::Window,
    });
    fold_into_table(&mut map, &mut d);
    assert!(map.cells[&Pos(-1, 1)].blocked, "window blocks movement");
    assert_eq!(d.portals.len(), 1, "re-punching a cell updates the kind");
    // Undo the window, then the door: the cell returns to wall.
    d.undo_last();
    fold_into_table(&mut map, &mut d);
    assert!(!map.cells[&Pos(-1, 1)].blocked, "back to the punched door");
    d.undo_last();
    fold_into_table(&mut map, &mut d);
    assert!(map.cells[&Pos(-1, 1)].blocked, "portal undone: wall again");
}

#[test]
fn sdf_texels_are_r16float() {
    let data = sdf_texel_data(&[0.0, 1.0, -2.5]);
    assert_eq!(data.len(), 6);
    assert_eq!(
        half::f16::from_bits(u16::from_le_bytes([data[2], data[3]])).to_f32(),
        1.0
    );
    assert_eq!(
        half::f16::from_bits(u16::from_le_bytes([data[4], data[5]])).to_f32(),
        -2.5
    );
}
