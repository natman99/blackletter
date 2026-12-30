//! Camera-tracked coordinate rails: the per-viewport plan and
//! the label pool that follows the camera.

use std::collections::HashMap;

use bevy::camera::RenderTarget;
use bevy::window::PrimaryWindow;

use crate::mirror::CELL_PX;
use crate::theme::{ActiveTheme, UiFonts};

use super::*;

/// off) cell — so labels sit over their cells, not the gaps.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct RailPlan {
    pub(super) start: i32,
    pub(super) step: i32,
    pub(super) pitch: f32,
    pub(super) count: usize,
    pub(super) first_size: f32,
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
pub(super) fn make_plan(start: i32, pitch: f32, rail_len: f32, first_size: f32) -> RailPlan {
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
