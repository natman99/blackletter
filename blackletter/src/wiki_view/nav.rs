//! The nav slice of `WikiView` (see `wiki_view.rs` for the
//! module root). `use super::*` keeps the root's imports, actions,
//! and constants in scope; methods ride `pub(super)`.

use super::*;

impl WikiView {
    pub(super) fn move_sel(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.hits.is_empty() {
            return;
        }
        let len = self.hits.len() as isize;
        let cur = self.sel as isize;
        self.sel = (cur + delta).rem_euclid(len) as usize;
        self.reveal();
        self.sync_detail(cx);
        cx.notify();
    }

    /// Jump to a linked/backlinked entry: relax filters until the target
    /// is in the hit list, then park the cursor on it.
    /// Sheet -> wiki: find the row for `name` (optionally kind-gated), select
    /// it, and make the list show it. Name matching folds case and
    /// hyphens/underscores; exact name beats exact index beats substring.
    /// Insert mode flag, for the root tray/status chrome.
    pub fn insert_mode(&self) -> bool {
        self.insert
    }

    /// The rail's (kind, count) badges — read by the root's campaign-
    /// layer tests to prove the merged rows reach the rail.
    #[cfg(test)]
    /// Rail-visible counts: the CORPUS section plus the VAULT section
    /// (campaign-layer kinds). Tests assert campaign rows reach the
    /// rail; the rail renders them under `VAULT: <CAMPAIGN>`.
    pub fn rail_counts(&self) -> Vec<(WikiKind, usize)> {
        self.counts
            .iter()
            .chain(self.vault_counts.iter())
            .copied()
            .collect()
    }

    pub fn open_by_name(
        &mut self,
        kind: Option<WikiKind>,
        name: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let fold = |s: &str| s.to_lowercase().replace(['-', '_'], " ");
        let needle = fold(name.trim());
        if needle.is_empty() {
            return false;
        }
        let hit = (0..3).find_map(|pass| {
            self.index.rows().iter().position(|r| {
                kind.is_none_or(|k| r.id.kind == k)
                    && match pass {
                        0 => fold(&r.name) == needle,
                        1 => fold(&r.id.index) == needle,
                        _ => fold(&r.name).contains(&needle),
                    }
            })
        });
        let Some(ri) = hit else { return false };
        let id = self.index.row(ri).id.clone();
        self.filter.text.clear();
        self.filter.kinds = vec![id.kind];
        self.refilter(cx);
        if let Some(p) = self.hits.iter().position(|&h| self.index.row(h).id == id) {
            self.sel = p;
            self.reveal();
        }
        // The w-jump is a jump: push the mark so ctrl-o hops back to
        // the sheet (the sheet side pushed the Sheet mark first).
        let target = (id.kind, id.index.clone());
        self.push_jump_mark(&target);
        self.sync_detail(cx);
        self.sync_bar(cx);
        cx.notify();
        true
    }

    /// Push one entry mark (with the current overlay) onto the jump
    /// list, truncating the forward branch and capping at JUMP_CAP.
    pub(super) fn push_jump_mark(&mut self, target: &WikiRef) {
        self.history.truncate(self.hist_pos + 1);
        let mark = JumpMark::Entry {
            target: target.clone(),
            overlay: self.overlay.clone(),
        };
        if self.history.last() != Some(&mark) {
            self.history.push(mark);
        }
        if self.history.len() > JUMP_CAP {
            let drop = self.history.len() - JUMP_CAP;
            self.history.drain(0..drop);
            self.hist_pos = self.hist_pos.saturating_sub(drop);
        }
        self.hist_pos = self.history.len().saturating_sub(1);
    }

    /// A body `[[wikilink]]` is clickable when it resolves somewhere:
    /// a campaign note (title/alias) or an index row by folded name —
    /// the same passes `open_by_name` uses. Unresolved links stay plain.
    #[must_use]
    pub(super) fn wikilink_resolvable(&self, target: &str) -> bool {
        if self
            .campaign
            .as_ref()
            .is_some_and(|ci| ci.resolve(target).is_some())
        {
            return true;
        }
        let fold = |s: &str| s.to_lowercase().replace(['-', '_'], " ");
        let needle = fold(target.trim());
        !needle.is_empty()
            && self
                .index
                .rows()
                .iter()
                .any(|r| fold(&r.name) == needle || fold(&r.id.index) == needle)
    }

    /// Body-wikilink click: campaign notes jump first (campaign→campaign
    /// through `CampaignIndex::resolve`), SRD/library names take the
    /// `open_by_name` path.
    pub(super) fn open_campaign_link(&mut self, target: &str, cx: &mut Context<Self>) {
        if let Some(note) = self.campaign.as_ref().and_then(|ci| ci.resolve(target))
            && let Some(row) = self
                .index
                .rows()
                .iter()
                .find(|r| r.id.layer == SourceLayer::Campaign && r.id.index == note.path)
        {
            self.jump(&(row.id.kind, note.path.clone()), cx);
            return;
        }
        self.open_by_name(None, target, cx);
    }

    /// Pin button: toggles the selected entry's pin.
    pub(super) fn pin_selected(&mut self, cx: &mut Context<Self>) {
        let Some(&i) = self.hits.get(self.sel) else {
            return;
        };
        let row = self.index.row(i);
        let id = (row.id.kind, row.id.index.clone());
        match self.pinned.iter().position(|p| *p == id) {
            Some(p) => {
                self.pinned.remove(p);
            }
            None => self.pinned.push(id),
        }
        // The "compare needs two pins" nag dies the moment the second
        // pin lands — the Compare button's count badge says it live.
        if self.pinned.len() >= 2
            && self
                .status
                .as_deref()
                .is_some_and(|st| st.starts_with("compare needs"))
        {
            self.status = None;
        }
        self.sync_detail(cx);
        cx.notify();
    }

    pub(super) fn unpin(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.pinned.len() {
            self.pinned.remove(i);
            self.sync_detail(cx);
            cx.notify();
        }
    }

    // ----- redesign navigation -----

    /// The selected row's index position (None when the list is empty).
    pub(super) fn sel_row(&self) -> Option<usize> {
        self.hits.get(self.sel).copied()
    }

    /// The current tier's sibling list: the deepest (innermost)
    /// lineage segment that carries one — the tier the cursor's entry
    /// actually lives in (the subclass kit, not the class list).
    pub(super) fn current_siblings(&self) -> Option<(usize, Vec<WikiRef>)> {
        let row = self.sel_row()?;
        let segs = &self.index.row(row).lineage;
        segs.iter()
            .enumerate()
            .rev()
            .find(|(_, s)| !s.siblings.is_empty())
            .map(|(tier, s)| {
                let sibs = s.siblings.clone();
                (tier, sibs)
            })
    }

    /// `shift-h`/`shift-l`: step to the previous/next sibling in the
    /// current tier (level order for feature kits), staying in the
    /// detail pane. Wraps.
    pub(super) fn step_sibling(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some((_, sibs)) = self.current_siblings() else {
            self.status = Some("no siblings at this tier".into());
            cx.notify();
            return;
        };
        let Some(row) = self.sel_row() else { return };
        let me = (
            self.index.row(row).id.kind,
            self.index.row(row).id.index.clone(),
        );
        let cur = sibs.iter().position(|s| *s == me).unwrap_or(0);
        let next = (cur as isize + delta).rem_euclid(sibs.len() as isize) as usize;
        self.jump(&sibs[next], cx);
    }

    /// `u`: jump to the nearest structural ancestor (the innermost
    /// lineage segment that names a real row: Restore Balance ->
    /// Clockwork Soul -> Sorcerer).
    pub(super) fn jump_parent(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.sel_row() else { return };
        let segs = &self.index.row(row).lineage;
        if let Some(anc) = segs.iter().rev().find_map(|s| s.entry.clone()) {
            self.jump(&anc, cx);
        } else {
            self.status = Some("top of this entry's lineage".into());
            cx.notify();
        }
    }
}
