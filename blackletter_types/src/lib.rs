pub mod sheet;
pub use sheet::*;

// Character creation over the corpus; rides the serde feature because the
// corpus types do.
#[cfg(feature = "serde")]
pub mod build;

// House rules as typed corpus overrides; rides serde like the corpus.
#[cfg(feature = "serde")]
pub mod overrides;

pub mod database;
pub mod library;

// Headless wiki index (browse/filter/cross-link engine); rides the
// serde feature because the corpus types do.
#[cfg(feature = "serde")]
pub mod wiki;

// Campaign-notes bridge: read-only consumer of a Shale vault index.
// The types compile always (the wiki engine names them); only the
// rusqlite loader and the SQLite fixture ride the `campaign` feature.
pub mod campaign;

// Monster Workshop: the GPUI-free editor model and balance evaluator
// (monster-workshop-plan.md). Rides serde: MonsterSpec round-trips as
// the editor document, and the SRD importer reads corpus rows.
#[cfg(feature = "serde")]
pub mod workshop;
