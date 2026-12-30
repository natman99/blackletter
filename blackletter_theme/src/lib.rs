//! Visual identity (plan §3.7): UI-agnostic palette + map tokens with
//! WCAG AA gates. Pure data — the same tokens feed `bevy_ui` styles,
//! `.wesl` shader uniforms, and the web client (exported as CSS
//! custom properties). Colors are sRGB 8-bit per channel; contrast
//! math is WCAG relative luminance.

/// UI-surface tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg: Rgb,
    pub surface: Rgb,
    pub surface_alt: Rgb,
    pub border: Rgb,
    pub border_strong: Rgb,
    pub text: Rgb,
    pub text_dim: Rgb,
    pub text_faint: Rgb,
    pub accent: Rgb,
    pub accent_dim: Rgb,
    pub success: Rgb,
    pub warning: Rgb,
    pub danger: Rgb,
    pub info: Rgb,
    /// Ally/PC semantic (the rubrication vocabulary: friendly rings,
    /// cleared states). Distinct from `success` (a status color) the
    /// way `party` marks *who*, not *how well*.
    pub party: Rgb,
    /// Active-spell semantic (AoE fills, spell overlays).
    pub arcane: Rgb,
}

/// Map-vocabulary tokens (what the map shaders and rails draw with).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapTokens {
    pub room_fill: Rgb,
    pub room_stroke: Rgb,
    pub corridor_fill: Rgb,
    pub wall_dark: Rgb,
    pub wall_light: Rgb,
    pub grid: Rgb,
    pub grid_major: Rgb,
    pub hatch: Rgb,
    pub fog: Rgb,
    pub fog_dm_scrim: Rgb,
    pub token_ring: Rgb,
    pub aoe_fill: Rgb,
    pub aoe_stroke: Rgb,
    pub ping: Rgb,
    pub preview_ok: Rgb,
    pub preview_bad: Rgb,
    /// Soft torch/brazier tint for token light discs (plan §2.1:
    /// the four extra map tokens). A low-alpha WASH color, not a UI
    /// component — it never carries text or a stroke, so the AA gate
    /// does not bind it; it must stay a warm hue distinct from
    /// `accent` so light reads as light, not as selection.
    pub light_warm: Rgb,
}

/// sRGB color, 8-bit channels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    #[must_use]
    pub const fn hex(v: u32) -> Self {
        Self(
            ((v >> 16) & 0xFF) as u8,
            ((v >> 8) & 0xFF) as u8,
            (v & 0xFF) as u8,
        )
    }

    /// WCAG 2.1 relative luminance (sRGB-linearized channels).
    #[must_use]
    pub fn luminance(self) -> f64 {
        fn lin(c: u8) -> f64 {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }
}

/// WCAG contrast ratio between two colors (1.0..=21.0).
#[must_use]
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (mut hi, mut lo) = (a.luminance(), b.luminance());
    if lo > hi {
        std::mem::swap(&mut hi, &mut lo);
    }
    (hi + 0.05) / (lo + 0.05)
}

/// Charcoal & Gold (the default dark identity). The mockup pass
/// pinned the surface steps to the drafting-table spec (`bg`
/// #121216, `room_fill` #1F1F26) and the rubrication accents to
/// their locked hexes (`accent` #C89B3C, `danger` #DA6666, `party`
/// #529E77, `arcane` #8A86EA); the AA gate re-verified every pair.
#[must_use]
pub fn charcoal_gold() -> (Palette, MapTokens) {
    let p = Palette {
        bg: Rgb::hex(0x121216),
        surface: Rgb::hex(0x1B1B20),
        surface_alt: Rgb::hex(0x24242B),
        border: Rgb::hex(0x3A3A42),
        border_strong: Rgb::hex(0x54545E),
        text: Rgb::hex(0xE8E6E1),
        text_dim: Rgb::hex(0xA8A6A0),
        text_faint: Rgb::hex(0x777570),
        accent: Rgb::hex(0xC89B3C),
        accent_dim: Rgb::hex(0x8A6F33),
        success: Rgb::hex(0x7FA651),
        warning: Rgb::hex(0xD2A24B),
        danger: Rgb::hex(0xDA6666),
        info: Rgb::hex(0x6E93B8),
        party: Rgb::hex(0x529E77),
        arcane: Rgb::hex(0x8A86EA),
    };
    let m = MapTokens {
        room_fill: Rgb::hex(0x1F1F26),
        room_stroke: Rgb::hex(0xC89B3C),
        corridor_fill: Rgb::hex(0x1B1B21),
        wall_dark: Rgb::hex(0x0C0C10),
        wall_light: Rgb::hex(0x2E2E36),
        grid: Rgb::hex(0x2A2A32),
        grid_major: Rgb::hex(0x3A3A44),
        hatch: Rgb::hex(0x3E3E46),
        fog: Rgb::hex(0x0A0B0E),
        fog_dm_scrim: Rgb::hex(0x14161C),
        token_ring: Rgb::hex(0xE8E6E1),
        aoe_fill: Rgb::hex(0x8A86EA),
        aoe_stroke: Rgb::hex(0xA8A4F2),
        ping: Rgb::hex(0xC89B3C),
        preview_ok: Rgb::hex(0x4C8A6E),
        preview_bad: Rgb::hex(0xDA6666),
        // The disc wash the app drew hardcoded before this token
        // existed (srgba 0.95,0.80,0.45), kept verbatim so the
        // token-light look does not shift under the tokenization.
        light_warm: Rgb::hex(0xF2CC73),
    };
    (p, m)
}

/// Vellum Light (projector / daylight rooms).
#[must_use]
pub fn vellum_light() -> (Palette, MapTokens) {
    let p = Palette {
        bg: Rgb::hex(0xF2EFE7),
        surface: Rgb::hex(0xE8E4D9),
        surface_alt: Rgb::hex(0xDCD7C9),
        border: Rgb::hex(0xC4BEAC),
        border_strong: Rgb::hex(0xA8A18C),
        text: Rgb::hex(0x24221E),
        text_dim: Rgb::hex(0x5A564C),
        text_faint: Rgb::hex(0x7C776A),
        accent: Rgb::hex(0x7A5C1E),
        accent_dim: Rgb::hex(0x9A7C3E),
        success: Rgb::hex(0x2F6B4C),
        warning: Rgb::hex(0x8A6512),
        danger: Rgb::hex(0xA03A30),
        info: Rgb::hex(0x2F5A7A),
        party: Rgb::hex(0x2F6B4C),
        arcane: Rgb::hex(0x5A5AA8),
    };
    let m = MapTokens {
        room_fill: Rgb::hex(0xFAF7EF),
        room_stroke: Rgb::hex(0x7A5C1E),
        corridor_fill: Rgb::hex(0xF0ECDF),
        wall_dark: Rgb::hex(0x2A2822),
        wall_light: Rgb::hex(0x8B8574),
        grid: Rgb::hex(0xD5CFBE),
        grid_major: Rgb::hex(0xBDB5A0),
        hatch: Rgb::hex(0xC9C2B0),
        fog: Rgb::hex(0x3A3831),
        fog_dm_scrim: Rgb::hex(0xCFC9B8),
        token_ring: Rgb::hex(0x24221E),
        aoe_fill: Rgb::hex(0x5A5AA8),
        aoe_stroke: Rgb::hex(0x44448C),
        ping: Rgb::hex(0x7A5C1E),
        preview_ok: Rgb::hex(0x2F6B4C),
        preview_bad: Rgb::hex(0xA03A30),
        // Warm ink wash on vellum: warm but darker than the paper,
        // so a torch disc reads as a warm cast, not a bright hole.
        light_warm: Rgb::hex(0xB8862F),
    };
    (p, m)
}

/// High Contrast (accessibility / bright rooms).
#[must_use]
pub fn high_contrast() -> (Palette, MapTokens) {
    let p = Palette {
        bg: Rgb::hex(0x000000),
        surface: Rgb::hex(0x101010),
        surface_alt: Rgb::hex(0x202020),
        border: Rgb::hex(0x808080),
        border_strong: Rgb::hex(0xB0B0B0),
        text: Rgb::hex(0xFFFFFF),
        text_dim: Rgb::hex(0xD0D0D0),
        text_faint: Rgb::hex(0xA0A0A0),
        accent: Rgb::hex(0xFFD700),
        accent_dim: Rgb::hex(0xC8A800),
        success: Rgb::hex(0x40E070),
        warning: Rgb::hex(0xFFA500),
        danger: Rgb::hex(0xFF6060),
        info: Rgb::hex(0x66B2FF),
        party: Rgb::hex(0x40E070),
        arcane: Rgb::hex(0x9F9FFF),
    };
    let m = MapTokens {
        room_fill: Rgb::hex(0x181818),
        room_stroke: Rgb::hex(0xFFD700),
        corridor_fill: Rgb::hex(0x101010),
        wall_dark: Rgb::hex(0x000000),
        wall_light: Rgb::hex(0xFFFFFF),
        grid: Rgb::hex(0x606060),
        grid_major: Rgb::hex(0x909090),
        hatch: Rgb::hex(0x707070),
        fog: Rgb::hex(0x000000),
        fog_dm_scrim: Rgb::hex(0x262626),
        token_ring: Rgb::hex(0xFFFFFF),
        aoe_fill: Rgb::hex(0x9F9FFF),
        aoe_stroke: Rgb::hex(0xFFFFFF),
        ping: Rgb::hex(0xFFD700),
        preview_ok: Rgb::hex(0x40E070),
        preview_bad: Rgb::hex(0xFF6060),
        // High-contrast torch wash: saturated warm amber, distinct
        // from the gold accent (which stays the UI/selection hue).
        light_warm: Rgb::hex(0xFFB84D),
    };
    (p, m)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The WCAG AA gate (plan §3.7): body text >= 4.5:1 against every
    /// surface; large text / UI components >= 3:1; accent >= 3:1
    /// against bg/surface/surface_alt. Runs for all three palettes.
    fn assert_aa(name: &str, p: &Palette) {
        for (sname, s) in [
            ("bg", p.bg),
            ("surface", p.surface),
            ("surface_alt", p.surface_alt),
        ] {
            assert!(
                contrast(p.text, s) >= 4.5,
                "{name}: text on {sname} = {:.2}, need >= 4.5",
                contrast(p.text, s)
            );
            assert!(
                contrast(p.accent, s) >= 3.0,
                "{name}: accent on {sname} = {:.2}, need >= 3.0",
                contrast(p.accent, s)
            );
            // text_dim is "large text / secondary": AA large is 3:1.
            assert!(
                contrast(p.text_dim, s) >= 3.0,
                "{name}: text_dim on {sname} = {:.2}, need >= 3.0",
                contrast(p.text_dim, s)
            );
        }
        // Status colors must read as UI on bg (3:1).
        for (cname, c) in [
            ("success", p.success),
            ("warning", p.warning),
            ("danger", p.danger),
            ("info", p.info),
            ("party", p.party),
            ("arcane", p.arcane),
        ] {
            assert!(
                contrast(c, p.bg) >= 3.0,
                "{name}: {cname} on bg = {:.2}, need >= 3.0",
                contrast(c, p.bg)
            );
        }
    }

    #[test]
    fn palettes_pass_wcag_aa() {
        assert_aa("charcoal_gold", &charcoal_gold().0);
        assert_aa("vellum_light", &vellum_light().0);
        assert_aa("high_contrast", &high_contrast().0);
    }

    /// `light_warm` is a wash, not a UI component (module docs):
    /// the gate that binds it is hue, not contrast — it must stay a
    /// warm hue distinct from the gold `accent` so a torch disc
    /// never reads as a selection marker.
    #[test]
    fn light_warm_is_distinct_from_accent() {
        for (name, m, p) in [
            ("charcoal_gold", charcoal_gold().1, charcoal_gold().0),
            ("vellum_light", vellum_light().1, vellum_light().0),
            ("high_contrast", high_contrast().1, high_contrast().0),
        ] {
            let dr = i32::from(m.light_warm.0) - i32::from(p.accent.0);
            let dg = i32::from(m.light_warm.1) - i32::from(p.accent.1);
            let db = i32::from(m.light_warm.2) - i32::from(p.accent.2);
            let dist = (dr * dr + dg * dg + db * db) as f64;
            assert!(
                dist > 30.0 * 30.0,
                "{name}: light_warm too close to accent (dist {dist:.0})"
            );
        }
    }

    #[test]
    fn contrast_math_matches_known_pairs() {
        // Black on white is 21:1; white on white is 1:1.
        assert!((contrast(Rgb::hex(0x000000), Rgb::hex(0xFFFFFF)) - 21.0).abs() < 0.01);
        assert!((contrast(Rgb::hex(0xFFFFFF), Rgb::hex(0xFFFFFF)) - 1.0).abs() < 0.01);
        // Symmetry.
        let a = Rgb::hex(0x123456);
        let b = Rgb::hex(0xEDCBA9);
        assert!((contrast(a, b) - contrast(b, a)).abs() < 1e-9);
    }
}
