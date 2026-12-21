//! Cockpit chrome (plan §3.7, v2 fold): the drafting-table frame —
//! pinned coordinate rails (A–Z letters, 01–20 numbers) and the
//! bottom hotkey tray that shows only the active mode's keys. Zero
//! gutters, 1px `border` rules, `text_faint` glyphs, all colors from
//! `ActiveTheme` (the first UI consumer of the theme crate).
//!
//! Both windows get their own chrome: each UI root carries
//! `UiTargetCamera` for its window's camera (0.20: UI renders to the
//! camera, not the window). Rebuilt wholesale on theme change —
//! cheap, and only on a keypress.
//!
//! Spawning uses the 0.20 `children![...]` idiom. (BSN `bsn!` scenes
//! are static authoring templates; this UI is generated in loops from
//! the runtime palette, so the dynamic spawners are the right tool.)

use bevy::prelude::*;
use bevy::ui::{BackgroundColor, BorderColor, UiTargetCamera};

use blackletter_theme::Palette;

use crate::input::InputMode;
use crate::theme::ActiveTheme;

/// Rail thickness in logical px (plan: hairline frame, not a panel).
pub const RAIL_PX: f32 = 22.0;
/// Tray height in logical px.
pub const TRAY_PX: f32 = 30.0;

/// Marks a window's UI root (rebuilt on theme change).
#[derive(Component)]
pub struct ChromeRoot;

/// Marks the tray's key-list container (rebuilt on mode change).
#[derive(Component)]
pub struct TrayKeys;

/// Marks the tray's mode label (rewritten on mode change).
#[derive(Component)]
pub struct ModeLabel;

/// Marks tray key chips (despawned on mode change).
#[derive(Component)]
pub struct TrayKeyChip;

/// The table cameras, so chrome (and friends) can target each window.
#[derive(Resource, Debug, Clone, Copy)]
pub struct TableCameras {
    pub dm: Entity,
    pub player: Entity,
}

/// sRGB helper: theme token -> bevy color.
#[must_use]
fn col(c: blackletter_theme::Rgb) -> Color {
    Color::srgb(f32::from(c.0) / 255.0, f32::from(c.1) / 255.0, f32::from(c.2) / 255.0)
}

/// Build chrome for both windows.
pub fn spawn_chrome(mut commands: Commands, cams: Res<TableCameras>, theme: Res<ActiveTheme>) {
    spawn_chrome_for(&mut commands, cams.dm, &theme);
    spawn_chrome_for(&mut commands, cams.player, &theme);
}

/// Surface + hairline border for a chrome node. Rails are an
/// overlay on the table: mostly transparent so the frame reads as
/// chrome, not a painted panel.
fn surface(p: &Palette) -> (BackgroundColor, BorderColor) {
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

/// A rail cell: fixed box with a centered faint coordinate glyph.
fn rail_cell(p: &Palette, label: String) -> impl Bundle {
    (
        Node {
            width: Val::Px(RAIL_PX * 1.6),
            height: Val::Px(RAIL_PX),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        surface(p),
        children![(
            Text::new(label),
            TextFont { font_size: FontSize::Px(11.0), ..default() },
            TextColor(col(p.text_faint)),
        )],
    )
}

fn spawn_chrome_for(commands: &mut Commands, cam: Entity, theme: &ActiveTheme) {
    let p = &theme.palette;

    // Top rail: corner box + 01..20 column headers.
    let top = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                height: Val::Px(RAIL_PX),
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            },
            surface(p),
            children![(
                (
                    Node {
                        width: Val::Px(RAIL_PX),
                        height: Val::Px(RAIL_PX),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::right(Val::Px(1.0)),
                        ..default()
                    },
                    surface(p),
                    children![(
                        Text::new("\u{25a3}"), // half block: the ledger mark
                        TextFont { font_size: FontSize::Px(11.0), ..default() },
                        TextColor(col(p.text_faint)),
                    )],
                ),
            )],
        ))
        .id();

    // Left rail: a..z row headers.
    let left = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                width: Val::Px(RAIL_PX),
                border: UiRect::right(Val::Px(1.0)),
                ..default()
            },
            surface(p),
        ))
        .id();

    // Middle row: the left rail hangs inside it; the rest is a
    // transparent spacer over the table.
    let middle = commands
        .spawn(Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            flex_grow: 1.0,
            ..default()
        })
        .id();

    // Tray key container first: chips land in it, not the bar.
    let keys_box = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(14.0),
                ..default()
            },
            TrayKeys,
        ))
        .id();

    // Bottom tray: mode label + the active mode's keys.
    let tray = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                height: Val::Px(TRAY_PX),
                padding: UiRect::horizontal(Val::Px(8.0)),
                column_gap: Val::Px(14.0),
                border: UiRect::top(Val::Px(1.0)),
                ..default()
            },
            surface(p),
            children![(
                Text::new(mode_label(InputMode::Table)),
                TextFont { font_size: FontSize::Px(12.0), ..default() },
                TextColor(col(p.accent)),
                ModeLabel,
            )],
        ))
        .id();
    commands.entity(tray).add_child(keys_box);

    // The UI root ties the column together, targeted at this
    // window's camera.
    let root = commands
        .spawn((
            Node {
                // Full-window column: top rail, middle row, bottom tray.
                position_type: PositionType::Absolute,
                left: Val::ZERO,
                right: Val::ZERO,
                top: Val::ZERO,
                bottom: Val::ZERO,
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                ..default()
            },
            UiTargetCamera(cam),
            ChromeRoot,
            // Chrome must never eat pointer events meant for the table.
            bevy::picking::Pickable::IGNORE,
        ))
        .id();
    // The UI root ties the column together.
    commands.entity(root).add_child(top);
    commands.entity(root).add_child(middle);
    commands.entity(root).add_child(tray);
    // The left rail belongs to the middle row.
    commands.entity(middle).add_child(left);

    // Fill the rails: 20 column headers, 26 row headers.
    for i in 1..=20 {
        let cell = commands.spawn(rail_cell(p, format!("{i:02}"))).id();
        commands.entity(top).add_child(cell);
    }
    for b in b'a'..=b'z' {
        let cell = commands.spawn(rail_cell(p, (b as char).to_string())).id();
        commands.entity(left).add_child(cell);
    }
    // Tray key chips for the initial mode (inside the container).
    for key in tray_keys(InputMode::Table) {
        let chip = commands.spawn(key_chip(p, key)).id();
        commands.entity(keys_box).add_child(chip);
    }
    let _ = root;
}

/// A tray entry: `key description` in `text_dim`.
fn key_chip(p: &Palette, key: &str) -> impl Bundle {
    (
        Text::new(key.to_string()),
        TextFont { font_size: FontSize::Px(12.0), ..default() },
        TextColor(col(p.text_dim)),
        TrayKeyChip,
    )
}

#[must_use]
fn mode_label(mode: InputMode) -> &'static str {
    match mode {
        InputMode::Table => "TABLE",
        InputMode::Inspect => "INSPECT",
    }
}

#[must_use]
fn tray_keys(mode: InputMode) -> &'static [&'static str] {
    match mode {
        InputMode::Table => &[
            "Tab inspect",
            "click move",
            "f fog",
            "x ping",
            "u undo",
            "c pull",
            "g grade",
            "t theme",
        ],
        InputMode::Inspect => &["Tab table", "arrows pan", "wheel zoom"],
    }
}

/// Rebuild the tray when the modal mode changes (the tray renders
/// only the active mode's keys — plan §3.7). One container per
/// window.
pub fn sync_tray(
    mode: Res<InputMode>,
    mut last: Local<InputMode>,
    theme: Res<ActiveTheme>,
    mut commands: Commands,
    keys_roots: Query<Entity, With<TrayKeys>>,
    mut labels: Query<&mut Text, With<ModeLabel>>,
) {
    if *mode == *last {
        return;
    }
    *last = *mode;
    let p = &theme.palette;
    for mut text in labels.iter_mut() {
        *text = Text::new(mode_label(*mode));
    }
    commands.despawn_all::<With<TrayKeyChip>>();
    for root in keys_roots.iter() {
        for key in tray_keys(*mode) {
            let chip = commands.spawn(key_chip(p, key)).id();
            commands.entity(root).add_child(chip);
        }
    }
}

/// Rebuild all chrome when the theme changes (`t`): rails, tray, and
/// labels re-read the palette. Cameras may be gone if a window was
/// closed — skip those. (`despawn` is recursive for hierarchies in
/// 0.20.)
pub fn retheme_chrome(
    mut changed: ResMut<crate::theme::ThemeChanged>,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    mut commands: Commands,
    roots: Query<Entity, With<ChromeRoot>>,
    live: Query<(), With<Camera>>,
) {
    if !changed.0 {
        return;
    }
    changed.0 = false;
    for e in roots.iter() {
        commands.entity(e).despawn();
    }
    for cam in [cams.dm, cams.player] {
        if live.get(cam).is_ok() {
            spawn_chrome_for(&mut commands, cam, &theme);
        }
    }
}
