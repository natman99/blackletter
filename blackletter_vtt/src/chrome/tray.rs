//! The bottom hotkey tray: mode-dependent key chips and the
//! draft brush buttons.

use bevy::ui::{BackgroundColor, BorderColor};
use bevy::ui_widgets::{Activate, ActivateOnPress, Button};

use blackletter_theme::Palette;

use crate::input::InputMode;
use crate::theme::{ActiveTheme, UiFonts};

use super::style::*;
use super::*;

/// window.
pub fn sync_tray(
    mode: Res<InputMode>,
    mut last: Local<InputMode>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    draft: Option<Res<crate::draft::DraftState>>,
    mut commands: Commands,
    keys_roots: Query<(Entity, &TrayKeys)>,
    mut labels: Query<(&mut Text, &mut TextColor), With<ModeLabel>>,
) {
    if *mode == *last {
        return;
    }
    *last = *mode;
    let p = &theme.palette;
    for (mut text, mut color) in labels.iter_mut() {
        *text = Text::new(mode_label(*mode));
        *color = TextColor(col(mode_text(*p, *mode)));
    }
    commands.despawn_all::<With<TrayKeyChip>>();
    commands.despawn_all::<With<BrushButton>>();
    // Draft mode gets clickable brush buttons (the keycap chips
    // stay as the keyboard hint; the buttons are the mouse path).
    if *mode == InputMode::Draft {
        if let Some(draft) = draft {
            for b in [
                crate::draft::Brush::Room,
                crate::draft::Brush::Corridor,
                crate::draft::Brush::Polygon,
                crate::draft::Brush::Door,
                crate::draft::Brush::Zone,
                crate::draft::Brush::Elevate,
            ] {
                let active = draft.brush == b;
                // Brush buttons ride the DM tray only: Draft is the
                // DM's authoring mode, and a button in the broadcast
                // view would be a dead control (its click would also
                // mutate shared draft state from a read-only window).
                for (root, keys) in keys_roots.iter() {
                    if !keys.dm {
                        continue;
                    }
                    let chip = commands.spawn(brush_button(p, &fonts, b, active)).id();
                    commands.entity(root).add_child(chip);
                }
            }
        }
    }
    for (root, keys) in keys_roots.iter() {
        // The DM tray advertises the cockpit hotkeys; the broadcast
        // tray only what that window actually responds to.
        let set = if keys.dm {
            tray_keys(*mode)
        } else {
            tray_keys_broadcast()
        };
        for key in set {
            let chip = commands.spawn(key_chip(p, &fonts, key)).id();
            commands.entity(root).add_child(chip);
        }
    }
}

/// Marker: a Draft-mode brush button in the tray.
#[derive(Component)]
pub struct BrushButton(pub crate::draft::Brush);

/// A tray brush button: chrome styling, active brush highlighted
/// in accent (rubrication: gold = the live editing tool).
fn brush_button(p: &Palette, fonts: &UiFonts, b: crate::draft::Brush, active: bool) -> impl Bundle {
    use crate::draft::Brush;
    let label = match b {
        Brush::Room => "r room",
        Brush::Corridor => "c corridor",
        Brush::Polygon => "p polygon",
        Brush::Door => "d portal",
        Brush::Zone => "z zone",
        Brush::Elevate => "e elevate",
    };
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
        BrushButton(b),
        BackgroundColor(col(if active { p.accent } else { p.surface_alt })),
        BorderColor::all(col(if active { p.accent } else { p.border_strong })),
        children![(
            Text::new(label.to_string()),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(11.0),
                ..default()
            },
            TextColor(col(if active { p.bg } else { p.text_dim })),
        )],
    )
}

/// A tray brush button click selects that brush (the mouse path to
/// the same state the r/c/p/d/z keys drive).
pub fn on_brush_button(
    ev: On<Activate>,
    buttons: Query<&BrushButton>,
    mut draft: ResMut<crate::draft::DraftState>,
    mut changed: ResMut<crate::draft::DraftChanged>,
    theme: Res<ActiveTheme>,
    mut styled: Query<(
        &Children,
        &mut BackgroundColor,
        &mut BorderColor,
        &BrushButton,
    )>,
    mut texts: Query<&mut TextColor>,
) {
    let Ok(bb) = buttons.get(ev.entity) else {
        return; // some other widget's Activate
    };
    if draft.brush == bb.0 {
        return;
    }
    draft.brush = bb.0;
    draft.poly.clear();
    draft.pick_note = None;
    changed.0 = true;
    // Re-tint every brush button (bg/border + its label text) for
    // the new active brush.
    let p = &theme.palette;
    for (children, mut bg, mut border, btn) in styled.iter_mut() {
        let active = btn.0 == draft.brush;
        *bg = BackgroundColor(col(if active { p.accent } else { p.surface_alt }));
        *border = BorderColor::all(col(if active { p.accent } else { p.border_strong }));
        for child in children.iter() {
            if let Ok(mut c) = texts.get_mut(child) {
                *c = TextColor(col(if active { p.bg } else { p.text_dim }));
            }
        }
    }
}
