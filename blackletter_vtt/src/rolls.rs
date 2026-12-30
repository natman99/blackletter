//! Dice surface (plan Phase 3: "optional/physical dice modes, Roll
//! Requests").
//!
//! The actor is the dice: a Digital `RequestRoll` is resolved
//! server-side and the result comes back as a `Roll` body (mirrored
//! into `ZoneMirror::cards`, read by the inspector's roll card).
//! This module is the DM's cockpit:
//!
//! * `r` requests a Digital d20 for the focused token (the table's
//!   default dice mode; physical modes ride the same card with a
//!   player attestation, Phase 4's player path).
//!
//! The reaction menu that used to live here is gone (user
//! 2026-12-30): reactions source from the table log — the ledger
//! already records every roll and reaction row, and the inline
//! action idiom (`log::actions`) is where a reaction affordance
//! belongs when the corpus carries reaction rows.

use bevy::prelude::*;

use blackletter_protocol::commands::{ClientCommand, CommandPayload};
use blackletter_protocol::ids::OpId;

use crate::input::InputMode;

/// `r` (Table mode, token focused): request a Digital d20 for the
/// focused token. No modifier rides the request — the table mirror
/// doesn't hold ability scores; the DM reads the sheet. The card
/// still exists so reaction windows can fire on it.
pub fn roll_key(
    mode: Res<InputMode>,
    keys: Res<ButtonInput<KeyCode>>,
    focus: Res<crate::input::Focus>,
    session: Res<crate::session::LocalSession>,
) {
    if *mode != InputMode::Table || !keys.just_pressed(KeyCode::KeyR) {
        return;
    }
    let Some(token) = focus.token else { return };
    session.send(crate::session::SessionIn::Command(
        session.dm_session,
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload: CommandPayload::RequestRoll {
                spec: blackletter_protocol::rolls::RollSpec {
                    label: "1d20".into(),
                    dice: Some("1d20".into()),
                    bonus: 0,
                    token,
                    against: None,
                },
                method: blackletter_protocol::rolls::RollMethod::Digital,
            },
        },
    ));
}

/// Owns the roll state. The corpus handle rides in from `main` (the
/// same layered handle the actor got) so the log's hover pass can
/// label corpus rows.
pub struct RollsPlugin {
    pub corpus: blackletter_server::reload::CorpusHandle,
}

impl bevy::app::Plugin for RollsPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.insert_resource(CorpusRes(self.corpus.clone()));
    }
}

/// The VTT's read handle on the layered corpus (the actor holds its
/// own clone; the server crate stays Bevy-free, so the Resource
/// derive lives here). Read by the log's hover pass (`log::hover`).
#[derive(bevy::prelude::Resource, Clone)]
pub struct CorpusRes(pub blackletter_server::reload::CorpusHandle);
