//! The render-side mirror of the authoritative table. The Bevy world
//! never *is* the table state — it mirrors it: the actor owns truth,
//! the mirror spawns/updates entities from session outcomes. Tokens
//! carry `RenderLayers` chosen by the viewer policy at spawn time
//! (DM-only tokens land on layer 1; shared table content on layer 0).

use bevy::prelude::*;

use blackletter_protocol::ids::TokenId;
use blackletter_table::grid::Pos;
use blackletter_table::state::Faction;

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
    pub decoy_hp: Option<(i32, i32)>,
    /// This token's body-disc material (per-token handle): the
    /// decoy marker recolors it when the mask is authored/cleared
    /// (the DM's mask marker, plan's visibility model).
    pub body_mat: Handle<ColorMaterial>,
    /// Who this token fights for — the rubrication key for the
    /// ring color (plan §2.2). Mirrored from the actor's `Token`.
    pub faction: Faction,
    /// Staged encounter order (the initiative rail's row order;
    /// there is no initiative field in the protocol yet, so the
    /// rail shows encounter order, not invented rolls).
    pub order: usize,
    /// Instance tag for same-name combatants (`Skeleton` -> `S1`,
    /// `S2`, ...): assigned at mirror time, display-only.
    pub instance: usize,
    /// The rail node's letter/short tag (first letter of the label
    /// for uniques, `S{n}` for instances).
    pub instance_label: String,
    /// Condition names (mirrored from the actor's `Token`): the
    /// rail's status pills. `concentrating` rides its own entry.
    pub conditions: Vec<String>,
    /// Light radii (bright, dim) in feet, mirrored from the actor:
    /// drives the flat light discs under the token (L cycles).
    pub light: Option<(u16, u16)>,
    /// Cache string for the rail/inspector change signatures.
    pub faction_str: &'static str,
}

/// Faction -> short display name (inspector census/selection line).
#[must_use]
pub fn faction_str(f: Faction) -> &'static str {
    match f {
        Faction::Party => "party",
        Faction::Hostile => "hostile",
        Faction::Neutral => "neutral",
    }
}

/// Assign instance tags: the n-th token sharing a label gets
/// `X{n}` (mockup: `S1`, `S2`, `S3`); uniques keep their initial.
#[must_use]
pub fn instance_tags(labels: &[String]) -> Vec<(usize, String)> {
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for l in labels {
        *counts.entry(l.as_str()).or_default() += 1;
    }
    labels
        .iter()
        .map(|l| {
            let n = *seen.entry(l.as_str()).or_default() + 1;
            *seen.get_mut(l.as_str()).unwrap() = n;
            if counts[l.as_str()] > 1 {
                let initial = l.chars().next().unwrap_or('?').to_ascii_uppercase();
                (n, format!("{initial}{n}"))
            } else {
                (
                    n,
                    l.chars()
                        .next()
                        .unwrap_or('?')
                        .to_ascii_uppercase()
                        .to_string(),
                )
            }
        })
        .collect()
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
/// The DM cockpit seeds the table at startup; tokens render as the
/// rubrication stack (plan §2.2): a faction-colored ring disc with
/// a 1px `bg` casing, the token body on top, and a mono label
/// beneath. Art atlases land with the token-defaults work.
pub fn sync_tokens(
    session: Res<crate::session::LocalSession>,
    table: Res<crate::session::LocalTable>,
    map: Res<crate::mapload::TableMap>,
    theme: Res<crate::theme::ActiveTheme>,
    fonts: Res<crate::theme::UiFonts>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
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
        Pos(
            map.origin.0 + map.cells_x / 2,
            map.origin.1 + map.cells_y / 2,
        ),
    );
    session.send(crate::session::SessionIn::Seed(enc.clone()));
    let p = &theme.palette;
    // Unit shapes, scaled per node: a unit Circle has diameter 2.0,
    // a unit Rectangle 1.0.
    const CIRCLE_DIAMETER: f32 = 2.0;
    let circle_mesh = meshes.add(Circle { radius: 1.0 });
    let square_mesh = meshes.add(Rectangle::new(1.0, 1.0));
    let labels: Vec<String> = enc.tokens.iter().map(|t| t.label.clone()).collect();
    let tags = instance_tags(&labels);
    for (i, t) in enc.tokens.iter().enumerate() {
        let (instance, instance_label) = tags[i].clone();
        let mut conditions = t.conditions.clone();
        if t.concentrating {
            conditions.push("concentrating".into());
        }
        let ring = crate::chrome::col(crate::chrome::faction_ring(p, t.faction));
        let bg = crate::chrome::col(p.bg);
        let pos = cell_to_world(t.pos);
        // The rubrication stack (plan §2.2), all children of the
        // token body so a move carries the whole stack:
        //   ring: a faction-colored disc one ring-width larger than
        //     the body, one z behind (the body covers the interior,
        //     so the visible band is the ring);
        //   casing: a `bg` disc 2px larger still (§3.7 knock-out
        //     stroke, flat — no shadows);
        //   tag: the instance chip on the rim's bottom-right.
        // Circles, not quads: the mockup's combatant nodes are
        // round, and round reads as "token" against the square grid.
        let body = CELL_PX * 0.8;
        // Precompute handles: a closure over `&mut Assets` would
        // conflict with the body's own add() in the same spawn.
        // Strict rubrication (reviewer 2026-12-23): the interior is
        // always dark charcoal (`surface_alt`) — only the outer ring
        // carries faction semantics, so friend/foe reads at a glance
        // without bright fills competing. The decoy marker keeps the
        // body but as a matte warm cast (DM-side tell only; the wire
        // never carries it).
        let body_mat = materials.add(ColorMaterial::from(if t.decoy_hp.is_some() {
            Color::srgb(0.28, 0.19, 0.15) // decoyed: charcoal with a warm cast
        } else {
            crate::chrome::col(p.surface_alt)
        }));
        let ring_mat = materials.add(ColorMaterial::from(ring));
        let casing_mat = materials.add(ColorMaterial::from(bg));
        // The tag chip carries the faction ring color (strict
        // rubrication: semantics live on the ring vocabulary, not
        // the action-accent).
        let tag_mat = materials.add(ColorMaterial::from(ring));
        // Light discs (if the seed carries any): children of the
        // stack, so a move carries the light with the token.
        let light_children: Vec<Entity> = t
            .light
            .map(|r| {
                spawn_light_discs(
                    &mut commands,
                    &mut meshes,
                    &mut materials,
                    t.id,
                    r,
                    crate::chrome::col(theme.map_tokens.light_warm),
                )
            })
            .unwrap_or_default();
        // The body entity itself stays UNSCALED (a move translates
        // it; children ride along), and every disc child carries
        // its own absolute scale — parent scale 1.0 keeps child
        // scales world-true.
        let disc = |diameter: f32, mat: Handle<ColorMaterial>, z: f32| {
            (
                Mesh2d(circle_mesh.clone()),
                MeshMaterial2d(mat),
                Transform::from_xyz(0.0, 0.0, z)
                    .with_scale(Vec3::splat(diameter / CIRCLE_DIAMETER)),
            )
        };
        let token_entity = commands
            .spawn((
                // The body disc is a child too (uniform treatment);
                // the TokenView entity is the stack's anchor.
                // Visibility on the anchor: the disc/tag/text children
                // require it (via Sprite/Mesh2d/Text2d), and Bevy's
                // B0004 check warns per child when the PARENT lacks
                // InheritedVisibility (log spam every spawn/rebuild).
                Visibility::default(),
                Transform::from_translation(pos),
                TokenView {
                    id: t.id,
                    label: t.label.clone(),
                    hp_current: t.hp_current,
                    hp_max: t.hp_max,
                    decoy_hp: t.decoy_hp,
                    body_mat: body_mat.clone(),
                    faction: t.faction,
                    order: i,
                    instance,
                    instance_label: instance_label.clone(),
                    conditions,
                    light: t.light,
                    faction_str: faction_str(t.faction),
                },
                // Shared table content: both windows draw it (layer 0).
                crate::app::TABLE_LAYER,
                children![
                    disc(body, body_mat, 0.0),
                    // 2.5px ring band + 1px bg knock-out casing (the
                    // reviewer's strict-rubrication widths).
                    disc(body + 5.0, ring_mat, -0.5),
                    disc(body + 7.0, casing_mat, -1.0),
                    (
                        Mesh2d(square_mesh.clone()),
                        MeshMaterial2d(tag_mat),
                        Transform::from_xyz(body * 0.35, -body * 0.35, 0.1)
                            .with_scale(Vec3::splat(14.0)),
                        TokenTag,
                    ),
                    // The instance letter rides the node center (mono,
                    // the vendored face): `M`, `S1`, ... — the rail and
                    // the map token read as the same combatant.
                    (
                        Text2d(instance_label.clone()),
                        TextFont {
                            font: fonts.regular.clone().into(),
                            font_size: FontSize::Px(if instance_label.len() > 1 {
                                12.0
                            } else {
                                16.0
                            }),
                            ..default()
                        },
                        TextColor(crate::chrome::col(p.text)),
                        crate::app::TABLE_LAYER,
                        Transform::from_xyz(0.0, -2.0, 0.2),
                    ),
                ],
            ))
            .id();
        // Light discs attach after the spawn (the children! macro
        // takes bundles, not pre-spawned entities).
        if !light_children.is_empty() {
            commands.entity(token_entity).add_children(&light_children);
        }
    }
    let _ = &existing;
}

/// Marker for a token's light discs (children of the token stack,
/// rebuilt whenever `TokenLight` lands). Carries the owning token so
/// a light change despawns only that token's discs.
#[derive(Component)]
pub struct TokenLightDisc(pub TokenId);

/// Light radius in feet -> world px (5 ft per cell).
#[must_use]
pub fn light_radius_px(ft: u16) -> f32 {
    f32::from(ft) * CELL_PX / 5.0
}

/// Spawn the token's light discs (dim halo + bright core, flat
/// warm fills — rubrication: light is live gameplay state, so it
/// earns color; no glow, no shadows). Returns the entities to
/// parent under the token stack.
fn spawn_light_discs(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
    owner: TokenId,
    radii: (u16, u16),
    warm: Color,
) -> Vec<Entity> {
    let (bright, dim) = radii;
    let circle = meshes.add(Circle { radius: 1.0 });
    let mut out = Vec::new();
    // The `light_warm` token (theme crate): the discs were a
    // hardcoded warm tint the theme cycle could not re-skin. Flat
    // washes at 6%/12% alpha — rubrication keeps light a low-opacity
    // wash so grid dots stay readable under it.
    // Dim halo first (behind), bright core on top; both under the
    // token ring (0) and above the map backdrop (-1).
    if dim > 0 {
        out.push(
            commands
                .spawn((
                    Mesh2d(circle.clone()),
                    MeshMaterial2d(materials.add(ColorMaterial::from(warm.with_alpha(0.06)))),
                    Transform::from_xyz(0.0, 0.0, crate::grammar::z::LIGHT_DISCS)
                        .with_scale(Vec3::splat(light_radius_px(dim))),
                    TokenLightDisc(owner),
                    crate::app::TABLE_LAYER,
                ))
                .id(),
        );
    }
    if bright > 0 {
        out.push(
            commands
                .spawn((
                    Mesh2d(circle),
                    MeshMaterial2d(materials.add(ColorMaterial::from(warm.with_alpha(0.12)))),
                    Transform::from_xyz(0.0, 0.0, crate::grammar::z::LIGHT_DISCS + 0.1)
                        .with_scale(Vec3::splat(light_radius_px(bright))),
                    TokenLightDisc(owner),
                    crate::app::TABLE_LAYER,
                ))
                .id(),
        );
    }
    out
}

/// Marks a token's instance-tag chip (child of the token body).
#[derive(Component)]
pub struct TokenTag;

/// Apply actor outcomes to the mirror: token moves land as transform
/// updates; HP views land as pip colors (DM sees truth, the shared
/// layer shows the policy-resolved view — for the local app both
/// windows share layer 0 content, and DM-only annotations ride
/// layer 1 entities).
pub fn apply_outcomes(
    session: Res<crate::session::LocalSession>,
    time: Res<Time>,
    theme: Res<crate::theme::ActiveTheme>,
    mut q: Query<(Entity, &mut TokenView, &mut Transform)>,
    discs: Query<(Entity, &TokenLightDisc)>,
    mut zones: ResMut<ZoneMirror>,
    zone_views: Query<(Entity, &ZoneView)>,
    mut zone_materials: ResMut<Assets<crate::zone_render::ZoneMaterial>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut log: ResMut<crate::log::TableLog>,
    mut badges: ResMut<crate::zone_badges::BadgesDirty>,
    mut zone_focus: ResMut<crate::zone_badges::ZoneFocus>,
) {
    // Log name/label snapshots: built once per frame from the
    // mirror's own state (the applier's queries are mutable, so
    // `record` takes snapshots, not the queries).
    let names: Vec<(blackletter_protocol::ids::TokenId, String)> = q
        .iter()
        .map(|(_, v, _)| (v.id, v.instance_label.clone()))
        .collect();
    let zone_labels: Vec<(blackletter_protocol::ids::ZoneId, String)> = zones
        .zones
        .iter()
        .map(|z| (z.id, z.label.clone()))
        .collect();
    for out in session.drain() {
        // Duplicate acks carry no bodies (the dedup ring caught a
        // replayed op): nothing to record, but read the outcome so
        // the field's use stays explicit.
        if matches!(
            out.outcome,
            blackletter_server::actor::Outcome::Duplicate { .. }
        ) {
            continue;
        }
        crate::log::record(&mut log, &out, &names, &zone_labels);
        for body in out.bodies {
            match body {
                blackletter_protocol::messages::MessageBody::TokenMoved { token, to, .. } => {
                    // The ring/tag stack rides with the body (they
                    // are children of the token entity).
                    for (_, view, mut t) in q.iter_mut() {
                        if view.id == token {
                            t.translation = cell_to_world(Pos(to.0, to.1)).into();
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::DecoySet { token, decoy } => {
                    // DM-cockpit state: the mirror's TokenView keeps
                    // the mask so the inspector's `7/42 [decoy:
                    // 42/42]` annotation and the View-As preview both
                    // see it, and the body disc recolors to the
                    // mask marker (the DM's own tell — the wire
                    // never carries it).
                    for (entity, mut view, _) in q.iter_mut() {
                        if view.id == token {
                            view.decoy_hp = decoy;
                            let color = if decoy.is_some() {
                                Color::srgb(0.28, 0.19, 0.15) // decoyed: charcoal with a warm cast
                            } else {
                                crate::chrome::col(theme.palette.surface_alt)
                            };
                            if let Some(mut mat) = materials.get_mut(&view.body_mat) {
                                mat.color = color;
                            }
                            let _ = entity;
                            break;
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::TokenLight { token, radii_ft } => {
                    // Rebuild only this token's light discs: the
                    // marker carries the owner, so the despawn is
                    // per-token, and the discs respawn as children
                    // of the same stack anchor (moves carry light).
                    let mut anchor = None;
                    for (entity, mut view, _) in q.iter_mut() {
                        if view.id == token {
                            view.light = radii_ft;
                            anchor = Some(entity);
                            break;
                        }
                    }
                    let Some(anchor) = anchor else { continue };
                    for (e, disc) in discs.iter() {
                        if disc.0 == token {
                            commands.entity(e).despawn();
                        }
                    }
                    if let Some(radii) = radii_ft {
                        let kids = spawn_light_discs(
                            &mut commands,
                            &mut meshes,
                            &mut materials,
                            token,
                            radii,
                            crate::chrome::col(theme.map_tokens.light_warm),
                        );
                        commands.entity(anchor).add_children(&kids);
                    }
                }
                blackletter_protocol::messages::MessageBody::HpDelta { token, hp, .. } => {
                    // Re-sync the token's HP from the projected view
                    // (HP was seed-time only before this body). The
                    // Number variant is the viewer's own truth or a
                    // decoy — indistinguishable by design, and the
                    // mirror renders exactly what this viewer is
                    // entitled to. Band/Hidden leave the numbers
                    // alone (the coarse view is a Phase 4 render
                    // concern).
                    if let blackletter_protocol::view::HpView::Number { current, max } = hp {
                        for (_, mut view, _) in q.iter_mut() {
                            if view.id == token {
                                view.hp_current = current;
                                view.hp_max = max;
                                break;
                            }
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::Pinged { cell } => {
                    // A single expanding 1px ring (the `ping`
                    // token), not a filled square: attention without
                    // a blob over the tile. The motion budget is
                    // grammar's ease-out (no bounce, no idle).
                    let at = cell_to_world(Pos(cell.0, cell.1));
                    let ring = meshes.add(bevy::mesh::primitives::AnnulusMeshBuilder::new(
                        CELL_PX * 0.45,
                        CELL_PX * 0.45 + crate::grammar::HAIRLINE_PX,
                        48,
                    ));
                    commands.spawn((
                        Mesh2d(ring),
                        MeshMaterial2d(materials.add(ColorMaterial::from(
                            crate::chrome::col(theme.map_tokens.ping).with_alpha(0.9),
                        ))),
                        Transform::from_xyz(at.x, at.y, crate::grammar::z::PINGS),
                        Ping {
                            born: time.elapsed_secs(),
                        },
                        crate::app::TABLE_LAYER,
                    ));
                }
                blackletter_protocol::messages::MessageBody::ZonePlaced {
                    zone,
                    label,
                    shape,
                    tags,
                    caster,
                    ..
                } => {
                    // Mirror-side: the actor already resolved tags
                    // from the corpus; the view data caches what the
                    // renderer and hit-testing need. `hidden` zones
                    // (Spike Growth camouflage) draw on the DM layer
                    // only — the projection layer's per-viewer tag
                    // filter lands with the networked player path.
                    let view = ZoneViewData {
                        id: zone,
                        shape,
                        role: crate::zone_render::role_for_tags(&tags),
                        label,
                        hidden: tags.iter().any(|t| t == "hidden"),
                        caster,
                    };
                    zones.zones.retain(|z| z.id != view.id);
                    let index = zones.zones.len();
                    zones.zones.push(view.clone());
                    badges.0 = true;
                    crate::zone_render::spawn_zone(
                        &mut commands,
                        &mut meshes,
                        &mut zone_materials,
                        &theme,
                        &view,
                        index,
                    );
                }
                blackletter_protocol::messages::MessageBody::ZoneEnded { zone } => {
                    zones.zones.retain(|z| z.id != zone);
                    if zone_focus.0 == Some(zone) {
                        zone_focus.0 = None;
                    }
                    badges.0 = true;
                    for (e, view) in zone_views.iter() {
                        if view.id == zone {
                            commands.entity(e).despawn();
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::ZoneUpdated { zone, shape } => {
                    // A moving aura re-centered (the actor moved its
                    // caster): replace the view's shape and respawn
                    // the quad at the new center. Same despawn +
                    // spawn path as ZonePlaced — one quad per zone,
                    // rebuilt only when the actor says it moved.
                    for (e, view) in zone_views.iter() {
                        if view.id == zone {
                            commands.entity(e).despawn();
                        }
                    }
                    // Index first (immutable), then the write, then
                    // the clone for the spawner: one borrow at a time.
                    let index = zones.zones.iter().position(|z| z.id == zone);
                    if let Some(i) = index {
                        zones.zones[i].shape = shape;
                        badges.0 = true;
                        let view = zones.zones[i].clone();
                        crate::zone_render::spawn_zone(
                            &mut commands,
                            &mut meshes,
                            &mut zone_materials,
                            &theme,
                            &view,
                            i,
                        );
                    }
                }
                blackletter_protocol::messages::MessageBody::ConcentrationPrompt { caster, dc } => {
                    zones.prompts.retain(|p| p.caster != caster);
                    zones.prompts.push(ConcPrompt { caster, dc });
                }
                blackletter_protocol::messages::MessageBody::ConcentrationSet {
                    token,
                    concentrating,
                } => {
                    // The holder flag is the actor's truth (a tether
                    // set it, a drop/teardown cleared it): the rail's
                    // status pill follows through conditions.
                    for (_, mut view, _) in q.iter_mut() {
                        if view.id == token {
                            if concentrating {
                                if !view.conditions.iter().any(|c| c == "concentrating") {
                                    view.conditions.push("concentrating".into());
                                }
                            } else {
                                view.conditions.retain(|c| c != "concentrating");
                            }
                            break;
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::ZoneLinked { zone, caster } => {
                    // The tether changed (LinkZone, or undo's restore
                    // diff correcting it): the view data follows; the
                    // quad itself is untouched (a tether is geometry-
                    // free). The badge/sidebar re-read on change.
                    if let Some(v) = zones.zones.iter_mut().find(|v| v.id == zone) {
                        v.caster = caster;
                        badges.0 = true;
                    }
                }
                blackletter_protocol::messages::MessageBody::ConcentrationBroken {
                    caster,
                    zones: gone,
                } => {
                    zones.prompts.retain(|p| p.caster != caster);
                    badges.0 = true;
                    for z in gone {
                        if zone_focus.0 == Some(z) {
                            zone_focus.0 = None;
                        }
                        zones.zones.retain(|v| v.id != z);
                        for (e, view) in zone_views.iter() {
                            if view.id == z {
                                commands.entity(e).despawn();
                            }
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::RoundAdvanced { expired, .. } => {
                    badges.0 = true;
                    for z in expired {
                        if zone_focus.0 == Some(z) {
                            zone_focus.0 = None;
                        }
                        zones.zones.retain(|v| v.id != z);
                        for (e, view) in zone_views.iter() {
                            if view.id == z {
                                commands.entity(e).despawn();
                            }
                        }
                    }
                }
                blackletter_protocol::messages::MessageBody::Roll(card) => {
                    // Newest-last, bounded: the reaction menu answers
                    // the head of the queue.
                    zones.cards.retain(|c| c.spec_op != card.spec_op);
                    zones.cards.push(card.clone());
                    if zones.cards.len() > 16 {
                        zones.cards.remove(0);
                    }
                }
                blackletter_protocol::messages::MessageBody::Rejected {
                    op_id,
                    kind,
                    reason,
                } => {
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

/// Owns the render-side mirror state: the zone/card mirror. Zone
/// rendering lives in `zone_render` (one SDF quad per zone).
pub struct MirrorPlugin;

impl bevy::app::Plugin for MirrorPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.init_resource::<ZoneMirror>();
    }
}

/// Mirror-side zone truth (render + hit-test only; the actor owns
/// the authoritative `Encounter.zones`). Fed by `ZonePlaced` /
/// `ZoneEnded` bodies. `hidden` is the `Hidden` tag (Spike Growth's
/// "camouflaged to look natural"): hidden zones draw on the DM
/// layer only — the player window never sees them until detection
/// work lands.
#[derive(bevy::prelude::Resource, Default)]
pub struct ZoneMirror {
    pub zones: Vec<ZoneViewData>,
    /// Open concentration prompts (2014 PHB: damage forces the CON
    /// save). The DM answers with `y` (break + one-key teardown) or
    /// ignores the prompt (the save was made). Newest last; the
    /// banner shows the head.
    pub prompts: Vec<ConcPrompt>,
    /// The newest resolved RollCards (the actor is the authority;
    /// this mirror feeds the reaction menu's "react to this roll"
    /// path). Bounded to the newest 16 — reaction windows are
    /// immediate.
    pub cards: Vec<blackletter_protocol::rolls::RollCard>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConcPrompt {
    pub caster: blackletter_protocol::ids::TokenId,
    pub dc: u8,
}

#[derive(Debug, Clone)]
pub struct ZoneViewData {
    pub id: blackletter_protocol::ids::ZoneId,
    pub shape: blackletter_protocol::commands::ZoneShape,
    /// Render role resolved from the corpus tags at mirror time
    /// (`zone_render::role_for_tags`): the pattern + semantic border
    /// family the zone draws with, and its theme-sync key.
    pub role: crate::zone_render::ZoneRole,
    /// Corpus-resolved name for the zone label chip + the readout
    /// pill's zone line (the chip itself lands with the label
    /// rendering pass; kept here so hit-testing has the full view).
    pub label: String,
    pub hidden: bool,
    /// The caster whose concentration this zone rides (`None` =
    /// untethered). Drives the tether hairline and the effects
    /// sidebar's owner line; the actor is the authority (ZonePlaced
    /// carries it, ZoneLinked corrects it, undo's restore diff
    /// re-emits it).
    pub caster: Option<blackletter_protocol::ids::TokenId>,
}

impl ZoneMirror {
    /// Zones covering a cell, in placement order (last = drawn on
    /// top = the one `q` ends).
    #[must_use]
    pub fn zones_at(
        &self,
        cell: blackletter_table::grid::Pos,
    ) -> Vec<blackletter_protocol::ids::ZoneId> {
        self.zones
            .iter()
            .filter(|z| blackletter_table::zones::shape_covers(&z.shape, cell))
            .map(|z| z.id)
            .collect()
    }
}

/// Marks the mirror entity for one zone (one SDF quad per zone;
/// `ZoneEnded` despawns it in one shot). Carries the role so the
/// theme swap can re-push the right semantic colors.
#[derive(Component)]
pub struct ZoneView {
    pub id: blackletter_protocol::ids::ZoneId,
    pub role: crate::zone_render::ZoneRole,
}

/// Render ping rings from outcome bodies + age them out. One
/// bounded ease-out expansion (grammar's motion budget: 300ms, no
/// idle), then a clean despawn back to zero draw.
/// TABLE_LAYER: both windows see it (attention is shared).
pub fn ping_visuals(
    time: Res<Time>,
    mut commands: Commands,
    mut pings: Query<(
        Entity,
        &Ping,
        &MeshMaterial2d<ColorMaterial>,
        &mut Transform,
    )>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    for (e, p, mat, mut t) in pings.iter_mut() {
        let age = time.elapsed_secs() - p.born;
        if age > crate::grammar::VFX_MAX_SECS {
            commands.entity(e).despawn();
            continue;
        }
        // Expand with the shared ease-out, fade linearly to zero.
        let k = age / crate::grammar::VFX_MAX_SECS;
        t.scale = Vec3::splat(1.0 + crate::grammar::ease_out(k) * 0.6);
        if let Some(mut m) = materials.get_mut(mat) {
            m.color.set_alpha(0.9 * (1.0 - k));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_tags_disambiguate_shared_names() {
        let labels = [
            "Mira".to_string(),
            "Skeleton".into(),
            "Skeleton".into(),
            "Skeleton".into(),
        ];
        let tags = instance_tags(&labels);
        assert_eq!(tags[0], (1, "M".into()));
        assert_eq!(tags[1], (1, "S1".into()));
        assert_eq!(tags[2], (2, "S2".into()));
        assert_eq!(tags[3], (3, "S3".into()));
    }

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
        assert_eq!(
            world_to_cell(Vec3::new(CELL_PX - 0.01, 0.0, 0.0)),
            Pos(0, 0)
        );
    }
}
