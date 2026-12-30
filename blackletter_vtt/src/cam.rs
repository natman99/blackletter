//! Camera control (plan §"camera pull"). Two independent views:
//! `DmCamera` is the DM's own viewport — WASD/wheel drive it freely,
//! and the players never see it. `TableCamera` is the *broadcast*
//! view the players' window shows; it only changes when the DM
//! explicitly pulls (`c`). Zoom scales the camera's
//! `OrthographicProjection.scale` — never world entity transforms —
//! so world units stay canonical 1 unit = 1 px at zoom 1, and grid
//! math, picking, and later fog shaders stay clean.

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;

/// Owns the two camera views (private DM viewport + broadcast view)
/// and the focus anchor.
pub struct CameraPlugin;

impl Plugin for CameraPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TableCamera>()
            .init_resource::<DmCamera>()
            .init_resource::<FocusAnchor>();
    }
}

/// The broadcast view: what the players' window shows.
#[derive(Resource)]
pub struct TableCamera {
    /// World-space center (px at zoom 1).
    pub center: Vec2,
    /// Projection scale multiplier: >1 zooms OUT, <1 zooms IN
    /// (Bevy semantics: bigger scale = smaller apparent objects).
    pub zoom: f32,
}

/// The DM's private viewport. Independent of `TableCamera` until
/// the DM pulls (`c`).
#[derive(Resource)]
pub struct DmCamera {
    pub center: Vec2,
    pub zoom: f32,
}

/// The "intended focus" of the scene: the last location the DM
/// snapped to. DM `c` sets it (and broadcasts it); client `c` snaps
/// the shared view back to it — so players who wandered off can
/// rejoin the scene without the DM re-pulling.
#[derive(Resource)]
pub struct FocusAnchor {
    pub center: Vec2,
    pub zoom: f32,
}

impl Default for FocusAnchor {
    fn default() -> Self {
        Self {
            center: Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

impl Default for TableCamera {
    fn default() -> Self {
        Self {
            center: Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

impl Default for DmCamera {
    fn default() -> Self {
        Self {
            center: Vec2::ZERO,
            zoom: 1.0,
        }
    }
}

const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 4.0;

/// Wheel zooms (toward the cursor keeps center simple for now — the
/// plan's cursor-anchored zoom is polish), WASD/arrows pan. Drives
/// the DM's private view; if the DM window (and its camera) is
/// closed, input falls through to the broadcast view so the players'
/// window stays controllable in solo mode.
pub fn camera_input(
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    mode: Res<crate::input::InputMode>,
    mut wheels_ev: MessageReader<MouseWheel>,
    cams: Res<crate::chrome::TableCameras>,
    live: Query<(), With<Camera>>,
    player_windows: Query<&Window, With<crate::player_window::PlayerWindow>>,
    dm_windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    log_open: Res<crate::log::LogOpen>,
    zones: Res<crate::zones::ZoneState>,
    dm: ResMut<DmCamera>,
    table: ResMut<TableCamera>,
) {
    // Route by focused window: keyboard/wheel drive the view of the
    // window that has focus. (Key/wheel events are global in bevy —
    // without this, typing in the player window would drive the DM
    // camera.) If the DM camera is gone, everything drives the
    // broadcast view (solo fallback).
    // (into_inner: two field borrows through the same ResMut deref
    // temporary won't borrow-check.)
    let player_focused = player_windows.single().is_ok_and(|w| w.focused);
    let dm_alive = live.get(cams.dm).is_ok();
    let dm = dm.into_inner();
    let table = table.into_inner();
    // Draft mode owns a/d (and c/r as brushes): WASD pan is off.
    let wasd = *mode != crate::input::InputMode::Draft;
    // The table log floats over the table interior, so the chrome
    // band guard does not cover it: wheel over the open panel
    // belongs to the panel's ScrollArea, not the camera. The events
    // are still read (a MessageReader left unread would replay the
    // wheel into the camera on the next frame the cursor leaves).
    let over_log = log_open.0
        && dm_windows.single().ok().is_some_and(|w| {
            w.cursor_position()
                .is_some_and(|c| crate::log::cursor_in_panel(c, w.size()))
        });
    // An open zone brush owns the wheel (5 ft per notch sizing,
    // `zone_wheel_resize`): the camera reads the events and
    // discards them, so a sizing notch never also zooms.
    let wheel_taken = over_log || zones.brush != crate::zones::ZoneBrush::Off;
    if player_focused || !dm_alive {
        drive_view(
            &mut table.center,
            &mut table.zoom,
            &keys,
            &mut wheels_ev,
            time.delta_secs(),
            wasd,
            wheel_taken,
        );
    } else {
        drive_view(
            &mut dm.center,
            &mut dm.zoom,
            &keys,
            &mut wheels_ev,
            time.delta_secs(),
            wasd,
            wheel_taken,
        );
    }
}

/// Wheel zoom + key pan on one view (split so the DM/broadcast
/// branch can hand either resource pair to it). `wasd` gates the
/// WASD pan keys off in modes that own them (Draft brushes use
/// a/d/c/r; arrows and wheel always drive the camera).
fn drive_view(
    center: &mut Vec2,
    zoom: &mut f32,
    keys: &ButtonInput<KeyCode>,
    wheels_ev: &mut MessageReader<MouseWheel>,
    dt: f32,
    wasd: bool,
    wheel_taken: bool,
) {
    // wheel_taken: the wheel belongs elsewhere (the log's
    // ScrollArea, or an open zone brush) — read (and discard) the
    // events so they cannot replay later.
    for ev in wheels_ev.read() {
        if wheel_taken {
            continue;
        }
        // Wheel zoom per notch (user 2026-12-30: the old 0.001
        // exponent made one notch ~0.07% — minutes of scrolling for
        // nothing). Wayland delivers Pixel units (tens of px per
        // notch), X11 Line units (~1 per notch): scale per unit so
        // both land near a quarter-turn of zoom per notch.
        let exponent = match ev.unit {
            bevy::input::mouse::MouseScrollUnit::Line => -ev.y * 0.3,
            bevy::input::mouse::MouseScrollUnit::Pixel => -ev.y * 0.006,
        };
        let factor = exponent.exp2();
        *zoom = (*zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
    }
    // Pan speed in world px per SECOND, scaled by zoom so panning
    // feels constant across zoom levels. (Frame-based steps made
    // panning 2.4x faster on a 144Hz display.)
    let step = 600.0 * *zoom * dt.min(0.1); // clamp: no teleport after a stall
    let mut d = Vec2::ZERO;
    // Arrows always pan (Draft mode owns WASD letters, not arrows).
    if keys.pressed(KeyCode::ArrowLeft) {
        d.x -= step;
    }
    if keys.pressed(KeyCode::ArrowRight) {
        d.x += step;
    }
    if keys.pressed(KeyCode::ArrowUp) {
        d.y += step;
    }
    if keys.pressed(KeyCode::ArrowDown) {
        d.y -= step;
    }
    if wasd {
        if keys.pressed(KeyCode::KeyA) {
            d.x -= step;
        }
        if keys.pressed(KeyCode::KeyD) {
            d.x += step;
        }
        if keys.pressed(KeyCode::KeyW) {
            d.y += step;
        }
        if keys.pressed(KeyCode::KeyS) {
            d.y -= step;
        }
    }
    *center += d;
}

/// Apply each view to its own camera: the DM camera follows
/// `DmCamera`, the players' camera follows the broadcast
/// `TableCamera`. A closed window's camera is gone — skip it.
pub fn apply_camera(
    table: Res<TableCamera>,
    dm: Res<DmCamera>,
    cams: Res<crate::chrome::TableCameras>,
    mut q: Query<(&mut Transform, &mut Projection)>,
) {
    if let Ok((mut t, mut p)) = q.get_mut(cams.dm) {
        t.translation.x = dm.center.x;
        t.translation.y = dm.center.y;
        if let Projection::Orthographic(ortho) = &mut *p {
            ortho.scale = dm.zoom;
        }
    }
    if let Some(player) = cams.player
        && let Ok((mut t, mut p)) = q.get_mut(player)
    {
        t.translation.x = table.center.x;
        t.translation.y = table.center.y;
        if let Projection::Orthographic(ortho) = &mut *p {
            ortho.scale = table.zoom;
        }
    }
}
