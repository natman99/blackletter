//! The index build pass (root: `wiki/index.rs`).

use super::*;

impl<'a> WikiIndex<'a> {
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
                crate::wiki::SourceLayer::Pack
            } else {
                crate::wiki::SourceLayer::Srd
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
                crate::wiki::SourceLayer::Custom,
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
                crate::wiki::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, f) in &library.features {
            push!(
                WikiEntry::CustomFeature(f),
                WikiKind::Feature,
                Library::custom_index(name),
                crate::wiki::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, i) in &library.items {
            push!(
                WikiEntry::CustomItem(i),
                WikiKind::Item,
                Library::custom_index(name),
                crate::wiki::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, r) in &library.races {
            push!(
                WikiEntry::CustomRace(r),
                WikiKind::Race,
                Library::custom_index(name),
                crate::wiki::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, b) in &library.backgrounds {
            push!(
                WikiEntry::CustomBackground(b),
                WikiKind::Background,
                Library::custom_index(name),
                crate::wiki::SourceLayer::Custom,
                FacetBag::default(),
                Vec::new()
            );
        }
        for (name, t) in &library.traits {
            push!(
                WikiEntry::CustomTrait(t),
                WikiKind::Trait,
                Library::custom_index(name),
                crate::wiki::SourceLayer::Custom,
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
                            layer: crate::wiki::SourceLayer::Campaign,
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
}
