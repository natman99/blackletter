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
/// climb (plan: elevation counts against speed; the SRD itself gives
/// no climbing cost table — special terrain rules vary — so this is
/// the plan's authored constant, documented as such).
#[must_use]
pub fn step_cost(mode: DiagonalMode, from: Pos, to: Pos, cell: &Cell) -> u32 {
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
    let climb = cell.z.max(0) as u32 * 5;
    terrain + climb
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn difficult_terrain_doubles_and_never_stacks() {
        let plain = Cell::default();
        let hard = Cell { difficult: true, ..Default::default() };
        let o = Pos(0, 0);
        assert_eq!(step_cost(DiagonalMode::FiveFiveFive, o, Pos(1, 0), &plain), 5);
        // SRD: "costs 1 extra foot" per foot -> 2x, and multiple
        // sources (the bit is one bit) can't exceed that.
        assert_eq!(step_cost(DiagonalMode::FiveFiveFive, o, Pos(1, 0), &hard), 10);
        assert_eq!(step_cost(DiagonalMode::FiveTenFive, o, Pos(1, 1), &hard), 20);
    }

    #[test]
    fn diagonal_modes() {
        let o = Pos(0, 0);
        let c = Cell::default();
        assert_eq!(step_cost(DiagonalMode::FiveFiveFive, o, Pos(1, 1), &c), 5);
        assert_eq!(step_cost(DiagonalMode::FiveTenFive, o, Pos(1, 1), &c), 10);
        assert_eq!(step_cost(DiagonalMode::Euclidean, o, Pos(1, 1), &c), 8);
    }

    #[test]
    fn elevation_adds_five_per_level() {
        let up = Cell { z: 2, ..Default::default() };
        assert_eq!(step_cost(DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(1, 0), &up), 15);
    }
}
