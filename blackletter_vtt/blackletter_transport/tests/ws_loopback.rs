//! The WS front-end loopback gate: a real TCP+WebSocket client
//! connects to `ws::serve`, speaks the protocol (Hello -> Welcome,
//! Command -> projected fan-out), and the hub's per-viewer
//! projection holds over the wire. This is the seam the web client
//! and native binaries will use; iroh later swaps the front-end,
//! not this contract.

use std::net::SocketAddr;
use std::sync::Arc;

use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::Message;

use blackletter_protocol::commands::{ClientCommand, ClientMessage, ClientRole, CommandPayload};
use blackletter_protocol::ids::{OpId, SessionId};
use blackletter_protocol::messages::{MessageBody, ServerMessage, Welcome};

use blackletter_transport::hub::{self, SharedSecret};
use blackletter_transport::ws;

fn cmd(payload: CommandPayload) -> ClientCommand {
    ClientCommand {
        op_id: OpId::new_v4(),
        expected_build_revision: None,
        expected_combat_revision: None,
        tx_id: None,
        payload,
    }
}

type Ws =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// One frame off a socket, decoded (with a timeout so a missing
/// frame fails the test instead of hanging it).
async fn heard(ws: &mut Ws) -> MessageBody {
    let frame = tokio::time::timeout(std::time::Duration::from_secs(2), ws.next())
        .await
        .expect("a frame")
        .unwrap()
        .unwrap();
    let Message::Text(text) = frame else {
        panic!("a text frame")
    };
    let msg: ServerMessage = serde_json::from_str(text.as_str()).unwrap();
    msg.body
}

async fn connect(
    addr: SocketAddr,
    role: ClientRole,
    token: &str,
) -> (
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    Welcome,
) {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/"))
        .await
        .unwrap();
    let hello = ClientMessage::Hello {
        role,
        token: Some(token.into()),
    };
    ws.send(Message::Text(serde_json::to_string(&hello).unwrap().into()))
        .await
        .unwrap();
    match heard(&mut ws).await {
        MessageBody::Welcome(w) => (ws, w),
        other => panic!("expected Welcome, got {other:?}"),
    }
}

#[tokio::test]
async fn a_ws_session_hands_shakes_and_hears_the_table() {
    let dir = std::env::temp_dir().join(format!("bl_ws_gate_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.db");
    std::fs::remove_file(&path).ok();
    let log = blackletter_wal::open(&path).unwrap();
    let (handle, _rx) = hub::spawn(
        log,
        Arc::new(SharedSecret {
            dm_token: Some("dm".into()),
            player_token: Some("seat".into()),
        }),
        Vec::new(),
        None,
    );

    // Bind an ephemeral port: serve() prints the address, but the
    // test needs it — bind first, then hand the listener's addr to
    // a serve-on-existing-addr path. Simplest: pick a fixed high
    // port and retry-bind until free.
    let addr: SocketAddr = "127.0.0.1:37511".parse().unwrap();
    // serve() binds internally; race-free enough for a loopback test
    // (the port is ours by convention; a collision fails loudly).
    let serve = tokio::spawn(ws::serve(handle.clone(), addr));
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;

    // Two seats: the DM and a player.
    let (mut dm_ws, _dm) = connect(addr, ClientRole::Dm, "dm").await;
    let (mut p_ws, p) = connect(addr, ClientRole::Player { token: None }, "seat").await;

    // The DM says something over the wire: both seats hear it.
    dm_ws
        .send(Message::Text(
            serde_json::to_string(&ClientMessage::Command(cmd(CommandPayload::Say {
                text: "initiative order".into(),
                whisper_to: vec![],
            })))
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();

    let dm_body = heard(&mut dm_ws).await;
    let p_body = heard(&mut p_ws).await;
    // The Applied ack arrives first on both (fan-out order); the
    // Chat follows. Drain one more on each.
    let dm_body2 = heard(&mut dm_ws).await;
    let p_body2 = heard(&mut p_ws).await;
    let dm_all = [dm_body, dm_body2];
    let p_all = [p_body, p_body2];
    assert!(
        dm_all
            .iter()
            .any(|b| matches!(b, MessageBody::Chat { text, .. } if text == "initiative order")),
        "DM hears: {dm_all:?}"
    );
    assert!(
        p_all
            .iter()
            .any(|b| matches!(b, MessageBody::Chat { text, .. } if text == "initiative order")),
        "player hears: {p_all:?}"
    );

    // A whisper over the wire, addressed to the player's session:
    // the player hears it; the DM (author) hears their own line.
    dm_ws
        .send(Message::Text(
            serde_json::to_string(&ClientMessage::Command(cmd(CommandPayload::Say {
                text: "secret".into(),
                whisper_to: vec![p.session],
            })))
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let mut p_saw_whisper = false;
    for _ in 0..2 {
        if let MessageBody::Chat {
            whisper: true,
            text,
            ..
        } = heard(&mut p_ws).await
        {
            assert_eq!(text, "secret");
            p_saw_whisper = true;
        }
    }
    assert!(
        p_saw_whisper,
        "the whisper reached its recipient over the wire"
    );

    // A bad token: refused, not welcomed.
    let (mut bad_ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/"))
        .await
        .unwrap();
    bad_ws
        .send(Message::Text(
            serde_json::to_string(&ClientMessage::Hello {
                role: ClientRole::Dm,
                token: Some("wrong".into()),
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    assert!(
        matches!(heard(&mut bad_ws).await, MessageBody::Rejected { .. }),
        "refusal over the wire"
    );

    // Close the player's socket: the hub prunes (no panic; the DM
    // seat keeps working).
    p_ws.close(None).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    dm_ws
        .send(Message::Text(
            serde_json::to_string(&ClientMessage::Command(cmd(CommandPayload::Ping {
                cell: (5, 5),
            })))
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    // The DM socket still holds the whisper's ack+line (the author
    // copy) ahead of the ping's pair: drain four frames to reach
    // Pinged. The pair IS the liveness proof.
    let mut pinged = false;
    for _ in 0..4 {
        if matches!(
            heard(&mut dm_ws).await,
            MessageBody::Pinged { cell: (5, 5) }
        ) {
            pinged = true;
        }
    }
    assert!(
        pinged,
        "the hub survived the disconnect (ack+pinged pair arrived)"
    );

    // Clean shutdown: close the client sockets so the pumps exit
    // (their goodbye guards fire), let the hub process them, then
    // abort the accept loop. Dropping the runtime with live
    // connection tasks would hang its task drain.
    dm_ws.close(None).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    serve.abort();
    std::fs::remove_dir_all(&dir).ok();
    let _ = SessionId::new_v4();
}
