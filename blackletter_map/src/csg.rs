//! Boolean floor carving (plan §4.3 "Boolean Floor Carving"): drag
//! rooms/corridors/polygons to union walkable floor space; `Alt`
//! subtracts pillars, alcoves, or caves. The outer perimeter *is*
//! the `.uvtt` wall polyline.
//!
//! Coordinates are in **cell units** (1 unit = one 5-ft grid cell),
//! f64. Grid snapping is the caller's job (draft mode snaps to 5 ft,
//! `Ctrl` for 2.5 ft/freeform) — the carver is geometry-honest and
//! accepts any finite polygon. `i_overlay` handles self-intersection
//! and holes; we use the NonZero fill rule so overlapping drags
//! merge cleanly.
//!
//! Two consumption paths:
//! - [`FloorCarver::to_cells`] folds the carving into the
//!   pathfinder's cell map (floor cells walkable, bounding-box
//!   exterior blocked).
//! - [`FloorCarver::wall_polylines`] emits the outer contours as
//!   wall polylines for `.uvtt`/`.dd2vtt` export — no re-derivation,
//!   the CSG boundary *is* the wall.

use std::collections::HashMap;

use blackletter_table::grid::{Cell, Pos};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::float::single::SingleFloatOverlay;
use i_overlay::i_shape::float::area::Area as _;

/// A point in cell units.
pub type Pt = [f64; 2];
/// A closed polygon contour (implicitly closed; first != last is
/// fine either way — `i_overlay` auto-closes).
pub type Contour = Vec<Pt>;
/// A shape: outer contour first, then holes (the `i_overlay`
/// convention after extraction).
pub type Shape = Vec<Contour>;

/// The carving state: a stack of boolean ops over floor polygons.
#[derive(Debug, Clone, Default)]
pub struct FloorCarver {
    shapes: Vec<Shape>,
}

impl FloorCarver {
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Union a rectangle given by opposite corners (cell coords).
    /// Half-open semantics don't matter — polygons are closed areas.
    pub fn union_rect(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let (x0, x1) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        let (y0, y1) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        self.union_polygon(&vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
    }

    /// Union a polygon into the floor (the `r`/`c`/`p` brushes).
    pub fn union_polygon(&mut self, contour: &Contour) {
        if contour.len() < 3 {
            return; // degenerate: a line/point carves nothing
        }
        if self.shapes.is_empty() {
            // First drag: seed the carving (overlay against an empty
            // subject would yield nothing).
            self.shapes = vec![vec![contour.clone()]];
        } else {
            self.shapes = self
                .shapes
                .overlay(contour, OverlayRule::Union, FillRule::NonZero);
        }
    }

    /// Subtract a polygon (the `Alt` drag: pillars, alcoves, caves).
    /// Subtraction never adds floor — a subtract shape poking through
    /// a wall only cuts inside the existing floor.
    pub fn subtract_polygon(&mut self, contour: &Contour) {
        if contour.len() < 3 || self.shapes.is_empty() {
            return;
        }
        self.shapes = self
            .shapes
            .overlay(contour, OverlayRule::Difference, FillRule::NonZero);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty()
    }

    /// The carved floor shapes (outer contour + holes per shape).
    #[must_use]
    pub fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    /// Total floor area in cells^2 (for the live `30 x 20 ft`-style
    /// readout: area * 25 = sq ft).
    #[must_use]
    pub fn area_cells2(&self) -> f64 {
        self.shapes
            .iter()
            .map(|shape| shape.iter().map(|c| c.area()).sum::<f64>())
            .sum()
    }

    /// Axis-aligned bounds in cell units, if anything is carved.
    #[must_use]
    pub fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
        let mut min = f64::MAX;
        let mut max = f64::MIN;
        let mut min_y = f64::MAX;
        let mut max_y = f64::MIN;
        let mut any = false;
        for shape in &self.shapes {
            for contour in shape {
                for &[x, y] in contour {
                    any = true;
                    min = min.min(x);
                    max = max.max(x);
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
        }
        if any {
            Some((
                min.floor() as i32,
                min_y.floor() as i32,
                max.ceil() as i32,
                max_y.ceil() as i32,
            ))
        } else {
            None
        }
    }

    /// Fold the carving into the pathfinder's cell map: a cell is
    /// walkable iff its center is strictly inside the floor (NonZero
    /// rule, so holes and subtractions cut it out). The scan box is
    /// the carving's bounds grown by one cell so the WALL cells just
    /// outside the perimeter are included and blocked — the carved
    /// perimeter seals the dungeon.
    #[must_use]
    pub fn to_cells(&self) -> HashMap<Pos, Cell> {
        let mut cells = HashMap::new();
        let Some((x0, y0, x1, y1)) = self.bounds() else {
            return cells;
        };
        for x in x0 - 1..=x1 {
            for y in y0 - 1..=y1 {
                let mut cell = Cell::default();
                if !self.covers(f64::from(x) + 0.5, f64::from(y) + 0.5) {
                    cell.blocked = true;
                }
                cells.insert(Pos(x, y), cell);
            }
        }
        cells
    }

    /// Point-in-floor test (winding number over each shape's
    /// contours: outer CCW contributes +1 per crossing, holes are
    /// extracted CW and cancel to 0 — a ray-crossing test would
    /// wrongly count holes as inside).
    #[must_use]
    pub fn covers(&self, x: f64, y: f64) -> bool {
        let mut winding = 0i32;
        for shape in &self.shapes {
            // Per-shape test: a point in shape A but outside shape B
            // is still floor, so test shapes independently.
            let mut w = 0i32;
            for contour in shape {
                w += winding_of(contour, x, y);
            }
            if w != 0 {
                winding = 1;
                break;
            }
        }
        winding != 0
    }

    /// The outer contours as wall polylines — the `.uvtt` wall
    /// export. Holes (pillars) are emitted too: a pillar is a terrain
    /// wall, and the plan's export round-trip must keep it.
    #[must_use]
    pub fn wall_polylines(&self) -> Vec<Contour> {
        self.shapes
            .iter()
            .flat_map(|shape| shape.iter().cloned())
            .collect()
    }
}

/// Signed winding number of `p` around the closed contour.
fn winding_of(contour: &Contour, x: f64, y: f64) -> i32 {
    let mut w = 0i32;
    let n = contour.len();
    for i in 0..n {
        let [x0, y0] = contour[i];
        let [x1, y1] = contour[(i + 1) % n];
        if y0 <= y {
            if y1 > y && is_left(&[x0, y0], &[x1, y1], x, y) > 0.0 {
                w += 1; // upward crossing
            }
        } else if y1 <= y && is_left(&[x0, y0], &[x1, y1], x, y) < 0.0 {
            w -= 1; // downward crossing
        }
    }
    w
}

/// Cross product sign: >0 if `p` is left of the a->b edge.
fn is_left(a: &Pt, b: &Pt, px: f64, py: f64) -> f64 {
    (b[0] - a[0]) * (py - a[1]) - (px - a[0]) * (b[1] - a[1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn union_two_overlapping_rooms_merges_to_one_shape() {
        let mut c = FloorCarver::empty();
        c.union_rect(0.0, 0.0, 10.0, 6.0);
        c.union_rect(8.0, 2.0, 14.0, 8.0);
        assert_eq!(c.shapes().len(), 1, "overlap must merge, not stack");
        // 60 + 36 - 2*4 overlap = 88
        assert!((c.area_cells2() - 88.0).abs() < 1e-9);
    }

    #[test]
    fn subtract_pillar_punches_a_hole() {
        let mut c = FloorCarver::empty();
        c.union_rect(0.0, 0.0, 10.0, 10.0);
        c.subtract_polygon(&vec![[3.0, 3.0], [4.0, 3.0], [4.0, 4.0], [3.0, 4.0]]);
        assert_eq!(c.shapes().len(), 1);
        assert_eq!(c.shapes()[0].len(), 2, "outer + hole contour");
        assert!(!c.covers(3.5, 3.5), "pillar center is not floor");
        assert!(c.covers(1.5, 1.5));
        assert!((c.area_cells2() - 99.0).abs() < 1e-9);
    }

    #[test]
    fn subtract_never_adds_floor_outside() {
        let mut c = FloorCarver::empty();
        c.union_rect(0.0, 0.0, 10.0, 6.0);
        // subtraction shape poking through the south wall
        c.subtract_polygon(&vec![[9.0, -2.0], [12.0, -2.0], [12.0, 1.0], [9.0, 1.0]]);
        assert!(
            !c.covers(11.0, -1.0),
            "subtract must not carve outside the floor"
        );
        assert!((c.area_cells2() - (60.0 - 1.0)).abs() < 1e-9);
    }

    #[test]
    fn to_cells_blocks_exterior_and_pillars() {
        let mut c = FloorCarver::empty();
        c.union_rect(0.0, 0.0, 4.0, 4.0);
        c.subtract_polygon(&vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]]);
        let cells = c.to_cells();
        assert!(!cells[&Pos(0, 0)].blocked, "floor cell walkable");
        assert!(cells[&Pos(1, 1)].blocked, "pillar cell blocked");
        assert!(
            cells[&Pos(-1, -1)].blocked,
            "wall ring outside the perimeter is blocked"
        );
        assert!(cells[&Pos(4, 2)].blocked, "east wall cell blocked");
        assert_eq!(cells.len(), 36, "bbox grown by one cell on every side");
    }

    #[test]
    fn wall_polylines_are_the_csg_contours() {
        let mut c = FloorCarver::empty();
        c.union_rect(0.0, 0.0, 5.0, 5.0);
        let walls = c.wall_polylines();
        assert_eq!(walls.len(), 1);
        assert_eq!(walls[0].len(), 4);
    }

    #[test]
    fn bounds_track_the_carving() {
        let mut c = FloorCarver::empty();
        assert_eq!(c.bounds(), None);
        c.union_rect(2.0, 3.0, 6.0, 9.0);
        assert_eq!(c.bounds(), Some((2, 3, 6, 9)));
        // subtraction must not grow the bounds
        c.subtract_polygon(&vec![[1.0, 2.0], [3.0, 2.0], [3.0, 4.0], [1.0, 4.0]]);
        assert_eq!(c.bounds(), Some((2, 3, 6, 9)));
    }

    #[test]
    fn degenerate_inputs_carve_nothing() {
        let mut c = FloorCarver::empty();
        c.union_polygon(&vec![[0.0, 0.0], [1.0, 1.0]]);
        assert!(c.is_empty());
        c.subtract_polygon(&vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]);
        assert!(c.is_empty());
    }
}
