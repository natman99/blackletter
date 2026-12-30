//! Local session: the VTT app embeds the authoritative core in-process
//! (plan Phase 2 is the LOCAL dual-window app; the network transport is
//! Phase 4). The `TableActor` runs on its own thread — the single
//! writer — and the Bevy world talks to it only over channels, so the
//! render side can never mutate table state directly.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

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
    /// Spawn the actor thread over a WAL file in `campaign_dir`,
    /// with the cockpit's layered corpus (vendored SRD + config
    /// packs) so the actor can resolve zone rows server-side.
    pub fn spawn(
        campaign_dir: &std::path::Path,
        corpus: blackletter_server::reload::CorpusHandle,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(campaign_dir)?;
        let conn = wal::open(&campaign_dir.join("table-events.db"))?;
        let mut actor = TableActor::new(conn, 256);
        actor.corpus = corpus;
        // The cockpit is the DM: the actor's guardrail (undo/redo/
        // bookmarks are DM-only) keys on this session id.
        let dm_session = SessionId::new_v4();
        actor.dm_session = Some(dm_session);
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
                            if otx
                                .send(SessionOut {
                                    seq,
                                    outcome,
                                    bodies,
                                })
                                .is_err()
                            {
                                break; // Bevy app gone: shut the loop down
                            }
                        }
                    }
                }
            })?;
        Ok(Self {
            tx: Mutex::new(itx),
            rx: Mutex::new(orx),
            dm_session,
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

/// Owns the actor-thread session and the local encounter id. The
/// actor thread is spawned here (single writer from frame one); the
/// layered corpus rides in so the actor resolves zone rows
/// server-side. A spawn failure is fatal to the app — with no actor
/// there is no table — so `main` keeps the load-fallback (empty
/// corpus) decision, not this plugin.
pub struct SessionPlugin {
    pub campaign_dir: std::path::PathBuf,
    pub corpus: blackletter_server::reload::CorpusHandle,
}

impl bevy::app::Plugin for SessionPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        let session = LocalSession::spawn(&self.campaign_dir, self.corpus.clone())
            .expect("local session actor starts");
        app.insert_resource(session).insert_resource(LocalTable {
            encounter: EncounterId::new_v4(),
        });
    }
}

/// Build the startup snapshot: the Crypt of the Ashen Lord demo
/// encounter, mirroring the mockup (two PCs, the BBEG decoy, three
/// skeletons at their map cells). Campaign load replaces this with
/// the saved encounter; the WAL holds only deltas on top.
#[must_use]
pub fn seed_snapshot(
    enc: EncounterId,
    _at: blackletter_table::grid::Pos,
) -> blackletter_table::state::Encounter {
    use blackletter_table::grid::Pos;
    use blackletter_table::state::{Faction, Token};
    // Absolute map cells (the demo map runs 0..14 x 0..10; the
    // mockup's G06 = column G (x6), row 06 (y5)).
    let mk = |label: &str,
              pos: Pos,
              faction: Faction,
              decoy: bool,
              conditions: Vec<String>,
              conc: bool| Token {
        id: blackletter_protocol::ids::TokenId::new_v4(),
        encounter: enc,
        label: label.into(),
        pos,
        faction,
        hp_current: 30,
        hp_max: 30,
        temp_hp: 0,
        decoy_hp: if decoy { Some((99, 99)) } else { None },
        slots: vec![(1, 4)],
        conditions,
        concentrating: conc,
        exhaustion: 0,
        death_saves: (0, 0),
        light: None,
        combat_revision: 0,
        sheet: None,
    };
    blackletter_table::state::Encounter {
        id: enc,
        tokens: vec![
            // Mockup cells under the flipped convention: column A=0
            // .. N=13, row 01 is the TOP row = world y9, so row 06 =
            // y4. These match the uvtt extension block's token cells.
            // Paladin at G06 (the mockup's active-turn PC).
            mk("Paladin", Pos(6, 4), Faction::Party, false, vec![], true),
            // Ashen Lord at G04: DM decoy (masked HP for non-DMs).
            mk(
                "Ashen Lord",
                Pos(6, 6),
                Faction::Hostile,
                true,
                vec![],
                false,
            ),
            // Rogue at E08 (the ally PC).
            mk("Rogue", Pos(4, 2), Faction::Party, false, vec![], false),
            // Skeletons at F05, I04, F07.
            mk(
                "Skeleton",
                Pos(5, 5),
                Faction::Hostile,
                false,
                vec![],
                false,
            ),
            mk(
                "Skeleton",
                Pos(8, 6),
                Faction::Hostile,
                false,
                vec![],
                false,
            ),
            mk(
                "Skeleton",
                Pos(5, 3),
                Faction::Hostile,
                false,
                vec!["prone".into()],
                false,
            ),
        ],
        zones: vec![],
        ..Default::default()
    }
}
