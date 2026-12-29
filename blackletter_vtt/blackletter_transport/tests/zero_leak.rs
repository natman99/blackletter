//! The zero-leak gates (plan §"Zero-Leak Invariant", enforced at
//! fan-out by `project.rs`). These are the tests the whole
//! visibility model stands on: what a viewer receives must be
//! byte-identical to what they would receive if the *shown* value
//! were the truth. A sniffer comparing wire bytes learns nothing
//! about what the table hides.

use blackletter_protocol::ids::{EncounterId, SessionId, TokenId, ZoneId};
use blackletter_protocol::messages::MessageBody;
use blackletter_server::actor::World;
use blackletter_table::state::{Encounter, Token};

use blackletter_transport::project::{self, HiddenZones, Role};

fn world_with(tokens: Vec<Token>) -> World {
    let mut enc = Encounter::default();
    enc.tokens = tokens;
    let mut w = World::default();
    w.encounters.insert(enc.id, enc);
    w
}

fn token(id: TokenId, hp: (i32, i32), decoy: Option<(i32, i32)>) -> Token {
    Token {
        id,
        encounter: EncounterId::new_v4(),
        label: "Testy".into(),
        pos: blackletter_table::grid::Pos(0, 0),
        faction: blackletter_table::state::Faction::Neutral,
        hp_current: hp.0,
        hp_max: hp.1,
        temp_hp: 0,
        decoy_hp: decoy,
        slots: vec![(1, 2)],
        conditions: vec![],
        concentrating: false,
        exhaustion: 0,
        death_saves: (0, 0),
        light: None,
        combat_revision: 0,
        sheet: None,
    }
}

/// Serialize a body to its wire bytes (the comparison that matters:
/// what a sniffer sees, not what the enum says).
fn wire(body: &MessageBody) -> String {
    serde_json::to_string(body).unwrap()
}

fn project_one(
    body: &MessageBody,
    role: &Role,
    session: SessionId,
    world: &World,
    hidden: &HiddenZones,
) -> Vec<MessageBody> {
    project::project(body, role, session, world, hidden, None)
}

#[test]
fn a_decoy_number_is_byte_identical_to_an_exact_read_of_that_number() {
    // The invariant (policy.rs's own formulation, applied at
    // fan-out): `Decoy(42)` renders byte-identical to `Exact(42)`.
    // A player under a mask receives a plain Number view — the same
    // bytes an entitled exact read of the masked value would carry.
    // Nothing on the wire says "mask", "band", or the true 7.
    let tok = TokenId::new_v4();
    let session = SessionId::new_v4();
    let role = Role::Player { own: None };

    // Table truth: 7/42, decoy mask 42/42.
    let masked_world = world_with(vec![token(tok, (7, 42), Some((42, 42)))]);

    let body = MessageBody::TokenHp {
        token: tok,
        hp: blackletter_protocol::view::HpView::Number {
            current: 7,
            max: 42,
        },
    };
    let under_mask = project_one(
        &body,
        &role,
        session,
        &masked_world,
        &HiddenZones::default(),
    );
    assert_eq!(under_mask.len(), 1);
    // What an Exact(42/42) policy would put on the wire:
    let exact_read = MessageBody::TokenHp {
        token: tok,
        hp: blackletter_protocol::view::HpView::Number {
            current: 42,
            max: 42,
        },
    };
    assert_eq!(
        wire(&under_mask[0]),
        wire(&exact_read),
        "the masked view is indistinguishable from an exact read of the shown value"
    );
    let w = wire(&under_mask[0]);
    // Field-scoped: a bare "7" appears in UUIDs; the HP fields do not.
    assert!(
        !w.contains("\"current\":7") && !w.contains("\"max\":7"),
        "the true value never appears: {w}"
    );
    assert!(
        !w.contains("band") && !w.contains("decoy"),
        "no tier markers: {w}"
    );
}

#[test]
fn authoring_a_decoy_lands_on_players_as_a_plain_hp_update() {
    // DecoySet is DM-cockpit state. Players must receive something
    // that looks exactly like an ordinary HP body — same shape,
    // same bytes as a true change to the masked number.
    let tok = TokenId::new_v4();
    let session = SessionId::new_v4();
    let world = world_with(vec![token(tok, (7, 42), Some((42, 42)))]);

    let dm = project_one(
        &MessageBody::DecoySet {
            token: tok,
            decoy: Some((42, 42)),
        },
        &Role::Dm,
        SessionId::new_v4(),
        &world,
        &HiddenZones::default(),
    );
    assert!(
        matches!(&dm[0], MessageBody::DecoySet { .. }),
        "the DM sees the mask"
    );

    let player = project_one(
        &MessageBody::DecoySet {
            token: tok,
            decoy: Some((42, 42)),
        },
        &Role::Player { own: None },
        session,
        &world,
        &HiddenZones::default(),
    );
    assert_eq!(player.len(), 1);
    // The player's body is a TokenHp carrying the masked number —
    // byte-identical to what a real 42/42 HP body would carry.
    let ordinary = MessageBody::TokenHp {
        token: tok,
        hp: blackletter_protocol::view::HpView::Number {
            current: 42,
            max: 42,
        },
    };
    assert_eq!(wire(&player[0]), wire(&ordinary));
}

#[test]
fn players_see_bands_for_other_tokens_never_numbers() {
    let tok = TokenId::new_v4();
    let world = world_with(vec![token(tok, (10, 42), None)]);
    let out = project_one(
        &MessageBody::TokenHp {
            token: tok,
            hp: blackletter_protocol::view::HpView::Number {
                current: 10,
                max: 42,
            },
        },
        &Role::Player { own: None },
        SessionId::new_v4(),
        &world,
        &HiddenZones::default(),
    );
    let wire = wire(&out[0]);
    assert!(wire.contains("bloodied"), "the band tier renders: {wire}");
    assert!(
        !wire.contains("10") && !wire.contains("42"),
        "no numbers leak: {wire}"
    );
}

#[test]
fn own_token_renders_fully_even_under_a_decoy() {
    // The sheet is the player's: their own HP is always truth.
    let tok = TokenId::new_v4();
    let session = SessionId::new_v4();
    let world = world_with(vec![token(tok, (7, 42), Some((42, 42)))]);
    let out = project_one(
        &MessageBody::TokenHp {
            token: tok,
            hp: blackletter_protocol::view::HpView::Number {
                current: 7,
                max: 42,
            },
        },
        &Role::Player { own: Some(tok) },
        session,
        &world,
        &HiddenZones::default(),
    );
    let wire = wire(&out[0]);
    assert!(wire.contains("\"current\":7"), "own truth: {wire}");
}

#[test]
fn hidden_zones_are_absent_not_flagged() {
    let zone = ZoneId::new_v4();
    let enc = EncounterId::new_v4();
    let mut hidden = HiddenZones::default();
    let placed = MessageBody::ZonePlaced {
        zone,
        encounter: enc,
        label: "Spike Growth".into(),
        shape: blackletter_protocol::commands::ZoneShape::Circle {
            center: (0, 0),
            radius_ft: 20,
        },
        tags: vec!["hidden".into(), "difficult-terrain".into()],
    };
    hidden.absorb(&placed);
    let world = World::default();

    // DM sees it; players and the public screen see NOTHING — not a
    // stripped row, not a "hidden" flag: nothing at all.
    assert_eq!(
        project_one(&placed, &Role::Dm, SessionId::new_v4(), &world, &hidden).len(),
        1
    );
    for role in [Role::Player { own: None }, Role::PublicScreen] {
        assert!(
            project_one(&placed, &role, SessionId::new_v4(), &world, &hidden).is_empty(),
            "hidden zone absent for {role:?}"
        );
        let ended = MessageBody::ZoneEnded { zone };
        assert!(
            project_one(&ended, &role, SessionId::new_v4(), &world, &hidden).is_empty(),
            "its end is absent too (no teardown leak)"
        );
    }
    // A visible zone crosses for everyone.
    let open = MessageBody::ZonePlaced {
        zone: ZoneId::new_v4(),
        encounter: enc,
        label: "Fire".into(),
        shape: blackletter_protocol::commands::ZoneShape::Circle {
            center: (0, 0),
            radius_ft: 20,
        },
        tags: vec![],
    };
    assert_eq!(
        project_one(
            &open,
            &Role::PublicScreen,
            SessionId::new_v4(),
            &world,
            &hidden
        )
        .len(),
        1
    );
}

#[test]
fn whispers_reach_recipients_and_nothing_else() {
    let alice = SessionId::new_v4();
    let bob = SessionId::new_v4();
    let world = World::default();
    let whisper = MessageBody::Whispered {
        to: vec![alice],
        from: "dm".into(),
        text: "the goblin flanks you".into(),
    };

    let to_alice = project_one(
        &whisper,
        &Role::Player { own: None },
        alice,
        &world,
        &HiddenZones::default(),
    );
    assert_eq!(to_alice.len(), 1);
    assert!(matches!(
        &to_alice[0],
        MessageBody::Chat { whisper: true, .. }
    ));

    // Bob: nothing. Not a redacted line, not a flag — nothing.
    assert!(
        project_one(
            &whisper,
            &Role::Player { own: None },
            bob,
            &world,
            &HiddenZones::default()
        )
        .is_empty()
    );
    // PublicScreen never receives whispers (plan §Whispers).
    assert!(
        project_one(
            &whisper,
            &Role::PublicScreen,
            SessionId::new_v4(),
            &world,
            &HiddenZones::default()
        )
        .is_empty()
    );
    // The DM authored it: they see their own whisper line.
    let dm = project_one(
        &whisper,
        &Role::Dm,
        SessionId::new_v4(),
        &world,
        &HiddenZones::default(),
    );
    assert!(matches!(&dm[0], MessageBody::Chat { text, .. } if text == "the goblin flanks you"));
}

#[test]
fn custom_bodies_pass_through_and_a_campaign_filter_can_scope_them() {
    // Default: passthrough (the hub never guesses at custom kinds).
    let custom = MessageBody::Custom {
        kind: "shale:session-note".into(),
        payload: serde_json::json!({"note": "Wash.md"}),
    };
    let world = World::default();
    let out = project_one(
        &custom,
        &Role::Player { own: None },
        SessionId::new_v4(),
        &world,
        &HiddenZones::default(),
    );
    assert_eq!(wire(&out[0]), wire(&custom));

    // A campaign's filter hook: scope a kind to the DM only.
    let filter: &project::CustomFilter = &|kind, _payload, role| {
        if kind.starts_with("shale:") && *role != Role::Dm {
            None
        } else {
            Some(_payload.clone())
        }
    };
    let dm_out = project::project(
        &custom,
        &Role::Dm,
        SessionId::new_v4(),
        &world,
        &HiddenZones::default(),
        Some(filter),
    );
    assert_eq!(dm_out.len(), 1);
    let p_out = project::project(
        &custom,
        &Role::Player { own: None },
        SessionId::new_v4(),
        &world,
        &HiddenZones::default(),
        Some(filter),
    );
    assert!(
        p_out.is_empty(),
        "the campaign's policy scoped the kind out"
    );
}

#[test]
fn welcome_projection_hides_what_the_viewer_may_not_see() {
    let tok = TokenId::new_v4();
    let session = SessionId::new_v4();
    let mut world = world_with(vec![token(tok, (7, 42), Some((42, 42)))]);
    // A hidden zone in the same world.
    let enc = *world.encounters.keys().next().unwrap();
    world
        .encounters
        .get_mut(&enc)
        .unwrap()
        .zones
        .push(blackletter_table::zones::Zone {
            id: ZoneId::new_v4(),
            encounter: enc,
            spell_index: Some("spike-growth".into()),
            label: "Spike Growth".into(),
            shape: blackletter_protocol::commands::ZoneShape::Circle {
                center: (0, 0),
                radius_ft: 20,
            },
            tags: vec![blackletter_types::sheet::spells::ZoneTag::Hidden],
            rounds_left: None,
            link: None,
        });
    let hidden = HiddenZones::default();

    let dm = project::welcome_projection(&world, &hidden, &Role::Dm, SessionId::new_v4());
    assert_eq!(dm.tokens.len(), 1);
    assert_eq!(dm.zones.len(), 1, "the DM sees the hidden zone");

    // A second token, no mask: the band tier (no numbers).
    let plain = TokenId::new_v4();
    world
        .encounters
        .get_mut(&enc)
        .unwrap()
        .tokens
        .push(token(plain, (10, 42), None));

    let player = project::welcome_projection(&world, &hidden, &Role::Player { own: None }, session);
    assert!(
        player.zones.is_empty(),
        "hidden zone absent from the snapshot"
    );
    let wire = serde_json::to_string(&player.tokens).unwrap();
    // The masked token renders the mask as a plain number (the mask
    // is meant to be believed); the unmasked token renders as the
    // band tier — no numbers.
    assert!(
        wire.contains("\"current\":42"),
        "the mask is believed: {wire}"
    );
    assert!(
        wire.contains("bloodied"),
        "unmasked tokens render as bands: {wire}"
    );
    assert!(
        !wire.contains("\"current\":7"),
        "the true 7 never appears: {wire}"
    );
    assert!(
        !wire.contains("\"current\":10"),
        "the unmasked token's number never appears: {wire}"
    );
}
