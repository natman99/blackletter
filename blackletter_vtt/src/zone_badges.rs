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

/// The badge's side around its shape, rotated by zone index (the
/// same index-rotation trick as the zone hatch angles): clustered
/// zones (the common case — overlapping fireballs, a wall of
/// auras) fan their chips out instead of stacking every label on
/// the same top edge into one unreadable clump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeSide {
    Top,
    Right,
    Bottom,
    Left,
}

#[must_use]
pub fn badge_side(index: usize) -> BadgeSide {
    match index % 4 {
        0 => BadgeSide::Top,
        1 => BadgeSide::Right,
        2 => BadgeSide::Bottom,
        _ => BadgeSide::Left,
    }
}

/// The chip's anchor (its center): the chip's near edge sits `gap`
/// px out from the shape's edge on `side`, the chip centered along
/// that edge. `half` are the shape's half-extents (x, y),
/// `chip_half` the chip's half size (x, y). Every chip lands fully
/// outside its shape, so the zone's own perimeter stays readable.
#[must_use]
pub fn badge_anchor(center: Vec2, half: Vec2, side: BadgeSide, gap: f32, chip_half: Vec2) -> Vec2 {
    match side {
        BadgeSide::Top => center + Vec2::new(0.0, half.y + gap + chip_half.y),
        BadgeSide::Bottom => center - Vec2::new(0.0, half.y + gap + chip_half.y),
        BadgeSide::Right => center + Vec2::new(half.x + gap + chip_half.x, 0.0),
        BadgeSide::Left => center - Vec2::new(half.x + gap + chip_half.x, 0.0),
    }
}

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

/// How far a colliding chip may be pushed outward along its side
/// normal before we give up (a clump of a dozen zones still reads:
/// the stack is bounded, and the effects sidebar is the fallback
/// list at that density).
const MAX_CHIP_STACK: usize = 8;

/// Axis-aligned rect overlap in world px (center + half-extents).
#[must_use]
fn rects_overlap(a_c: Vec2, a_h: Vec2, b_c: Vec2, b_h: Vec2) -> bool {
    (a_c.x - b_c.x).abs() < a_h.x + b_h.x && (a_c.y - b_c.y).abs() < a_h.y + b_h.y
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
    // Chips already placed this rebuild (world-space center +
    // half-extents): the collision pass reads this so a new chip
    // never lands on top of an earlier one.
    let mut placed: Vec<(Vec2, Vec2)> = Vec::new();
    for (index, view) in mirror.zones.iter().enumerate() {
        let layers = if view.hidden {
            crate::app::DM_LAYER
        } else {
            crate::app::TABLE_LAYER
        };
        let (geom, center) = shape_geom(&view.shape);
        let half = Vec2::new(geom.y, geom.z);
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
        let chip_half = Vec2::new(w / 2.0, CHIP_H / 2.0);
        // The side rotates by zone index (top/right/bottom/left):
        // clustered zones fan their chips around the perimeter
        // instead of stacking every label on one edge (the user's
        // "every badge stuffed into the corner" clump). Then a
        // collision pass pushes a chip outward along its side
        // normal until it clears every chip already placed.
        let side = badge_side(index);
        let normal = match side {
            BadgeSide::Top => Vec2::new(0.0, 1.0),
            BadgeSide::Bottom => Vec2::new(0.0, -1.0),
            BadgeSide::Right => Vec2::new(1.0, 0.0),
            BadgeSide::Left => Vec2::new(-1.0, 0.0),
        };
        let mut anchor = badge_anchor(center, half, side, GAP_ABOVE_EDGE * zoom, chip_half);
        // World-space chip extents (the chip is zoom-compensated:
        // at zoom z it occupies chip_half * z world px).
        let world_half = chip_half * zoom;
        for _ in 0..MAX_CHIP_STACK {
            if placed
                .iter()
                .all(|(pc, ph)| !rects_overlap(anchor, world_half, *pc, *ph))
            {
                break;
            }
            anchor += normal * (CHIP_H + 2.0) * zoom;
        }
        placed.push((anchor, world_half));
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
    use blackletter_protocol::commands::ZoneShape;

    #[test]
    fn badge_label_truncates_with_ellipsis() {
        assert_eq!(badge_label("Spike Growth"), "Spike Growth");
        assert_eq!(badge_label("Wall Of Force Field"), "Wall Of Force\u{2026}");
        assert_eq!(badge_label("Wall Of Force").chars().count(), 13);
    }

    #[test]
    fn badge_sides_rotate_by_index() {
        assert_eq!(badge_side(0), BadgeSide::Top);
        assert_eq!(badge_side(1), BadgeSide::Right);
        assert_eq!(badge_side(2), BadgeSide::Bottom);
        assert_eq!(badge_side(3), BadgeSide::Left);
        // The rotation wraps: a fifth zone starts at the top again.
        assert_eq!(badge_side(4), BadgeSide::Top);
    }

    #[test]
    fn badge_anchor_sits_fully_outside_the_shape() {
        let center = Vec2::new(100.0, 100.0);
        let half = Vec2::new(50.0, 50.0);
        let chip = Vec2::new(40.0, 10.0);
        let gap = 14.0;
        // Top: the chip's bottom edge is gap above the shape's top.
        let a = badge_anchor(center, half, BadgeSide::Top, gap, chip);
        assert_eq!(a, Vec2::new(100.0, 174.0));
        // Bottom / Left mirror it.
        assert_eq!(
            badge_anchor(center, half, BadgeSide::Bottom, gap, chip),
            Vec2::new(100.0, 26.0)
        );
        // 100 - (50 shape half + 14 gap + 40 chip half) = -4.
        assert_eq!(
            badge_anchor(center, half, BadgeSide::Left, gap, chip),
            Vec2::new(-4.0, 100.0)
        );
        // Right: the chip's left edge is gap right of the shape.
        assert_eq!(
            badge_anchor(center, half, BadgeSide::Right, gap, chip),
            Vec2::new(204.0, 100.0)
        );
    }

    #[test]
    fn rect_overlap_is_axis_aligned_and_touch_exclusive() {
        let h = Vec2::new(10.0, 10.0);
        assert!(rects_overlap(Vec2::ZERO, h, Vec2::new(15.0, 0.0), h));
        assert!(!rects_overlap(Vec2::ZERO, h, Vec2::new(20.0, 0.0), h));
        assert!(!rects_overlap(Vec2::ZERO, h, Vec2::new(0.0, 50.0), h));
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
    /// The user's complaint: clustered zones stacked every chip on
    /// the same edge into one clump. Four zones sharing a cell must
    /// land on four different sides, non-overlapping.
    #[test]
    fn clustered_zones_fan_their_badges_out() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.init_resource::<crate::mirror::ZoneMirror>();
        app.init_resource::<crate::theme::ActiveTheme>();
        app.init_resource::<crate::theme::ThemeChanged>();
        app.init_resource::<crate::cam::DmCamera>();
        app.init_resource::<BadgesDirty>();
        app.init_resource::<ZoneFocus>();
        app.insert_resource(crate::theme::UiFonts {
            regular: Handle::default(),
            bold: Handle::default(),
            prose: Handle::default(),
        });
        app.init_resource::<Assets<Mesh>>();
        app.init_resource::<Assets<ColorMaterial>>();
        {
            let mut m = app.world_mut().resource_mut::<crate::mirror::ZoneMirror>();
            for i in 0..4 {
                m.zones.push(crate::mirror::ZoneViewData {
                    id: ZoneId::new_v4(),
                    shape: ZoneShape::Circle {
                        center: (3, 4),
                        radius_ft: 5,
                    },
                    role: crate::zone_render::ZoneRole::Hazard,
                    label: format!("Zone {i}"),
                    hidden: false,
                    caster: None,
                });
            }
        }
        app.add_systems(Update, sync_zone_badges);
        app.update();
        app.update();
        let mut q = app.world_mut().query::<&ZoneBadge>();
        let centers: Vec<Vec2> = q
            .iter(app.world())
            .filter(|b| !b.remove)
            .map(|b| b.center)
            .collect();
        assert_eq!(centers.len(), 4);
        // No two chips overlap (world-space rects).
        for (i, a) in centers.iter().enumerate() {
            for b in centers[i + 1..].iter() {
                assert!(
                    !rects_overlap(*a, Vec2::new(60.0, 10.0), *b, Vec2::new(60.0, 10.0)),
                    "chips {i} and {} overlap: {a:?} vs {b:?}",
                    i + 1
                );
            }
        }
        // They spread around the shape: distinct x AND y (a stack on
        // one edge would share x).
        let xs: Vec<f32> = centers.iter().map(|c| c.x).collect();
        let ys: Vec<f32> = centers.iter().map(|c| c.y).collect();
        assert!(
            xs.windows(2).any(|w| w[0] != w[1]),
            "badges share one column"
        );
        assert!(ys.windows(2).any(|w| w[0] != w[1]), "badges share one row");
        println!("fan: {centers:?}");
    }
}
