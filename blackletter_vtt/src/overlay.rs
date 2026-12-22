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

use bevy::prelude::*;
use bevy::ui::{BackgroundColor, BorderColor, UiTargetCamera};

use blackletter_table::grid::Pos;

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
        crate::TABLE_LAYER,
    ));
}

/// Marks the readout pill UI root.
#[derive(Component)]
pub struct ReadoutPill;

/// What the pill currently shows; rebuild on any part changing.
/// `pub(crate)`: the `Local<...>` param leaks it into the system
/// signature (same as `chrome::RailPlan`).
#[derive(Default, PartialEq)]
pub(crate) struct ReadoutShown {
    hover: Option<Pos>,
    cost_ft: u32,
    path_len: usize,
    selected: Option<blackletter_protocol::ids::TokenId>,
    theme: String,
}

/// The floating readout pill (plan §3.7): follows the DM cursor,
/// showing the hovered cell, the live path cost, and the selected
/// token's label + HP — in a solid `surface_alt` pill with a 1px
/// `border_strong` rule. DM-side only (hover is DM state), targeted
/// at the cockpit camera.
pub fn readout_pill(
    primary: Query<&Window, With<PrimaryWindow>>,
    preview: Res<MovePreview>,
    selection: Res<Selection>,
    tokens: Query<(&TokenView, &Transform)>,
    theme: Res<ActiveTheme>,
    cams: Res<TableCameras>,
    live: Query<(), With<Camera>>,
    mut shown: Local<ReadoutShown>,
    mut commands: Commands,
    pills: Query<(Entity, &Children), With<ReadoutPill>>,
    mut nodes: Query<&mut Node, With<ReadoutPill>>,
) {
    // Content: what the pill would say this frame.
    let Ok(window) = primary.single() else { return };
    let cursor = window.cursor_position();
    let hover = preview.hover;
    let content_changed = shown.hover != hover
        || shown.cost_ft != preview.cost_ft
        || shown.path_len != preview.path.len()
        || shown.selected != selection.token
        || shown.theme != theme.name;
    let Some(cursor) = cursor else {
        // Cursor left the cockpit: hide the pill.
        for (e, _) in pills.iter() {
            commands.entity(e).despawn();
        }
        *shown = ReadoutShown::default();
        return;
    };
    if live.get(cams.dm).is_err() {
        return; // cockpit closed: nowhere to render
    }

    // Follow the cursor every frame (cheap: one Node write).
    for mut node in nodes.iter_mut() {
        node.left = Val::Px(cursor.x + 14.0);
        node.top = Val::Px(cursor.y + 18.0);
    }

    if !content_changed {
        return;
    }
    *shown = ReadoutShown {
        hover,
        cost_ft: preview.cost_ft,
        path_len: preview.path.len(),
        selected: selection.token,
        theme: theme.name.to_string(),
    };

    // Rebuild the pill wholesale.
    for (e, _) in pills.iter() {
        commands.entity(e).despawn();
    }
    let mut label = String::new();
    if let Some(h) = hover {
        label.push_str(&format!("{}, {}", h.0, h.1));
    }
    if preview.path.len() > 1 {
        let over = preview.cost_ft > crate::input::SPEED_FT;
        label.push_str(&format!(" \u{b7} {} ft{}", preview.cost_ft, if over { "!" } else { "" }));
    }
    if let Some(sel) = selection.token {
        if let Some((view, _)) = tokens.iter().find(|(v, _)| v.id == sel) {
            label.push_str(&format!(
                " \u{b7} {} {}/{}",
                view.label, view.hp_current, view.hp_max
            ));
        }
    }
    if label.is_empty() {
        return;
    }
    let p = &theme.palette;
    commands.spawn((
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
        UiTargetCamera(cams.dm),
        ReadoutPill,
        bevy::picking::Pickable::IGNORE,
        children![(
            Text::new(label),
            TextFont { font_size: FontSize::Px(12.0), ..default() },
            TextColor(col(p.text)),
        )],
    ));
}
