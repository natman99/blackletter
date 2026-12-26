//! The Monster Workshop (monster-workshop-plan.md): a GPUI-free data
//! model and balance evaluator shared by the GUI tab, the CLI, and the
//! MCP server.
//!
//! The editor state is a [`monster::MonsterSpec`] of typed mechanical
//! primitives — never prose — so `evaluate_monster` prices it with a
//! handful of floating-point ops against [`weights::BalanceWeights`]
//! baked from an offline ridge fit over the SRD monster corpus. The
//! party overlay ([`party::PartySnapshot`]) is built non-mutating from
//! live `Character` sheets, so a matchup check never touches campaign
//! state.

pub mod fitted;
pub mod from_srd;
pub mod monster;
pub mod party;
pub mod weights;

pub use fitted::fitted_weights;
pub use from_srd::spec_from_monster;
pub use monster::{BalanceReport, BalanceWarning, MonsterSpec, evaluate_monster};
pub use party::{PartyMember, PartySnapshot};
pub use weights::BalanceWeights;
