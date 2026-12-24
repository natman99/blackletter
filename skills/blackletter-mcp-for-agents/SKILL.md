---
name: blackletter-mcp-for-agents
description: "Serve the corpus to agents over MCP and smoke-test it."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [mcp, agents, tools, stdio]
    related_skills: [blackletter-cli, blackletter-wiki-dsl, blackletter-build-testing, blackletter-house-rules]
---

# Blackletter MCP Server

`blackletter_cli mcp` serves the corpus, the decidable-rules slice, and (with
flags) a live character sheet, a custom-content library, and the campaign-notes
vault over MCP stdio: newline-delimited JSON-RPC on stdin/stdout, corpus loaded
once at startup.

## Starting It

```bash
target/debug/blackletter_cli mcp \
  --pack "$XDG_CONFIG_HOME/blackletter/corpus" --pack "<campaign-root>/corpus" \
  --overrides "<campaign-root>/house-rules.json" \
  --library "$XDG_CONFIG_HOME/blackletter/library.json" \
  --vault "<shale-vault-root>" \
  --sheet "<character.sheet.json>" \
  --vtt-log "<campaign-root>/table-events.db"
```

Each flag unlocks tools:

| Flag | Unlocks |
|---|---|
| (always) | `wiki_query`, `wiki_show`, `lookup`, `spells`, `skills`, `house_rules`, `cast_sequence`, `concentration_check`, `slot_table`, `validate_build`, `build_character`, `diff_builds`, `diff_sheets`, `reconstruct_spec`, `save_character` |
| `--sheet` | `slot_status`, `can_cast`, `companion_status`, and the wiki `owned:` / `eligible:` lenses |
| `--library` | `library_add`, `library_update`, `library_remove` |
| `--vault` | `campaign_query`, `campaign_show` |
| `--vtt-log` | the `vtt://session/log` **resource** (not a tool): the tactical table's event ledger, replayed from the WAL with starred rows leading |

Register it in the agent's MCP config with those args. Tool discovery happens at
session start, so a newly added server shows up only in a **new** session.

The `--vtt-log` resource is read-only (safe while the VTT runs — WAL mode) and
re-read on every request, so the ledger an agent reads is current to the last
committed row. Bookmarks (`StarEntry`, the VTT's per-row star) lead the recap as
a `## starred` section — what the DM marked is what the recap leads with.

## Freshness Rules

- `--sheet` is **re-read on every call**, so the GUI's autosaves are live to the
  agent. Numbers are derived from the corpus at query time, so companion stats
  need the pack that defines them.
- `--library` is re-read when the file changes on disk (content-hash check), so
  GUI saves and agent writes stay visible to each other. An unreadable file keeps
  the last good library with one stderr line — never a silent reset.
- `--vault` is read-only and requires the notes app's index
  (`<vault>/.shale/shale.db`) at the schema version the engine expects; a missing
  or mismatched index yields an **empty** campaign layer plus a stderr line, not
  an error.

## Rules Tools Worth Knowing

- `cast_sequence` checks a turn: one action / one bonus action / one reaction,
  the bonus-action-spell cantrip rule, long casting times can't share a turn, and
  which concentration ends up active. It also takes `commands` and `summons`
  (companion index or name) and charges each to the action its **definition row**
  says. A command is not a casting, so a leveled spell plus a thrall command is
  legal; a bonus-action spell plus that command is not.
- `can_cast` answers known/prepared, slots left, concentration conflicts,
  condition blockers, and material cost for the attached sheet.
- `companion_status` returns every companion with corpus-derived numbers: AC,
  current/max HP with `damage_taken`, speeds, size, creature type, saves/skills,
  passive Perception, immunities, darkvision, what granted it, whether it's on the
  field, its command and summon rules, meters, and the actions available at the
  owner's current level.
- `reconstruct_spec` turns a saved sheet back into a rebuildable BuildSpec — the
  bridge from a GUI-built character to a suite spec.

## Smoke Test Over Stdio

Three lines on stdin, one JSON result per call on stdout:

```bash
printf '%s\n' \
 '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"smoke","version":"0"}}}' \
 '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
 '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"wiki_query","arguments":{"query":"kind:monster zombie"}}}' \
 | target/debug/blackletter_cli mcp --pack <pack-dir>
```

Pitfalls in this recipe:

- Argument names come from the request struct — `query`, not `text`. A wrong name
  fails with `failed to deserialize parameters: missing field ...`.
- Tool JSON is **escaped inside the wire envelope**: assert on bare keys
  (`contains("total")`), never on quoted JSON.
- Tool calls are served **concurrently**: a batched script can see add/query/
  remove land out of order. Await each result before sending the next.
- stdin EOF ends the process cleanly — that's the shutdown, not a crash.

## Writing Custom Content Through The Server

`library_add` / `library_update` / `library_remove` take a kind
(`spell|item|feat|race|background|feature|trait`) and a full entry JSON. Get the
entry shape from `blackletter_cli schema <kind>`. Serde failures name the valid
options, so iterate against the error text. Writes are read-modify-save under a
lock, and the wiki index rebuilds when the file changes — the GUI picks the same
change up within its file-watch interval.

Custom content is a **library**, not a pack: library rows are the user's own
inventions (indexed `custom:<name>` in pickers), pack rows are sourced rules
content from a private pack repo.

## Verification

1. The smoke test returns a `result` with `content` for `id: 2`.
2. A flag-gated tool answers (e.g. `slot_status` with `--sheet`) and refuses with
   a message naming the missing flag without it.
3. A write tool round-trips: `library_add` then `wiki_query` sees the new row.
