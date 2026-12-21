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
}

/// Grid cell -> world position (y flips: grid +y is north/up on the
/// table, world +y is up; we keep grid y as world y so north is up).
#[must_use]
pub fn cell_to_world(p: Pos) -> Vec3 {
    Vec3::new(p.0 as f32 * CELL_PX, p.1 as f32 * CELL_PX, 0.0)
}

/// Spawn/refresh token entities from the session's seeded encounter.
/// The DM cockpit seeds the table at startup; tokens render as
/// colored quads (art atlases land with the token-defaults work).
pub fn sync_tokens(
    session: Res<crate::session::LocalSession>,
    table: Res<crate::session::LocalTable>,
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
    let enc = crate::session::seed_snapshot(table.encounter);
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
            TokenView { id: t.id },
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
    mut q: Query<(&TokenView, &mut Transform)>,
    commands: Commands,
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
