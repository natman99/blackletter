# The Library: agent-side scraping contract

Blackletter deliberately contains **no LLM and no web fetcher**. The scraping
pipeline is split:

- **The agent (Hermes/Miko) is the scraper.** It fetches a page, builds the
  entry JSON against the published schema, and lands it through the MCP write
  tools. Error text names the valid options (unknown variant `evocation` →
  `Evocation`), so the agent iterates to a valid entry without any retry loop
  in this repo.
- **Blackletter owns the schema and the store.** `blackletter_cli schema <kind>`
  prints the exact JSON Schema for each entry type (schemars, derived from the
  types themselves); the Library is the persistent store.

## MCP write tools

The server must run with `--library <path>` (Hermes registers it pointed at
`~/.config/blackletter/library.json`):

| tool | shape | notes |
|---|---|---|
| `library_add` | `{kind, data}` | `data` is the full entry JSON; its `name` keys the map. Existing key → refused, use update. |
| `library_update` | `{kind, name, data}` | replaces the entry keyed by `name`; `data.name` becomes the new key (rename allowed). |
| `library_remove` | `{kind, name}` | refuses unknown names. |

`kind` ∈ `spell | item | feat | race | background | feature | trait`.
Schemas: `blackletter_cli schema spell` (etc.).

## Consistency model

- The library file is **re-read whenever it changes on disk** (content-hash
  check per call) and the wiki index rebuilds only then — GUI saves show up in
  MCP reads, and agent writes show up in the GUI on its next load.
- Writes are read-modify-save under a lock; the wiki index rebuilds after each
  write, so `wiki_query`/`wiki_show` see `custom` rows immediately.
- An unreadable library file keeps the **last good library** (stderr line) —
  never a silent reset.
- rmcp serves tool calls **concurrently**: callers that care about ordering
  (add-then-query) must await each result. Each call is internally atomic.

## The one race (v1 ruling)

The desktop app holds its own Library snapshot and saves on every change. If
the app and an agent both write, **last save wins**. v1 policy: scrape while
the app is closed (or re-open the wiki tab after scraping). A file watcher in
the GUI is the eventual fix, deliberately not built yet.

## History

The old in-repo pipeline (`blackletter_scripting::registry` — wikidot fetch +
rig LLM retry loop, driven by a hardcoded localhost model in `main.rs`) was
deleted 2026-12-04 (7ec6614): a second LLM host in the stack is config surface
that goes stale next to the user's agent.
