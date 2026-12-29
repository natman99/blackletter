//! The session file: what the app re-opens on launch, in the platform config
//! dir (`~/.config/blackletter/session.json`, `%APPDATA%` on Windows).
//!
//! Every field is `#[serde(default)]` so an older session file always loads.

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::root::Mode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredMode {
    #[default]
    #[serde(alias = "Sheet")]
    Sheet,
    #[serde(alias = "Dungeon")]
    Dungeon,
    #[serde(alias = "Wiki")]
    Wiki,
    #[serde(alias = "Workshop")]
    Workshop,
}

impl From<Mode> for StoredMode {
    fn from(m: Mode) -> Self {
        match m {
            Mode::Sheet => StoredMode::Sheet,
            Mode::Dungeon => StoredMode::Dungeon,
            Mode::Wiki => StoredMode::Wiki,
            Mode::Workshop => StoredMode::Workshop,
        }
    }
}

impl From<StoredMode> for Mode {
    fn from(m: StoredMode) -> Self {
        match m {
            StoredMode::Sheet => Mode::Sheet,
            StoredMode::Dungeon => Mode::Dungeon,
            StoredMode::Wiki => Mode::Wiki,
            StoredMode::Workshop => Mode::Workshop,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// The campaign folder the app last had open.
    pub campaign: Option<PathBuf>,
    /// The Shale vault root for the campaign-notes bridge (campaign
    /// plan C1): `<vault>/.shale/shale.db` is read-only input for the
    /// wiki's campaign layer. Runtime config only — set by editing the
    /// session file; no picker UI yet (YAGNI). `None` disables the layer.
    pub vault: Option<PathBuf>,
    /// Sheet files inside the campaign, by path.
    pub sheets: Vec<PathBuf>,
    /// Dungeon files inside the campaign, by path.
    pub dungeons: Vec<PathBuf>,
    pub mode: StoredMode,
    /// Theme choice (theme.rs); `system` follows the OS appearance.
    /// serde default keeps old session files loading unchanged.
    pub theme: crate::theme::ThemeSetting,
    /// Last window size, restored on launch (position stays compositor-chosen).
    pub window_size: Option<(f32, f32)>,
    /// The wiki's jump list (ctrl-o/ctrl-i), most-recent-last:
    /// (kind label, index); kind "" marks the sheet tab. Capped at
    /// 100 by the wiki. serde default keeps old files loading.
    pub jumps: Vec<(String, String)>,
}

/// Where the session file lives. `None` when the platform has no config dir.
pub fn session_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "blackletter").map(|p| p.config_dir().join("session.json"))
}

/// Where the custom-content library lives (plan Task 4.3): cached across
/// sessions so anything added shows up in every future picker.
pub fn library_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "blackletter").map(|p| p.config_dir().join("library.json"))
}

/// Where a user content pack lives: 5e-database-shaped JSON merged
/// into the corpus at startup (`Corpus::merge_dir`). Runtime-only
/// private data for non-SRD owned content — never committed.
pub fn user_corpus_dir() -> Option<PathBuf> {
    ProjectDirs::from("", "", "blackletter").map(|p| p.config_dir().join("corpus"))
}

/// Where the SYSTEM house-rules file lives (roadmap item 3): typed
/// overrides folded over the corpus at startup, system layer first.
pub fn overrides_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "blackletter").map(|p| p.config_dir().join("house-rules.json"))
}

/// Where a campaign's own house-rules file lives: shipped inside the
/// campaign folder beside its `corpus/` pack, applied AFTER the system
/// file so campaign rulings win on the same field.
pub fn campaign_overrides_path(campaign_root: &Path) -> PathBuf {
    campaign_root.join("house-rules.json")
}

/// Where the wiki's saved smart queries live (the rail's SAVED
/// section): hand-editable JSON, same shape as the wiki's `s` writer.
pub fn wiki_queries_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "blackletter").map(|p| p.config_dir().join("queries.json"))
}

/// Modified monster blocks the author switched away from mid-edit
/// (the Workshop's PENDING list): config-dir storage, like the
/// session and library — never the repo.
pub fn monster_drafts_path() -> Option<PathBuf> {
    ProjectDirs::from("", "", "blackletter").map(|p| p.config_dir().join("monster-drafts.json"))
}

/// Where a campaign's own content pack lives: a `corpus/` folder in
/// the campaign root, shipped with the campaign folder so a copied or
/// synced campaign carries its non-SRD content. Merged AFTER the
/// system pack, so campaign rows win on duplicate indexes.
pub fn campaign_corpus_dir(campaign_root: &Path) -> PathBuf {
    campaign_root.join("corpus")
}

pub fn load(path: &Path) -> Session {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(path: &Path, session: &Session) -> std::io::Result<()> {
    let json = serde_json::to_string_pretty(session)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    crate::autosave::atomic_write(path, json.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_missing_file_defaults() {
        let dir = std::env::temp_dir().join("blackletter_session_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.json");

        // Missing file: defaults, no error.
        assert_eq!(load(&path), Session::default());

        let s = Session {
            campaign: Some(dir.clone()),
            vault: Some(dir.join("vault")),
            sheets: vec![dir.join("a.json")],
            dungeons: vec![dir.join("d.json")],
            mode: StoredMode::Dungeon,
            theme: crate::theme::ThemeSetting::Gold,
            window_size: Some((1200., 800.)),
            jumps: vec![
                ("spell".into(), "fire-bolt".into()),
                (String::new(), String::new()),
            ],
        };
        save(&path, &s).unwrap();
        assert_eq!(load(&path), s);

        // The vault key round-trips; absent means None (campaign layer
        // disabled), never a guess.
        assert_eq!(
            load(&path).vault.as_deref(),
            Some(dir.join("vault").as_path())
        );
        std::fs::write(&path, r#"{"mode": "sheet"}"#).unwrap();
        assert_eq!(
            load(&path).vault,
            None,
            "no vault key means no campaign layer"
        );

        // An older/partial file still loads (every field defaulted).
        std::fs::write(&path, r#"{"mode": "dungeon"}"#).unwrap();
        let partial = load(&path);
        assert_eq!(partial.mode, StoredMode::Dungeon);
        assert_eq!(partial.theme, crate::theme::ThemeSetting::System);
        assert!(partial.sheets.is_empty());

        // A pre-rename session file (capitalized mode) still loads.
        std::fs::write(&path, r#"{"mode": "Sheet", "campaign": "/x"}"#).unwrap();
        let legacy = load(&path);
        assert_eq!(legacy.mode, StoredMode::Sheet);
        assert_eq!(legacy.campaign.as_deref(), Some(std::path::Path::new("/x")));

        // A corrupt file is a fresh session, not a crash.
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load(&path), Session::default());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
