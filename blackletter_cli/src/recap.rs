//! The session-log recap surface (plan §Phase 4b-1): read the VTT's
//! event log and render it as ledger text, with starred rows
//! weighted.
//!
//! Replay, don't materialize (plan §5): the WAL *is* the ledger. The
//! rows are the same `ClientCommand` JSON the actor appends, so the
//! recap reads them through `blackletter_wal` (the shared storage
//! crate — the schema lives once, writer and reader cannot drift)
//! and renders from the payload. No second log table, no sync
//! problem, and the CLI never calls the server.
//!
//! Labels: the log carries UUIDs, not names (the actor resolves
//! names from the world, which the CLI does not hold). The recap
//! shows short ids — honest, and stable across a session.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::Result;

use blackletter_protocol::commands::{CommandPayload, ZoneShape};
use blackletter_protocol::deltas::SheetDelta;
use blackletter_protocol::rolls::RollMethod;
use blackletter_wal::Event;

/// The seqs bookmarked by `StarEntry` rows (plan §4b-2). A star
/// names the WAL seq of the row it marks; re-starring is idempotent.
#[must_use]
pub fn starred_seqs(rows: &[Event]) -> BTreeSet<u64> {
    rows.iter()
        .filter_map(|r| match &r.command.payload {
            CommandPayload::StarEntry { seq } => Some(*seq),
            _ => None,
        })
        .collect()
}

/// A short, stable handle for a UUID (the recap has no world state
/// to resolve labels from — see the module note).
fn short(id: impl std::fmt::Display) -> String {
    let s = id.to_string();
    s.chars().take(8).collect()
}

/// One row's ledger line (`None` for rows that are not table
/// actions: the bookmark itself rides as the star on the row it
/// marks, not as its own line).
#[must_use]
pub fn render_row(row: &Event) -> Option<String> {
    let line = match &row.command.payload {
        CommandPayload::MoveToken { token, to } => {
            format!("move {} \u{2192} ({},{})", short(token), to.0, to.1)
        }
        CommandPayload::ApplySheetDelta { token, delta } => {
            let d = match delta {
                SheetDelta::AdjustHp { amount, temp } => {
                    let hp = if *amount < 0 {
                        format!("damage {amount}")
                    } else if *amount > 0 {
                        format!("heal +{amount}")
                    } else {
                        "no hp change".to_string()
                    };
                    if *temp == 0 {
                        hp
                    } else {
                        format!("{hp}, temp {temp}")
                    }
                }
                SheetDelta::SetMaxHp { max } => format!("max hp {max}"),
                SheetDelta::SpendSlot { level } => format!("spend slot L{level}"),
                SheetDelta::RestoreSlots { level, all } => {
                    format!("restore {} L{level}", if *all { "all" } else { "one" })
                }
                SheetDelta::AddCondition { name } => format!("condition +{name}"),
                SheetDelta::RemoveCondition { name } => format!("condition -{name}"),
                SheetDelta::BreakConcentration => "break concentration".to_string(),
                SheetDelta::DeathSave {
                    success,
                    natural_20,
                    natural_1,
                } => {
                    let pool = if *success { "success" } else { "failure" };
                    let mut s = format!("death save ({pool})");
                    if *natural_20 {
                        s.push_str(" nat20");
                    }
                    if *natural_1 {
                        s.push_str(" nat1");
                    }
                    s
                }
                SheetDelta::SetExhaustion { level } => format!("exhaustion {level}"),
            };
            format!("delta {} {d}", short(token))
        }
        CommandPayload::RequestRoll { spec, method } => {
            let how = match method {
                RollMethod::Digital => "digital",
                RollMethod::PhysicalRawDie { .. } => "physical die",
                RollMethod::PhysicalFinalTotal { .. } => "physical total",
                RollMethod::AnnounceOnly => "announce only",
            };
            format!("roll {} [{}] {how}", short(spec.token), spec.label)
        }
        CommandPayload::SubmitPhysicalRoll { spec_op, .. } => {
            format!("physical roll submitted for {}", short(spec_op))
        }
        CommandPayload::RecordRoll { card } => {
            let nat = card
                .natural
                .map(|n| format!(" nat {n}"))
                .unwrap_or_default();
            let total = card.total.map(|t| format!(" = {t}")).unwrap_or_default();
            let flags = match (card.crit, card.fumble) {
                (true, _) => " CRIT",
                (_, true) => " FUMBLE",
                _ => "",
            };
            let outcome = card
                .outcome
                .as_ref()
                .map(|o| format!(" ({o})"))
                .unwrap_or_default();
            format!(
                "roll {} {}{nat}{total}{flags}{outcome}",
                short(card.spec.token),
                card.spec.label
            )
        }
        CommandPayload::PlaceZone {
            zone,
            spell_index,
            shape,
            caster,
            ..
        } => {
            let shape = match shape {
                ZoneShape::Circle { center, radius_ft } => {
                    format!("circle ({},{}) r{radius_ft}ft", center.0, center.1)
                }
                ZoneShape::Square { center, side_ft } => {
                    format!("square ({},{}) {side_ft}ft", center.0, center.1)
                }
                ZoneShape::Rect { min, max } => {
                    format!("rect ({},{})-({},{})", min.0, min.1, max.0, max.1)
                }
            };
            let anchor = caster
                .map(|c| format!(" concentrating {}", short(c)))
                .unwrap_or_default();
            format!("zone {spell_index} {shape}{anchor} [{}]", short(zone))
        }
        CommandPayload::EndZone { zone } => format!("end zone [{}]", short(zone)),
        CommandPayload::EncounterTurn { .. } => "round advanced".to_string(),
        CommandPayload::ResolveReaction {
            reaction,
            source,
            target_op,
        } => format!(
            "reaction {reaction} by {} vs {}",
            short(source),
            short(target_op)
        ),
        CommandPayload::SetTokenLight { token, radii_ft } => match radii_ft {
            Some((b, d)) => format!("light {} {b}/{d}ft", short(token)),
            None => format!("light {} out", short(token)),
        },
        CommandPayload::SetDecoy { token, decoy } => match decoy {
            Some((c, m)) => format!("decoy {} {c}/{m}", short(token)),
            None => format!("decoy {} cleared", short(token)),
        },
        CommandPayload::Say { text, whisper_to } => {
            if whisper_to.is_empty() {
                format!("say: {text}")
            } else {
                format!("whisper ({}): {text}", whisper_to.len())
            }
        }
        CommandPayload::Undo {} => "undo requested".to_string(),
        CommandPayload::Redo {} => "redo requested".to_string(),
        CommandPayload::UndoState { tokens, encounter } => {
            format!(
                "undo restored {} token(s){}",
                tokens.len(),
                if encounter.is_some() { " + zones" } else { "" }
            )
        }
        CommandPayload::RedoState { tokens, encounter } => {
            format!(
                "redo restored {} token(s){}",
                tokens.len(),
                if encounter.is_some() { " + zones" } else { "" }
            )
        }
        CommandPayload::Ping { cell } => format!("ping ({},{})", cell.0, cell.1),
        // The bookmark row itself is not a table action: it shows up
        // as the star on the row it marks, not as its own line.
        CommandPayload::StarEntry { .. } => return None,
    };
    Some(line)
}

/// The recap: starred rows weighted (plan §4b-1). The bookmarks
/// section leads — what the DM marked is what the recap leads with —
/// then the full chronological ledger.
#[must_use]
pub fn recap_text(rows: &[Event]) -> String {
    let stars = starred_seqs(rows);
    let mut out = String::new();
    out.push_str(&format!(
        "# session log \u{b7} {} rows, {} starred\n",
        rows.len(),
        stars.len()
    ));

    if !stars.is_empty() {
        out.push_str("\n## starred\n");
        for row in rows {
            if stars.contains(&row.seq)
                && let Some(line) = render_row(row)
            {
                out.push_str(&format!("  \u{2605} {:>4}  {line}\n", row.seq));
            }
        }
    }

    out.push_str("\n## ledger\n");
    for row in rows {
        let Some(line) = render_row(row) else {
            continue;
        };
        let mark = if stars.contains(&row.seq) {
            "\u{2605} "
        } else {
            "  "
        };
        out.push_str(&format!("{mark}{:>4}  {line}\n", row.seq));
    }
    out
}

/// Read the log read-only and render the recap (the subcommand and
/// the MCP resource share this path).
pub fn recap_file(path: &Path) -> Result<String> {
    let conn = blackletter_wal::open_read_only(path)?;
    let rows = blackletter_wal::read_after(&conn, 0)?;
    Ok(recap_text(&rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use blackletter_protocol::commands::ClientCommand;
    use blackletter_protocol::ids::{OpId, TokenId};

    fn cmd(payload: CommandPayload) -> ClientCommand {
        ClientCommand {
            op_id: OpId::new_v4(),
            expected_build_revision: None,
            expected_combat_revision: None,
            tx_id: None,
            payload,
        }
    }

    #[test]
    fn recap_reads_renders_and_weights_starred_rows() {
        // Through the REAL storage crate: the writer's API builds
        // the log, the recap's read-only path reads it — the schema
        // is shared, so this test is also the drift guard.
        let dir = std::env::temp_dir().join(format!("bl_recap_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("events.db");
        let tok = TokenId::new_v4();
        {
            let conn = blackletter_wal::open(&path).unwrap();
            let dmg_seq = blackletter_wal::append(
                &conn,
                &cmd(CommandPayload::ApplySheetDelta {
                    token: tok,
                    delta: SheetDelta::AdjustHp {
                        amount: -9,
                        temp: 0,
                    },
                }),
            )
            .unwrap();
            blackletter_wal::append(
                &conn,
                &cmd(CommandPayload::MoveToken {
                    token: tok,
                    to: (3, 4),
                }),
            )
            .unwrap();
            blackletter_wal::append(&conn, &cmd(CommandPayload::StarEntry { seq: dmg_seq }))
                .unwrap();
        }

        let text = recap_file(&path).unwrap();
        assert!(
            text.contains("damage -9"),
            "the damage line renders: {text}"
        );
        assert!(text.contains("move"), "the move line renders");
        assert!(text.contains("## starred"), "the bookmarks lead");
        assert!(text.contains("\u{2605}"), "the star marks the weighted row");
        // The StarEntry row is the star, not its own line.
        assert!(!text.contains("star entry"), "no phantom bookmark row");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_missing_log_is_a_clear_error() {
        let err = recap_file(std::path::Path::new("/nonexistent/table-events.db")).unwrap_err();
        assert!(err.to_string().contains("no event log"), "{err}");
    }
}
