//! Camera control. Both windows view the same table through their own
//! camera; a shared `TableCamera` resource (center + zoom) is the
//! DM's hand on the shared view (the plan's "camera pull": what the
//! players' window shows is the DM's camera). Zoom scales the
//! camera's `OrthographicProjection.scale` — never world entity
//! transforms — so world units stay canonical 1 unit = 1 px at zoom
//! 1, and grid math, picking, and later fog shaders stay clean.

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;

/// The shared table view state.
#[derive(Resource)]
pub struct TableCamera {
    /// World-space center (px at zoom 1).
    pub center: Vec2,
    /// Projection scale multiplier: >1 zooms OUT, <1 zooms IN
    /// (Bevy semantics: bigger scale = smaller apparent objects).
    pub zoom: f32,
}

impl Default for TableCamera {
    fn default() -> Self {
        Self { center: Vec2::ZERO, zoom: 1.0 }
    }
}

const ZOOM_MIN: f32 = 0.25;
const ZOOM_MAX: f32 = 4.0;

/// Wheel zooms (toward the cursor keeps center simple for now — the
/// plan's cursor-anchored zoom is polish), WASD/arrows pan.
pub fn camera_input(
    mut cam: ResMut<TableCamera>,
    keys: Res<ButtonInput<KeyCode>>,
    mut wheels_ev: MessageReader<MouseWheel>,
) {
    for ev in wheels_ev.read() {
        let factor = (-ev.y * 0.001).exp2();
        cam.zoom = (cam.zoom * factor).clamp(ZOOM_MIN, ZOOM_MAX);
    }
    // Pan speed in world px, scaled by zoom so panning feels constant.
    let step = 30.0 * cam.zoom;
    let mut d = Vec2::ZERO;
    for k in [KeyCode::KeyA, KeyCode::ArrowLeft] {
        if keys.pressed(k) {
            d.x -= step;
        }
    }
    for k in [KeyCode::KeyD, KeyCode::ArrowRight] {
        if keys.pressed(k) {
            d.x += step;
        }
    }
    for k in [KeyCode::KeyW, KeyCode::ArrowUp] {
        if keys.pressed(k) {
            d.y += step;
        }
    }
    for k in [KeyCode::KeyS, KeyCode::ArrowDown] {
        if keys.pressed(k) {
            d.y -= step;
        }
    }
    cam.center += d;
}

/// Apply the shared view to every table camera: the camera entity's
/// transform carries the center, the projection carries the zoom.
pub fn apply_camera(
    cam: Res<TableCamera>,
    mut q: Query<(&mut Transform, &mut Projection), With<Camera>>,
) {
    for (mut t, mut p) in q.iter_mut() {
        t.translation.x = cam.center.x;
        t.translation.y = cam.center.y;
        if let Projection::Orthographic(ortho) = &mut *p {
            ortho.scale = cam.zoom;
        }
    }
}
