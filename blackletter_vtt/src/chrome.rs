//! Cockpit chrome (plan §3.7, v2 fold): the drafting-table frame —
//! a top bar (mark, scene title, breadcrumb, utility controls), a
//! left initiative rail fed by the token mirror, a right Room
//! Inspector drawer over real table data, camera-tracked coordinate
//! rails, and the bottom hotkey tray that shows only the active
//! mode's keys. Zero gutters, 1px `border` rules, `text_faint`
//! glyphs, tabular JetBrains Mono, all colors from `ActiveTheme`.
//!
//! Docking rule (mockup guardrail #1): docked chrome is flush to
//! the window edges with 1px `border` hairline dividers — no
//! gutters, no drop shadows, no rounded cards. Only pills/modals
//! float.
//!
//! The rails are *live*: each one reads its own camera's transform,
//! projection scale, and window size, so the labels scroll with the
//! camera and one cell pitch equals one grid cell on screen
//! (`CELL_PX / zoom`, bevy ortho semantics). Both windows therefore
//! evaluate their own rails — the DM panning the cockpit does not
//! relabel the players' rails (each camera is queried separately,
//! and the views are independent: `DmCamera` is the DM's private
//! viewport, `TableCamera` the broadcast view the players see,
//! moved only by the `c` pull).
//!
//! Labels are the true grid coordinates (signed integers on both
//! axes) rather than the plan's illustrative A/B/C: the tactical
//! grid runs negative for the sketch field and 0..n for imported
//! maps, and a called-out "12, 7" has to mean one thing.
//!
//! The initiative rail and inspector are *mirrors*, not owners:
//! they render what the token mirror and `TableMap`/`FogState`
//! already hold (mockup guardrail #4 — the mockup's garbled stats
//! are layout placeholders; every number here is computed from
//! real table state). There is no initiative field in the protocol
//! yet, so the rail shows the staged encounter order (position in
//! the rail = staged order), not invented initiative rolls.

use std::collections::HashMap;

use bevy::camera::RenderTarget;
use bevy::prelude::*;
use bevy::ui::widget::ImageNode;
use bevy::ui::{BackgroundColor, BorderColor, BorderRadius, CornerRadius, UiTargetCamera};
use bevy::ui_widgets::{Activate, ActivateOnPress, Button};
use bevy::window::PrimaryWindow;

use blackletter_table::state::Faction;
use blackletter_theme::Palette;

use crate::input::InputMode;
use crate::mirror::{CELL_PX, TokenView};
use crate::theme::{ActiveTheme, UiFonts};

/// Owns the chrome resources (drawer state, cheat sheet) and the
/// chrome observers (panel toggle, init rows, brush buttons). The
/// chrome itself spawns once the camera and fonts exist.
pub struct ChromePlugin;

impl Plugin for ChromePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InspectorOpen>()
            .init_resource::<CheatSheet>()
            .add_systems(Startup, spawn_chrome.in_set(crate::app::Boot::Chrome))
            .add_observer(on_panel_toggle)
            .add_observer(on_init_row_activate)
            .add_observer(on_brush_button);
    }
}

/// Coordinate-rail thickness in logical px (plan: hairline frame,
/// not a panel).
pub const RAIL_PX: f32 = 22.0;
/// Coordinate rail width (numbers column).
pub const LEFT_RAIL_PX: f32 = 34.0;
/// Initiative rail width (leftmost column).
pub const INIT_RAIL_PX: f32 = 72.0;
/// Top bar height in logical px.
pub const TOP_BAR_PX: f32 = 44.0;
/// Tray height in logical px.
pub const TRAY_PX: f32 = 30.0;
/// Room Inspector drawer width in logical px.
pub const INSPECTOR_PX: f32 = 280.0;
/// Below this pitch (logical px), labels thin out so glyphs never
/// overlap at far zoom.
const MIN_LABEL_PITCH: f32 = 20.0;
/// Pathological-zoom guard for the cell pool.
const MAX_CELLS: usize = 240;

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

/// Which axis a rail labels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    X,
    Y,
}

/// A rail bar, bound to the camera whose viewport it tracks.
/// `lead_px` is the rail's inset from the window edge along its
/// axis (the initiative rail and top bar occupy the outer bands).
#[derive(Component)]
pub struct RailBar {
    pub cam: Entity,
    pub axis: Axis,
    pub lead_px: f32,
    /// Trailing inset (the top rail stops short of the inspector
    /// drawer; the plan's rail length subtracts it).
    pub trail_px: f32,
}

/// Marks a generated rail cell (rebuilt when the rail plan changes).
#[derive(Component)]
pub struct RailCell;

/// The Room Inspector drawer's open/closed state (per app: the DM
/// cockpit's drawer; the player window has no inspector).
#[derive(Resource, Debug, Clone, Copy)]
pub struct InspectorOpen(pub bool);

impl Default for InspectorOpen {
    fn default() -> Self {
        Self(true)
    }
}

/// Marks the inspector panel root (despawned on toggle/theme).
#[derive(Component)]
pub struct InspectorPanel;

/// Marks the initiative rail's content container (rebuilt when the
/// token mirror's roster signature changes).
#[derive(Component)]
pub struct InitRail;

/// Marks initiative-rail rows (despawned on roster change), and
/// carries the token the row selects on click.
#[derive(Component)]
pub struct InitRow(pub blackletter_protocol::ids::TokenId);

/// Marks the panel-toggle button (the observer filters on it).
#[derive(Component)]
pub struct PanelToggle;

/// The table cameras, so chrome (and friends) can target each window.
#[derive(Resource, Debug, Clone, Copy)]
pub struct TableCameras {
    pub dm: Entity,
    /// The broadcast camera exists only while the player window is
    /// open (the tray's `player window` button toggles it).
    pub player: Option<Entity>,
}

/// sRGB helper: theme token -> bevy color.
#[must_use]
pub(crate) fn col(c: blackletter_theme::Rgb) -> Color {
    Color::srgb(
        f32::from(c.0) / 255.0,
        f32::from(c.1) / 255.0,
        f32::from(c.2) / 255.0,
    )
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

/// Opaque chrome surface (the top bar and inspector sit over the
/// map as solid docked panes, per the mockup's frame).
fn solid(p: &Palette) -> (BackgroundColor, BorderColor) {
    (
        BackgroundColor(col(p.surface)),
        BorderColor::all(col(p.border)),
    )
}

/// Mono text at a size, in a palette color (0.20.1 UI text is
/// component triples, not a builder chain).
fn mono(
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
fn prose(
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
fn prose_medium(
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
fn mono_bold(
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

/// Build chrome for every live window (DM always; player chrome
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
            children![((
                Node {
                    height: Val::Px(22.0),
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
            ),)],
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
            TrayKeys,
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
    for key in tray_keys(InputMode::Table) {
        let chip = commands.spawn(key_chip(p, fonts, key)).id();
        commands.entity(keys_box).add_child(chip);
    }
}

/// A docked top-bar utility button: hairline-bordered chip, mono
/// label. The panel toggle is functional; the others are staged
/// controls (they render their state slot; the behavior lands with
/// the view-as / layer work).
#[must_use]
fn chrome_button(p: &Palette, fonts: &UiFonts, label: &str) -> impl Bundle {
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

/// The Room Inspector drawer: header, telemetry strip, and token
/// census — every number computed from real table state by
/// `sync_inspector` (the text nodes carry marker components so the
/// sync can rewrite them without rebuilding the panel).
fn spawn_inspector(commands: &mut Commands, p: &Palette, fonts: &UiFonts, bottom: f32) -> Entity {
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
fn inspector_row(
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

/// Inspector text lines, tagged by kind (rewritten in place by
/// `sync_inspector`). One component, not six: six separate
/// `Single<&mut Text, With<Marker>>` params are not provably
/// disjoint (B0001) — one query over the tag is.
#[derive(Component)]
pub struct InspectorLine(pub &'static str);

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
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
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

/// A tray entry: `key description` in `text_dim`.
fn key_chip(p: &Palette, fonts: &UiFonts, key: &str) -> impl Bundle {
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
fn mode_label(mode: InputMode) -> &'static str {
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
fn mode_text(p: Palette, mode: InputMode) -> blackletter_theme::Rgb {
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
fn tray_keys(mode: InputMode) -> &'static [&'static str] {
    match mode {
        InputMode::Table => &[
            "click move",
            "n round",
            "r roll",
            "x react",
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
                "esc deselect",
                "z zone \u{b7} q end zone",
                "n next round",
                "r roll d20 \u{b7} x react menu",
                "1-9 fire reaction slot",
                "m view-as preview \u{b7} h set decoy",
                "u undo \u{b7} shift+u redo",
                "f toggle fog \u{b7} v toggle sight",
                "p ping",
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

/// Rebuild the tray when the modal mode changes (the tray renders
/// only the active mode's keys — plan §3.7). One container per
/// window.
pub fn sync_tray(
    mode: Res<InputMode>,
    mut last: Local<InputMode>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    draft: Option<Res<crate::draft::DraftState>>,
    mut commands: Commands,
    keys_roots: Query<Entity, With<TrayKeys>>,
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
                let chip = commands.spawn(brush_button(p, &fonts, b, active)).id();
                for root in keys_roots.iter() {
                    commands.entity(root).add_child(chip);
                }
            }
        }
    }
    for root in keys_roots.iter() {
        for key in tray_keys(*mode) {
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

/// The generated cell layout for one rail: first visible grid
/// coordinate, label step (cells per label), cell pitch in logical
/// px, cell count, and the size of the first (partially scrolled
/// off) cell — so labels sit over their cells, not the gaps.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct RailPlan {
    start: i32,
    step: i32,
    pitch: f32,
    count: usize,
    first_size: f32,
}

/// Per-viewport rail sync: each bar reads *its own* camera's
/// transform + projection and its own window's size, so the two
/// windows label independently. The plan is compared against the
/// last frame's — cells are rebuilt only when it actually changes
/// (a pan crossing a cell edge, a zoom tick, a resize), not per
/// frame.
pub fn sync_rails(
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    map: Res<crate::mapload::TableMap>,
    cams: Query<(&Transform, &Projection, &RenderTarget), With<Camera>>,
    windows: Query<&Window>,
    // Optional on purpose: the primary window is the DM cockpit,
    // and when it closes a `Single` param would stop this system
    // from running at all — freezing the *player* rails.
    primary: Query<&Window, With<PrimaryWindow>>,
    bars: Query<(Entity, &RailBar)>,
    children_of: Query<&Children>,
    cells: Query<(), With<RailCell>>,
    mut plans: Local<HashMap<Entity, RailPlan>>,
    mut commands: Commands,
) {
    let p = &theme.palette;
    for (bar_entity, bar) in bars.iter() {
        // Resolve this bar's camera -> window. Camera gone (window
        // closed): the chrome root goes with it; skip.
        let Ok((xf, proj, target)) = cams.get(bar.cam) else {
            continue;
        };
        let RenderTarget::Window(wref) = *target else {
            continue;
        };
        let window: &Window = match wref {
            bevy::window::WindowRef::Primary => match primary.single() {
                Ok(w) => w,
                Err(_) => continue,
            },
            bevy::window::WindowRef::Entity(w) => match windows.get(w) {
                Ok(w) => w,
                Err(_) => continue,
            },
        };
        let Projection::Orthographic(ortho) = proj else {
            continue;
        };
        let zoom = ortho.scale;

        // Bevy ortho semantics (verified against bevy_render's
        // camera_system): the projection is updated with the
        // camera's *logical* viewport size, so `scale` is world
        // units per LOGICAL pixel — DPI-independent. Visible world
        // extent = logical size * zoom; one grid cell occupies
        // CELL_PX / zoom logical px. (Bigger zoom = zoomed OUT.)
        // UI nodes are logical px too, so everything below stays in
        // logical px and scale_factor never enters the math —
        // multiplying by it was the 200%-display doubling.
        let sf = window.scale_factor().max(f32::EPSILON);
        let (lw, lh) = (
            window.physical_size().x as f32 / sf,
            window.physical_size().y as f32 / sf,
        );
        let (cx, cy) = (xf.translation.x, xf.translation.y);
        let pitch = CELL_PX / zoom;
        let plan = match bar.axis {
            Axis::X => {
                // Cells begin after the corner box: the rail's
                // leading edge is `lead_px` logical px in from the
                // window edge, so the world coordinate there is what
                // labels must align to.
                let world_left = cx - lw / 2.0 * zoom + bar.lead_px * zoom;
                let rail_len = lw - bar.lead_px - bar.trail_px;
                let start = world_left.div_euclid(CELL_PX) as i32;
                let first_size = pitch - (world_left - start as f32 * CELL_PX) / zoom;
                make_plan(start, pitch, rail_len, first_size)
            }
            Axis::Y => {
                // Rails read top-to-bottom; world y grows upward,
                // so the rail's top edge shows the highest coord.
                // The rail starts below the top rails (`lead_px`).
                let world_top = cy + lh / 2.0 * zoom - bar.lead_px * zoom;
                let rail_len = lh - bar.lead_px - TRAY_PX;
                let start = world_top.div_euclid(CELL_PX) as i32;
                // The leading cell pokes ABOVE the rail's top edge:
                // its visible height runs from its bottom (start*C)
                // up to world_top.
                let first_size = (world_top - start as f32 * CELL_PX) / zoom;
                make_plan(start, pitch, rail_len, first_size)
            }
        };

        if plans.get(&bar_entity) == Some(&plan) {
            continue; // unchanged: no churn
        }
        plans.insert(bar_entity, plan);

        // Rebuild this bar's cells (the corner box has no RailCell
        // and stays). 0.20 has no despawn_descendants: despawn the
        // marked cells individually.
        if let Ok(children) = children_of.get(bar_entity) {
            for child in children.iter() {
                if cells.get(child).is_ok() {
                    commands.entity(child).despawn();
                }
            }
        }
        for i in 0..plan.count {
            // Cells tile one grid coordinate at a time; `step`
            // only decides which of them carry a glyph.
            let coord = match bar.axis {
                Axis::X => plan.start + i as i32,
                Axis::Y => plan.start - i as i32,
            };
            let label = if coord.rem_euclid(plan.step) == 0 {
                coord.to_string()
            } else {
                String::new()
            };
            // Out-of-map coordinates dim one step (reviewer: labels
            // ran past the map edge at full weight). In-map labels
            // ride `text_dim`; the void drops to `text_faint`.
            let in_map = match bar.axis {
                Axis::X => (0..map.cells_x).contains(&coord),
                Axis::Y => (0..map.cells_y).contains(&coord),
            };
            let label_color = if in_map { p.text_dim } else { p.text_faint };
            // The first cell is partially scrolled past the rail's
            // leading edge: it shows only `first_size`, so every
            // later label lands over its true cell.
            let along = if i == 0 { plan.first_size } else { plan.pitch };
            let cell = commands
                .spawn((
                    Node {
                        // X cells size their width; Y cells their
                        // height. The other axis fills the bar.
                        width: if bar.axis == Axis::X {
                            Val::Px(along)
                        } else {
                            Val::Percent(100.0)
                        },
                        height: if bar.axis == Axis::Y {
                            Val::Px(along)
                        } else {
                            Val::Percent(100.0)
                        },
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    RailCell,
                    children![(
                        Text::new(label),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(11.0),
                            ..default()
                        },
                        TextColor(col(label_color)),
                    )],
                ))
                .id();
            commands.entity(bar_entity).add_child(cell);
        }
    }
}

/// Cells for `rail_len` logical px at `pitch`, with label thinning
/// below `MIN_LABEL_PITCH` so glyphs never overlap at far zoom.
/// `first_size` is the visible size of the leading cell (partially
/// scrolled past the rail's leading edge); the rest are full cells.
#[must_use]
fn make_plan(start: i32, pitch: f32, rail_len: f32, first_size: f32) -> RailPlan {
    let pitch = pitch.max(1.0);
    // `step` thins *labels* only: cells always tile the rail at
    // `pitch`, unlabeled cells just carry an empty glyph.
    let step = (MIN_LABEL_PITCH / pitch).ceil().max(1.0) as i32;
    let first_size = first_size.clamp(1.0, pitch);
    let rest = ((rail_len - first_size) / pitch).ceil().max(0.0) as usize;
    RailPlan {
        start,
        step,
        pitch,
        count: (rest + 1).min(MAX_CELLS),
        first_size,
    }
}

/// The ring color a faction earns (plan §2.2 rubrication): party
/// green, hostile red, neutral the plain token ring.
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
fn truncate_prose(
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

/// Rebuild the initiative rail when the token mirror's roster
/// changes (spawn/move/conditions). The rail is a *mirror view*:
/// rows follow the encounter's staged order (no initiative field
/// exists in the protocol yet — inventing numbers here would be
/// exactly the mockup artifact the guardrail warns about).
pub fn sync_init_rail(
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    tokens: Query<(&TokenView, &Transform)>,
    selection: Res<crate::input::Selection>,
    mut sig: Local<String>,
    mut commands: Commands,
    rails: Query<(Entity, &Children), With<InitRail>>,
    rows: Query<(), With<InitRow>>,
) {
    // Roster signature: labels, factions, conditions, and cell —
    // any change rebuilds the strip. (Cheap: the roster is small.)
    let mut parts: Vec<String> = tokens
        .iter()
        .map(|(v, t)| {
            format!(
                "{}|{}|{}|{}|{}",
                v.label,
                v.instance,
                v.faction_str,
                v.conditions.join(","),
                crate::mirror::world_to_cell(t.translation)
            )
        })
        .collect();
    parts.sort(); // stable order independent of query iteration order
    // Selection rides the signature: the active row's ring border
    // thickens with the selection, so a selection change must
    // rebuild the strip (it used to be invisible until the roster
    // changed).
    parts.push(format!("sel:{:?}", selection.token));
    let new_sig = parts.join(";");
    if new_sig == *sig {
        return;
    }
    *sig = new_sig;

    let p = &theme.palette;
    // Clear old rows (the sort header stays: it has no InitRow).
    for (_rail, children) in rails.iter() {
        for child in children.iter() {
            if rows.get(child).is_ok() {
                commands.entity(child).despawn();
            }
        }
    }
    // Rows in encounter order (query order == spawn order == the
    // staged encounter's token order).
    let mut roster: Vec<(&TokenView, &Transform)> = tokens.iter().collect();
    roster.sort_by_key(|(v, _)| v.order);
    for (i, (view, _)) in roster.iter().enumerate() {
        let ring = col(faction_ring(p, view.faction));
        let active = selection.token == Some(view.id);
        let row = commands
            .spawn((
                Node {
                    display: Display::Flex,
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(3.0),
                    padding: UiRect::axes(Val::Px(4.0), Val::Px(6.0)),
                    flex_shrink: 0.0,
                    ..default()
                },
                InitRow(view.id),
                Button,
                ActivateOnPress,
                children![
                    // The combatant node: a bordered circle (the
                    // ring color is the faction; the border is the
                    // casing hairline).
                    (
                        Node {
                            width: Val::Px(30.0),
                            height: Val::Px(30.0),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(if active { 2.0 } else { 1.0 })),
                            border_radius: BorderRadius::all(CornerRadius {
                                x: Val::Px(15.0),
                                y: Val::Px(15.0)
                            }),
                            ..default()
                        },
                        BackgroundColor(col(p.surface_alt)),
                        BorderColor::all(ring),
                        children![
                            (
                                Text::new(view.instance_label.clone()),
                                TextFont {
                                    font: fonts.bold.clone().into(),
                                    font_size: FontSize::Px(13.0),
                                    ..default()
                                },
                                TextColor(col(p.text)),
                            ),
                            // Staged-order badge on the ring's
                            // bottom-right corner (reviewer): the
                            // number leaves the label line, the row
                            // gets its name back.
                            (
                                Node {
                                    position_type: PositionType::Absolute,
                                    right: Val::Px(-3.0),
                                    bottom: Val::Px(-3.0),
                                    width: Val::Px(14.0),
                                    height: Val::Px(14.0),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    border_radius: BorderRadius::all(CornerRadius {
                                        x: Val::Px(7.0),
                                        y: Val::Px(7.0)
                                    }),
                                    ..default()
                                },
                                BackgroundColor(col(p.bg)),
                                children![(
                                    Text::new(format!("{}", i + 1)),
                                    TextFont {
                                        font: fonts.bold.clone().into(),
                                        font_size: FontSize::Px(9.0),
                                        ..default()
                                    },
                                    TextColor(ring),
                                )],
                            ),
                        ],
                    ),
                    // Label (prose), truncated with an ellipsis to
                    // fit the rail (reviewer: "Ashen Lord 2" clipped
                    // the edge). The ordinal moved to the ring badge.
                    (
                        Node {
                            max_width: Val::Px(64.0),
                            ..default()
                        },
                        truncate_prose(&fonts, view.label.clone(), 11, p.text_dim),
                    ),
                ],
            ))
            .id();
        // Condition pills (compact, hairline-bordered; concentration
        // rides `warning`, everything else stays muted).
        for cond in &view.conditions {
            let pill = commands
                .spawn((
                    Node {
                        padding: UiRect::axes(Val::Px(5.0), Val::Px(1.0)),
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(CornerRadius {
                            x: Val::Px(3.0),
                            y: Val::Px(3.0),
                        }),
                        ..default()
                    },
                    BackgroundColor(col(p.surface)),
                    BorderColor::all(col(if cond == "concentrating" {
                        p.warning
                    } else {
                        p.border
                    })),
                    children![(
                        Text::new(cond_abbr(cond)),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(9.0),
                            ..default()
                        },
                        TextColor(col(if cond == "concentrating" {
                            p.warning
                        } else {
                            p.text_faint
                        })),
                    )],
                ))
                .id();
            commands.entity(row).add_child(pill);
        }
        for (rail, _) in rails.iter() {
            commands.entity(rail).add_child(row);
        }
    }
}

/// Clicking an initiative-rail row selects its token (re-clicking
/// deselects, matching map token clicks). The hover_preview system
/// gates on selection changes, so the path preview recomputes for
/// the new selection under a stationary cursor.
pub fn on_init_row_activate(
    ev: On<Activate>,
    rows: Query<&InitRow, With<Button>>,
    parents: Query<&ChildOf>,
    mut selection: ResMut<crate::input::Selection>,
) {
    // The Activate event bubbles from the clicked child (text,
    // pill) to the row Button; walk up to the row.
    let mut e = ev.entity;
    loop {
        if let Ok(row) = rows.get(e) {
            selection.token = if selection.token == Some(row.0) {
                None
            } else {
                Some(row.0)
            };
            return;
        }
        let Ok(parent) = parents.get(e) else { return };
        e = parent.0;
    }
}

/// The rail's compact condition label (18px pills: `CONC`,
/// `PRONE`). `Token.conditions` carries free-form strings; the
/// concentration flag is mirrored as its own condition name.
#[must_use]
fn cond_abbr(cond: &str) -> String {
    match cond {
        "concentrating" => "CONC".into(),
        "prone" => "PRONE".into(),
        "restrained" => "RESTR".into(),
        "stunned" => "STUN".into(),
        "poisoned" => "POISN".into(),
        other => other[..other.len().min(6)].to_uppercase(),
    }
}

/// Rewrite the inspector's text nodes when the underlying state
/// changes (map, fog, tokens, selection). Text-only: the panel
/// skeleton is built once per open/theme.
pub fn sync_inspector(
    theme: Res<ActiveTheme>,
    map: Res<crate::mapload::TableMap>,
    fog: Res<crate::fog::FogState>,
    tokens: Query<&TokenView>,
    selection: Res<crate::input::Selection>,
    view_as: Res<crate::viewas::ViewAs>,
    mirror: Res<crate::mirror::ZoneMirror>,
    mut lines: Query<(&mut Text, &InspectorLine)>,
    mut last: Local<String>,
) {
    // Change gate: rebuild only when an input actually moved.
    let token_sig: Vec<String> = tokens
        .iter()
        .map(|v| format!("{}{}{:?}", v.label, v.hp_current, v.decoy_hp))
        .collect();
    // The LAST ROLL row reads the newest card, so the card must be
    // in the signature — a new roll changes nothing else (the bug:
    // rolling left the row showing the previous roll). The card's
    // spec_op is its identity, so a reroll of the same spec counts
    // as a change too.
    let roll_sig = mirror
        .cards
        .last()
        .map(|c| format!("{:?}", c.spec_op))
        .unwrap_or_default();
    let sig = format!(
        "{}|{}|{}|{}|{:?}|{:?}|{}|{}",
        map.cells_x,
        map.cells_y,
        map.format.unwrap_or("sketch"),
        fog.fogged.iter().filter(|f| !**f).count(),
        selection.token,
        *view_as,
        token_sig.join(","),
        roll_sig,
    );
    if sig == *last {
        return;
    }
    *last = sig;
    let _ = theme;

    let blocked = map.cells.values().filter(|c| c.blocked).count();
    let difficult = map.cells.values().filter(|c| c.difficult).count();
    let open = map.cells.len() - blocked;
    let explored = fog.fogged.iter().filter(|f| !**f).count();
    let total = fog.fogged.len();

    let mut party = 0;
    let mut hostile = 0;
    let mut neutral = 0;
    for v in tokens.iter() {
        match v.faction {
            Faction::Party => party += 1,
            Faction::Hostile => hostile += 1,
            Faction::Neutral => neutral += 1,
        }
    }

    // Values only: the label column (EXTENT, TERRAIN, ...) is
    // static per row; the value carries no "key:" prefix.
    let selected = selection
        .token
        .and_then(|id| tokens.iter().find(|v| v.id == id));
    let texts = [
        ("scene", map.format.unwrap_or("tactical-sketch").to_string()),
        (
            "extent",
            format!(
                "{} x {} \u{b7} {} x {} ft",
                map.cells_x,
                map.cells_y,
                map.cells_x * 5,
                map.cells_y * 5
            ),
        ),
        (
            "terrain",
            format!("{blocked} blocked \u{b7} {open} open \u{b7} {difficult} difficult"),
        ),
        (
            "fog",
            format!(
                "{explored}/{total} explored ({}%)",
                if total == 0 {
                    0
                } else {
                    explored * 100 / total
                }
            ),
        ),
        (
            "census",
            format!("party {party} \u{b7} hostile {hostile} \u{b7} neutral {neutral}"),
        ),
        (
            "selected",
            match selected {
                Some(v) => format!("{} \u{b7} {}", v.label, v.faction_str),
                None => "none".into(),
            },
        ),
        // The inline HP/status widget (reviewer): the selected
        // token's tier-resolved HP plus its conditions, so the
        // panel is interactive rather than read-only prose.
        (
            "hp",
            match selected {
                Some(v) => {
                    let mut s = crate::viewas::selected_hp_text(*view_as, v);
                    if !v.conditions.is_empty() {
                        s.push_str(&format!(" \u{b7} {}", v.conditions.join(", ")));
                    }
                    s
                }
                None => "-".into(),
            },
        ),
        // The newest roll card (moved out of the floating pill).
        (
            "roll",
            mirror
                .cards
                .last()
                .map(|c| {
                    format!(
                        "{}: {}{}",
                        c.spec.label,
                        c.total
                            .map(|t| t.to_string())
                            .unwrap_or_else(|| "pending".into()),
                        if c.crit { " CRIT" } else { "" }
                    )
                })
                .unwrap_or_else(|| "-".into()),
        ),
    ];
    for (mut text, line) in lines.iter_mut() {
        if let Some((_, t)) = texts.iter().find(|(k, _)| *k == line.0) {
            *text = Text::new(t.clone());
        }
    }
}

/// Flip the inspector drawer: spawn/despawn just the panel
/// subtree, relabel the toggle button, and re-inset the top coord
/// rail (its `trail_px` decides where the rail stops). A full
/// chrome-root rebuild per toggle was the old path: it churned
/// every rail plan and raced the UI extractor on the same-frame
/// despawn/respawn of the whole tree.
#[allow(clippy::too_many_arguments)]
fn toggle_inspector(
    open: &mut InspectorOpen,
    log_open: Res<crate::log::LogOpen>,
    mut commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    roots: Query<(Entity, &UiTargetCamera), With<ChromeRoot>>,
    panels: Query<Entity, With<InspectorPanel>>,
    toggles: Query<&Children, With<PanelToggle>>,
    mut texts: Query<&mut Text>,
    mut bars: Query<&mut RailBar>,
) {
    open.0 = !open.0;
    // Button label tracks the drawer state.
    for children in toggles.iter() {
        for child in children.iter() {
            if let Ok(mut t) = texts.get_mut(child) {
                *t = Text::new(if open.0 { "panel x" } else { "panel" });
            }
        }
    }
    // The top coord rail stops at the drawer: swap the inset and
    // let sync_rails re-plan.
    for mut bar in bars.iter_mut() {
        if bar.axis == Axis::X {
            bar.trail_px = if open.0 { INSPECTOR_PX } else { 0.0 };
        }
    }
    if open.0 {
        if panels.is_empty() {
            if let Some((root, _)) = roots.iter().find(|(_, ui)| ui.entity() == cams.dm) {
                // An open ledger docks at the band's bottom: the
                // drawer stops above it (the ledger's top border is
                // the hairline splitter).
                let bottom = if log_open.0 {
                    TRAY_PX + crate::log::LOG_DOCK_PX + 1.0
                } else {
                    TRAY_PX
                };
                let panel = spawn_inspector(&mut commands, &theme.palette, &fonts, bottom);
                commands.entity(root).add_child(panel);
            }
        }
    } else {
        for e in panels.iter() {
            commands.entity(e).despawn();
        }
    }
}

/// The panel-toggle button flips the drawer.
pub fn on_panel_toggle(
    ev: On<Activate>,
    buttons: Query<(), With<PanelToggle>>,
    mut open: ResMut<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
    commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    roots: Query<(Entity, &UiTargetCamera), With<ChromeRoot>>,
    panels: Query<Entity, With<InspectorPanel>>,
    toggles: Query<&Children, With<PanelToggle>>,
    texts: Query<&mut Text>,
    bars: Query<&mut RailBar>,
) {
    if buttons.get(ev.entity).is_err() {
        return; // some other widget's Activate
    }
    toggle_inspector(
        &mut open, log_open, commands, cams, theme, fonts, roots, panels, toggles, texts, bars,
    );
}

/// `i` toggles the inspector drawer (DM cockpit).
pub fn inspector_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut open: ResMut<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
    commands: Commands,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    roots: Query<(Entity, &UiTargetCamera), With<ChromeRoot>>,
    panels: Query<Entity, With<InspectorPanel>>,
    toggles: Query<&Children, With<PanelToggle>>,
    texts: Query<&mut Text>,
    bars: Query<&mut RailBar>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyI) {
        return;
    }
    toggle_inspector(
        &mut open, log_open, commands, cams, theme, fonts, roots, panels, toggles, texts, bars,
    );
}

/// Rebuild all chrome when the theme changes (`t`): rails, tray,
/// labels re-read the palette. Cameras may be gone if a window was
/// closed — skip those. (`despawn` is recursive for hierarchies in
/// 0.20.)
pub fn retheme_chrome(
    mut changed: ResMut<crate::theme::ThemeChanged>,
    cams: Res<TableCameras>,
    theme: Res<ActiveTheme>,
    fonts: Res<UiFonts>,
    assets: Res<AssetServer>,
    inspector: Res<InspectorOpen>,
    log_open: Res<crate::log::LogOpen>,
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
    for cam in [Some(cams.dm), cams.player].into_iter().flatten() {
        if live.get(cam).is_ok() {
            let is_dm = cam == cams.dm;
            let insp = if is_dm {
                *inspector
            } else {
                InspectorOpen(false)
            };
            let log_open = if is_dm {
                *log_open
            } else {
                crate::log::LogOpen(false)
            };
            spawn_chrome_for(
                &mut commands,
                cam,
                &theme,
                &fonts,
                &assets,
                &insp,
                &log_open,
                is_dm,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_covers_the_rail() {
        // 1000 logical px of rail at 50 px pitch, no scroll offset
        // (first cell full): 20 cells cover 0..1000 exactly.
        let plan = make_plan(0, 50.0, 1000.0, 50.0);
        assert_eq!(plan.step, 1);
        assert_eq!(plan.count, 20);
        assert_eq!(plan.start, 0);
        assert_eq!(plan.first_size, 50.0);
    }

    #[test]
    fn plan_thins_labels_at_far_zoom() {
        // 10 px pitch -> every other cell labeled, cells still
        // tile the whole rail.
        let plan = make_plan(-5, 10.0, 100.0, 10.0);
        assert_eq!(plan.step, 2);
        assert_eq!(plan.count, 10); // -5..4, labeled at -4,-2,0,2
    }

    #[test]
    fn plan_offset_shrinks_the_first_cell() {
        // Half-cell scroll: first cell shows 25 of its 50 px.
        let plan = make_plan(0, 50.0, 100.0, 25.0);
        assert_eq!(plan.first_size, 25.0);
        // 25 (partial) + 50 + 50 (clipped at the rail end) covers 100.
        assert_eq!(plan.count, 3);
    }

    #[test]
    fn plan_clamps_pathological_zoom() {
        let plan = make_plan(0, 1.0, 100_000.0, 0.0);
        assert!(plan.count <= MAX_CELLS);
    }

    #[test]
    fn cond_abbr_is_pill_width() {
        assert_eq!(cond_abbr("concentrating"), "CONC");
        assert_eq!(cond_abbr("prone"), "PRONE");
        assert_eq!(cond_abbr("frightened"), "FRIGHT");
    }

    #[test]
    fn faction_rings_follow_the_locked_vocabulary() {
        let (p, _) = blackletter_theme::charcoal_gold();
        assert_eq!(faction_ring(&p, Faction::Party), p.party);
        assert_eq!(faction_ring(&p, Faction::Hostile), p.danger);
        assert_eq!(faction_ring(&p, Faction::Neutral), p.text_dim);
    }
}
