//! Atomic JSON exporter (plan §"Crash-Safe Persistence"): periodic
//! human-readable snapshots into the campaign folder via
//! `write(.tmp) -> fsync(file) -> rename -> fsync(dir)`. A crash at
//! any point leaves either the old file or the new one, never a
//! truncated mix.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result};

/// Atomically write `bytes` to `path`: tmp sibling, fsync, rename,
/// then a dir fsync — the full dance, in order, with the fsyncs the
/// plan names.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().context("path has no parent")?;
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("json")
    ));
    {
        let mut f =
            std::fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
        f.write_all(bytes)
            .with_context(|| format!("writing {}", tmp.display()))?;
        f.flush()
            .with_context(|| format!("flush {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("fsync {}", tmp.display()))?;
    }
    std::fs::rename(&tmp, path)
        .with_context(|| format!("rename {} -> {}", tmp.display(), path.display()))?;
    // Directory fsync: makes the rename itself durable.
    let dir =
        std::fs::File::open(parent).with_context(|| format!("open dir {}", parent.display()))?;
    dir.sync_all()
        .with_context(|| format!("fsync dir {}", parent.display()))?;
    Ok(())
}

/// Export one encounter's table state as pretty JSON (human-readable
/// per the plan — this is the campaign folder's readable record, the
/// WAL is the machine record).
pub fn export_encounter(
    folder: &Path,
    encounter: &blackletter_table::state::Encounter,
) -> Result<()> {
    let json = serde_json::to_string_pretty(encounter).context("serializing encounter")?;
    let path = folder.join(format!("table-{}.json", encounter.id));
    atomic_write(&path, json.as_bytes()).with_context(|| format!("exporting {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_table::state::Encounter;

    #[test]
    fn atomic_write_replaces_and_leaves_no_tmp() {
        let dir = std::env::temp_dir().join(format!("bl_export_{}", std::process::id()));
        let path = dir.join("table-x.json");
        atomic_write(&path, b"{\"v\":1}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":1}");
        atomic_write(&path, b"{\"v\":2}").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"v\":2}");
        // No .tmp litter.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|e| e.path().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn encounter_export_round_trips_readable() {
        let dir = std::env::temp_dir().join(format!("bl_export_enc_{}", std::process::id()));
        let enc = Encounter::default();
        export_encounter(&dir, &enc).unwrap();
        let files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with("table-") && n.ends_with(".json"))
            .collect();
        assert_eq!(files.len(), 1, "one readable snapshot per encounter");
        let text = std::fs::read_to_string(dir.join(&files[0])).unwrap();
        assert!(text.contains('\n'), "pretty (human-readable) JSON");
        let back: Encounter = serde_json::from_str(&text).unwrap();
        assert_eq!(back.id, enc.id);
        std::fs::remove_dir_all(&dir).ok();
    }
}
