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
    pub danger: Hsla,
    pub warn: Hsla,
    pub good: Hsla,
    pub select: Hsla,
    pub scrim: Hsla,
    // Dungeon map roles.
    pub room_fill: Hsla,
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
                bg: gpui::rgb(0x1e_1e_2e).into(),
                surface: gpui::rgb(0x24_24_30).into(),
                surface_alt: gpui::rgb(0x31_32_44).into(),
                raised: gpui::rgb(0x35_35_48).into(),
                active: gpui::rgb(0x45_47_66).into(),
                border: gpui::rgb(0x31_32_44).into(),
                border_strong: gpui::rgb(0x58_5b_70).into(),
                text: gpui::rgb(0xcd_d6_f4).into(),
                subtext: gpui::rgb(0xba_b2_c8).into(),
                muted: gpui::rgb(0x9c_af_c9).into(),
                faint: gpui::rgb(0x8a_90_b0).into(),
                dim: gpui::rgb(0x6c_70_86).into(),
                disabled: gpui::rgb(0x5a_5e_78).into(),
                accent: gpui::rgb(0xf3_8b_a8).into(),
                danger: gpui::rgb(0xf3_8b_8b).into(),
                warn: gpui::rgb(0xe0_af_68).into(),
                good: gpui::rgb(0x8f_c8_6a).into(),
                select: gpui::rgb(0x91_d1_d1).into(),
                scrim: hsla(0., 0., 0., 0.45),
                room_fill: hsla(0.63, 0.22, 0.20, 1.0),
                room_border: hsla(0.62, 0.18, 0.38, 1.0),
                party: hsla(0.33, 0.55, 0.60, 1.0),
            },
            PaletteKind::Gold => Palette {
                bg: gpui::rgb(0x1b1916).into(),
                surface: gpui::rgb(0x23_20_19).into(),
                surface_alt: gpui::rgb(0x2b_27_1f).into(),
                raised: gpui::rgb(0x36_30_24).into(),
                active: gpui::rgb(0x45_3c_2a).into(),
                border: gpui::rgb(0x3a_34_28).into(),
                border_strong: gpui::rgb(0x54_4a_36).into(),
                text: gpui::rgb(0xf1_e7_d0).into(),
                subtext: gpui::rgb(0xd6_c7_a4).into(),
                muted: gpui::rgb(0xb3_a5_83).into(),
                faint: gpui::rgb(0x93_86_6a).into(),
                dim: gpui::rgb(0x6e_64_50).into(),
                disabled: gpui::rgb(0x56_50_40).into(),
                accent: gpui::rgb(0xc9_a2_4b).into(),
                danger: gpui::rgb(0xc9_57_3f).into(),
                warn: gpui::rgb(0xd9_8d_41).into(),
                good: gpui::rgb(0x8f_ae_6a).into(),
                select: gpui::rgb(0xd8_b4_5a).into(),
                scrim: hsla(0., 0., 0., 0.5),
                room_fill: gpui::rgb(0x29_24_1b).into(),
                room_border: gpui::rgb(0x57_49_2e).into(),
                party: gpui::rgb(0x8f_ae_6a).into(),
            },
            PaletteKind::Light => Palette {
                bg: gpui::rgb(0xf4_ef_e3).into(),
                surface: gpui::rgb(0xea_e3_d2).into(),
                surface_alt: gpui::rgb(0xe1_d8_c2).into(),
                raised: gpui::rgb(0xd7_cb_ab).into(),
                active: gpui::rgb(0xca_bb_90).into(),
                border: gpui::rgb(0xd2_c7_ad).into(),
                border_strong: gpui::rgb(0xb4_a7_87).into(),
                text: gpui::rgb(0x2a_24_18).into(),
                subtext: gpui::rgb(0x49_41_30).into(),
                muted: gpui::rgb(0x6a_61_47).into(),
                faint: gpui::rgb(0x89_80_66).into(),
                dim: gpui::rgb(0xa2_99_80).into(),
                disabled: gpui::rgb(0xb4_ac_96).into(),
                accent: gpui::rgb(0x8a_6a_1f).into(),
                danger: gpui::rgb(0xa8_4a_2f).into(),
                warn: gpui::rgb(0x96_69_0f).into(),
                good: gpui::rgb(0x4f_7a_3a).into(),
                select: gpui::rgb(0x6b_54_26).into(),
                scrim: hsla(0., 0., 0., 0.3),
                room_fill: gpui::rgb(0xe5_dc_c7).into(),
                room_border: gpui::rgb(0xa8_98_78).into(),
                party: gpui::rgb(0x4f_7a_3a).into(),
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
pub fn danger() -> Hsla {
    token(|p| p.danger)
}
pub fn warn() -> Hsla {
    token(|p| p.warn)
}
pub fn good() -> Hsla {
    token(|p| p.good)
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
                p.danger,
                p.warn,
                p.good,
                p.select,
                p.scrim,
                p.room_fill,
                p.room_border,
                p.party,
            ] {
                assert!((0.0..=1.0).contains(&c.l) && (0.0..=1.0).contains(&c.a));
            }
        }
    }
}
