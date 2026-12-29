//! The owned mirror rows the GPUI view holds.

use super::*;

/// Owned mirror of a [`WikiRow`]: the GPUI view can't hold a struct
/// borrowing from an `Arc<Corpus>` it also owns, so the GUI keeps these
/// (the borrowed `WikiIndex` stays the CLI/detail-path shape).
#[derive(Debug, Clone)]
pub struct OwnedRow {
    pub id: WikiId,
    pub name: String,
    pub summary: String,
    pub hay: String,
    pub facets: FacetBag,
    pub links_out: Vec<WikiRef>,
    pub house_ruled: bool,
    /// Visibility corpus tag (VTT plan Phase 0), carried from `WikiRow`.
    pub visibility: crate::wiki::entry::Visibility,
    /// Canonical breadcrumb tiers (Class › Sorcerer › Lv 2 › …), each
    /// carrying its sibling list. Carried verbatim from `WikiRow`'s
    /// index-level lineage table at build time.
    pub lineage: Vec<LineageSeg>,
}

#[derive(Debug, Clone)]
pub struct OwnedIndex {
    rows: Vec<OwnedRow>,
    by_ref: HashMap<(WikiKind, String), usize>,
    backlinks: HashMap<WikiRef, Vec<u32>>,
}

impl OwnedIndex {
    #[must_use]
    pub fn rows(&self) -> &[OwnedRow] {
        &self.rows
    }

    #[must_use]
    pub fn row(&self, i: usize) -> &OwnedRow {
        &self.rows[i]
    }

    #[must_use]
    pub fn find(&self, kind: WikiKind, index: &str) -> Option<usize> {
        self.by_ref.get(&(kind, index.to_string())).copied()
    }

    #[must_use]
    pub fn backlinks(&self, target: &WikiRef) -> &[u32] {
        self.backlinks.get(target).map_or(&[], |v| v.as_slice())
    }
}

impl WikiIndex<'_> {
    /// Clone the browsable metadata out of the borrowed index. Detail
    /// text is *not* copied: the view re-fetches the typed entry via
    /// [`find_entry`] when a row is selected.
    #[must_use]
    pub fn into_owned(self) -> OwnedIndex {
        OwnedIndex {
            rows: self
                .rows
                .iter()
                .enumerate()
                .map(|(i, r)| OwnedRow {
                    id: r.id.clone(),
                    name: r.entry.name().to_string(),
                    summary: r.entry.summary(),
                    hay: r.hay.clone(),
                    facets: r.facets.clone(),
                    links_out: r.links_out.clone(),
                    house_ruled: r.house_ruled,
                    visibility: r.visibility,
                    lineage: self.lineage.per_row[i].clone(),
                })
                .collect(),
            by_ref: self.by_ref,
            backlinks: self.backlinks,
        }
    }
}
