//! The VTT transport layer (plan Phase 2's endpoints + Phase 4's
//! per-viewer fan-out). Two halves:
//!
//! - [`hub`]: transport-agnostic core. Owns the `TableActor` thread,
//!   the session registry, and the per-viewer fan-out. Front-ends
//!   frame `ClientMessage`/`ServerMessage` and call the hub; the hub
//!   never learns what a socket is. Extension seams: `AuthHook`
//!   (role from a claimed role + token — the plan's bearer tokens
//!   land here later), `CustomHandler` (campaign-defined inbound
//!   kinds), `CustomFilter` (campaign-defined visibility over
//!   outbound custom bodies).
//! - [`project`]: the zero-leak enforcement point. Every body is
//!   re-rendered per viewer before it crosses a socket; a masked
//!   value renders byte-identical to a true one, hidden zones and
//!   non-recipient whispers are *absent* rather than flagged, and
//!   DM-only bodies never cross.
//! - [`ws`]: the WebSocket front-end (the plan's embedded web client
//!   + native binaries). iroh P2P later is a second front-end over
//!     the same hub.
//!

pub mod hub;
pub mod project;
pub mod ws;

pub use hub::{AuthHook, AuthDecision, CustomHandler, Hub, HubHandle, HubIn, SharedSecret, spawn};
pub use project::{CustomFilter, HiddenZones, Role, welcome_projection};
