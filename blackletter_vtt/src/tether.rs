//! Concentration tethers (Typeset Ledger): the caster<->zone link
//! made visible and manipulable.
//!
//! Two halves, one module:
//!
//! * **The drag** (this pass): press a zone badge, move past a small
//!   threshold, and a dashed `arcane` hairline trails the cursor —
//!   the grammar's "dashed = projected/magical". Drop on a token
//!   (map body or the initiative rail's row) and the actor's
//!   `LinkZone` command tethers the zone to that caster; drop
//!   anywhere else cancels. A press that never crosses the threshold
//!   is a plain badge click (selection), so one gesture carries both
//!   intents without a modifier key.
//! * **The standing tether** (Step 5): a dashed hairline between a
//!   caster and each zone riding their concentration, drawn only
//!   while hovering the caster, the zone's badge, or the tether
//!   itself — the board never turns into spaghetti.
//!
//! The hairline is 1px (`grammar::HAIRLINE`) with the universal 1px
//! `bg` knock-out casing, drawn in world space so it stays pinned to
//! the board on pan, and zoom-compensated so it never thickens.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;

use blackletter_protocol::ids::{TokenId, ZoneId};

use crate::grammar::z;
use crate::mirror::CELL_PX;
use crate::zone_badges::{ZoneBadge, window_px_to_world};
use bevy::ui::{ComputedNode, UiGlobalTransform};

/// The live tether drag. `armed` is a badge press that has not yet
/// crossed the movement threshold (still ambiguous: click vs drag);
/// `dragging` is the committed drag. Cockpit-only state.
#[derive(Resource, Default)]
pub struct TetherDrag {
    pub zone: Option<ZoneId>,
    pub origin: Vec2,
    pub start_px: Vec2,
    pub dragging: bool,
}

/// Set while a tether preview exists so the renderer despawns on the
/// next change (zero-idle: no per-frame rebuild).
#[derive(Resource, Default)]
pub struct TetherPreviewDirty(pub bool);

/// Marks the preview quads (despawned wholesale on change).
#[derive(Component)]
pub struct TetherPreviewQuad;

/// Marks the drop-target reticle (the ring around a candidate caster).
#[derive(Component)]
pub struct TetherDropReticle;

/// Movement (window px) that turns a badge press into a drag. Below
/// it, the release is a click — the same slop budget as a desktop
/// drag-and-drop.
const DRAG_THRESHOLD_PX: f32 = 6.0;

/// Dash rhythm for the tether hairline (screen px at zoom 1): 6 on,
/// 4 off — the same rhythm the movement path's over-limit dashes
/// use, so "dashed" reads identically across gizmos.
const DASH_ON_PX: f32 = 6.0;
const DASH_OFF_PX: f32 = 4.0;

/// Where a release lands: a token on the map, a token's row in the
/// initiative rail, or nothing (cancel).
#[derive(Debug, PartialEq, Eq)]
pub enum DropTarget {
    Map(TokenId),
    Rail(TokenId),
    Cancel,
}

#[must_use]
pub fn drop_target(on_map: Option<TokenId>, on_rail: Option<TokenId>) -> DropTarget {
    // The map body wins if both somehow match (the rail sits outside
    // the table band, so they cannot overlap in practice; the order
    // just makes the rule explicit).
    if let Some(t) = on_map {
        DropTarget::Map(t)
    } else if let Some(t) = on_rail {
        DropTarget::Rail(t)
    } else {
        DropTarget::Cancel
    }
}

/// Badge press arms the drag (called from `click_actions`, which
/// already owns the press + geometry).
pub fn arm_drag(drag: &mut TetherDrag, zone: ZoneId, origin: Vec2, cursor_px: Vec2) {
    drag.zone = Some(zone);
    drag.origin = origin;
    drag.start_px = cursor_px;
    drag.dragging = false;
}

/// Track the pointer: cross the threshold and the drag commits (the
/// hairline appears). Runs every frame while armed — cheap, and the
/// only per-frame work is a float compare until the threshold trips.
pub fn track_drag(
    mut drag: ResMut<TetherDrag>,
    mut dirty: ResMut<TetherPreviewDirty>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    if drag.zone.is_none() {
        return;
    }
    // Released before this system saw the release: `release_drag`
    // (ordered after) owns the outcome; nothing to do.
    if !buttons.pressed(MouseButton::Left) {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let Some(px) = window.cursor_position() else {
        return;
    };
    if !drag.dragging && (px - drag.start_px).length() > DRAG_THRESHOLD_PX {
        drag.dragging = true;
    }
    // While dragging, the hairline follows the cursor: mark dirty on
    // any movement (the only per-frame cost is a rebuild of a
    // handful of dash quads, and only while a drag is live).
    if drag.dragging && px != drag.start_px {
        drag.start_px = px;
        dirty.0 = true;
    }
}

/// Release resolves the gesture: a committed drag drops (LinkZone on
/// a token, cancel elsewhere); an uncommitted press is the plain
/// badge click `click_actions` already applied.
pub fn release_drag(
    mut drag: ResMut<TetherDrag>,
    mut dirty: ResMut<TetherPreviewDirty>,
    buttons: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    rail_rows: Query<(&ComputedNode, &UiGlobalTransform, &crate::chrome::InitRow)>,
    session: Res<crate::session::LocalSession>,
) {
    if !buttons.just_released(MouseButton::Left) || drag.zone.is_none() {
        return;
    }
    let Some(zone) = drag.zone else {
        return;
    };
    let committed = drag.dragging;
    drag.zone = None;
    drag.dragging = false;
    if !committed {
        return;
    }
    dirty.0 = true;
    let Ok(window) = windows.single() else {
        return;
    };
    let Some(px) = window.cursor_position() else {
        return;
    };
    // Map body under the cursor (geometric, cell-grained — the same
    // hit rule as token clicks).
    let world = window_px_to_world(
        px.x,
        px.y,
        window.width(),
        window.height(),
        cam.center,
        cam.zoom,
    );
    let cell = crate::mirror::world_to_cell(Vec3::new(world.x, world.y, 0.0));
    let on_map = tokens
        .iter()
        .find(|(_, t)| crate::mirror::world_to_cell(t.translation) == cell)
        .map(|(v, _)| v.id);
    // Rail row under the cursor: the UI picking backend's own rule
    // (`ComputedNode::contains_point` against the physical cursor).
    let scale = window.scale_factor();
    let phys = Vec2::new(px.x * scale, px.y * scale);
    let on_rail = rail_rows
        .iter()
        .find(|(node, xform, _)| node.contains_point(**xform, phys))
        .map(|(_, _, row)| row.0);
    match drop_target(on_map, on_rail) {
        DropTarget::Cancel => {}
        DropTarget::Map(token) | DropTarget::Rail(token) => {
            session.send(crate::session::SessionIn::Command(
                session.dm_session,
                blackletter_protocol::commands::ClientCommand {
                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: blackletter_protocol::commands::CommandPayload::LinkZone {
                        zone,
                        caster: token,
                    },
                },
            ));
        }
    }
}

/// Draw the drag hairline: a dashed `arcane` 1px line with the
/// universal 1px `bg` casing, from the badge's zone to the cursor,
/// plus a drop reticle on the candidate caster under the cursor.
/// Rebuilt only while the drag moves (the dirty flag), despawned on
/// release/cancel.
pub fn draw_tether_preview(
    drag: Res<TetherDrag>,
    theme: Res<crate::theme::ActiveTheme>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut dirty: ResMut<TetherPreviewDirty>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    badges: Query<(&ZoneBadge, &Transform)>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
) {
    // Despawn first: the preview is either up or not.
    if !dirty.0 {
        return;
    }
    dirty.0 = false;
    commands.despawn_all::<With<TetherPreviewQuad>>();
    commands.despawn_all::<With<TetherDropReticle>>();
    let Some(zone) = drag.zone else {
        return;
    };
    if !drag.dragging {
        return;
    }
    let Ok(window) = windows.single() else {
        return;
    };
    let Some(px) = window.cursor_position() else {
        return;
    };
    let zoom = cam.zoom;
    let cursor_world = window_px_to_world(
        px.x,
        px.y,
        window.width(),
        window.height(),
        cam.center,
        zoom,
    );
    // The line starts at the zone's own anchor (the badge's zone),
    // not the badge chip: the tether names the zone, and the chip
    // moves with zoom.
    let Some((_, xform)) = badges.iter().find(|(b, _)| b.zone == zone && !b.remove) else {
        return;
    };
    let from = xform.translation.xy();
    let p = &theme.palette;
    let arcane = crate::chrome::col(p.arcane).with_alpha(0.9);
    let casing = crate::chrome::col(p.bg);
    let d = cursor_world - from;
    let len = d.length();
    if len < 1.0 {
        return;
    }
    let angle = d.y.atan2(d.x);
    let dir = d / len;
    // Zoom-compensated dash rhythm: the dashes stay 6/4 SCREEN px at
    // any zoom (the hairline rule the badges follow).
    let on = DASH_ON_PX * zoom;
    let off = DASH_OFF_PX * zoom;
    let step = on + off;
    let core = crate::grammar::HAIRLINE_PX * zoom;
    let n = (len / step).ceil().max(1.0) as usize;
    for k in 0..n {
        let t = (k as f32 + 0.5) * step;
        if t > len {
            break;
        }
        let at = from + dir * t;
        let seg = on.min(len - t + on).max(1.0);
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(seg + 2.0 * zoom, core + 2.0 * zoom))),
            MeshMaterial2d(materials.add(ColorMaterial::from(casing))),
            Transform::from_xyz(at.x, at.y, z::SIGHTLINES)
                .with_rotation(Quat::from_rotation_z(angle)),
            TetherPreviewQuad,
            crate::app::DM_LAYER,
        ));
        commands.spawn((
            Mesh2d(meshes.add(Rectangle::new(seg, core))),
            MeshMaterial2d(materials.add(ColorMaterial::from(arcane))),
            Transform::from_xyz(at.x, at.y, z::SIGHTLINES + 0.1)
                .with_rotation(Quat::from_rotation_z(angle)),
            TetherPreviewQuad,
            crate::app::DM_LAYER,
        ));
    }
    // Drop reticle: a 1px arcane ring on the candidate caster under
    // the cursor (the same annulus idiom as pings), so the drop
    // target is unmistakable before release.
    let cell = crate::mirror::world_to_cell(Vec3::new(cursor_world.x, cursor_world.y, 0.0));
    if let Some((_, t)) = tokens
        .iter()
        .find(|(_, t)| crate::mirror::world_to_cell(t.translation) == cell)
    {
        let r = CELL_PX * 0.55 * zoom;
        let ring = meshes.add(bevy::mesh::primitives::AnnulusMeshBuilder::new(
            r,
            r + crate::grammar::HAIRLINE_PX * zoom,
            48,
        ));
        commands.spawn((
            Mesh2d(ring),
            MeshMaterial2d(materials.add(ColorMaterial::from(arcane))),
            Transform::from_xyz(t.translation.x, t.translation.y, z::SIGHTLINES + 0.2),
            TetherDropReticle,
            crate::app::DM_LAYER,
        ));
    }
}

/// The tethers currently worth drawing (zone ids): non-empty only
/// while the cursor rests on a caster (map body or rail row), a
/// tethered zone's badge, or a tether line itself. Hover-gated by
/// design (the design language's tether rule: the board never turns
/// into spaghetti).
#[derive(Resource, Default)]
pub struct TetherVisible {
    pub zones: Vec<ZoneId>,
}

/// Marks the standing-tether quads (rebuilt wholesale on change).
#[derive(Component)]
pub struct StandingTetherQuad;

/// Distance (screen px) within which the cursor counts as "on" a
/// tether line (the hit band is generous: the line is 1px).
const TETHER_HOVER_BAND_PX: f32 = 6.0;

/// Squared distance from `p` to segment `a`..`b` (world px).
#[must_use]
pub fn seg_dist_sq(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= f32::EPSILON {
        return (p - a).length_squared();
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    (p - (a + ab * t)).length_squared()
}

/// Which tethers the cursor is "on" this frame. Pure geometry over
/// the mirror's tether map, so it is unit-testable without a world.
/// `rail_caster` is the token whose initiative-rail row the cursor
/// rests on (the sidebar end of the hover rule: hovering a name in
/// the rail reveals that caster's tethers on the board).
#[must_use]
pub fn visible_tethers(
    cursor_world: Vec2,
    zoom: f32,
    tethered: &[(ZoneId, Vec2, Vec2, TokenId)], // (zone, caster world, zone anchor, caster id)
    rail_caster: Option<TokenId>,
) -> Vec<ZoneId> {
    let band = TETHER_HOVER_BAND_PX * zoom;
    let band_sq = band * band;
    let mut out = Vec::new();
    for (zone, caster, anchor, caster_id) in tethered {
        // On the caster body (half a cell), on the zone anchor
        // (the badge end), on the line itself, or on the caster's
        // rail row.
        if rail_caster == Some(*caster_id)
            || (cursor_world - *caster).length_squared() <= (CELL_PX * 0.5).powi(2)
            || (cursor_world - *anchor).length_squared() <= (CELL_PX * 0.5).powi(2)
            || seg_dist_sq(cursor_world, *caster, *anchor) <= band_sq
        {
            out.push(*zone);
        }
    }
    out
}

/// Recompute the visible set every frame (cheap: tethered zones are
/// a handful), and mark the draw system when it changes.
pub fn track_tether_hover(
    mut visible: ResMut<TetherVisible>,
    mirror: Res<crate::mirror::ZoneMirror>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    badges: Query<&ZoneBadge>,
    rail_rows: Query<(&ComputedNode, &UiGlobalTransform, &crate::chrome::InitRow)>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cam: Res<crate::cam::DmCamera>,
    drag: Res<TetherDrag>,
) {
    // A live drag owns the picture (its preview is the tether); the
    // standing set hides meanwhile.
    if drag.dragging {
        if !visible.zones.is_empty() {
            visible.zones.clear();
            visible.set_changed();
        }
        return;
    }
    let Ok(window) = windows.single() else {
        if !visible.zones.is_empty() {
            visible.zones.clear();
            visible.set_changed();
        }
        return;
    };
    let Some(px) = window.cursor_position() else {
        if !visible.zones.is_empty() {
            visible.zones.clear();
            visible.set_changed();
        }
        return;
    };
    let cursor_world = window_px_to_world(
        px.x,
        px.y,
        window.width(),
        window.height(),
        cam.center,
        cam.zoom,
    );
    // The rail row under the cursor (the UI picking backend's own
    // rule, same as the drop path): hovering a name in the rail
    // reveals that caster's tethers on the board.
    let scale = window.scale_factor();
    let phys = Vec2::new(px.x * scale, px.y * scale);
    let rail_caster = rail_rows
        .iter()
        .find(|(node, xform, _)| node.contains_point(**xform, phys))
        .map(|(_, _, row)| row.0);
    let tethered: Vec<(ZoneId, Vec2, Vec2, TokenId)> = mirror
        .zones
        .iter()
        .filter_map(|zv| {
            let caster = zv.caster?;
            let c = tokens
                .iter()
                .find(|(v, _)| v.id == caster)
                .map(|(_, t)| t.translation.xy())?;
            // The zone end is its badge anchor (the chip the drag
            // started from), falling back to the shape center.
            let anchor = badges
                .iter()
                .find(|b| b.zone == zv.id && !b.remove)
                .map(|b| b.center)
                .unwrap_or_else(|| crate::zone_render::shape_geom(&zv.shape).1);
            Some((zv.id, c, anchor, caster))
        })
        .collect();
    let next = visible_tethers(cursor_world, cam.zoom, &tethered, rail_caster);
    if next != visible.zones {
        visible.zones = next;
        visible.set_changed();
    }
}

/// Draw the standing tethers: dashed `arcane` hairlines (1px + 1px
/// bg casing, zoom-compensated rhythm) between caster and zone.
/// Rebuilt only when the visible set changes or the camera zooms
/// (the dash rhythm is screen-constant); pan needs no rebuild —
/// the quads live in world space.
pub fn draw_standing_tethers(
    visible: Res<TetherVisible>,
    mirror: Res<crate::mirror::ZoneMirror>,
    theme: Res<crate::theme::ActiveTheme>,
    cam: Res<crate::cam::DmCamera>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    badges: Query<&ZoneBadge>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut last_zoom: Local<f32>,
) {
    let zoom_changed = (cam.zoom - *last_zoom).abs() > 1e-4;
    if !zoom_changed && !visible.is_changed() {
        return;
    }
    *last_zoom = cam.zoom;
    commands.despawn_all::<With<StandingTetherQuad>>();
    if visible.zones.is_empty() {
        return;
    }
    let zoom = cam.zoom;
    let p = &theme.palette;
    let arcane = crate::chrome::col(p.arcane).with_alpha(0.85);
    let casing = crate::chrome::col(p.bg);
    let core = crate::grammar::HAIRLINE_PX * zoom;
    let on = DASH_ON_PX * zoom;
    let step = (DASH_ON_PX + DASH_OFF_PX) * zoom;
    for zone in &visible.zones {
        let Some(zv) = mirror.zones.iter().find(|zv| zv.id == *zone) else {
            continue;
        };
        let Some(caster) = zv.caster else { continue };
        let Some(c) = tokens
            .iter()
            .find(|(v, _)| v.id == caster)
            .map(|(_, t)| t.translation.xy())
        else {
            continue;
        };
        let anchor = badges
            .iter()
            .find(|b| b.zone == *zone && !b.remove)
            .map(|b| b.center)
            .unwrap_or_else(|| crate::zone_render::shape_geom(&zv.shape).1);
        let d = anchor - c;
        let len = d.length();
        if len < 1.0 {
            continue;
        }
        let angle = d.y.atan2(d.x);
        let dir = d / len;
        let n = (len / step).ceil().max(1.0) as usize;
        for k in 0..n {
            let t = (k as f32 + 0.5) * step;
            if t > len {
                break;
            }
            let at = c + dir * t;
            let seg = on.min(len - t + on).max(1.0);
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(seg + 2.0 * zoom, core + 2.0 * zoom))),
                MeshMaterial2d(materials.add(ColorMaterial::from(casing))),
                Transform::from_xyz(at.x, at.y, z::SIGHTLINES - 0.1)
                    .with_rotation(Quat::from_rotation_z(angle)),
                StandingTetherQuad,
                crate::app::DM_LAYER,
            ));
            commands.spawn((
                Mesh2d(meshes.add(Rectangle::new(seg, core))),
                MeshMaterial2d(materials.add(ColorMaterial::from(arcane))),
                Transform::from_xyz(at.x, at.y, z::SIGHTLINES - 0.05)
                    .with_rotation(Quat::from_rotation_z(angle)),
                StandingTetherQuad,
                crate::app::DM_LAYER,
            ));
        }
    }
}

pub struct TetherPlugin;

impl Plugin for TetherPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TetherDrag>()
            .init_resource::<TetherPreviewDirty>()
            .init_resource::<TetherVisible>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_target_prefers_the_map_then_the_rail_then_cancels() {
        let a = TokenId::new_v4();
        let b = TokenId::new_v4();
        assert_eq!(drop_target(Some(a), Some(b)), DropTarget::Map(a));
        assert_eq!(drop_target(None, Some(b)), DropTarget::Rail(b));
        assert_eq!(drop_target(None, None), DropTarget::Cancel);
    }

    #[test]
    fn arm_then_threshold_commits_the_drag() {
        // The threshold rule is pure arithmetic: keep it pinned.
        let start = Vec2::new(100.0, 200.0);
        assert!((Vec2::new(104.0, 200.0) - start).length() <= DRAG_THRESHOLD_PX);
        assert!((Vec2::new(107.0, 200.0) - start).length() > DRAG_THRESHOLD_PX);
    }

    #[test]
    fn segment_distance_clamps_to_the_endpoints() {
        // Beyond the ends the distance is to the endpoint, not the
        // infinite line (a tether is a segment, not a ray).
        assert_eq!(
            seg_dist_sq(Vec2::new(5.0, 0.0), Vec2::ZERO, Vec2::new(10.0, 0.0)),
            0.0
        );
        assert_eq!(
            seg_dist_sq(Vec2::new(-3.0, 4.0), Vec2::ZERO, Vec2::new(10.0, 0.0)),
            25.0
        );
        assert_eq!(
            seg_dist_sq(Vec2::new(0.0, 3.0), Vec2::ZERO, Vec2::ZERO),
            9.0
        );
    }

    #[test]
    fn tether_hover_reveals_on_line_body_or_rail_row() {
        let zone = ZoneId::new_v4();
        let caster = TokenId::new_v4();
        let other = TokenId::new_v4();
        let tethered = [(zone, Vec2::new(0.0, 0.0), Vec2::new(200.0, 0.0), caster)];
        // Far from everything: hidden.
        assert!(visible_tethers(Vec2::new(100.0, 300.0), 1.0, &tethered, None).is_empty());
        // On the line (within the 6px band).
        assert_eq!(
            visible_tethers(Vec2::new(100.0, 4.0), 1.0, &tethered, None),
            vec![zone]
        );
        // Just off the band: hidden (the band is generous but finite).
        assert!(visible_tethers(Vec2::new(100.0, 20.0), 1.0, &tethered, None).is_empty());
        // On the caster body (half a cell).
        assert_eq!(
            visible_tethers(Vec2::new(20.0, 0.0), 1.0, &tethered, None),
            vec![zone]
        );
        // Hovering the caster's rail row reveals it from the sidebar.
        assert_eq!(
            visible_tethers(Vec2::new(999.0, 999.0), 1.0, &tethered, Some(caster)),
            vec![zone]
        );
        // A different caster's row does not.
        assert!(visible_tethers(Vec2::new(999.0, 999.0), 1.0, &tethered, Some(other)).is_empty());
    }
}
