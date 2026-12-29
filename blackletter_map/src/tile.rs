//! Tile metadata packing (plan §4.3: "an optional `R8Uint`
//! tile-metadata texture (4 bits `FloorStyle`, 4 bits
//! `elevation_ft`)").
//!
//! One byte per tile: high nibble = style, low nibble = elevation in
//! 5-ft levels (0 = table plane; the plan's "4 bits elevation_ft"
//! reads as 5-ft steps on a 5-ft grid — a raw-feet nibble could only
//! say 0..15 ft, less than one ladder). Signed elevation uses
//! offset-8 bias so a cellar (-8..-1 steps) and a tower top (0..7)
//! both fit.

use std::collections::HashMap;

use blackletter_table::grid::Pos;

/// Floor visual styles (the `draft_map.wesl` dot-grid/hatch selector).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FloorStyle {
    Plain = 0,
    Stone = 1,
    Dirt = 2,
    Water = 3,
    Masonry = 4,
    Cave = 5,
    Wood = 6,
    Ruined = 7,
    /// Non-floor (wall/exterior) — the SDF still covers it, the
    /// shader just doesn't dot-grid it.
    Void = 15,
}

/// Pack style + elevation into one R8 texel.
#[must_use]
pub fn pack(style: FloorStyle, elevation_steps: i8) -> u8 {
    let e = (elevation_steps.clamp(-8, 7) + 8) as u8; // offset-8 bias -> 0..15
    ((style as u8) << 4) | e
}

/// Unpack an R8 texel. Elevation comes back in 5-ft steps.
#[must_use]
pub fn unpack(b: u8) -> (FloorStyle, i8) {
    let style = match b >> 4 {
        0 => FloorStyle::Plain,
        1 => FloorStyle::Stone,
        2 => FloorStyle::Dirt,
        3 => FloorStyle::Water,
        4 => FloorStyle::Masonry,
        5 => FloorStyle::Cave,
        6 => FloorStyle::Wood,
        7 => FloorStyle::Ruined,
        _ => FloorStyle::Void,
    };
    (style, ((b & 0x0F) as i8) - 8)
}

/// A tile-metadata layer over the carved map.
#[derive(Debug, Clone, Default)]
pub struct TileMeta {
    layers: HashMap<Pos, u8>,
}

impl TileMeta {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, at: Pos, style: FloorStyle, elevation_steps: i8) {
        self.layers.insert(at, pack(style, elevation_steps));
    }

    /// Read a texel; unset tiles read as `Void` at the table plane.
    #[must_use]
    pub fn get(&self, at: Pos) -> (FloorStyle, i8) {
        unpack(*self.layers.get(&at).unwrap_or(&pack(FloorStyle::Void, 0)))
    }

    #[must_use]
    pub fn contains(&self, at: Pos) -> bool {
        self.layers.contains_key(&at)
    }

    /// Row-major R8 bytes, row 0 = bottom (matches the SDF/fog
    /// convention). `bounds` is (x0, y0, x1, y1) exclusive.
    #[must_use]
    pub fn to_r8(&self, bounds: (i32, i32, i32, i32)) -> Vec<u8> {
        let (x0, y0, x1, y1) = bounds;
        let w = (x1 - x0) as usize;
        let mut out = Vec::with_capacity(w * (y1 - y0) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                out.push(
                    *self
                        .layers
                        .get(&Pos(x, y))
                        .unwrap_or(&pack(FloorStyle::Void, 0)),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_unpack_round_trips_every_style() {
        let styles = [
            FloorStyle::Plain,
            FloorStyle::Stone,
            FloorStyle::Dirt,
            FloorStyle::Water,
            FloorStyle::Masonry,
            FloorStyle::Cave,
            FloorStyle::Wood,
            FloorStyle::Ruined,
            FloorStyle::Void,
        ];
        for s in styles {
            for e in -8..=7i8 {
                let (got_s, got_e) = unpack(pack(s, e));
                assert_eq!((got_s, got_e), (s, e), "round trip {s:?} {e}");
            }
        }
    }

    #[test]
    fn elevation_clamps_to_the_nibble() {
        assert_eq!(unpack(pack(FloorStyle::Stone, 99)).1, 7);
        assert_eq!(unpack(pack(FloorStyle::Stone, -99)).1, -8);
    }

    #[test]
    fn r8_rows_run_bottom_up() {
        let mut m = TileMeta::new();
        m.set(Pos(0, 1), FloorStyle::Water, 0);
        let bytes = m.to_r8((0, 0, 1, 2));
        assert_eq!(bytes.len(), 2);
        assert_eq!(unpack(bytes[0]), (FloorStyle::Void, 0), "row 0 = bottom");
        assert_eq!(unpack(bytes[1]), (FloorStyle::Water, 0));
    }
}
