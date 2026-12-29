//! The library add/update/remove plumbing.

use super::*;

pub(super) fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// The seven Library maps, addressed by the tool's `kind` string.
#[derive(Debug, Clone, Copy)]
pub(super) enum LibKind {
    Spell,
    Item,
    Feat,
    Race,
    Background,
    Feature,
    Trait,
}

impl LibKind {
    pub(super) fn parse(s: &str) -> Option<Self> {
        Some(match s.to_lowercase().as_str() {
            "spell" => Self::Spell,
            "item" => Self::Item,
            "feat" => Self::Feat,
            "race" => Self::Race,
            "background" => Self::Background,
            "feature" => Self::Feature,
            "trait" => Self::Trait,
            _ => return None,
        })
    }
}

pub(super) fn unknown_kind(kind: &str) -> String {
    format!(
        "unknown kind {kind:?} (spell, item, feat, race, background, feature, trait) —          entry schema for each: `blackletter_cli schema <kind>`"
    )
}

/// Every Library entry type carries a `name` that keys its map.
trait Named: Sized {
    fn entry_name(&self) -> &str;
}
impl Named for Spell {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Item {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Feat {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Race {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Background {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Feature {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Trait {
    fn entry_name(&self) -> &str {
        &self.name
    }
}

pub(super) fn added(kind: &str, name: &str) -> Value {
    json!({"kind": kind, "name": name, "index": format!("custom:{name}")})
}

pub(super) fn add_entry<T: Named + serde::de::DeserializeOwned>(
    kind: &str,
    map: &mut BTreeMap<String, T>,
    data: Value,
) -> Result<Value, String> {
    let entry: T =
        serde_json::from_value(data).map_err(|e| format!("{kind:?} JSON failed to parse: {e}"))?;
    let name = entry.entry_name().to_string();
    if map.contains_key(&name) {
        return Err(format!(
            "{kind} {name:?} is already in the library — use library_update to replace it"
        ));
    }
    map.insert(name.clone(), entry);
    Ok(added(kind, &name))
}

pub(super) fn update_entry<T: Named + serde::de::DeserializeOwned>(
    kind: &str,
    name: &str,
    map: &mut BTreeMap<String, T>,
    data: Value,
) -> Result<Value, String> {
    if !map.contains_key(name) {
        return Err(format!(
            "no {kind} {name:?} in the library — use library_add, or check the exact name"
        ));
    }
    let entry: T =
        serde_json::from_value(data).map_err(|e| format!("{kind:?} JSON failed to parse: {e}"))?;
    map.remove(name);
    let new_name = entry.entry_name().to_string();
    map.insert(new_name.clone(), entry);
    Ok(added(kind, &new_name))
}

pub(super) fn remove_entry(
    kind: &str,
    name: &str,
    map: &mut BTreeMap<String, impl Sized>,
) -> Result<Value, String> {
    if map.remove(name).is_none() {
        return Err(format!("no {kind} {name:?} in the library"));
    }
    Ok(json!({"removed": name}))
}

pub(super) fn dispatch_add(
    k: LibKind,
    kind: &str,
    lib: &mut Library,
    data: Value,
) -> Result<Value, String> {
    match k {
        LibKind::Spell => add_entry(kind, &mut lib.spells, data),
        LibKind::Item => add_entry(kind, &mut lib.items, data),
        LibKind::Feat => add_entry(kind, &mut lib.feats, data),
        LibKind::Race => add_entry(kind, &mut lib.races, data),
        LibKind::Background => add_entry(kind, &mut lib.backgrounds, data),
        LibKind::Feature => add_entry(kind, &mut lib.features, data),
        LibKind::Trait => add_entry(kind, &mut lib.traits, data),
    }
}

pub(super) fn dispatch_update(
    k: LibKind,
    kind: &str,
    name: &str,
    lib: &mut Library,
    data: Value,
) -> Result<Value, String> {
    match k {
        LibKind::Spell => update_entry(kind, name, &mut lib.spells, data),
        LibKind::Item => update_entry(kind, name, &mut lib.items, data),
        LibKind::Feat => update_entry(kind, name, &mut lib.feats, data),
        LibKind::Race => update_entry(kind, name, &mut lib.races, data),
        LibKind::Background => update_entry(kind, name, &mut lib.backgrounds, data),
        LibKind::Feature => update_entry(kind, name, &mut lib.features, data),
        LibKind::Trait => update_entry(kind, name, &mut lib.traits, data),
    }
}

pub(super) fn dispatch_remove(
    k: LibKind,
    kind: &str,
    name: &str,
    lib: &mut Library,
) -> Result<Value, String> {
    match k {
        LibKind::Spell => remove_entry(kind, name, &mut lib.spells),
        LibKind::Item => remove_entry(kind, name, &mut lib.items),
        LibKind::Feat => remove_entry(kind, name, &mut lib.feats),
        LibKind::Race => remove_entry(kind, name, &mut lib.races),
        LibKind::Background => remove_entry(kind, name, &mut lib.backgrounds),
        LibKind::Feature => remove_entry(kind, name, &mut lib.features),
        LibKind::Trait => remove_entry(kind, name, &mut lib.traits),
    }
}
