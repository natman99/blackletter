//! CPU SDF baking (plan §4.3: "CSG floor polygons bake into an
//! `R16Float` SDF texture (~8 px/tile, updated via sub-ms CPU EDT on
//! dirty bounds)").
//!
//! Exact signed distance, not an approximation: a separable
//! Felzenszwalb–Huttenlocher Euclidean distance transform, which is
//! O(n) per row/column and comfortably sub-ms for table-sized maps
//! (a 128x128 bake is ~10^5 ops).
//!
//! Convention (locked so `draft_map.wesl` and the fog mask agree):
//! - texel centers sample the field; texel (0,0) is the map's
//!   bottom-left cell corner (matches the fog quad's row-0-is-bottom
//!   convention);
//! - distance is in **texels**, measured to the nearest texel of the
//!   opposite class, signed by the sample's own class (negative
//!   inside, positive outside) — the standard "ink is negative" SDF
//!   the shader's `smoothstep(0.0, fwidth, d)` hairline wants;
//! - values are stored as f32 (the `R16Float` upload path narrows at
//!   submit; half's ~5 integer bits of precision cap useful range at
//!   ~32 texels, so [`SdfBaker::clamp`] defaults to that).
//!
//! Dirty bounds: the baker tracks a dirty rect; `bake_dirty()`
//! re-transforms only the union of dirty rows/cols grown by
//! [`DIRTY_GROW`] (distance bleeds, so a 1-cell edit perturbs
//! neighbors up to the clamp radius).

/// Distance clamp in texels — half-float-safe and enough for the
/// laser-cut cap + dot-grid hairlines.
pub const DEFAULT_CLAMP: f32 = 32.0;

/// How far a dirty edit's distance field can change outward (== the
/// clamp radius; growing by clamp keeps `bake_dirty` exact).
const DIRTY_GROW_MARGIN: i32 = 1;

/// A rectangular region of the baked field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Rect {
    #[must_use]
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x0 < o.x1 && o.x0 < self.x1 && self.y0 < o.y1 && o.y0 < self.y1
    }
}

/// The baked field plus its dirty bookkeeping.
#[derive(Debug, Clone)]
pub struct SdfBaker {
    width: i32,
    height: i32,
    /// Row-major, row 0 = bottom (y=0). f32 distance in texels.
    field: Vec<f32>,
    dirty: Option<Rect>,
    clamp: f32,
}

impl SdfBaker {
    #[must_use]
    pub fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            field: vec![DEFAULT_CLAMP; (width * height) as usize],
            dirty: Some(Rect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            }),
            clamp: DEFAULT_CLAMP,
        }
    }

    #[must_use]
    pub fn width(&self) -> i32 {
        self.width
    }
    #[must_use]
    pub fn height(&self) -> i32 {
        self.height
    }
    #[must_use]
    pub fn clamp(&self) -> f32 {
        self.clamp
    }
    pub fn set_clamp(&mut self, clamp: f32) {
        self.clamp = clamp.max(1.0);
    }

    /// Row-major texel data, row 0 = bottom.
    #[must_use]
    pub fn field(&self) -> &[f32] {
        &self.field
    }

    #[must_use]
    pub fn sample(&self, x: i32, y: i32) -> f32 {
        self.field[(y * self.width + x) as usize]
    }

    /// Mark a texel rect dirty (clamped to the texture).
    pub fn mark_dirty(&mut self, r: Rect) {
        let r = Rect {
            x0: r.x0.clamp(0, self.width),
            y0: r.y0.clamp(0, self.height),
            x1: r.x1.clamp(0, self.width),
            y1: r.y1.clamp(0, self.height),
        };
        if r.x0 >= r.x1 || r.y0 >= r.y1 {
            return;
        }
        self.dirty = Some(match self.dirty {
            Some(d) => Rect {
                x0: d.x0.min(r.x0),
                y0: d.y0.min(r.y0),
                x1: d.x1.max(r.x1),
                y1: d.y1.max(r.y1),
            },
            None => r,
        });
    }

    /// Re-bake the dirty region (full texture if never marked). The
    /// region is grown by the clamp radius so edge distances stay
    /// exact; returns the baked rect, or None if nothing was dirty.
    ///
    /// `inside(x, y)` classifies a texel center as floor (true =
    /// inside/negative side). Callers typically pass a CSG
    /// `covers()`-style test or a cell-map lookup.
    pub fn bake_dirty(&mut self, inside: impl Fn(i32, i32) -> bool) -> Option<Rect> {
        let dirty = self.dirty.take()?;
        let grow = self.clamp.ceil() as i32 + DIRTY_GROW_MARGIN;
        let region = Rect {
            x0: (dirty.x0 - grow).max(0),
            y0: (dirty.y0 - grow).max(0),
            x1: (dirty.x1 + grow).min(self.width),
            y1: (dirty.y1 + grow).min(self.height),
        };
        self.bake_region(region, &inside);
        Some(region)
    }

    /// Exact signed EDT over `region` from a binary inside/outside
    /// classification: two separable two-pass squared-distance
    /// transforms (Felzenszwalb & Huttenlocher 2012) — one seeded
    /// from inside texels (gives the distance for outside texels),
    /// one from outside texels (negated, for inside texels).
    fn bake_region(&mut self, region: Rect, inside: &impl Fn(i32, i32) -> bool) {
        let w = (region.x1 - region.x0) as usize;
        let h = (region.y1 - region.y0) as usize;
        let clamp = self.clamp;

        // One EDT seeded from `seed` texels: squared distance to the
        // nearest seed texel, clamped by the sentinel.
        let dist_edt = |seed: bool| -> Vec<f32> {
            let mut d1 = vec![0.0f32; w * h];
            let span = w.max(h);
            let mut v = vec![0i32; span];
            let mut f = vec![0.0f32; span];
            let mut g = vec![0.0f32; span];
            let mut z = vec![0.0f32; span + 1];
            for xi in 0..w {
                let x = region.x0 + xi as i32;
                for yi in 0..h {
                    let y = region.y0 + yi as i32;
                    f[yi] = if inside(x, y) == seed {
                        0.0
                    } else {
                        clamp * clamp
                    };
                }
                edt_1d(&f, &mut g, &mut v, &mut z, h);
                for yi in 0..h {
                    d1[yi * w + xi] = g[yi];
                }
            }
            for yi in 0..h {
                for xi in 0..w {
                    f[xi] = d1[yi * w + xi];
                }
                edt_1d(&f, &mut g, &mut v, &mut z, w);
                for xi in 0..w {
                    d1[yi * w + xi] = g[xi];
                }
            }
            d1
        };

        let to_inside = dist_edt(true);
        let to_outside = dist_edt(false);
        let base_x = region.x0 as usize;
        for yi in 0..h {
            let row = ((region.y0 + yi as i32) * self.width) as usize;
            for xi in 0..w {
                let x = region.x0 + xi as i32;
                let y = region.y0 + yi as i32;
                // Negative inside: distance to the nearest outside
                // texel. Outside: distance to the nearest inside one.
                let d = if inside(x, y) {
                    -to_outside[yi * w + xi].sqrt()
                } else {
                    to_inside[yi * w + xi].sqrt()
                };
                self.field[row + base_x + xi] = d.clamp(-clamp, clamp);
            }
        }
    }
}

/// The lower-envelope 1D squared-distance transform: `out[q] =
/// min_v (q-v)^2 + f[v]` (Felzenszwalb & Huttenlocher 2012);
/// `v`/`z` are scratch of length `n`/`n+1`.
fn edt_1d(f: &[f32], out: &mut [f32], v: &mut [i32], z: &mut [f32], n: usize) {
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    for q in 1..n {
        // Intersection of parabola q with the current envelope top.
        let mut s = ((f[q] + (q * q) as f32) - (f[v[k] as usize] + (v[k] * v[k]) as f32))
            / (2.0 * q as f32 - 2.0 * v[k] as f32);
        while s <= z[k] {
            k -= 1;
            s = ((f[q] + (q * q) as f32) - (f[v[k] as usize] + (v[k] * v[k]) as f32))
                / (2.0 * q as f32 - 2.0 * v[k] as f32);
        }
        k += 1;
        v[k] = q as i32;
        z[k] = s;
        z[k + 1] = f32::INFINITY;
    }
    k = 0;
    for q in 0..n {
        while z[k + 1] < q as f32 {
            k += 1;
        }
        let vk = v[k] as f32;
        out[q] = (q as f32 - vk) * (q as f32 - vk) + f[v[k] as usize];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn half_space(x_in: i32) -> impl Fn(i32, i32) -> bool {
        move |x, _y| x < x_in
    }

    #[test]
    fn half_plane_distances_are_exact() {
        let mut b = SdfBaker::new(16, 8);
        b.bake_dirty(half_space(8)).unwrap();
        // Convention: distance to the nearest texel of the opposite
        // class, signed by the sample's own class.
        assert_eq!(
            b.sample(7, 4),
            -1.0,
            "last inside texel before the boundary"
        );
        assert_eq!(b.sample(8, 4), 1.0);
        assert_eq!(b.sample(11, 4), 4.0);
        assert_eq!(
            b.sample(4, 4),
            -4.0,
            "inside is negative (4 texels from the boundary texel at x=8)"
        );
    }

    #[test]
    fn corner_distance_is_euclidean() {
        // Single inside texel at (4,4) in a 10x10 field.
        let mut b = SdfBaker::new(10, 10);
        b.bake_dirty(|x, y| x == 4 && y == 4).unwrap();
        let d = b.sample(5, 5);
        assert!(
            (d - std::f32::consts::SQRT_2).abs() < 1e-4,
            "diagonal = sqrt(2), got {d}"
        );
        assert_eq!(b.sample(4, 6), 2.0);
    }

    #[test]
    fn distances_clamp_at_the_configured_radius() {
        let mut b = SdfBaker::new(64, 4);
        b.set_clamp(8.0);
        b.bake_dirty(|_x, _y| true).unwrap(); // all inside
        assert_eq!(b.sample(63, 1), -8.0, "clamped, not -63");
    }

    #[test]
    fn dirty_rect_matches_full_bake() {
        // A local edit rebaked dirty must equal a from-scratch bake.
        let inside = |x: i32, y: i32| (2..6).contains(&x) && (2..6).contains(&y);
        let mut full = SdfBaker::new(16, 16);
        full.bake_dirty(inside).unwrap();

        let mut inc = SdfBaker::new(16, 16);
        inc.bake_dirty(|_x, _y| false).unwrap(); // empty baseline
        inc.mark_dirty(Rect {
            x0: 2,
            y0: 2,
            x1: 6,
            y1: 6,
        });
        inc.bake_dirty(inside).unwrap();
        assert_eq!(inc.field(), full.field(), "dirty rebake must be exact");
        assert!(inc.bake_dirty(inside).is_none(), "clean after bake");
    }

    #[test]
    fn no_dirty_no_work() {
        let mut b = SdfBaker::new(4, 4);
        b.bake_dirty(|_x, _y| true).unwrap();
        assert!(
            b.bake_dirty(|_x, _y| true).is_none(),
            "clean texture bakes nothing"
        );
    }
}
