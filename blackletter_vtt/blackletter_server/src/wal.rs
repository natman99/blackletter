//! Server-owned SQLite event log, WAL mode (plan §"Crash-Safe
//! Persistence"): every accepted command writes an immutable row
//! (`seq`, `op_id`, payload) BEFORE broadcasting. The log is a NEW
//! database in the campaign folder with no relationship to Shale's
//! index (plan §2 — the query-only contract with Shale stands
//! unchanged; this is the server's own writer).
//!
//! Replay: read rows in seq order and re-apply — the exit gate
//! requires exact state reconstruction from WAL replay.

use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{Connection, params};

use blackletter_protocol::commands::ClientCommand;

/// Open (creating if needed) the event log at `path` in WAL mode.
pub fn open(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)
        .with_context(|| format!("opening event log {}", path.display()))?;
    // WAL + synchronous=NORMAL is the standard durability/perf point:
    // commits survive process crashes; only power loss can drop the
    // last WAL group (acceptable: the log is replayed, and the plan's
    // durability bar is crash-safety, not power-failure atomicity of
    // the last transaction).
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 250;
         CREATE TABLE IF NOT EXISTS events (
             seq     INTEGER PRIMARY KEY AUTOINCREMENT,
             op_id   TEXT NOT NULL,
             payload TEXT NOT NULL
         );
         CREATE UNIQUE INDEX IF NOT EXISTS events_op_id ON events(op_id);",
    )?;
    Ok(conn)
}

/// One replayed row.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub seq: u64,
    pub op_id: uuid::Uuid,
    pub command: ClientCommand,
}

/// Append one accepted command; returns its assigned seq. The UNIQUE
/// index on op_id makes double-append an error (defense in depth:
/// the actor dedups before calling, the schema says it twice).
pub fn append(conn: &Connection, cmd: &ClientCommand) -> Result<u64> {
    let payload = serde_json::to_string(cmd).context("serializing command")?;
    conn.execute(
        "INSERT INTO events (op_id, payload) VALUES (?1, ?2)",
        params![cmd.op_id.to_string(), payload],
    )
    .with_context(|| format!("appending op {}", cmd.op_id))?;
    Ok(conn.last_insert_rowid() as u64)
}

/// All events with `seq > after`, in order (reconnect tail delivery
/// and full replay share this).
pub fn read_after(conn: &Connection, after: u64) -> Result<Vec<Event>> {
    let mut stmt = conn.prepare("SELECT seq, op_id, payload FROM events WHERE seq > ?1 ORDER BY seq")?;
    let rows = stmt.query_map(params![after as i64], |r| {
        let seq: i64 = r.get(0)?;
        let op_id: String = r.get(1)?;
        let payload: String = r.get(2)?;
        Ok((seq, op_id, payload))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (seq, op_id, payload) = row?;
        let command: ClientCommand = serde_json::from_str(&payload)
            .with_context(|| format!("parsing event seq {seq}"))?;
        let parsed_op: uuid::Uuid = op_id
            .parse()
            .with_context(|| format!("bad op_id uuid at seq {seq}"))?;
        anyhow::ensure!(
            parsed_op == command.op_id.0,
            "op_id column/payload mismatch at seq {seq}"
        );
        out.push(Event { seq: seq as u64, op_id: parsed_op, command });
    }
    Ok(out)
}

/// Highest assigned seq (0 when empty) — the `seq` a Welcome starts from.
pub fn last_seq(conn: &Connection) -> Result<u64> {
    let s: Option<i64> = conn.query_row("SELECT MAX(seq) FROM events", [], |r| r.get(0))?;
    Ok(s.unwrap_or(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_protocol::commands::CommandPayload;
    use blackletter_protocol::deltas::SheetDelta;
    use blackletter_protocol::ids::{OpId, TokenId};

    fn cmd() -> ClientCommand {
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
                        tx_id: None,
            payload: CommandPayload::ApplySheetDelta {
                token: TokenId::new_v4(),
                delta: SheetDelta::AdjustHp { amount: -3, temp: 0 },
            },
        }
    }

    fn temp_log(tag: &str) -> (Connection, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("bl_wal_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.db");
        (open(&path).unwrap(), dir)
    }

    #[test]
    fn append_read_replay_round_trip() {
        let (conn, dir) = temp_log("roundtrip");
        let c1 = cmd();
        let c2 = cmd();
        let s1 = append(&conn, &c1).unwrap();
        let s2 = append(&conn, &c2).unwrap();
        assert_eq!((s1, s2), (1, 2));
        assert_eq!(last_seq(&conn).unwrap(), 2);
        let all = read_after(&conn, 0).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].command, c1, "replay reconstructs the command exactly");
        assert_eq!(read_after(&conn, 1).unwrap().len(), 1, "tail reads skip the prefix");

        // Reopen (crash simulation: new connection, same file).
        drop(conn);
        let conn = open(&dir.join("events.db")).unwrap();
        assert_eq!(read_after(&conn, 0).unwrap().len(), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn duplicate_op_id_is_rejected_by_the_schema() {
        let (conn, dir) = temp_log("dup");
        let c = cmd();
        append(&conn, &c).unwrap();
        assert!(append(&conn, &c).is_err(), "UNIQUE(op_id) is the second line of defense");
        std::fs::remove_dir_all(&dir).ok();
    }
}
