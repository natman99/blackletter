//! The chrome build: window frame, top bar, rails, tray, and the
//! inspector drawer (per window; the player window gets the
//! spoiler-free variant).

use bevy::ui::UiTargetCamera;
use bevy::ui::widget::ImageNode;

use blackletter_theme::Palette;

use crate::input::InputMode;
use crate::theme::{ActiveTheme, UiFonts};

use super::style::*;
use super::*;

/// only while its camera exists).
pub fn spawn_chrome(
    mut commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    assets: Res<AssetServer>,
    inspector: Res<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
) {
    spawn_chrome_for(
        &mut commands,
        cams.dm,
        &theme,
        &fonts,
        &assets,
        &inspector,
        &log_open,
        true,
    );
    if let Some(p) = cams.player {
        spawn_chrome_for(
            &mut commands,
            p,
            &theme,
            &fonts,
            &assets,
            &InspectorOpen(false),
            &crate::log::LogOpen(false),
            false,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_chrome_for(
    commands: &mut Commands,
    cam: Entity,
    theme: &ActiveTheme,
    fonts: &UiFonts,
    assets: &AssetServer,
    inspector: &InspectorOpen,
    log_open: &crate::log::LogOpen,
    is_dm: bool,
) {
    let p = &theme.palette;

    // Every piece is pinned to a window edge (absolute), NOT flex-
    // laid-out in a column: a flex column gives the rails' fixed
    // cells shrink priority over the tray, so short windows push the
    // tray off-screen. Here the rails get their size from the window
    // (insets) and clip overflow; cells never shrink.

    // ---- top bar (DM cockpit only: the player window's frame is
    // rails + tray, its scene title is the DM's authoring state) ----
    if is_dm {
        let top_bar = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::ZERO,
                    right: Val::ZERO,
                    top: Val::ZERO,
                    height: Val::Px(TOP_BAR_PX),
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(10.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                    border: UiRect::bottom(Val::Px(1.0)),
                    ..default()
                },
                solid(p),
                children![
                    // The D20 nib mark, tinted `accent` (the ImageNode
                    // tint multiplies the black glyph's alpha mask).
                    (
                        Node {
                            width: Val::Px(26.0),
                            height: Val::Px(26.0),
                            flex_shrink: 0.0,
                            ..default()
                        },
                        ImageNode {
                            image: assets.load("icons/d20.png"),
                            color: col(p.accent),
                            ..default()
                        },
                    ),
                    (
                        Node {
                            display: Display::Flex,
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(2.0),
                            flex_grow: 1.0,
                            ..default()
                        },
                        children![
                            prose_medium(fonts, "BLACKLETTER TABLE", 14.0, p.text),
                            prose(
                                fonts,
                                "local session \u{b7} tactical sketch",
                                11.0,
                                p.text_faint
                            ),
                        ],
                    ),
                ],
            ))
            .id();
        // Utility controls, right-aligned in the bar.
        let controls = commands
            .spawn((
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(6.0),
                    flex_shrink: 0.0,
                    ..default()
                },
                children![
                    (chrome_button(p, fonts, "view"),),
                    (chrome_button(p, fonts, "layers"),),
                    (chrome_button(p, fonts, "lock"),),
                    (
                        chrome_button(p, fonts, if inspector.0 { "panel x" } else { "panel" }),
                        PanelToggle,
                    ),
                ],
            ))
            .id();
        commands.entity(top_bar).add_child(controls);
    }

    // ---- coordinate rails (re-anchored inside the new frame) ----
    // Top coord rail: below the top bar, right of the coord column.
    let lead_x = if is_dm {
        INIT_RAIL_PX + LEFT_RAIL_PX
    } else {
        LEFT_RAIL_PX
    };
    let top = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(if is_dm { INIT_RAIL_PX } else { 0.0 }),
                // The top rail stops at the inspector drawer (the
                // drawer owns the right band; a rail running under
                // it draws its numbers through the header).
                right: if is_dm && inspector.0 {
                    Val::Px(INSPECTOR_PX)
                } else {
                    Val::ZERO
                },
                top: Val::Px(if is_dm { TOP_BAR_PX } else { 0.0 }),
                height: Val::Px(RAIL_PX),
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                overflow: Overflow::clip(),
                border: UiRect::bottom(Val::Px(1.0)),
                ..default()
            },
            surface(p),
            RailBar {
                cam,
                axis: Axis::X,
                lead_px: lead_x,
                trail_px: if is_dm && inspector.0 {
                    INSPECTOR_PX
                } else {
                    0.0
                },
            },
            children![((
                Node {
                    width: Val::Px(LEFT_RAIL_PX),
                    height: Val::Px(RAIL_PX),
                    flex_shrink: 0.0,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::right(Val::Px(1.0)),
                    ..default()
                },
                surface(p),
                children![(
                    Text::new("\u{2500}\u{2502}"), // ─│: the ledger corner (box-drawing lives in the mono face; U+25A3 is in neither vendored font)
                    TextFont {
                        font: fonts.regular.clone().into(),
                        font_size: FontSize::Px(11.0),
                        ..default()
                    },
                    TextColor(col(p.text_faint)),
                )],
            ),)],
        ))
        .id();

    // Left coord rail: right of the initiative rail, between the
    // top coord rail and the tray; cells generated by `sync_rails`.
    let lead_y = if is_dm { TOP_BAR_PX + RAIL_PX } else { RAIL_PX };
    let left = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(if is_dm { INIT_RAIL_PX } else { 0.0 }),
                top: Val::Px(lead_y),
                bottom: Val::Px(TRAY_PX),
                width: Val::Px(LEFT_RAIL_PX),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                border: UiRect::right(Val::Px(1.0)),
                ..default()
            },
            surface(p),
            RailBar {
                cam,
                axis: Axis::Y,
                lead_px: lead_y,
                trail_px: 0.0,
            },
        ))
        .id();

    // ---- initiative rail (DM cockpit only: turn order is the
    // DM's staged roster; players see the active token's ring on
    // the map, not the roster) ----
    if is_dm {
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::ZERO,
                top: Val::Px(TOP_BAR_PX),
                bottom: Val::Px(TRAY_PX),
                width: Val::Px(INIT_RAIL_PX),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip_y(),
                border: UiRect::right(Val::Px(1.0)),
                ..default()
            },
            solid(p),
            InitRail,
            children![
                (
                    Node {
                        height: Val::Px(22.0),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    children![(
                        Text::new("\u{21c4}"), // turn-order sort mark
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(12.0),
                            ..default()
                        },
                        TextColor(col(p.text_faint)),
                    )],
                ),
                // Two stacked sections (the sidebar split): the
                // creature rows live in the first, the live zones
                // in the second. Structural order beats append
                // order — a roster rebuild re-adds creature rows
                // into the creature section, never below the
                // effects rows.
                (
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        flex_grow: 1.0,
                        flex_shrink: 1.0,
                        min_height: Val::Px(0.0),
                        overflow: Overflow::clip_y(),
                        ..default()
                    },
                    CreatureSection,
                ),
                (
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        flex_grow: 0.4,
                        flex_shrink: 1.0,
                        min_height: Val::Px(0.0),
                        overflow: Overflow::clip_y(),
                        border: UiRect::top(Val::Px(1.0)),
                        ..default()
                    },
                    surface(p),
                    EffectsSection,
                    children![((
                        Node {
                            height: Val::Px(18.0),
                            flex_shrink: 0.0,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        children![(
                            Text::new("FX"),
                            TextFont {
                                font: fonts.bold.clone().into(),
                                font_size: FontSize::Px(9.0),
                                ..default()
                            },
                            TextColor(col(p.text_faint)),
                        )],
                    ),)],
                ),
            ],
        ));
    }

    // ---- Room Inspector drawer (DM only; toggled by the panel
    // button / `i`) ----
    if is_dm && inspector.0 {
        let bottom = if log_open.0 {
            TRAY_PX + crate::log::LOG_DOCK_PX + 1.0
        } else {
            TRAY_PX
        };
        spawn_inspector(commands, p, fonts, bottom);
    }

    // ---- tray ----
    // Tray key container first: chips land in it, not the bar.
    let keys_box = commands
        .spawn((
            Node {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(14.0),
                ..default()
            },
            TrayKeys { dm: is_dm },
        ))
        .id();
    // The player-window button rides the DM tray only (the player
    // window has no chrome button of its own).
    let pw_button = if is_dm {
        Some(commands.spawn(crate::player_window::tray_button(p)).id())
    } else {
        None
    };

    // Bottom tray: pinned to the bottom edge — always visible at
    // any window height.
    let tray = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::ZERO,
                right: Val::ZERO,
                bottom: Val::ZERO,
                height: Val::Px(TRAY_PX),
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                padding: UiRect::horizontal(Val::Px(8.0)),
                column_gap: Val::Px(14.0),
                overflow: Overflow::clip(),
                border: UiRect::top(Val::Px(1.0)),
                ..default()
            },
            surface(p),
            children![(
                Text::new(mode_label(InputMode::Table)),
                TextFont {
                    font: fonts.bold.clone().into(),
                    font_size: FontSize::Px(12.0),
                    ..default()
                },
                TextColor(col(mode_text(*p, InputMode::Table))),
                ModeLabel,
            )],
        ))
        .id();
    commands.entity(tray).add_child(keys_box);
    // The player-window button rides the DM tray only.
    if let Some(b) = pw_button {
        commands.entity(tray).add_child(b);
    }

    // The UI root spans the window; children are absolute so they
    // take their size from the window, not from each other.
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::ZERO,
                right: Val::ZERO,
                top: Val::ZERO,
                bottom: Val::ZERO,
                ..default()
            },
            UiTargetCamera(cam),
            ChromeRoot,
            // Chrome must never eat pointer events meant for the
            // table — buttons opt back in with Pickable::AUTO.
            bevy::picking::Pickable::IGNORE,
        ))
        .id();
    commands.entity(root).add_child(top);
    commands.entity(root).add_child(left);
    commands.entity(root).add_child(tray);

    // Tray key chips for the initial mode (inside the container).
    // The broadcast tray advertises only what it responds to.
    let initial = if is_dm {
        tray_keys(InputMode::Table)
    } else {
        tray_keys_broadcast()
    };
    for key in initial {
        let chip = commands.spawn(key_chip(p, fonts, key)).id();
        commands.entity(keys_box).add_child(chip);
    }
}

/// sync can rewrite them without rebuilding the panel).
pub(super) fn spawn_inspector(
    commands: &mut Commands,
    p: &Palette,
    fonts: &UiFonts,
    bottom: f32,
) -> Entity {
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                right: Val::ZERO,
                top: Val::Px(TOP_BAR_PX),
                bottom: Val::Px(bottom),
                width: Val::Px(INSPECTOR_PX),
                display: Display::Flex,
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip_y(),
                border: UiRect::left(Val::Px(1.0)),
                ..default()
            },
            solid(p),
            InspectorPanel,
            children![
                // Header
                ((
                    Node {
                        height: Val::Px(30.0),
                        display: Display::Flex,
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        justify_content: JustifyContent::SpaceBetween,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                        border: UiRect::bottom(Val::Px(1.0)),
                        ..default()
                    },
                    children![
                        mono_bold(fonts, "ROOM INSPECTOR", 12.0, p.text),
                        mono(fonts, "\u{00d7}", 12.0, p.text_faint),
                    ],
                ),),
                // Telemetry rows (rewritten by sync_inspector).
                ((
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                        row_gap: Val::Px(6.0),
                        ..default()
                    },
                    // Hierarchy (reviewer): a dim uppercase label
                    // column + a brighter value column per row, so
                    // the panel reads as a table, not a wall of
                    // equal-weight text. The value node carries the
                    // InspectorLine tag (sync_inspector rewrites it).
                    children![
                        inspector_row(fonts, p, "EXTENT", "extent"),
                        inspector_row(fonts, p, "TERRAIN", "terrain"),
                        inspector_row(fonts, p, "FOG", "fog"),
                        inspector_row(fonts, p, "SCENE", "scene"),
                    ],
                ),),
                // Token census header + rows.
                ((
                    Node {
                        display: Display::Flex,
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                        row_gap: Val::Px(6.0),
                        border: UiRect::top(Val::Px(1.0)),
                        ..default()
                    },
                    children![
                        mono_bold(fonts, "ENCOUNTER", 11.0, p.text_faint),
                        inspector_row(fonts, p, "CENSUS", "census"),
                        inspector_row(fonts, p, "SELECTED", "selected"),
                        inspector_row(fonts, p, "HP", "hp"),
                        inspector_row(fonts, p, "LAST ROLL", "roll"),
                    ],
                ),),
            ],
        ))
        .id()
}

/// One inspector row: a dim uppercase mono label (the design
/// language's 11px/600-caps header tier) beside a brighter value.
/// The value node carries the `InspectorLine` tag; sync_inspector
/// rewrites only the value.
pub(super) fn inspector_row(
    fonts: &UiFonts,
    p: &Palette,
    label: &'static str,
    key: &'static str,
) -> impl Bundle {
    (
        Node {
            display: Display::Flex,
            flex_direction: FlexDirection::Row,
            column_gap: Val::Px(8.0),
            ..default()
        },
        children![
            (
                Text::new(label),
                TextFont {
                    font: fonts.bold.clone().into(),
                    font_size: FontSize::Px(10.0),
                    ..default()
                },
                TextColor(col(p.text_faint)),
            ),
            (
                Text::new("-"),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(11.0),
                    ..default()
                },
                TextColor(col(p.text)),
                InspectorLine(key),
            ),
        ],
    )
}

#[derive(Component)]
pub struct InspectorLine(pub &'static str);
