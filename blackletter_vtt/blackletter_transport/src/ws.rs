//! The WebSocket front-end (plan §"Session Host": axum HTTP/WS; the
//! hub is transport-agnostic, so this is framing + pumping only).
//! One connection = one `Hello` -> one session; frames are JSON
//! `ClientMessage`s in, `ServerMessage`s out. The session id is the
//! hub's — the connection learns it from the `Welcome` that flows
//! back through its own out-channel, and stamps later frames with
//! it. The iroh front-end (plan's P2P invite tickets) is a later
//! sibling over the same hub.

use std::net::SocketAddr;

use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;

use blackletter_protocol::commands::ClientMessage;
use blackletter_protocol::ids::SessionId;
use blackletter_protocol::messages::{MessageBody, ServerMessage};

use crate::hub::{HubHandle, HubIn};

/// Serve the hub over WS on `addr` until the process ends. Each
/// accepted TCP connection is upgraded and pumped in its own task;
/// the hub stays single-writer (the tasks only frame and forward).
pub async fn serve(hub: HubHandle, addr: SocketAddr) -> anyhow::Result<()> {
    let listener = TcpListener::bind(addr).await?;
    eprintln!("blackletter transport: WS on ws://{addr}");
    while let Ok((stream, _peer)) = listener.accept().await {
        let hub = hub.clone();
        tokio::spawn(async move {
            if let Err(e) = connection(hub, stream).await {
                eprintln!("blackletter transport: connection closed: {e}");
            }
        });
    }
    Ok(())
}

async fn connection(hub: HubHandle, stream: TcpStream) -> anyhow::Result<()> {
    let mut ws = accept_async(stream).await?;

    // First frame must be a Hello.
    let first = ws
        .next()
        .await
        .ok_or_else(|| anyhow::anyhow!("closed pre-Hello"))??;
    let Message::Text(raw) = first else {
        let _ = ws.close(None).await;
        anyhow::bail!("first frame was not text");
    };
    let ClientMessage::Hello {
        role: claimed,
        token,
    } = serde_json::from_str(raw.as_str())?
    else {
        let _ = ws.close(None).await;
        anyhow::bail!("first frame was not a hello");
    };

    // The hub sends on a std::sync Sender (it lives on the actor
    // thread); a shim drains it into this task's tokio channel.
    let (std_tx, std_rx) = std::sync::mpsc::channel::<ServerMessage>();
    let (shim_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<ServerMessage>();
    // spawn_blocking, NOT tokio::spawn: std_rx.recv() blocks, and a
    // blocking call on a runtime worker starves every other task on
    // it (a current-thread runtime deadlocks outright). The blocking
    // pool is the right home; the task ends when the hub drops the
    // sender (session removal / goodbye).
    tokio::task::spawn_blocking(move || {
        while let Ok(m) = std_rx.recv() {
            let _ = shim_tx.send(m);
        }
    });
    hub.send(HubIn::Hello {
        claimed,
        token,
        out: std_tx,
    });

    // The Welcome is the first frame out: it names the session this
    // connection owns. Every later inbound frame is stamped with it.
    let welcome = out_rx
        .recv()
        .await
        .ok_or_else(|| anyhow::anyhow!("no Welcome"))?;
    let MessageBody::Welcome(w) = &welcome.body else {
        // A refusal (Rejected): forward it, then close. No guard:
        // the hub never registered this connection.
        ws.send(Message::Text(serde_json::to_string(&welcome)?.into()))
            .await?;
        let _ = ws.close(None).await;
        anyhow::bail!("hello refused");
    };
    let session = w.session;
    // RAII unregistration: Drop runs on normal exit AND on task
    // cancellation, so the hub always drops this session's sender —
    // which unblocks the shim task (blocked on std_rx.recv) and lets
    // the runtime shut down cleanly. A missed Goodbye would hang the
    // runtime's task drain.
    let _goodbye = GoodbyeGuard {
        hub: hub.clone(),
        session,
    };
    ws.send(Message::Text(serde_json::to_string(&welcome)?.into()))
        .await?;

    // Pump both directions until either side ends.
    loop {
        tokio::select! {
            out = out_rx.recv() => {
                let Some(m) = out else { break };
                let text = serde_json::to_string(&m)?;
                ws.send(Message::Text(text.into())).await?;
            }
            inbound = ws.next() => {
                let Some(Ok(frame)) = inbound else { break };
                match frame {
                    Message::Text(raw) => match serde_json::from_str::<ClientMessage>(raw.as_str()) {
                        Ok(ClientMessage::Command(cmd)) => hub.send(HubIn::Command { session, cmd }),
                        Ok(ClientMessage::Tail { from_seq }) => hub.send(HubIn::Tail { session, from_seq }),
                        Ok(ClientMessage::Custom { kind, payload }) => hub.send(HubIn::Custom { session, kind, payload }),
                        Ok(ClientMessage::Hello { .. }) => {
                            eprintln!("blackletter transport: second hello ignored (one session per connection)");
                        }
                        Err(e) => eprintln!("blackletter transport: bad frame: {e}"),
                    },
                    Message::Close(_) => break,
                    _ => {} // ping/pong handled by tungstenite
                }
            }
        }
    }
    // (the guard covers the explicit path too; sending twice is a
    // no-op remove on the hub side)
    Ok(())
}

/// Sends `Goodbye` for its session when dropped — including when
/// the owning task is cancelled. The hub's session removal drops
/// the std sender, which ends the shim task's blocking recv.
struct GoodbyeGuard {
    hub: HubHandle,
    session: SessionId,
}

impl Drop for GoodbyeGuard {
    fn drop(&mut self) {
        self.hub.send(HubIn::Goodbye {
            session: self.session,
        });
    }
}

/// The session id a front-end learned from its Welcome (re-exported
/// for front-end authors; the hub is the only mint).
pub type ConnectionSession = SessionId;
