//! Zone badges (Typeset Ledger): the clickable tag every placed
//! zone carries, pinned to its top edge. The badge is the zone's
//! handle — it names the effect, marks its tether state, and (when
//! selected) grows a `×` remove chip. It is NOT a child of the zone
//! quad: the quad is non-uniformly scaled (its aspect follows the
//! shape), which would shear the text. Badges are siblings,
//! zoom-compensated (scale = camera zoom) so the chip and its 1px
//! casing stay screen-constant at every zoom — the same razor-sharp
//! rule the shaders follow, applied to chrome.
//!
//! Hit-testing is geometric (the table's press-vs-release rule):
//! the badge stores its world-space rect, and `click_actions` tests
//! the cursor against it before the token/ground cases. Picking is
//! deliberately not used here — it fires on release, which is the
//! double-fire trap the token clicks already documented.

use bevy::prelude::*;

use blackletter_protocol::ids::ZoneId;

use crate::grammar::z;
use crate::mirror::ZoneMirror;
use crate::theme::ActiveTheme;
use crate::zone_render::{ZoneRole, shape_geom};
use bevy::camera::visibility::RenderLayers;

/// The selected zone (the badge click's state). Cockpit-only: the
/// selection drives the badge's accent border, the `×` chip, the
/// Delete/Backspace remove, and (Step 3+) the tether drag origin.
/// Cleared when the zone ends.
#[derive(Resource, Default)]
pub struct ZoneFocus(pub Option<ZoneId>);

/// Marks a badge entity. `hit` is the world-space rect (center +
/// half-extents, zoom-compensated at spawn); `zone` is what it
/// tags; `remove` marks the `×` chip (click ends the zone) vs the
/// label chip (click selects).
#[derive(Component)]
pub struct ZoneBadge {
    pub zone: ZoneId,
    pub remove: bool,
    pub center: Vec2,
    pub half: Vec2,
}

/// Set by anything that changes the zone set (mirror bodies, theme
/// swap) and consumed by `sync_zone_badges` — the same event-driven
/// discipline as `PreviewChanged` (zero idle redraw).
#[derive(Resource, Default)]
pub struct BadgesDirty(pub bool);

/// Chip metrics in SCREEN px (zoom-compensated at spawn): the chip
/// keeps this size at every zoom.
const CHIP_H: f32 = 20.0;
const CHIP_PAD: f32 = 9.0;
const CHAR_W: f32 = 7.4;
const GAP_ABOVE_EDGE: f32 = 14.0;
const CHIP_GAP: f32 = 6.0;
const REMOVE_W: f32 = 22.0;

/// Truncate a zone label for the chip (corpus names run long; the
/// full name lives in the log and the effects sidebar).
#[must_use]
pub fn badge_label(label: &str) -> String {
    if label.chars().count() <= 14 {
        return label.to_string();
    }
    // Trim the cut before the ellipsis so a word break mid-label
    // never leaves a dangling space before the glyph.
    let cut: String = label.chars().take(14).collect();
    format!("{}\u{2026}", cut.trim_end())
}

/// Rebuild all badges when the zone set, theme, or zoom changed.
/// Zoom is read from the DM camera (badges are DM-cockpit chrome;
/// the player window's zones get badges with the player-client pass).
pub fn sync_zone_badges(
    mut dirty: ResMut<BadgesDirty>,
    mirror: Res<ZoneMirror>,
    theme: Res<ActiveTheme>,
    theme_changed: Res<crate::theme::ThemeChanged>,
    fonts: Res<crate::theme::UiFonts>,
    cam: Res<crate::cam::DmCamera>,
    focus: Res<ZoneFocus>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    existing: Query<Entity, With<ZoneBadge>>,
    mut last_zoom: Local<f32>,
) {
    // Zoom changes the zoom-compensated scale, so a zoom step must
    // rebuild too (cheap: a handful of chips, only on the step). A
    // theme swap re-skins every chip (strict rubrication: no badge
    // keeps a stale palette).
    if (cam.zoom - *last_zoom).abs() > 1e-4 {
        *last_zoom = cam.zoom;
        dirty.0 = true;
    }
    if theme_changed.0 {
        dirty.0 = true;
    }
    if !dirty.0 {
        return;
    }
    dirty.0 = false;
    for e in existing.iter() {
        commands.entity(e).despawn();
    }
    let zoom = cam.zoom;
    let p = &theme.palette;
    for (index, view) in mirror.zones.iter().enumerate() {
        let layers = if view.hidden {
            crate::app::DM_LAYER
        } else {
            crate::app::TABLE_LAYER
        };
        let (_geom, center) = shape_geom(&view.shape);
        let half_y = shape_half_y(&view.shape);
        // The chip rides the shape's top edge, screen-constant.
        let anchor = center + Vec2::new(0.0, half_y + GAP_ABOVE_EDGE * zoom);
        let selected = focus.0 == Some(view.id);
        let tethered = view.caster.is_some();
        // Semantic border: the zone's role color; selection
        // overrides to accent (the grammar's selection voice), and
        // a tethered zone carries a leading ring glyph in the text.
        // Same role->color mapping as the zone material (the badge
        // and its zone speak with one voice).
        let role_col = match view.role {
            ZoneRole::Terrain => p.warning,
            ZoneRole::Hazard => p.danger,
            ZoneRole::Control | ZoneRole::Aura => p.arcane,
            ZoneRole::Neutral => theme.map_tokens.aoe_stroke,
        };
        let border = if selected { p.accent } else { role_col };
        let text = if tethered {
            format!("\u{25ce} {}", badge_label(&view.label))
        } else {
            badge_label(&view.label)
        };
        let w = (CHIP_PAD * 2.0 + text.chars().count() as f32 * CHAR_W).max(30.0);
        spawn_chip(
            &mut commands,
            &mut meshes,
            &mut materials,
            &fonts,
            anchor,
            Vec2::new(w / 2.0, CHIP_H / 2.0),
            zoom,
            border,
            p,
            &text,
            layers.clone(),
            ZoneBadge {
                zone: view.id,
                remove: false,
                center: anchor,
                half: Vec2::new(w / 2.0, CHIP_H / 2.0) * zoom,
            },
        );
        // The remove chip only exists while the zone is selected
        // (progressive disclosure: the board never grows a field of
        // `x`s).
        if selected {
            let rc = anchor + Vec2::new((w / 2.0 + CHIP_GAP + REMOVE_W / 2.0) * zoom, 0.0);
            spawn_chip(
                &mut commands,
                &mut meshes,
                &mut materials,
                &fonts,
                rc,
                Vec2::new(REMOVE_W / 2.0, CHIP_H / 2.0),
                zoom,
                p.danger,
                p,
                "\u{d7}",
                layers,
                ZoneBadge {
                    zone: view.id,
                    remove: true,
                    center: rc,
                    half: Vec2::new(REMOVE_W / 2.0, CHIP_H / 2.0) * zoom,
                },
            );
        }
        let _ = index;
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_chip(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
    fonts: &crate::theme::UiFonts,
    center: Vec2,
    half: Vec2,
    zoom: f32,
    border_rgb: blackletter_theme::Rgb,
    p: &blackletter_theme::Palette,
    text: &str,
    layers: RenderLayers,
    badge: ZoneBadge,
) {
    // Three stacked rects (the ledger casing grammar): 1px bg
    // knock-out casing, 1px semantic border, flat fill. Zoom-
    // compensated: every dimension multiplies by `zoom`, so the
    // chip renders at its screen-px metrics at any camera scale.
    let z_scale = Vec3::splat(zoom);
    let casing = Rectangle::new(half.x * 2.0 + 2.0, half.y * 2.0 + 2.0);
    let border = Rectangle::new(half.x * 2.0, half.y * 2.0);
    let fill = Rectangle::new(half.x * 2.0 - 2.0, half.y * 2.0 - 2.0);
    // The border entity is the chip's root (it carries the ZoneBadge
    // hit rect); casing/fill/text are its children, so despawning
    // the chip takes the whole stack (Bevy 0.20 despawn is
    // subtree-deep).
    commands
        .spawn((
            Mesh2d(meshes.add(border)),
            MeshMaterial2d(materials.add(ColorMaterial::from(
                crate::chrome::col(border_rgb).with_alpha(0.95),
            ))),
            Transform::from_xyz(center.x, center.y, z::ZONE_BADGES).with_scale(z_scale),
            layers.clone(),
            badge,
            bevy::picking::Pickable::IGNORE,
        ))
        .with_children(|parent| {
            parent.spawn((
                Mesh2d(meshes.add(casing)),
                MeshMaterial2d(materials.add(ColorMaterial::from(crate::chrome::col(p.bg)))),
                Transform::from_xyz(0.0, 0.0, -0.05),
                layers.clone(),
                bevy::picking::Pickable::IGNORE,
            ));
            parent.spawn((
                Mesh2d(meshes.add(fill)),
                MeshMaterial2d(materials.add(ColorMaterial::from(
                    crate::chrome::col(p.surface_alt).with_alpha(0.92),
                ))),
                Transform::from_xyz(0.0, 0.0, 0.05),
                layers.clone(),
                bevy::picking::Pickable::IGNORE,
            ));
            parent.spawn((
                Text2d(text.to_string()),
                TextFont {
                    font: fonts.regular.clone().into(),
                    font_size: FontSize::Px(12.0),
                    ..default()
                },
                TextColor(crate::chrome::col(p.text)),
                Transform::from_xyz(0.0, -1.0, 0.1),
                layers,
                bevy::picking::Pickable::IGNORE,
            ));
        });
}

/// Half-extent (world px) of a shape along y — the badge anchor.
#[must_use]
fn shape_half_y(shape: &blackletter_protocol::commands::ZoneShape) -> f32 {
    let (geom, _) = shape_geom(shape);
    geom.z
}

/// Hit test: is `world_px` inside a badge rect? Returns the badge's
/// zone, whether the `×` chip was hit, and the chip's center (the
/// tether drag's origin — the drag starts from the badge, not the
/// cursor, so the hairline reads as growing out of the zone). The
/// scan prefers the remove chip (it overlaps no label, but selection
/// order keeps the rule obvious).
#[must_use]
pub fn badge_hit(badges: &Query<&ZoneBadge>, world_px: Vec2) -> Option<(ZoneId, bool, Vec2)> {
    let mut hit: Option<(ZoneId, bool, Vec2)> = None;
    for b in badges.iter() {
        if (world_px.x - b.center.x).abs() <= b.half.x
            && (world_px.y - b.center.y).abs() <= b.half.y
        {
            // Remove chips win ties by construction (they are
            // spawned after labels and never overlap them).
            if hit.is_none() || b.remove {
                hit = Some((b.zone, b.remove, b.center));
            }
        }
    }
    hit
}

/// Delete/Backspace ends the selected zone (the keyboard twin of
/// the `×` chip; `q` remains the hover-based end).
pub fn delete_selected_zone(
    mode: Res<crate::input::InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<ZoneFocus>,
    session: Res<crate::session::LocalSession>,
) {
    if *mode != crate::input::InputMode::Table {
        return;
    }
    if !(keys.just_pressed(KeyCode::Delete) || keys.just_pressed(KeyCode::Backspace)) {
        return;
    }
    let Some(zone) = focus.0 else { return };
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        blackletter_protocol::commands::ClientCommand {
            op_id: blackletter_protocol::ids::OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: blackletter_protocol::commands::CommandPayload::EndZone { zone },
        },
    ));
}

/// The click-path state for badges + tether drags, bundled into one
/// `SystemParam` (Bevy's SystemParam tuple impls top out at 16 —
/// `click_actions` was at the ceiling once the tether landed).
#[derive(bevy::ecs::system::SystemParam)]
pub struct ZoneClickState<'w, 's> {
    pub badges: Query<'w, 's, &'static ZoneBadge>,
    pub zone_focus: ResMut<'w, ZoneFocus>,
    pub badges_dirty: ResMut<'w, BadgesDirty>,
    pub tether: ResMut<'w, crate::tether::TetherDrag>,
}

/// Cursor window-px -> world px (the inverse of the camera
/// projection; `window_px_to_cell` floors this to a cell).
#[must_use]
pub fn window_px_to_world(cx: f32, cy: f32, w: f32, h: f32, center: Vec2, zoom: f32) -> Vec2 {
    Vec2::new(
        center.x + (cx - w / 2.0) * zoom,
        center.y - (cy - h / 2.0) * zoom,
    )
}

pub struct ZoneBadgesPlugin;

impl Plugin for ZoneBadgesPlugin {
    fn build(&self, app: &mut App) {
        // The frame pipeline (app.rs) orders `sync_zone_badges`
        // after the mirror + theme systems; the plugin only owns the
        // resources and the keyboard twin.
        app.init_resource::<ZoneFocus>()
            .init_resource::<BadgesDirty>()
            .add_systems(
                Update,
                delete_selected_zone.run_if(crate::input::dm_owns_keyboard),
            );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::CELL_PX;

    #[test]
    fn badge_label_truncates_with_ellipsis() {
        assert_eq!(badge_label("Spike Growth"), "Spike Growth");
        assert_eq!(badge_label("Wall Of Force Field"), "Wall Of Force\u{2026}");
        assert_eq!(badge_label("Wall Of Force").chars().count(), 13);
    }

    #[test]
    fn window_px_to_world_inverts_the_cell_floor() {
        // Window center maps to the camera center; a cursor half a
        // cell right of center sits half a cell right in world px.
        let w = window_px_to_world(400.0, 300.0, 800.0, 600.0, Vec2::new(100.0, 50.0), 1.0);
        assert_eq!(w, Vec2::new(100.0, 50.0));
        let w = window_px_to_world(425.0, 300.0, 800.0, 600.0, Vec2::new(0.0, 0.0), 2.0);
        assert_eq!(w, Vec2::new(50.0, 0.0));
        // The cell floor agrees with input's own helper.
        let cell = blackletter_table::grid::Pos(
            (w.x / CELL_PX).floor() as i32,
            (w.y / CELL_PX).floor() as i32,
        );
        assert_eq!(cell, blackletter_table::grid::Pos(1, 0));
    }
}
