//! `WikiIndex::build`: one pass over corpus + library producing rows
//! with precomputed haystacks, facet bags, and the link graph, plus
//! the reverse (backlink) map. Rebuilt whenever the effective corpus
//! changes (campaign open/close) — ~1.5k rows, instant.

use std::collections::HashMap;

use super::{
    entry::{WikiEntry, WikiId, WikiKind, WikiRef, attunement_required},
    facets::{
        ClassFacets, FacetBag, FeatFacets, FeatureFacets, ItemFacets, MagicItemFacets, RaceFacets,
        SpellFacets, casting_bucket, duration_bucket, range_bucket,
    },
};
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
}

pub struct WikiIndex<'a> {
    rows: Vec<WikiRow<'a>>,
    by_ref: HashMap<(WikiKind, String), usize>,
    backlinks: HashMap<WikiRef, Vec<u32>>,
}

impl<'a> WikiIndex<'a> {
    #[must_use]
    pub fn build(corpus: &'a Corpus, library: &'a Library) -> Self {
        let mut rows: Vec<WikiRow<'a>> = Vec::new();

        macro_rules! push {
            ($entry:expr, $kind:expr, $index:expr, $layer:expr, $facets:expr, $links:expr) => {{
                let entry = $entry;
                let summary = entry.summary();
                let detail = entry.detail();
                let hay = format!(
                    "{} {} {} {}",
                    entry.name(),
                    $index.replace('-', " "),
                    summary,
                    detail.join(" ")
                )
                .to_ascii_lowercase();
                rows.push(WikiRow {
                    id: WikiId {
                        kind: $kind,
                        index: $index.to_string(),
                        layer: $layer,
                    },
                    entry,
                    hay,
                    facets: $facets,
                    links_out: $links,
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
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
                cost_gp: e.cost.as_ref().map(|c| c.quantity),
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
                FacetBag::default(),
                links
            );
        }
        for b in &corpus.backgrounds {
            push!(
                WikiEntry::Background(b),
                WikiKind::Background,
                b.index,
                super::SourceLayer::Srd,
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
                super::SourceLayer::Srd,
                FacetBag::default(),
                links
            );
        }
        for c in &corpus.conditions {
            push!(
                WikiEntry::Condition(c),
                WikiKind::Condition,
                c.index,
                super::SourceLayer::Srd,
                FacetBag::default(),
                Vec::new()
            );
        }
        for s in &corpus.skills {
            push!(
                WikiEntry::Skill(s),
                WikiKind::Skill,
                s.index,
                super::SourceLayer::Srd,
                FacetBag::default(),
                Vec::new()
            );
        }
        for r in &corpus.rule_sections {
            push!(
                WikiEntry::RuleSection(r),
                WikiKind::RuleSection,
                r.index,
                super::SourceLayer::Srd,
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

        Self {
            rows,
            by_ref,
            backlinks,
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
}

fn lower(s: &str) -> String {
    s.to_ascii_lowercase()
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
        let ix = WikiIndex::build(&c, &l);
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
    fn spell_links_land_on_classes_and_conditions() {
        let (c, l) = fixture();
        let ix = WikiIndex::build(&c, &l);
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
        let ix = WikiIndex::build(&c, &l);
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
        let ix = WikiIndex::build(&c, &l);
        let id = ix.find(WikiKind::Spell, "custom:Probe Bolt");
        assert!(id.is_some());
        assert_eq!(
            ix.row(id.unwrap()).id.layer,
            super::super::entry::SourceLayer::Custom
        );
    }
}
