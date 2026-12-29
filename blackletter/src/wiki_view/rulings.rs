//! The rulings slice of `WikiView` (see `wiki_view.rs` for the
//! module root). `use super::*` keeps the root's imports, actions,
//! and constants in scope; methods ride `pub(super)`.

use super::*;

impl WikiView {
    /// `r` on a selected campaign-note row (campaign plan D1): open the
    /// ruling form. The note is the citation; the ruling lands in the
    /// open campaign's `house-rules.json` — never in the vault (Shale
    /// owns vault writes; blackletter's write-back target is the
    /// campaign folder).
    pub(super) fn on_wiki_rule(
        &mut self,
        _: &WikiRule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.ruling.is_some() {
            return;
        }
        let Some(&row_i) = self.hits.get(self.sel) else {
            return;
        };
        let row = self.index.row(row_i);
        if row.id.layer != SourceLayer::Campaign {
            self.status = Some("r rules from a campaign note — pick a campaign row first".into());
            cx.notify();
            return;
        }
        let path = row.id.index.clone();
        let (pre_kind, pre_index) = self.solo_srd_target(&path);
        let wiki = cx.entity().downgrade();
        let form = cx.new(|cx| {
            Form::new(
                format!("Ruling from {path}"),
                &[
                    ("kind", pre_kind),
                    ("index", pre_index),
                    ("field", String::new()),
                    ("value", String::new()),
                    ("anchor", String::new()),
                ],
                move |outcome, window, cx| {
                    wiki.update(cx, |v, cx| v.on_ruling_form(outcome, &path, window, cx))
                        .ok();
                },
                cx,
            )
        });
        self.ruling = Some(form.clone());
        window.focus(&form.read(cx).focus_handle(cx), cx);
        self.status = Some("ruling: fill the rows, then ctrl-s to save".into());
        cx.notify();
    }

    /// Prefill for the ruling form: if the note's title or body links
    /// resolve to exactly ONE non-campaign wiki entry (folded exact
    /// name/index, the `open_by_name` passes minus the substring pass),
    /// that row's kind+index prefill the target. Ambiguity or nothing
    /// resolves to empty rows — the user types the target.
    pub(super) fn solo_srd_target(&self, note_path: &str) -> (String, String) {
        let fold = |s: &str| s.to_lowercase().replace(['-', '_'], " ");
        let mut names: Vec<String> = Vec::new();
        if let Some(ci) = &self.campaign {
            if let Some(note) = ci.notes().iter().find(|n| n.path == note_path) {
                names.push(note.title.clone());
            }
            names.extend(
                ci.links()
                    .iter()
                    .filter(|(source, _)| source == note_path)
                    .map(|(_, target)| {
                        target
                            .split('#')
                            .next()
                            .unwrap_or(target)
                            .trim()
                            .to_string()
                    }),
            );
        }
        let mut found: Vec<(WikiKind, String)> = Vec::new();
        for name in &names {
            let needle = fold(name.trim());
            if needle.is_empty() {
                continue;
            }
            if let Some(r) = self.index.rows().iter().find(|r| {
                r.id.layer != SourceLayer::Campaign
                    && (fold(&r.name) == needle || fold(&r.id.index) == needle)
            }) {
                let id = (r.id.kind, r.id.index.clone());
                if !found.contains(&id) {
                    found.push(id);
                }
            }
        }
        if found.len() == 1 {
            (found[0].0.label().to_string(), found[0].1.clone())
        } else {
            (String::new(), String::new())
        }
    }

    /// The form's answer: dismiss, refocus the wiki, and on save fold
    /// the ruling into the campaign's house-rules file.
    pub(super) fn on_ruling_form(
        &mut self,
        outcome: FormOutcome,
        note_path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ruling = None;
        window.focus(&self.focus_handle, cx);
        match outcome {
            FormOutcome::Saved(pairs) => self.save_ruling(&pairs, note_path, cx),
            FormOutcome::Cancelled => {
                self.status = Some("ruling form closed — nothing saved".into());
                cx.notify();
            }
        }
    }

    /// Validate the form pairs and merge one [`Override`] into
    /// `<campaign>/house-rules.json`: an existing entry for the same
    /// (kind, index, field) is REPLACED in place (re-ruling a field is
    /// the common edit, and `Overrides::apply` is last-wins anyway);
    /// otherwise the entry is appended. The file is re-serialized
    /// pretty through `Overrides::save`, so it stays hand-editable and
    /// validator-clean. A file that won't parse is refused, never
    /// clobbered.
    pub(super) fn save_ruling(
        &mut self,
        pairs: &[(String, String)],
        note_path: &str,
        cx: &mut Context<Self>,
    ) {
        let get = |label: &str| {
            pairs
                .iter()
                .find(|(l, _)| l == label)
                .map(|(_, v)| v.trim().to_owned())
                .unwrap_or_default()
        };
        let reject = |this: &mut Self, why: String, cx: &mut Context<Self>| {
            this.status = Some(format!("ruling not saved: {why}").into());
            cx.notify();
        };
        let (kind_raw, index) = (get("kind"), get("index"));
        let (field, value, anchor) = (get("field"), get("value"), get("anchor"));
        let Some(kind) = WikiKind::from_key(&kind_raw) else {
            reject(
                self,
                format!("{kind_raw:?} is not a wiki kind (spell, feat, item…)"),
                cx,
            );
            return;
        };
        if index.is_empty() || field.is_empty() || value.is_empty() {
            reject(
                self,
                "kind, index, field and value are all required".to_string(),
                cx,
            );
            return;
        }
        let Some(root) = self.campaign_root.clone() else {
            reject(
                self,
                "no campaign open — rulings save to the campaign's house-rules.json (ctrl-O)"
                    .to_string(),
                cx,
            );
            return;
        };
        let rule_field = match parse_rule_field(&field, &value) {
            Ok(f) => f,
            Err(e) => {
                reject(self, e, cx);
                return;
            }
        };
        let source = if anchor.is_empty() {
            note_path.to_string()
        } else {
            format!("{note_path}#{anchor}")
        };
        let path = crate::session::campaign_overrides_path(&root);
        let mut ov = match Overrides::load(&path) {
            Ok(ov) => ov,
            Err(e) => {
                reject(
                    self,
                    format!(
                        "{} won't parse ({e}) — fix or remove it first",
                        path.display()
                    ),
                    cx,
                );
                return;
            }
        };
        let entry = Override {
            kind,
            index: index.clone(),
            field: rule_field,
            source,
        };
        let (f_label, f_value, cited) = (
            entry.field.label().to_string(),
            entry.field.value_text(),
            entry.source.clone(),
        );
        let replaced = ov
            .entries
            .iter_mut()
            .find(|o| o.kind == kind && o.index == index && o.field.label() == entry.field.label())
            .is_some_and(|o| {
                *o = entry.clone();
                true
            });
        if !replaced {
            ov.entries.push(entry);
        }
        if let Err(e) = ov.save(&path) {
            reject(self, format!("writing {} failed: {e}", path.display()), cx);
            return;
        }
        self.status = Some(
            format!(
                "ruled {}:{index} {} = {} — cited {} (saved to {}; reopen the campaign to fold it in)",
                kind.label(),
                f_label,
                f_value,
                cited,
                path.display(),
            )
            .into(),
        );
        cx.notify();
    }

    pub(crate) fn selected_detail(&self, cx: &App) -> Option<Detail> {
        let &row_i = self.hits.get(self.sel)?;
        self.detail_for_row(row_i, cx)
    }

    /// The detail record for one index row (the selection, or a pinned
    /// entry in compare mode).
    pub(crate) fn detail_for_row(&self, row_i: usize, cx: &App) -> Option<Detail> {
        let row = self.index.row(row_i);
        let lib = self.library.read(cx);
        let entry = find_entry(&self.corpus, lib, row.id.kind, &row.id.index);
        let summary = entry
            .as_ref()
            .map_or_else(|| row.summary.clone(), |e| e.summary());
        // Spell header badges: the corpus dc_type index is a Score
        // ("dex"), and sheet custom spells carry SpellType::Saving.
        let (save, conc) = entry.as_ref().map_or((None, false), |e| match e {
            WikiEntry::Spell(s) => (
                s.dc.as_ref()
                    .and_then(|dc| dc.dc_type.index.parse::<Score>().ok())
                    .map(|sc| sc.to_string()),
                s.concentration,
            ),
            WikiEntry::CustomSpell(s) => (
                match s.spell_type {
                    SpellType::Saving { dc_type, .. } => Some(dc_type.to_string()),
                    _ => None,
                },
                s.concentration,
            ),
            _ => (None, false),
        });
        // Tabular stat ledger: compact key/value pairs from the row's
        // facet bag (display values from the entry where it resolves),
        // for the 4-column mono strip. Computed before `entry` moves.
        let mut stats = stat_strip(&row.facets, entry.as_ref());
        // Class casting: the grid shows the ability and the caster
        // kind ("Charisma (Half)"), derived from the level rows' slot
        // progression — the boolean facet alone is not display value.
        if row.id.kind == WikiKind::Class {
            let ability = match entry.as_ref() {
                Some(WikiEntry::Class(c)) => c
                    .spellcasting
                    .as_ref()
                    .and_then(|sc| sc.spellcasting_ability.as_ref())
                    .map(|a| a.name.clone()),
                _ => None,
            };
            if let Some(ability) = ability {
                // Highest slot level the class ever unlocks, and the
                // level it first appears at, classify the caster.
                let slots_of =
                    |sc: &blackletter_types::database::level::SpellcastingProgression| -> [i32; 9] {
                        [
                            sc.spell_slots_level_1.unwrap_or(0),
                            sc.spell_slots_level_2.unwrap_or(0),
                            sc.spell_slots_level_3.unwrap_or(0),
                            sc.spell_slots_level_4.unwrap_or(0),
                            sc.spell_slots_level_5.unwrap_or(0),
                            sc.spell_slots_level_6.unwrap_or(0),
                            sc.spell_slots_level_7.unwrap_or(0),
                            sc.spell_slots_level_8.unwrap_or(0),
                            sc.spell_slots_level_9.unwrap_or(0),
                        ]
                    };
                let top = self
                    .corpus
                    .levels
                    .iter()
                    .filter(|l| l.class.index == row.id.index && l.subclass.is_none())
                    .filter_map(|l| {
                        l.spellcasting.as_ref().and_then(|sc| {
                            let arr = slots_of(sc);
                            (1..=9).rev().find(|i| arr[*i - 1] > 0)
                        })
                    })
                    .max();
                let kind = match top {
                    Some(9) => "Full",
                    Some(6) | Some(7) | Some(8) => "Three-Quarters",
                    Some(5) => "Half",
                    Some(1..=4) => {
                        // Warlock pact magic: one slot column at a time.
                        let rows: Vec<_> = self
                            .corpus
                            .levels
                            .iter()
                            .filter(|l| l.class.index == row.id.index && l.subclass.is_none())
                            .filter_map(|l| l.spellcasting.as_ref())
                            .collect();
                        if rows
                            .iter()
                            .all(|sc| slots_of(sc).iter().filter(|&&n| n > 0).count() <= 1)
                        {
                            "Pact"
                        } else {
                            "Cantrip-only"
                        }
                    }
                    _ => "Cantrip-only",
                };
                if let Some(cell) = stats.iter_mut().find(|(k, _)| k == "Casting") {
                    cell.1 = format!("{ability} ({kind})");
                }
            } else if let Some(cell) = stats.iter_mut().find(|(k, _)| k == "Casting") {
                cell.1 = "None".into();
            }
        }
        // The material component belongs in the grid, not in a run-on
        // prose line.
        if let Some(WikiEntry::Spell(sp)) = entry.as_ref()
            && let Some(m) = &sp.material
        {
            stats.push(("Material".into(), m.clone()));
        }
        // The stat block is the single source of truth: drop the
        // engine's run-on "Casting: ... Range: ... Components: ..."
        // header line from the prose (it duplicates the grid).
        let mut paragraphs = entry.map_or_else(Vec::new, |e| e.detail());
        if matches!(row.id.kind, WikiKind::Spell)
            && paragraphs
                .first()
                .is_some_and(|l| l.starts_with("Casting: "))
        {
            paragraphs.remove(0);
        }
        // Prose through the markdown block tree: SRD/pack desc
        // paragraphs join as blank-line-separated markdown; campaign
        // bodies render through the same tree (their wikilink spans
        // keep the click path via campaign_body).
        // Campaign notes render through the same markdown tree: the
        // renderer flags [[wikilink]] runs, and the GUI routes those
        // through CampaignLink (the same click path as the span view).
        let blocks = if row.id.layer == SourceLayer::Campaign {
            self.campaign
                .as_ref()
                .and_then(|ci| {
                    ci.notes()
                        .iter()
                        .find(|n| n.path == row.id.index)
                        .and_then(|n| ci.body(n))
                })
                .map_or_else(Vec::new, |body| {
                    blackletter_types::wiki::markdown::render(&body)
                })
        } else {
            blackletter_types::wiki::markdown::render(&paragraphs.join("\n\n"))
        };
        let resolve = |refs: &[WikiRef]| -> Vec<(WikiKind, String, String)> {
            refs.iter()
                .filter_map(|t| {
                    self.index
                        .find(t.0, &t.1)
                        .map(|j| (t.0, t.1.clone(), self.index.row(j).name.clone()))
                })
                .collect()
        };
        let links = resolve(&row.links_out);
        // Backlinks split by layer: campaign rows become the citation
        // block on SRD/library rows (`mentioned in: <path>`, max 5),
        // everything else stays a 'linked from' chip.
        let mut back: Vec<(WikiKind, String, String)> = Vec::new();
        let mut citations: Vec<(WikiKind, String)> = Vec::new();
        for &j in self.index.backlinks(&(row.id.kind, row.id.index.clone())) {
            let r = self.index.row(j as usize);
            if r.id.layer == SourceLayer::Campaign && row.id.layer != SourceLayer::Campaign {
                if citations.len() < 5 {
                    citations.push((r.id.kind, r.id.index.clone()));
                }
            } else {
                back.push((r.id.kind, r.id.index.clone(), r.name.clone()));
            }
        }
        // Campaign rows: the note body, rendered from the vault through
        // the layer (file I/O, frontmatter-stripped, path-confined).
        let campaign_body = if row.id.layer == SourceLayer::Campaign {
            self.campaign
                .as_ref()
                .and_then(|ci| {
                    ci.notes()
                        .iter()
                        .find(|n| n.path == row.id.index)
                        .and_then(|n| ci.body(n))
                })
                .map(|body| split_body_spans(&body, |target| self.wikilink_resolvable(target)))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        // Class/subclass rows carry the 1-20 progression ledger. The
        // class page shows the base-class rows; a chosen subclass
        // overlays its own level rows (3/7/15/20) so the generic SRD
        // "Sacred Oath feature" placeholders swap for real names.
        let overlay = self.overlay.as_deref();
        let mut progression: Vec<ProgressRow> = match row.id.kind {
            WikiKind::Class | WikiKind::Subclass => {
                let base: Vec<&_> = self
                    .corpus
                    .levels
                    .iter()
                    .filter(|l| match row.id.kind {
                        WikiKind::Class => l.class.index == row.id.index && l.subclass.is_none(),
                        _ => l.subclass.as_ref().is_some_and(|s| s.index == row.id.index),
                    })
                    .collect();
                // Subclass overlay rows (class pages only): the chosen
                // subclass's own level rows, keyed by level.
                let sub_rows: std::collections::HashMap<i32, &_> = overlay
                    .filter(|_| row.id.kind == WikiKind::Class)
                    .map(|sc| {
                        self.corpus
                            .levels
                            .iter()
                            .filter(|l| {
                                l.class.index == row.id.index
                                    && l.subclass.as_ref().is_some_and(|s| s.index == sc)
                            })
                            .map(|l| (l.level, l))
                            .collect()
                    })
                    .unwrap_or_default();
                base.into_iter()
                    .map(|l| {
                        let mut slots = [0; 9];
                        if let Some(sc) = &l.spellcasting {
                            for (i, n) in [
                                sc.spell_slots_level_1,
                                sc.spell_slots_level_2,
                                sc.spell_slots_level_3,
                                sc.spell_slots_level_4,
                                sc.spell_slots_level_5,
                                sc.spell_slots_level_6,
                                sc.spell_slots_level_7,
                                sc.spell_slots_level_8,
                                sc.spell_slots_level_9,
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                slots[i] = n.unwrap_or(0);
                            }
                        }
                        // Overlay: the base row keeps its real
                        // features; only the generic SRD placeholder
                        // ("Sacred Oath feature") is dropped, replaced
                        // by the subclass row's actual features.
                        let sub = sub_rows.get(&l.level);
                        let mut feats: Vec<(&str, &str, bool)> = l
                            .features
                            .iter()
                            .filter(|f| !sub.is_some_and(|_| f.name.ends_with(" feature")))
                            .map(|f| (f.name.as_str(), f.index.as_str(), false))
                            .collect();
                        if let Some(sr) = sub {
                            feats.extend(
                                sr.features
                                    .iter()
                                    .map(|f| (f.name.as_str(), f.index.as_str(), true)),
                            );
                        }
                        let features = feats
                            .into_iter()
                            .map(|(name, index, from_sub)| {
                                let target = self
                                    .index
                                    .find(WikiKind::Feature, index)
                                    .map(|_| (WikiKind::Feature, index.to_string()));
                                (name.to_string(), target, from_sub)
                            })
                            .collect();
                        ProgressRow {
                            level: l.level,
                            prof: l.prof_bonus,
                            slots,
                            features,
                        }
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
        progression.sort_by_key(|p| p.level);
        // Warlock-style pact magic: every level fills exactly one
        // slot column, and which column moves up the ladder (1st at
        // L1, 2nd at L2..4, ...). The ledger then labels the columns
        // "Slots" and marks the active slot level per row.
        let pact = {
            let casting: Vec<&ProgressRow> = progression
                .iter()
                .filter(|r| r.slots.iter().any(|&n| n > 0))
                .collect();
            !casting.is_empty()
                && casting
                    .iter()
                    .all(|r| r.slots.iter().filter(|&&n| n > 0).count() == 1)
                && casting.len() > 3
        };
        // Sheet-aware overlay: known badge + clone-and-diff effect preview.
        let (on_sheet, delta) =
            self.root
                .as_ref()
                .and_then(|r| r.upgrade())
                .map_or((None, Vec::new()), |root| {
                    root.read(cx)
                        .sheet_view()
                        .map_or((None, Vec::new()), |sheet| {
                            let sheet = sheet.read(cx);
                            let known =
                                map_pick_kind(row.id.kind).map(|k| sheet.knows_entry(k, &row.name));
                            let d = match map_pick_kind(row.id.kind) {
                                Some(k) if known == Some(false) => {
                                    sheet.preview_add(k, &row.id.index)
                                }
                                _ => Vec::new(),
                            };
                            (known, d)
                        })
                });
        let house_rules =
            self.corpus
                .house_rules
                .get(&row.id.index)
                .map_or_else(Vec::new, |notes| {
                    notes
                        .iter()
                        .map(|n| (n.field.clone(), n.value.clone(), n.source.clone()))
                        .collect()
                });
        Some(Detail {
            pinned: self.pinned.contains(&(row.id.kind, row.id.index.clone())),
            on_sheet,
            delta,
            addable: map_pick_kind(row.id.kind).is_some(),
            progression,
            pact,
            sheet_level: self
                .sheet_char
                .as_ref()
                .and_then(|c| {
                    c.classes
                        .classes
                        .iter()
                        .find(|cl| cl.class.index() == row.id.index)
                        .map(|cl| cl.level.0 as i32)
                })
                .unwrap_or(0),
            subclasses: match row.id.kind {
                WikiKind::Class => self
                    .corpus
                    .classes
                    .iter()
                    .find(|c| c.index == row.id.index)
                    .map(|c| {
                        c.subclasses
                            .iter()
                            .map(|sc| (sc.index.clone(), sc.name.clone()))
                            .collect()
                    })
                    .unwrap_or_default(),
                _ => Vec::new(),
            },
            pivots: if row.id.kind == WikiKind::Class {
                let count = |k: WikiKind| {
                    (0..self.index.rows().len())
                        .filter(|&j| {
                            let r = self.index.row(j);
                            r.id.kind == k
                                && r.facets
                                    .spell
                                    .as_ref()
                                    .is_some_and(|f| f.classes.iter().any(|c| c == &row.id.index))
                                || r.facets.feature.as_ref().is_some_and(|f| {
                                    f.class.as_deref() == Some(row.id.index.as_str())
                                })
                        })
                        .count()
                };
                let mut p: Vec<(String, String, usize)> = Vec::new();
                let spells = count(WikiKind::Spell);
                if spells > 0 {
                    p.push((
                        format!("Spell List ({spells}) [shift-s]"),
                        format!("kind:spell class:{}", row.id.index),
                        spells,
                    ));
                }
                let feats = count(WikiKind::Feature);
                if feats > 0 {
                    p.push((
                        format!("Class Features ({feats})"),
                        format!("kind:feature class:{}", row.id.index),
                        feats,
                    ));
                }
                p
            } else {
                Vec::new()
            },
            kind_label: row.id.kind.label(),
            layer: match row.id.layer {
                SourceLayer::Srd => "SRD",
                SourceLayer::Pack => "pack",
                SourceLayer::Custom => "custom",
                // The badge carries the provenance; the pane renders
                // the note body (campaign_body) instead of SRD prose.
                SourceLayer::Campaign => "campaign",
            },
            name: row.name.clone(),
            save,
            conc,
            summary,
            paragraphs,
            links,
            back,
            house_rules,
            campaign_body,
            citations,
            lineage: row.lineage.clone(),
            tree: {
                // The innermost tier with siblings: the subclass kit,
                // the parent feature's variants, the school's level
                // bucket — whatever tier this entry actually lives in.
                let inner = row.lineage.iter().rev().find(|s| !s.siblings.is_empty());
                inner
                    .map(|seg| {
                        seg.siblings
                            .iter()
                            .map(|s| {
                                let name = self.index.find(s.0, &s.1).map_or_else(
                                    || s.1.clone(),
                                    |j| self.index.row(j).name.clone(),
                                );
                                (s.0, s.1.clone(), name)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            },
            self_ref: (row.id.kind, row.id.index.clone()),
            stats,
            blocks,
            kind: row.id.kind,
        })
    }
}
