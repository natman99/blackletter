//! Weighted A* over the grid (plan §3.3). Straightforward binary-
//! heap A* with the admissible Chebyshev*5 heuristic (admissible for
//! 5-5-5 and Euclidean; for 5-10-5 the straight-step*5 lower bound
//! via manhattan... we take max(chebyshev*5, manhattan*5 / 2) —
//! actually the tight admissible bound for 5-10-5 is
//! 5*max(dx,dy) + 5*min(dx,dy) ... no: every step costs >= 5, and
//! any path needs >= max(dx,dy) steps, so chebyshev*5 is admissible
//! for ALL modes. Keep it simple and provably admissible.)

use std::collections::BinaryHeap;

use crate::grid::{Cell, DiagonalMode, Pos, step_cost};

/// Terrain lookup: cost inputs per cell. Out-of-bounds = blocked.
pub trait Terrain {
    fn cell(&self, p: Pos) -> Option<Cell>;
    /// Occupancy by a creature that stops movement (enemies block
    /// the destination; allies make it difficult terrain per the SRD
    /// — the caller encodes that as `difficult` on the cell).
    fn occupied(&self, _p: Pos) -> bool {
        false
    }
}

/// Immutable grid backed by a hash map (sparse maps; full maps are
/// the map-import layer's business).
#[derive(Debug, Clone, Default)]
pub struct GridMap {
    pub cells: std::collections::HashMap<Pos, Cell>,
    pub mode: DiagonalMode,
}

impl Terrain for GridMap {
    fn cell(&self, p: Pos) -> Option<Cell> {
        self.cells.get(&p).copied()
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("no path from {from} to {to}")]
pub struct NoPath {
    pub from: Pos,
    pub to: Pos,
}

/// A* path: sequence of positions INCLUDING `from` (so the caller
/// can compute per-step costs and hazard rollups). `total_cost_ft`
/// is the sum of ENTER costs.
#[must_use]
pub fn find_path<T: Terrain>(
    map: &T,
    mode: DiagonalMode,
    from: Pos,
    to: Pos,
    max_cost_ft: u32,
) -> Result<(Vec<Pos>, u32), NoPath> {
    if from == to {
        return Ok((vec![from], 0));
    }
    if map.cell(to).filter(|c| !c.blocked).is_none() || map.occupied(to) {
        return Err(NoPath { from, to });
    }

    #[derive(PartialEq, Eq)]
    struct Node {
        f: u32, // g + h; min-heap via reverse Ord
        pos: Pos,
    }
    impl Ord for Node {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            other.f.cmp(&self.f)
        }
    }
    impl PartialOrd for Node {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    let h = |p: Pos| p.chebyshev(to) * 5;
    let mut heap = BinaryHeap::new();
    let mut g: std::collections::HashMap<Pos, u32> = std::collections::HashMap::new();
    let mut came: std::collections::HashMap<Pos, Pos> = std::collections::HashMap::new();
    g.insert(from, 0);
    heap.push(Node {
        f: h(from),
        pos: from,
    });

    const DIRS: [(i32, i32); 8] = [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (1, -1),
        (-1, 1),
        (-1, -1),
    ];

    while let Some(Node { f, pos }) = heap.pop() {
        let g_here = *g.get(&pos).unwrap();
        if f > g_here + h(pos) {
            continue; // stale queue entry
        }
        if pos == to {
            let mut path = vec![to];
            let mut cur = to;
            while let Some(&prev) = came.get(&cur) {
                path.push(prev);
                cur = prev;
            }
            path.reverse();
            return Ok((path, g_here));
        }
        for (dx, dy) in DIRS {
            let nxt = Pos(pos.0 + dx, pos.1 + dy);
            let Some(cell) = map.cell(nxt) else { continue };
            if cell.blocked || (map.occupied(nxt) && nxt != to) {
                continue;
            }
            // No corner-cutting through walls: a diagonal between two
            // blocked orthogonals is illegal (DMG 2014 tactical
            // guidance; the plan's cover raycasts assume it).
            if dx != 0 && dy != 0 {
                let a_ok = map.cell(Pos(pos.0 + dx, pos.1)).is_some_and(|c| !c.blocked);
                let b_ok = map.cell(Pos(pos.0, pos.1 + dy)).is_some_and(|c| !c.blocked);
                if !a_ok || !b_ok {
                    continue;
                }
            }
            // Δz is relative: the climb is (to.z - from.z), so the
            // step cost needs the CURRENT cell's elevation too.
            let here = map.cell(pos).unwrap_or_default();
            let cost = step_cost(mode, pos, nxt, &here, &cell);
            let ng = g_here + cost;
            if ng > max_cost_ft {
                continue;
            }
            if ng < *g.get(&nxt).unwrap_or(&u32::MAX) {
                g.insert(nxt, ng);
                came.insert(nxt, pos);
                heap.push(Node {
                    f: ng + h(nxt),
                    pos: nxt,
                });
            }
        }
    }
    Err(NoPath { from, to })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open_field(r: i32) -> GridMap {
        let mut m = GridMap::default();
        for x in -r..=r {
            for y in -r..=r {
                m.cells.insert(Pos(x, y), Cell::default());
            }
        }
        m
    }

    #[test]
    fn straight_line_costs() {
        let m = open_field(5);
        let (path, cost) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(4, 0), 100).unwrap();
        assert_eq!(path.len(), 5); // 0,1,2,3,4
        assert_eq!(cost, 20);
    }

    #[test]
    fn difficult_terrain_doubles_the_crossing() {
        let mut m = open_field(3);
        // Wall of difficult terrain at x=1 so A* can't just route
        // around it (routing around is itself correct behavior).
        for y in -1..=1 {
            m.cells.insert(
                Pos(1, y),
                Cell {
                    difficult: true,
                    ..Default::default()
                },
            );
        }
        let (_, cost) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(2, 0), 100).unwrap();
        assert_eq!(cost, 5 * 2 + 5); // hard + plain
    }

    #[test]
    fn walls_reroute() {
        let mut m = open_field(3);
        // Wall column at x=1 except y=1.
        for y in -3..=3 {
            if y != 1 {
                m.cells.insert(
                    Pos(1, y),
                    Cell {
                        blocked: true,
                        ..Default::default()
                    },
                );
            }
        }
        let (path, _) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(2, 0), 200).unwrap();
        assert!(
            path.iter().any(|p| p.0 == 1 && p.1 == 1),
            "must pass the gap"
        );
        assert!(
            !path.iter().any(|p| p.0 == 1 && p.1 != 1),
            "never through wall"
        );
    }

    #[test]
    fn no_corner_cutting() {
        let mut m = open_field(2);
        m.cells.insert(
            Pos(1, 0),
            Cell {
                blocked: true,
                ..Default::default()
            },
        );
        m.cells.insert(
            Pos(0, 1),
            Cell {
                blocked: true,
                ..Default::default()
            },
        );
        // The direct diagonal (0,0)->(1,1) is pinched between two
        // walls: that STEP is illegal, but the destination is still
        // reachable the long way.
        let (path, _) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(1, 1), 200).unwrap();
        let direct = path
            .windows(2)
            .any(|w| w[0] == Pos(0, 0) && w[1] == Pos(1, 1));
        assert!(!direct, "no corner-cutting through the pinch");
        assert!(
            !path.iter().any(|p| *p == Pos(1, 0) || *p == Pos(0, 1)),
            "never through walls"
        );
    }

    #[test]
    fn budget_bounds_reach() {
        let m = open_field(10);
        assert!(find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(8, 0), 30).is_err());
        let (_, cost) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(6, 0), 30).unwrap();
        assert_eq!(cost, 30);
    }

    #[test]
    fn elevation_routes_around_the_cliff() {
        // A cliff wall at x=1 (z=4, a 20-ft climb: +20 per step up)
        // with a gap at y=2. The straight route costs 5 + 25 + 5 =
        // 35; the gap detour is 6 level steps = 30. A* minimizes
        // cost, so it must take the gap.
        let mut m = open_field(3);
        for y in -3..=3 {
            if y != 2 {
                m.cells.insert(
                    Pos(1, y),
                    Cell {
                        z: 4,
                        ..Default::default()
                    },
                );
            }
        }
        let (path, cost) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(2, 0), 100).unwrap();
        // Gap route: (0,0)-(0,1)-(1,2)-(2,1)-(2,0): two straights +
        // two diagonals, all level = 20. Cliff route: 5 + 25 + 5 =
        // 35 straight, or 30 via cliff diagonals. Gap wins.
        assert_eq!(cost, 20);
        assert!(path.iter().any(|p| *p == Pos(1, 2)), "must use the gap");
        assert!(
            !path.iter().any(|p| p.0 == 1 && p.1 != 2),
            "never over the cliff"
        );
    }

    #[test]
    fn plateau_crossings_charge_only_the_climb() {
        // A z=2 ledge one cell wide across the whole field (no
        // route around). The cheapest crossing is a diagonal up and
        // a diagonal down: 15 + 5 = 20 (the straight up-level-down
        // route would be 25 — A* must find the cheaper diagonal).
        let mut m = open_field(3);
        for y in -3..=3 {
            m.cells.insert(
                Pos(1, y),
                Cell {
                    z: 2,
                    ..Default::default()
                },
            );
        }
        let (path, cost) =
            find_path(&m, DiagonalMode::FiveFiveFive, Pos(0, 0), Pos(2, 0), 100).unwrap();
        assert_eq!(cost, 20);
        assert!(path.iter().any(|p| p.0 == 1), "must cross the ledge");
        // The climb itself is exactly one +10 charge: two level
        // steps' worth of ground plus one climb.
        let steps = path.len() - 1;
        assert_eq!(cost, steps as u32 * 5 + 10);
    }
}
