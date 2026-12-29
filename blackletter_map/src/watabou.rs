//! Watabou One Page Dungeon JSON import (plan §4.3 "Donjon &
//! Watabou JSON importers").
//!
//! Pinned against a real export (`tests/fixtures/watabou.json`,
//! OPD 1.2.7 "Infected Abbey of the Raven Priest"). The actual
//! schema (the generator's web "Export" writes this):
//!
//! ```text
//! { "version": "1.2.7", "title": str, "story": str,
//!   "rects":  [{x, y, w, h, rotunda?, ending?}],   // CELL units, signed
//!   "doors":  [{x, y, dir: {x, y}, type: int}],    // door cell + facing
//!   "water":  [{x, y}],                            // water cells
//!   "columns": [{x, y}], "notes": [{text, ref, pos}] }
//! ```
//!
//! Coordinates are already in grid cells (integers, may be negative
//! — the generator centers the page on the origin), so no scale
//! factor is needed; the importer normalizes the extent to (0,0).
//!
//! Conversion: each rect unions into the [`FloorCarver`]; each door
//! cell is unioned as floor (it bridges rooms) and recorded as a
//! portal pair along its `dir` axis; water cells are surfaced for
//! the caller to paint `FloorStyle::Water` tile metadata. Door
//! `type` ints are preserved verbatim but not interpreted — the
//! generator's type table is not documented, and guessing semantics
//! (secret? portal? stair?) would bake in wrong rules.

use blackletter_table::grid::Pos;
use serde::Deserialize;

use crate::csg::FloorCarver;
use crate::io::MapError;

#[derive(Debug, Clone, Deserialize)]
struct WatabouDoc {
    #[serde(default)]
    rects: Vec<WatabouRect>,
    #[serde(default)]
    doors: Vec<WatabouDoor>,
    #[serde(default)]
    water: Vec<WatabouPoint>,
    #[serde(default)]
    #[allow(dead_code)]
    columns: Vec<WatabouPoint>,
}

#[derive(Debug, Clone, Deserialize)]
struct WatabouRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

#[derive(Debug, Clone, Deserialize)]
struct WatabouDoor {
    x: i32,
    y: i32,
    dir: WatabouPoint,
    #[serde(default)]
    #[allow(dead_code)]
    r#type: i32,
}

#[derive(Debug, Clone, Deserialize)]
struct WatabouPoint {
    x: i32,
    y: i32,
}

/// A Watabou dungeon folded into the table model, normalized so the
/// extent starts at cell (0,0).
#[derive(Debug, Clone)]
pub struct WatabouMap {
    pub carver: FloorCarver,
    /// Door cells with the two cells they connect (along `dir`).
    pub doors: Vec<(Pos, Pos, Pos)>,
    /// Water cells (paint `FloorStyle::Water` + difficult terrain).
    pub water: Vec<Pos>,
    /// Grid extent in cells.
    pub cells_x: i32,
    pub cells_y: i32,
}

/// Parse a Watabou OPD export. `Err(NotWatabou)` unless the document
/// has a non-empty `rects` array.
pub fn parse(text: &str) -> Result<WatabouMap, MapError> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| MapError::Json(e.to_string()))?;
    if !v.get("rects").is_some_and(|r| r.is_array()) {
        return Err(MapError::NotWatabou);
    }
    let doc: WatabouDoc = serde_json::from_value(v).map_err(|e| MapError::Json(e.to_string()))?;
    if doc.rects.is_empty() {
        return Err(MapError::NotWatabou);
    }

    // Normalize: OPD coords are signed cell units centered on the
    // page origin; the table model wants 0..cells.
    let min_x = doc.rects.iter().map(|r| r.x).min().unwrap();
    let min_y = doc.rects.iter().map(|r| r.y).min().unwrap();
    let shift = |x: i32, y: i32| Pos(x - min_x, y - min_y);

    let mut carver = FloorCarver::empty();
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    for r in &doc.rects {
        if r.w <= 0 || r.h <= 0 {
            continue;
        }
        let a = shift(r.x, r.y);
        carver.union_rect(
            f64::from(a.0),
            f64::from(a.1),
            f64::from(a.0 + r.w),
            f64::from(a.1 + r.h),
        );
        max_x = max_x.max(a.0 + r.w);
        max_y = max_y.max(a.1 + r.h);
    }

    // Doors: the door cell itself is floor (it sits in the gap
    // between rects); the portal runs one cell each way along the
    // door's facing axis.
    let doors = doc
        .doors
        .iter()
        .map(|d| {
            let at = shift(d.x, d.y);
            carver.union_rect(
                f64::from(at.0),
                f64::from(at.1),
                f64::from(at.0 + 1),
                f64::from(at.1 + 1),
            );
            let (dx, dy) = (d.dir.x.signum(), d.dir.y.signum());
            (at, Pos(at.0 - dx, at.1 - dy), Pos(at.0 + dx, at.1 + dy))
        })
        .collect();

    let water = doc.water.iter().map(|p| shift(p.x, p.y)).collect();

    Ok(WatabouMap {
        carver,
        doors,
        water,
        // Shifted coords start at 0, so the extent is the max.
        cells_x: max_x,
        cells_y: max_y,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real export, OPD 1.2.7 (committed fixture — repo-local test
    // asset, no external state).
    const FIXTURE: &str = include_str!("../tests/fixtures/watabou.json");

    #[test]
    fn fixture_parses_and_covers_a_room() {
        let m = parse(FIXTURE).unwrap();
        assert_eq!(m.cells_x, 49, "x extent -14..35 normalized");
        assert_eq!(m.cells_y, 37, "y extent -23..14 normalized");
        assert!(!m.carver.is_empty());
        // The first rect (x -2..3, y 1..5) shifts to (12..17, 24..28).
        assert!(m.carver.covers(12.5, 24.5));
        // Every door cell is floor.
        for (at, _, _) in &m.doors {
            assert!(
                m.carver
                    .covers(f64::from(at.0) + 0.5, f64::from(at.1) + 0.5)
            );
        }
        assert_eq!(m.doors.len(), 57);
        assert_eq!(m.water.len(), 387);
    }

    #[test]
    fn unknown_json_is_rejected_not_guessed() {
        assert!(parse(r#"{"hello": 1}"#).is_err());
        assert!(parse(r#"{"rects": []}"#).is_err());
        // The old guessed shape (rooms/doors-as-rects) must NOT parse.
        assert!(parse(r#"{"rooms": [{"x": 0, "y": 0, "w": 1, "h": 1}]}"#).is_err());
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let doc = r#"{
            "version": "9.9.9",
            "rects": [{"x": 0, "y": 0, "w": 2, "h": 2, "rotunda": true, "brand_new": 1}],
            "doors": [], "water": [], "mystery": {}
        }"#;
        let m = parse(doc).unwrap();
        assert_eq!((m.cells_x, m.cells_y), (2, 2));
        assert!(m.carver.covers(1.5, 1.5));
    }
}
