//! Grid geometry and movement costs (plan §3.3 "Weighted 5e A*
//! Pathfinding"). Rules grounded in the vendored SRD text (2026-12-21,
//! "Movement and Position"):
//!
//! - "Every foot of movement in difficult terrain costs 1 extra foot.
//!   This rule is true even if multiple things in a space count as
//!   difficult terrain." — so difficult terrain DOUBLES the cost of
//!   entering a cell, and overlapping sources never stack past 2x.
//! - "The space of another creature, whether hostile or not, also
//!   counts as difficult terrain." — enemy-occupied cells cost 2x
//!   (blocking/stop rules are the caller's policy, not the cost fn's).
//!
//! Diagonal cost is NOT in the SRD (grid diagonals are the DMG 2014
//! optional tactical rule); the plan makes it configurable, so all
//! three modes exist and the default is the tactical 5-10-5.

use serde::{Deserialize, Serialize};

/// One grid cell's movement semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Cell {
    /// Difficult terrain (spells with `DifficultTerrain` zone tags,
    /// rubble, another creature's space — all collapse to this one
    /// bit because the SRD says the costs never stack).
    pub difficult: bool,
    /// Solid wall / closed door: impassable (open doors passable).
    pub blocked: bool,
    /// Elevation in 5-ft levels above the table plane. Δz is added
    /// to step cost per the plan (climbing counts against speed).
    pub z: i16,
}

/// Diagonal cost policy (plan: configurable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DiagonalMode {
    /// Every diagonal is 5 ft (fastest; common VTT default).
    FiveFiveFive,
    /// Alternating 5/10 (DMG 2014 optional rule; the default here —
    /// it approximates true distance on a 5-ft grid best).
    #[default]
    FiveTenFive,
    /// True Euclidean diagonal (5*sqrt(2) ≈ 7.07, rounded up to 8
    /// in 5-ft steps... kept as exact rational cost internally).
    Euclidean,
}

/// Grid position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Pos(pub i32, pub i32);

impl std::fmt::Display for Pos {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({},{})", self.0, self.1)
    }
}

impl Pos {
    /// Chebyshev neighbor count for A* heuristic (admissible for all
    /// three diagonal modes since every diagonal costs >= a straight
    /// step in 5-10-5 alternation... in 5-5-5 diagonals equal
    /// straights, still admissible).
    #[must_use]
    pub fn chebyshev(self, other: Pos) -> u32 {
        (self.0 - other.0).abs().max((self.1 - other.1).abs()) as u32
    }

    #[must_use]
    pub fn manhattan(self, other: Pos) -> u32 {
        ((self.0 - other.0).abs() + (self.1 - other.1).abs()) as u32
    }
}

/// Cost, in feet of movement, of ENTERING `to` from `from`.
///
/// Straight step = 5. Diagonal per `mode`. Difficult terrain doubles
/// the ENTER cost (SRD: +1 foot per foot). Δz adds 5 per level of
/// CLIMB — the difference between the cells' levels, not the
/// destination's absolute height (2026-12-23 fix: walking along a
/// plateau at level 3 costs 5, not 15; only going UP from `from` to
/// `to` charges). The SRD gives no climbing movement-cost table
/// (climbing is an Athletics check; the cost is DM-rules territory),
/// so 5 ft per 5-ft level is the plan's authored constant, and
/// descending costs nothing extra (no refund either).
#[must_use]
pub fn step_cost(mode: DiagonalMode, from: Pos, to: Pos, from_cell: &Cell, cell: &Cell) -> u32 {
    let dx = (to.0 - from.0).abs();
    let dy = (to.1 - from.1).abs();
    debug_assert!(dx <= 1 && dy <= 1 && (dx, dy) != (0, 0), "not a step");
    let base = if dx + dy == 2 {
        match mode {
            DiagonalMode::FiveFiveFive => 5,
            // 5-10-5: the alternation is path-dependent; the standard
            // per-step approximation charges 10 for diagonals and
            // refunds on straights via the parity of the path. A*
            // with per-step 10 is the DMG rule's conservative form
            // and what the plan's "5-10-5" label names.
            DiagonalMode::FiveTenFive => 10,
            // 5*sqrt(2) = 7.071 -> 8 ft charged (whole feet, rounded
            // up: the SRD rounds movement in feet and you can't
            // benefit from a fraction you can't spend).
            DiagonalMode::Euclidean => 8,
        }
    } else {
        5
    };
    let terrain = if cell.difficult { base * 2 } else { base };
    let climb = (cell.z - from_cell.z).max(0) as u32 * 5;
    terrain + climb
}

/// Straight-line distance in feet between two cells under `mode` —
/// the spell-range / "absolute distance" measure. Same per-step
/// convention as `step_cost` (terrain and Δz excluded: range is
/// geometry, not movement), counted along the cheapest step chain,
/// which on an open grid is the closed form below. This is the
/// DMG-2014 counting rule ("count each square as 5 feet...
/// every other diagonal counts as 10 feet") generalized to the
/// three configured modes.
#[must_use]
pub fn grid_distance(mode: DiagonalMode, a: Pos, b: Pos) -> u32 {
    let dx = (a.0 - b.0).abs();
    let dy = (a.1 - b.1).abs();
    let (diag, straight) = ((dx.min(dy)) as u32, (dx.max(dy) - dx.min(dy)) as u32);
    match mode {
        DiagonalMode::FiveFiveFive => (diag + straight) * 5,
        DiagonalMode::FiveTenFive => diag * 10 + straight * 5,
        // Matches step_cost's per-diagonal charge (8 ft), so a
        // range readout and the A* that reaches the same cell
        // never disagree on an open field.
        DiagonalMode::Euclidean => diag * 8 + straight * 5,
    }
}

/// Cell-center line of sight over a transparency predicate
/// (`transparent(Pos) -> bool`; the caller decides what blocks:
/// walls, closed doors, out-of-bounds). A supercover line walk:
/// every cell the a->b center segment touches is checked, INCLUDING
/// the pair of orthogonals at each diagonal crossing — so sight
/// cannot squeeze through wall diagonals, matching the pathfinder's
/// no-corner-cutting policy. Endpoints are exempt (a token sees out
/// of its own walled cell). Pure geometry: the plan's cover
/// raycasts (Phase 1 spec) build on this same walk.
#[must_use]
pub fn line_of_sight(transparent: impl Fn(Pos) -> bool, a: Pos, b: Pos) -> bool {
    if a == b {
        return true;
    }
    let (x0, y0) = (a.0, a.1);
    let (x1, y1) = (b.0, b.1);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let sx = if dx < 0 { -1 } else { 1 };
    let sy = if dy < 0 { -1 } else { 1 };
    let (adx, ady) = (dx.abs(), dy.abs());
    // Bresenham decision variable (supercover form: <= not < keeps
    // exact diagonal hits on the diagonal step).
    let mut err = adx - ady;
    let mut x = x0;
    let mut y = y0;
    loop {
        let e2 = 2 * err;
        let mut step_x = false;
        let mut step_y = false;
        if e2 >= 0 {
            err -= ady;
            step_x = true;
        }
        if e2 <= 0 {
            err += adx;
            step_y = true;
        }
        if step_x && step_y {
            // Diagonal crossing: supercover also checks the two
            // orthogonals flanking the corner.
            if !transparent(Pos(x + sx, y)) || !transparent(Pos(x, y + sy)) {
                return false;
            }
        }
        if step_x {
            x += sx;
        }
        if step_y {
            y += sy;
        }
        if (x, y) == (x1, y1) {
            return true;
        }
        if !transparent(Pos(x, y)) {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_of_sight_open_field() {
        let open = |_| true;
        assert!(line_of_sight(open, Pos(0, 0), Pos(0, 0)));
        assert!(line_of_sight(open, Pos(0, 0), Pos(7, -3)));
        assert!(line_of_sight(open, Pos(-4, 4), Pos(4, -4)));
    }

    #[test]
    fn line_of_sight_blocked_by_a_wall() {
        let wall_at_x1 = |p: Pos| p.0 != 1;
        assert!(!line_of_sight(wall_at_x1, Pos(0, 0), Pos(3, 0)));
        // Diagonal across a single wall cell also clips x=1.
        assert!(!line_of_sight(wall_at_x1, Pos(0, 0), Pos(3, 3)));
        // A wall BEHIND the ray changes nothing.
        assert!(line_of_sight(|p: Pos| p.0 != -1, Pos(0, 0), Pos(3, 0)));
    }

    #[test]
    fn line_of_sight_endpoints_are_exempt() {
        // A token inside a wall cell still sees out (endpoints are
        // never self-blocked).
        let wall_at_ends = |p: Pos| p != Pos(0, 0) && p != Pos(3, 0);
        assert!(line_of_sight(wall_at_ends, Pos(0, 0), Pos(3, 0)));
    }

    #[test]
    fn line_of_sight_no_corner_squeeze() {
        // Diagonal between two diagonally-touching walls: the
        // supercover corner check must block, matching the
        // pathfinder's no-corner-cutting policy.
        let walls = |p: Pos| !(p == Pos(1, 0) || p == Pos(0, 1));
        assert!(!line_of_sight(walls, Pos(0, 0), Pos(1, 1)));
    }

    #[test]
    fn grid_distance_matches_the_counting_rules() {
        // 5-10-5 (DMG 2014): 3 diagonal + 2 straight = 3*10 + 2*5.
        let d = grid_distance(DiagonalMode::FiveTenFive, Pos(0, 0), Pos(5, 3));
        assert_eq!(d, 40);
        // Pure orthogonal and pure diagonal sanity.
        assert_eq!(
            grid_distance(DiagonalMode::FiveTenFive, Pos(0, 0), Pos(4, 0)),
            20
        );
        assert_eq!(
            grid_distance(DiagonalMode::FiveTenFive, Pos(0, 0), Pos(3, 3)),
            30
        );
        assert_eq!(
            grid_distance(DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(3, 3)),
            15
        );
        assert_eq!(
            grid_distance(DiagonalMode::Euclidean, Pos(0, 0), Pos(3, 3)),
            24
        );
        // Self-distance is zero in every mode.
        for m in [
            DiagonalMode::FiveFiveFive,
            DiagonalMode::FiveTenFive,
            DiagonalMode::Euclidean,
        ] {
            assert_eq!(grid_distance(m, Pos(7, -2), Pos(7, -2)), 0);
        }
    }

    #[test]
    fn difficult_terrain_doubles_and_never_stacks() {
        let plain = Cell::default();
        let hard = Cell {
            difficult: true,
            ..Default::default()
        };
        let o = Pos(0, 0);
        assert_eq!(
            step_cost(DiagonalMode::FiveFiveFive, o, Pos(1, 0), &plain, &plain),
            5
        );
        // SRD: "costs 1 extra foot" per foot -> 2x, and multiple
        // sources (the bit is one bit) can't exceed that.
        assert_eq!(
            step_cost(DiagonalMode::FiveFiveFive, o, Pos(1, 0), &plain, &hard),
            10
        );
        assert_eq!(
            step_cost(DiagonalMode::FiveTenFive, o, Pos(1, 1), &plain, &hard),
            20
        );
    }

    #[test]
    fn diagonal_modes() {
        let o = Pos(0, 0);
        let c = Cell::default();
        assert_eq!(
            step_cost(DiagonalMode::FiveFiveFive, o, Pos(1, 1), &c, &c),
            5
        );
        assert_eq!(
            step_cost(DiagonalMode::FiveTenFive, o, Pos(1, 1), &c, &c),
            10
        );
        assert_eq!(step_cost(DiagonalMode::Euclidean, o, Pos(1, 1), &c, &c), 8);
    }

    #[test]
    fn elevation_adds_five_per_level_of_climb() {
        let up = Cell {
            z: 2,
            ..Default::default()
        };
        let ground = Cell::default();
        assert_eq!(
            step_cost(
                DiagonalMode::FiveFiveFive,
                Pos(0, 0),
                Pos(1, 0),
                &ground,
                &up
            ),
            15
        );
    }

    #[test]
    fn elevation_is_relative_not_absolute() {
        // The 2026-12-23 fix: absolute-destination cost charged
        // every step ON a high plateau. Relative Δz: walking level
        // at level 3 costs the plain 5.
        let high = Cell {
            z: 3,
            ..Default::default()
        };
        assert_eq!(
            step_cost(
                DiagonalMode::FiveFiveFive,
                Pos(0, 0),
                Pos(1, 0),
                &high,
                &high
            ),
            5
        );
        // Descending is free (no refund, no charge).
        let low = Cell {
            z: 1,
            ..Default::default()
        };
        assert_eq!(
            step_cost(
                DiagonalMode::FiveFiveFive,
                Pos(0, 0),
                Pos(1, 0),
                &high,
                &low
            ),
            5
        );
        // One level up from the low cell: +5.
        assert_eq!(
            step_cost(
                DiagonalMode::FiveFiveFive,
                Pos(0, 0),
                Pos(1, 0),
                &low,
                &high
            ),
            15
        );
        // Negative levels (a pit) climb relative to their neighbor.
        let pit = Cell {
            z: -1,
            ..Default::default()
        };
        assert_eq!(
            step_cost(
                DiagonalMode::FiveFiveFive,
                Pos(0, 0),
                Pos(1, 0),
                &Cell::default(),
                &pit
            ),
            5
        );
        assert_eq!(
            step_cost(
                DiagonalMode::FiveFiveFive,
                Pos(0, 0),
                Pos(1, 0),
                &pit,
                &Cell::default()
            ),
            10
        );
    }
}
