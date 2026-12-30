//! The draft ghost preview: the cells a brush would commit, cased
//! like the path previews (preview-and-stage, never silent mutate).

use bevy::prelude::*;

use blackletter_table::grid::Pos;

use super::geometry::{corridor_cells, poly_fill_cells, rect_cells};
use super::state::*;
use crate::chrome::TableCameras;
use crate::input::InputMode;
use crate::mirror::CELL_PX;

#[derive(Component)]
pub struct DraftGhost;

/// Marker for the draft readout pill.
#[derive(Component)]
pub struct DraftPill;

/// Change flag: draft input sets it, `draw_draft_ghost` consumes.
#[derive(Resource, Default)]
pub struct DraftChanged(pub bool);

/// Ghost cells for the current brush/hover/drag (pure; tested).
#[must_use]
pub fn ghost_cells(draft: &DraftState) -> Vec<Pos> {
    let Some(hover) = draft.hover else {
        return Vec::new();
    };
    match draft.brush {
        Brush::Room => match draft.drag {
            Some(d) => rect_cells(d.start, hover),
            None => vec![hover],
        },
        Brush::Corridor => match draft.drag {
            Some(d) => corridor_cells(d.start, hover, draft.width_cells),
            None => corridor_cells(hover, hover, draft.width_cells),
        },
        Brush::Polygon => {
            if draft.poly.is_empty() {
                vec![hover]
            } else {
                poly_fill_cells(&draft.poly, hover)
            }
        }
        Brush::Door => vec![hover],
        Brush::Zone | Brush::Elevate => match draft.drag {
            Some(d) => rect_cells(d.start, hover),
            None => vec![hover],
        },
    }
}

/// Rebuild ghost quads + the draft pill on change (event-driven:
/// only when hover/brush/drag state moved).
pub fn draw_draft_ghost(
    mode: Res<InputMode>,
    draft: Res<DraftState>,
    mut flag: ResMut<DraftChanged>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<TableCameras>,
    windows: Single<&Window, With<bevy::window::PrimaryWindow>>,
    mut commands: Commands,
    mut was_draft: Local<bool>,
) {
    if *mode != InputMode::Draft {
        // Leaving Draft: ghosts and the floating brush pill go on
        // the transition edge (the pill is a standalone UI root,
        // not chrome — nothing else despawns it; gating on the
        // change flag left it floating when Esc arrived without a
        // hover change).
        if *was_draft {
            commands.despawn_all::<With<DraftGhost>>();
            commands.despawn_all::<With<DraftPill>>();
        }
        *was_draft = false;
        flag.0 = false;
        return;
    }
    *was_draft = true;
    if !flag.0 {
        return;
    }
    flag.0 = false;
    commands.despawn_all::<With<DraftGhost>>();
    let p = &theme.palette;
    // Zone ghosts read in `warning` (the rubrication vocabulary:
    // warn = difficult terrain); other brushes keep accent/danger.
    let zone_ghost = draft.brush == Brush::Zone;
    let fill = if draft.drag.is_some_and(|d| d.subtract) {
        crate::chrome::col(p.danger).with_alpha(0.30)
    } else if zone_ghost {
        crate::chrome::col(p.warning).with_alpha(0.30)
    } else {
        crate::chrome::col(p.accent).with_alpha(0.30)
    };
    // Already-painted zones stay visible while drafting (dim amber
    // quads under the ghost) so erasing is aimable.
    for cell in &draft.zones {
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.85),
                crate::chrome::col(p.warning).with_alpha(0.14),
                crate::chrome::col(p.bg),
            ),
            // 1.6: casing child lands at 0.6, just above the draft
            // quad (0.5) — no z-fight; the ghost (2.0) stays on top.
            Transform::from_translation(crate::mirror::cell_to_world(*cell) + Vec3::splat(1.6)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }
    // Committed elevation levels: stacked cardstock steps (plan
    // §2.2) — each level steps the quad up in z and lightens the
    // surface fill one step, so plateaus read as raised cardstock
    // over the floor. Drop-off edges get their hachures in the
    // draft shader; here the level itself is the readable cue.
    for (&cell, &z) in &draft.elev {
        let step = z.unsigned_abs() as f32;
        let raised = z > 0;
        // One lightness step per level on the theme Rgb directly
        // (raised plateaus step toward the lighter surface, pits
        // toward bg) — no Bevy color-space API needed.
        let base = if raised { p.surface } else { p.bg };
        let shift = (0.10 * step * 255.0) as i16;
        let mix = |v: u8| -> u8 {
            if raised {
                (i16::from(v) + shift).min(255) as u8
            } else {
                (i16::from(v) - shift).max(0) as u8
            }
        };
        let stepped = blackletter_theme::Rgb(mix(base.0), mix(base.1), mix(base.2));
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.92),
                crate::chrome::col(stepped).with_alpha(0.55),
                crate::chrome::col(p.border),
            ),
            // 1.5: under the zone quads (1.6) and ghost (2.0).
            Transform::from_translation(crate::mirror::cell_to_world(cell) + Vec3::splat(1.5)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }
    // Committed portals: gold hairline squares (rubrication: gold
    // = interactive door) with the kind initial in mono.
    for q in &draft.portals {
        commands.spawn((
            crate::overlay::cased_quad(
                Vec2::splat(CELL_PX * 0.9),
                crate::chrome::col(p.accent).with_alpha(0.18),
                crate::chrome::col(p.bg),
            ),
            Transform::from_translation(crate::mirror::cell_to_world(q.cell) + Vec3::splat(1.7)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
        commands.spawn((
            Text2d(q.kind.label()[..1].to_uppercase()),
            TextFont {
                font: fonts.regular.clone().into(),
                font_size: FontSize::Px(11.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.accent)),
            Transform::from_translation(crate::mirror::cell_to_world(q.cell) + Vec3::splat(2.4)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }
    for cell in ghost_cells(&draft) {
        commands.spawn((
            crate::overlay::cased_quad(Vec2::splat(CELL_PX * 0.9), fill, crate::chrome::col(p.bg)),
            // Above the draft quad (0.5): parent 2, casing child 1.
            Transform::from_translation(crate::mirror::cell_to_world(cell) + Vec3::splat(2.0)),
            DraftGhost,
            crate::app::DM_LAYER,
        ));
    }

    // Draft pill: brush + live dimensions (the plan's `30 × 20 ft`
    // readout). Rebuilt with the ghosts (same change cadence).
    let dims = draft
        .drag
        .and_then(|d| draft.drag_span(draft.hover.unwrap_or(d.start)))
        .map_or_else(String::new, |(x0, y0, x1, y1)| {
            let w = (x1 - x0 + 1) * 5;
            let h = (y1 - y0 + 1) * 5;
            format!(" \u{b7} {w} \u{d7} {h} ft \u{b7} {} sq ft", w * h)
        });
    let brush = match draft.brush {
        Brush::Room => "room".to_string(),
        Brush::Corridor => "corridor".to_string(),
        Brush::Polygon => "polygon".to_string(),
        Brush::Door => draft.door_kind.label().to_string(),
        Brush::Zone => "zone".to_string(),
        Brush::Elevate => {
            // Live level readout: the hover cell's resulting level
            // (the drag's Alt state decides the verb).
            let lvl = draft.hover.map_or(0, |h| {
                let d = if draft.drag.is_some_and(|d| d.subtract) {
                    -1
                } else {
                    1
                };
                *draft.elev.get(&h).unwrap_or(&0) + if draft.drag.is_some() { d } else { 0 }
            });
            let verb = if draft.drag.is_some_and(|d| d.subtract) {
                "lower"
            } else {
                "raise"
            };
            format!("{verb} \u{b7} lvl {lvl}")
        }
    };
    // Eyedropper feedback: the pill reads `picked: <what>` next to
    // the brush until the next brush change or pick.
    let picked = draft
        .pick_note
        .map_or_else(String::new, |n| format!(" \u{b7} picked: {n}"));
    commands.despawn_all::<With<DraftPill>>();
    let Some(cursor) = windows.cursor_position() else {
        return;
    };
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(cursor.x + 14.0),
            top: Val::Px(cursor.y + 44.0),
            padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
            border: UiRect::all(Val::Px(1.0)),
            ..default()
        },
        BackgroundColor(crate::chrome::col(p.surface_alt)),
        BorderColor::all(crate::chrome::col(p.border_strong)),
        UiTargetCamera(cams.dm),
        DraftPill,
        bevy::picking::Pickable::IGNORE,
        children![(
            Text::new(format!("{brush}{dims}{picked}")),
            TextFont {
                font_size: FontSize::Px(12.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.text)),
        )],
    ));
}
