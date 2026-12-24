//! Headless wiki index (plan wiki Phase B): one browsable, filterable,
//! cross-linked view over every corpus and library entry. Pure data —
//! the GPUI wiki view, `blackletter_cli wiki`, and later the MCP/agent
//! surface all query this same engine. No gpui, no I/O.

pub mod dsl;
pub mod entry;
pub mod facets;
pub mod filter;
pub mod index;
pub mod lens;
pub mod lineage;
pub mod markdown;

pub use dsl::{DslError, parse_dsl, print_filter};
pub use entry::{SourceLayer, WikiEntry, WikiId, WikiKind, WikiRef};
pub use facets::FacetBag;
pub use filter::{FacetQuery, WikiFilter, apply, apply_owned};
pub use index::{OwnedIndex, OwnedRow, WikiIndex, WikiRow, find_entry};
pub use lens::{Lens, SheetContext, SheetLens};
