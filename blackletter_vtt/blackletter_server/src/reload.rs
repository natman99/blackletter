//! Corpus hot-reload off the actor loop (plan Phase 1: "Arc<Corpus-
//! Bundle> off-loop hot-reloader"). The actor never reloads inline —
//! a reload builds a fresh bundle on the caller's thread and swaps
//! the Arc; readers (projection, roll resolution) always hold a
//! consistent snapshot. The blake3 `CorpusManifest` (Phase 0) is
//! what tells a reload whether anything actually changed.

use std::{path::Path, path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result};
use blackletter_types::database::corpus::Corpus;
use blackletter_types::database::manifest::CorpusManifest;
use blackletter_types::database::reference::Edition;
use blackletter_types::library::Library;

/// Everything derived from a corpus that the server reads. Built
/// once per corpus generation; swapped atomically.
pub struct CorpusBundle {
    pub corpus: Corpus,
    pub library: Library,
    pub manifest: CorpusManifest,
}

/// Hot-swap handle: cheap to clone, always a consistent snapshot.
#[derive(Clone)]
pub struct CorpusHandle {
    inner: Arc<CorpusBundle>,
}

impl Default for CorpusHandle {
    fn default() -> Self {
        Self {
            inner: Arc::new(CorpusBundle {
                corpus: Corpus::default(),
                library: Library::default(),
                manifest: CorpusManifest::default(),
            }),
        }
    }
}

impl CorpusHandle {
    /// Load fresh from `dir` (edition-pinned) and take the handle.
    pub fn load(dir: &Path, edition: Edition) -> Result<Self> {
        Ok(Self {
            inner: Arc::new(build_bundle(dir, edition)?),
        })
    }

    /// Layered load (same merge order as the CLI: vendored SRD first,
    /// then pack dirs in order, later packs win on a shared index).
    /// The VTT cockpit needs this because zone tags live on pack
    /// rows that shadow SRD spells. The manifest is the per-dir
    /// manifests merged by file stem (later layers win), matching
    /// what a reload poll would see for the same stack. Edition is
    /// pinned 2014 by `load_vendored` (Blackletter is strict 2014).
    pub fn load_layered(packs: &[PathBuf]) -> Result<Self> {
        let mut corpus = blackletter_types::database::corpus::Corpus::load_vendored()?;
        let mut manifest = CorpusManifest::default();
        for p in packs {
            corpus
                .merge_dir(p)
                .with_context(|| format!("merging corpus pack {p:?}"))?;
            let layer = CorpusManifest::build(p)?;
            for (stem, hash) in layer.files {
                manifest.files.insert(stem, hash);
            }
        }
        Ok(Self {
            inner: Arc::new(CorpusBundle {
                corpus,
                library: Library::default(),
                manifest,
            }),
        })
    }

    /// Current snapshot (clone the Arc; readers never block).
    #[must_use]
    pub fn get(&self) -> Arc<CorpusBundle> {
        Arc::clone(&self.inner)
    }

    /// Reload iff the pack dir's manifest changed (hash-first: no
    /// reparse on a no-op poll). Returns whether a swap happened.
    pub fn reload_if_changed(&mut self, dir: &Path, edition: Edition) -> Result<bool> {
        let fresh = build_bundle(dir, edition)?;
        if fresh.manifest == self.inner.manifest {
            return Ok(false);
        }
        self.inner = Arc::new(fresh);
        Ok(true)
    }
}

fn build_bundle(dir: &Path, edition: Edition) -> Result<CorpusBundle> {
    let corpus = Corpus::load(dir, edition)?;
    let library = Library::default();
    let manifest = CorpusManifest::build(dir)?;
    Ok(CorpusBundle {
        corpus,
        library,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reload_detects_change_by_manifest_hash() {
        let dir = std::env::temp_dir().join(format!("bl_reload_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A minimal pack dir: one spells file is enough to exist.
        let spell = r#"[{"index":"probe-bolt","name":"Probe Bolt","desc":["z"],"range":"120 feet","components":["V","S"],"material":null,"ritual":false,"casting_time":"1 action","level":1,"school":{"index":"evocation","name":"Evocation","url":""},"duration":"Instantaneous","concentration":false,"classes":[],"subclasses":[],"url":""}]"#;
        std::fs::write(dir.join("5e-SRD-Spells.json"), spell).unwrap();

        let mut h = CorpusHandle::load(&dir, Edition::Y2014).unwrap();
        assert_eq!(h.get().corpus.spells.len(), 1);
        // No change: no swap.
        assert!(!h.reload_if_changed(&dir, Edition::Y2014).unwrap());
        // Change: swap, and old Arc readers keep the old snapshot.
        let old = h.get();
        std::fs::write(
            dir.join("5e-SRD-Spells.json"),
            spell.replace("Probe Bolt", "Probe Bolt II"),
        )
        .unwrap();
        assert!(h.reload_if_changed(&dir, Edition::Y2014).unwrap());
        assert_eq!(h.get().corpus.spells[0].name, "Probe Bolt II");
        assert_eq!(
            old.corpus.spells[0].name, "Probe Bolt",
            "readers hold their snapshot"
        );
        std::fs::remove_dir_all(&dir).ok();
    }
}
