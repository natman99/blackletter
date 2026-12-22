//! Local session: the VTT app embeds the authoritative core in-process
//! (plan Phase 2 is the LOCAL dual-window app; the network transport is
//! Phase 4). The `TableActor` runs on its own thread — the single
//! writer — and the Bevy world talks to it only over channels, so the
//! render side can never mutate table state directly.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use blackletter_protocol::commands::ClientCommand;
use blackletter_protocol::ids::{EncounterId, SessionId};
use blackletter_protocol::messages::MessageBody;
use blackletter_server::actor::{Outcome, TableActor};
use blackletter_server::wal;
use blackletter_table::state::Encounter;

/// What the Bevy side can ask the actor to do.
pub enum SessionIn {
    /// Seed an encounter (campaign snapshot path: encounters/tokens
    /// come from the saved campaign, NOT the event log — the log
    /// holds deltas only, matching the replay contract).
    Seed(Encounter),
    /// A command plus the session that sent it (dedup rings are
    /// per-session; the local app has one DM session).
    Command(SessionId, ClientCommand),
}

/// What the actor reports back.
pub struct SessionOut {
    pub seq: u64,
    pub outcome: Outcome,
    /// Viewer-resolved bodies for the broadcast fan-out (the local
    /// app fans the same body to both windows; per-viewer policy is
    /// applied by the projection layer at spawn time).
    pub bodies: Vec<MessageBody>,
}

/// Resource handle to the actor thread.
#[derive(bevy::prelude::Resource)]
pub struct LocalSession {
    tx: Mutex<Sender<SessionIn>>,
    pub rx: Mutex<Receiver<SessionOut>>,
    /// This app instance's DM session id (the cockpit is a DM viewer).
    pub dm_session: SessionId,
}

impl LocalSession {
    /// Spawn the actor thread over a WAL file in `campaign_dir`.
    pub fn spawn(campaign_dir: &std::path::Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(campaign_dir)?;
        let conn = wal::open(&campaign_dir.join("table-events.db"))?;
        let mut actor = TableActor::new(conn, 256);
        let (itx, irx) = channel::<SessionIn>();
        let (otx, orx) = channel::<SessionOut>();
        std::thread::Builder::new()
            .name("bl-table-actor".into())
            .spawn(move || {
                // Single writer: the loop owns the actor; nothing
                // else ever touches table state.
                for msg in irx.iter() {
                    match msg {
                        SessionIn::Seed(enc) => {
                            actor.world.encounters.insert(enc.id, enc);
                        }
                        SessionIn::Command(session, cmd) => {
                            let outcome = actor.handle(session, &cmd);
                            let (seq, bodies) = match &outcome {
                                Outcome::Applied { seq, bodies } => (*seq, bodies.clone()),
                                Outcome::Duplicate { seq } => (*seq, vec![]),
                                Outcome::Rejected { .. } => (actor.seq, vec![]),
                            };
                            if otx.send(SessionOut { seq, outcome, bodies }).is_err() {
                                break; // Bevy app gone: shut the loop down
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            tx: Mutex::new(itx),
            rx: Mutex::new(orx),
            dm_session: SessionId::new_v4(),
        })
    }

    pub fn send(&self, msg: SessionIn) {
        // A send failure means the actor thread died; the app keeps
        // running read-only on its last mirror (a hard crash dialog
        // is Phase 4 polish).
        let _ = self.tx.lock().unwrap().send(msg);
    }

    /// Drain pending outcomes (non-blocking; called once per frame).
    pub fn drain(&self) -> Vec<SessionOut> {
        let mut out = Vec::new();
        if let Ok(rx) = self.rx.try_lock() {
            while let Ok(o) = rx.try_recv() {
                out.push(o);
            }
        }
        out
    }
}

/// The local encounter id (single-table local app for Phase 2).
#[derive(bevy::prelude::Resource)]
pub struct LocalTable {
    pub encounter: EncounterId,
}

/// Build the startup snapshot. Phase 2's dev table: a few tokens on
/// an open field (campaign load replaces this with the saved
/// encounter; the WAL holds only deltas on top of the snapshot).
#[must_use]
pub fn seed_snapshot(
    enc: EncounterId,
    at: blackletter_table::grid::Pos,
) -> blackletter_table::state::Encounter {
    use blackletter_table::grid::Pos;
    use blackletter_table::state::Token;
    let mk = |i: i32, label: &str, decoy: bool| Token {
        id: blackletter_protocol::ids::TokenId::new_v4(),
        encounter: enc,
        label: label.into(),
        pos: Pos(at.0 + i, at.1),
        hp_current: 30,
        hp_max: 30,
        temp_hp: 0,
        decoy_hp: if decoy { Some((99, 99)) } else { None },
        slots: vec![(1, 4)],
        conditions: vec![],
        concentrating: false,
        exhaustion: 0,
        death_saves: (0, 0),
        combat_revision: 0,
        sheet: None,
    };
    blackletter_table::state::Encounter {
        id: enc,
        // Spread along the row; Grix is a DM decoy (masked HP for
        // non-DM viewers).
        tokens: vec![mk(0, "Mira", false), mk(3, "Grix", true), mk(-3, "Bram", false)],
        zones: vec![],
    }
}
