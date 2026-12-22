//! The render-side mirror of the authoritative table. The Bevy world
//! never *is* the table state — it mirrors it: the actor owns truth,
//! the mirror spawns/updates entities from session outcomes. Tokens
//! carry `RenderLayers` chosen by the viewer policy at spawn time
//! (DM-only tokens land on layer 1; shared table content on layer 0).

use bevy::prelude::*;

use blackletter_protocol::ids::TokenId;
use blackletter_table::grid::Pos;

/// Pixels per 5-ft grid cell at zoom 1.0 (the plan's tactical grid).
pub const CELL_PX: f32 = 50.0;

/// Marks the mirror entity for one table token.
#[derive(Component)]
pub struct TokenView {
    pub id: TokenId,
    /// Seed-time snapshot fields for the readout pill (live HP
    /// views land with the outcome-applier work).
    pub label: String,
    pub hp_current: i32,
    pub hp_max: i32,
    /// DM-authored decoy mask: what non-DM viewers see instead of
    /// the true HP (plan's visibility model). Read once per-window
    /// selection lands (the player pill's selection line is gated
    /// off until then).
    #[allow(dead_code)]
    pub decoy_hp: Option<(i32, i32)>,
}

/// Grid cell -> world position of the cell's CENTER (grid +y is
/// north/up, kept as world +y). Cell (x,y) spans [x*C, (x+1)*C) —
/// sprites are centered on their transform, so everything anchored
/// to a cell (tokens, pings, previews, rings) uses the center.
#[must_use]
pub fn cell_to_world(p: Pos) -> Vec3 {
    Vec3::new(
        (p.0 as f32 + 0.5) * CELL_PX,
        (p.1 as f32 + 0.5) * CELL_PX,
        0.0,
    )
}

/// World position -> grid cell (inverse of `cell_to_world`): cell
/// (x,y) covers [x*C, (x+1)*C).
#[must_use]
pub fn world_to_cell(v: Vec3) -> Pos {
    Pos(
        (v.x / CELL_PX).floor() as i32,
        (v.y / CELL_PX).floor() as i32,
    )
}

/// Spawn/refresh token entities from the session's seeded encounter.
/// The DM cockpit seeds the table at startup; tokens render as
/// colored quads (art atlases land with the token-defaults work).
pub fn sync_tokens(
    session: Res<crate::session::LocalSession>,
    table: Res<crate::session::LocalTable>,
    map: Res<crate::mapload::TableMap>,
    mut commands: Commands,
    existing: Query<(Entity, &mut Transform), With<TokenView>>,
    mut seeded: Local<'_, bool>,
) {
    if *seeded {
        return;
    }
    *seeded = true;
    // The seed is a direct world insert (no command round-trip): the
    // local app asks the actor to seed, then draws from the same
    // snapshot the actor holds.
    let enc = crate::session::seed_snapshot(
        table.encounter,
        // Seed at the map center so the tokens are on screen from
        // frame one (imported maps run 0..cells, not around origin).
        Pos(map.origin.0 + map.cells_x / 2, map.origin.1 + map.cells_y / 2),
    );
    session.send(crate::session::SessionIn::Seed(enc.clone()));
    for t in &enc.tokens {
        commands.spawn((
            Sprite::from_color(
                if t.decoy_hp.is_some() {
                    Color::srgb(0.75, 0.35, 0.10) // decoyed: DM sees the mask marker
                } else {
                    Color::srgb(0.20, 0.55, 0.75)
                },
                Vec2::splat(CELL_PX * 0.8),
            ),
            Transform::from_translation(cell_to_world(t.pos).into()),
            TokenView {
                id: t.id,
                label: t.label.clone(),
                hp_current: t.hp_current,
                hp_max: t.hp_max,
                decoy_hp: t.decoy_hp,
            },
            // Shared table content: both windows draw it (layer 0).
            crate::TABLE_LAYER,
        ));
    }
    let _ = &existing;
}

/// Apply actor outcomes to the mirror: token moves land as transform
/// updates; HP views land as pip colors (DM sees truth, the shared
/// layer shows the policy-resolved view — for the local app both
/// windows share layer 0 content, and DM-only annotations ride
/// layer 1 entities).
pub fn apply_outcomes(
    session: Res<crate::session::LocalSession>,
    time: Res<Time>,
    mut q: Query<(&TokenView, &mut Transform)>,
    mut commands: Commands,
) {
    for out in session.drain() {
        let _ = (out.seq, &out.outcome); // future toasts key on seq+outcome
        for body in out.bodies {
            match body {
                blackletter_protocol::messages::MessageBody::TokenMoved { token, to, .. } => {
                    for (view, mut t) in q.iter_mut() {
                        if view.id == token {
                            t.translation = cell_to_world(Pos(to.0, to.1)).into();
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::Pinged { cell } => {
                    commands.spawn((
                        Sprite::from_color(
                            Color::srgba(0.95, 0.85, 0.30, 0.9),
                            Vec2::splat(CELL_PX * 0.5),
                        ),
                        Transform::from_translation(
                            cell_to_world(Pos(cell.0, cell.1)) + Vec3::Z,
                        ),
                        Ping { born: time.elapsed_secs() },
                        crate::TABLE_LAYER,
                    ));
                }
                blackletter_protocol::messages::MessageBody::Rejected { op_id, kind, reason } => {
                    // The cockpit's rejection toast (DM layer 1): the
                    // player window never sees rejections for commands
                    // it didn't send.
                    warn!("op {op_id} rejected ({kind:?}): {reason}");
                    let _ = &commands;
                }
                _ => {}
            }
        }
    }
}

/// A ping ring: spawned on `Pinged`, fades over ~1.5s, then despawns.
/// TABLE_LAYER: both windows see it (attention is shared).
#[derive(Component)]
pub struct Ping {
    pub born: f32,
}

/// Render ping rings from outcome bodies + age them out.
pub fn ping_visuals(
    time: Res<Time>,
    mut commands: Commands,
    mut pings: Query<(Entity, &mut Ping, &mut Sprite, &mut Transform)>,
) {
    for (e, p, mut s, mut t) in pings.iter_mut() {
        let age = time.elapsed_secs() - p.born;
        if age > 1.5 {
            commands.entity(e).despawn();
            continue;
        }
        // Expanding, fading ring.
        let k = age / 1.5;
        s.color.set_alpha(0.9 * (1.0 - k));
        t.scale = Vec3::splat(1.0 + k * 2.5);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cell_center_is_offset_by_half_a_cell() {
        // The ping bug: sprites center on their transform, so a
        // cell anchored at its corner renders half a cell off.
        let c = cell_to_world(Pos(3, -2));
        assert_eq!(c.x, 3.5 * CELL_PX);
        assert_eq!(c.y, -1.5 * CELL_PX);
    }

    #[test]
    fn world_to_cell_round_trips_centers_and_edges() {
        for p in [Pos(0, 0), Pos(7, -3), Pos(-1, 12)] {
            assert_eq!(world_to_cell(cell_to_world(p)), p);
        }
        // Cell (x,y) covers [x*C, (x+1)*C): the far edge belongs to
        // the next cell.
        assert_eq!(world_to_cell(Vec3::new(CELL_PX, 0.0, 0.0)), Pos(1, 0));
        assert_eq!(world_to_cell(Vec3::new(CELL_PX - 0.01, 0.0, 0.0)), Pos(0, 0));
    }
}
