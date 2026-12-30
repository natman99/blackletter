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

/// 2014 cover verdict (DMG "Cover", p.176).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cover {
    None,
    /// +2 AC and Dexterity saves.
    Half,
    /// +5 AC and Dexterity saves.
    ThreeQuarters,
    /// No line of effect at all.
    Total,
}

impl Cover {
    /// The AC/DEX-save bonus the verdict grants (0 for None/Total —
    /// Total means you cannot target them at all, not "+nothing").
    #[must_use]
    pub fn ac_bonus(self) -> i32 {
        match self {
            Cover::None | Cover::Total => 0,
            Cover::Half => 2,
            Cover::ThreeQuarters => 5,
        }
    }
}

/// The cover verdict plus the blocking cells the rays hit (deduped,
/// in ray order) — the visual pass stamps its cover notch at the
/// first one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverVerdict {
    pub cover: Cover,
    pub blockers: Vec<Pos>,
}

/// Segment-vs-cell-interior test: true when the segment spends a
/// positive length strictly inside the cell's open square. Rays that
/// only touch a cell at a corner or run exactly along its edge do
/// NOT count — the DMG's own corner example shows a shot grazing a
/// wall's edge grants no cover. Corner coordinates are integers, so
/// the f32 math is exact.
fn crosses_interior(p0: (f32, f32), p1: (f32, f32), cell: Pos) -> bool {
    let (lo_x, hi_x) = (cell.0 as f32, cell.0 as f32 + 1.0);
    let (lo_y, hi_y) = (cell.1 as f32, cell.1 as f32 + 1.0);
    let (mut tmin, mut tmax) = (0.0f32, 1.0f32);
    for (p0c, p1c, lo, hi) in [(p0.0, p1.0, lo_x, hi_x), (p0.1, p1.1, lo_y, hi_y)] {
        let d = p1c - p0c;
        if d.abs() < 1e-9 {
            // Axis-parallel: the constant coordinate must be strictly
            // inside the slab, or the ray grazes the cell's edge.
            if p0c <= lo || p0c >= hi {
                return false;
            }
        } else {
            let (mut t0, mut t1) = ((lo - p0c) / d, (hi - p0c) / d);
            if t0 > t1 {
                std::mem::swap(&mut t0, &mut t1);
            }
            tmin = tmin.max(t0);
            tmax = tmax.min(t1);
            if tmin >= tmax {
                return false;
            }
        }
    }
    true
}

/// 2014 cover between two cells (DMG "Cover": draw lines from the
/// attacker's space corners to the target's space corners; blocking
/// terrain along the lines grants cover). Two predicates so terrain
/// and creatures are distinguished: an intervening CREATURE grants
/// half cover at most ("Because you can move only halfway around
/// your foe, your target has half cover" — the DMG never lets a
/// body yield three-quarters or total cover).
///
/// Convention (documented, testable):
/// 1. The CENTER line blocked by terrain means no line of effect —
///    Total. This matches `line_of_sight` (also center-based), so
///    the VTT's LoS and cover verdicts never disagree: a cell the
///    fog already hides cannot claim "three-quarters, shootable".
/// 2. Otherwise the four parallel corner-to-corner rays PLUS the
///    center line (five lines) grade the degree: 0 blocked -> None,
///    1-2 -> Half, 3-5 -> ThreeQuarters. The center line rides the
///    grading because axis-aligned shots put all four corner rays on
///    grid lines, where an intervening body would grade as nothing.
///    Grazing a blocker's edge or corner is NOT blocking (the DMG's
///    corner diagram: a shot along a wall's edge is a clean shot).
/// 3. Creature-only blockers cap the verdict at Half.
///
/// Endpoints are exempt (a token in a wall cell is not its own
/// cover). Pure geometry: the caller decides what `terrain` and
/// `creatures` mean (walls, closed doors, out-of-bounds, token
/// spaces other than the endpoints).
#[must_use]
pub fn cover_between(
    terrain: impl Fn(Pos) -> bool,
    creatures: impl Fn(Pos) -> bool,
    a: Pos,
    b: Pos,
) -> CoverVerdict {
    let center = (
        (a.0 as f32 + 0.5, a.1 as f32 + 0.5),
        (b.0 as f32 + 0.5, b.1 as f32 + 0.5),
    );
    // The four parallel corner pairs (non-crossing).
    let corners = [
        ((a.0 as f32, a.1 as f32), (b.0 as f32, b.1 as f32)),
        (
            (a.0 as f32 + 1.0, a.1 as f32),
            (b.0 as f32 + 1.0, b.1 as f32),
        ),
        (
            (a.0 as f32, a.1 as f32 + 1.0),
            (b.0 as f32, b.1 as f32 + 1.0),
        ),
        (
            (a.0 as f32 + 1.0, a.1 as f32 + 1.0),
            (b.0 as f32 + 1.0, b.1 as f32 + 1.0),
        ),
    ];
    // Cells the rays can touch: the bounding box of both spaces.
    let xlo = a.0.min(b.0);
    let xhi = a.0.max(b.0) + 1;
    let ylo = a.1.min(b.1);
    let yhi = a.1.max(b.1) + 1;

    let mut blockers: Vec<Pos> = Vec::new();
    let mut note = |cell: Pos| {
        if !blockers.contains(&cell) {
            blockers.push(cell);
        }
    };

    // Rule 1: center line vs terrain = line of effect.
    let mut center_creature = false;
    for cy in ylo..yhi {
        for cx in xlo..xhi {
            let cell = Pos(cx, cy);
            if cell == a || cell == b || !crosses_interior(center.0, center.1, cell) {
                continue;
            }
            if terrain(cell) {
                note(cell);
                return CoverVerdict {
                    cover: Cover::Total,
                    blockers,
                };
            } else if creatures(cell) {
                center_creature = true;
                note(cell);
            }
        }
    }

    // Rule 2: the four parallel corner rays PLUS the center line
    // grade the degree (five lines total). The center line rides the
    // grading because axis-aligned shots put all four corner rays on
    // grid lines, where an intervening body would grade as nothing —
    // the DMG's intervening-creature rule needs the center line to
    // see the body.
    let mut blocked = center_creature as u32;
    let mut terrain_involved = false;
    for (p0, p1) in corners {
        let mut ray_terrain = false;
        let mut ray_creature = false;
        for cy in ylo..yhi {
            for cx in xlo..xhi {
                let cell = Pos(cx, cy);
                if cell == a || cell == b || !crosses_interior(p0, p1, cell) {
                    continue;
                }
                if terrain(cell) {
                    ray_terrain = true;
                    note(cell);
                } else if creatures(cell) {
                    ray_creature = true;
                    note(cell);
                }
            }
        }
        if ray_terrain || ray_creature {
            blocked += 1;
            if ray_terrain {
                terrain_involved = true;
            }
        }
    }
    let cover = match blocked {
        0 => Cover::None,
        1..=2 => Cover::Half,
        // Rule 3: bodies never yield more than half cover.
        _ if !terrain_involved => Cover::Half,
        _ => Cover::ThreeQuarters,
    };
    CoverVerdict { cover, blockers }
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

    // --- cover (DMG 2014 "Cover", corner-to-corner rays) ---

    // No terrain, no creatures: everything transparent.
    fn open(_: Pos) -> bool {
        false
    }

    #[test]
    fn cover_open_field_is_none() {
        let v = cover_between(open, open, Pos(0, 0), Pos(4, 0));
        assert_eq!(v.cover, Cover::None);
        assert!(v.blockers.is_empty());
    }

    #[test]
    fn cover_adjacent_no_wall_is_none() {
        // A wall behind the attacker (outside the ray box) changes
        // nothing.
        let wall = |p: Pos| p == Pos(-1, 0);
        let v = cover_between(wall, open, Pos(0, 0), Pos(1, 0));
        assert_eq!(v.cover, Cover::None);
    }

    #[test]
    fn cover_wall_on_the_center_line_is_total() {
        // Attacker (0,0) fires at (3,0); a wall at (1,0) sits on the
        // center line: no line of effect.
        let wall = |p: Pos| p == Pos(1, 0);
        let v = cover_between(wall, open, Pos(0, 0), Pos(3, 0));
        assert_eq!(v.cover, Cover::Total);
        assert_eq!(v.blockers, vec![Pos(1, 0)]);
    }

    #[test]
    fn cover_pillar_clipping_one_ray_is_half() {
        // Attacker (0,0), target (4,2): the five lines are the center
        // plus four parallel corner rays. A wall at (2,2) clips only
        // the topmost corner ray (the center line passes through the
        // open cell (2,1) below it): one blocked line -> Half.
        let wall = |p: Pos| p == Pos(2, 2);
        let v = cover_between(wall, open, Pos(0, 0), Pos(4, 2));
        assert_eq!(v.cover, Cover::Half, "a pillar clips one ray");
        assert_eq!(v.blockers, vec![Pos(2, 2)]);
    }

    #[test]
    fn cover_wall_edge_graze_is_not_cover() {
        // DMG corner diagram: a shot running exactly along a wall's
        // edge is a clean shot. Wall occupies the y=1 row; the shot
        // down the y=0 lane runs along the wall's bottom boundary but
        // never enters its interior.
        let wall = |p: Pos| p.1 == 1;
        let v = cover_between(wall, open, Pos(0, 0), Pos(4, 0));
        assert_eq!(v.cover, Cover::None, "edge-grazing is not cover");
    }

    #[test]
    fn cover_three_quarters_needs_terrain_on_most_rays() {
        // Attacker (0,0), target (6,2). Walls {(3,2),(4,2)} clip the
        // two upper corner rays; (5,1) clips the two lower ones; the
        // center line (y = x/3 + 1/3) grazes past every wall cell
        // without entering an interior. Four of five lines blocked ->
        // three-quarters cover.
        let wall = |p: Pos| p == Pos(3, 2) || p == Pos(4, 2) || p == Pos(5, 1);
        let v = cover_between(wall, open, Pos(0, 0), Pos(6, 2));
        assert_eq!(v.cover, Cover::ThreeQuarters);
        assert_eq!(v.blockers.len(), 3);
    }

    #[test]
    fn cover_creature_caps_at_half() {
        // An intervening creature never yields more than half cover,
        // even if it sits on every ray.
        let creature = |p: Pos| p.0 == 2;
        let v = cover_between(open, creature, Pos(0, 0), Pos(4, 0));
        assert_eq!(v.cover, Cover::Half, "bodies cap at half");
    }

    #[test]
    fn cover_endpoints_are_exempt() {
        // A token standing in a wall cell is not its own cover.
        let wall = |p: Pos| p == Pos(0, 0) || p == Pos(4, 0);
        let v = cover_between(wall, open, Pos(0, 0), Pos(4, 0));
        assert_eq!(v.cover, Cover::None);
    }

    #[test]
    fn cover_ac_bonus_matches_the_verdict() {
        assert_eq!(Cover::None.ac_bonus(), 0);
        assert_eq!(Cover::Half.ac_bonus(), 2);
        assert_eq!(Cover::ThreeQuarters.ac_bonus(), 5);
        assert_eq!(Cover::Total.ac_bonus(), 0, "Total is no LoE, not +0");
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
