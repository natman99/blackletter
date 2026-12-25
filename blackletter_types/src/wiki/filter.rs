//! The single typed filter AST. GUI chips mutate it; the DSL bar is a
//! textual mirror of it (parse + print); `apply` answers it against the
//! index. Facets constrain ONLY the kinds they apply to — a spell facet
//! never silently drops class or item rows — so combined queries stay
//! predictable ("class:wizard level:<=3" = wizard spells AND wizard
//! features, each checked by its own kind's rule).

use super::{
    entry::WikiKind,
    facets::{AttackFilter, CastingBucket, DurationBucket, FacetBag, RangeBucket, Tri},
    index::{OwnedIndex, WikiIndex},
    lens::Lens,
};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FacetQuery {
    // --- spell + feature shared ---
    /// Spell level / class-feature level.
    pub levels: Vec<u8>,
    pub schools: Vec<String>,
    /// Matches spell classes, feature class/subclass.
    pub classes: Vec<String>,
    // --- spell ---
    pub concentration: Tri,
    pub ritual: Tri,
    pub casting: CastingBucket,
    /// All requested must be present ("v s" => needs both).
    pub components: Vec<String>,
    pub damage_types: Vec<String>,
    /// Spell save DC type (intersects).
    pub saves: Vec<String>,
    pub attack: AttackFilter,
    pub range: RangeBucket,
    pub duration: DurationBucket,
    // --- feat ---
    /// (ability index, minimum score; 0 = any minimum).
    pub prereq_abilities: Vec<(String, i32)>,
    pub prereq_none: bool,
    // --- item ---
    pub categories: Vec<String>,
    pub weapon_categories: Vec<String>,
    pub weapon_ranges: Vec<String>,
    pub armor_categories: Vec<String>,
    pub properties: Vec<String>,
    /// Max cost, in copper pieces (the DSL parses unit suffixes).
    pub max_cost_cp: Option<i64>,
    pub max_weight_lb: Option<f64>,
    pub min_ac: Option<i64>,
    // --- magic item ---
    pub rarities: Vec<String>,
    pub attunement: Tri,
    // --- race ---
    pub sizes: Vec<String>,
    pub min_speed: Option<i64>,
    // --- class ---
    pub hit_dice: Vec<i64>,
    // --- monster ---
    /// Inclusive CR bounds, parsed from `cr:1..3`, `cr:<=1/2`, `cr:3`.
    pub cr: Option<(f64, f64)>,
    /// Creature types (OR within the key); matches subtype too, so
    /// `type:devil` finds the pit fiend's "devil (pit fiend)" line.
    pub creature_types: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WikiFilter {
    /// Empty = all kinds.
    pub kinds: Vec<WikiKind>,
    /// Lowercase tokens, AND-combined (picker recipe).
    pub text: Vec<String>,
    pub facets: FacetQuery,
    /// Sheet-aware lens (`owned:yes` / `eligible:me`). Evaluated at
    /// query time against a borrowed `Character`; with no sheet in
    /// hand the filter matches nothing (the caller says why).
    pub lens: Option<Lens>,
    /// Visibility corpus tag filter (VTT plan Phase 0). `Some(Public)`
    /// is the Player Window's stance: DM-only rows never appear.
    /// `None` (the default) sees everything — the DM cockpit.
    pub max_visibility: Option<super::entry::Visibility>,
}

impl WikiFilter {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// Rows matching `f`, best-rank first (stable within rank). `sheet`
/// answers the sheet-aware lenses; a lens with no sheet = no hits.
#[must_use]
pub fn apply(
    index: &WikiIndex<'_>,
    f: &WikiFilter,
    sheet: Option<super::lens::SheetContext<'_>>,
) -> Vec<usize> {
    let mut hits: Vec<usize> = Vec::new();
    for (i, row) in index.rows().iter().enumerate() {
        // Visibility gate first: a DmOnly row is invisible to a
        // Public-max query no matter what else matches (the Player
        // Window's stance).
        if let Some(max) = f.max_visibility {
            if row.visibility > max {
                continue;
            }
        }
        if !matches_parts(row.id.kind, &row.hay, &row.facets, f) {
            continue;
        }
        if let Some(lens) = f.lens {
            let Some(ctx) = &sheet else {
                return Vec::new();
            };
            if !super::lens::lens_matches(&row.id, row.entry.name(), &row.facets, lens, ctx) {
                continue;
            }
        }
        hits.push(i);
    }
    hits.sort_by_key(|i| {
        let r = index.row(*i);
        rank(r.entry.name(), &r.id.index, &f.text)
    });
    hits
}

/// [`apply`] over the owned index (the GUI's copy).
#[must_use]
pub fn apply_owned(
    index: &OwnedIndex,
    f: &WikiFilter,
    sheet: Option<super::lens::SheetContext<'_>>,
) -> Vec<usize> {
    let mut hits: Vec<usize> = Vec::new();
    for (i, row) in index.rows().iter().enumerate() {
        if let Some(max) = f.max_visibility {
            if row.visibility > max {
                continue;
            }
        }
        if !matches_parts(row.id.kind, &row.hay, &row.facets, f) {
            continue;
        }
        if let Some(lens) = f.lens {
            let Some(ctx) = &sheet else {
                return Vec::new();
            };
            if !super::lens::lens_matches(&row.id, &row.name, &row.facets, lens, ctx) {
                continue;
            }
        }
        hits.push(i);
    }
    hits.sort_by_key(|i| {
        let r = index.row(*i);
        rank(&r.name, &r.id.index, &f.text)
    });
    hits
}

fn matches_parts(kind: WikiKind, hay: &str, facets: &FacetBag, f: &WikiFilter) -> bool {
    if !f.kinds.is_empty() && !f.kinds.contains(&kind) {
        return false;
    }
    for tok in &f.text {
        if !hay.contains(tok.as_str()) {
            return false;
        }
    }
    let q = &f.facets;
    match kind {
        WikiKind::Spell => {
            let Some(s) = &facets.spell else {
                return true;
            };
            if !q.levels.is_empty() && !q.levels.contains(&s.level) {
                return false;
            }
            if !q.schools.is_empty() && !q.schools.contains(&s.school) {
                return false;
            }
            if !q.classes.is_empty()
                && !q
                    .classes
                    .iter()
                    .any(|c| s.classes.contains(c) || s.subclasses.contains(c))
            {
                return false;
            }
            if q.concentration != Tri::Any && (Tri::Yes == q.concentration) != s.concentration {
                return false;
            }
            if q.ritual != Tri::Any && (Tri::Yes == q.ritual) != s.ritual {
                return false;
            }
            if q.casting != CastingBucket::Any && q.casting != s.casting {
                return false;
            }
            if !q.components.is_empty() && !q.components.iter().all(|c| s.components.contains(c)) {
                return false;
            }
            if !q.damage_types.is_empty()
                && !q.damage_types.iter().any(|d| s.damage_types.contains(d))
            {
                return false;
            }
            if !q.saves.is_empty() && !q.saves.iter().any(|d| s.saves.contains(d)) {
                return false;
            }
            if q.attack != AttackFilter::Any {
                let want = match q.attack {
                    AttackFilter::Attack => s.has_attack,
                    AttackFilter::Save => s.has_save,
                    AttackFilter::Neither => !s.has_attack && !s.has_save,
                    AttackFilter::Any => true,
                };
                if !want {
                    return false;
                }
            }
            if q.range != RangeBucket::Any && q.range != s.range {
                return false;
            }
            if q.duration != DurationBucket::Any && q.duration != s.duration {
                return false;
            }
            true
        }
        WikiKind::Feat => {
            let Some(ft) = &facets.feat else {
                return true;
            };
            if q.prereq_none && !ft.prereqs.is_empty() {
                return false;
            }
            for (ability, min) in &q.prereq_abilities {
                let have = ft
                    .prereqs
                    .iter()
                    .any(|(a, m)| a == ability && (min == &0 || m >= min));
                if !have {
                    return false;
                }
            }
            true
        }
        WikiKind::Feature => {
            let Some(ft) = &facets.feature else {
                return true;
            };
            if !q.levels.is_empty() && !q.levels.contains(&ft.level) {
                return false;
            }
            if !q.classes.is_empty() {
                let owner: Option<&String> = ft.class.as_ref().or(ft.subclass.as_ref());
                match owner {
                    Some(o) if q.classes.iter().any(|c| c == o) => {}
                    _ => return false,
                }
            }
            true
        }
        WikiKind::Item => {
            let Some(it) = &facets.item else {
                return true;
            };
            if !q.categories.is_empty() && !q.categories.contains(&it.category) {
                return false;
            }
            if !q.weapon_categories.is_empty()
                && !it
                    .weapon_category
                    .as_ref()
                    .is_some_and(|w| q.weapon_categories.contains(w))
            {
                return false;
            }
            if !q.weapon_ranges.is_empty()
                && !it
                    .weapon_range
                    .as_ref()
                    .is_some_and(|w| q.weapon_ranges.contains(w))
            {
                return false;
            }
            if !q.armor_categories.is_empty()
                && !it
                    .armor_category
                    .as_ref()
                    .is_some_and(|a| q.armor_categories.contains(a))
            {
                return false;
            }
            if !q.properties.is_empty() && !q.properties.iter().all(|p| it.properties.contains(p)) {
                return false;
            }
            if let Some(max) = q.max_cost_cp
                && !it.cost_cp.is_some_and(|c| c <= max)
            {
                return false;
            }
            if let Some(max) = q.max_weight_lb
                && !it.weight_lb.is_some_and(|w| w <= max)
            {
                return false;
            }
            if let Some(min) = q.min_ac
                && !it.ac.is_some_and(|a| a >= min)
            {
                return false;
            }
            true
        }
        WikiKind::MagicItem => {
            let Some(m) = &facets.magic_item else {
                return true;
            };
            if !q.rarities.is_empty() && !q.rarities.contains(&m.rarity) {
                return false;
            }
            if q.attunement != Tri::Any && (Tri::Yes == q.attunement) != m.attunement {
                return false;
            }
            true
        }
        WikiKind::Race => {
            let Some(r) = &facets.race else {
                return true;
            };
            if !q.sizes.is_empty() && !q.sizes.contains(&r.size) {
                return false;
            }
            if let Some(min) = q.min_speed
                && r.speed < min
            {
                return false;
            }
            true
        }
        WikiKind::Class => {
            let Some(c) = &facets.class else {
                return true;
            };
            q.hit_dice.is_empty() || q.hit_dice.contains(&c.hit_die)
        }
        WikiKind::Monster => {
            let Some(m) = &facets.monster else {
                return true;
            };
            if let Some((lo, hi)) = q.cr {
                // A row with no CR (custom block missing the field)
                // never satisfies a CR range.
                if m.cr <= 0.0 || m.cr < lo - 0.01 || m.cr > hi + 0.01 {
                    return false;
                }
            }
            if !q.creature_types.is_empty()
                && !q
                    .creature_types
                    .iter()
                    .any(|t| t == &m.r#type || t == &m.subtype)
            {
                return false;
            }
            // Race-side facets apply to monsters too: they carry a
            // size and a walking speed.
            if !q.sizes.is_empty() && !q.sizes.contains(&m.size) {
                return false;
            }
            if let Some(min) = q.min_speed
                && !m.walk_speed.is_some_and(|s| s >= min)
            {
                return false;
            }
            true
        }
        _ => true,
    }
}

/// Relevance rank for the default (name-first) ordering.
fn rank(name_in: &str, index_in: &str, text: &[String]) -> u8 {
    if text.is_empty() {
        return 0;
    }
    let name = name_in.to_ascii_lowercase();
    let idx = index_in.replace('-', " ").to_ascii_lowercase();
    if text.iter().all(|t| name.starts_with(t)) {
        0
    } else if text.iter().all(|t| name.contains(t)) {
        1
    } else if text.iter().all(|t| idx.contains(t)) {
        2
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::reference::Edition;
    use crate::wiki::WikiIndex;
    use std::path::Path;

    fn fixture() -> (crate::database::corpus::Corpus, crate::library::Library) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        (
            crate::database::corpus::Corpus::load(&dir, Edition::Y2014).expect("corpus"),
            crate::library::Library::default(),
        )
    }

    fn names(ix: &WikiIndex<'_>, hits: &[usize]) -> Vec<String> {
        hits.iter()
            .map(|i| ix.row(*i).entry.name().to_string())
            .collect()
    }

    #[test]
    fn text_tokens_and_rank() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let f = WikiFilter {
            text: vec!["fire".into()],
            ..Default::default()
        };
        let hits = apply(&ix, &f, None);
        assert!(names(&ix, &hits).iter().any(|n| n == "Fireball"));
        // Ranked: "fire..." name-prefix beats mid-name matches.
        let first = ix.row(hits[0]).entry.name().to_ascii_lowercase();
        assert!(first.starts_with("fire"), "first was {first}");
    }

    #[test]
    fn spell_facets_filter() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let f = WikiFilter {
            kinds: vec![WikiKind::Spell],
            facets: FacetQuery {
                levels: vec![3],
                schools: vec!["evocation".into()],
                classes: vec!["wizard".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = names(&ix, &apply(&ix, &f, None));
        assert!(hits.contains(&"Fireball".to_string()));
        assert!(!hits.contains(&"Cone of Cold".to_string())); // wizard-only evoker? verify: cone of cold IS wizard evo lvl 6 — excluded by level
        assert!(!hits.contains(&"Shield".to_string())); // level 1 abjuration
        assert!(hits.iter().all(|n| {
            ix.find(WikiKind::Spell, &n.to_ascii_lowercase().replace(' ', "-"))
                .is_some()
        }));
    }

    #[test]
    fn facets_do_not_drop_other_kinds() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        // class: wizard with no kind gate: wizard spells AND wizard features
        // both survive; items (no class facet) survive too.
        let f = WikiFilter {
            facets: FacetQuery {
                classes: vec!["wizard".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = apply(&ix, &f, None);
        let kinds: Vec<WikiKind> = hits.iter().map(|i| ix.row(*i).id.kind).collect();
        assert!(kinds.contains(&WikiKind::Spell));
        assert!(kinds.contains(&WikiKind::Feature));
        assert!(kinds.contains(&WikiKind::Item));
        // But non-wizard spells are out.
        assert!(!names(&ix, &hits).contains(&"Cure Wounds".to_string()));
        assert!(names(&ix, &hits).contains(&"Fire Bolt".to_string()));
    }

    #[test]
    fn item_and_magic_item_facets() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let f = WikiFilter {
            kinds: vec![WikiKind::Item],
            facets: FacetQuery {
                armor_categories: vec!["heavy".into()],
                min_ac: Some(18),
                max_weight_lb: Some(65.0),
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = names(&ix, &apply(&ix, &f, None));
        assert!(hits.contains(&"Plate Armor".to_string()));
        assert!(!hits.contains(&"Leather Armor".to_string()));

        let f2 = WikiFilter {
            kinds: vec![WikiKind::MagicItem],
            facets: FacetQuery {
                rarities: vec!["legendary".into()],
                attunement: Tri::Yes,
                ..Default::default()
            },
            ..Default::default()
        };
        let hits2 = apply(&ix, &f2, None);
        assert!(!hits2.is_empty());
        assert!(hits2.iter().all(|i| {
            let r = ix.row(*i);
            r.id.kind == WikiKind::MagicItem
                && r.facets.magic_item.as_ref().unwrap().attunement
                && r.facets.magic_item.as_ref().unwrap().rarity == "legendary"
        }));
    }

    #[test]
    fn feat_prereq_facets() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let f = WikiFilter {
            kinds: vec![WikiKind::Feat],
            facets: FacetQuery {
                prereq_abilities: vec![("str".into(), 13)],
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = names(&ix, &apply(&ix, &f, None));
        assert!(hits.contains(&"Grappler".to_string()));
        let f2 = WikiFilter {
            kinds: vec![WikiKind::Feat],
            facets: FacetQuery {
                prereq_abilities: vec![("int".into(), 13)],
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(!names(&ix, &apply(&ix, &f2, None)).contains(&"Grappler".to_string()));
    }

    #[test]
    fn monster_cr_and_type_facets() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        // cr:1..3 type:undead — the VTT encounter-preset query.
        let f = WikiFilter {
            kinds: vec![WikiKind::Monster],
            facets: FacetQuery {
                cr: Some((1.0, 3.0)),
                creature_types: vec!["undead".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = names(&ix, &apply(&ix, &f, None));
        assert!(hits.contains(&"Wight".to_string())); // CR 3 undead
        assert!(hits.contains(&"Ghast".to_string())); // CR 2 undead
        assert!(!hits.contains(&"Zombie".to_string())); // CR 1/4 undead
        assert!(!hits.contains(&"Pit Fiend".to_string())); // CR 20 fiend
        assert!(!hits.contains(&"Ogre".to_string())); // CR 2 giant
        // Fractional CR: cr:1/4 finds the zombie.
        let f14 = WikiFilter {
            kinds: vec![WikiKind::Monster],
            facets: FacetQuery {
                cr: Some((0.25, 0.25)),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(names(&ix, &apply(&ix, &f14, None)).contains(&"Zombie".to_string()));
        // Subtype match: type:devil finds the pit fiend (type fiend,
        // subtype devil).
        let fdev = WikiFilter {
            kinds: vec![WikiKind::Monster],
            facets: FacetQuery {
                creature_types: vec!["devil".into()],
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(names(&ix, &apply(&ix, &fdev, None)).contains(&"Pit Fiend".to_string()));
        // Size/speed facets now gate monsters too (previously pass-through).
        let fsize = WikiFilter {
            kinds: vec![WikiKind::Monster],
            facets: FacetQuery {
                sizes: vec!["huge".into()],
                min_speed: Some(40),
                ..Default::default()
            },
            ..Default::default()
        };
        let hits = names(&ix, &apply(&ix, &fsize, None));
        assert!(hits.contains(&"Hill Giant".to_string())); // huge, 40 ft walk
        assert!(!hits.contains(&"Young White Dragon".to_string())); // large, not huge
    }
}
