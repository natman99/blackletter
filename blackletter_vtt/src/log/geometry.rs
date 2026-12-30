//! Panel geometry: the dock rect and hit-test, shared by the
//! camera pan guard, the input click guard, and chrome insets.

use bevy::prelude::*;

/// The panel's rect in window px (bottom-right, above the tray),
/// for the geometric guards: the camera's wheel zoom and the
/// table's click handler both need to know the cursor belongs to
/// the log (the chrome band guard does not cover it — the panel
/// floats over the table interior).
#[must_use]
pub fn panel_rect(window: Vec2) -> (f32, f32, f32, f32) {
    const W: f32 = 300.0;
    const H: f32 = 240.0;
    let right = window.x - 12.0;
    let bottom = window.y - crate::chrome::TRAY_PX - 10.0;
    (right - W, bottom - H, right, bottom)
}

#[must_use]
pub fn cursor_in_panel(cursor: Vec2, window: Vec2) -> bool {
    let (x0, y0, x1, y1) = panel_rect(window);
    cursor.x >= x0 && cursor.x <= x1 && cursor.y >= y0 && cursor.y <= y1
}

#[derive(Component)]
pub struct LogPanel;

/// The docked ledger's height in the inspector band (plan §2.6:
/// the log joins the INSPECTOR_PX band under the inspector; the
/// hairline splitter is the log's top border — drag-to-resize is
/// Phase 4 polish, the fixed split ships first).
pub const LOG_DOCK_PX: f32 = 260.0;
