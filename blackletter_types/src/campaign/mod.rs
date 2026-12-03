// Campaign notes as a read-only bridge over Shale's vault index.
//
// Shale owns the vault's data plane: it parses markdown, watches files,
// and maintains `<vault>/.shale/shale.db` (WAL, schema-versioned). This
// module is a *reader* — the same kind of connection Shale's own UI
// uses (`Db::read()` in shale `crates/core/src/db/mod.rs`): open
// normally, `PRAGMA query_only = ON` so this can never become a second
// writer, short transactions, connection dropped before returning.
//
// The guard-rails are the contract (docs/campaign-notes.md):
// - missing DB, unreadable DB, or `user_version != SCHEMA_VERSION`
//   means the campaign layer is EMPTY, never an error and never a
//   repair — the index is Shale's cache, drop-and-rebuild is Shale's
//   policy;
// - blackletter never writes to the vault or the index.

#[cfg(feature = "campaign")]
pub mod fixture;
mod kinds;

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

#[cfg(feature = "campaign")]
use rusqlite::Connection;

pub use kinds::CampaignKind;

/// The shale index version this bridge reads. Mirrors shale's
/// `SCHEMA_VERSION`; anything else means "layer empty".
pub const SCHEMA_VERSION: i64 = 7;

/// One campaign note, as the index claims it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CampaignNote {
    /// Vault-relative, e.g. `Endara/Wash.md`.
    pub path: String,
    /// Filename stem.
    pub title: String,
    /// Kinds claimed by the note's tags, deduped, in `CampaignKind` order.
    pub kinds: Vec<CampaignKind>,
    /// Every tag as authored (lowercased), kind tags included.
    pub tags: Vec<String>,
    /// Frontmatter `aliases`/`alias` values, in index order.
    pub aliases: Vec<String>,
    pub modified_at: i64,
}

/// The campaign layer: notes plus the two lookups the bridge needs —
/// alias/title resolution and SRD-name mentions.
#[derive(Debug, Clone, Default)]
pub struct CampaignIndex {
    /// Vault root the layer was loaded from (empty for a default layer).
    vault: PathBuf,
    notes: Vec<CampaignNote>,
    by_path: HashMap<String, usize>,
    /// fold(alias) or fold(title) -> note index. Titles are seeded first
    /// so an alias can connect a note, never steal another note's name
    /// (Shale's own resolver rule).
    by_name: HashMap<String, usize>,
    /// (source path, raw wikilink target) for every body link.
    links: Vec<(String, String)>,
}

/// Name folding shared with the sheet->wiki jump: case, hyphens and
/// underscores fold; runs of whitespace collapse.
#[must_use]
pub fn fold_name(s: &str) -> String {
    s.to_lowercase()
        .replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Strip a wikilink's `#heading` / `^block` anchor, leaving the target.
pub(crate) fn link_target_base(target: &str) -> &str {
    target.split('#').next().unwrap_or(target).trim()
}

impl CampaignIndex {
    /// Load the layer for `vault`, never failing: any unusable index is
    /// an empty layer with one line to stderr.
    #[cfg(feature = "campaign")]
    #[must_use]
    pub fn load(vault: &Path) -> Self {
        let db = vault.join(".shale").join("shale.db");
        if !db.is_file() {
            return Self::default();
        }
        match Self::load_db(&db) {
            Ok(mut idx) => {
                idx.vault = vault.to_path_buf();
                idx
            }
            Err(e) => {
                eprintln!("campaign layer: shale index unusable ({e:#}); layer empty");
                Self::default()
            }
        }
    }

    #[cfg(feature = "campaign")]
    fn load_db(db: &Path) -> anyhow::Result<Self> {
        // Normal open, never OPEN_READONLY: a WAL-mode DB opened
        // read-only fails when no `-shm` sits beside it (a clean Shale
        // exit checkpoints the WAL away). `query_only` is the real
        // no-write guarantee, same as Shale's own readers.
        let conn = Connection::open(db)?;
        conn.execute_batch("PRAGMA query_only = ON; PRAGMA busy_timeout = 250;")?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            eprintln!(
                "campaign layer: shale index is schema v{version}, this bridge reads v{SCHEMA_VERSION}; layer empty"
            );
            return Ok(Self::default());
        }

        let mut notes: Vec<CampaignNote> = Vec::new();
        {
            let mut stmt = conn.prepare("SELECT path, modified_at FROM notes ORDER BY path")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let path: String = r.get(0)?;
                let title = path
                    .rsplit('/')
                    .next()
                    .unwrap_or(&path)
                    .trim_end_matches(".md")
                    .to_string();
                notes.push(CampaignNote {
                    path,
                    title,
                    kinds: Vec::new(),
                    tags: Vec::new(),
                    aliases: Vec::new(),
                    modified_at: r.get(1)?,
                });
            }
        }
        let by_path: HashMap<String, usize> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path.clone(), i))
            .collect();

        let mut tags: HashMap<usize, Vec<String>> = HashMap::new();
        {
            let mut stmt = conn.prepare("SELECT note, tag FROM tags ORDER BY note, tag")?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let note: String = r.get(0)?;
                let tag: String = r.get(1)?;
                if let Some(&i) = by_path.get(&note) {
                    tags.entry(i).or_default().push(tag.to_lowercase());
                }
            }
        }
        let mut aliases: HashMap<usize, Vec<String>> = HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT note, value FROM props WHERE key IN ('aliases', 'alias') ORDER BY note, rowid",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let note: String = r.get(0)?;
                let value: String = r.get(1)?;
                if let Some(&i) = by_path.get(&note) {
                    aliases.entry(i).or_default().push(value);
                }
            }
        }
        let mut links: Vec<(String, String)> = Vec::new();
        {
            let mut stmt = conn.prepare(
                "SELECT source, target FROM links WHERE target_kind = 'note' ORDER BY source, line",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                links.push((r.get(0)?, r.get(1)?));
            }
        }
        drop(conn); // short transaction: rows are owned, no read txn outlives load

        for (i, n) in notes.iter_mut().enumerate() {
            n.tags = tags.remove(&i).unwrap_or_default();
            n.aliases = aliases.remove(&i).unwrap_or_default();
            let mut kinds: Vec<CampaignKind> = n
                .tags
                .iter()
                .filter_map(|t| CampaignKind::from_tag(t))
                .collect();
            kinds.sort();
            kinds.dedup();
            n.kinds = kinds;
        }

        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, n) in notes.iter().enumerate() {
            by_name.entry(fold_name(&n.title)).or_insert(i);
        }
        for (i, n) in notes.iter().enumerate() {
            for a in &n.aliases {
                by_name.entry(fold_name(a)).or_insert(i);
            }
        }

        Ok(Self {
            vault: PathBuf::new(),
            notes,
            by_path,
            by_name,
            links,
        })
    }

    /// A copy of the layer restricted to notes under `prefix` (e.g.
    /// `"Endara/"`): the GUI scopes the vault to the open campaign's
    /// folder. Links keep only rows whose *source* is in scope — link
    /// targets may point out of scope, that's fine (mentions resolve
    /// against SRD/library names, not note paths). The vault root
    /// carries over, so `body()` still reads.
    #[must_use]
    pub fn scoped(&self, prefix: &str) -> Self {
        let notes: Vec<CampaignNote> = self
            .notes
            .iter()
            .filter(|n| n.path.starts_with(prefix))
            .cloned()
            .collect();
        let by_path: HashMap<String, usize> = notes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.path.clone(), i))
            .collect();
        // Same seeding rule as load: titles first, aliases never steal
        // another note's name.
        let mut by_name: HashMap<String, usize> = HashMap::new();
        for (i, n) in notes.iter().enumerate() {
            by_name.entry(fold_name(&n.title)).or_insert(i);
        }
        for (i, n) in notes.iter().enumerate() {
            for a in &n.aliases {
                by_name.entry(fold_name(a)).or_insert(i);
            }
        }
        let links: Vec<(String, String)> = self
            .links
            .iter()
            .filter(|(source, _)| by_path.contains_key(source.as_str()))
            .cloned()
            .collect();
        Self {
            vault: self.vault.clone(),
            notes,
            by_path,
            by_name,
            links,
        }
    }

    #[must_use]
    pub fn notes(&self) -> &[CampaignNote] {
        &self.notes
    }

    /// The note at an exact vault-relative path (a wiki campaign row's
    /// `index`), if the index claims one.
    #[must_use]
    pub fn note_at(&self, path: &str) -> Option<&CampaignNote> {
        self.by_path.get(path).map(|&i| &self.notes[i])
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Every body wikilink as `(source path, raw target)`. The wiki
    /// merge resolves these against SRD/library names for backlinks.
    #[must_use]
    pub fn links(&self) -> &[(String, String)] {
        &self.links
    }

    /// Resolve a name (title or alias, folded) to a note.
    #[must_use]
    pub fn resolve(&self, name: &str) -> Option<&CampaignNote> {
        self.by_name
            .get(&fold_name(name.trim()))
            .map(|&i| &self.notes[i])
    }

    /// Notes whose body links a name (anchor suffixes folded away).
    #[must_use]
    pub fn mentions(&self, name: &str) -> Vec<&CampaignNote> {
        let needle = fold_name(name.trim());
        if needle.is_empty() {
            return Vec::new();
        }
        let mut seen: Vec<usize> = Vec::new();
        for (source, target) in &self.links {
            if fold_name(link_target_base(target)) != needle {
                continue;
            }
            if let Some(&i) = self.by_path.get(source)
                && !seen.contains(&i)
            {
                seen.push(i);
            }
        }
        seen.sort();
        seen.into_iter().map(|i| &self.notes[i]).collect()
    }

    /// The note's markdown, frontmatter fence stripped, read from the
    /// vault root the layer was loaded from. The note path is confined
    /// to that root.
    #[must_use]
    pub fn body(&self, note: &CampaignNote) -> Option<String> {
        let rel = Path::new(&note.path);
        if rel.is_absolute()
            || rel
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
        {
            return None;
        }
        let text = std::fs::read_to_string(self.vault.join(rel)).ok()?;
        Some(strip_frontmatter(&text))
    }
}

/// Strip a leading `---`/`+++` frontmatter fence if the note opens with one.
fn strip_frontmatter(text: &str) -> String {
    let Some(fence) = ["---", "+++"].into_iter().find(|f| text.starts_with(f)) else {
        return text.to_string();
    };
    let close = format!("\n{fence}");
    if let Some(i) = text[fence.len()..].find(&close[..]) {
        let end = fence.len() + i + close.len();
        return text[end.min(text.len())..]
            .trim_start_matches(['\n', '\r'])
            .to_string();
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_name_matches_the_sheet_to_wiki_jump() {
        assert_eq!(fold_name("Fire-Bolt"), "fire bolt");
        assert_eq!(fold_name("  Wand_of_Smiles  "), "wand of smiles");
    }

    #[test]
    fn frontmatter_fences_strip_and_plain_bodies_pass_through() {
        assert_eq!(strip_frontmatter("---\ntags: [x]\n---\nBody\n"), "Body\n");
        assert_eq!(strip_frontmatter("+++\nx: 1\n+++\nBody\n"), "Body\n");
        assert_eq!(strip_frontmatter("# No fence\n"), "# No fence\n");
    }
}

#[cfg(all(test, feature = "campaign"))]
mod load_tests {
    use super::*;
    use crate::campaign::fixture;
    use rusqlite::Connection;

    fn fixture_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("bl_campaign_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn loads_notes_tags_kinds_aliases_and_links() {
        let dir = fixture_dir("load");
        fixture::create_fixture_vault(&dir).expect("fixture");
        let idx = CampaignIndex::load(&dir);
        assert_eq!(idx.notes().len(), 4);
        let wash = idx.resolve("Wash").expect("Wash by title");
        assert_eq!(wash.kinds, vec![CampaignKind::Character]);
        let conjuring = idx.resolve("The Conjuring").expect("event note");
        assert_eq!(
            conjuring.kinds,
            vec![CampaignKind::Event, CampaignKind::Lore]
        );
        let aldric = idx.resolve("Aldric").expect("alias resolves");
        assert_eq!(aldric.path, "Endara/Characters/Aldric Underwood.md");
        assert_eq!(aldric.aliases, vec!["Aldric", "Carden Bill"]);
        // The session note's #quote tag is not a kind.
        let session = idx.resolve("Session 17").expect("session note");
        assert!(session.kinds.is_empty() && session.tags.contains(&"quote".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_index_is_an_empty_layer_not_an_error() {
        let dir = fixture_dir("missing");
        let idx = CampaignIndex::load(&dir);
        assert!(idx.is_empty());
    }

    #[test]
    fn schema_version_mismatch_is_an_empty_layer() {
        let dir = fixture_dir("version");
        fixture::create_fixture_vault(&dir).expect("fixture");
        {
            let conn = Connection::open(dir.join(".shale/shale.db")).expect("open");
            conn.execute_batch("PRAGMA query_only = OFF; PRAGMA user_version = 6;")
                .expect("downgrade the fixture");
        }
        let idx = CampaignIndex::load(&dir);
        assert!(idx.is_empty(), "v6 index must read as empty, never migrate");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mentions_fold_anchors_and_case() {
        let dir = fixture_dir("mentions");
        fixture::create_fixture_vault(&dir).expect("fixture");
        let idx = CampaignIndex::load(&dir);
        let hits = idx.mentions("Wand of Smiles");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "Endara/Session 17.md");
        // Anchor-suffixed link: the mention matches without the ^block.
        let hits = idx.mentions("Old Endara");
        assert_eq!(hits.len(), 1, "the session note mentions Old Endara");
        assert_eq!(hits[0].path, "Endara/Session 17.md");
        let hits = idx.mentions("Aldric");
        assert_eq!(hits.len(), 1, "link written by alias still mentions");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scoped_filters_notes_and_links_by_path_prefix() {
        let dir = fixture_dir("scoped");
        fixture::create_fixture_vault(&dir).expect("fixture");
        let idx = CampaignIndex::load(&dir);
        let scoped = idx.scoped("Endara/");
        assert_eq!(
            scoped.notes().len(),
            4,
            "every fixture note lives under Endara/"
        );
        // Lookups work inside the scoped copy.
        let aldric = scoped.resolve("Aldric").expect("alias resolves in scope");
        assert_eq!(aldric.path, "Endara/Characters/Aldric Underwood.md");
        let hits = scoped.mentions("Wand of Smiles");
        assert_eq!(hits.len(), 1, "links whose source is in scope survive");
        // The vault root carries over: bodies still read from disk.
        assert!(scoped.body(aldric).unwrap().contains("Sorcerer Level 5"));
        // A prefix that matches nothing yields an empty layer, not a panic.
        let none = idx.scoped("Nope/");
        assert!(none.is_empty() && none.resolve("Wash").is_none());
        // Scoping an already-scoped layer by a deeper folder narrows it.
        let chars = idx.scoped("Endara/Characters/");
        assert_eq!(chars.notes().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn note_at_finds_rows_by_exact_path() {
        let dir = fixture_dir("note_at");
        fixture::create_fixture_vault(&dir).expect("fixture");
        let idx = CampaignIndex::load(&dir);
        assert_eq!(
            idx.note_at("Endara/Wash.md").map(|n| n.title.as_str()),
            Some("Wash")
        );
        assert!(idx.note_at("Endara/nope.md").is_none(), "paths are exact");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn body_reads_and_strips_frontmatter_and_confines_paths() {
        let dir = fixture_dir("body");
        fixture::create_fixture_vault(&dir).expect("fixture");
        let idx = CampaignIndex::load(&dir);
        let wash = idx.resolve("Wash").expect("wash");
        let body = idx.body(wash).expect("body");
        assert!(!body.starts_with("---"), "frontmatter stripped");
        assert!(body.contains("Wash Ranger"));
        let aldric = idx.resolve("Aldric").expect("aldric");
        assert!(idx.body(aldric).unwrap().contains("Sorcerer Level 5"));
        // A note path that tries to escape the vault is refused.
        let mut evil = wash.clone();
        evil.path = "../outside.md".into();
        assert!(idx.body(&evil).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
