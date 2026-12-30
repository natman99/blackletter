//! Live-zone placement (plan Phase 3: "Wire AoE brushes (auto-loaded
//! from corpus)"). Table-mode brushes place corpus-sourced zones
//! through the actor: the client sends a slug + shape, the actor
//! resolves label/tags/duration from the corpus row (authored
//! semantics can't be client-forged), and the mirror draws what the
//! outcome broadcasts.
//!
//! Keys (Table mode): `z` cycles the zone brush (circle -> square ->
//! off); `[`/`]` step the radius/side through the SRD's common AoE
//! sizes; `q` ends the zone under the cursor. A ghost preview (the
//! `aoe_fill`/`aoe_stroke` tokens from §3.7, cased like path
//! previews) rides the cursor so placement reads before it commits —
//! preview-and-stage, never silently mutate.

use bevy::prelude::*;

use blackletter_protocol::commands::{ClientCommand, CommandPayload, ZoneShape};
use blackletter_protocol::ids::{OpId, ZoneId};
use blackletter_table::grid::Pos;

use crate::input::{InputMode, MovePreview};
use crate::mirror::CELL_PX;
use crate::session::{LocalSession, LocalTable};

/// The SRD's common AoE diameters/radii in feet, ascending. The
/// brush steps through this ladder rather than free numeric entry
/// (keyboard-native cockpit; inline overrides land with the
/// inspector). Circle entries are radii, square entries are sides —
/// both read as "the spell's size" the way the corpus row states it.
pub const AOE_LADDER_FT: [u16; 6] = [5, 10, 20, 30, 40, 60];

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
        app.init_resource::<ZoneState>();
    }
}

/// The zone brush state (cockpit-side; the actor owns zone truth).
#[derive(Resource)]
pub struct ZoneState {
    pub brush: ZoneBrush,
    /// Ladder index (shared by both brushes).
    pub size_idx: usize,
    /// The corpus slug the next placement resolves against. The
    /// Phase 3 demo gate is *Spike Growth*; the spell picker (the
    /// inspector's spell list) replaces this with a chosen row, and
    /// any slug the corpus doesn't know lands as a DM-authored zone
    /// (the actor's fallback).
    pub spell_slug: String,
}

impl Default for ZoneState {
    fn default() -> Self {
        Self {
            brush: ZoneBrush::Off,
            size_idx: 2, // 20 ft: Spike Growth's radius, the demo gate
            spell_slug: "spike-growth".into(),
        }
    }
}

impl ZoneState {
    #[must_use]
    pub fn size_ft(&self) -> u16 {
        AOE_LADDER_FT[self.size_idx.min(AOE_LADDER_FT.len() - 1)]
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

/// `z` cycles the zone brush; `[`/`]` step the size ladder while a
/// brush is active. Table mode only (Draft owns those keys for
/// corridor width).
pub fn zone_keys(
    mode: Res<InputMode>,
    mut zones: ResMut<ZoneState>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    if *mode != InputMode::Table {
        return;
    }
    if keys.just_pressed(KeyCode::KeyZ) {
        zones.brush = match zones.brush {
            ZoneBrush::Off => ZoneBrush::Circle,
            ZoneBrush::Circle => ZoneBrush::Square,
            ZoneBrush::Square => ZoneBrush::Off,
        };
    }
    if zones.brush == ZoneBrush::Off {
        return;
    }
    let last = AOE_LADDER_FT.len() - 1;
    if keys.just_pressed(KeyCode::BracketLeft) {
        zones.size_idx = zones.size_idx.saturating_sub(1);
    }
    if keys.just_pressed(KeyCode::BracketRight) {
        zones.size_idx = (zones.size_idx + 1).min(last);
    }
}

/// The zone ghost: the shape the next click would place, riding the
/// hover cell. Drawn by `draw_zone_ghost` in DM-only layers (a zone
/// placement is DM intent until it commits; the committed zone's
/// visibility follows its tags).
#[derive(Component)]
pub struct ZoneGhost;

pub fn draw_zone_ghost(
    mode: Res<InputMode>,
    zones: Res<ZoneState>,
    preview: Res<MovePreview>,
    zone_mats: Res<crate::mirror::ZoneMaterials>,
    mut last: Local<Option<(ZoneBrush, usize, Option<Pos>)>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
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
    let key = (zones.brush, zones.size_idx, preview.hover);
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
    let pos = crate::mirror::cell_to_world(cell);
    // Shared theme materials (the same handles live zones use): the
    // ghost reads as the placement's real colors, and a theme swap
    // recolors it for free.
    let mut spawn = |mesh: Handle<Mesh>, mat: Handle<ColorMaterial>, scale: Vec3, z: f32| {
        commands.spawn((
            Mesh2d(mesh),
            MeshMaterial2d(mat),
            Transform::from_xyz(pos.x, pos.y, z).with_scale(scale),
            ZoneGhost,
            crate::app::DM_LAYER,
        ));
    };
    match shape {
        ZoneShape::Circle { radius_ft, .. } => {
            let d = f32::from(radius_ft) * 2.0 / 5.0 * CELL_PX;
            let circle = meshes.add(Circle { radius: 1.0 });
            spawn(
                circle.clone(),
                zone_mats.casing.clone(),
                Vec3::splat(d + 2.0),
                1.9,
            );
            spawn(
                circle.clone(),
                zone_mats.stroke.clone(),
                Vec3::splat(d),
                2.0,
            );
            spawn(circle, zone_mats.fill.clone(), Vec3::splat(d), 2.1);
        }
        ZoneShape::Square { side_ft, .. } => {
            let s = f32::from(side_ft) / 5.0 * CELL_PX;
            let square = meshes.add(Rectangle::new(1.0, 1.0));
            spawn(
                square.clone(),
                zone_mats.casing.clone(),
                Vec3::splat(s + 2.0),
                1.9,
            );
            spawn(
                square.clone(),
                zone_mats.stroke.clone(),
                Vec3::splat(s),
                2.0,
            );
            spawn(square, zone_mats.fill.clone(), Vec3::splat(s), 2.1);
        }
        ZoneShape::Rect { .. } => {}
    }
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
    selection: &crate::input::Selection,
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
                caster: selection.token,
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
        z.size_idx = 0;
        assert_eq!(z.size_ft(), 5);
        z.size_idx = 99;
        assert_eq!(z.size_ft(), 60, "out-of-range index clamps, never panics");
    }

    #[test]
    fn shape_at_reads_the_brush() {
        let mut z = ZoneState::default();
        assert_eq!(z.shape_at(Pos(1, 2)), None, "Off places nothing");
        z.brush = ZoneBrush::Circle;
        z.size_idx = 2;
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
