//! Single-writer authoritative server core (VTT plan Phase 1).
//!
//! Architecture (plan §"Sync & State"):
//! - [`actor::TableActor`] owns the one and only `TableState`
//!   (`blackletter_table::Encounter` set). Commands arrive over a
//!   channel; nothing else mutates state — no locks, no races.
//! - Every accepted command is written to the [`wal::EventLog`]
//!   (server-owned SQLite, WAL mode, campaign folder) BEFORE it
//!   broadcasts. Crash recovery = replay the log.
//! - [`actor`] dedups `op_id` against a bounded ring buffer before
//!   applying, so reconnect retries never double-apply.
//! - [`export`] writes human-readable JSON snapshots with the atomic
//!   `write(.tmp) -> fsync -> rename -> fsync(dir)` dance.
//! - [`reload`] hot-swaps the corpus behind an `Arc` off the actor
//!   loop.
//!
//! Transport (axum HTTP/WS, iroh P2P) is Phase 2's job: this core is
//! transport-free so the deterministic proptest suite runs headless.

pub mod actor;
pub mod export;
pub mod reload;
// The event log's storage layer lives in its own crate (schema
// shared with the CLI's recap reader); re-exported so `crate::wal`
// and `blackletter_server::wal` keep naming the same API.
pub use blackletter_wal as wal;
