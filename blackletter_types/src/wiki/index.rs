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

impl<'a> WikiIndex<'a> {
    #[must_use]
    pub fn build(
        corpus: &'a Corpus,
        library: &'a Library,
        campaign: Option<&'a CampaignIndex>,
    ) -> Self {
        let mut rows: Vec<WikiRow<'a>> = Vec::new();

        macro_rules! push {
            ($entry:expr, $kind:expr, $index:expr, $layer:expr, $facets:expr, $links:expr) => {{
                let entry = $entry;
                let idx = $index.to_string();
                let summary = entry.summary();
                let detail = entry.detail();
                let hay = format!(
                    "{} {} {} {}",
                    entry.name(),
                    idx.replace('-', " "),
                    summary,
                    detail.join(" ")
                )
                .to_ascii_lowercase();
                rows.push(WikiRow {
                    id: WikiId {
                        kind: $kind,
                        index: idx.clone(),
                        layer: $layer,
                    },
                    entry,
                    hay,
                    facets: $facets,
                    links_out: $links,
                    house_ruled: corpus.house_rules.contains_key(&idx),
                    visibility: corpus.visibility.get(&idx).copied().unwrap_or_default(),
                });
            }};
        }

        // Condition names drive the prose backlink scan (which spells /
        // features mention "blinded", "frightened", ...).
        let condition_names: Vec<(String, String)> = corpus
            .conditions
            .iter()
            .map(|c| (c.index.clone(), c.name.to_ascii_lowercase()))
            .collect();
        let scan_conditions = |text: &str| -> Vec<WikiRef> {
            condition_names
                .iter()
                .filter(|(_, name)| text.contains(name.as_str()))
                .map(|(idx, _)| (WikiKind::Condition, idx.clone()))
                .collect()
        };

        // SRD rows are the base corpus; anything a merged pack added or
        // replaced is Pack — the text on screen is the pack's.
        let layer_of = |index: &str| {
            if corpus.from_pack(index) {
                super::SourceLayer::Pack
            } else {
                super::SourceLayer::Srd
            }
        };

        for s in &corpus.spells {
            let f = SpellFacets {
                level: s.level.max(0) as u8,
                school: s.school.index.to_ascii_lowercase(),
                classes: s.classes.iter().map(|c| c.index.clone()).collect(),
                subclasses: s.subclasses.iter().map(|c| c.index.clone()).collect(),
                concentration: s.concentration,
                ritual: s.ritual,
                casting: casting_bucket(&s.casting_time),
                components: s
                    .components
                    .iter()
                    .map(|c| c.to_ascii_lowercase())
                    .collect(),
                material: s.material.is_some()
                    || s.components.iter().any(|c| c.eq_ignore_ascii_case("m")),
                damage_types: s
                    .damage
                    .as_ref()
                    .and_then(|d| d.damage_type.as_ref())
                    .map(|d| vec![d.index.clone()])
                    .unwrap_or_default(),
                saves: s
                    .dc
                    .as_ref()
                    .map(|d| vec![d.dc_type.index.clone()])
                    .unwrap_or_default(),
                has_attack: s.attack_type.is_some(),
                has_save: s.dc.is_some(),
                aoe: s.area_of_effect.as_ref().map(|a| a.type_field.clone()),
                range: range_bucket(&s.range),
                duration: duration_bucket(&s.duration, s.concentration),
                heals: s.heal_at_slot_level.is_some(),
            };
            let mut links: Vec<WikiRef> = s
                .classes
                .iter()
                .map(|c| (WikiKind::Class, c.index.clone()))
                .chain(
                    s.subclasses
                        .iter()
                        .map(|c| (WikiKind::Subclass, c.index.clone())),
                )
                .collect();
            links.extend(scan_conditions(&s.desc.join(" ").to_ascii_lowercase()));
            push!(
                WikiEntry::Spell(s),
                WikiKind::Spell,
                s.index,
                layer_of(&s.index),
                FacetBag {
                    spell: Some(f),
                    ..Default::default()
                },
                links
            );
        }
        for f in &corpus.feats {
            let ff = FeatFacets {
                prereqs: f
                    .prerequisites
                    .iter()
                    .map(|p| (p.ability_score.index.clone(), p.minimum_score))
                    .collect(),
            };
            push!(
                WikiEntry::Feat(f),
                WikiKind::Feat,
                f.index,
                layer_of(&f.index),
                FacetBag {
                    feat: Some(ff),
                    ..Default::default()
                },
                Vec::new()
            );
        }
        for f in &corpus.features {
            let ff = FeatureFacets {
                class: f.class.as_ref().map(|c| c.index.clone()),
                subclass: f.subclass.as_ref().map(|c| c.index.clone()),
                level: f.level.max(0) as u8,
                parent: f.parent.as_ref().map(|c| c.index.clone()),
                has_prereqs: !f.prerequisites.is_empty(),
            };
            let mut links: Vec<WikiRef> = Vec::new();
            if let Some(c) = &f.class {
                links.push((WikiKind::Class, c.index.clone()));
            }
            if let Some(c) = &f.subclass {
                links.push((WikiKind::Subclass, c.index.clone()));
            }
            if let Some(p) = &f.parent {
                links.push((WikiKind::Feature, p.index.clone()));
            }
            for c in &f.features {
                links.push((WikiKind::Feature, c.index.clone()));
            }
            links.extend(scan_conditions(&f.desc.join(" ").to_ascii_lowercase()));
            push!(
                WikiEntry::Feature(f),
                WikiKind::Feature,
                f.index,
                layer_of(&f.index),
                FacetBag {
                    feature: Some(ff),
                    ..Default::default()
                },
                links
            );
        }
        for e in &corpus.items {
            let f = ItemFacets {
                category: e.equipment_category.index.clone(),
                weapon_category: e.weapon_category.as_deref().map(lower),
                weapon_range: e.weapon_range.as_deref().map(lower),
                armor_category: e.armor_category.as_deref().map(lower),
                properties: e.properties.iter().map(|p| p.index.clone()).collect(),
                cost_cp: e.cost.as_ref().and_then(|c| c.to_cp()),
                weight_lb: e.weight,
                ac: e.armor_class.as_ref().map(|a| i64::from(a.base)),
                damage_type: e
                    .damage
                    .as_ref()
                    .and_then(|d| d.damage_type.as_ref())
                    .map(|d| d.index.clone()),
            };
            push!(
                WikiEntry::Item(e),
                WikiKind::Item,
                e.index,
                layer_of(&e.index),
                FacetBag {
                    item: Some(f),
                    ..Default::default()
                },
                Vec::new()
            );
        }
        for m in &corpus.magic_items {
            let f = MagicItemFacets {
                rarity: m.rarity.name.to_ascii_lowercase(),
                category: m.equipment_category.index.clone(),
                attunement: attunement_required(m),
            };
            let links = m
                .variants
                .iter()
                .map(|v| (WikiKind::MagicItem, v.index.clone()))
                .collect();
            push!(
                WikiEntry::MagicItem(m),
                WikiKind::MagicItem,
                m.index,
                layer_of(&m.index),
                FacetBag {
                    magic_item: Some(f),
                    ..Default::default()
                },
                links
            );
        }
        for r in &corpus.races {
            let f = RaceFacets {
                size: r.size.to_ascii_lowercase(),
                speed: r.speed,
                ability_bonuses: r
                    .ability_bonuses
                    .iter()
                    .map(|b| b.ability_score.index.clone())
                    .collect(),
            };
            let links: Vec<WikiRef> = r
                .traits
                .iter()
                .map(|t| (WikiKind::Trait, t.index.clone()))
                .chain(
                    r.subraces
                        .iter()
                        .map(|s| (WikiKind::Subrace, s.index.clone())),
                )
                .collect();
            push!(
                WikiEntry::Race(r),
                WikiKind::Race,
                r.index,
                layer_of(&r.index),
                FacetBag {
                    race: Some(f),
                    ..Default::default()
                },
                links
            );
        }
        for s in &corpus.subraces {
            let links = vec![(WikiKind::Race, s.race.index.clone())];
            push!(
                WikiEntry::Subrace(s),
                WikiKind::Subrace,
                s.index,
                layer_of(&s.index),
                FacetBag::default(),
                links
            );
        }
        for c in &corpus.classes {
            let f = ClassFacets {
                hit_die: i64::from(c.hit_die),
                saves: c.saving_throws.iter().map(|s| s.index.clone()).collect(),
                caster: c.spellcasting.is_some(),
            };
            let links = c
                .subclasses
                .iter()
                .map(|s| (WikiKind::Subclass, s.index.clone()))
                .collect();
            push!(
                WikiEntry::Class(c),
                WikiKind::Class,
                c.index,
                layer_of(&c.index),
                FacetBag {
                    class: Some(f),
                    ..Default::default()
                },
                links
            );
        }
        for s in &corpus.subclasses {
            let links = vec![(WikiKind::Class, s.class.index.clone())];
            push!(
                WikiEntry::Subclass(s),
                WikiKind::Subclass,
                s.index,
                layer_of(&s.index),
                FacetBag::default(),
                links
            );
        }
        for b in &corpus.backgrounds {
            push!(
                WikiEntry::Background(b),
                WikiKind::Background,
                b.index,
                layer_of(&b.index),
                FacetBag::default(),
                Vec::new()
            );
        }
        for t in &corpus.traits {
            let links: Vec<WikiRef> = t
                .races
                .iter()
                .map(|r| (WikiKind::Race, r.index.clone()))
                .chain(
                    t.subraces
                        .iter()
                        .map(|s| (WikiKind::Subrace, s.index.clone())),
                )
                .collect();
            push!(
                WikiEntry::Trait(t),
                WikiKind::Trait,
                t.index,
                layer_of(&t.index),
                FacetBag::default(),
                links
            );
        }
        for c in &corpus.conditions {
            push!(
                WikiEntry::Condition(c),
                WikiKind::Condition,
                c.index,
                layer_of(&c.index),
                FacetBag::default(),
                Vec::new()
            );
        }
        // Monster rows are corpus content the moment the SRD (or a
        // pack) carries them, so they ride the same layer logic as
        // items: the kind is shared with campaign `#monster` notes and
        // the layer says which one this row came from.
        for m in &corpus.monsters {
            push!(
                WikiEntry::Monster(m),
                WikiKind::Monster,
                m.index,
                layer_of(&m.index),
                FacetBag {
                    monster: Some(MonsterFacets {
                        cr: m.challenge_rating,
                        r#type: m.r#type.to_ascii_lowercase(),
                        subtype: m.subtype.to_ascii_lowercase(),
                        size: m.size.to_ascii_lowercase(),
                        walk_speed: m.speed.get("walk").and_then(|s| s.as_ft()),
                    }),
                    ..Default::default()
                },
                Vec::new()
            );
        }
        for s in &corpus.skills {
            push!(
                WikiEntry::Skill(s),
                WikiKind::Skill,
                s.index,
                layer_of(&s.index),
                FacetBag::default(),
                Vec::new()
            );
        }
        for r in &corpus.rule_sections {
            push!(
                WikiEntry::RuleSection(r),
                WikiKind::RuleSection,
                r.index,
                layer_of(&r.index),
                FacetBag::default(),
                Vec::new()
            );
        }

        // Library (custom) rows ride the same tables, `custom:`-prefixed,
        // exactly like the picker's contract.
        for (name, s) in &library.spells {
            let f = SpellFacets {
                level: s.level.max(0) as u8,
                school: format!("{:?}", s.school).to_ascii_lowercase(),
                concentration: s.concentration,
                ritual: s.ritual,
                casting: casting_bucket(&s.cast_time),
                material: s.material.is_some(),
                range: range_bucket(&s.range),
                duration: duration_bucket(&s.duration, s.concentration),
                ..Default::default()
            };
            push!(
                WikiEntry::CustomSpell(s),
                WikiKind::Spell,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag {
                    spell: Some(f),
                    ..Default::default()
                },
                Vec::new()
            );
        }
        for (name, f) in &library.feats {
            push!(
                WikiEntry::CustomFeat(f),
                WikiKind::Feat,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, f) in &library.features {
            push!(
                WikiEntry::CustomFeature(f),
                WikiKind::Feature,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, i) in &library.items {
            push!(
                WikiEntry::CustomItem(i),
                WikiKind::Item,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, r) in &library.races {
            push!(
                WikiEntry::CustomRace(r),
                WikiKind::Race,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, b) in &library.backgrounds {
            push!(
                WikiEntry::CustomBackground(b),
                WikiKind::Background,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, t) in &library.traits {
            push!(
                WikiEntry::CustomTrait(t),
                WikiKind::Trait,
                Library::custom_index(name),
                super::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }

        // Campaign layer: one row per kind a note claims (a `#event
        // #lore` note is two rows — rail kinds are gates, dedup happens
        // per kind view). Notes with no kind tag get no row (v1).
        if let Some(ci) = campaign.filter(|ci| !ci.is_empty()) {
            // Folded SRD/library names, for wikilink backlinks: a link
            // resolves only when the name is unique — never guess.
            let mut srd_names: HashMap<String, Vec<(WikiKind, String)>> = HashMap::new();
            for r in &rows {
                srd_names
                    .entry(fold_name(r.entry.name()))
                    .or_default()
                    .push((r.id.kind, r.id.index.clone()));
            }
            for note in ci.notes() {
                if note.kinds.is_empty() {
                    continue;
                }
                // Haystack: title + aliases + tags + the body head
                // (bodies are file I/O, read once at build — vaults
                // are small).
                let body = ci.body(note).unwrap_or_default();
                let head: String = body.chars().take(400).collect();
                let mut hay = note.title.clone();
                for a in &note.aliases {
                    hay.push(' ');
                    hay.push_str(a);
                }
                for t in &note.tags {
                    hay.push(' ');
                    hay.push_str(t);
                }
                hay.push(' ');
                hay.push_str(&head);
                let hay = hay.to_ascii_lowercase();
                // Forward links: the note's wikilinks that name exactly
                // one SRD/library entry (anchors folded away).
                let mut links_out: Vec<WikiRef> = Vec::new();
                for (src, target) in ci.links() {
                    if src != &note.path {
                        continue;
                    }
                    let folded = fold_name(link_target_base(target));
                    if let Some([only]) = srd_names.get(&folded).map(Vec::as_slice) {
                        let edge = only.clone();
                        if !links_out.contains(&edge) {
                            links_out.push(edge);
                        }
                    }
                }
                for &ck in &note.kinds {
                    let kind = WikiKind::from_campaign_kind(ck);
                    rows.push(WikiRow {
                        id: WikiId {
                            kind,
                            index: note.path.clone(),
                            layer: super::SourceLayer::Campaign,
                        },
                        entry: WikiEntry::Campaign(note, kind),
                        hay: hay.clone(),
                        // Campaign rows carry no SRD facets — an empty
                        // bag, so facet filters never touch them.
                        facets: FacetBag::default(),
                        links_out: links_out.clone(),
                        house_ruled: corpus.house_rules.contains_key(&note.path),
                        // Campaign notes key the same visibility map
                        // (index = vault-relative note path).
                        visibility: corpus
                            .visibility
                            .get(&note.path)
                            .copied()
                            .unwrap_or_default(),
                    });
                }
            }
        }

        let mut by_ref = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            by_ref.insert((r.id.kind, r.id.index.clone()), i);
        }
        // Prune unresolvable references (the SRD cross-references a few
        // indexes that have no row of their own); a GUI link click must
        // always land somewhere.
        for r in rows.iter_mut() {
            r.links_out
                .retain(|t| by_ref.contains_key(&(t.0, t.1.clone())));
        }
        let mut backlinks: HashMap<WikiRef, Vec<u32>> = HashMap::new();
        for (i, r) in rows.iter().enumerate() {
            for target in &r.links_out {
                backlinks.entry(target.clone()).or_default().push(i as u32);
            }
        }

        let lineage = lineage::compute(&rows);

        Self {
            rows,
            by_ref,
            backlinks,
            lineage,
        }
    }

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
    pub visibility: super::entry::Visibility,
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

/// Re-fetch the typed entry behind an id (the detail pane's path).
/// `custom:`-prefixed indexes route to the library, like the pickers.
#[must_use]
pub fn find_entry<'a>(
    corpus: &'a Corpus,
    library: &'a Library,
    kind: WikiKind,
    index: &str,
) -> Option<WikiEntry<'a>> {
    use crate::library::CUSTOM_PREFIX;
    if let Some(name) = index.strip_prefix(CUSTOM_PREFIX) {
        return match kind {
            WikiKind::Spell => library.spells.get(name).map(WikiEntry::CustomSpell),
            WikiKind::Feat => library.feats.get(name).map(WikiEntry::CustomFeat),
            WikiKind::Feature => library.features.get(name).map(WikiEntry::CustomFeature),
            WikiKind::Item => library.items.get(name).map(WikiEntry::CustomItem),
            WikiKind::Race => library.races.get(name).map(WikiEntry::CustomRace),
            WikiKind::Background => library
                .backgrounds
                .get(name)
                .map(WikiEntry::CustomBackground),
            WikiKind::Trait => library.traits.get(name).map(WikiEntry::CustomTrait),
            _ => None,
        };
    }
    match kind {
        WikiKind::Spell => corpus
            .spells
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Spell),
        WikiKind::Feat => corpus
            .feats
            .iter()
            .find(|f| f.index == index)
            .map(WikiEntry::Feat),
        WikiKind::Feature => corpus
            .features
            .iter()
            .find(|f| f.index == index)
            .map(WikiEntry::Feature),
        WikiKind::Item => corpus
            .items
            .iter()
            .find(|i| i.index == index)
            .map(WikiEntry::Item),
        WikiKind::MagicItem => corpus
            .magic_items
            .iter()
            .find(|m| m.index == index)
            .map(WikiEntry::MagicItem),
        WikiKind::Race => corpus
            .races
            .iter()
            .find(|r| r.index == index)
            .map(WikiEntry::Race),
        WikiKind::Subrace => corpus
            .subraces
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Subrace),
        WikiKind::Class => corpus
            .classes
            .iter()
            .find(|c| c.index == index)
            .map(WikiEntry::Class),
        WikiKind::Subclass => corpus
            .subclasses
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Subclass),
        WikiKind::Background => corpus
            .backgrounds
            .iter()
            .find(|b| b.index == index)
            .map(WikiEntry::Background),
        WikiKind::Trait => corpus
            .traits
            .iter()
            .find(|t| t.index == index)
            .map(WikiEntry::Trait),
        WikiKind::Condition => corpus
            .conditions
            .iter()
            .find(|c| c.index == index)
            .map(WikiEntry::Condition),
        WikiKind::Monster => corpus
            .monsters
            .iter()
            .find(|m| m.index == index)
            .map(WikiEntry::Monster),
        WikiKind::Skill => corpus
            .skills
            .iter()
            .find(|s| s.index == index)
            .map(WikiEntry::Skill),
        WikiKind::RuleSection => corpus
            .rule_sections
            .iter()
            .find(|r| r.index == index)
            .map(WikiEntry::RuleSection),
        // These live only in the campaign layer, which find_entry
        // (corpus + library) cannot reach: the GUI routes campaign
        // rows through CampaignIndex for the detail pane. Monster is
        // NOT in this group — a `#monster` note keeps that routing
        // (its note path matches no monster row), while SRD and pack
        // monster rows resolve above.
        WikiKind::Npc
        | WikiKind::Character
        | WikiKind::Location
        | WikiKind::Event
        | WikiKind::Group
        | WikiKind::Lore
        | WikiKind::Dungeon => None,
    }
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
}

#[cfg(all(test, feature = "campaign"))]
mod campaign_rows {
    use super::*;
    use crate::campaign::{CampaignIndex, fixture};
    use crate::wiki::{SourceLayer, WikiFilter, apply, lens::Lens};
    use std::path::Path;

    fn corpus_fixture() -> (Corpus, Library) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        (
            Corpus::load(&dir, crate::database::reference::Edition::Y2014)
                .expect("vendored corpus"),
            Library::default(),
        )
    }

    fn campaign_fixture(tag: &str) -> (Corpus, Library, CampaignIndex, std::path::PathBuf) {
        let (c, l) = corpus_fixture();
        let dir =
            std::env::temp_dir().join(format!("bl_wiki_campaign_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        fixture::create_fixture_vault(&dir).expect("fixture vault");
        (c, l, CampaignIndex::load(&dir), dir)
    }

    #[test]
    fn campaign_notes_join_as_one_row_per_claimed_kind() {
        let (c, l, ci, dir) = campaign_fixture("rows");
        let ix = WikiIndex::build(&c, &l, Some(&ci));
        let wash = ix
            .find(WikiKind::Character, "Endara/Wash.md")
            .expect("Wash character row");
        assert_eq!(ix.row(wash).id.layer, SourceLayer::Campaign);
        assert_eq!(ix.row(wash).entry.name(), "Wash");
        // Campaign rows carry no SRD facets — an empty bag, never a panic.
        assert_eq!(ix.row(wash).facets, FacetBag::default());
        // A note claiming two kinds yields two rows, same path.
        assert!(
            ix.find(WikiKind::Event, "Endara/Events/The Conjuring.md")
                .is_some()
        );
        assert!(
            ix.find(WikiKind::Lore, "Endara/Events/The Conjuring.md")
                .is_some()
        );
        // `#quote` is not a kind: the session note gets no row at all.
        assert!(
            ix.find(WikiKind::Character, "Endara/Session 17.md")
                .is_none()
        );
        // `kind:character` answers with the campaign rows.
        let f = WikiFilter {
            kinds: vec![WikiKind::Character],
            ..Default::default()
        };
        let names: Vec<String> = apply(&ix, &f, None)
            .iter()
            .map(|&i| ix.row(i).entry.name().to_string())
            .collect();
        assert!(names.contains(&"Wash".to_string()));
        assert!(names.contains(&"Aldric Underwood".to_string()));
        // The SRD side is untouched by the merge.
        assert_eq!(ix.kind_counts()[&WikiKind::Spell], 319);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn campaign_wikilinks_backlink_the_named_srd_row() {
        let (c, l, ci, dir) = campaign_fixture("backlinks");
        let ix = WikiIndex::build(&c, &l, Some(&ci));
        let wash = ix
            .find(WikiKind::Character, "Endara/Wash.md")
            .expect("Wash row");
        let fb = ix
            .find(WikiKind::Spell, "fire-bolt")
            .expect("Fire Bolt row");
        assert_eq!(ix.row(fb).entry.name(), "Fire Bolt");
        assert!(
            ix.row(wash)
                .links_out
                .contains(&(WikiKind::Spell, "fire-bolt".to_string()))
        );
        // The SRD spell row's backlinks include the campaign row.
        assert!(
            ix.backlinks(&(WikiKind::Spell, "fire-bolt".to_string()))
                .contains(&(wash as u32))
        );
        // Links naming no SRD entry ("Wand of smiles", "Old Endara",
        // "Aldric") resolve to nothing — and nothing dangles anywhere.
        for r in ix.rows() {
            for t in &r.links_out {
                assert!(
                    ix.find(t.0, &t.1).is_some(),
                    "dangling link {t:?} from {}",
                    r.entry.name()
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn campaign_haystack_covers_aliases_tags_and_body() {
        let (c, l, ci, dir) = campaign_fixture("hay");
        let ix = WikiIndex::build(&c, &l, Some(&ci));
        // Alias from frontmatter props.
        let f = WikiFilter {
            text: vec!["carden".into()],
            ..Default::default()
        };
        let hits = apply(&ix, &f, None);
        assert!(hits.iter().any(|&i| {
            let r = ix.row(i);
            r.entry.name() == "Aldric Underwood" && r.id.layer == SourceLayer::Campaign
        }));
        // Body text (first 400 chars, read at build).
        let f = WikiFilter {
            text: vec!["sorcerer".into()],
            ..Default::default()
        };
        let hits = apply(&ix, &f, None);
        assert!(hits.iter().any(|&i| {
            let r = ix.row(i);
            r.entry.name() == "Aldric Underwood" && r.id.layer == SourceLayer::Campaign
        }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn campaign_rows_are_never_lens_matched() {
        let (c, l, ci, dir) = campaign_fixture("lens");
        let ix = WikiIndex::build(&c, &l, Some(&ci));
        let wash = ix.row(ix.find(WikiKind::Character, "Endara/Wash.md").unwrap());
        let sheet = crate::sheet::Character::default();
        assert!(
            !apply(
                &ix,
                &WikiFilter {
                    kinds: vec![WikiKind::Character],
                    lens: Some(Lens::Owned),
                    ..Default::default()
                },
                Some(super::super::lens::SheetContext {
                    c: &sheet,
                    lens: super::super::lens::SheetLens::default(),
                }),
            )
            .iter()
            .any(|&i| ix.row(i).id.layer == SourceLayer::Campaign)
        );
        assert!(!super::super::lens::lens_matches(
            &wash.id,
            wash.entry.name(),
            &wash.facets,
            Lens::Eligible,
            &super::super::lens::SheetContext {
                c: &sheet,
                lens: super::super::lens::SheetLens::default(),
            },
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::reference::Edition;
    use std::path::Path;

    fn fixture() -> (Corpus, Library) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        (
            Corpus::load(&dir, Edition::Y2014).expect("vendored corpus loads"),
            Library::default(),
        )
    }

    #[test]
    fn index_covers_every_kind() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let counts = ix.kind_counts();
        assert_eq!(counts[&WikiKind::Spell], 319);
        assert_eq!(counts[&WikiKind::MagicItem], 362);
        assert_eq!(counts[&WikiKind::Skill], 18);
        assert_eq!(counts[&WikiKind::RuleSection], 33);
        assert_eq!(counts[&WikiKind::Condition], 15);
        assert_eq!(counts[&WikiKind::Feature], 407);
        assert!(ix.find(WikiKind::Spell, "fireball").is_some());
        assert!(ix.find(WikiKind::MagicItem, "adamantine-armor").is_some());
    }

    #[test]
    fn subclass_feature_lineage_walks_class_and_kit() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        // Draconic Resilience: Class > Sorcerer > Draconic kit
        // (segments outermost-first, the breadcrumb's reading order).
        let i = ix.find(WikiKind::Feature, "draconic-resilience").unwrap();
        let segs = ix.lineage(i);
        assert_eq!(segs.len(), 2, "class tier + kit tier: {segs:?}");
        assert_eq!(segs[0].label, "Sorcerer");
        assert_eq!(segs[0].entry.as_ref().unwrap().0, WikiKind::Class);
        assert_eq!(segs[1].label, "Draconic");
        assert_eq!(segs[1].entry.as_ref().unwrap().1, "draconic");
        // The kit tier lists the whole Draconic kit in level order:
        // Dragon Ancestor (1), Draconic Resilience (1), Elemental
        // Affinity (6), Dragon Wings (14), Draconic Presence (18).
        let kit = &segs[1].siblings;
        let names: Vec<&str> = kit
            .iter()
            .map(|r| ix.row(ix.find(r.0, &r.1).unwrap()).entry.name())
            .collect();
        assert_eq!(
            names,
            vec![
                "Draconic Resilience",
                "Dragon Ancestor",
                "Elemental Affinity",
                "Dragon Wings",
                "Draconic Presence"
            ]
        );
    }

    #[test]
    fn nested_feature_lineages_under_its_parent() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        // Dragon Ancestor (red - fire) nests under the Dragon Ancestor
        // feature, which nests under the Draconic kit, under Sorcerer.
        let i = ix
            .find(WikiKind::Feature, "dragon-ancestor-red---fire-damage")
            .unwrap();
        let segs = ix.lineage(i);
        assert_eq!(segs.len(), 3, "{segs:?}");
        assert_eq!(segs[0].label, "Sorcerer");
        assert_eq!(segs[1].label, "Draconic");
        assert_eq!(segs[2].label, "Dragon Ancestor");
        assert_eq!(segs[2].entry.as_ref().unwrap().1, "dragon-ancestor");
        // The parent tier's siblings are the color variants themselves.
        assert!(segs[2].siblings.len() >= 10);
    }

    #[test]
    fn base_class_feature_gets_a_level_bucket() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        // Wizard level 1: Spellcasting + Arcane Recovery share a Lv 1
        // bucket under Class > Wizard.
        let i = ix.find(WikiKind::Feature, "arcane-recovery").unwrap();
        let segs = ix.lineage(i);
        assert_eq!(segs.len(), 2, "{segs:?}");
        assert_eq!(segs[0].label, "Wizard");
        assert_eq!(segs[1].label, "Lv 1");
        assert!(segs[1].entry.is_none(), "a level bucket is not a row");
        let names: Vec<&str> = segs[1]
            .siblings
            .iter()
            .map(|r| ix.row(ix.find(r.0, &r.1).unwrap()).entry.name())
            .collect();
        assert_eq!(names, vec!["Arcane Recovery", "Spellcasting: Wizard"]);
        // A singleton level (Spell Mastery at 18) gets no bucket —
        // a one-item tier is noise.
        let sm = ix.find(WikiKind::Feature, "spell-mastery").unwrap();
        let segs = ix.lineage(sm);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].label, "Wizard");
    }

    #[test]
    fn spell_and_subclass_lineage_tiers() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        // Fireball: Evocation > Lv 3.
        let i = ix.find(WikiKind::Spell, "fireball").unwrap();
        let segs = ix.lineage(i);
        assert_eq!(segs.len(), 2, "{segs:?}");
        assert_eq!(segs[0].label, "Evocation");
        assert_eq!(segs[1].label, "Lv 3");
        // The Lv-3 tier stays inside the school: every sibling is an
        // evocation spell at level 3.
        for r in &segs[1].siblings {
            let row = ix.row(ix.find(r.0, &r.1).unwrap());
            assert_eq!(row.facets.spell.as_ref().unwrap().school, "evocation");
            assert_eq!(row.facets.spell.as_ref().unwrap().level, 3);
        }
        assert!(
            segs[1]
                .siblings
                .contains(&(WikiKind::Spell, "fireball".to_string()))
        );
        // Subclass: Draconic's tier is Sorcerer. The SRD carries only
        // one sorcerer subclass, so the tier still names the class but
        // its chevron list holds just the one sibling.
        let sc = ix.find(WikiKind::Subclass, "draconic").unwrap();
        let segs = ix.lineage(sc);
        assert_eq!(segs.len(), 1, "{segs:?}");
        assert_eq!(segs[0].label, "Sorcerer");
        assert_eq!(segs[0].entry.as_ref().unwrap().1, "sorcerer");
        assert_eq!(
            segs[0].siblings,
            vec![(WikiKind::Subclass, "draconic".to_string())]
        );
    }

    #[test]
    fn owned_rows_carry_lineage() {
        let (c, l) = fixture();
        let owned = WikiIndex::build(&c, &l, None).into_owned();
        let i = owned
            .find(WikiKind::Feature, "draconic-resilience")
            .unwrap();
        let segs = &owned.row(i).lineage;
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].label, "Sorcerer");
        assert_eq!(segs[1].label, "Draconic");
    }

    /// Monster rows are wiki entries the moment the corpus carries
    /// them, so a companion on the sheet can point at its block.
    #[test]
    fn monster_rows_are_wiki_entries() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let ri = ix
            .find(WikiKind::Monster, "zombie")
            .expect("zombie indexed");
        let row = ix.row(ri);
        assert_eq!(row.entry.name(), "Zombie");
        // Pins read off the SRD row, not from memory: a Dex-based block
        // prints bare, the passive is the row's own printed value, and
        // CR 0.25 prints as the book's 1/4.
        let detail = row.entry.detail().join("\n");
        for pin in [
            "Medium undead \u{b7} neutral evil",
            "AC 8 \u{b7} 22 hp (3d8+9)",
            "Speed 20 ft.",
            "Immune poison",
            "Condition immune Poisoned",
            "darkvision 60 ft.",
            "passive Perception 8",
            "Challenge 1/4 (50 XP)",
            "Undead Fortitude",
            "Slam",
        ] {
            assert!(detail.contains(pin), "missing {pin:?} in:\n{detail}");
        }
        assert_eq!(
            row.entry.summary(),
            "Medium undead \u{b7} AC 8 \u{b7} 22 hp \u{b7} CR 1/4"
        );
        assert!(matches!(
            find_entry(&c, &l, WikiKind::Monster, "zombie"),
            Some(WikiEntry::Monster(_))
        ));

        // A multi-mode flyer names its modes, and a Dex-based block
        // still prints bare: the SRD imp is AC 13, walk 20 / fly 40.
        let imp = ix.row(ix.find(WikiKind::Monster, "imp").expect("imp indexed"));
        let imp_detail = imp.entry.detail().join("\n");
        for pin in [
            "Tiny fiend (devil) · lawful evil",
            "AC 13 · 10 hp (3d4+3)",
            // BTreeMap order: the row's modes print sorted.
            "fly 40 ft., walk 20 ft.",
            "Immune fire, poison",
            "darkvision 120 ft.",
            "Languages Infernal, Common",
            "Challenge 1 (200 XP)",
        ] {
            assert!(
                imp_detail.contains(pin),
                "missing {pin:?} in:\n{imp_detail}"
            );
        }
    }

    #[test]
    fn spell_links_land_on_classes_and_conditions() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let fb = ix.row(ix.find(WikiKind::Spell, "fireball").unwrap());
        assert!(
            fb.links_out
                .contains(&(WikiKind::Class, "wizard".to_string()))
        );
        // Backlink: the wizard class page lists fireball among its spells.
        let back = ix.backlinks(&(WikiKind::Class, "wizard".to_string()));
        assert!(back.contains(&(ix.find(WikiKind::Spell, "fireball").unwrap() as u32)));
        // Condition prose scan: `light` mentions blinded/dazzled prose —
        // verify against the actual SRD text, not memory.
        let light = ix.row(ix.find(WikiKind::Spell, "light").unwrap());
        let light_text = light.entry.detail().join(" ").to_ascii_lowercase();
        if light_text.contains("blinded") {
            assert!(
                light
                    .links_out
                    .contains(&(WikiKind::Condition, "blinded".to_string()))
            );
        }
    }

    #[test]
    fn feature_and_race_links_resolve() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let f = ix.row(ix.find(WikiKind::Feature, "action-surge-1-use").unwrap());
        assert!(
            f.links_out
                .contains(&(WikiKind::Class, "fighter".to_string()))
        );
        let elf = ix.row(ix.find(WikiKind::Race, "elf").unwrap());
        assert!(elf.links_out.iter().any(|(k, _)| *k == WikiKind::Subrace));
        // Every link target resolves to a real row.
        for r in ix.rows() {
            for t in &r.links_out {
                assert!(
                    ix.find(t.0, &t.1).is_some(),
                    "dangling link {:?} from {}",
                    t,
                    r.entry.name()
                );
            }
        }
    }

    #[test]
    fn lenses_gate_on_the_open_character() {
        use super::super::filter::apply;
        // eligible:me on a 5th-level wizard: wizard-list spells through
        // 3rd slots in; cleric-only and 9th-level out. owned:me: only
        // what's actually in the spellbook.
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l, None);
        let mut wiz = crate::sheet::Character::default();
        wiz.classes.classes.push(crate::sheet::class::Class::new(
            crate::sheet::class::Level(5),
            "wizard",
        ));
        for n in 1..=3 {
            wiz.meters.meters.insert(
                format!("spell_slot_{n}"),
                crate::sheet::meter::Meter::new(
                    format!("spell_slot_{n}"),
                    4,
                    crate::sheet::meter::RestoreTime::default(),
                ),
            );
        }
        wiz.spells.spells.insert(
            "Acid Arrow".into(),
            crate::sheet::spells::Spell {
                name: "Acid Arrow".into(),
                level: 2,
                ..Default::default()
            },
        );
        let name_of = |i: usize| ix.row(i).entry.name().to_string();
        let mut f = super::super::filter::WikiFilter {
            kinds: vec![WikiKind::Spell],
            lens: Some(super::super::lens::Lens::Eligible),
            ..Default::default()
        };
        let hits: Vec<String> = apply(
            &ix,
            &f,
            Some(super::super::lens::SheetContext {
                c: &wiz,
                lens: super::super::lens::SheetLens::default(),
            }),
        )
        .iter()
        .map(|&i| name_of(i))
        .collect();
        assert!(
            hits.contains(&"Fireball".to_string()),
            "3rd-level wizard spell"
        );
        assert!(!hits.contains(&"Cure Wounds".to_string()), "cleric list");
        assert!(!hits.contains(&"Wish".to_string()), "9th level, no slots");
        f.lens = Some(super::super::lens::Lens::Owned);
        let hits: Vec<String> = apply(
            &ix,
            &f,
            Some(super::super::lens::SheetContext {
                c: &wiz,
                lens: super::super::lens::SheetLens::default(),
            }),
        )
        .iter()
        .map(|&i| name_of(i))
        .collect();
        assert_eq!(hits, vec!["Acid Arrow".to_string()]);
        // A lens with no character in hand matches nothing (the caller
        // explains why; the filter never guesses).
        assert!(apply(&ix, &f, None).is_empty());
    }

    #[test]
    fn pack_rows_are_tagged_pack() {
        // A merged pack row must not wear the SRD badge; the SRD rows
        // around it must not wear the pack badge.
        let (mut c, l) = fixture();
        let dir = std::env::temp_dir().join(format!("bl_wiki_tag_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("5e-SRD-Magic-Items.json"),
            r#"[{"index":"adamantine-armor","name":"Campaign Adamantine","equipment_category":{"index":"armor","name":"Armor","url":""},"rarity":{"name":"Rare"},"variants":[],"variant":false,"desc":["probe"],"image":"","url":""}]"#,
        )
        .unwrap();
        c.merge_dir(&dir).expect("pack merges");
        let ix = WikiIndex::build(&c, &l, None);
        let pack = ix
            .find(WikiKind::MagicItem, "adamantine-armor")
            .expect("row");
        assert_eq!(
            ix.row(pack).id.layer,
            super::super::entry::SourceLayer::Pack
        );
        let srd = ix.find(WikiKind::Spell, "acid-arrow").expect("srd row");
        assert_eq!(ix.row(srd).id.layer, super::super::entry::SourceLayer::Srd);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn visibility_tags_stamp_rows_and_gate_the_filter() {
        use super::super::filter::apply;
        // VTT plan Phase 0: a pack sidecar marks a row DM-only; the
        // Player Window stance (visibility:public) must not see it,
        // while the default (DM cockpit) sees everything.
        let (mut c, l) = fixture();
        let dir = std::env::temp_dir().join(format!("bl_wiki_vis_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("visibility.json"),
            r#"[{"index":"acid-arrow","visibility":"dm-only"}]"#,
        )
        .unwrap();
        c.merge_dir(&dir).expect("sidecar merges");
        let ix = WikiIndex::build(&c, &l, None);
        let row = ix.find(WikiKind::Spell, "acid-arrow").expect("row");
        assert_eq!(
            ix.row(row).visibility,
            super::super::entry::Visibility::DmOnly
        );
        let other = ix.find(WikiKind::Spell, "fireball").expect("other row");
        assert_eq!(
            ix.row(other).visibility,
            super::super::entry::Visibility::Public
        );

        // The DSL key drives the gate.
        let f = super::super::dsl::parse_dsl("kind:spell visibility:public").unwrap();
        let hits: Vec<String> = apply(&ix, &f, None)
            .iter()
            .map(|&i| ix.row(i).entry.name().to_string())
            .collect();
        assert!(!hits.contains(&"Acid Arrow".to_string()), "DM-only hidden");
        assert!(hits.contains(&"Fireball".to_string()), "public visible");

        // Default filter (no max_visibility) = DM cockpit: sees all.
        let f_all = super::super::dsl::parse_dsl("kind:spell").unwrap();
        let hits_all: Vec<String> = apply(&ix, &f_all, None)
            .iter()
            .map(|&i| ix.row(i).entry.name().to_string())
            .collect();
        assert!(hits_all.contains(&"Acid Arrow".to_string()));

        // Print round-trip for the new key.
        assert!(super::super::dsl::print_filter(&f).contains("visibility:public"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn library_rows_join_with_custom_prefix() {
        let (c, mut l) = fixture();
        l.spells.insert(
            "Probe Bolt".into(),
            crate::sheet::spells::Spell {
                name: "Probe Bolt".into(),
                level: 2,
                ..Default::default()
            },
        );
        let ix = WikiIndex::build(&c, &l, None);
        let id = ix.find(WikiKind::Spell, "custom:Probe Bolt");
        assert!(id.is_some());
        assert_eq!(
            ix.row(id.unwrap()).id.layer,
            super::super::entry::SourceLayer::Custom
        );
    }

    #[test]
    #[ignore]
    fn bench_build_and_query() {
        use super::super::filter::apply_owned;
        use super::super::{OwnedIndex, WikiFilter};
        use std::time::Instant;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let corpus =
            crate::database::corpus::Corpus::load(&dir, crate::database::reference::Edition::Y2014)
                .unwrap();
        let lib = crate::library::Library::default();
        let t = Instant::now();
        let ix = WikiIndex::build(&corpus, &lib, None);
        let n = ix.rows().len();
        eprintln!("build: {:?} for {n} rows", t.elapsed());
        let owned: OwnedIndex = ix.into_owned();
        let f = WikiFilter::default();
        let t = Instant::now();
        for _ in 0..50 {
            let hits = apply_owned(&owned, &f, None);
            std::hint::black_box(hits.len());
        }
        eprintln!("apply default x50: {:?}", t.elapsed());
        let mut f2 = WikiFilter::default();
        f2.text = vec!["fire".into(), "ba".into()];
        let t = Instant::now();
        for _ in 0..50 {
            let hits = apply_owned(&owned, &f2, None);
            std::hint::black_box(hits.len());
        }
        eprintln!("apply text x50: {:?}", t.elapsed());
    }
}
