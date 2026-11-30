//! `check` — validate JSON against the typed structs (plan Task 3).

use std::path::Path;

use crate::kinds::Kind;

pub fn run(paths: &[std::path::PathBuf], kind: Option<Kind>, pack: bool) -> anyhow::Result<()> {
    let _ = (paths, kind, pack);
    anyhow::bail!("check: not yet implemented (plan Task 3)")
}

pub fn check_file(_path: &Path, _kind: Kind) -> anyhow::Result<()> {
    anyhow::bail!("not yet implemented")
}
