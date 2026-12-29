//! The jump slice of `WikiView` (see `wiki_view.rs` for the
//! module root). `use super::*` keeps the root's imports, actions,
//! and constants in scope; methods ride `pub(super)`.

use super::*;

impl WikiView {
    pub(super) fn jump(&mut self, target: &WikiRef, cx: &mut Context<Self>) {
        self.jump_inner(target, false, cx);
    }

    pub(super) fn jump_inner(
        &mut self,
        target: &WikiRef,
        from_history: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.index.find(target.0, &target.1) else {
            return;
        };
        if !self.hits.contains(&row) {
            self.filter.text.clear();
            if !self.filter.kinds.contains(&target.0) {
                self.filter.kinds.clear();
            }
            self.refilter(cx);
        }
        if let Some(pos) = self.hits.iter().position(|&i| i == row) {
            self.sel = pos;
            self.reveal();
        }
        if !from_history {
            self.push_jump_mark(target);
        }
        self.popover = None;
        self.sync_detail(cx);
        self.sync_bar(cx);
        cx.notify();
    }

    /// f2 / detail button: import the selected entry into the loaded
    /// character through the picker's engine path, echoing the sheet's
    /// own report line into the wiki status.
    pub(crate) fn add_selected(&mut self, cx: &mut Context<Self>) {
        let Some(&row_i) = self.hits.get(self.sel) else {
            return;
        };
        let row = self.index.row(row_i);
        let kind = row.id.kind;
        let Some(pick) = map_pick_kind(kind) else {
            self.status = Some(format!("{} entries don't go on a sheet", kind.label()).into());
            cx.notify();
            return;
        };
        let (index, name) = (row.id.index.clone(), row.name.clone());
        let Some(root) = self.root.clone() else {
            self.status = Some("no character loaded".into());
            cx.notify();
            return;
        };
        let line = root
            .update(cx, |root, cx| {
                root.sheet_view().cloned().map(|sheet| {
                    sheet.update(cx, |sheet, cx| sheet.add_from_wiki(pick, &index, cx))
                })
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| "no character loaded".to_string());
        self.status = Some(format!("{name}: {line}").into());
        self.sync_detail(cx);
        cx.notify();
    }
}
