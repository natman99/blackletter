# Library write tools for MCP — agent-as-scraper

**Date:** 2026-12-04
**Status:** approved (user: "go for it. we can remove the old in-app llm scraping as well.")

## Goal

Make the scraping pipeline an agent-side workflow instead of an in-repo LLM host:
blackletter exposes **Library write tools over MCP**; Hermes fetches the page,
builds JSON against the published schema, and lands it via the tools. Delete the
rig-based LLM loop so there is exactly one LLM config in the stack (Hermes's).

## Decisions (locked with user 2026-12-04)

- No rig/reqwest/LLM code in blackletter. `blackletter_scripting/src/registry.rs`
  and its driver `src/main.rs` are DELETED (nothing else uses them; the crate's
  other consumers: none — no crate depends on blackletter_scripting).
- Write surface = three MCP tools: `library_add` / `library_update` / `library_remove`,
  kinds `spell|item|feat|race|background|feature|trait` (all seven Library maps).
  `data` is the sheet-type JSON object; the key is `data.name` (matches GUI inserts,
  `lib.<map>.insert(name.clone(), ..)`).
- The MCP server gains `--library <path>`: loads `Library::load` at startup
  (missing file = empty, first run), and **re-reads the file before every
  library-touching tool call** (read-modify-write), rebuilding the OwnedIndex when
  the file changed. This kills staleness in both directions (GUI saves show up in
  MCP; agent writes don't clobber a stale server snapshot). The residual race —
  GUI holding its own snapshot and saving after an agent write — is documented,
  not solved (v1: scrape while the app is closed, or re-open the wiki tab).
- Validation IS the signal: `serde_json::from_value::<Spell>(..)`-class parse errors
  return the full serde message; `library_add` refuses an existing key and names
  `library_update`; the schema for each kind is already published via
  `blackletter_cli schema <kind>` (schemars) — the tool descriptions say so.
- After any successful write: save to the library path, rebuild the wiki index,
  so `wiki_query`/`wiki_show` immediately show the `custom` row.

## Phase 1 — delete the in-app LLM scraping

**Files:** delete `blackletter_scripting/src/registry.rs`, `blackletter_scripting/src/main.rs`;
modify `blackletter_scripting/src/lib.rs` (drop `pub mod registry; pub use registry::Registry;`);
modify `blackletter_scripting/Cargo.toml` (drop rig, reqwest, url, scraper, schemars,
tokio, env_logger, thiserror, serde_json — verified unused elsewhere; keep anyhow,
rhai, rand, regex, serde, blackletter_types).

Gates: `cargo test --workspace` + clippy + fmt. Commit `refactor(scripting): drop rig LLM scraping — the agent is the scraper now`.

## Phase 2 — MCP library tools

**Files:** `blackletter_cli/src/mcp.rs` (RulesTools: `library_path: Option<PathBuf>`,
`refresh_library()` helper, three `#[tool]`s), `blackletter_cli/src/main.rs`
(`--library` flag on mcp), tests in mcp.rs (tempdir fixture library file; the
existing MCP test pattern).

Tool shapes:
- `library_add {kind, data}` -> `{kind, name, index: "custom:<name>"}`; refuses
  existing key (names library_update); parse error -> full serde text.
- `library_update {kind, name, data}` -> same; refuses unknown name.
- `library_remove {kind, name}` -> `{removed: true}`; refuses unknown name.
- No `--library` at startup -> the three tools return "no library configured"
  (reads still work with an empty in-memory library).

Commit `feat(cli): MCP library_add/update/remove — agent-side scraping lands in the Library`.

## Phase 3 — wire + verify live

- Add `--library ~/.config/blackletter/library.json` to the Hermes
  `mcp_servers.blackletter` args (`hermes config set`).
- Smoke: JSON-RPC session — library_add a real non-SRD spell (from the Endara
  corpus notes or a TTB row), wiki_query finds it as `custom`, library_update a
  field, library_remove it; assert library.json on disk after each step.
- Update `docs/` (campaign-notes.md sibling or a short section in the mcp help
  text): the closed-app caveat + "agent is the scraper" contract.
- Skill: patch `blackletter-project-workflow` (registry.rs deleted, tools live,
  Hermes args updated).

## Out of scope

- Vault write-back (shale side), GUI hot-reload of library.json, per-kind
  bespoke validation beyond serde parse (row `check` lints are pack-scoped).
