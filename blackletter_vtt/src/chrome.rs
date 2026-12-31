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
use bevy::prelude::*;

mod cheat;
mod effects_rail;
mod init_rail;
mod inspector;
mod rails;
mod retheme;
mod spawn;
mod style;
mod tray;

pub use cheat::*;
pub use effects_rail::*;
pub use init_rail::*;
pub use inspector::*;
pub use rails::*;
pub use retheme::*;
pub use spawn::*;
pub use style::*;
pub use tray::*;

/// chrome itself spawns once the camera and fonts exist.
pub struct ChromePlugin;

impl Plugin for ChromePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<InspectorOpen>()
            .init_resource::<CheatSheet>()
            .add_systems(Startup, spawn_chrome.in_set(crate::app::Boot::Chrome))
            .add_observer(on_panel_toggle)
            .add_observer(on_init_row_activate)
            .add_observer(on_effect_row_activate)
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
/// Carries which window's tray it is: the DM tray advertises the
/// full hotkey set; the player window's tray advertises only what
/// the broadcast view actually responds to (the player window is
/// `PublicScreen` output — DM hotkeys typed there must do nothing,
/// and chips promising them would lie).
#[derive(Component)]
pub struct TrayKeys {
    pub dm: bool,
}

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

/// Marks the rail's creature section (the turn-order rows live
/// here; rebuilt on roster change).
#[derive(Component)]
pub struct CreatureSection;

/// Marks the rail's effects section (the live-zone rows live here;
/// rebuilt on zone-set/selection change).
#[derive(Component)]
pub struct EffectsSection;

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

#[cfg(test)]
mod tests;
