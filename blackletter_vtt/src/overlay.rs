//! Map overlays with the plan §3.7 cartographic language: tactical
//! paths, token rings, and (later) AoE borders carry a 1px solid
//! `bg` outer knock-out stroke — the *casing* — so overlays stay
//! legible over busy painted textures; floating readouts sit in
//! solid `surface_alt` pills with a 1px `border_strong` rule.
//!
//! The casing for sprites is a `bg` quad 2px larger, one z behind
//! the fill (no shadows, per plan). AoE rendering does not exist
//! yet; when it lands it reuses `cased_quad` with the `aoe_fill`/
//! `aoe_stroke` tokens.

use std::collections::HashMap;

use bevy::prelude::*;
use bevy::ui::{BackgroundColor, BorderColor, UiTargetCamera};

use crate::chrome::{TableCameras, col};
use crate::input::{MovePreview, Selection};
use crate::mirror::{CELL_PX, TokenView};
use bevy::window::PrimaryWindow;
use crate::theme::ActiveTheme;

/// A cased quad (plan §3.7): `fill` at `size` with a 1px `bg`
/// knock-out stroke — a `bg` quad 2px larger, 1 z behind, as a
/// child (children inherit the transform, so callers set the
/// parent's position once).
#[must_use]
pub fn cased_quad(size: Vec2, fill: Color, bg: Color) -> impl Bundle {
    (
        Sprite::from_color(fill, size),
        children![(
            Sprite::from_color(bg, size + Vec2::splat(2.0)),
            Transform::from_xyz(0.0, 0.0, -1.0),
        )],
    )
}

/// Marks the selection ring (rebuilt when the selection changes).
#[derive(Component)]
pub struct SelectionRing;

/// Ring the selected token: `token_ring` fill around the token body,
/// `bg` casing outside it. Behind the token (z -0.5) so the token
/// body covers the ring's interior.
pub fn draw_selection(
    selection: Res<Selection>,
    mut last: Local<Option<blackletter_protocol::ids::TokenId>>,
    theme: Res<ActiveTheme>,
    tokens: Query<(&TokenView, &Transform)>,
    mut commands: Commands,
) {
    if *last == selection.token && !theme.is_changed() {
        return;
    }
    *last = selection.token;
    commands.despawn_all::<With<SelectionRing>>();
    let Some(sel) = selection.token else { return };
    let Some((_, t)) = tokens.iter().find(|(v, _)| v.id == sel) else { return };
    let p = &theme.palette;
    let m = &theme.map_tokens;
    let size = Vec2::splat(CELL_PX * 0.8 + 6.0);
    commands.spawn((
        cased_quad(size, col(m.token_ring), col(p.bg)),
        // Behind the token body (z 0): the ring reads as an outline.
        Transform::from_translation(t.translation + Vec3::new(0.0, 0.0, -0.5)),
        SelectionRing,
        // DM-side: the selection is the DM's hover state, not table
        // content — the player window must not show what the DM has
        // selected (infosec: selection is not client-sent state).
        crate::DM_LAYER,
    ));
}


/// Marks a readout pill UI root, bound to its window + camera.
#[derive(Component)]
pub struct ReadoutPill {
    pub window: Entity,
}

/// Marks the pill's text node (a child of the root: the root's
/// marker does not cover children, so text updates need their own
/// handle).
#[derive(Component)]
pub struct ReadoutText;

/// The floating readout pill (plan §3.7), one per window: follows
/// that window's cursor, in a solid `surface_alt` pill with a 1px
/// `border_strong` rule.
///
/// Infosec (plan's visibility model — the pill obeys what each
/// viewer is allowed to know):
/// - **DM pill:** hovered cell always, live path cost, selected
///   token's true label + HP.
/// - **Player pill:** hovered cell only when explored (coords over
///   unexplored fog would leak the shape of unsurveyed space);
///   selected token's label + HP obey the decoy mask. No path
///   preview: that is DM hover state.
///
/// The label string doubles as the change key: the pill rebuilds
/// only when its text actually changes; position follows the cursor
/// with one Node write per frame.
pub fn readout_pill(
    windows: Query<(Entity, &Window)>,
    dm_window: Query<Entity, With<PrimaryWindow>>,
    cams: Query<(&Transform, &Projection)>,
    preview: Res<MovePreview>,
    selection: Res<Selection>,
    tokens: Query<(&TokenView, &Transform)>,
    fog: Res<crate::fog::FogState>,
    theme: Res<ActiveTheme>,
    table_cams: Res<TableCameras>,
    mut commands: Commands,
    mut pills: Query<(Entity, &ReadoutPill, &mut Node)>,
    mut texts: Query<&mut Text, With<ReadoutText>>,
    pill_children: Query<&Children, With<ReadoutPill>>,
    // (window entity, label) last shown, per pill slot.
    mut shown: Local<HashMap<Entity, (String, Entity)>>,
) {
    let dm_win = dm_window.single().ok();
    let p = &theme.palette;

    for (win, window) in windows.iter() {
        let is_dm = Some(win) == dm_win;
        let cam = if is_dm { Some(table_cams.dm) } else { table_cams.player };
        // No camera for this window (player window closed): skip.
        let Some(cam) = cam else { continue };
        let Ok((xf, proj)) = cams.get(cam) else { continue };
        let Projection::Orthographic(ortho) = proj else { continue };
        let Some(cursor) = window.cursor_position() else {
            // Cursor outside this window: drop its pill.
            for (e, pill, _) in pills.iter() {
                if pill.window == win {
                    commands.entity(e).despawn();
                }
            }
            shown.remove(&win);
            continue;
        };
        let size = window.size();
        let cell = crate::input::window_px_to_cell(
            cursor.x,
            cursor.y,
            size.x,
            size.y,
            xf.translation.xy(),
            ortho.scale,
        );

        let mut label = String::new();
        if is_dm {
            label.push_str(&format!("{}, {}", cell.0, cell.1));
            if preview.path.len() > 1 {
                let over = preview.cost_ft > crate::input::SPEED_FT;
                label.push_str(&format!(
                    " \u{b7} {} ft{}",
                    preview.cost_ft,
                    if over { "!" } else { "" }
                ));
            }
            if let Some(sel) = selection.token {
                if let Some((view, _)) = tokens.iter().find(|(v, _)| v.id == sel) {
                    label.push_str(&format!(
                        " \u{b7} {} {}/{}",
                        view.label, view.hp_current, view.hp_max
                    ));
                }
            }
        } else {
            // Player infosec: coords only over explored cells; no
            // DM hover state. Selection is DM-side state in this
            // local app (one shared world): a real player client
            // would have its own selection, so until per-window
            // selection lands, the player pill shows none.
            if !fog.is_fogged(cell) {
                label.push_str(&format!("{}, {}", cell.0, cell.1));
            }
        }

        // Existing pill for this window? Update position; rebuild
        // text only when the label changed.
        let existing = pills
            .iter()
            .find(|(_, pill, _)| pill.window == win)
            .map(|(e, _, _)| e);
        if let Some(e) = existing {
            if let Ok((_, _, mut node)) = pills.get_mut(e) {
                node.left = Val::Px(cursor.x + 14.0);
                node.top = Val::Px(cursor.y + 18.0);
            }
            let stale = shown.get(&win).is_none_or(|(last, _)| *last != label);
            if label.is_empty() {
                commands.entity(e).despawn();
                shown.remove(&win);
            } else if stale {
                // The Text node is a CHILD of the pill root: walk
                // the children to find it.
                if let Ok(children) = pill_children.get(e) {
                    for child in children.iter() {
                        if let Ok(mut t) = texts.get_mut(child) {
                            *t = Text::new(label.clone());
                        }
                    }
                }
                shown.insert(win, (label, e));
            }
            continue;
        }
        if label.is_empty() {
            continue;
        }
        let e = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(cursor.x + 14.0),
                    top: Val::Px(cursor.y + 18.0),
                    padding: UiRect::axes(Val::Px(7.0), Val::Px(3.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(col(p.surface_alt)),
                BorderColor::all(col(p.border_strong)),
                UiTargetCamera(cam),
                ReadoutPill { window: win },
                bevy::picking::Pickable::IGNORE,
                children![(
                    Text::new(label.clone()),
                    TextFont { font_size: FontSize::Px(12.0), ..default() },
                    TextColor(col(p.text)),
                    ReadoutText,
                )],
            ))
            .id();
        shown.insert(win, (label, e));
    }
}
