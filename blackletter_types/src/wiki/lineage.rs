//! Canonical structural lineage, precomputed at `WikiIndex::build` time.
//!
//! The wiki's flat row list strands nested entries (a subclass feature
//! sits in a 1,041-row feature list with no sense of where it lives).
//! Every row therefore carries a breadcrumb of [`LineageSeg`]s computed
//! once from the same facet/link data the index already scans — zero
//! runtime cost, no click history involved.
//!
//! A segment is either a real entry (Class, Subclass, parent Feature,
//! Race) or a facet bucket (school "Evocation", level "Lv 3", rarity
//! "Rare", a vault folder). Buckets are not jumpable rows, but their
//! chevron lists every sibling under the tier, which is what the
//! sibling popover and shift-h/l stepping need.

use std::collections::HashMap;

use super::SourceLayer;
use super::entry::{WikiKind, WikiRef};
use super::index::WikiRow;

/// One tier of a row's canonical breadcrumb path.
#[derive(Debug, Clone, PartialEq)]
pub struct LineageSeg {
    /// Display label ("Sorcerer", "Clockwork Soul", "Evocation", "Lv 3",
    /// "Locations").
    pub label: String,
    /// Some when the segment names a real wiki row: `u` (parent jump)
    /// walks to the nearest such ancestor, and clicking the segment
    /// jumps there. `None` marks a facet/folder bucket.
    pub entry: Option<WikiRef>,
    /// Every row under this tier, canonically ordered (features by
    /// unlock level then name; everything else by name). Includes the
    /// row itself (or the ancestor segment below it).
    pub siblings: Vec<WikiRef>,
}

/// The lineage tables for one index: per-row seg lists, keyed by row
/// position (parallel to `WikiIndex::rows`).
pub(crate) struct Lineage {
    pub per_row: Vec<Vec<LineageSeg>>,
}

fn cap(s: &str) -> String {
    let mut out = s.to_string();
    if let Some(c) = out.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    out
}

fn lv_label(level: u8) -> String {
    format!("Lv {level}")
}

/// Folded name for stable ordering ties.
fn fold(s: &str) -> String {
    s.to_lowercase()
}

/// Canonical structural lineage for every row. Runs once per index
/// build, after rows and `by_ref` exist. Rules per kind:
///
/// - Feature: parent feature (if any) › subclass kit (if any) or a
///   `Lv n` base-class bucket › class.
/// - Subclass: its class (siblings = the class's other subclasses).
/// - Subrace / Trait: their race.
/// - Spell: school bucket › level bucket (siblings within the school).
/// - Magic item: rarity bucket › category bucket.
/// - Monster: creature-type bucket.
/// - Campaign notes: vault-folder buckets from the note path
///   (`Endara/Locations/Ironhold.md` → a `Locations` bucket), so
///   campaign notes never blur into rules tiers.
///
/// Bucket membership is collected once per bucket key, sorted once,
/// then cloned onto each member row — O(rows) scans, not per-row sorts.
pub(crate) fn compute(rows: &[WikiRow<'_>]) -> Lineage {
    let class_of = |r: &WikiRow<'_>| -> Option<WikiRef> {
        r.links_out.iter().find(|t| t.0 == WikiKind::Class).cloned()
    };
    let subclass_of = |r: &WikiRow<'_>| -> Option<WikiRef> {
        r.links_out
            .iter()
            .find(|t| t.0 == WikiKind::Subclass)
            .cloned()
    };
    let race_of = |r: &WikiRow<'_>| -> Option<WikiRef> {
        r.links_out.iter().find(|t| t.0 == WikiKind::Race).cloned()
    };
    let parent_feature_of = |r: &WikiRow<'_>| -> Option<WikiRef> {
        r.links_out
            .iter()
            .find(|t| t.0 == WikiKind::Feature)
            .cloned()
    };
    let spell_school = |r: &WikiRow<'_>| r.facets.spell.as_ref().map(|f| f.school.clone());
    let spell_level = |r: &WikiRow<'_>| r.facets.spell.as_ref().map(|f| f.level);
    let mi_rarity = |r: &WikiRow<'_>| r.facets.magic_item.as_ref().map(|f| f.rarity.clone());
    let mi_category = |r: &WikiRow<'_>| r.facets.magic_item.as_ref().map(|f| f.category.clone());
    let mon_type = |r: &WikiRow<'_>| {
        let t = r.facets.monster.as_ref()?;
        if t.r#type.is_empty() {
            None
        } else {
            Some(t.r#type.clone())
        }
    };

    // ---- bucket collection (one pass per grouping) ----
    // key -> member row indexes; sorted once per key, then cloned.
    let mut buckets: HashMap<String, Vec<usize>> = HashMap::new();
    let mut bucket = |key: String, i: usize| {
        buckets.entry(key).or_default().push(i);
    };
    // All classes (the top tier for every class feature).
    let all_classes: Vec<usize> = (0..rows.len())
        .filter(|&i| rows[i].id.kind == WikiKind::Class)
        .collect();
    for (i, r) in rows.iter().enumerate() {
        match r.id.kind {
            WikiKind::Feature => {
                // A nested feature (Dragon Ancestor: Red) belongs to its
                // parent's tier, not the kit's top-level list; the kit
                // tier lists the kit's own features, the parent tier the
                // variants.
                if let Some(p) = parent_feature_of(r) {
                    bucket(format!("feat-parent\0{}", p.1), i);
                }
                if let Some(sc) = subclass_of(r)
                    && parent_feature_of(r).is_none()
                {
                    bucket(format!("subclass-kit\0{}", sc.1), i);
                } else if let Some(cl) = class_of(r)
                    && parent_feature_of(r).is_none()
                {
                    let lvl = r.facets.feature.as_ref().map_or(0, |f| f.level);
                    bucket(format!("class-lvl\0{}\0{lvl}", cl.1), i);
                }
            }
            WikiKind::Subclass => {
                if let Some(cl) = class_of(r) {
                    bucket(format!("class-subclasses\0{}", cl.1), i);
                }
            }
            WikiKind::Subrace => {
                if let Some(rc) = race_of(r) {
                    bucket(format!("race-subraces\0{}", rc.1), i);
                }
            }
            WikiKind::Trait => {
                if let Some(rc) = race_of(r) {
                    bucket(format!("race-traits\0{}", rc.1), i);
                }
            }
            WikiKind::Spell => {
                if let Some(school) = spell_school(r) {
                    bucket(format!("school\0{school}"), i);
                    if let Some(lvl) = spell_level(r) {
                        bucket(format!("school-lvl\0{school}\0{lvl}"), i);
                    }
                }
            }
            WikiKind::MagicItem => {
                if let Some(rar) = mi_rarity(r) {
                    bucket(format!("mi-rarity\0{rar}"), i);
                    if let Some(cat) = mi_category(r) {
                        bucket(format!("mi-cat\0{rar}\0{cat}"), i);
                    }
                }
            }
            WikiKind::Monster => {
                if let Some(t) = mon_type(r) {
                    bucket(format!("mon-type\0{t}"), i);
                }
            }
            _ => {
                if r.id.layer == SourceLayer::Campaign {
                    let parts: Vec<&str> = r.id.index.split('/').collect();
                    // One bucket per intermediate folder (skip the
                    // campaign root folder and the file name itself).
                    for depth in 1..parts.len().saturating_sub(1) {
                        bucket(format!("vault\0{}", parts[..=depth].join("/")), i);
                    }
                }
            }
        }
    }

    // Sort each bucket once. Feature-kit buckets order by unlock level
    // then name (the books' subclass-kit order); everything else by
    // folded name then index.
    let feat_level = |i: usize| -> u8 { rows[i].facets.feature.as_ref().map_or(0, |f| f.level) };
    let name_key =
        |i: usize| -> (String, String) { (fold(rows[i].entry.name()), rows[i].id.index.clone()) };
    let mut sorted: HashMap<&str, Vec<WikiRef>> = HashMap::new();
    for (key, members) in &buckets {
        let mut m = members.clone();
        if key.starts_with("subclass-kit") || key.starts_with("feat-parent") {
            m.sort_by_key(|&i| (feat_level(i), name_key(i)));
        } else {
            m.sort_by_key(|&i| name_key(i));
        }
        sorted.insert(
            key.as_str(),
            m.iter()
                .map(|&i| (rows[i].id.kind, rows[i].id.index.clone()))
                .collect(),
        );
    }
    let classes_sorted: Vec<WikiRef> = {
        let mut m = all_classes.clone();
        m.sort_by_key(|&i| name_key(i));
        m.iter()
            .map(|&i| (rows[i].id.kind, rows[i].id.index.clone()))
            .collect()
    };
    let seg_of = |key: &str, label: String, entry: Option<WikiRef>| -> Option<LineageSeg> {
        sorted
            .get(key)
            .filter(|sibs| sibs.len() > 1)
            .map(|sibs| LineageSeg {
                label,
                entry,
                siblings: sibs.clone(),
            })
    };
    let entry_name = |kind: WikiKind, index: &str| -> String {
        rows.iter()
            .find(|x| x.id.kind == kind && x.id.index == index)
            .map_or_else(|| index.to_string(), |x| x.entry.name().to_string())
    };

    let mut per_row = Vec::with_capacity(rows.len());
    for r in rows.iter() {
        let mut segs: Vec<LineageSeg> = Vec::new();
        match r.id.kind {
            WikiKind::Feature => {
                // Segments are outermost-first (Class › Subclass ›
                // parent feature › this row), matching the breadcrumb
                // bar's reading order.
                if let Some(cl) = class_of(r) {
                    segs.push(LineageSeg {
                        label: entry_name(cl.0, &cl.1),
                        entry: Some(cl),
                        siblings: classes_sorted.clone(),
                    });
                }
                if let Some(sc) = subclass_of(r) {
                    if let Some(seg) = seg_of(
                        &format!("subclass-kit\0{}", sc.1),
                        entry_name(sc.0, &sc.1),
                        Some(sc.clone()),
                    ) {
                        segs.push(seg);
                    }
                } else if let Some(cl) = class_of(r) {
                    let lvl = r.facets.feature.as_ref().map_or(0, |f| f.level);
                    if let Some(seg) =
                        seg_of(&format!("class-lvl\0{}\0{lvl}", cl.1), lv_label(lvl), None)
                    {
                        segs.push(seg);
                    }
                }
                if let Some(p) = parent_feature_of(r)
                    && let Some(seg) = seg_of(
                        &format!("feat-parent\0{}", p.1),
                        entry_name(p.0, &p.1),
                        Some(p.clone()),
                    )
                {
                    segs.push(seg);
                }
            }
            WikiKind::Subclass => {
                if let Some(cl) = class_of(r) {
                    // An entry-backed tier always exists (the breadcrumb
                    // Class > Sorcerer > Draconic is the point), even
                    // when the class has only one subclass in the corpus.
                    segs.push(LineageSeg {
                        label: entry_name(cl.0, &cl.1),
                        entry: Some(cl.clone()),
                        siblings: sorted
                            .get(format!("class-subclasses\0{}", cl.1).as_str())
                            .cloned()
                            .unwrap_or_default(),
                    });
                }
            }
            WikiKind::Subrace | WikiKind::Trait => {
                if let Some(rc) = race_of(r) {
                    let key = if r.id.kind == WikiKind::Subrace {
                        format!("race-subraces\0{}", rc.1)
                    } else {
                        format!("race-traits\0{}", rc.1)
                    };
                    segs.push(LineageSeg {
                        label: entry_name(rc.0, &rc.1),
                        entry: Some(rc.clone()),
                        siblings: sorted.get(key.as_str()).cloned().unwrap_or_default(),
                    });
                }
            }
            WikiKind::Spell => {
                if let Some(school) = spell_school(r) {
                    if let Some(seg) = seg_of(&format!("school\0{school}"), cap(&school), None) {
                        segs.push(seg);
                    }
                    if let Some(lvl) = spell_level(r)
                        && let Some(seg) =
                            seg_of(&format!("school-lvl\0{school}\0{lvl}"), lv_label(lvl), None)
                    {
                        segs.push(seg);
                    }
                }
            }
            WikiKind::MagicItem => {
                if let Some(rar) = mi_rarity(r) {
                    if let Some(seg) = seg_of(&format!("mi-rarity\0{rar}"), cap(&rar), None) {
                        segs.push(seg);
                    }
                    if let Some(cat) = mi_category(r)
                        && let Some(seg) = seg_of(
                            &format!("mi-cat\0{rar}\0{cat}"),
                            cap(&cat.replace('-', " ")),
                            None,
                        )
                    {
                        segs.push(seg);
                    }
                }
            }
            WikiKind::Monster => {
                if let Some(t) = mon_type(r)
                    && let Some(seg) = seg_of(&format!("mon-type\0{t}"), cap(&t), None)
                {
                    segs.push(seg);
                }
            }
            // Campaign notes: vault-folder tiers.
            _ => {
                if r.id.layer == SourceLayer::Campaign {
                    let parts: Vec<&str> = r.id.index.split('/').collect();
                    for depth in 1..parts.len().saturating_sub(1) {
                        let prefix = parts[..=depth].join("/");
                        if let Some(seg) =
                            seg_of(&format!("vault\0{prefix}"), parts[depth].to_string(), None)
                        {
                            segs.push(seg);
                        }
                    }
                }
            }
        }
        per_row.push(segs);
    }
    Lineage { per_row }
}
