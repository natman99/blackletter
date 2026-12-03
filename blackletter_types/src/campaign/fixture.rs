// The Shale index at v7, as a fixture. Blackletter never creates or
// migrates a real index — but tests (here and in the CLI) need a real
// SQLite file to read, and the read contract is only honest against the
// real schema. Copied verbatim from shale `crates/core/src/db/schema.rs`
// `SCHEMA_V7` (Shale is MIT/Apache-2.0, same as this repo). If Shale
// bumps `SCHEMA_VERSION`, this constant and `campaign::SCHEMA_VERSION`
// move together — until they do, the layer reads empty by design.

use std::path::Path;

use rusqlite::Connection;

use super::SCHEMA_VERSION;

pub(crate) const SCHEMA_V7: &str = r#"
CREATE TABLE IF NOT EXISTS notes (
    path             TEXT    PRIMARY KEY,
    created_at       INTEGER NOT NULL,
    modified_at      INTEGER NOT NULL,
    size             INTEGER NOT NULL DEFAULT 0,
    word_count       INTEGER NOT NULL DEFAULT 0,
    created_by       TEXT    NOT NULL DEFAULT '',
    last_modified_by TEXT    NOT NULL DEFAULT '',
    open_count       INTEGER NOT NULL DEFAULT 0,
    edit_count       INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS tags (
    note TEXT NOT NULL,
    tag  TEXT NOT NULL,
    PRIMARY KEY (note, tag)
);
CREATE INDEX IF NOT EXISTS tags_tag ON tags (tag);

CREATE TABLE IF NOT EXISTS links (
    source       TEXT    NOT NULL,
    target       TEXT    NOT NULL,
    target_kind TEXT NOT NULL DEFAULT 'note',
    first_seen_at INTEGER NOT NULL,
    last_seen_at  INTEGER NOT NULL,
    line        INTEGER NOT NULL,
    PRIMARY KEY (source, target, target_kind)
);
CREATE INDEX IF NOT EXISTS links_target ON links (target);

CREATE TABLE IF NOT EXISTS events (
    id         INTEGER PRIMARY KEY,
    note       TEXT    NOT NULL,
    kind       TEXT    NOT NULL,
    at         INTEGER NOT NULL,
    provenance TEXT    NOT NULL,
    detail     TEXT    NOT NULL DEFAULT '',
    line_start INTEGER,
    line_end   INTEGER
);
CREATE INDEX IF NOT EXISTS events_note_at ON events (note, at);

CREATE TABLE IF NOT EXISTS marks (
    name       TEXT    PRIMARY KEY,
    path       TEXT    NOT NULL,
    position   INTEGER NOT NULL,
    label      TEXT    NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS edges (
    src  TEXT NOT NULL,
    kind TEXT NOT NULL,
    dst  TEXT NOT NULL,
    PRIMARY KEY (src, kind, dst)
);
CREATE INDEX IF NOT EXISTS edges_dst ON edges (dst, kind);

CREATE TABLE IF NOT EXISTS props (
    note    TEXT    NOT NULL,
    key     TEXT    NOT NULL,
    ordinal INTEGER,
    value   TEXT    NOT NULL,
    kind    TEXT    NOT NULL
);
CREATE INDEX IF NOT EXISTS props_key  ON props (key, kind);
CREATE INDEX IF NOT EXISTS props_note ON props (note);
CREATE TABLE IF NOT EXISTS headings (
    note  TEXT    NOT NULL,
    line  INTEGER NOT NULL,
    text  TEXT    NOT NULL DEFAULT '',
    depth INTEGER NOT NULL,
    PRIMARY KEY (note, line)
);
CREATE INDEX IF NOT EXISTS headings_text ON headings (text);

CREATE TABLE IF NOT EXISTS blocks (
    note TEXT    NOT NULL,
    id   TEXT    NOT NULL,
    line INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS blocks_id   ON blocks (id);
CREATE INDEX IF NOT EXISTS blocks_note ON blocks (note);

CREATE TABLE IF NOT EXISTS rolls (
    note  TEXT    NOT NULL,
    expr  TEXT    NOT NULL,
    total INTEGER NOT NULL,
    dice  TEXT    NOT NULL DEFAULT '',
    ts    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS rolls_note ON rolls (note);
CREATE INDEX IF NOT EXISTS rolls_ts   ON rolls (ts);
"#;

/// Build a v7 index at `<vault>/.shale/shale.db` with the sample
/// campaign rows: two characters (one with aliases), an event with two
/// tags, a session note linking an SRD item name and an
/// anchor-suffixed wikilink. Public so the CLI's integration tests read
/// the same fixture instead of forking the rows.
pub fn create_fixture_vault(vault: &Path) -> anyhow::Result<()> {
    let dir = vault.join(".shale");
    std::fs::create_dir_all(&dir)?;
    let conn = Connection::open(dir.join("shale.db"))?;
    conn.execute_batch(&format!(
        "{SCHEMA_V7}\nPRAGMA user_version = {SCHEMA_VERSION};"
    ))?;
    seed(&conn)?;
    // Bodies for `body()` — the vault is markdown on disk, the index is
    // only its query surface.
    std::fs::create_dir_all(vault.join("Endara/Characters"))?;
    std::fs::create_dir_all(vault.join("Endara/Events"))?;
    std::fs::write(
        vault.join("Endara/Wash.md"),
        "---\ntags: [character]\n---\nWash Ranger. He lit the dark with [[Fire Bolt]].\n",
    )?;
    std::fs::write(
        vault.join("Endara/Characters/Aldric Underwood.md"),
        "# Aldric Underwood\nSorcerer Level 5.\n",
    )?;
    std::fs::write(
        vault.join("Endara/Events/The Conjuring.md"),
        "# The Conjuring\nThe day the Sinteir Dynasty fell.\n",
    )?;
    std::fs::write(
        vault.join("Endara/Session 17.md"),
        "Verakel is the world name. Wash found the [[Wand of smiles]] and visited [[Old Endara#^4]].\n",
    )?;
    Ok(())
}

pub(crate) fn seed(conn: &Connection) -> rusqlite::Result<()> {
    let mut stmt =
        conn.prepare("INSERT INTO notes (path, created_at, modified_at) VALUES (?1, 1000, 2000)")?;
    for path in [
        "Endara/Wash.md",
        "Endara/Characters/Aldric Underwood.md",
        "Endara/Events/The Conjuring.md",
        "Endara/Session 17.md",
    ] {
        stmt.insert([path])?;
    }
    drop(stmt);
    conn.execute_batch(
        "INSERT INTO tags (note, tag) VALUES
            ('Endara/Wash.md', 'character'),
            ('Endara/Characters/Aldric Underwood.md', 'character'),
            ('Endara/Events/The Conjuring.md', 'event'),
            ('Endara/Events/The Conjuring.md', 'lore'),
            ('Endara/Session 17.md', 'quote');
         INSERT INTO props (note, key, ordinal, value, kind) VALUES
            ('Endara/Characters/Aldric Underwood.md', 'aliases', 0, 'Aldric', 'text'),
            ('Endara/Characters/Aldric Underwood.md', 'aliases', 1, 'Carden Bill', 'text');
         INSERT INTO links (source, target, first_seen_at, last_seen_at, line) VALUES
            ('Endara/Wash.md', 'Fire Bolt', 1, 1, 0),
            ('Endara/Session 17.md', 'Wand of smiles', 1, 1, 0),
            ('Endara/Session 17.md', 'Old Endara#^4', 1, 1, 0),
            ('Endara/Session 17.md', 'Aldric', 1, 1, 0);",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_builds_a_readable_v7_index() {
        let dir = std::env::temp_dir().join(format!("bl_fixture_{}", std::process::id()));
        create_fixture_vault(&dir).expect("fixture builds");
        let conn = Connection::open(dir.join(".shale/shale.db")).expect("opens");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        let notes: i64 = conn
            .query_row("SELECT COUNT(*) FROM notes", [], |r| r.get(0))
            .unwrap();
        assert_eq!(notes, 4);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
