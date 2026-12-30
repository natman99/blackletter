//! Per-viewer projection (plan §"Visibility Model", enforced at
//! fan-out): the actor's broadcast bodies are the DM-truth stream;
//! the hub renders each one *for each viewer* before it crosses a
//! socket. This is the zero-leak invariant's enforcement point —
//! the policy itself never crosses the wire, and a masked value
//! renders **byte-identical** to a true one: `Decoy(42)` and
//! `Exact(42)` both serialize to `HpView::Number { 42 }` (the gate
//! test asserts it on the serialized bytes, not the enum).
//!
//! The rules, in one place:
//! - **HP** re-renders through `hp_policy`/`render_hp`: players see
//!   their own token fully, others as the band, a decoy as the
//!   authored number — indistinguishable from truth.
//! - **Hidden zones** (the `hidden` tag — authored semantics, never
//!   inferred) are *absent* from non-DM streams: no `ZonePlaced`, no
//!   `ZoneEnded`, no "hidden" flag. Absence, not a marker.
//! - **Whispers** route by session: recipients get
//!   `Chat { whisper: true }`, non-recipients get nothing,
//!   PublicScreen never receives them (plan §Whispers).
//! - **DM-only bodies** (`DecoySet`) never cross to non-DM viewers;
//!   instead they synthesize a `TokenHp` carrying the masked number,
//!   so a decoy edit lands on players exactly as a true HP change
//!   would (identical data, identical bytes).
//! - **Custom bodies** pass through by default (the ecosystem's
//!   escape hatch); a campaign may register a filter hook to apply
//!   its own policy — the hub never guesses at custom semantics.
//!
//! Truth source: the hub fans out ON the actor thread, so it holds
//! `&actor.world` — HP truth and zone tags read live from the world,
//! no second copy to go stale. The one remembered fact is which zone
//! ids were hidden: `EndZone` removes the zone from the world before
//! `ZoneEnded` fans out, so the tag is gone by then.

use std::collections::HashSet;

use blackletter_protocol::ids::{SessionId, TokenId, ZoneId};
use blackletter_protocol::messages::{
    MessageBody, PlayerProjection, ProjectionToken, ProjectionZone,
};
use blackletter_server::actor::World;
use blackletter_table::policy::{HpTruth, Viewer, hp_policy, render_hp, render_slots};

/// Who a registered session is, as the auth hook decided. The role
/// a connection *claimed* in `Hello` is not trusted — this type is
/// the hook's answer, and it is what projection keys on.
#[derive(Debug, Clone, PartialEq)]
pub enum Role {
    Dm,
    Player {
        /// The player's own token, when they claimed one (own sheet
        /// renders fully; the masks govern what OTHERS see).
        own: Option<TokenId>,
    },
    /// The spoiler-free viewer (player window / stream capture).
    PublicScreen,
}

impl Role {
    #[must_use]
    pub fn viewer(&self, session: SessionId) -> Viewer {
        match self {
            Role::Dm => Viewer::Dm,
            Role::Player { .. } => Viewer::Player(session),
            Role::PublicScreen => Viewer::PublicScreen,
        }
    }
}

/// The remembered hidden-zone ids (the one fact the world no longer
/// holds by the time the end-of-zone body fans out). Fed from
/// `ZonePlaced` tags on the actor thread.
#[derive(Default)]
pub struct HiddenZones(HashSet<ZoneId>);

impl HiddenZones {
    pub fn absorb(&mut self, body: &MessageBody) {
        match body {
            MessageBody::ZonePlaced { zone, tags, .. } => {
                if tags.iter().any(|t| t == "hidden") {
                    self.0.insert(*zone);
                }
            }
            MessageBody::ZoneEnded { zone } => {
                self.0.remove(zone);
            }
            _ => {}
        }
    }

    #[must_use]
    pub fn contains(&self, zone: &ZoneId) -> bool {
        self.0.contains(zone)
    }
}

/// The per-viewer snapshot a Welcome carries (the connect/reconnect
/// state a client renders before deltas arrive).
#[must_use]
pub fn welcome_projection(
    world: &World,
    hidden: &HiddenZones,
    role: &Role,
    session: SessionId,
) -> PlayerProjection {
    let viewer = role.viewer(session);
    let own = own_token(role);
    let mut tokens = Vec::new();
    let mut zones = Vec::new();
    for enc in world.encounters.values() {
        for t in &enc.tokens {
            tokens.push(ProjectionToken {
                token: t.id,
                encounter: enc.id,
                pos: (t.pos.0, t.pos.1),
                label: t.label.clone(),
                hp: render_hp(&hp_policy(
                    &viewer,
                    own == Some(t.id),
                    HpTruth {
                        current: t.hp_current,
                        max: t.hp_max,
                    },
                    t.decoy_hp.map(decoy_truth),
                )),
                slots: render_slots(&viewer, own == Some(t.id), t.slots.clone()),
                conditions: t.conditions.clone(),
            });
        }
        for z in &enc.zones {
            if viewer != Viewer::Dm
                && (hidden.contains(&z.id) || z.tags.iter().any(|t| t.to_string() == "hidden"))
            {
                continue; // absent, not flagged
            }
            zones.push(ProjectionZone {
                zone: z.id,
                encounter: enc.id,
                label: z.label.clone(),
                shape: z.shape.clone(),
                tags: z.tags.iter().map(|t| t.to_string()).collect(),
            });
        }
    }
    PlayerProjection { tokens, zones }
}

fn own_token(role: &Role) -> Option<TokenId> {
    match role {
        Role::Player { own } => *own,
        _ => None,
    }
}

/// The campaign's optional policy over custom bodies: rewrite or
/// drop. `None` result = the viewer receives nothing for it.
pub type CustomFilter =
    dyn Fn(&str, &serde_json::Value, &Role) -> Option<serde_json::Value> + Send + Sync;

/// The world's truth for a token (None = unknown token: the body is
/// stale, drop it rather than guess a view). The decoy mask is
/// stored as a `(current, max)` tuple on the token; the policy
/// engine takes an `HpTruth`, so it converts here.
fn truth(world: &World, token: TokenId) -> Option<(HpTruth, Option<HpTruth>)> {
    world
        .encounters
        .values()
        .flat_map(|e| e.tokens.iter())
        .find(|t| t.id == token)
        .map(|t| {
            (
                HpTruth {
                    current: t.hp_current,
                    max: t.hp_max,
                },
                t.decoy_hp.map(|(c, m)| HpTruth { current: c, max: m }),
            )
        })
}

/// The token's decoy mask as the policy engine wants it.
fn decoy_truth(decoy: (i32, i32)) -> HpTruth {
    HpTruth {
        current: decoy.0,
        max: decoy.1,
    }
}

/// Project one DM-truth body for one viewer. `None` = the viewer
/// receives NOTHING for this body (absence, not a flag). A single
/// body may fan out as several (a `DecoySet` becomes a `TokenHp`
/// for players), hence `Vec`.
#[must_use]
pub fn project(
    body: &MessageBody,
    role: &Role,
    session: SessionId,
    world: &World,
    hidden: &HiddenZones,
    custom_filter: Option<&CustomFilter>,
) -> Vec<MessageBody> {
    let viewer = role.viewer(session);
    let own = own_token(role);

    // HP bodies re-render through the policy engine (the actor's
    // Number is the DM-truth view; players get their tier).
    match body {
        MessageBody::TokenHp { token, .. } => {
            let Some((truth, decoy)) = truth(world, *token) else {
                return Vec::new();
            };
            return vec![MessageBody::TokenHp {
                token: *token,
                hp: render_hp(&hp_policy(&viewer, own == Some(*token), truth, decoy)),
            }];
        }
        MessageBody::HpDelta { token, delta, .. } => {
            let Some((truth, decoy)) = truth(world, *token) else {
                return Vec::new();
            };
            return vec![MessageBody::HpDelta {
                token: *token,
                delta: *delta,
                hp: render_hp(&hp_policy(&viewer, own == Some(*token), truth, decoy)),
            }];
        }
        // The decoy mask is DM-cockpit state. Players instead get a
        // TokenHp carrying the masked number — the same body shape
        // and the same bytes a true HP change would produce, so a
        // decoy edit is indistinguishable from a real one.
        MessageBody::DecoySet { token, decoy } => {
            if viewer == Viewer::Dm {
                return vec![body.clone()];
            }
            let Some((_, _)) = truth(world, *token) else {
                return Vec::new();
            };
            let shown = match decoy {
                Some(d) => decoy_truth(*d),
                // Cleared: the player falls back to their tier.
                None => {
                    let Some((truth, _)) = truth(world, *token) else {
                        return Vec::new();
                    };
                    return vec![MessageBody::TokenHp {
                        token: *token,
                        hp: render_hp(&hp_policy(&viewer, own == Some(*token), truth, None)),
                    }];
                }
            };
            return vec![MessageBody::TokenHp {
                token: *token,
                hp: render_hp(&hp_policy(&viewer, own == Some(*token), shown, Some(shown))),
            }];
        }
        // Hidden zones: absent from non-DM streams, end and
        // re-center included (a moving hidden zone's updates would
        // leak its caster's position to viewers who never saw the
        // zone at all).
        // A tether on a hidden zone leaks the zone's existence (and
        // its caster), so it rides the same filter.
        MessageBody::ZonePlaced { zone, .. }
        | MessageBody::ZoneEnded { zone }
        | MessageBody::ZoneUpdated { zone, .. }
        | MessageBody::ZoneLinked { zone, .. } => {
            if viewer != Viewer::Dm && hidden.contains(zone) {
                return Vec::new();
            }
            return vec![body.clone()];
        }
        // Whispers: recipients get the chat line, nobody else gets
        // anything; PublicScreen never receives them.
        MessageBody::Whispered { to, from, text } => {
            let recipient = viewer != Viewer::PublicScreen && to.contains(&session);
            if viewer == Viewer::Dm || recipient {
                return vec![MessageBody::Chat {
                    from: from.clone(),
                    text: text.clone(),
                    whisper: true,
                }];
            }
            return Vec::new();
        }
        // Custom content: passthrough by default; the campaign's
        // filter hook may rewrite or drop.
        MessageBody::Custom { kind, payload } => match custom_filter {
            None => return vec![body.clone()],
            Some(f) => {
                return f(kind, payload, role)
                    .map(|payload| MessageBody::Custom {
                        kind: kind.clone(),
                        payload,
                    })
                    .into_iter()
                    .collect();
            }
        },
        _ => {}
    }
    vec![body.clone()]
}
