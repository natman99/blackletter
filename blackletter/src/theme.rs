//! Unified theme system (replaces the old dungeon `Palette` and the ~110
//! scattered hex literals). One token vocabulary, three built-in palettes,
//! runtime-switchable, system-following by default.
//!
//! Views read tokens through the free functions (`theme::text()`,
//! `theme::raised()`, ...) at render time. The resolved palette lives in a
//! thread-local because gpui renders on the main thread and the token calls
//! sit deep in element chains that have no `cx` in reach. A theme change
//! bumps `generation()`; the root calls `window.refresh()` so the whole
//! tree re-renders, and cached wiki panels compare `generation()` in their
//! composer to bust their cache (gpui `cached(style)` freezes until the
//! entity is notified).

use gpui::{Hsla, WindowAppearance};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;

/// Every color the UI may ask for, by role. Themes are palettes over this
/// vocabulary; views never name raw colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    // Surfaces, darkest to most prominent.
    pub bg: Hsla,
    pub surface: Hsla,
    pub surface_alt: Hsla,
    pub raised: Hsla,
    pub active: Hsla,
    pub border: Hsla,
    pub border_strong: Hsla,
    // Ink, brightest to dimmest.
    pub text: Hsla,
    pub subtext: Hsla,
    pub muted: Hsla,
    pub faint: Hsla,
    pub dim: Hsla,
    pub disabled: Hsla,
    // Semantic accents.
    pub accent: Hsla,
    pub accent_hover: Hsla,
    /// Ink for text drawn ON a solid `accent` fill.
    pub accent_text: Hsla,
    pub danger: Hsla,
    pub warn: Hsla,
    pub good: Hsla,
    /// Spell-slot meters, `eligible` badges, arcane links.
    pub arcane: Hsla,
    pub select: Hsla,
    pub scrim: Hsla,
    // Dungeon map roles. Node states come in fill+ink PAIRS: a node may
    // never invert its fill without inverting its foreground too
    // (design-language.md §5), and each pair holds the WCAG floor.
    pub room_fill: Hsla,
    pub room_text: Hsla,
    pub room_fill_visited: Hsla,
    pub room_text_visited: Hsla,
    pub room_fill_active: Hsla,
    pub room_text_active: Hsla,
    pub room_border: Hsla,
    pub party: Hsla,
}

/// The built-in palettes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteKind {
    /// Cool blue-gray dark (the app's original look).
    Slate,
    /// Warm paper light with gold accents.
    Light,
    /// Burnished gold on charcoal — the app icon's palette.
    Gold,
}

impl Palette {
    pub fn build(kind: PaletteKind) -> Palette {
        // hsla keeps the dungeon's original hand-tuned map ramp for slate;
        // gpui's Hsla is HSLA with normalized h.
        const fn hsla(h: f32, s: f32, l: f32, a: f32) -> Hsla {
            Hsla { h, s, l, a }
        }
        match kind {
            PaletteKind::Slate => Palette {
                bg: gpui::rgb(0x1a_1a_27).into(),
                surface: gpui::rgb(0x24_24_30).into(),
                surface_alt: gpui::rgb(0x31_32_44).into(),
                raised: gpui::rgb(0x35_35_48).into(),
                active: gpui::rgb(0x38_3a_54).into(),
                border: gpui::rgb(0x31_32_44).into(),
                border_strong: gpui::rgb(0x58_5b_70).into(),
                text: gpui::rgb(0xcd_d6_f4).into(),
                subtext: gpui::rgb(0xba_b2_c8).into(),
                muted: gpui::rgb(0x9c_af_c9).into(),
                faint: gpui::rgb(0x99_9f_bf).into(),
                dim: gpui::rgb(0x7d_81_99).into(),
                disabled: gpui::rgb(0x5a_5e_78).into(),
                accent: gpui::rgb(0xf3_8b_a8).into(),
                accent_hover: gpui::rgb(0xf5_c2_e7).into(),
                accent_text: gpui::rgb(0x1e_1e_2e).into(),
                danger: gpui::rgb(0xf3_8b_8b).into(),
                warn: gpui::rgb(0xe0_af_68).into(),
                good: gpui::rgb(0x8f_c8_6a).into(),
                arcane: gpui::rgb(0x91_b9_fb).into(),
                select: gpui::rgb(0x91_d1_d1).into(),
                scrim: hsla(0., 0., 0., 0.45),
                room_fill: hsla(0.63, 0.22, 0.20, 1.0),
                room_text: gpui::rgb(0xcd_d6_f4).into(),
                // The old hardcoded searched/cleared dims, now tokens.
                room_fill_visited: hsla(0.62, 0.12, 0.16, 1.0),
                room_text_visited: gpui::rgb(0xcd_d6_f4).into(),
                room_fill_active: hsla(0.66, 0.28, 0.26, 1.0),
                room_text_active: gpui::rgb(0xcd_d6_f4).into(),
                room_border: hsla(0.62, 0.18, 0.38, 1.0),
                party: hsla(0.33, 0.55, 0.60, 1.0),
            },
            // Charcoal & Gold (user palette, AA-corrected): the icon's
            // burnished gold on warm charcoal. `dim` and `danger` were
            // bumped from the source table to clear WCAG floors (see
            // the contrast test).
            PaletteKind::Gold => Palette {
                bg: gpui::rgb(0x121216).into(),
                surface: gpui::rgb(0x1e_1e_27).into(),
                surface_alt: gpui::rgb(0x28_28_31).into(),
                raised: gpui::rgb(0x2b_24_18).into(),
                active: gpui::rgb(0x33_29_1b).into(),
                border: gpui::rgb(0x2a_2a_34).into(),
                border_strong: gpui::rgb(0x3e_3e_4c).into(),
                text: gpui::rgb(0xec_e8_df).into(),
                subtext: gpui::rgb(0xc6_c0_b5).into(),
                muted: gpui::rgb(0xa3_9e_93).into(),
                faint: gpui::rgb(0xa6_a0_96).into(),
                dim: gpui::rgb(0x96_90_86).into(),
                disabled: gpui::rgb(0x55_52_4b).into(),
                accent: gpui::rgb(0xc8_9b_3c).into(),
                accent_hover: gpui::rgb(0xe0_b8_5c).into(),
                accent_text: gpui::rgb(0x121216).into(),
                danger: gpui::rgb(0xda_66_66).into(),
                // Warn/arcane/good re-tuned for the badge-on-tint floor
                // (§8): semantic text on its own 15% tint must hold AA
                // on every panel fill, not just the bare fills.
                warn: gpui::rgb(0xe5_a0_55).into(),
                good: gpui::rgb(0x6f_b8_92).into(),
                arcane: gpui::rgb(0x8a_a6_ea).into(),
                select: gpui::rgb(0xe0_b8_5c).into(),
                scrim: hsla(0., 0., 0., 0.55),
                room_fill: gpui::rgb(0x1f_1f_26).into(),
                room_text: gpui::rgb(0xec_e8_df).into(),
                room_fill_visited: gpui::rgb(0x17_17_1c).into(),
                room_text_visited: gpui::rgb(0xec_e8_df).into(),
                room_fill_active: gpui::rgb(0x33_29_1b).into(),
                room_text_active: gpui::rgb(0xec_e8_df).into(),
                room_border: gpui::rgb(0x3e_3e_4c).into(),
                party: gpui::rgb(0x52_9e_77).into(),
            },
            // Iron-Gall Ink & Vellum: warm paper light. `accent` sits a
            // step below the table's #966D1B so gold-on-paper text holds
            // AA on the active-tab fill; `warn` likewise.
            PaletteKind::Light => Palette {
                bg: gpui::rgb(0xf5_f2_eb).into(),
                surface: gpui::rgb(0xe9_e3_d6).into(),
                surface_alt: gpui::rgb(0xfa_f8_f4).into(),
                raised: gpui::rgb(0xe8_de_c6).into(),
                active: gpui::rgb(0xe1_d7_c4).into(),
                border: gpui::rgb(0xd8_d1_c3).into(),
                border_strong: gpui::rgb(0xb8_af_9e).into(),
                text: gpui::rgb(0x1c_1a_17).into(),
                subtext: gpui::rgb(0x3a_35_2e).into(),
                muted: gpui::rgb(0x5c_56_4c).into(),
                faint: gpui::rgb(0x6a_62_57).into(),
                dim: gpui::rgb(0x83_7b_6e).into(),
                disabled: gpui::rgb(0xa8_a0_93).into(),
                accent: gpui::rgb(0x7a_56_12).into(),
                accent_hover: gpui::rgb(0x63_43_0d).into(),
                accent_text: gpui::rgb(0xfa_f8_f4).into(),
                danger: gpui::rgb(0xb33232).into(),
                // good/warn/arcane re-tuned for the badge-on-tint
                // floor (§8), same as the Gold palette above.
                warn: gpui::rgb(0x80_44_06).into(),
                good: gpui::rgb(0x22_60_3f).into(),
                arcane: gpui::rgb(0x35_50_8e).into(),
                select: gpui::rgb(0x63_43_0d).into(),
                scrim: hsla(0., 0., 0., 0.35),
                room_fill: gpui::rgb(0xea_e4_d6).into(),
                room_text: gpui::rgb(0x1c_1a_17).into(),
                room_fill_visited: gpui::rgb(0xd8_d1_c3).into(),
                room_text_visited: gpui::rgb(0x1c_1a_17).into(),
                // The light palette INVERTS active-encounter nodes — and
                // the ink inverts with them (the §5 contrast rule).
                room_fill_active: gpui::rgb(0x3a_35_2e).into(),
                room_text_active: gpui::rgb(0xfa_f8_f4).into(),
                room_border: gpui::rgb(0xb8_af_9e).into(),
                party: gpui::rgb(0x27_6b_47).into(),
            },
        }
    }
}

/// What the user picked (persisted in `session.json`). `System` follows the
/// OS appearance live via gpui's appearance portal observer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSetting {
    #[default]
    System,
    Slate,
    Light,
    Gold,
}

impl ThemeSetting {
    /// ctrl-t cycle order.
    pub fn next(self) -> ThemeSetting {
        match self {
            ThemeSetting::System => ThemeSetting::Slate,
            ThemeSetting::Slate => ThemeSetting::Light,
            ThemeSetting::Light => ThemeSetting::Gold,
            ThemeSetting::Gold => ThemeSetting::System,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeSetting::System => "system",
            ThemeSetting::Slate => "slate",
            ThemeSetting::Light => "light",
            ThemeSetting::Gold => "gold",
        }
    }
}

/// Which palette a setting resolves to under a system appearance.
/// System-dark resolves to GOLD (the icon palette is the app's dark face);
/// slate stays available as an explicit choice.
pub fn resolve(setting: ThemeSetting, appearance: WindowAppearance) -> PaletteKind {
    match setting {
        ThemeSetting::Slate => PaletteKind::Slate,
        ThemeSetting::Light => PaletteKind::Light,
        ThemeSetting::Gold => PaletteKind::Gold,
        ThemeSetting::System => match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => PaletteKind::Gold,
            _ => PaletteKind::Light,
        },
    }
}

struct ThemeState {
    setting: ThemeSetting,
    kind: PaletteKind,
    palette: Palette,
    generation: u64,
}

thread_local! {
    static THEME: RefCell<ThemeState> = RefCell::new(ThemeState {
        setting: ThemeSetting::System,
        kind: PaletteKind::Slate,
        palette: Palette::build(PaletteKind::Slate),
        generation: 0,
    });
}

/// Install a setting under a system appearance. Returns whether the
/// resolved palette actually changed (callers refresh the window only then).
pub fn set_theme(setting: ThemeSetting, appearance: WindowAppearance) -> bool {
    THEME.with(|t| {
        let mut t = t.borrow_mut();
        let kind = resolve(setting, appearance);
        if t.setting == setting && t.kind == kind {
            return false;
        }
        t.setting = setting;
        t.kind = kind;
        t.palette = Palette::build(kind);
        t.generation += 1;
        true
    })
}

pub fn setting() -> ThemeSetting {
    THEME.with(|t| t.borrow().setting)
}

/// Whether the resolved palette is one of the dark faces.
pub fn is_dark() -> bool {
    THEME.with(|t| matches!(t.borrow().kind, PaletteKind::Slate | PaletteKind::Gold))
}

/// Bumped on every palette change; cached panels compare it.
pub fn generation() -> u64 {
    THEME.with(|t| t.borrow().generation)
}

fn token(get: fn(&Palette) -> Hsla) -> Hsla {
    THEME.with(|t| get(&t.borrow().palette))
}

// Token accessors — the only way views name colors.
pub fn bg() -> Hsla {
    token(|p| p.bg)
}
pub fn surface() -> Hsla {
    token(|p| p.surface)
}
pub fn surface_alt() -> Hsla {
    token(|p| p.surface_alt)
}
pub fn raised() -> Hsla {
    token(|p| p.raised)
}
pub fn active() -> Hsla {
    token(|p| p.active)
}
pub fn border() -> Hsla {
    token(|p| p.border)
}
pub fn border_strong() -> Hsla {
    token(|p| p.border_strong)
}
pub fn text() -> Hsla {
    token(|p| p.text)
}
pub fn subtext() -> Hsla {
    token(|p| p.subtext)
}
pub fn muted() -> Hsla {
    token(|p| p.muted)
}
pub fn faint() -> Hsla {
    token(|p| p.faint)
}
pub fn dim() -> Hsla {
    token(|p| p.dim)
}
pub fn disabled() -> Hsla {
    token(|p| p.disabled)
}
pub fn accent() -> Hsla {
    token(|p| p.accent)
}
pub fn accent_hover() -> Hsla {
    token(|p| p.accent_hover)
}
pub fn accent_text() -> Hsla {
    token(|p| p.accent_text)
}
pub fn danger() -> Hsla {
    token(|p| p.danger)
}
pub fn warn() -> Hsla {
    token(|p| p.warn)
}
pub fn good() -> Hsla {
    token(|p| p.good)
}
pub fn arcane() -> Hsla {
    token(|p| p.arcane)
}

/// A semantic color at low alpha, for badge fills and the dungeon dot
/// grid (design-language.md §4: 15% tint under semantic-color text).
pub fn tint(base: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..base }
}
pub fn select() -> Hsla {
    token(|p| p.select)
}
pub fn scrim() -> Hsla {
    token(|p| p.scrim)
}
pub fn room_fill() -> Hsla {
    token(|p| p.room_fill)
}
pub fn room_text() -> Hsla {
    token(|p| p.room_text)
}
pub fn room_fill_visited() -> Hsla {
    token(|p| p.room_fill_visited)
}
pub fn room_text_visited() -> Hsla {
    token(|p| p.room_text_visited)
}
pub fn room_fill_active() -> Hsla {
    token(|p| p.room_fill_active)
}
pub fn room_text_active() -> Hsla {
    token(|p| p.room_text_active)
}
pub fn room_border() -> Hsla {
    token(|p| p.room_border)
}
pub fn party() -> Hsla {
    token(|p| p.party)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_dark_resolves_to_gold_light_to_light() {
        assert_eq!(
            resolve(ThemeSetting::System, WindowAppearance::Dark),
            PaletteKind::Gold
        );
        assert_eq!(
            resolve(ThemeSetting::System, WindowAppearance::Light),
            PaletteKind::Light
        );
    }

    #[test]
    fn explicit_settings_ignore_system_appearance() {
        for a in [WindowAppearance::Dark, WindowAppearance::Light] {
            assert_eq!(resolve(ThemeSetting::Slate, a), PaletteKind::Slate);
            assert_eq!(resolve(ThemeSetting::Gold, a), PaletteKind::Gold);
            assert_eq!(resolve(ThemeSetting::Light, a), PaletteKind::Light);
        }
    }

    #[test]
    fn cycle_walks_all_four_and_wraps() {
        let mut s = ThemeSetting::System;
        let mut seen = Vec::new();
        for _ in 0..4 {
            s = s.next();
            seen.push(s.label());
        }
        assert_eq!(seen, ["slate", "light", "gold", "system"]);
        assert_eq!(s, ThemeSetting::System);
    }

    #[test]
    fn set_theme_bumps_generation_only_on_palette_change() {
        let g0 = generation();
        // Force a known start: slate explicit.
        set_theme(ThemeSetting::Slate, WindowAppearance::Light);
        let g1 = generation();
        assert!(!set_theme(ThemeSetting::Slate, WindowAppearance::Dark));
        assert_eq!(generation(), g1);
        assert!(set_theme(ThemeSetting::Gold, WindowAppearance::Dark));
        assert_eq!(generation(), g1 + 1);
        assert_eq!(setting(), ThemeSetting::Gold);
        set_theme(ThemeSetting::System, WindowAppearance::Light);
        assert!(generation() > g0);
    }

    #[test]
    fn all_palettes_fill_every_token() {
        for kind in [PaletteKind::Slate, PaletteKind::Gold, PaletteKind::Light] {
            let p = Palette::build(kind);
            for c in [
                p.bg,
                p.surface,
                p.surface_alt,
                p.raised,
                p.active,
                p.border,
                p.border_strong,
                p.text,
                p.subtext,
                p.muted,
                p.faint,
                p.dim,
                p.disabled,
                p.accent,
                p.accent_hover,
                p.accent_text,
                p.danger,
                p.warn,
                p.good,
                p.arcane,
                p.select,
                p.scrim,
                p.room_fill,
                p.room_text,
                p.room_fill_visited,
                p.room_text_visited,
                p.room_fill_active,
                p.room_text_active,
                p.room_border,
                p.party,
            ] {
                assert!((0.0..=1.0).contains(&c.l) && (0.0..=1.0).contains(&c.a));
            }
        }
    }

    /// WCAG readability gate: every fg/bg pair the UI actually paints
    /// must clear a contrast floor. 4.5 = AA normal text (all row/label
    /// text, incl. text_xs legends); 3.0 = AA large text & UI graphics
    /// (pips, selection); 1.5/1.2 = panel structure borders, which are
    /// supportive (panels separate by surface step, not border
    /// contrast) and exempt from WCAG 1.4.11.
    fn lin(c: f32) -> f32 {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    fn hsl_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
        if s == 0. {
            return (l, l, l);
        }
        let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
        let pr = 2. * l - q;
        let hue = |mut t: f32| {
            if t < 0. {
                t += 1.;
            }
            if t > 1. {
                t -= 1.;
            }
            if t < 1. / 6. {
                pr + (q - pr) * 6. * t
            } else if t < 1. / 2. {
                q
            } else if t < 2. / 3. {
                pr + (q - pr) * (2. / 3. - t) * 6.
            } else {
                pr
            }
        };
        (hue(h + 1. / 3.), hue(h), hue(h - 1. / 3.))
    }
    fn lum(c: Hsla) -> f32 {
        let (r, g, b) = hsl_rgb(c.h, c.s, c.l);
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }
    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (x, y) = (lum(a), lum(b));
        let (hi, lo) = if x > y { (x, y) } else { (y, x) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn every_palette_holds_wcag_contrast_floors() {
        type Tok = fn(&Palette) -> Hsla;
        // (label, fg, bg, floor)
        let pairs: [(&str, Tok, Tok, f32); 30] = [
            ("text/bg", |p| p.text, |p| p.bg, 4.5),
            ("text/surface", |p| p.text, |p| p.surface, 4.5),
            ("text/elevated", |p| p.text, |p| p.surface_alt, 4.5),
            ("text/raised", |p| p.text, |p| p.raised, 4.5),
            ("text/active", |p| p.text, |p| p.active, 4.5),
            ("subtext/bg", |p| p.subtext, |p| p.bg, 4.5),
            ("subtext/surface", |p| p.subtext, |p| p.surface, 4.5),
            ("subtext/elevated", |p| p.subtext, |p| p.surface_alt, 4.5),
            ("muted/bg", |p| p.muted, |p| p.bg, 4.5),
            ("muted/surface", |p| p.muted, |p| p.surface, 4.5),
            ("faint/bg", |p| p.faint, |p| p.bg, 4.5),
            ("faint/surface", |p| p.faint, |p| p.surface, 4.5),
            ("dim/bg (hints)", |p| p.dim, |p| p.bg, 3.0),
            ("dim/surface (hints)", |p| p.dim, |p| p.surface, 3.0),
            ("accent/bg", |p| p.accent, |p| p.bg, 4.5),
            ("accent/surface", |p| p.accent, |p| p.surface, 4.5),
            ("accent/elevated", |p| p.accent, |p| p.surface_alt, 4.5),
            ("accent/raised", |p| p.accent, |p| p.raised, 4.5),
            ("accent/active", |p| p.accent, |p| p.active, 4.5),
            ("danger/bg", |p| p.danger, |p| p.bg, 4.5),
            ("danger/surface", |p| p.danger, |p| p.surface, 4.5),
            ("warn/bg", |p| p.warn, |p| p.bg, 4.5),
            ("warn/surface", |p| p.warn, |p| p.surface, 4.5),
            ("good/bg", |p| p.good, |p| p.bg, 4.5),
            ("good/surface", |p| p.good, |p| p.surface, 4.5),
            ("arcane/surface", |p| p.arcane, |p| p.surface, 4.5),
            ("accent_text/accent", |p| p.accent_text, |p| p.accent, 4.5),
            // Dungeon node states are fill+ink PAIRS (design-language.md
            // §5): whichever way a palette inverts a node, the label
            // ink must clear the floor on that node's fill.
            ("room_text/room_fill", |p| p.room_text, |p| p.room_fill, 4.5),
            (
                "room_text_visited/room_fill_visited",
                |p| p.room_text_visited,
                |p| p.room_fill_visited,
                4.5,
            ),
            (
                "room_text_active/room_fill_active",
                |p| p.room_text_active,
                |p| p.room_fill_active,
                4.5,
            ),
        ];
        for kind in [PaletteKind::Slate, PaletteKind::Gold, PaletteKind::Light] {
            let p = Palette::build(kind);
            for (name, fg, bg, floor) in pairs {
                let c = contrast(fg(&p), bg(&p));
                assert!(c >= floor, "{kind:?} {name}: {c:.2} < {floor}");
            }
            // Badge text on its own 15% tint (design-language.md §4/§8):
            // the tint pulls the fill toward the ink, so the pair must
            // hold against the BLENDED background, computed in RGB.
            fn rgb(c: Hsla) -> (f32, f32, f32) {
                hsl_rgb(c.h, c.s, c.l)
            }
            fn lum_rgb(c: (f32, f32, f32)) -> f32 {
                0.2126 * lin(c.0) + 0.7152 * lin(c.1) + 0.0722 * lin(c.2)
            }
            fn contrast_rgb(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
                let (x, y) = (lum_rgb(a), lum_rgb(b));
                let (hi, lo) = if x > y { (x, y) } else { (y, x) };
                (hi + 0.05) / (lo + 0.05)
            }
            for (name, fg) in [("good", p.good), ("warn", p.warn), ("arcane", p.arcane)] {
                for (bgname, bg) in [("surface", p.surface), ("elevated", p.surface_alt)] {
                    let f = rgb(fg);
                    let b = rgb(bg);
                    let tinted = (
                        f.0 * 0.15 + b.0 * 0.85,
                        f.1 * 0.15 + b.1 * 0.85,
                        f.2 * 0.15 + b.2 * 0.85,
                    );
                    let c = contrast_rgb(f, tinted);
                    assert!(c >= 4.5, "{kind:?} badge {name} on tint/{bgname}: {c:.2}");
                }
            }
            // The selection cursor's 2px accent left bar must read as a
            // graphic (3.0) on BOTH panel fills it sits on (design-
            // language.md §8). The dot grid vs canvas is decorative —
            // exempt by ruling.
            for (bgname, bg) in [("surface", p.surface), ("elevated", p.surface_alt)] {
                let c = contrast(p.accent, bg);
                assert!(c >= 3.0, "{kind:?} accent left bar on {bgname}: {c:.2}");
            }
            // UI graphics (pips/selection) on every fill: 3.0.
            for (bgname, bg) in [("bg", p.bg), ("surface", p.surface), ("raised", p.raised)] {
                let c = contrast(p.arcane, bg);
                assert!(c >= 3.0, "{kind:?} arcane pips on {bgname}: {c:.2}");
                let c = contrast(p.select, bg);
                assert!(c >= 3.0, "{kind:?} select on {bgname}: {c:.2}");
            }
            // Structure borders: supportive, low floor but present.
            assert!(
                contrast(p.border_strong, p.bg) >= 1.5,
                "{kind:?} border_strong"
            );
            assert!(contrast(p.border, p.bg) >= 1.2, "{kind:?} border");
            // Adjacent panel surfaces must step against each other so
            // panels read as panels (the whole point of the ramp).
            // Dark ramps compress near black; 1.10 is the practical
            // floor — structure (canvas gutters + borders) carries the
            // rest. `raised`/`active` are hue-tinted fills, exempt.
            for (a, b, name) in [
                (p.bg, p.surface, "bg->surface"),
                (p.surface, p.surface_alt, "surface->elevated"),
            ] {
                let c = contrast(a, b);
                assert!(c >= 1.10, "{kind:?} {name} step too flat: {c:.2}");
            }
        }
    }
}
