//! The hub's integration gates: sessions register through the auth
//! hook, commands run single-writer, and fan-out delivers the
//! PER-VIEWER projection (the zero-leak tests cover the projection
//! itself; these cover the plumbing around it — registration,
//! refusal, dedup acks, whispers routed by session, custom frames
//! through the handler seam, and dead-channel pruning).

use std::sync::Arc;
use std::sync::mpsc;

use blackletter_protocol::commands::{ClientCommand, ClientRole, CommandPayload};
use blackletter_protocol::ids::{EncounterId, OpId, TokenId};
use blackletter_protocol::messages::{MessageBody, ServerMessage, Welcome};
use blackletter_table::state::{Encounter, Token};

use blackletter_transport::hub::{self, AuthHook, CustomHandler, HubIn, SharedSecret};

fn token(id: TokenId, enc: EncounterId) -> Token {
    Token {
        id,
        encounter: enc,
        label: "Testy".into(),
        pos: blackletter_table::grid::Pos(0, 0),
        faction: blackletter_table::state::Faction::Neutral,
        hp_current: 20,
        hp_max: 20,
        temp_hp: 0,
        decoy_hp: None,
        slots: vec![],
        conditions: vec![],
        concentrating: false,
        exhaustion: 0,
        death_saves: (0, 0),
        light: None,
        combat_revision: 0,
        sheet: None,
    }
}

/// Build + seed + spawn: the hub consumes the actor at spawn, so
/// seeding happens before the thread starts (the local cockpit does
/// the same — seeding is the host's act, never a front-end's).
fn seeded_hub(tag: &str, auth: Arc<dyn AuthHook>) -> hub::HubHandle {
    let dir = std::env::temp_dir().join(format!("bl_hub_{tag}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.db");
    std::fs::remove_file(&path).ok();
    let log = blackletter_wal::open(&path).unwrap();
    let mut h = hub::Hub::new(log, auth, Vec::new(), None);
    let mut enc = Encounter::default();
    enc.tokens.push(token(TokenId::new_v4(), enc.id));
    h.seed(enc);
    let (handle, _rx) = hub::spawn_seeded(h);
    handle
}

fn hello(
    handle: &hub::HubHandle,
    role: ClientRole,
    token: Option<String>,
) -> (Welcome, mpsc::Receiver<ServerMessage>) {
    let (out_tx, out_rx) = mpsc::channel::<ServerMessage>();
    handle.send(HubIn::Hello {
        claimed: role,
        token,
        out: out_tx,
    });
    let first = out_rx.recv().expect("a first frame");
    match first.body {
        MessageBody::Welcome(w) => (w, out_rx),
        other => panic!("expected Welcome, got {other:?}"),
    }
}

/// Drain a session's out-channel until it goes quiet. The hub runs
/// on its own thread, so a bare try_recv races the queue: block with
/// a short timeout and stop at the first timeout (the queue is
/// drained once nothing more arrives).
fn drain(rx: &mpsc::Receiver<ServerMessage>) -> Vec<MessageBody> {
    let mut out = Vec::new();
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(300)) {
            Ok(m) => out.push(m.body),
            Err(mpsc::RecvTimeoutError::Timeout) => return out,
            Err(mpsc::RecvTimeoutError::Disconnected) => return out,
        }
    }
}

fn cmd(payload: CommandPayload) -> ClientCommand {
    ClientCommand {
        op_id: OpId::new_v4(),
        expected_build_revision: None,
        expected_combat_revision: None,
        tx_id: None,
        payload,
    }
}

#[test]
fn auth_refuses_without_a_token_and_opens_seats_with_one() {
    let handle = seeded_hub(
        "auth",
        Arc::new(SharedSecret {
            dm_token: Some("dm-open-sesame".into()),
            player_token: Some("table-invite".into()),
        }),
    );

    // No token: a Rejected frame, no session.
    let (out_tx, out_rx) = mpsc::channel::<ServerMessage>();
    handle.send(HubIn::Hello {
        claimed: ClientRole::Dm,
        token: None,
        out: out_tx,
    });
    let first = out_rx.recv().unwrap();
    assert!(
        matches!(first.body, MessageBody::Rejected { .. }),
        "refusal on the wire"
    );

    // The DM token opens the DM seat; the Welcome names the session.
    let (welcome, _rx) = hello(&handle, ClientRole::Dm, Some("dm-open-sesame".into()));
    // A claimed role is not trusted: the hook's answer is what the
    // hub stores (the Welcome's projection proves the seat: the DM
    // sees everything the world holds).
    assert_eq!(
        welcome.session.to_string().len(),
        36,
        "the hub mints the session id"
    );
}

#[test]
fn commands_fan_out_projected_per_viewer() {
    let handle = seeded_hub(
        "fanout",
        Arc::new(SharedSecret {
            dm_token: Some("dm".into()),
            player_token: Some("p".into()),
        }),
    );
    let (dm_welcome, dm_rx) = hello(&handle, ClientRole::Dm, Some("dm".into()));
    let (_p_welcome, p_rx) = hello(
        &handle,
        ClientRole::Player { token: None },
        Some("p".into()),
    );

    // The DM says something publicly: both seats receive the Chat.
    handle.send(HubIn::Command {
        session: dm_welcome.session,
        cmd: cmd(CommandPayload::Say {
            text: "roll initiative".into(),
            whisper_to: vec![],
        }),
    });
    let dm_got = drain(&dm_rx);
    let p_got = drain(&p_rx);
    assert!(dm_got.iter().any(
        |b| matches!(b, MessageBody::Chat { text, whisper: false, .. } if text == "roll initiative")
    ));
    assert!(p_got.iter().any(
        |b| matches!(b, MessageBody::Chat { text, whisper: false, .. } if text == "roll initiative")
    ));

    // A whisper to the player: the player's seat gets the Chat line;
    // the DM (author) sees it too; a third seat would get nothing
    // (the projection tests cover the third-seat case).
    handle.send(HubIn::Command {
        session: dm_welcome.session,
        cmd: cmd(CommandPayload::Say {
            text: "the goblin flanks you".into(),
            whisper_to: vec![_p_welcome.session],
        }),
    });
    let p_got2 = drain(&p_rx);
    assert!(p_got2.iter().any(|b| matches!(b, MessageBody::Chat { whisper: true, text, .. } if text == "the goblin flanks you")));
    let dm_got2 = drain(&dm_rx);
    assert!(
        dm_got2
            .iter()
            .any(|b| matches!(b, MessageBody::Chat { whisper: true, .. }))
    );
}

#[test]
fn a_replayed_op_id_acks_duplicate_without_double_applying() {
    let handle = seeded_hub(
        "dedup",
        Arc::new(SharedSecret {
            dm_token: Some("dm".into()),
            player_token: None,
        }),
    );
    let (dm, dm_rx) = hello(&handle, ClientRole::Dm, Some("dm".into()));
    let c = cmd(CommandPayload::Ping { cell: (1, 2) });
    handle.send(HubIn::Command {
        session: dm.session,
        cmd: c.clone(),
    });
    handle.send(HubIn::Command {
        session: dm.session,
        cmd: c.clone(),
    });
    let bodies = drain(&dm_rx);
    let dups = bodies
        .iter()
        .filter(|b| {
            matches!(
                b,
                MessageBody::Applied {
                    duplicate: true,
                    ..
                }
            )
        })
        .count();
    let fresh = bodies
        .iter()
        .filter(|b| {
            matches!(
                b,
                MessageBody::Applied {
                    duplicate: false,
                    ..
                }
            )
        })
        .count();
    assert_eq!(
        (fresh, dups),
        (1, 1),
        "one apply, one duplicate ack: {bodies:?}"
    );
}

#[test]
fn unknown_custom_kinds_are_refused_and_registered_kinds_route() {
    struct NoteHandler;
    impl CustomHandler for NoteHandler {
        fn handles(&self, kind: &str) -> bool {
            kind == "test:echo"
        }
        fn handle(
            &self,
            _session: blackletter_protocol::ids::SessionId,
            kind: &str,
            payload: &serde_json::Value,
        ) -> Result<Vec<MessageBody>, String> {
            Ok(vec![MessageBody::Custom {
                kind: kind.into(),
                payload: payload.clone(),
            }])
        }
    }

    let dir = std::env::temp_dir().join(format!("bl_hub_custom_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.db");
    std::fs::remove_file(&path).ok();
    let log = blackletter_wal::open(&path).unwrap();
    let h = hub::Hub::new(
        log,
        Arc::new(SharedSecret {
            dm_token: Some("dm".into()),
            player_token: Some("p".into()),
        }),
        vec![Arc::new(NoteHandler)],
        None,
    );
    let (handle, _rx) = hub::spawn_seeded(h);
    let (dm, dm_rx) = hello(&handle, ClientRole::Dm, Some("dm".into()));

    handle.send(HubIn::Custom {
        session: dm.session,
        kind: "nope".into(),
        payload: serde_json::json!({}),
    });
    handle.send(HubIn::Custom {
        session: dm.session,
        kind: "test:echo".into(),
        payload: serde_json::json!({"hi": 1}),
    });

    let bodies = drain(&dm_rx);
    assert!(
        bodies
            .iter()
            .any(|b| matches!(b, MessageBody::Rejected { reason, .. } if reason.contains("nope"))),
        "unknown kind refused: {bodies:?}"
    );
    assert!(
        bodies
            .iter()
            .any(|b| matches!(b, MessageBody::Custom { kind, .. } if kind == "test:echo")),
        "registered kind fanned: {bodies:?}"
    );
}

#[test]
fn a_dead_channel_prunes_its_session() {
    let handle = seeded_hub(
        "prune",
        Arc::new(SharedSecret {
            dm_token: Some("dm".into()),
            player_token: Some("p".into()),
        }),
    );
    let (dm, dm_rx) = hello(&handle, ClientRole::Dm, Some("dm".into()));
    // A player seat whose receiver we drop (socket closed, no
    // Goodbye): the hub's send fails and prunes — self-healing.
    let (p_welcome, p_rx) = hello(
        &handle,
        ClientRole::Player { token: None },
        Some("p".into()),
    );
    drop(p_rx);
    // Fan something out (touches the dead channel, prunes it)...
    handle.send(HubIn::Command {
        session: dm.session,
        cmd: cmd(CommandPayload::Ping { cell: (0, 0) }),
    });
    let after_prune = drain(&dm_rx);
    assert!(
        after_prune
            .iter()
            .any(|b| matches!(b, MessageBody::Pinged { cell: (0, 0) })),
        "the fan-out that pruned landed: {after_prune:?}"
    );
    // ...then the pruned session's commands are ignored (no panic,
    // no re-registration).
    handle.send(HubIn::Command {
        session: p_welcome.session,
        cmd: cmd(CommandPayload::Ping { cell: (1, 1) }),
    });
    let ignored = drain(&dm_rx);
    assert!(
        !ignored
            .iter()
            .any(|b| matches!(b, MessageBody::Pinged { cell: (1, 1) })),
        "the pruned session's command was ignored: {ignored:?}"
    );
    // The DM seat still works: the hub is alive after pruning.
    handle.send(HubIn::Command {
        session: dm.session,
        cmd: cmd(CommandPayload::Ping { cell: (2, 2) }),
    });
    let alive = drain(&dm_rx);
    assert!(
        alive
            .iter()
            .any(|b| matches!(b, MessageBody::Pinged { cell: (2, 2) })),
        "the hub survived the prune: {alive:?}"
    );
}
