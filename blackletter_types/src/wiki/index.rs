//! `WikiIndex::build`: one pass over corpus + library producing rows
//! with precomputed haystacks, facet bags, and the link graph, plus
//! the reverse (backlink) map. Rebuilt whenever the effective corpus
//! changes (campaign open/close) — ~1.5k rows, instant.

use std::collections::HashMap;

use super::{
    entry::{WikiEntry, WikiId, WikiKind, WikiRef, attunement_required},
    facets::{
        ClassFacets, FacetBag, FeatFacets, FeatureFacets, ItemFacets, MagicItemFacets,
        MonsterFacets, RaceFacets, SpellFacets, casting_bucket, duration_bucket, range_bucket,
    },
    lineage::{self, LineageSeg},
};
use crate::campaign::{CampaignIndex, fold_name, link_target_base};
use crate::database::corpus::Corpus;
use crate::library::Library;

#[derive(Debug, Clone)]
pub struct WikiRow<'a> {
    pub id: WikiId,
    pub entry: WikiEntry<'a>,
    /// Lowercase search haystack: name + index (hyphens folded) +
    /// summary + detail — the picker's recipe, generalized.
    pub hay: String,
    pub facets: FacetBag,
    pub links_out: Vec<WikiRef>,
    /// A house rule (roadmap item 3) touched this row's index — the
    /// detail pane badges it and cites the ruling.
    pub house_ruled: bool,
    /// Visibility corpus tag (VTT plan Phase 0): stamped from
    /// `Corpus::visibility`; the spoiler-free Player Window filters
    /// `DmOnly` rows out before they reach the second display.
    pub visibility: super::entry::Visibility,
}

pub struct WikiIndex<'a> {
    rows: Vec<WikiRow<'a>>,
    by_ref: HashMap<(WikiKind, String), usize>,
    backlinks: HashMap<WikiRef, Vec<u32>>,
    /// Canonical structural lineage per row (breadcrumb tiers +
    /// sibling lists), precomputed once at build.
    lineage: lineage::Lineage,
}

mod build;
mod owned;
pub use owned::*;
mod entry;
pub use entry::*;
#[cfg(all(test, feature = "campaign"))]
mod campaign_rows;
#[cfg(test)]
mod tests;

impl<'a> WikiIndex<'a> {
    #[must_use]
    pub fn rows(&self) -> &[WikiRow<'a>] {
        &self.rows
    }

    #[must_use]
    pub fn row(&self, i: usize) -> &WikiRow<'a> {
        &self.rows[i]
    }

    #[must_use]
    pub fn find(&self, kind: WikiKind, index: &str) -> Option<usize> {
        self.by_ref.get(&(kind, index.to_string())).copied()
    }

    /// Row ids whose `links_out` contain this ref (the backlink pane).
    #[must_use]
    pub fn backlinks(&self, target: &WikiRef) -> &[u32] {
        self.backlinks.get(target).map_or(&[], |v| v.as_slice())
    }

    /// Count of rows per kind, for the rail badges.
    #[must_use]
    pub fn kind_counts(&self) -> HashMap<WikiKind, usize> {
        let mut m = HashMap::new();
        for r in &self.rows {
            *m.entry(r.id.kind).or_insert(0) += 1;
        }
        m
    }

    /// The canonical breadcrumb tiers for row `i` (empty for rows with
    /// no structural parent).
    #[must_use]
    pub fn lineage(&self, i: usize) -> &[LineageSeg] {
        &self.lineage.per_row[i]
    }
}
