//! Hash-first corpus pack manifests (VTT plan Phase 0; consumed by the
//! server's `CorpusManifest` sync, plan §3.5). A manifest maps each
//! corpus JSON file in a pack directory to its blake3 hash over the
//! raw bytes — content-addressed, so a client compares hashes and
//! fetches only missing or changed packs (`GET /corpus/<hash>.json.zst`).
//!
//! Hashing the FILE bytes (not parsed rows) is deliberate: it is
//! stable across parse upgrades, cheap, and exactly what the wire
//! transfer needs. Two directories with identical content produce
//! identical manifests regardless of where they live.

use std::collections::BTreeMap;
use std::path::Path;

/// filename (stem, e.g. "5e-SRD-Spells") -> blake3 hex of the file bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CorpusManifest {
    pub files: BTreeMap<String, String>,
}

impl CorpusManifest {
    /// Hash every `*.json` directly inside `dir` (corpus packs are flat;
    /// the loader itself never recurses). Non-JSON and subdirectories
    /// are ignored, matching `Corpus::load`'s file set.
    pub fn build(dir: &Path) -> anyhow::Result<Self> {
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(dir)
            .with_context(|| format!("reading corpus dir {}", dir.display()))?
        {
            let path = entry?.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") || !path.is_file() {
                continue;
            }
            let bytes =
                std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            files.insert(stem, blake3::hash(&bytes).to_hex().to_string());
        }
        Ok(Self { files })
    }

    /// Files whose hash differs between self and `other` (present in
    /// either). The server diffs its manifest against a client's and
    /// ships exactly this set.
    #[must_use]
    pub fn missing_or_stale(&self, other: &CorpusManifest) -> Vec<String> {
        self.files
            .iter()
            .filter(|(name, hash)| other.files.get(*name).map(String::as_str) != Some(*hash))
            .map(|(name, _)| name.clone())
            .collect()
    }
}

use anyhow::Context;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_is_content_addressed_and_stable() {
        let dir = std::env::temp_dir().join("bl_manifest_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("5e-SRD-Spells.json"), b"[{\"name\":\"a\"}]").unwrap();
        std::fs::write(dir.join("notes.txt"), b"ignored").unwrap();

        let m = CorpusManifest::build(&dir).unwrap();
        assert_eq!(m.files.len(), 1);
        let hash = &m.files["5e-SRD-Spells"];
        // blake3 of the exact bytes — computed here, not remembered.
        let want = blake3::hash(b"[{\"name\":\"a\"}]").to_hex().to_string();
        assert_eq!(hash, &want);

        // A changed file changes only its entry; diff sees it.
        std::fs::write(dir.join("5e-SRD-Spells.json"), b"[{\"name\":\"b\"}]").unwrap();
        let m2 = CorpusManifest::build(&dir).unwrap();
        assert_ne!(m2.files["5e-SRD-Spells"], *hash);
        assert_eq!(m2.missing_or_stale(&m), vec!["5e-SRD-Spells".to_string()]);
        assert!(m.missing_or_stale(&m).is_empty());

        // A pack the client lacks entirely shows as stale.
        let empty = CorpusManifest::default();
        assert_eq!(m2.missing_or_stale(&empty).len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vendored_srd_manifest_builds() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../srd/2014/en");
        let m = CorpusManifest::build(&dir).expect("vendored corpus manifests");
        assert!(m.files.contains_key("5e-SRD-Spells"));
        assert!(m.files.contains_key("5e-SRD-Monsters"));
    }
}
