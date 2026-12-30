//! The table log (bottom-right panel): a running record of table
//! interactions — moves, zones, rounds, reactions, and every roll
//! card — as the actor confirms them.
//!
//! Two feed points, one truth:
//!
//! * **Server truth** (`record`): every drained `SessionOut` folds
//!   its viewer-resolved bodies into entries. The actor is the
//!   single writer, so a logged entry means the command applied —
//!   nothing is recorded optimistically from the click path.
//! * **Pending intent** (`pending`): the reaction send sites
//!   register their op_id + the roll they target, so the log keeps
//!   the reaction→roll linkage the wire bodies don't carry (the
//!   reroll card reuses the target's `spec_op`, and the reaction
//!   slug never crosses back). A pending row confirms on the
//!   matching `Applied { op_id }` body.
//!
//! Entries are *segment lists*, not flat strings: every named
//! entity (token, spell, later item/creature) is its own segment
//! with an id. That is the substrate for the entity-click system
//! (click a name to inspect it) and the future token-icon pass —
//! the renderer colors entity segments and routes their clicks by
//! kind, and an icon slot is just another segment kind.
//!
//! The entries are also the substrate for the undo/redo path: every
//! entry carries the `op_id` that caused it (and `Undone` strikes
//! the entry an undo reverted).

use bevy::prelude::*;

use blackletter_protocol::ids::{OpId, TokenId};
use blackletter_protocol::messages::MessageBody;

use crate::session::SessionOut;

mod actions;
mod entry;
mod geometry;
mod hover;
mod observers;
mod panel;
mod record;
mod state;
mod toast;

pub use actions::*;
pub use entry::*;
pub use geometry::*;
pub use hover::*;
pub use observers::*;
pub use panel::*;
pub use record::*;
pub use state::*;
pub use toast::*;

/// Owns the table log: the entry buffer, panel/filter/hover state,
/// and the log-row observers (pill, star, hover in/out, row click).
pub struct LogPlugin;

impl bevy::app::Plugin for LogPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        app.init_resource::<TableLog>()
            .init_resource::<LogOpen>()
            .init_resource::<LogHighlight>()
            .init_resource::<LogJump>()
            .init_resource::<LogFilter>()
            .init_resource::<LogHover>()
            .add_observer(on_log_row)
            .add_observer(on_log_pill)
            .add_observer(on_log_star)
            .add_observer(on_log_pointer_over)
            .add_observer(on_log_pointer_out);
    }
}

#[cfg(test)]
mod tests;
