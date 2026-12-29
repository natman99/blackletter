//! `.dd2vtt` / `.uvtt` map import (plan §3.3 "Universal Map Import").
//!
//! Both formats are JSON documents describing a grid map:
//! - `.uvtt` (Universal VTT, the community standard): `version`,
//!   `initiative`, `grid` (type/size), `objects` (walls as line
//!   segments, doors, portals, lights), `tokens`.
//! - `.dd2vtt` (D&D Beyond / roll20 lineage): `format` version,
//!   `image`, `width`/`height` (pixels), `resolution`/`pixels_per_
//!   meter` (grid PPI), `line_of_sight` (wall polylines), `portals`,
//!   `lights`.
//!
//! One-pass ingestion produces a `ImportedMap`: backdrop reference,
//! grid PPI, wall segments (rasterized to blocked cells for the
//! pathfinder), portals (door links), and lights. Wall rasterization
//! is a supercover line walk: a wall segment blocks every cell its
//! line passes through (corner-touch counts — the pathfinder's no-
//! corner-cutting rule assumes walls seal diagonals).

use serde::Deserialize;

use blackletter_table::grid::{Cell, Pos};

/// What an imported map contributes to the table.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedMap {
    /// Backdrop image filename (resolved relative to the .vtt file's
    /// directory by the caller).
    pub image: String,
    /// Grid cells across (width / PPI).
    pub cells_x: i32,
    pub cells_y: i32,
    /// Pixels per 5-ft grid cell.
    pub ppi: f64,
    /// Rasterized walls (blocked cells).
    pub blocked: Vec<Pos>,
    /// Difficult-terrain cells (from the `blackletter` extension
    /// block's zones: `kind: "difficult_terrain"`).
    pub difficult: Vec<Pos>,
    /// Portals/doors: (a, b) cell pairs the caller links as doors.
    pub portals: Vec<(Pos, Pos)>,
    /// Light sources: center cell + radius in feet.
    pub lights: Vec<LightSource>,
    /// Which format was detected (for the import report).
    pub format: MapFormat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapFormat {
    Dd2vtt,
    Uvtt,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightSource {
    pub at: Pos,
    pub radius_ft: f64,
}

/// Parse either format from JSON text (the caller reads the file;
/// this fn never touches the filesystem).
pub fn parse(text: &str) -> Result<ImportedMap, MapError> {
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| MapError::Json(e.to_string()))?;
    if v.get("format").is_some() || v.get("line_of_sight").is_some() {
        parse_dd2vtt(&v)
    } else if v.get("version").is_some() && v.get("objects").is_some() {
        parse_uvtt(&v)
    } else {
        Err(MapError::UnknownFormat)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MapError {
    #[error("json: {0}")]
    Json(String),
    #[error("not a .dd2vtt or .uvtt document (no format/line_of_sight, no version/objects)")]
    UnknownFormat,
    #[error("missing field: {0}")]
    Missing(&'static str),
    #[error("not a Watabou one-page-dungeon export (no rooms array of rectangles)")]
    NotWatabou,
}

// ---- .dd2vtt ----

#[derive(Deserialize)]
struct Dd2vttDoc {
    #[serde(default)]
    image: String,
    width: f64,
    height: f64,
    #[serde(rename = "pixels_per_meter")]
    ppi: f64,
    #[serde(rename = "line_of_sight", default)]
    walls: Vec<Vec<[f64; 2]>>,
    #[serde(default)]
    portals: Vec<Vec<serde_json::Value>>,
    #[serde(default)]
    lights: Vec<Dd2vttLight>,
}

#[derive(Deserialize)]
struct Dd2vttLight {
    #[serde(rename = "posx")]
    x: f64,
    #[serde(rename = "posy")]
    y: f64,
    #[serde(rename = "range")]
    radius_ft: f64,
}

fn parse_dd2vtt(v: &serde_json::Value) -> Result<ImportedMap, MapError> {
    let doc: Dd2vttDoc =
        serde_json::from_value(v.clone()).map_err(|e| MapError::Json(e.to_string()))?;
    if doc.ppi <= 0.0 {
        return Err(MapError::Missing("pixels_per_meter"));
    }
    let cells_x = (doc.width / doc.ppi).ceil() as i32;
    let cells_y = (doc.height / doc.ppi).ceil() as i32;
    // Same y-flip as the uvtt path: dd2vtt pixel y=0 is the image
    // top, world cell y grows upward.
    let to_cell = |x: f64, y: f64| {
        Pos(
            (x / doc.ppi).floor() as i32,
            cells_y - 1 - (y / doc.ppi).floor() as i32,
        )
    };

    let mut blocked = Vec::new();
    for poly in &doc.walls {
        for seg in poly.windows(2) {
            rasterize(
                to_cell(seg[0][0], seg[0][1]),
                to_cell(seg[1][0], seg[1][1]),
                cells_x,
                cells_y,
                &mut blocked,
            );
        }
    }
    // Real dd2vtt portals are [x1, y1, x2, y2, "door"] — take the
    // first four numbers, ignore the type tag.
    let portals = doc
        .portals
        .iter()
        .filter_map(|p| {
            let n = |i: usize| p.get(i).and_then(|v| v.as_f64());
            match (n(0), n(1), n(2), n(3)) {
                (Some(x1), Some(y1), Some(x2), Some(y2)) => {
                    Some((to_cell(x1, y1), to_cell(x2, y2)))
                }
                _ => None,
            }
        })
        .collect();
    let lights = doc
        .lights
        .iter()
        .map(|l| LightSource {
            at: to_cell(l.x, l.y),
            radius_ft: l.radius_ft,
        })
        .collect();
    Ok(ImportedMap {
        image: doc.image,
        cells_x,
        cells_y,
        ppi: doc.ppi,
        blocked,
        // dd2vtt has no zone vocabulary: difficult terrain only
        // arrives through the uvtt `blackletter` extension block.
        difficult: Vec::new(),
        portals,
        lights,
        format: MapFormat::Dd2vtt,
    })
}

// ---- .uvtt ----

#[derive(Deserialize)]
struct UvttDoc {
    #[serde(default)]
    resolution: UvttResolution,
    #[serde(default)]
    objects: UvttObjects,
    /// Blackletter's own extension block (the community schema
    /// ignores unknown keys; we read ours back). Cells here are
    /// ALREADY world cells (y up) — written by our exporter, not
    /// Foundry — so they take no y-flip.
    #[serde(default, rename = "blackletter")]
    blackletter: BlackletterExt,
}

#[derive(Deserialize, Default)]
struct BlackletterExt {
    #[serde(default)]
    zones: Vec<BlZone>,
}

#[derive(Deserialize)]
struct BlZone {
    /// `difficult_terrain` zones fold into the pathfinder grid;
    /// other kinds (light, effect) ride the inspector only.
    #[serde(default)]
    kind: String,
    #[serde(default)]
    cells: Vec<[i32; 2]>,
}

#[derive(Deserialize, Default)]
struct UvttResolution {
    #[serde(rename = "gridType", default)]
    _grid_type: String,
    #[serde(rename = "gridCellsX", default)]
    cells_x: i32,
    #[serde(rename = "gridCellsY", default)]
    cells_y: i32,
    #[serde(rename = "gridPixelSize", default)]
    ppi: f64,
    #[serde(rename = "map", default)]
    image: String,
}

#[derive(Deserialize, Default)]
struct UvttObjects {
    #[serde(rename = "wall", default)]
    walls: Vec<UvttWall>,
    #[serde(rename = "door", default)]
    doors: Vec<UvttWall>,
    #[serde(rename = "light", default)]
    lights: Vec<UvttLight>,
}

#[derive(Deserialize)]
struct UvttWall {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

#[derive(Deserialize)]
struct UvttLight {
    x: f64,
    y: f64,
    #[serde(rename = "range", default)]
    radius_ft: f64,
}

fn parse_uvtt(v: &serde_json::Value) -> Result<ImportedMap, MapError> {
    let doc: UvttDoc =
        serde_json::from_value(v.clone()).map_err(|e| MapError::Json(e.to_string()))?;
    // uvtt pixel coords are in grid pixels; if gridPixelSize is
    // absent, 1 unit = 1 cell is the community convention.
    let ppi = if doc.resolution.ppi > 0.0 {
        doc.resolution.ppi
    } else {
        1.0
    };
    let cells_x = doc.resolution.cells_x.max(1);
    let cells_y = doc.resolution.cells_y.max(1);
    // uvtt pixel y=0 is the TOP of the image (Foundry convention);
    // world cell y grows UPWARD, and the backdrop quad renders the
    // image's top row at the top of the world. Flip y on import or
    // every wall lands mirrored against the art it belongs to.
    let to_cell = |x: f64, y: f64| {
        Pos(
            (x / ppi).floor() as i32,
            cells_y - 1 - (y / ppi).floor() as i32,
        )
    };

    let mut blocked = Vec::new();
    for w in &doc.objects.walls {
        rasterize(
            to_cell(w.x1, w.y1),
            to_cell(w.x2, w.y2),
            cells_x,
            cells_y,
            &mut blocked,
        );
    }
    // uvtt doors are portals (openable walls): record their
    // endpoints, and do NOT rasterize them into `blocked`. Doors sit
    // in the gaps the wall polylines leave for them — blocking the
    // door cell seals the gap, renders wall mass over the door art,
    // and makes the doorway impassable. Same convention as the
    // dd2vtt path (portals recorded, never blocked) and the Draft
    // door brush (a door opens the wall cell).
    let portals = doc
        .objects
        .doors
        .iter()
        .map(|d| (to_cell(d.x1, d.y1), to_cell(d.x2, d.y2)))
        .collect();
    let lights = doc
        .objects
        .lights
        .iter()
        .map(|l| LightSource {
            at: to_cell(l.x, l.y),
            radius_ft: l.radius_ft,
        })
        .collect();
    let difficult: Vec<Pos> = doc
        .blackletter
        .zones
        .iter()
        .filter(|z| z.kind == "difficult_terrain")
        .flat_map(|z| z.cells.iter().map(|c| Pos(c[0], c[1])))
        .collect();
    Ok(ImportedMap {
        image: doc.resolution.image,
        cells_x,
        cells_y,
        ppi,
        blocked,
        difficult,
        portals,
        lights,
        format: MapFormat::Uvtt,
    })
}

/// Supercover grid walk: block every cell the segment a->b passes
/// through, clamped to the map bounds.
fn rasterize(a: Pos, b: Pos, cx: i32, cy: i32, out: &mut Vec<Pos>) {
    let (mut x0, mut y0) = (a.0, a.1);
    let (x1, y1) = (b.0, b.1);
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if x0 >= 0 && y0 >= 0 && x0 < cx && y0 < cy {
            out.push(Pos(x0, y0));
        }
        if (x0, y0) == (x1, y1) {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
}

/// Convenience: fold an import into a cell map for the pathfinder.
#[must_use]
pub fn to_cells(m: &ImportedMap) -> std::collections::HashMap<Pos, Cell> {
    let mut cells = std::collections::HashMap::new();
    for x in 0..m.cells_x {
        for y in 0..m.cells_y {
            cells.insert(Pos(x, y), Cell::default());
        }
    }
    for p in &m.blocked {
        if let Some(c) = cells.get_mut(p) {
            c.blocked = true;
        }
    }
    for p in &m.difficult {
        if let Some(c) = cells.get_mut(p) {
            c.difficult = true;
        }
    }
    cells
}

// ---- export (plan §4.3 "Universal I/O: full .uvtt / .dd2vtt /
// .df2vtt import & export") ----

/// What draft mode hands the exporter: the carved perimeter (from
/// `FloorCarver::wall_polylines` — the CSG boundary *is* the wall
/// polyline), door segments, lights, and the optional backdrop.
/// Coordinates are in grid pixels (cells * ppi), the same frame the
/// importers emit.
#[derive(Debug, Clone)]
pub struct ExportMap<'a> {
    pub polylines: &'a [Vec<[f64; 2]>],
    pub doors: &'a [([f64; 2], [f64; 2])],
    pub lights: &'a [LightSource],
    /// Semantic zones (world-frame CELLS, y up — our extension
    /// block, not the community schema; the importer reads them
    /// back without a flip). `kind` is e.g. "difficult_terrain".
    pub zones: &'a [BlZoneOut],
    /// Backdrop filename ("" for none — a pure drafted map).
    pub image: &'a str,
    pub cells_x: i32,
    pub cells_y: i32,
    pub ppi: f64,
}

/// One exported zone: kind + world cells (see `ExportMap::zones`).
#[derive(Debug, Clone)]
pub struct BlZoneOut {
    pub kind: String,
    pub cells: Vec<[i32; 2]>,
}

/// Export-side mirror of the import y-flip: world-frame grid pixels
/// (y up, cell c covers [c*ppi, (c+1)*ppi)) -> Foundry frame (y
/// down). Flips the cell index and preserves the offset within the
/// cell, so cell-boundary geometry lands on the exact mirror cell.
#[must_use]
pub fn flip_y(y: f64, cells_y: i32, ppi: f64) -> f64 {
    let c = (y / ppi).floor() as i64;
    let off = y - c as f64 * ppi;
    (i64::from(cells_y) - 1 - c) as f64 * ppi + off
}

/// Render a `.uvtt` (Universal VTT) document. `.df2vtt` is the same
/// contract under DungeonFog's filename; `.dd2vtt` gets its own
/// writer below since its wall encoding is polyline-of-points rather
/// than per-segment objects.
#[must_use]
pub fn to_uvtt(m: &ExportMap) -> String {
    use serde_json::{Map, Value, json};
    let wall_objs: Vec<Value> = m
        .polylines
        .iter()
        .flat_map(|poly| poly.windows(2))
        .map(|seg| {
            json!({
                "x1": seg[0][0], "y1": flip_y(seg[0][1], m.cells_y, m.ppi),
                "x2": seg[1][0], "y2": flip_y(seg[1][1], m.cells_y, m.ppi),
            })
        })
        .collect();
    let door_objs: Vec<Value> = m
        .doors
        .iter()
        .map(|(a, b)| {
            json!({
                "x1": a[0], "y1": flip_y(a[1], m.cells_y, m.ppi),
                "x2": b[0], "y2": flip_y(b[1], m.cells_y, m.ppi),
            })
        })
        .collect();
    let light_objs: Vec<Value> = m
        .lights
        .iter()
        .map(|l| {
            json!({
                "x": (f64::from(l.at.0) + 0.5) * m.ppi,
                "y": flip_y((f64::from(l.at.1) + 0.5) * m.ppi, m.cells_y, m.ppi),
                "range": l.radius_ft,
            })
        })
        .collect();
    let mut resolution = Map::new();
    resolution.insert("gridType".into(), json!("square"));
    resolution.insert("gridCellsX".into(), json!(m.cells_x));
    resolution.insert("gridCellsY".into(), json!(m.cells_y));
    resolution.insert("gridPixelSize".into(), json!(m.ppi));
    if !m.image.is_empty() {
        resolution.insert("map".into(), json!(m.image));
    }
    let mut objects = Map::new();
    objects.insert("wall".into(), Value::Array(wall_objs));
    objects.insert("door".into(), Value::Array(door_objs));
    objects.insert("light".into(), Value::Array(light_objs));
    // Our extension block: zones in WORLD cells (no flip) — the
    // community schema ignores unknown keys, and our importer reads
    // these back (see BlZone).
    let zones: Vec<Value> = m
        .zones
        .iter()
        .map(|z| {
            json!({
                "kind": z.kind,
                "cells": z.cells.iter().map(|c| json!([c[0], c[1]])).collect::<Vec<_>>(),
            })
        })
        .collect();
    let doc = json!({
        "version": 2,
        "resolution": Value::Object(resolution),
        "objects": Value::Object(objects),
        "tokens": [],
        "blackletter": { "zones": zones },
    });
    // preserve_order keeps the key order above (the community
    // reference docs list version/resolution/objects/tokens).
    serde_json::to_string_pretty(&doc).expect("json from primitives never fails")
}

/// Render a `.dd2vtt` document (Dungeondraft/roll20 lineage):
/// `line_of_sight` is an array of point polylines, `portals` are
/// `[x1, y1, x2, y2, "door"]`.
#[must_use]
pub fn to_dd2vtt(m: &ExportMap) -> String {
    use serde_json::{Value, json};
    let fy = |y: f64| flip_y(y, m.cells_y, m.ppi);
    let los: Vec<Vec<[f64; 2]>> = m
        .polylines
        .iter()
        .map(|poly| poly.iter().map(|p| [p[0], fy(p[1])]).collect())
        .collect();
    let portals: Vec<Vec<serde_json::Value>> = m
        .doors
        .iter()
        .map(|(a, b)| {
            vec![
                json!(a[0]),
                json!(fy(a[1])),
                json!(b[0]),
                json!(fy(b[1])),
                json!("door"),
            ]
        })
        .collect();
    let lights: Vec<Value> = m
        .lights
        .iter()
        .map(|l| {
            json!({
                "posx": (f64::from(l.at.0) + 0.5) * m.ppi,
                "posy": fy((f64::from(l.at.1) + 0.5) * m.ppi),
                "range": l.radius_ft,
                "color": "0xffffbb",
                "operation": "Torch",
            })
        })
        .collect();
    let mut doc = serde_json::Map::new();
    doc.insert("format".into(), json!(0));
    doc.insert("image".into(), json!(m.image));
    doc.insert("width".into(), json!(f64::from(m.cells_x) * m.ppi));
    doc.insert("height".into(), json!(f64::from(m.cells_y) * m.ppi));
    doc.insert("pixels_per_meter".into(), json!(m.ppi));
    doc.insert("line_of_sight".into(), json!(los));
    doc.insert("portals".into(), json!(portals));
    doc.insert("lights".into(), json!(lights));
    serde_json::to_string_pretty(&serde_json::Value::Object(doc))
        .expect("json from primitives never fails")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dd2vtt_parses_and_rasterizes() {
        let doc = r#"{
            "format": 1,
            "image": "map.png",
            "width": 100, "height": 100,
            "pixels_per_meter": 10,
            "line_of_sight": [[[0,0],[50,0]]],
            "portals": [[50,0,50,10,"door"]],
            "lights": [{"posx": 25, "posy": 25, "range": 20}]
        }"#;
        let m = parse(doc).unwrap();
        assert_eq!(m.format, MapFormat::Dd2vtt);
        assert_eq!((m.cells_x, m.cells_y, m.ppi), (10, 10, 10.0));
        // Wall along image y=0 (the image TOP) blocks the top cell
        // row: cells_y-1 = 9, not row 0 (the y-flip).
        assert!(m.blocked.contains(&Pos(2, 9)) && m.blocked.contains(&Pos(5, 9)));
        assert!(!m.blocked.contains(&Pos(2, 8)));
        assert_eq!(m.portals.len(), 1);
        assert_eq!(m.lights[0].radius_ft, 20.0);
        let cells = to_cells(&m);
        assert!(cells[&Pos(2, 9)].blocked && !cells[&Pos(2, 8)].blocked);
    }

    #[test]
    fn uvtt_parses_walls_and_doors() {
        let doc = r#"{
            "version": 2,
            "resolution": {"gridType": "square", "gridCellsX": 20, "gridCellsY": 20,
                           "gridPixelSize": 1, "map": "art.png"},
            "objects": {
                "wall": [{"x1": 0, "y1": 5, "x2": 4, "y2": 5}],
                "door": [{"x1": 5, "y1": 5, "x2": 6, "y2": 5}],
                "light": [{"x": 2, "y": 2, "range": 30}]
            }
        }"#;
        let m = parse(doc).unwrap();
        assert_eq!(m.format, MapFormat::Uvtt);
        // Image y=5 in a 20-row map mirrors to cell y=14 (the flip).
        assert!(m.blocked.contains(&Pos(2, 14)));
        assert_eq!(m.portals, vec![(Pos(5, 14), Pos(6, 14))]);
        assert_eq!(m.lights[0].radius_ft, 30.0);
    }

    #[test]
    fn import_flips_y_so_walls_match_the_art() {
        // The bug this pins: a wall drawn at the image's top edge
        // (pixel y=0) must block the TOP cell row (cells_y-1), which
        // is where the backdrop renders that edge. Unflipped, the
        // blocked cells were mirrored against the art: invisible
        // walls blocked walkable tiles and vice versa.
        let doc = r#"{
            "version": 2,
            "resolution": {"gridType": "square", "gridCellsX": 4, "gridCellsY": 3,
                           "gridPixelSize": 50, "map": "art.png"},
            "objects": {
                "wall": [{"x1": 0, "y1": 0, "x2": 200, "y2": 0}],
                "light": [{"x": 25, "y": 25, "range": 5}]
            }
        }"#;
        let m = parse(doc).unwrap();
        assert!(
            m.blocked.contains(&Pos(1, 2)),
            "top-edge wall blocks the top row"
        );
        assert!(!m.blocked.contains(&Pos(1, 0)));
        // Light at image (25,25) = cell (0,0) of the image = world cell (0, 2).
        assert_eq!(m.lights[0].at, Pos(0, 2));
    }

    #[test]
    fn unknown_format_rejected() {
        assert!(parse(r#"{"hello": 1}"#).is_err());
    }

    #[test]
    fn uvtt_blackletter_zones_fold_into_difficult_cells() {
        // The extension block carries world cells (y up, no flip):
        // the rubble zone must land on exactly those cells and set
        // Cell::difficult through to_cells.
        let doc = r#"{
            "version": 2,
            "resolution": {"gridType": "square", "gridCellsX": 4, "gridCellsY": 4,
                           "gridPixelSize": 50, "map": "art.png"},
            "objects": {},
            "blackletter": {
                "zones": [
                    {"kind": "difficult_terrain", "cells": [[1, 2], [2, 2]]},
                    {"kind": "light", "cells": [[0, 0]]}
                ]
            }
        }"#;
        let m = parse(doc).unwrap();
        assert_eq!(m.difficult, vec![Pos(1, 2), Pos(2, 2)]);
        let cells = to_cells(&m);
        assert!(cells[&Pos(1, 2)].difficult && cells[&Pos(2, 2)].difficult);
        assert!(
            !cells[&Pos(0, 0)].difficult,
            "non-terrain zones stay out of the grid"
        );
    }

    #[test]
    fn uvtt_export_round_trips() {
        let walls = vec![vec![
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, 5.0],
            [0.0, 5.0],
            [0.0, 0.0],
        ]];
        let doors = vec![([2.0, 0.0], [3.0, 0.0])];
        let lights = vec![LightSource {
            at: Pos(1, 1),
            radius_ft: 30.0,
        }];
        let zones = vec![BlZoneOut {
            kind: "difficult_terrain".into(),
            cells: vec![[2, 2], [3, 2]],
        }];
        let m = ExportMap {
            polylines: &walls,
            doors: &doors,
            lights: &lights,
            zones: &zones,
            image: "art.png",
            cells_x: 5,
            cells_y: 5,
            ppi: 1.0,
        };
        let text = to_uvtt(&m);
        let back = parse(&text).unwrap();
        assert_eq!(back.format, MapFormat::Uvtt);
        assert_eq!(back.image, "art.png");
        // Perimeter of a 5x5 box blocks its edge cells.
        assert!(back.blocked.contains(&Pos(2, 0)));
        assert!(back.blocked.contains(&Pos(0, 3)));
        assert!(!back.blocked.contains(&Pos(2, 2)), "interior stays open");
        assert_eq!(back.portals.len(), 1);
        assert_eq!(back.lights[0].radius_ft, 30.0);
        // The extension block round-trips: world cells, no flip.
        assert_eq!(back.difficult, vec![Pos(2, 2), Pos(3, 2)]);
    }

    #[test]
    fn dd2vtt_export_round_trips() {
        let walls = vec![vec![[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]]];
        let doors = vec![([50.0, 0.0], [50.0, 10.0])];
        let lights = vec![LightSource {
            at: Pos(2, 2),
            radius_ft: 20.0,
        }];
        let m = ExportMap {
            polylines: &walls,
            doors: &doors,
            lights: &lights,
            zones: &[],
            image: "",
            cells_x: 10,
            cells_y: 10,
            ppi: 10.0,
        };
        let text = to_dd2vtt(&m);
        let back = parse(&text).unwrap();
        assert_eq!(back.format, MapFormat::Dd2vtt);
        assert_eq!((back.cells_x, back.cells_y), (10, 10));
        assert!(back.blocked.contains(&Pos(5, 0)));
        assert_eq!(back.portals.len(), 1);
        assert_eq!(back.lights[0].radius_ft, 20.0);
    }
}
