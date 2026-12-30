//! Shared chrome styling: text runs, surfaces, buttons, chips,
//! the mode/tray key maps, the cheat-sheet data, and the
//! faction-ring vocabulary.

use bevy::ui::{BackgroundColor, BorderColor};
use bevy::ui_widgets::{ActivateOnPress, Button};

use blackletter_table::state::Faction;
use blackletter_theme::Palette;

use crate::input::InputMode;
use crate::theme::UiFonts;

use super::*;

/// chrome, not a painted panel.
pub(super) fn surface(p: &Palette) -> (BackgroundColor, BorderColor) {
    (
        BackgroundColor(Color::srgba(
            f32::from(p.surface.0) / 255.0,
            f32::from(p.surface.1) / 255.0,
            f32::from(p.surface.2) / 255.0,
            0.85,
        )),
        BorderColor::all(col(p.border)),
    )
}

/// Opaque chrome surface (the top bar and inspector sit over the
/// map as solid docked panes, per the mockup's frame).
pub(super) fn solid(p: &Palette) -> (BackgroundColor, BorderColor) {
    (
        BackgroundColor(col(p.surface)),
        BorderColor::all(col(p.border)),
    )
}

/// Mono text at a size, in a palette color (0.20.1 UI text is
/// component triples, not a builder chain).
pub(super) fn mono(
    fonts: &UiFonts,
    text: impl Into<String>,
    size: f32,
    c: blackletter_theme::Rgb,
) -> (Text, TextFont, TextColor) {
    (
        Text::new(text.into()),
        TextFont {
            font: fonts.regular.clone().into(),
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(col(c)),
    )
}

/// Prose (Allo, the ecosystem body face — the GUI app's
/// `design::SANS`): titles, breadcrumbs, names. Technical surfaces
/// (numbers, coords, keycaps, telemetry, all-caps labels) stay
/// mono, matching `design::MONO`.
pub(super) fn prose(
    fonts: &UiFonts,
    text: impl Into<String>,
    size: f32,
    c: blackletter_theme::Rgb,
) -> (Text, TextFont, TextColor) {
    (
        Text::new(text.into()),
        TextFont {
            font: fonts.prose.clone().into(),
            font_size: FontSize::Px(size),
            weight: FontWeight(400),
            ..default()
        },
        TextColor(col(c)),
    )
}

/// Prose at medium weight (500): buttons, chips, rows — the GUI's
/// "meta/chips/keys 11px/500" tier.
pub(super) fn prose_medium(
    fonts: &UiFonts,
    text: impl Into<String>,
    size: f32,
    c: blackletter_theme::Rgb,
) -> (Text, TextFont, TextColor) {
    (
        Text::new(text.into()),
        TextFont {
            font: fonts.prose.clone().into(),
            font_size: FontSize::Px(size),
            weight: FontWeight::MEDIUM,
            ..default()
        },
        TextColor(col(c)),
    )
}

/// Bold variant.
pub(super) fn mono_bold(
    fonts: &UiFonts,
    text: impl Into<String>,
    size: f32,
    c: blackletter_theme::Rgb,
) -> (Text, TextFont, TextColor) {
    (
        Text::new(text.into()),
        TextFont {
            font: fonts.bold.clone().into(),
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(col(c)),
    )
}

#[must_use]
pub(super) fn chrome_button(p: &Palette, fonts: &UiFonts, label: &str) -> impl Bundle {
    (
        Node {
            height: Val::Px(22.0),
            padding: UiRect::axes(Val::Px(8.0), Val::Px(2.0)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Button,
        ActivateOnPress,
        BackgroundColor(col(p.surface_alt)),
        BorderColor::all(col(p.border_strong)),
        children![(
            Text::new(label.to_string()),
            TextFont {
                font: fonts.prose.clone().into(),
                font_size: FontSize::Px(11.0),
                weight: FontWeight::MEDIUM,
                ..default()
            },
            TextColor(col(p.text_dim)),
        )],
    )
}

/// A tray entry: `key description` in `text_dim`.
pub(super) fn key_chip(p: &Palette, fonts: &UiFonts, key: &str) -> impl Bundle {
    (
        Text::new(key.to_string()),
        TextFont {
            font: fonts.regular.clone().into(),
            font_size: FontSize::Px(12.0),
            ..default()
        },
        TextColor(col(p.text_dim)),
        TrayKeyChip,
    )
}

#[must_use]
pub(super) fn mode_label(mode: InputMode) -> &'static str {
    match mode {
        InputMode::Table => "TABLE",
        InputMode::Inspect => "INSPECT",
        InputMode::Draft => "DRAFT",
    }
}

/// The mode badge's color (mockup: NORMAL muted, INSERT good,
/// DRAFT editing): Table reads muted, Inspect is the "hands on
/// keyboard" state in `success`, Draft is authoring in `accent`.
#[must_use]
pub(super) fn mode_text(p: Palette, mode: InputMode) -> blackletter_theme::Rgb {
    match mode {
        InputMode::Table => p.text_dim,
        InputMode::Inspect => p.success,
        InputMode::Draft => p.accent,
    }
}

#[must_use]
/// The tray shows only the *contextual* actions (reviewer: 19 chips
/// was a wall). The full binding map lives behind `?` (the
/// cheat-sheet overlay).
pub(super) fn tray_keys(mode: InputMode) -> &'static [&'static str] {
    match mode {
        InputMode::Table => &[
            "click move",
            "n round",
            "r roll",
            "u undo \u{b7} S+u redo",
            "f fog",
            "b draft",
            "i panel",
            "? all keys",
        ],
        InputMode::Inspect => &["Tab table", "arrows pan", "wheel zoom", "? all keys"],
        // The brush keys live as clickable buttons (spawned by
        // sync_tray); the chips cover the rest.
        InputMode::Draft => &[
            "Esc table",
            "[ ] width",
            "Tab kind",
            "i pick",
            "u undo",
            "y redo",
            "? all keys",
        ],
    }
}

/// The player window's tray: only what the broadcast view actually
/// responds to. The player window is `PublicScreen` output — DM
/// hotkeys typed there do nothing (the input-owner gate drops them),
/// so chips promising those keys would lie. The window does respond
/// to pan/zoom (camera_input routes keys to the focused window's
/// view) and `c` (rejoin the DM's anchored view).
#[must_use]
pub(super) fn tray_keys_broadcast() -> &'static [&'static str] {
    &[
        "arrows pan \u{b7} wheel zoom",
        "c rejoin view",
        "read-only \u{b7} DM drives the table",
    ]
}

/// The full binding map for the `?` cheat sheet, grouped. Kept as
/// data so the overlay and any later help surface stay in sync.
#[must_use]
pub fn cheat_sheet() -> &'static [(&'static str, &'static [&'static str])] {
    &[
        (
            "TABLE",
            &[
                "Tab inspect mode",
                "click select \u{b7} click cell move",
                "esc close brush \u{b7} finder \u{b7} selection",
                "z zone brush \u{b7} z w/ token distance finder",
                "wheel size zone \u{b7} [ ] snap SRD size",
                "q end zone \u{b7} p ping",
                "click zone badge select \u{b7} del or \u{d7} remove",
                "drag badge onto a token tether (concentration)",
                "n next round",
                "r roll d20",
                "m view-as preview \u{b7} h set decoy",
                "u undo \u{b7} shift+u redo",
                "f toggle fog \u{b7} v toggle sight",
                "c focus \u{b7} g grade \u{b7} t theme",
                "i inspector panel",
                "b draft mode",
            ],
        ),
        (
            "MOVEMENT",
            &[
                "WASD / arrows pan",
                "wheel zoom",
                "drag path preview \u{b7} release commits",
            ],
        ),
        (
            "DRAFT",
            &[
                "a room \u{b7} s corridor \u{b7} p polygon",
                "d door \u{b7} z zone \u{b7} e elevate",
                "[ ] brush width",
                "Tab cycle kind \u{b7} i pick",
                "Alt-drag subtract",
                "u undo \u{b7} y redo",
            ],
        ),
        (
            "INSPECT",
            &["Tab back to table", "arrows pan \u{b7} wheel zoom"],
        ),
    ]
}

#[must_use]
pub fn faction_ring(p: &Palette, f: Faction) -> blackletter_theme::Rgb {
    match f {
        Faction::Party => p.party,
        Faction::Hostile => p.danger,
        Faction::Neutral => p.text_dim,
    }
}

/// Character-level truncation with an ellipsis (the new Allo
/// carries U+2026; the old subset did not). Rail labels get a hard
/// character budget — Bevy UI has no text-overflow ellipsis, and a
/// measured fit would need a glyph atlas query per rebuild.
#[must_use]
pub(super) fn truncate_prose(
    fonts: &UiFonts,
    label: String,
    max_chars: usize,
    c: blackletter_theme::Rgb,
) -> (Text, TextFont, TextColor) {
    let text = if label.chars().count() > max_chars {
        let cut: String = label.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}\u{2026}")
    } else {
        label
    };
    prose(fonts, text, 10.0, c)
}
