//! File reading and index-keyed row merging.

use super::*;

pub(super) fn read<T: serde::de::DeserializeOwned>(path: &Path, out: &mut Vec<T>) -> Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let parsed = serde_json::from_str::<Vec<T>>(&text)
        .with_context(|| format!("parsing {}", path.display()))?;
    out.extend(parsed);
    Ok(())
}

/// Read `dir/file` (optional) and UPSERT its rows into `table` by
/// `index_of`: a row whose index already exists REPLACES it in place,
/// otherwise it is appended. Later merges win, so the campaign layer
/// (merged last) shadows the system pack and the SRD.
pub(super) fn merge_by_index<T>(
    table: &mut Vec<T>,
    dir: &Path,
    file: &str,
    index_of: fn(&T) -> &String,
    touched: &mut std::collections::HashSet<String>,
) -> Result<()>
where
    T: serde::de::DeserializeOwned,
{
    // Parse row-by-row so a bad row is named by its index instead of a
    // bare line/column in a multi-thousand-line file.
    let path = dir.join(file);
    if !path.exists() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|e| anyhow::anyhow!("reading {}: {e}", path.display()))?;
    let rows: Vec<serde_json::Value> = serde_json::from_str(&text)
        .map_err(|e| anyhow::anyhow!("parsing {}: {e}", path.display()))?;
    for raw in rows {
        let id = raw
            .get("index")
            .and_then(|i| i.as_str())
            .unwrap_or("<no index>")
            .to_string();
        let row: T = serde_json::from_value(raw)
            .map_err(|e| anyhow::anyhow!("{}: row {id:?}: {e}", path.display()))?;
        match table.iter().position(|e| index_of(e) == index_of(&row)) {
            Some(i) => table[i] = row,
            None => table.push(row),
        }
        touched.insert(id);
    }
    Ok(())
}
