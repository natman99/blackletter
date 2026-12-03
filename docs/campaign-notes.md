# Campaign notes: the Shale bridge contract

Blackletter surfaces a D&D campaign vault (markdown notes indexed by
the external Shale tool into `<vault>/.shale/shale.db`) as a
**read-only layer** in the Wiki tab, the CLI (`wiki query --vault`,
`wiki show`), and MCP (`campaign_query` / `campaign_show`). Blackletter
is a bridge, not a subsystem: it never writes to the vault or the index.
Write-back (rulings, `r` on a campaign note) goes to the campaign
folder's own `house-rules.json` — see
`blackletter_types::overrides` and the GUI status line it saves.

## The read-pattern contract

Implemented in `blackletter_types::campaign::CampaignIndex::load`;
every consumer (GUI, CLI, MCP) goes through it.

- Open `<vault>/.shale/shale.db` **normally** — not
  `SQLITE_OPEN_READONLY`. A read-only open of a WAL database fails when
  no `-shm` file exists beside it (e.g. right after the writer exited
  and checkpointed the WAL away), so the read-only open is the wrong
  tool here.
- Immediately `PRAGMA query_only = ON; PRAGMA busy_timeout = 250;`.
  `query_only` is the real safety: this connection can never become a
  second writer, and `busy_timeout` keeps a momentary Shale write from
  surfacing as an error.
- **Never hold a long read transaction.** Query, collect rows, close.
  The layer is loaded eagerly into memory (notes, tags, aliases, links)
  and the connection is dropped before anything renders.
- Guard-rails, in order: no `shale.db`, unreadable DB, or
  `PRAGMA user_version != SCHEMA_VERSION` ⇒ **empty layer** plus one
  stderr line. Blackletter never creates, migrates, or repairs the
  index; a vault Shale hasn't indexed simply shows no campaign rows.
- Staleness: the GUI reloads the layer on Wiki-tab entry and on
  campaign open/close (identity signature
  `(vault, campaign, note_count, unscoped)`); the CLI and MCP load once
  per process. There is no file watcher in blackletter — Shale owns
  freshness of the vault.

## Tag → kind vocabulary

The vault's `#tags` are the entity claim. A tag that isn't in this
table (`#quote`, `#dice`) is not a kind — it stays visible as a plain
tag. A note may claim several kinds; the rail shows it under its first.

| tag         | `CampaignKind` | `WikiKind`    |
| ----------- | -------------- | ------------- |
| `#npc`      | Npc            | `npc`         |
| `#character`| Character      | `character`   |
| `#location` | Location       | `location`    |
| `#event`    | Event          | `event`       |
| `#group`    | Group          | `group`       |
| `#item`     | Item           | `item` (shared with the SRD — the `campaign` source badge carries the provenance) |
| `#monster`  | Monster        | `monster`     |
| `#lore`     | Lore           | `lore`        |
| `#dungeon`  | Dungeon        | `dungeon`     |

Campaign rows' `WikiId.index` is the **vault-relative note path**
(`Endara/Wash.md`), not a slug. Wikilinks (`[[Fire Bolt]]`,
`[[Wash|the ranger]]`) and frontmatter `aliases` resolve folded,
campaign-first, then SRD.

## Citation format

House rules written by the rulings feeder cite the note that made them:

- `source: "<vault-relative path>"` — e.g. `Endara/House Rules.md`
- `source: "<vault-relative path>#<anchor>"` — e.g.
  `Endara/House Rules.md#fireball`, anchor = a heading or line the GM
  typed into the form.

`source` is free text end to end: `HouseRuleNote`, the `HOUSE RULE`
badge, and the citation line render it verbatim, so SRD-style citations
("Endara GM ruling, session 2024-06-12") and note paths coexist. The
feeder upserts by `(kind, index, field)`: re-ruling the same field
replaces the entry in place; a new field appends.

## Campaign scoping

The GUI scopes the layer to the open campaign: notes under the vault
subfolder whose name equals the campaign folder's name
(`…/Endara/` campaign ⇒ `Endara/` prefix). If that prefix matches
nothing, the layer falls back to **unscoped** (the whole vault) and the
rail label says `vault: <name> (unscoped)`. The CLI `--vault` flag is
deliberately unscoped — the CLI shows the whole vault.

## Shale coupling

`campaign::SCHEMA_VERSION = 7` mirrors Shale's `SCHEMA_VERSION`
(`crates/core/src/db/schema.rs`). The bridge reads exactly one schema.
If Shale bumps its version, blackletter's layer goes **empty** (guard-
rail above) until this doc and `campaign::SCHEMA_VERSION` move together
— that is the contract, not a bug to paper over. Escape hatch while the
layer is empty: Shale's own MCP server (`run_query`) answers vault
questions directly.
