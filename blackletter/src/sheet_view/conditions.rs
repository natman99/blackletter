//! The conditions slice of `SheetView`, split out of the monolith.
//! `use super::*` keeps the parent's imports, constants, and private
//! helpers in scope; methods ride `pub(super)` so the parent impl and
//! sibling slices can call them.

use super::*;

impl SheetView {
    pub(super) fn custom_count(&self) -> usize {
        self.doc
            .character
            .conditions
            .conditions
            .iter()
            .filter(|c| matches!(c.kind, ConditionKind::Custom(_)))
            .count()
    }

    pub(super) fn condition_rows(&self) -> usize {
        self.custom_count() + Self::KIND_ROWS.len()
    }

    pub(super) fn toggle_condition_row(&mut self, cx: &mut Context<Self>) {
        let customs = self.custom_count();
        if self.sel < customs {
            let victim = self
                .doc
                .character
                .conditions
                .conditions
                .iter()
                .filter(|c| matches!(c.kind, ConditionKind::Custom(_)))
                .nth(self.sel)
                .map(|c| c.kind.to_string())
                .unwrap_or_default();
            let mut i = 0;
            self.doc.edit(|c| {
                c.conditions.conditions.retain(|cond| {
                    if matches!(cond.kind, ConditionKind::Custom(_)) {
                        i += 1;
                        i - 1 != self.sel
                    } else {
                        true
                    }
                });
            });
            self.report(format!("removed {victim}"), cx);
            self.sel = self.sel.min(self.condition_rows().saturating_sub(1));
            return;
        }
        let kind = Self::KIND_ROWS[self.sel - customs].clone();
        let active = self
            .doc
            .character
            .conditions
            .conditions
            .iter()
            .any(|c| c.kind == kind);
        if active {
            self.doc.edit(|c| {
                c.conditions.conditions.retain(|cond| cond.kind != kind);
            });
            self.report(format!("{kind} ended"), cx);
        } else {
            // Persist the SRD text on the applied condition so the
            // fold-out (enter) has something to read even without the
            // corpus in memory later.
            let desc = self
                .corpus
                .as_ref()
                .and_then(|k| {
                    k.conditions
                        .iter()
                        .find(|db| db.name == kind.to_string())
                        .map(|db| db.desc.join("\n"))
                })
                .unwrap_or_default();
            let added = self.doc.edit_return(|c| {
                c.add_condition(Condition {
                    kind: kind.clone(),
                    desc,
                    duration: -1,
                })
            });
            self.report(
                if added {
                    format!("{kind} applied (until removed)")
                } else {
                    format!("{kind}: immune")
                },
                cx,
            );
        }
    }

    pub(super) fn adjust_condition_duration(&mut self, delta: i64, cx: &mut Context<Self>) {
        let customs = self.custom_count();
        let is_custom = self.sel < customs;
        let idx_target = if is_custom {
            self.doc
                .character
                .conditions
                .conditions
                .iter()
                .enumerate()
                .filter(|(_, c)| matches!(c.kind, ConditionKind::Custom(_)))
                .nth(self.sel)
                .map(|(i, _)| i)
        } else {
            let kind = Self::KIND_ROWS[self.sel - customs].clone();
            self.doc
                .character
                .conditions
                .conditions
                .iter()
                .position(|c| c.kind == kind)
        };
        let Some(i) = idx_target else { return };
        self.doc.edit(move |c| {
            let cond = &mut c.conditions.conditions[i];
            if delta > 0 {
                // +/- on an indefinite (-1) condition starts a round timer.
                cond.duration = if cond.duration < 0 {
                    delta as i32
                } else {
                    cond.duration + delta as i32
                };
            } else {
                cond.duration = (cond.duration + delta as i32).max(0);
            }
        });
        let dur = self.doc.character.conditions.conditions[i].duration;
        self.report(
            format!(
                "{} duration {dur}",
                self.doc.character.conditions.conditions[i].kind
            ),
            cx,
        );
    }

    /// Fold-out text for a condition kind: the stored description on the
    /// applied condition first, then the SRD corpus entry, so every
    /// condition row can be read in place (user ask 2026-11-29).
    pub(super) fn condition_desc(&self, kind: &ConditionKind) -> String {
        if let Some(c) = self
            .doc
            .character
            .conditions
            .conditions
            .iter()
            .find(|c| &c.kind == kind)
            && !c.desc.is_empty()
        {
            return c.desc.clone();
        }
        if let Some(db) = self
            .corpus
            .as_ref()
            .and_then(|k| k.conditions.iter().find(|db| db.name == kind.to_string()))
        {
            return db.desc.join("\n");
        }
        "(no stored description — the SRD entry has none either)".to_string()
    }

    pub(super) fn conditions_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.doc.character;
        let mut rows: Vec<_> = Vec::new();
        for (i, cond) in c
            .conditions
            .conditions
            .iter()
            .filter(|cond| matches!(cond.kind, ConditionKind::Custom(_)))
            .enumerate()
        {
            rows.push(self.row_gutter(
                i,
                Some(("\u{25cf}", theme::warn())),
                cond.kind.to_string(),
                vec![div()
                    .text_xs()
                    .text_color(theme::muted())
                    .child(format!("{} rd", cond.duration))
                    .into_any_element()],
                cx,
            ));
            if self.expanded == Some((Section::Conditions, i)) {
                rows.push(Self::drawer(
                    ("cond-desc", i),
                    self.condition_desc(&cond.kind),
                ));
            }
        }
        let customs = rows.len();
        for (j, kind) in Self::KIND_ROWS.iter().enumerate() {
            let i = customs + j;
            let active = c
                .conditions
                .conditions
                .iter()
                .any(|cond| &cond.kind == kind);
            let detail = if active {
                let dur = c
                    .conditions
                    .conditions
                    .iter()
                    .find(|cond| &cond.kind == kind)
                    .map_or(0, |cond| cond.duration);
                format!("  (active, duration {dur})")
            } else {
                String::new()
            };
            rows.push(self.row_gutter(
                i,
                active.then(|| ("\u{25cf}", theme::warn())),
                kind.to_string(),
                if detail.is_empty() {
                    Vec::new()
                } else {
                    vec![
                        div()
                            .text_xs()
                            .text_color(theme::muted())
                            .child(detail.trim_start().to_string())
                            .into_any_element(),
                    ]
                },
                cx,
            ));
            if self.expanded == Some((Section::Conditions, i)) {
                rows.push(Self::drawer(("cond-desc", i), self.condition_desc(kind)));
            }
        }
        self.section_frame(None, rows, vec![])
    }
}
