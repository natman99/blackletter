//! The shared Visual Grammar (Typeset Ledger refactor): every gizmo,
//! overlay, and shader pulls its line weights, casing, motion curve,
//! and Z-layers from this one module instead of styling in
//! isolation. The rule of the module: color enters only through
//! `blackletter_theme` tokens (no hardcoded hex in gizmos or WGSL
//! uniforms — the theme cycle must re-skin every effect), and every
//! colored line carries the same 1px `bg` knock-out casing so
//! overlays cut cleanly across monochrome Draft rooms and full-color
//! `.uvtt` imports.
//!
//! Three standardized line weights:
//!
//! - `HAIRLINE` (1.0px) — tethers, cover sightlines, grid ticks,
//!   secondary contours, casings.
//! - `PRIMARY` (2.0px) — movement paths, zone perimeters, active
//!   turn brackets.
//! - `EMPHASIS` (3.0px) — token semantic rings and active selection
//!   only.
//!
//! One line-style language across the whole app:
//!
//! - **Solid** = physical, confirmed, within normal limits.
//! - **Dashed** = projected, magical, conditional, or over-limit.
//! - **Hatched / ticked** = area cost or shroud.
//!
//! Motion budget: transient VFX share one ease-out curve and a
//! 150–300ms lifetime, then despawn cleanly — nothing idles, so the
//! renderer drops back to zero GPU draw at rest.

use std::f32::consts::PI;

/// Hairline weight, in screen px (tethers, sightlines, ticks,
/// casings).
pub const HAIRLINE_PX: f32 = 1.0;
/// Primary weight, in screen px (paths, zone perimeters, brackets).
pub const PRIMARY_PX: f32 = 2.0;
/// Emphasis weight, in screen px (token rings, active selection).
pub const EMPHASIS_PX: f32 = 3.0;

/// The universal knock-out casing every colored line carries: 1px
/// of `bg` just outside the stroke.
pub const CASING_PX: f32 = HAIRLINE_PX;

/// Shortest transient VFX lifetime (state transitions: LoS reveal,
/// zone placement settle).
pub const VFX_MIN_SECS: f32 = 0.15;
/// Longest transient VFX lifetime (pings, hit flashes, rays). No
/// effect may idle past this: it despawns and the frame goes quiet.
pub const VFX_MAX_SECS: f32 = 0.30;

/// The one shared ease-out curve (no bounce, no elastic overshoot):
/// `t` in 0..=1 -> eased 0..=1, decelerating into rest.
#[must_use]
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t)
}

/// Deterministic Z-layer table: effects never Z-fight because every
/// spawn quotes one of these constants. Lower draws first (under).
/// The fog quads sit at 500/501 (above tokens, below UI) by
/// long-standing exception — the veil must cover the whole board.
pub mod z {
    /// Map art / graded backdrop.
    pub const MAP_FLOOR: f32 = -1.0;
    /// Token light discs (under the token stack).
    pub const LIGHT_DISCS: f32 = -0.7;
    /// Zone interiors and perimeters (under tokens).
    pub const GROUND_ZONES: f32 = -0.4;
    /// Token bodies and rings.
    pub const TOKENS: f32 = 0.0;
    /// Movement paths, previews, selection, anchors.
    pub const MOVEMENT_PATH: f32 = 0.9;
    /// Sightlines and measurement rays.
    pub const SIGHTLINES: f32 = 1.2;
    /// Pings and attention rings (top of the map stack).
    pub const PINGS: f32 = 1.5;
    /// Zone badges (the clickable tag chips; above pings so a badge
    /// stays clickable over an attention ring).
    pub const ZONE_BADGES: f32 = 1.8;
    /// The fog veil quads (see module docs: the standing exception).
    pub const FOG_VEIL: f32 = 500.0;
    /// UI chrome (rails, pills, banners).
    pub const UI: f32 = 501.0;
}

/// Zone hatch pattern codes (the `pattern_kind` uniform of the zone
/// shader): pattern-coding the interior keeps zones readable with
/// color blind off and lets overlapping zones crosshatch instead of
/// blending into mud.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZonePattern {
    /// Monochrome `+` stipple, no color tint: difficult terrain /
    /// rubble.
    Stipple,
    /// 45-degree diagonal hatch over a flat fill: damage hazards.
    Hatch,
    /// Crosshatch: arcane control (Web, Darkness, Hypnotic Pattern).
    Crosshatch,
    /// Near-clear interior + dashed perimeter: moving token auras
    /// (Spirit Guardians, Aura of Protection).
    Aura,
}

impl ZonePattern {
    /// The WGSL uniform code (mirrored by `zone.wesl`).
    #[must_use]
    pub const fn code(self) -> u32 {
        match self {
            ZonePattern::Stipple => 0,
            ZonePattern::Hatch => 1,
            ZonePattern::Crosshatch => 2,
            ZonePattern::Aura => 3,
        }
    }
}

/// Hatch angle for the n-th live zone: each zone gets its own angle
/// so overlaps read as a crisp crosshatch instead of two blended
/// translucent fills. The cycle is 45, -45, 0, 90 degrees.
#[must_use]
pub fn zone_hatch_angle(index: usize) -> f32 {
    match index % 4 {
        0 => PI / 4.0,
        1 => -PI / 4.0,
        2 => 0.0,
        _ => PI / 2.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_out_endpoints_and_monotonicity() {
        assert_eq!(ease_out(0.0), 0.0);
        assert_eq!(ease_out(1.0), 1.0);
        // Clamped outside the domain (a stale VFX age must not
        // produce negative alpha).
        assert_eq!(ease_out(2.0), 1.0);
        assert_eq!(ease_out(-1.0), 0.0);
        let mut last = -1.0;
        for i in 0..=10 {
            let v = ease_out(i as f32 / 10.0);
            assert!(v >= last, "ease_out must be monotonic");
            last = v;
        }
        // Ease-OUT: the first half covers more than half the range.
        assert!(ease_out(0.5) > 0.5);
    }

    #[test]
    fn zone_hatch_angles_cycle_four() {
        let a = zone_hatch_angle(0);
        assert!((a - PI / 4.0).abs() < 1e-6);
        assert!((zone_hatch_angle(1) + PI / 4.0).abs() < 1e-6);
        assert_eq!(zone_hatch_angle(2), 0.0);
        assert!((zone_hatch_angle(3) - PI / 2.0).abs() < 1e-6);
        // The cycle repeats: overlapping zones never share an angle
        // until the fifth.
        assert_eq!(zone_hatch_angle(4), zone_hatch_angle(0));
    }

    #[test]
    fn pattern_codes_are_distinct() {
        let mut codes = [
            ZonePattern::Stipple.code(),
            ZonePattern::Hatch.code(),
            ZonePattern::Crosshatch.code(),
            ZonePattern::Aura.code(),
        ];
        codes.sort_unstable();
        let unique = codes.windows(2).filter(|w| w[0] != w[1]).count() + 1;
        assert_eq!(unique, 4, "codes must be distinct");
    }

    #[test]
    fn z_layers_are_ordered() {
        // The table's contract: each band strictly above the last,
        // so a spawn quoting a constant cannot Z-fight its neighbors.
        assert!(z::MAP_FLOOR < z::LIGHT_DISCS);
        assert!(z::LIGHT_DISCS < z::GROUND_ZONES);
        assert!(z::GROUND_ZONES < z::TOKENS);
        assert!(z::TOKENS < z::MOVEMENT_PATH);
        assert!(z::MOVEMENT_PATH < z::SIGHTLINES);
        assert!(z::SIGHTLINES < z::PINGS);
        assert!(z::PINGS < z::FOG_VEIL);
        assert!(z::FOG_VEIL < z::UI);
    }

    #[test]
    fn motion_budget_bounds() {
        assert!(VFX_MIN_SECS <= VFX_MAX_SECS);
        // The budget is the spec: 150-300ms, nothing idles.
        assert_eq!(VFX_MIN_SECS, 0.15);
        assert_eq!(VFX_MAX_SECS, 0.30);
    }
}
