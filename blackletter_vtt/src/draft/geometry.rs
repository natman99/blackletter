//! Brush geometry: rect/corridor/polygon cell sets and the
//! eyedropper's cell sample.

use blackletter_table::grid::Pos;

use super::state::{DoorKind, DraftState};
use crate::mapload::TableMap;

#[must_use]
pub fn rect_cells(a: Pos, b: Pos) -> Vec<Pos> {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    (y0..=y1)
        .flat_map(|y| (x0..=x1).map(move |x| Pos(x, y)))
        .collect()
}

/// Corridor cells: the dominant-axis span, `width` cells thick,
/// centered on the start cell's row/column.
#[must_use]
pub fn corridor_cells(start: Pos, end: Pos, width: i32) -> Vec<Pos> {
    let width = width.max(1);
    let dx = (end.0 - start.0).abs();
    let dy = (end.1 - start.1).abs();
    if dx >= dy {
        let (x0, x1) = (start.0.min(end.0), start.0.max(end.0));
        let y0 = start.1 - width / 2;
        (y0..y0 + width)
            .flat_map(|y| (x0..=x1).map(move |x| Pos(x, y)))
            .collect()
    } else {
        let (y0, y1) = (start.1.min(end.1), start.1.max(end.1));
        let x0 = start.0 - width / 2;
        (y0..=y1)
            .flat_map(|y| (x0..x0 + width).map(move |x| Pos(x, y)))
            .collect()
    }
}

/// What the eyedropper (`i`) reads at a cell. Pure (draft state +
/// folded grid in, decision out) so the priority order is testable
/// without a window. Priority: portal > zone > carved floor >
/// imported wall > empty — a portal cell is also carved floor, and a
/// zone may sit on floor, so the most specific reading wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    /// A committed portal of this kind: adopt Door + the kind.
    Portal(DoorKind),
    /// Painted difficult terrain: adopt Zone.
    Zone,
    /// Carved floor: adopt Room.
    Floor,
    /// Blocked cell (imported wall or the carving's wall ring):
    /// no brush reproduces a wall directly (walls are the carve
    /// perimeter) — keep the current brush, report only.
    Wall,
    /// Nothing there: keep the current brush, report only.
    Empty,
}

impl Pick {
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Pick::Portal(k) => k.label(),
            Pick::Zone => "zone",
            Pick::Floor => "floor",
            Pick::Wall => "wall",
            Pick::Empty => "empty",
        }
    }
}

#[must_use]
pub fn sample_cell(cell: Pos, draft: &DraftState, map: &TableMap) -> Pick {
    if let Some(p) = draft.portals.iter().find(|p| p.cell == cell) {
        return Pick::Portal(p.kind);
    }
    if draft.zones.contains(&cell) {
        return Pick::Zone;
    }
    if draft
        .carver
        .covers(f64::from(cell.0) + 0.5, f64::from(cell.1) + 0.5)
    {
        return Pick::Floor;
    }
    if map.cells.get(&cell).is_some_and(|c| c.blocked) {
        return Pick::Wall;
    }
    Pick::Empty
}

/// The provisional polygon (vertices + hover, closed) filled to
/// cells.
///
/// Vertices are the CLICKED CELLS; the polygon runs through their
/// centers, and a cell is filled iff its center is inside OR on the
/// boundary. So clicking the four corners of a 5×5 area fills all 25
/// cells — the boundary cells count, which is what "click corners,
/// the middle fills" means. The commit carves exactly these cells
/// (as unit rects), so preview == commit by construction.
#[must_use]
pub fn poly_fill_cells(poly: &[Pos], hover: Pos) -> Vec<Pos> {
    match poly.len() {
        // One vertex: nothing encloses yet — show the clicked cell
        // and the hover cell (the old code returned an empty ghost,
        // which read as "the brush does nothing until the 2nd click").
        0 => Vec::new(),
        1 => vec![poly[0], hover],
        // Two or more vertices + hover close to a fillable polygon.
        _ => {
            let mut verts: Vec<Pos> = poly.iter().copied().collect();
            // Hover equal to the last vertex (pointer parked on it):
            // a duplicate vertex makes a zero-length edge.
            if verts.last() != Some(&hover) {
                verts.push(hover);
            }
            fill_cells(&verts)
        }
    }
}

/// Rasterize: cells whose centers are inside-or-on the polygon
/// through the clicked cells' centers.
pub(super) fn fill_cells(verts: &[Pos]) -> Vec<Pos> {
    // Contour through cell CENTERS (integer cell + 0.5).
    let contour: Vec<[f64; 2]> = verts
        .iter()
        .map(|p| [f64::from(p.0) + 0.5, f64::from(p.1) + 0.5])
        .collect();
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for p in verts {
        x0 = x0.min(p.0);
        y0 = y0.min(p.1);
        x1 = x1.max(p.0);
        y1 = y1.max(p.1);
    }
    let mut out = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let (cx, cy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            if winding_inside(&contour, cx, cy) || on_boundary(&contour, cx, cy) {
                out.push(Pos(x, y));
            }
        }
    }
    out
}

/// Point-on-segment test (epsilon-tolerant): a cell center lying
/// exactly on a polygon edge counts as inside, so the clicked
/// boundary cells fill. Without this the half-open winding rule
/// drops some boundary cells and keeps others — the asymmetric
/// "it filled half the ring" bug.
fn on_boundary(contour: &[[f64; 2]], x: f64, y: f64) -> bool {
    let n = contour.len();
    for i in 0..n {
        let [ax, ay] = contour[i];
        let [bx, by] = contour[(i + 1) % n];
        let cross = (bx - ax) * (y - ay) - (x - ax) * (by - ay);
        if cross.abs() > 1e-9 {
            continue;
        }
        let dot = (x - ax) * (bx - ax) + (y - ay) * (by - ay);
        let len2 = (bx - ax) * (bx - ax) + (by - ay) * (by - ay);
        if dot >= -1e-9 && dot <= len2 + 1e-9 {
            return true;
        }
    }
    false
}

/// Winding-number point-in-polygon (nonzero rule), closed contour.
fn winding_inside(contour: &[[f64; 2]], x: f64, y: f64) -> bool {
    let mut w = 0i32;
    let n = contour.len();
    for i in 0..n {
        let [x0, y0] = contour[i];
        let [x1, y1] = contour[(i + 1) % n];
        if y0 <= y {
            if y1 > y && left_of(&[x0, y0], &[x1, y1], x, y) > 0.0 {
                w += 1;
            }
        } else if y1 <= y && left_of(&[x0, y0], &[x1, y1], x, y) < 0.0 {
            w -= 1;
        }
    }
    w != 0
}

fn left_of(a: &[f64; 2], b: &[f64; 2], x: f64, y: f64) -> f64 {
    (b[0] - a[0]) * (y - a[1]) - (x - a[0]) * (b[1] - a[1])
}
