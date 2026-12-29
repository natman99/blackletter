//! Value-level wiki/campaign/house-rule helpers.

use super::*;

impl RulesTools {
    pub(super) fn wiki_query_value(
        &self,
        text: &str,
        limit: Option<usize>,
    ) -> Result<Value, String> {
        self.refresh_library();
        let filter = parse_dsl(text).map_err(|e| e.message)?;
        // `owned:` / `eligible:` read the attached sheet. The monster
        // hop needs the corpus: a companion row on the sheet points at a
        // monster row, and only the corpus can follow it.
        let sheet_char = if filter.lens.is_some() {
            Some(self.sheet()?)
        } else {
            None
        };
        let ctx = sheet_char.as_ref().map(|c| SheetContext {
            c,
            lens: SheetLens {
                owned_monsters: self.corpus.owned_monsters(c),
            },
        });
        let index = self.index.lock().expect("index lock");
        let hits = apply_owned(&index, &filter, ctx);
        let cap = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let rows: Vec<Value> = hits
            .iter()
            .take(cap)
            .map(|&i| {
                let r = index.row(i);
                json!({
                    "kind": r.id.kind.label(),
                    "index": r.id.index,
                    "name": r.name,
                    "summary": r.summary,
                })
            })
            .collect();
        Ok(json!({"total": hits.len(), "returned": rows.len(), "rows": rows}))
    }

    /// The full entry behind one index, with the link graph around it.
    pub(super) fn wiki_show_value(&self, kind: &str, index: &str) -> Result<Value, String> {
        self.refresh_library();
        let lib = self.library.lock().expect("library lock");
        let idx = self.index.lock().expect("index lock");
        let Some(k) = WikiKind::from_key(kind) else {
            return Err(format!(
                "unknown kind {kind:?} (try spell, feat, feature, item, magic item, race, \
                 subrace, class, subclass, background, trait, condition)"
            ));
        };
        let Some(entry) = find_entry(&self.corpus, &lib, k, index) else {
            // Same CLI error philosophy: name close candidates, ranked
            // by edit distance (typos are longer OR shorter than the
            // real index — substring alone misses them).
            let mut near: Vec<(usize, &str)> = idx
                .rows()
                .iter()
                .filter(|r| r.id.kind == k)
                .map(|r| {
                    let d = edit_distance(&index.to_lowercase(), &r.id.index.to_lowercase())
                        .min(edit_distance(&index.to_lowercase(), &r.name.to_lowercase()));
                    (d, r.id.index.as_str())
                })
                .collect();
            near.sort();
            near.truncate(5);
            let hint = if near.is_empty() {
                String::new()
            } else {
                let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
                format!("; close candidates: {}", list.join(", "))
            };
            return Err(format!("no {} entry {index:?}{hint}", k.label()));
        };
        let links: Vec<String> = idx
            .find(k, index)
            .map(|i| {
                idx.row(i)
                    .links_out
                    .iter()
                    .map(|(k2, i2)| format!("{}:{i2}", k2.label()))
                    .collect()
            })
            .unwrap_or_default();
        let backlinks: Vec<String> = idx
            .backlinks(&(k, index.to_string()))
            .iter()
            .map(|&i| {
                let r = idx.row(i as usize);
                format!("{}:{}", r.id.kind.label(), r.id.index)
            })
            .collect();
        let house = self.house_rule_notes_json(index);
        Ok(json!({
            "kind": k.label(),
            "index": index,
            "name": entry.name(),
            "summary": entry.summary(),
            "detail": entry.detail(),
            "links": links,
            "backlinks": backlinks,
            "house_rules": house,
        }))
    }

    /// Structured house-rule notes on one index (empty when none).
    pub(super) fn house_rule_notes_json(&self, index: &str) -> Vec<Value> {
        self.corpus
            .house_rules
            .get(index)
            .map_or_else(Vec::new, |notes| {
                notes
                    .iter()
                    .map(|n| json!({"field": n.field, "value": n.value, "source": n.source}))
                    .collect()
            })
    }

    /// The same notes as prose, for the `notes` arrays of the
    /// decidable-rules tools.
    pub(super) fn house_rule_notes(&self, index: &str) -> Vec<String> {
        self.corpus
            .house_rules
            .get(index)
            .map_or_else(Vec::new, |notes| {
                notes
                    .iter()
                    .map(|n| {
                        format!(
                            "house rule on {index}: {} = {} [{}]",
                            n.field, n.value, n.source
                        )
                    })
                    .collect()
            })
    }

    pub(super) fn house_rules_value(&self) -> Value {
        let rules: Vec<Value> = self
            .corpus
            .house_rules
            .iter()
            .map(|(index, notes)| {
                json!({
                    "index": index,
                    "rules": notes.iter().map(|n| json!({
                        "field": n.field, "value": n.value, "source": n.source,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({"count": rules.len(), "rules": rules})
    }

    /// E1: the campaign layer answers, or the honest no-vault object —
    /// the tool stays listed either way (an absent vault is a config
    /// state, not a caller mistake).
    pub(super) fn campaign_query_value(&self, needle: &str) -> Result<Value, String> {
        let Some(ci) = self.campaign.as_ref().filter(|ci| !ci.notes().is_empty()) else {
            return Ok(json!({"campaign": "no vault configured"}));
        };
        let needle = needle.trim().to_lowercase();
        let rows: Vec<Value> = ci
            .notes()
            .iter()
            .filter(|n| {
                needle.is_empty()
                    || n.title.to_lowercase().contains(&needle)
                    || n.aliases.iter().any(|a| a.to_lowercase().contains(&needle))
                    || n.tags.iter().any(|t| t.contains(&needle))
            })
            .map(|n| {
                json!({
                    "kind": n.kinds.first().map_or("note", |k| {
                        WikiKind::from_campaign_kind(*k).label()
                    }),
                    "path": n.path,
                    "title": n.title,
                    "aliases": n.aliases,
                })
            })
            .collect();
        Ok(json!({"total": ci.notes().len(), "returned": rows.len(), "rows": rows}))
    }

    pub(super) fn campaign_show_value(&self, path: &str) -> Result<Value, String> {
        let Some(ci) = self.campaign.as_ref().filter(|ci| !ci.notes().is_empty()) else {
            return Ok(json!({"campaign": "no vault configured"}));
        };
        let Some(note) = ci.note_at(path.trim()) else {
            return Err(format!("no campaign note {path:?} in this vault"));
        };
        let Some(body) = ci.body(note) else {
            return Err(format!("note body unreadable: {}", note.path));
        };
        Ok(json!({"path": note.path, "body": body}))
    }
}
