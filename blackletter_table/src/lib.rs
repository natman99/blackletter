//! Headless authoritative table model (VTT plan Phase 1): the pure
//! state machine the server's actor loop owns. No rendering deps.
//!
//! - `grid` / `path`: weighted 5e A* (configurable diagonals,
//!   non-stacking difficult terrain, walls, no corner-cutting, Δz).
//! - `zones` / `zones::EffectLink`: spatial zones with authored
//!   `ZoneTag`s and concentration-bound teardown groups.
//! - `policy`: the 5-tier FieldPolicy projection engine; the policy
//!   never crosses the wire, only its rendered view (zero-leak).
//! - `state`: `Encounter`/`Token` and the semantic-delta applier
//!   (temp-HP absorption order, death saves, slot bookkeeping).
//!
//! Map-file I/O moved to `blackletter_map::io` (Phase 1: the map
//! compiler crate owns format parsing, carving, and SDF baking).

pub mod grid;
pub mod path;
pub mod policy;
pub mod state;
pub mod zones;
