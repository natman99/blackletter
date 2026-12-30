//! The `?` cheat sheet: state, key, and the overlay.

use bevy::ui::{BackgroundColor, UiTargetCamera};

use crate::theme::{ActiveTheme, UiFonts};

use super::style::*;
use super::*;

/// The `?` cheat-sheet overlay (reviewer: the tray keeps only
/// contextual actions; the full map lives behind one key).
#[derive(Resource, Default)]
pub struct CheatSheet(pub bool);

/// `?` (Shift+/) toggles the overlay; Escape closes it. The
/// overlay owns Escape with top priority: while it is open the key
/// is consumed here (reset), and every other Escape handler gates
/// on `!CheatSheet` — otherwise Draft mode's Escape (back to Table)
/// fires first and the help stays up.
pub fn cheat_key(
    // One ButtonInput param (not keys + modifiers): ResMut and Res
    // of the same resource in one signature is a B0002 runtime
    // panic. Shift state reads from the same input map.
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut open: ResMut<CheatSheet>,
) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if keys.just_pressed(KeyCode::Slash) && shift {
        open.0 = !open.0;
    }
    if open.0 && keys.just_pressed(KeyCode::Escape) {
        open.0 = false;
        // Consume: the other Escape handlers gate on cheat.0, but
        // they may run after this one clears it — resetting the key
        // keeps a single press from closing the help AND exiting
        // Draft/deselecting in the same frame.
        keys.reset(KeyCode::Escape);
    }
}

#[derive(Component)]
pub struct CheatOverlay;

/// Centered modal: grouped key map, mono, bordered. Rebuilt only
/// on open (static content).
pub fn cheat_overlay(
    open: Res<CheatSheet>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    cams: Res<TableCameras>,
    mut last: Local<bool>,
    mut commands: Commands,
    overlays: Query<Entity, With<CheatOverlay>>,
) {
    if *last == open.0 {
        return;
    }
    *last = open.0;
    for e in overlays.iter() {
        commands.entity(e).despawn();
    }
    if !open.0 {
        return;
    }
    let p = &theme.palette;
    // Full-window scrim; the panel centers inside it.
    let scrim = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: Val::Px(0.0),
                bottom: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.bg).with_alpha(0.55)),
            UiTargetCamera(cams.dm),
            CheatOverlay,
        ))
        .id();
    let panel = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(12.0),
                padding: UiRect::all(Val::Px(16.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            surface(p),
            ChildOf(scrim),
        ))
        .id();
    let groups = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(24.0),
                align_items: AlignItems::FlexStart,
                ..default()
            },
            ChildOf(panel),
        ))
        .id();
    for (group, rows) in cheat_sheet() {
        let col = commands
            .spawn((
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    ..default()
                },
                ChildOf(groups),
            ))
            .id();
        commands
            .entity(col)
            .with_child(mono_bold(&fonts, *group, 11.0, p.accent));
        for r in rows.iter() {
            commands
                .entity(col)
                .with_child(mono(&fonts, *r, 11.0, p.text));
        }
    }
    commands.entity(panel).with_child((
        Node { ..default() },
        mono(&fonts, "\u{2014} ? or Esc to close", 10.0, p.text_faint),
    ));
}
