//! Wire protocol (VTT plan Phase 1). JSON over WebSocket; every type
//! here is serde-only — no rendering, no engine deps beyond
//! `blackletter_types` value shapes where the wire mirrors them.
//!
//! Invariants this crate encodes (plan §"Sync & State"):
//! - **Idempotency:** every [`ClientCommand`] carries a client-generated
//!   `op_id`; the server dedups on it before applying.
//! - **CAS:** build-edit commands carry `expected_build_revision`; the
//!   server rejects on mismatch (two-way sync is overwrite-free).
//! - **Zero-leak:** the wire carries *resolved views* ([`view`]
//!   module), never `FieldPolicy`. A decoy value and the true value
//!   serialize to identical bytes — there is no `is_decoy` bit to
//!   leak, by construction.
//! - **Semantic deltas only:** sheet combat state moves as
//!   [`deltas::SheetDelta`] (`AdjustHp`, `SpendSlot`, …), never as
//!   whole-sheet pushes.

pub mod commands;
pub mod deltas;
pub mod ids;
pub mod messages;
pub mod rolls;
pub mod view;

pub use commands::{ClientCommand, CommandPayload};
pub use deltas::SheetDelta;
pub use ids::{EncounterId, EffectLinkId, OpId, SessionId, TokenId, ZoneId};
pub use messages::{ServerMessage, Welcome};
pub use rolls::{RollCard, RollMethod, RollSpec};
pub use view::{HpView, SlotView};
