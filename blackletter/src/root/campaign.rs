//! The campaign slice of `RootView` (root: `root.rs`).
//! `use super::*` keeps the root's imports and types in scope;
//! methods ride `pub(super)`.

use super::*;

impl RootView {
    pub(super) fn refresh_campaign_corpus(&mut self) -> Result<(), String> {
        // The wiki indexes the effective corpus AND the campaign layer;
        // force both rebuilds (the vault index is hundreds of rows —
        // reloading here is microseconds, and there is no watcher).
        self.wiki = None;
        self.refresh_campaign_layer();
        let Some(root) = self.session.campaign.clone() else {
            let Some(base) = self.corpus_base.clone() else {
                self.corpus = None;
                return Ok(());
            };
            let mut corpus = base;
            let report = self.apply_house_rules(&mut corpus);
            self.corpus = Some(Arc::new(corpus));
            return report;
        };
        let dir = crate::session::campaign_corpus_dir(&root);
        if !dir.is_dir() {
            let Some(base) = self.corpus_base.clone() else {
                self.corpus = None;
                return Ok(());
            };
            let mut corpus = base;
            let report = self.apply_house_rules(&mut corpus);
            self.corpus = Some(Arc::new(corpus));
            return report;
        }
        // With no vendored SRD the campaign pack still loads on its own.
        let mut corpus = self.corpus_base.clone().unwrap_or_default();
        match corpus.merge_dir(&dir) {
            Ok(()) => {
                // House rules fold over EVERY content layer, re-applied
                // on each refresh: a campaign row can shadow a
                // house-ruled index, and a bad rules file must not
                // cost the campaign its pack — the corpus stays
                // unruled and the problems are reported.
                let report = self.apply_house_rules(&mut corpus);
                self.corpus = Some(Arc::new(corpus));
                report
            }
            Err(e) => {
                self.corpus = self.corpus_base.clone().map(Arc::new);
                Err(format!("{e:#}"))
            }
        }
    }

    /// (Re)load the campaign-notes layer from `session.vault`. Never
    /// errors: a missing DB, unreadable DB, or schema mismatch already
    /// degrades to an empty layer inside `CampaignIndex::load`. When a
    /// campaign folder is open, scope the layer to the vault subfolder
    /// of the same name (`Endara/…` when `campaign/Endara` is open);
    /// if that prefix matches nothing, keep the whole vault and say so
    /// in the status bar (a renamed campaign must not blank the layer).
    pub(super) fn refresh_campaign_layer(&mut self) {
        self.campaign_layer = None;
        self.vault_label = None;
        self.campaign_layer_sig = None;
        let Some(vault) = self.session.vault.clone() else {
            return;
        };
        let full = blackletter_types::campaign::CampaignIndex::load(&vault);
        if full.is_empty() {
            return;
        }
        let prefix = self
            .session
            .campaign
            .as_ref()
            .and_then(|c| c.file_name())
            .map(|n| format!("{}/", n.to_string_lossy()));
        let (layer, unscoped) = match &prefix {
            Some(p) => {
                let scoped = full.scoped(p);
                if scoped.is_empty() {
                    (full, true)
                } else {
                    (scoped, false)
                }
            }
            None => (full, false),
        };
        let name = vault.file_name().map_or_else(
            || vault.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        self.vault_label = Some(if unscoped {
            format!("vault: {name} (unscoped)")
        } else {
            format!("vault: {name}")
        });
        self.campaign_layer_sig = Some((
            vault,
            self.session.campaign.clone(),
            layer.notes().len(),
            unscoped,
        ));
        self.campaign_layer = Some(Arc::new(layer));
    }

    /// The status-bar campaign-layer line (`vault: <name>`), for tests;
    /// the render path reads the same field.
    #[allow(dead_code)] // read by tests; the status bar renders it
    pub fn vault_status(&self) -> Option<String> {
        self.vault_label.clone()
    }

    /// Fold the house-rules files (system first, campaign last — same
    /// precedence as the corpus packs) into the effective corpus.
    /// Returns every problem found, joined; the corpus keeps whatever
    /// rules applied cleanly before the first failure.
    pub(super) fn apply_house_rules(&self, corpus: &mut Corpus) -> Result<(), String> {
        let mut paths: Vec<PathBuf> = Vec::new();
        if let Some(p) = &self.overrides_path {
            paths.push(p.clone());
        }
        if let Some(root) = &self.session.campaign {
            paths.push(crate::session::campaign_overrides_path(root));
        }
        let mut problems: Vec<String> = Vec::new();
        for p in &paths {
            match blackletter_types::overrides::Overrides::load(p) {
                Ok(ov) => {
                    if let Err(e) = ov.apply(corpus) {
                        problems.extend(e);
                    }
                }
                Err(e) => problems.push(format!("house rules {p:?}: {e:#}")),
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems.join("\n"))
        }
    }

    /// The effective corpus (base + campaign layer). Read by tests; the
    /// views hold their own clones.
    #[allow(dead_code)]
    pub fn corpus(&self) -> Option<&Arc<Corpus>> {
        self.corpus.as_ref()
    }

    /// The shared custom-content library entity (plan Task 4.3).
    #[cfg(test)] // used by the sheet tests' library-seeding helpers
    pub fn library(&self) -> &Entity<Library> {
        &self.library
    }

    /// Cache the library to disk (Task 4.3: everything added shows up in
    /// future sessions). False when no path is configured or the write
    /// failed; the caller reports.
    pub fn save_library(&self, cx: &gpui::App) -> bool {
        let Some(path) = &self.library_path else {
            return false;
        };
        let ok = self.library.read(cx).save(path).is_ok();
        if ok {
            // Record what we just wrote so the watcher ignores its own
            // echo (2026-12-04: agent writes via MCP library_* tools
            // land in the same file the GUI saves).
            self.library_file_hash.set(file_hash(path).unwrap_or(0));
        }
        ok
    }

    /// Poll library.json every couple of seconds: an external writer
    /// (the MCP server taking agent scrapes) changes the file, the
    /// entity reloads, and every picker plus the wiki follows. Own
    /// saves are suppressed by the recorded hash; an unreadable file
    /// keeps the in-memory library — never a silent reset.
    pub fn start_library_watch(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(path) = self.library_path.clone() else {
            return;
        };
        self.library_file_hash.set(file_hash(&path).unwrap_or(0));
        let me = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let Some(root) = me.upgrade() else { return };
                let Some(hash) = file_hash(&path) else {
                    continue;
                };
                root.update(cx, |r, cx| {
                    if hash == r.library_file_hash.get() {
                        return;
                    }
                    r.library_file_hash.set(hash);
                    match blackletter_types::library::Library::load(&path) {
                        Ok(lib) => r.library.update(cx, |l, cx| {
                            *l = lib;
                            cx.notify();
                        }),
                        Err(e) => eprintln!(
                            "blackletter: {} unreadable ({e:#}) — keeping the in-memory library",
                            path.display()
                        ),
                    }
                });
            }
        })
        .detach();
    }
}
