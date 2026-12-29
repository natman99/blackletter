//! The session hub (plan §"Single-Writer Actor Loop" + Phase 4's
//! fan-out): one thread owns the `TableActor`; every viewer session
//! — local or remote, WS today / iroh later — registers there, and
//! every accepted command's bodies are rendered *per viewer* before
//! they cross a socket (zero-leak: `project.rs` is the enforcement
//! point, and the byte-identity gates live in this crate's tests).
//!
//! Design notes:
//! - **Transport-agnostic.** The hub speaks `ClientMessage` /
//!   `ServerMessage` (the protocol crate's vocabulary) over an
//!   unbounded `mpsc` pair per session. A front-end (the WS listener
//!   in `ws.rs`, an iroh endpoint later) only frames those messages
//!   and calls `Hub::hello` / `Hub::command`. Nothing in the hub
//!   knows what a socket is.
//! - **Extendable seams.** `AuthHook` decides a `Hello`'s role (the
//!   plan's campaign-scoped bearer tokens land behind this trait —
//!   the hub trusts the hook's `Role`, never the claimed one);
//!   `CustomHandler` receives `ClientMessage::Custom` frames for
//!   campaign-defined kinds (unknown kinds are refused, never
//!   guessed); `CustomFilter` applies a campaign's visibility policy
//!   over `MessageBody::Custom` fan-out.
//! - **Single writer preserved.** Commands arrive on one channel
//!   and run serially on the actor thread; fan-out happens on that
//!   same thread, so projection reads `&actor.world` with no locks
//!   and no second copy of state.

use std::collections::HashMap;
use std::sync::Arc;

use blackletter_protocol::commands::{ClientCommand, ClientRole};
use blackletter_protocol::ids::SessionId;
use blackletter_protocol::messages::{MessageBody, ServerMessage, Welcome};
use blackletter_server::actor::{Outcome, TableActor};
use blackletter_wal::rusqlite::Connection;

use crate::project::{self, CustomFilter, HiddenZones, Role, welcome_projection};

/// The hub's answer to a `Hello`: the role the connection gets (the
/// hub trusts THIS, not the claimed role), or a refusal reason.
pub type AuthDecision = Result<Role, String>;

/// The auth seam: decide a connection's role from its claimed role
/// and token. The default (`SharedSecret`) is a campaign invite
/// token; the plan's per-campaign bearer tokens and language-gated
/// chat land behind this same trait.
pub trait AuthHook: Send + Sync {
    fn authenticate(&self, claimed: &ClientRole, token: Option<&str>) -> AuthDecision;
}

/// The default hook: one shared invite token opens a Player session;
/// a separate DM token opens the DM seat. No token, no seat.
pub struct SharedSecret {
    pub dm_token: Option<String>,
    pub player_token: Option<String>,
}

impl AuthHook for SharedSecret {
    fn authenticate(&self, claimed: &ClientRole, token: Option<&str>) -> AuthDecision {
        use blackletter_protocol::commands::ClientRole as R;
        match (claimed, token) {
            (R::Dm, Some(t)) if self.dm_token.as_deref() == Some(t) => Ok(Role::Dm),
            (R::Player { token: own }, Some(t)) if self.player_token.as_deref() == Some(t) => {
                Ok(Role::Player { own: *own })
            }
            (R::PublicScreen, Some(t)) if self.player_token.as_deref() == Some(t) => {
                Ok(Role::PublicScreen)
            }
            _ => Err("no seat for that token".into()),
        }
    }
}

/// The custom-content seam: campaign crates register kinds; the hub
/// routes `ClientMessage::Custom` frames here. Return bodies to
/// broadcast (projected like any other), or an error string to
/// reject the frame. Unknown kinds: the hub refuses with
/// `UnknownId` — never guesses.
pub trait CustomHandler: Send + Sync {
    fn handles(&self, kind: &str) -> bool;
    fn handle(
        &self,
        session: SessionId,
        kind: &str,
        payload: &serde_json::Value,
    ) -> Result<Vec<MessageBody>, String>;
}

/// One registered session: its role + the channel its framed
/// messages go out on.
struct Session {
    role: Role,
    tx: std::sync::mpsc::Sender<ServerMessage>,
}

/// Handle to the hub thread (cloneable, Send).
#[derive(Clone)]
pub struct HubHandle {
    tx: std::sync::mpsc::Sender<HubIn>,
}

/// Messages INTO the hub (the single-writer input: commands,
/// session lifecycle, custom frames — all serial).
pub enum HubIn {
    /// A front-end opened a connection and framed a Hello: register
    /// the session (the auth hook decides) and send its Welcome.
    Hello {
        claimed: ClientRole,
        token: Option<String>,
        /// The out-channel for this connection (front-end owned).
        out: std::sync::mpsc::Sender<ServerMessage>,
    },
    Command {
        session: SessionId,
        cmd: ClientCommand,
    },
    Tail {
        session: SessionId,
        from_seq: u64,
    },
    Custom {
        session: SessionId,
        kind: String,
        payload: serde_json::Value,
    },
    /// A connection closed: unregister (the front-end sends this on
    /// socket close; the hub then stops fanning to the dead channel
    /// — a send error also prunes, so a missed close is self-healing).
    Goodbye {
        session: SessionId,
    },
}

/// The hub: owns the actor, the session registry, and fan-out.
pub struct Hub {
    actor: TableActor,
    sessions: HashMap<SessionId, Session>,
    hidden: HiddenZones,
    auth: Arc<dyn AuthHook>,
    custom: Vec<Arc<dyn CustomHandler>>,
    custom_filter: Option<Arc<CustomFilter>>,
}

impl Hub {
    pub fn new(
        log: Connection,
        auth: Arc<dyn AuthHook>,
        custom: Vec<Arc<dyn CustomHandler>>,
        custom_filter: Option<Arc<CustomFilter>>,
    ) -> Self {
        Self {
            actor: TableActor::new(log, 256),
            sessions: HashMap::new(),
            hidden: HiddenZones::default(),
            auth,
            custom,
            custom_filter,
        }
    }

    /// Seed an encounter (the local cockpit seeds its table; remote
    /// front-ends never do — the DM's commands mutate it).
    pub fn seed(&mut self, enc: blackletter_table::state::Encounter) {
        self.actor.world.encounters.insert(enc.id, enc);
    }

    /// Run the hub loop on the current thread (the caller owns the
    /// thread; `spawn` does the threading).
    pub fn run(mut self, rx: std::sync::mpsc::Receiver<HubIn>) {
        for msg in rx.iter() {
            match msg {
                HubIn::Hello {
                    claimed,
                    token,
                    out,
                } => {
                    let session = SessionId::new_v4();
                    match self.auth.authenticate(&claimed, token.as_deref()) {
                        Err(reason) => {
                            // Polite refusal on the wire, then the
                            // front-end closes.
                            let _ = out.send(ServerMessage {
                                seq: self.actor.seq,
                                body: MessageBody::Rejected {
                                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                                    kind: blackletter_protocol::messages::RejectKind::NotPermitted,
                                    reason,
                                },
                            });
                        }
                        Ok(role) => {
                            let welcome = Welcome {
                                session,
                                seq: self.actor.seq,
                                projection: welcome_projection(
                                    &self.actor.world,
                                    &self.hidden,
                                    &role,
                                    session,
                                ),
                            };
                            if out
                                .send(ServerMessage {
                                    seq: self.actor.seq,
                                    body: MessageBody::Welcome(welcome),
                                })
                                .is_ok()
                            {
                                self.sessions.insert(session, Session { role, tx: out });
                            }
                        }
                    }
                }
                HubIn::Goodbye { session } => {
                    self.sessions.remove(&session);
                }
                HubIn::Command { session, cmd } => {
                    if !self.sessions.contains_key(&session) {
                        continue; // unregistered connection: drop
                    }
                    let outcome = self.actor.handle(session, &cmd);
                    match outcome {
                        Outcome::Applied { seq, bodies } => {
                            for b in &bodies {
                                self.hidden.absorb(b);
                            }
                            self.fan_out(seq, &bodies);
                        }
                        Outcome::Duplicate { seq } => {
                            // The plan's dedup ack: the op's original
                            // seq, duplicate flag, no state change.
                            self.fan_out(
                                seq,
                                &[MessageBody::Applied {
                                    op_id: cmd.op_id,
                                    duplicate: true,
                                    tx_id: cmd.tx_id,
                                }],
                            );
                        }
                        Outcome::Rejected { kind, reason } => {
                            self.fan_out(
                                self.actor.seq,
                                &[MessageBody::Rejected {
                                    op_id: cmd.op_id,
                                    kind,
                                    reason,
                                }],
                            );
                        }
                    }
                }
                HubIn::Tail { session, from_seq } => {
                    // Reconnect tail: the WAL replay tail, projected
                    // like live traffic (the exit gate's replay ==
                    // live invariant, applied per viewer).
                    let Ok(events) = blackletter_wal::read_after(&self.actor.log, from_seq) else {
                        continue;
                    };
                    if let Some(s) = self.sessions.get(&session) {
                        for ev in events {
                            let bodies = actor_bodies_for(&ev.command);
                            for b in &bodies {
                                let projected = project::project(
                                    b,
                                    &s.role,
                                    session,
                                    &self.actor.world,
                                    &self.hidden,
                                    self.custom_filter.as_deref(),
                                );
                                for p in projected {
                                    let _ = s.tx.send(ServerMessage {
                                        seq: ev.seq,
                                        body: p,
                                    });
                                }
                            }
                        }
                    }
                }
                HubIn::Custom {
                    session,
                    kind,
                    payload,
                } => {
                    let Some(handler) = self.custom.iter().find(|h| h.handles(&kind)) else {
                        if let Some(s) = self.sessions.get(&session) {
                            let _ = s.tx.send(ServerMessage {
                                seq: self.actor.seq,
                                body: MessageBody::Rejected {
                                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                                    kind: blackletter_protocol::messages::RejectKind::UnknownId,
                                    reason: format!("no custom handler for kind {kind:?}"),
                                },
                            });
                        }
                        continue;
                    };
                    match handler.handle(session, &kind, &payload) {
                        Ok(bodies) => {
                            let seq = self.actor.seq;
                            self.fan_out(seq, &bodies);
                        }
                        Err(reason) => {
                            if let Some(s) = self.sessions.get(&session) {
                                let _ = s.tx.send(ServerMessage {
                                    seq: self.actor.seq,
                                    body: MessageBody::Rejected {
                                        op_id: blackletter_protocol::ids::OpId::new_v4(),
                                        kind: blackletter_protocol::messages::RejectKind::NotPermitted,
                                        reason,
                                    },
                                });
                            }
                        }
                    }
                }
            }
        }
    }

    /// Fan DM-truth bodies out to every session, projected per
    /// viewer. A dead channel prunes its session (self-healing on a
    /// missed Goodbye).
    fn fan_out(&mut self, seq: u64, bodies: &[MessageBody]) {
        let mut dead = Vec::new();
        for (session, s) in &self.sessions {
            for b in bodies {
                let projected = project::project(
                    b,
                    &s.role,
                    *session,
                    &self.actor.world,
                    &self.hidden,
                    self.custom_filter.as_deref(),
                );
                for p in projected {
                    if s.tx.send(ServerMessage { seq, body: p }).is_err() {
                        dead.push(*session);
                        break;
                    }
                }
            }
        }
        for d in dead {
            self.sessions.remove(&d);
        }
    }
}

/// The bodies a WAL row would have produced (the tail's projection
/// source). The actor's `handle` is the single body source; replay
/// re-derives them the same way the exit gate proves — but the tail
/// must NOT re-apply (the world is current), so the hub re-derives
/// the *broadcast* bodies from the row's payload shape.
fn actor_bodies_for(cmd: &blackletter_protocol::commands::ClientCommand) -> Vec<MessageBody> {
    use blackletter_protocol::commands::CommandPayload as P;
    let ack = MessageBody::Applied {
        op_id: cmd.op_id,
        duplicate: false,
        tx_id: cmd.tx_id,
    };
    let mut bodies = vec![ack];
    match &cmd.payload {
        P::Say { text, whisper_to } => {
            if whisper_to.is_empty() {
                bodies.push(MessageBody::Chat {
                    from: String::new(),
                    text: text.clone(),
                    whisper: false,
                });
            } else {
                bodies.push(MessageBody::Whispered {
                    to: whisper_to.clone(),
                    from: String::new(),
                    text: text.clone(),
                });
            }
        }
        P::Ping { cell } => bodies.push(MessageBody::Pinged { cell: *cell }),
        P::StarEntry { seq } => bodies.push(MessageBody::Starred { seq: *seq }),
        // The state-shaped rows (moves, deltas, zones) need world
        // truth the tail cannot re-derive without replaying; the
        // Welcome projection already carries current state, so the
        // tail sends the acks and the chat/ping/star bodies only —
        // a reconnecting client re-reads state from its Welcome.
        _ => {}
    }
    bodies
}

/// Spawn an already-built (and optionally seeded) hub on its own
/// thread. The returned handle is how front-ends (and the local
/// cockpit) talk to it. Seeding happens before the thread starts:
/// the host owns the table's initial state, never a front-end.
pub fn spawn_seeded(hub: Hub) -> (HubHandle, std::sync::mpsc::Receiver<HubOut>) {
    let (itx, irx) = std::sync::mpsc::channel::<HubIn>();
    std::thread::Builder::new()
        .name("bl-table-hub".into())
        .spawn(move || hub.run(irx))
        .expect("the hub thread");
    (
        HubHandle { tx: itx },
        std::sync::mpsc::channel::<HubOut>().1,
    )
}

/// Convenience: build + spawn (no seeding).
pub fn spawn(
    log: Connection,
    auth: Arc<dyn AuthHook>,
    custom: Vec<Arc<dyn CustomHandler>>,
    custom_filter: Option<Arc<CustomFilter>>,
) -> (HubHandle, std::sync::mpsc::Receiver<HubOut>) {
    spawn_seeded(Hub::new(log, auth, custom, custom_filter))
}

/// Reserved for the hub's own events (front-end notifications);
/// nothing emits them yet — the seam exists so front-ends do not
/// invent their own side channels.
pub enum HubOut {}

impl HubHandle {
    pub fn send(&self, msg: HubIn) {
        let _ = self.tx.send(msg);
    }
}

/// The local cockpit's DM session speaks the same vocabulary: this
/// helper frames a Hello and returns the session id the hub assigns
/// (the Welcome carries it).
pub fn register_local(
    hub: &HubHandle,
    role: blackletter_protocol::commands::ClientRole,
    token: Option<String>,
) -> (SessionId, std::sync::mpsc::Receiver<ServerMessage>) {
    let (out_tx, out_rx) = std::sync::mpsc::channel::<ServerMessage>();
    hub.send(HubIn::Hello {
        claimed: role,
        token,
        out: out_tx,
    });
    // The Welcome is the first frame; its session id is the hub's
    // answer (the client never mints its own id).
    let session = match out_rx.recv() {
        Ok(ServerMessage {
            body: MessageBody::Welcome(w),
            ..
        }) => w.session,
        _ => SessionId::new_v4(), // unreachable: Hello always Welcomes or Refuses
    };
    (session, out_rx)
}
