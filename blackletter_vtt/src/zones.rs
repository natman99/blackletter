//! Live-zone placement (plan Phase 3: "Wire AoE brushes (auto-loaded
//! from corpus)"). Table-mode brushes place corpus-sourced zones
//! through the actor: the client sends a slug + shape, the actor
//! resolves label/tags/duration from the corpus row (authored
//! semantics can't be client-forged), and the mirror draws what the
//! outcome broadcasts.
//!
//! Keys (Table mode): `z` cycles the zone brush (circle -> square ->
//! off; `z` with a token selected opens the distance finder instead
//! — a circle centered on the token whose edge tracks the cursor,
//! with the radius on the info pill); the wheel resizes an open
//! brush by 5 ft per notch; `[`/`]` snap to the SRD's common AoE
//! sizes; `q` ends the zone under the cursor. A ghost preview (the
//! zone SDF shader, same perimeter + pattern as a live zone) rides
//! the cursor so placement reads before it commits — preview-and-
//! stage, never silently mutate.

use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;

use blackletter_protocol::commands::{ClientCommand, CommandPayload, ZoneShape};
use blackletter_protocol::ids::{OpId, ZoneId};
use blackletter_table::grid::Pos;

use crate::input::{InputMode, MovePreview};
use crate::mirror::CELL_PX;
use crate::session::{LocalSession, LocalTable};

/// The SRD's common AoE diameters/radii in feet, ascending. `[`/`]`
/// snap the brush to this ladder (the SRD presets); the scroll wheel
/// steps by 5 ft between them for free sizing. Circle entries are
/// radii, square entries are sides — both read as "the spell's
/// size" the way the corpus row states it.
pub const AOE_LADDER_FT: [u16; 6] = [5, 10, 20, 30, 40, 60];

/// Wheel step for the zone brush (feet per notch).
pub const ZONE_WHEEL_STEP_FT: u16 = 5;
/// Brush size bounds (feet): 5 ft is the smallest authored AoE,
/// 300 ft is past every SRD zone (the *Cloudkill* line is 30 ft).
pub const ZONE_MIN_FT: u16 = 5;
pub const ZONE_MAX_FT: u16 = 300;

#[derive(Resource, Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum ZoneBrush {
    /// No zone brush: table clicks stay select/move.
    #[default]
    Off,
    Circle,
    Square,
}

/// Owns the zone-brush state (the actor owns zone truth).
pub struct ZonePlugin;

impl bevy::app::Plugin for ZonePlugin {
    fn build(&self, app: &mut bevy::app::App) {
        crate::zone_render::register_zone_shader(app);
        app.add_plugins(bevy::sprite_render::Material2dPlugin::<
            crate::zone_render::ZoneMaterial,
        >::default())
            .init_resource::<ZoneState>();
    }
}

/// The zone brush state (cockpit-side; the actor owns zone truth).
/// Also carries the distance finder (the `z`-with-token overlay):
/// one resource keeps the readout pill's system params inside
/// Bevy's 16-tuple limit.
#[derive(Resource)]
pub struct ZoneState {
    pub brush: ZoneBrush,
    /// Brush size in feet (circle radius / square side). `[`/`]`
    /// snap to the SRD ladder rungs; the wheel steps by
    /// `ZONE_WHEEL_STEP_FT` between them (user 2026-12-30: while a
    /// brush is open, the wheel resizes it 5 ft per notch).
    pub size_ft: u16,
    /// The distance finder (`z` with a token selected): a circle
    /// centered on the token, edge at the cursor, radius on the
    /// pill. Ephemeral cockpit state — never touches the actor.
    pub finder: DistanceFinder,
    /// The corpus slug the next placement resolves against. The
    /// Phase 3 demo gate is *Spike Growth*; the spell picker (the
    /// inspector's spell list) replaces this with a chosen row, and
    /// any slug the corpus doesn't know lands as a DM-authored zone
    /// (the actor's fallback).
    pub spell_slug: String,
}

/// The distance finder state (lives on `ZoneState`). The token it
/// centers on is NOT stored here: the finder follows the unified
/// `Focus` marker, so focusing another token moves the zone with it
/// (the old `finder.token` copy is what let the ring and the zone
/// split across two tokens).
#[derive(Debug, Default)]
pub struct DistanceFinder {
    pub open: bool,
    /// Current radius in feet (written by `draw_distance_finder`,
    /// read by the pill).
    pub radius_ft: u32,
}

impl Default for ZoneState {
    fn default() -> Self {
        Self {
            brush: ZoneBrush::Off,
            size_ft: 20, // Spike Growth's radius, the demo gate
            finder: DistanceFinder::default(),
            spell_slug: "spike-growth".into(),
        }
    }
}

impl ZoneState {
    #[must_use]
    pub fn size_ft(&self) -> u16 {
        self.size_ft.clamp(ZONE_MIN_FT, ZONE_MAX_FT)
    }

    /// Step the brush size by `delta` feet, clamped to the bounds.
    pub fn step_size(&mut self, delta_ft: i32) {
        let next = i32::from(self.size_ft()) + delta_ft;
        self.size_ft = next.clamp(i32::from(ZONE_MIN_FT), i32::from(ZONE_MAX_FT)) as u16;
    }

    /// Snap to the nearest ladder rung below (`down`) or above
    /// (`down == false`) the current size — `[`/`]` are the SRD
    /// preset keys, the wheel is the free-sizing key.
    pub fn snap_ladder(&mut self, down: bool) {
        let cur = i32::from(self.size_ft());
        let rungs: Vec<i32> = AOE_LADDER_FT.iter().map(|v| i32::from(*v)).collect();
        let pick = if down {
            rungs.iter().rev().find(|r| **r < cur)
        } else {
            rungs.iter().find(|r| **r > cur)
        };
        if let Some(r) = pick {
            self.size_ft = *r as u16;
        }
    }

    /// The shape a click at `cell` would place.
    #[must_use]
    pub fn shape_at(&self, cell: Pos) -> Option<ZoneShape> {
        let size = self.size_ft();
        match self.brush {
            ZoneBrush::Off => None,
            ZoneBrush::Circle => Some(ZoneShape::Circle {
                center: (cell.0, cell.1),
                radius_ft: size,
            }),
            ZoneBrush::Square => Some(ZoneShape::Square {
                center: (cell.0, cell.1),
                side_ft: size,
            }),
        }
    }
}

/// `z` cycles the zone brush; with a token selected it opens the
/// distance finder instead (user 2026-12-30): a circle centered on
/// the selected token whose edge tracks the cursor, radius shown on
/// the info pill. `[`/`]` snap the brush size to the SRD ladder
/// rungs while a brush is active. Table mode only (Draft owns those
/// keys for corridor width).
pub fn zone_keys(
    mode: Res<InputMode>,
    mut zones: ResMut<ZoneState>,
    focus: Res<crate::input::Focus>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::KeyZ) {
        if focus.token.is_some() {
            // Distance finder toggle: z opens it on the focused
            // token, z again closes it. The finder has no token of
            // its own: it follows `Focus`, so focusing another
            // token moves the zone (and its cone) along.
            zones.finder.open = !zones.finder.open;
        } else {
            zones.brush = match zones.brush {
                ZoneBrush::Off => ZoneBrush::Circle,
                ZoneBrush::Circle => ZoneBrush::Square,
                ZoneBrush::Square => ZoneBrush::Off,
            };
        }
    }
    if zones.brush == ZoneBrush::Off {
        return;
    }
    if keys.just_pressed(KeyCode::BracketLeft) {
        zones.snap_ladder(true);
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        zones.snap_ladder(false);
    }
}

/// While a zone brush is open, the scroll wheel resizes it: one
/// notch = 5 ft in or out (user 2026-12-30). Runs in the camera
/// input window but BEFORE `camera_input` consumes the wheel events
/// — when the brush owns the wheel, the camera must not also zoom
/// (the brush steals the wheel only while it is open; with the
/// brush off, every notch stays zoom).
pub fn zone_wheel_resize(
    mode: Res<InputMode>,
    mut zones: ResMut<ZoneState>,
    mut wheels_ev: MessageReader<MouseWheel>,
    log_open: Res<crate::log::LogOpen>,
    dm_windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
) {
    if *mode != InputMode::Table || zones.brush == ZoneBrush::Off {
        return;
    }
    // The log's ScrollArea keeps its wheel even with a brush open
    // (same guard as the camera: read and discard, never replay).
    let over_log = log_open.0
        && dm_windows.single().ok().is_some_and(|w| {
            w.cursor_position()
                .is_some_and(|c| crate::log::cursor_in_panel(c, w.size()))
        });
    for ev in wheels_ev.read() {
        if over_log || ev.y == 0.0 {
            continue;
        }
        zones.step_size(if ev.y > 0.0 {
            i32::from(ZONE_WHEEL_STEP_FT)
        } else {
            -i32::from(ZONE_WHEEL_STEP_FT)
        });
    }
}

/// The zone ghost: the shape the next click would place, riding the
/// hover cell. Drawn by `draw_zone_ghost` in DM-only layers (a zone
/// placement is DM intent until it commits; the committed zone's
/// visibility follows its tags).
#[derive(Component)]
pub struct ZoneGhost;

/// Draw the distance finder: a circle centered on the FOCUSED token
/// with its edge at the cursor (world-space radius, so it reads
/// true at any zoom), rendered through the zone SDF shader in the
/// Control role (arcane perimeter: a measurement reads as geometry,
/// not a placement). The finder follows the unified `Focus` marker:
/// focusing another token moves the circle (and its cone) with it.
/// Rebuilt only when focus, cursor cell, or rounded radius changes —
/// the same event-driven discipline as the zone ghost.
pub fn draw_distance_finder(
    mode: Res<InputMode>,
    mut zones: ResMut<ZoneState>,
    focus: Res<crate::input::Focus>,
    preview: Res<MovePreview>,
    tokens: Query<(&crate::mirror::TokenView, &Transform)>,
    theme: Res<crate::theme::ActiveTheme>,
    mut last: Local<Option<(Pos, u32, Option<Pos>)>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<crate::zone_render::ZoneMaterial>>,
    rings: Query<Entity, With<DistanceFinderRing>>,
) {
    let active = *mode == InputMode::Table && zones.finder.open && focus.token.is_some();
    let token_pos = if active {
        focus.token.and_then(|tok| {
            tokens
                .iter()
                .find(|(v, _)| v.id == tok)
                .map(|(_, t)| t.translation.xy())
        })
    } else {
        None
    };
    let (Some(cursor_cell), Some(token_pos)) = (preview.hover.filter(|_| active), token_pos) else {
        if last.is_some() {
            *last = None;
            zones.finder.radius_ft = 0;
            for e in rings.iter() {
                commands.entity(e).despawn();
            }
        }
        return;
    };
    // The circle edge rides the cursor's world position (cell
    // center: the board is cell-grained, and the pill shows the
    // rounded feet either way).
    let cursor = crate::mirror::cell_to_world(cursor_cell).xy();
    let radius_px = (cursor - token_pos).length().max(CELL_PX * 0.5);
    let radius_ft = (radius_px / CELL_PX * 5.0).round() as u32;
    // Change key: the cursor cell AND the rounded radius (a radius
    // change inside one cell still redraws the edge). Focus changes
    // move the center: the focused token's cell rides the key too,
    // so re-focusing another token redraws the ring there even when
    // the cursor never moved.
    let focus_cell = focus.token.and_then(|tok| {
        tokens
            .iter()
            .find(|(v, _)| v.id == tok)
            .map(|(_, t)| crate::mirror::world_to_cell(t.translation))
    });
    let key = (cursor_cell, radius_ft, focus_cell);
    if last.as_ref() == Some(&key) {
        return;
    }
    *last = Some(key);
    zones.finder.radius_ft = radius_ft;
    for e in rings.iter() {
        commands.entity(e).despawn();
    }
    let shape = ZoneShape::Circle {
        center: (0, 0),
        radius_ft: radius_ft.max(1) as u16,
    };
    let mut mat =
        crate::zone_render::zone_material(&shape, crate::zone_render::ZoneRole::Control, 0, &theme);
    // Measurement, not terrain: near-clear interior so the map
    // under the disc stays readable; the perimeter carries the read.
    mat.pattern = crate::grammar::ZonePattern::Aura.code();
    // The shader maps uv -> local coords through the material's
    // quad_size, so the transform scale must match it exactly:
    // derive both from the shape (the rounded-feet radius), not the
    // raw pixel radius. The shape's cell center is a placeholder:
    // the ring centers on the token's world position.
    let (geom, _) = crate::zone_render::shape_geom(&shape);
    mat.center = token_pos;
    // The SRD cone (60 degrees total) from the token toward the
    // cursor, apex at the token, range = the circle's radius (the
    // rounded feet, so the arc lands exactly on the ring). The
    // shader composites it with max() against the circle's own
    // coverage, so the wedge over the ring never doubles opacity.
    let facing = (cursor - token_pos).y.atan2((cursor - token_pos).x);
    mat.cone = bevy::math::Vec4::new(crate::zone_render::CONE_HALF_ANGLE_RAD, geom.y, facing, 1.0);
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(materials.add(mat)),
        Transform::from_xyz(token_pos.x, token_pos.y, crate::grammar::z::SIGHTLINES)
            .with_scale(Vec3::new(geom.y * 2.0 + 16.0, geom.z * 2.0 + 16.0, 1.0)),
        DistanceFinderRing,
        crate::app::DM_LAYER,
        bevy::picking::Pickable::IGNORE,
    ));
}

/// Marker for the distance finder's ring quad.
#[derive(Component)]
pub struct DistanceFinderRing;

pub fn draw_zone_ghost(
    mode: Res<InputMode>,
    zones: Res<ZoneState>,
    preview: Res<MovePreview>,
    theme: Res<crate::theme::ActiveTheme>,
    mut last: Local<Option<(ZoneBrush, u16, Option<Pos>)>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<crate::zone_render::ZoneMaterial>>,
    ghosts: Query<Entity, With<ZoneGhost>>,
) {
    if *mode != InputMode::Table {
        // Leaving Table mode: clear any ghost.
        if last.is_some() {
            *last = None;
            for e in ghosts.iter() {
                commands.entity(e).despawn();
            }
        }
        return;
    }
    let key = (zones.brush, zones.size_ft(), preview.hover);
    if last.as_ref() == Some(&key) {
        return;
    }
    *last = Some(key);
    for e in ghosts.iter() {
        commands.entity(e).despawn();
    }
    let Some(cell) = preview.hover else { return };
    let Some(shape) = zones.shape_at(cell) else {
        return;
    };
    // One SDF quad, the same shader live zones use: the ghost reads
    // as the placement's real perimeter + pattern (Neutral role —
    // the corpus tags resolve at commit, so the preview shows the
    // authored fallback family).
    let mat = materials.add(crate::zone_render::zone_material(
        &shape,
        crate::zone_render::ZoneRole::Neutral,
        0,
        &theme,
    ));
    let (geom, center) = crate::zone_render::shape_geom(&shape);
    commands.spawn((
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(mat),
        Transform::from_xyz(center.x, center.y, crate::grammar::z::MOVEMENT_PATH + 0.1)
            .with_scale(Vec3::new(geom.y * 2.0 + 16.0, geom.z * 2.0 + 16.0, 1.0)),
        ZoneGhost,
        crate::app::DM_LAYER,
        bevy::picking::Pickable::IGNORE,
    ));
}

/// A zone brush active: a ground click places instead of moving
/// (checked by `click_actions` before the move path). The command
/// carries a client-minted ZoneId (the WAL row must reproduce the id
/// `EndZone` later references). When a token is selected, the zone
/// rides that token's concentration (the actor mints the EffectLink
/// only if the token exists in the encounter). Returns true when the
/// click was consumed.
pub fn try_place_zone(
    zones: &ZoneState,
    focus: &crate::input::Focus,
    cell: Pos,
    session: &LocalSession,
    table: &LocalTable,
) -> bool {
    let Some(shape) = zones.shape_at(cell) else {
        return false;
    };
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::PlaceZone {
                encounter: table.encounter,
                zone: ZoneId::new_v4(),
                spell_index: zones.spell_slug.clone(),
                shape,
                caster: focus.token,
            },
        },
    ));
    true
}

/// `y` answers the head concentration prompt with a failed save:
/// BreakConcentration through the actor, which cascades every linked
/// zone (one-key teardown, plan §3.3). `n` advances the round
/// (zones age; caps expire). Both Table-mode only.
pub fn concentration_keys(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    mut mirror: ResMut<crate::mirror::ZoneMirror>,
    session: Res<LocalSession>,
    table: Res<LocalTable>,
) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::KeyY) {
        if let Some(p) = mirror.prompts.first() {
            let (caster, dc) = (p.caster, p.dc);
            mirror.prompts.retain(|p| p.caster != caster);
            session.send(crate::session::SessionIn::Command(
                session.dm_session,
                ClientCommand {
                    op_id: OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: CommandPayload::ApplySheetDelta {
                        token: caster,
                        delta: blackletter_protocol::deltas::SheetDelta::BreakConcentration,
                    },
                },
            ));
            let _ = dc;
        }
    }
    if keys.just_pressed(KeyCode::KeyN) {
        session.send(crate::session::SessionIn::Command(
            session.dm_session,
            ClientCommand {
                op_id: OpId::new_v4(),
                expected_build_revision: None,
                expected_combat_revision: None,
                tx_id: None,
                payload: CommandPayload::EncounterTurn {
                    encounter: table.encounter,
                },
            },
        ));
    }
}

/// The concentration prompt banner: a text chip under the top rail,
/// pinned to the DM camera (prompts are the DM's save call, not a
/// player-facing modal). Shows the head prompt's DC; `y` breaks,
/// ignoring it is the made save.
#[derive(Component)]
pub struct ConcBanner;

pub fn conc_banner(
    mirror: Res<crate::mirror::ZoneMirror>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    cams: Res<crate::chrome::TableCameras>,
    mut last: Local<Option<u8>>,
    mut commands: Commands,
    banners: Query<Entity, With<ConcBanner>>,
) {
    let head = mirror.prompts.first().map(|p| p.dc);
    if *last == head {
        return;
    }
    *last = head;
    for e in banners.iter() {
        commands.entity(e).despawn();
    }
    let Some(dc) = head else { return };
    let p = &theme.palette;
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(96.0),
                top: Val::Px(56.0),
                padding: UiRect::axes(Val::Px(10.0), Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(crate::chrome::col(p.surface)),
            BorderColor::all(crate::chrome::col(p.warning)),
            ConcBanner,
            bevy::ui::UiTargetCamera(cams.dm),
        ))
        .with_child((
            Text::new(format!("CON save DC {dc} — y breaks, ignore = saved")),
            TextFont {
                font: fonts.prose.clone().into(),
                font_size: bevy::text::FontSize::Px(13.0),
                ..default()
            },
            TextColor(crate::chrome::col(p.warning)),
        ));
}

/// `q` ends the zone whose shape covers the hovered cell (the
/// topmost = last-placed one; zones are a flat list and later
/// placements draw on top).
pub fn end_zone_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    preview: Res<MovePreview>,
    session: Res<LocalSession>,
    mirror: Res<crate::mirror::ZoneMirror>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyQ) {
        return;
    }
    let Some(cell) = preview.hover else { return };
    let Some(zone) = mirror.zones_at(cell).last().copied() else {
        return;
    };
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::EndZone { zone },
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brush_cycles_and_ladder_steps() {
        let mut z = ZoneState::default();
        assert_eq!(z.brush, ZoneBrush::Off);
        assert_eq!(
            z.size_ft(),
            20,
            "default ladder rung: Spike Growth's 20-ft radius"
        );
        assert_eq!(z.spell_slug, "spike-growth");
        z.size_ft = 5;
        assert_eq!(z.size_ft(), 5);
        z.size_ft = 999;
        assert_eq!(z.size_ft(), 300, "out-of-range sizes clamp, never panic");
        z.size_ft = 1;
        assert_eq!(z.size_ft(), 5, "below the floor clamps up");
    }

    #[test]
    fn wheel_steps_by_five_between_rungs() {
        let mut z = ZoneState::default();
        z.step_size(i32::from(ZONE_WHEEL_STEP_FT));
        assert_eq!(z.size_ft(), 25, "one notch up: 20 -> 25");
        z.step_size(-2 * i32::from(ZONE_WHEEL_STEP_FT));
        assert_eq!(z.size_ft(), 15, "two notches down: 25 -> 15");
        // Clamps at the bounds.
        for _ in 0..100 {
            z.step_size(-i32::from(ZONE_WHEEL_STEP_FT));
        }
        assert_eq!(z.size_ft(), ZONE_MIN_FT);
        for _ in 0..200 {
            z.step_size(i32::from(ZONE_WHEEL_STEP_FT));
        }
        assert_eq!(z.size_ft(), ZONE_MAX_FT);
    }

    #[test]
    fn brackets_snap_to_nearest_rungs() {
        let mut z = ZoneState::default();
        z.size_ft = 25;
        z.snap_ladder(true);
        assert_eq!(z.size_ft, 20, "down snaps to the rung below");
        z.snap_ladder(false);
        assert_eq!(z.size_ft, 30, "up snaps to the rung above");
        // At a rung, down goes to the previous rung (strictly below).
        z.snap_ladder(true);
        assert_eq!(z.size_ft, 20);
        // Off the top of the ladder: up is a no-op, not a clamp.
        z.size_ft = 60;
        z.snap_ladder(false);
        assert_eq!(z.size_ft, 60);
    }

    #[test]
    fn shape_at_reads_the_brush() {
        let mut z = ZoneState::default();
        assert_eq!(z.shape_at(Pos(1, 2)), None, "Off places nothing");
        z.brush = ZoneBrush::Circle;
        z.size_ft = 20;
        assert_eq!(
            z.shape_at(Pos(1, 2)),
            Some(ZoneShape::Circle {
                center: (1, 2),
                radius_ft: 20
            })
        );
        z.brush = ZoneBrush::Square;
        assert_eq!(
            z.shape_at(Pos(1, 2)),
            Some(ZoneShape::Square {
                center: (1, 2),
                side_ft: 20
            })
        );
    }
}
