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

use crate::grid::{Cell, Pos};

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
    let to_cell = |x: f64, y: f64| Pos((x / doc.ppi).floor() as i32, (y / doc.ppi).floor() as i32);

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
        .map(|l| LightSource { at: to_cell(l.x, l.y), radius_ft: l.radius_ft })
        .collect();
    Ok(ImportedMap {
        image: doc.image,
        cells_x,
        cells_y,
        ppi: doc.ppi,
        blocked,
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
    let ppi = if doc.resolution.ppi > 0.0 { doc.resolution.ppi } else { 1.0 };
    let to_cell = |x: f64, y: f64| Pos((x / ppi).floor() as i32, (y / ppi).floor() as i32);
    let cells_x = doc.resolution.cells_x.max(1);
    let cells_y = doc.resolution.cells_y.max(1);

    let mut blocked = Vec::new();
    for w in doc.objects.walls.iter().chain(doc.objects.doors.iter()) {
        rasterize(to_cell(w.x1, w.y1), to_cell(w.x2, w.y2), cells_x, cells_y, &mut blocked);
    }
    // uvtt doors are portals (openable walls): record their endpoints.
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
        .map(|l| LightSource { at: to_cell(l.x, l.y), radius_ft: l.radius_ft })
        .collect();
    Ok(ImportedMap {
        image: doc.resolution.image,
        cells_x,
        cells_y,
        ppi,
        blocked,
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
    cells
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
        // Wall along y=0 from x=0..50 blocks cells (0..5, 0).
        assert!(m.blocked.contains(&Pos(2, 0)) && m.blocked.contains(&Pos(5, 0)));
        assert!(!m.blocked.contains(&Pos(2, 1)));
        assert_eq!(m.portals.len(), 1);
        assert_eq!(m.lights[0].radius_ft, 20.0);
        let cells = to_cells(&m);
        assert!(cells[&Pos(2, 0)].blocked && !cells[&Pos(2, 1)].blocked);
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
        assert!(m.blocked.contains(&Pos(2, 5)));
        assert_eq!(m.portals, vec![(Pos(5, 5), Pos(6, 5))]);
        assert_eq!(m.lights[0].radius_ft, 30.0);
    }

    #[test]
    fn unknown_format_rejected() {
        assert!(parse(r#"{"hello": 1}"#).is_err());
    }
}
