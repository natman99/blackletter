//! Donjon random-dungeon JSON import (plan §4.3 "Donjon & Watabou
//! JSON importers").
//!
//! Pinned against a real export (`tests/fixtures/donjon.json`).
//! Donjon's state export is a direct cell grid — far friendlier than
//! the HTML view:
//!
//! ```text
//! { "cell_bit": {name: mask, ...},          // self-describing bit table
//!   "cells": [[u32; cols]; rows],           // row 0 = TOP of the map
//!   "rooms": [{id, row, col, width, height, doors: {dir: [{row, col,
//!             type, out_id?, secret?}]}, ...}],
//!   "stairs": [{row, col, key: "up"|"down", dir}],
//!   "settings": {"cell_size": 16, ...} }
//! ```
//!
//! The `cell_bit` table is read from the document itself rather
//! than hardcoded, so a Donjon version that reshuffles masks keeps
//! working. Known bits map to the table model:
//!
//! - `room` / `corridor` → floor; `block` → wall; `nothing` → void.
//! - `door` / `locked` / `secret` / `portcullis` / `arch` /
//!   `aperture` → floor + a portal entry (locked/secret stay closed
//!   to players but are carved: the DM opens them).
//! - `stair_up` / `stair_down` → floor with `Cell.z` ±1 (feeds the
//!   Δz-aware A*).
//! - `perimeter` → wall (blocked).
//! - `room_id`/`label` nibbles are ignored here — room binding to
//!   Shale `^id` blocks is draft-mode work, not import.
//!
//! Row orientation: Donjon's row 0 is the *top* of the printed map;
//! the table model is y-up, so rows are flipped on ingest.

use blackletter_table::grid::{Cell, Pos};
use serde::Deserialize;

use crate::io::MapError;

#[derive(Debug, Clone, Deserialize)]
struct DonjonDoc {
    cell_bit: std::collections::HashMap<String, u64>,
    cells: Vec<Vec<u64>>,
    #[serde(default)]
    stairs: Vec<DonjonStair>,
}

#[derive(Debug, Clone, Deserialize)]
struct DonjonStair {
    row: usize,
    col: usize,
    key: String,
}

/// A Donjon dungeon folded into the table model.
#[derive(Debug, Clone)]
pub struct DonjonMap {
    /// Pathfinder cells, keyed from (0,0); y is flipped so Donjon's
    /// row 0 (map top) is the highest y.
    pub cells: std::collections::HashMap<Pos, Cell>,
    /// Portal pairs from door/locked/secret/portcullis cells.
    pub portals: Vec<(Pos, Pos)>,
    pub cells_x: i32,
    pub cells_y: i32,
}

impl DonjonDoc {
    fn bit(&self, name: &str) -> u64 {
        self.cell_bit.get(name).copied().unwrap_or(0)
    }
}

/// Parse a Donjon dungeon export.
pub fn parse(text: &str) -> Result<DonjonMap, MapError> {
    let doc: DonjonDoc = serde_json::from_str(text).map_err(|e| MapError::Json(e.to_string()))?;
    if doc.cells.is_empty() || doc.cell_bit.is_empty() {
        return Err(MapError::UnknownFormat);
    }
    let rows = doc.cells.len() as i32;
    let cols = doc.cells[0].len() as i32;

    let b_room = doc.bit("room");
    let b_corridor = doc.bit("corridor");
    // block/perimeter need no binding: everything outside `open`
    // below is blocked, whatever bit it carries.
    let b_door = doc.bit("door");
    let b_locked = doc.bit("locked");
    let b_secret = doc.bit("secret");
    let b_portcullis = doc.bit("portcullis");
    let b_arch = doc.bit("arch");
    let b_aperture = doc.bit("aperture");
    let b_up = doc.bit("stair_up");
    let b_down = doc.bit("stair_down");

    let open = b_room
        | b_corridor
        | b_door
        | b_locked
        | b_secret
        | b_portcullis
        | b_arch
        | b_aperture
        | b_up
        | b_down;

    let mut cells = std::collections::HashMap::new();
    let mut portals = Vec::new();
    for (ry, row) in doc.cells.iter().enumerate() {
        // Flip: Donjon row 0 is the top; our y grows upward.
        let y = rows - 1 - ry as i32;
        for (cx, &v) in row.iter().enumerate() {
            let at = Pos(cx as i32, y);
            let mut cell = Cell::default();
            if v & open == 0 {
                // nothing / block / perimeter (and any unknown-only
                // bit): not walkable.
                cell.blocked = true;
            }
            if v & (b_up | b_down) != 0 {
                cell.z = if v & b_up != 0 { 1 } else { -1 };
            }
            if v & (b_door | b_locked | b_secret | b_portcullis) != 0 {
                // Portal: link to the open neighbor across the door
                // (the door cell itself is open floor).
                let pair = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                    .iter()
                    .filter_map(|(dx, dy)| {
                        let n = Pos(at.0 + dx, at.1 + dy);
                        doc.cells
                            .get((rows - 1 - n.1) as usize)?
                            .get(n.0 as usize)
                            .map(|nv| (n, *nv))
                    })
                    .find(|(n, nv)| *nv & open != 0 && *n != at)
                    .map(|(n, _)| n);
                if let Some(other) = pair {
                    portals.push((at, other));
                }
            }
            cells.insert(at, cell);
        }
    }

    // Stairs from the top-level list too (some exports mark cells,
    // some only list stairs): set z where the cell list missed it.
    for s in &doc.stairs {
        if s.row < doc.cells.len() && s.col < doc.cells[0].len() {
            let at = Pos(s.col as i32, rows - 1 - s.row as i32);
            if let Some(c) = cells.get_mut(&at) {
                c.z = if s.key == "up" { 1 } else { -1 };
            }
        }
    }

    Ok(DonjonMap {
        cells,
        portals,
        cells_x: cols,
        cells_y: rows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../tests/fixtures/donjon.json");

    #[test]
    fn fixture_grid_folds_to_cells() {
        let m = parse(FIXTURE).unwrap();
        assert_eq!((m.cells_x, m.cells_y), (51, 65));
        assert_eq!(m.cells.len(), (51 * 65) as usize);
        // Row 0 of the export (top) is mostly nothing: at y=64 the
        // first cells are void.
        assert!(m.cells[&Pos(0, 64)].blocked);
        // Somewhere in the middle there is open floor and a door.
        let open = m.cells.values().filter(|c| !c.blocked).count();
        assert!(open > 500, "a 51x65 dungeon has plenty of floor ({open})");
        assert!(!m.portals.is_empty(), "doors become portals");
        assert!(m.cells.values().any(|c| c.z != 0), "stairs set z");
    }

    #[test]
    fn row_flip_puts_top_row_at_max_y() {
        // Hand-built: row 0 has a room at col 0; row 1 is empty.
        let doc = r#"{
            "cell_bit": {"room": 2, "nothing": 0},
            "cells": [[2, 0], [0, 0]],
            "stairs": []
        }"#;
        let m = parse(doc).unwrap();
        assert!(!m.cells[&Pos(0, 1)].blocked, "export row 0 -> y=1 (top)");
        assert!(m.cells[&Pos(0, 0)].blocked);
    }

    #[test]
    fn unknown_format_rejected() {
        assert!(parse(r#"{"hello": 1}"#).is_err());
        assert!(parse(r#"{"cell_bit": {}, "cells": []}"#).is_err());
    }
}
