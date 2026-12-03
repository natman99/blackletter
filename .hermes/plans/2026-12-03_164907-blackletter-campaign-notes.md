# Campaign Notes (Shale Bridge) Implementation Plan

> **For Hermes:** Use subagent-driven-development skill to implement this plan task-by-task.

**Goal:** Surface the D&D campaign vault (`~/Nextcloud/Documents/Dnd`, indexed by Shale) inside blackletter — campaign entities (NPCs, locations, events, items…) in the Wiki tab, alias/name resolution between notes and SRD entries, campaign-note citations on wiki rows, and a rulings feeder that exports house-rules with the note as `source` — **without building a second note parser/indexer**.

**Architecture:** Bridge, not subsystem. Shale already owns the vault's data plane: a watcher-maintained SQLite index at `<vault>/.shale/shale.db` (schema v7: `notes/tags/links/events/marks/edges/props/headings/blocks`), typed frontmatter props, alias-aware link resolution, saved `.shq` queries, and a standalone `shale-mcp` binary. Blackletter opens that index **read-only** (Shale's own reader pattern), maps tags/props to campaign entities, and merges them into the existing `WikiIndex` as a new source layer. Nothing in blackletter writes to the vault or the index; write-back (rulings) goes to the campaign's own `house-rules.json`, never into the vault.

**Tech stack:** Rust 2024, `rusqlite` (new, `bundled` feature, optional dep behind a `campaign` feature on `blackletter_types`), existing `blackletter_types::wiki` engine, gpui v1.25.3 GUI, `blackletter_cli` MCP server.

---

## Why bridge-not-build (decided 2026-12-03, user-endorsed)

Overlap audit against `~/projects/shale` (verified in code):

| Planned for blackletter | Shale already ships |
|---|---|
| Note indexing | `<vault>/.shale/shale.db`, WAL, watcher, `SCHEMA_VERSION = 7` (`crates/core/src/db/schema.rs:22`) |
| Entity taxonomy | `tags` + `props` tables; the vault already uses `#npc ×15, #group, #event, #item, #location, #character, #monster, #lore, #dungeon` |
| Alias table | frontmatter `aliases` → `props` rows → `LinkResolver::with_aliases` (graph/backlinks/`ctrl-]` all alias-aware; tests in `crates/app/src/tests/graph/aliases.rs`) |
| Relations | `links` (body wikilinks + line), typed `edges` (frontmatter link props), `backlinks` |
| Queries | `.shq` saved SQL over the index; `GM Screen.md` in the vault already embeds them |
| MCP | `crates/mcp` — standalone stdio binary; vault tools always work, only *live* tools need a running window |

Shale's own roadmap Phase 7 is "the GM toolkit" over the same index — the vault data plane is Shale's job. Blackletter's job is the rules/character plane plus the bridge.

## Read-pattern contract (lock-safety, verified in `crates/core/src/db/mod.rs`)

- WAL is persistent (DB header). "Readers are cheap and never wait on the writer" — readers see the snapshot current when their read txn starts (`Db::read()`, db/mod.rs:249).
- Shale's readers open **normally** (not `SQLITE_OPEN_READONLY`) and set `PRAGMA query_only = ON` + `busy_timeout`. Copy that exactly. A read-only open of a WAL DB fails when no `-shm` exists beside it (clean exit checkpointed the WAL away) — do not use it.
- **Never hold a long read transaction.** Query, collect rows, close. A pinned read txn starves WAL checkpoints.
- **Guard-rails:** missing DB, unreadable DB, or `PRAGMA user_version != 7` ⇒ campaign layer is empty (log to stderr once). Blackletter never creates, migrates, or repairs the index — Shale's policy is drop-and-rebuild; it is Shale's cache.
- **Staleness:** reload the layer on Wiki-tab entry and on campaign open/close (the index is hundreds of rows — microseconds). No watcher in blackletter.

## Current context / assumptions (verified 2026-12-03)

- `WikiKind` (`blackletter_types/src/wiki/entry.rs:26-41`): 14 SRD kinds. `SourceLayer` (`:93-97`): `Srd | Pack | Custom`. `WikiId { kind, index }` (`:101`).
- `WikiIndex::build(&Corpus, &Library)` — one engine for GUI/CLI/MCP; `WikiFilter` typed AST; DSL mirrors chips.
- House rules: `HouseRuleNote { field, value, source }` (`blackletter_types/src/database/corpus.rs:70-74`); JSON shape `[{"kind","index","field","value","source"}]`; campaign file at `<campaign>/house-rules.json` (`blackletter/src/session.rs:88-89`), applied after system file.
- Session: `campaign: Option<PathBuf>` (`session.rs:47-48`). No vault/shale key yet.
- `rusqlite` appears nowhere in the workspace. `blackletter_types/Cargo.toml` has a `[features]` section; features are opt-in for dependents.
- Repo rule: committed code/tests never reference paths outside the repo — the vault path is **runtime config only**; tests build in-memory SQLite fixtures from the v7 DDL.
- Vault reality (live via MCP): campaigns are path-scoped folders (`Endara/…`, `Menocht/…`, `sessions/…`); entity notes carry body `#tags` and heavy wikilinking; block refs (`Old Endara#^4`) and heading anchors in use.
- gpui lessons from the wiki-tab plan still apply (focus order, FieldOwner handlers, `min_h_0`, actions+bindings+on_action triples, `tab` not rebindable).

---

## Phase A — Engine: `blackletter_types::campaign` (headless)

### Task A1: Optional `rusqlite` dep + `campaign` feature

**Files:** Modify `blackletter_types/Cargo.toml`.

```toml
[dependencies]
rusqlite = { version = "0.32", features = ["bundled"], optional = true }

[features]
campaign = ["dep:rusqlite"]
```

Verify: `cargo check -p blackletter_types` (feature off) and `cargo check -p blackletter_types --features campaign` both pass. Commit: `chore(types): optional rusqlite behind campaign feature`.

### Task A2: v7 DDL fixture constant (test-only)

**Files:** Create `blackletter_types/src/campaign/fixture.rs` (`#[cfg(test)]`-gated or `pub` under a test util).

Copy the v7 table DDL verbatim from shale `crates/core/src/db/schema.rs` (`SCHEMA_V7`, tables `notes/tags/links/events/marks/edges/props/headings/blocks` + indexes). Shale is MIT/Apache-2.0 dual-licensed like blackletter — copying DDL is license-clean; add a source comment `// copied from shale crates/core/src/db/schema.rs SCHEMA_V7 (MIT/Apache-2.0)`.

**Test:** `fixture_db()` creates `:memory:`, applies DDL, sets `PRAGMA user_version = 7`, inserts a small corpus: notes `Endara/Wash.md` (tag `character`), `Endara/Characters/Aldric Underwood.md` (tag `character`, props `aliases` = ["Aldric"]), `Endara/Events/The Conjuring.md` (tags `event lore`), links `Endara/Session 17.md → Wand of smiles`. Run → passes. Commit.

### Task A3: `CampaignKind` + tag mapping

**Files:** Create `blackletter_types/src/campaign/mod.rs`, `kinds.rs`.

```rust
pub enum CampaignKind { Npc, Character, Location, Event, Group, Item, Monster, Lore, Dungeon, Other }
```

`CampaignKind::from_tag(tag: &str) -> Option<CampaignKind>` (case-insensitive; `"npc"|"character"|"location"|"event"|"group"|"item"|"monster"|"lore"|"dungeon"`). `label()` for the rail. Unknown tags are not kinds — they stay plain tags.

**Test:** mapping table test incl. `#quote`/`#dice` → `None`. Commit.

### Task A4: `CampaignIndex::load(vault: &Path) -> CampaignIndex`

**Files:** Modify `blackletter_types/src/campaign/mod.rs`.

Struct:

```rust
pub struct CampaignNote {
    pub path: String,            // vault-relative, e.g. "Endara/Wash.md"
    pub title: String,           // filename stem
    pub kinds: Vec<CampaignKind>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub modified_at: i64,
}
pub struct CampaignIndex {
    notes: Vec<CampaignNote>,
    by_alias: HashMap<String, usize>,   // alias-folded -> note idx
    by_path: HashMap<String, usize>,
}
```

`load` contract (each guard its own test):
1. `vault.join(".shale/shale.db")` missing → `CampaignIndex::default()` (empty), no error.
2. Open normally + `PRAGMA query_only = ON; PRAGMA busy_timeout = 250;` — never `OPEN_READONLY`, never write.
3. `PRAGMA user_version` != 7 → empty + one `eprintln!` naming the version.
4. Query: `notes` (path, modified_at), `tags`, `props WHERE key IN ('aliases','alias')` (list ordinals), `links`. Collect all rows into owned data, **drop the connection before returning** (no long-lived txn).
5. Title = path stem. Kinds = tags mapped through A3 (dedup, `Other` only if a note has zero mapped kinds but is inside a campaign folder — YAGNI: skip `Other` for now, kinds may be empty).
6. Alias folding: same fold as sheet→wiki name matching (lowercase, hyphen/space-folded) — reuse that helper if exported, else `fold_name()` in `campaign/mod.rs` and note the duplication for a later DRY pass.

**Tests (in-memory fixture from A2):** happy load; missing file → empty; `user_version = 6` → empty; alias lookup `aldric` → Aldric note; connection dropped (no `-wal` handle held — assert by re-opening). Commit.

### Task A5: SRD cross-resolution

**Files:** Modify `blackletter_types/src/campaign/mod.rs`.

```rust
pub fn mentions(&self, name: &str) -> Vec<&CampaignNote>  // notes whose links.target folds-equal name
pub fn resolve(&self, name: &str) -> Option<&CampaignNote> // alias or title fold-match
```

`links.target` is the raw wikilink text (strip `#heading`/`^block` suffixes before folding).

**Tests:** `mentions("Wand of Smiles")` finds Session 17; `resolve("Aldric")` → the Underwood note; `resolve("Aldric Underwood")` → same via title; anchor-suffixed link `Old Endara#^4` resolves to `Old Endara`. Commit.

### Task A6: Note body read for the detail pane

**Files:** Modify `blackletter_types/src/campaign/mod.rs`.

`pub fn body(&self, note: &CampaignNote, vault: &Path) -> Option<String>` — reads `<vault>/<path>`, strips the frontmatter block if present (reuse `blackletter_scripting`'s parser only if it's already reachable from `blackletter_types`; otherwise a 5-line fence-strip). Path confinement: reject paths escaping the vault (`Path::new(path)` must be relative and `components()` clean).

**Tests:** body read; `../escape.md` rejected; missing file → `None`. Commit.

---

## Phase B — Wiki engine merge

### Task B1: `WikiKind` + `SourceLayer` campaign variants

**Files:** Modify `blackletter_types/src/wiki/entry.rs`.

Add `WikiKind::{Npc, Character, Location, Event, Group, Monster, Lore, Dungeon}` with `label()`s; add `SourceLayer::Campaign`. Audit every `match` over both enums (compiler will list them; the wiki plan's kinds table, DSL `kind:` parser/printer, rail order `RAIL` in `blackletter/src/wiki_view.rs:111`).

**Decision (locked here):** campaign `#item` notes reuse `WikiKind::Item` with `SourceLayer::Campaign` — the rail stays 14+8 kinds, the badge carries the layer. `WikiId.index` for campaign rows = vault-relative path (unique, stable).

**Test:** DSL round-trip `kind:npc` parse→print; existing kind tests still pass. Commit.

### Task B2: `WikiIndex::build` takes the campaign layer

**Files:** Modify `blackletter_types/src/wiki/index.rs` (build signature), entry construction.

`build(&Corpus, &Library, campaign: Option<&CampaignIndex>)`. For each campaign note: one `WikiEntry` per mapped kind (a note tagged both `#event` and `#lore` yields two rows — rail kinds are gates, dedup happens per kind view), haystack = title + aliases + tags + first ~400 chars of body (bodies read once at build; vault is small), facets: existing groups stay SRD-only; add `FacetGroup::CampaignKind`? — **no**: rail kind IS the campaign facet (YAGNI). Link graph: campaign `links` feed the same forward/back tables so an SRD spell row can show "mentioned in N campaign notes".

**Tests:** build with fixture index → `kind:npc` query returns Wash; SRD `Wand of smiles`-equivalent (use a vendored magic item name present in the fixture links) shows the campaign mention; `build(…, None)` unchanged behavior. Commit.

### Task B3: CLI exposure

**Files:** Modify `blackletter_cli` (wiki query command site).

`blackletter wiki query --vault <path> …` — when `--vault` is given, load `CampaignIndex` and pass to build. `blackletter wiki show <kind>:<path>` prints the note body for campaign rows.

**Test (CLI integration, in-repo fixture):** build a fixture `.shale/shale.db` under `tests/fixtures/` (checked in — it's an in-repo file, rule-compliant) and assert `wiki query kind:npc --vault tests/fixtures/vault` lists Wash. Commit.

---

## Phase C — GUI: vault config + rail

### Task C1: Session key `vault: Option<PathBuf>`

**Files:** Modify `blackletter/src/session.rs` (+ `StoredMode`-style serde discipline: new `Option` field, default `None`, never rename existing keys).

Set via a new `?`-overlay line or config edit for now (no picker UI yet — YAGNI). Status bar shows `vault: Dnd` when loaded, nothing when absent.

**Test:** session round-trip with/without the key. Commit.

### Task C2: RootView loads the layer; wiki rebuild

**Files:** Modify `blackletter/src/root.rs` (campaign open/close path `refresh_campaign_corpus`), `wiki_view.rs` (`WikiIndex` rebuild site).

On Wiki-tab entry and on campaign change: `CampaignIndex::load(vault)` → rebuild `WikiIndex`. Campaign scoping: when a campaign folder is open, filter campaign notes to those whose path starts with the campaign folder's name (`Endara/…` when `campaign/Endara` is open); no campaign open ⇒ all notes. If the prefix matches nothing, show all (a campaign named differently than its vault folder shouldn't blank the layer) — status bar says `vault: Dnd (unscoped)`.

**Test (GUI headless):** root test with fixture vault + campaign folder name → rail shows Npc count 1 etc. Commit.

### Task C3: Rail, rows, detail pane

**Files:** Modify `blackletter/src/wiki_view.rs` (`RAIL` order: append campaign kinds after SRD kinds; 2-line rows already handle it; detail pane: for `SourceLayer::Campaign` render `body()` markdown as text, wikilinks clickable → `resolve()` jump).

Citation line on SRD rows: detail pane gains `mentioned in: Endara/Session 17.md` lines (from the link graph, max 5).

**Test:** existing wiki GUI tests (103) still green; new test: click-through `resolve` jump lands on the campaign row. Commit.

---

## Phase D — Rulings feeder

### Task D1: `r` on a campaign note row → ruling form

**Files:** Modify `blackletter/src/wiki_view.rs` (form modal reuse from the `a`-add path), `session.rs` (`campaign_overrides_path` already exists).

Form fields: target kind+index (prefilled if the note title/links resolve to exactly one wiki entry), field, value. On submit: append to `<campaign>/house-rules.json` with `source = "<vault-relative path>#<nearest heading or line N>"`. Requires a campaign open (else the action is refused with a status-bar line). **Never writes into the vault** — vault write-back via shale's pending-edit queue is explicitly out of scope (separate feature, shale-side).

**Tests:** JSON append (tempdir in test, in-repo fixture inputs); citation format `Endara/House Rules.md#fireball` for heading-anchored, `…md#L12` for bare lines; no-campaign refusal. Commit.

### Task D2: HOUSE RULE badge provenance already renders the citation

Verify the existing provenance line renders `source` strings of the new shape unchanged (it's free text today). Add one corpus test with a note-citation source. Commit.

---

## Phase E — MCP tools

### Task E1: `campaign_query` / `campaign_show` on the blackletter MCP server

**Files:** Modify `blackletter_cli/src/mcp.rs`.

`campaign_query { match }` → rows (kind, path, title, aliases); `campaign_show { path }` → body. Both no-op with `{"campaign": "no vault configured"}` when the layer is empty. Reuse the CLI plumbing from B3.

**Tests:** tool-list test + one call against the fixture vault. Commit.

---

## Docs & closeout

- `docs/design-language.md`: no shell changes expected (rail/rows reuse existing primitives); if the citation line needs a new primitive, it's a dated supersession note, not a silent edit.
- New `docs/campaign-notes.md`: the read-pattern contract (WAL/query_only/user_version guard-rails), tag→kind vocabulary, citation format. This is the cross-repo contract with shale — if shale bumps `SCHEMA_VERSION`, blackletter's layer goes empty until this doc is updated.
- Roadmap: mark item #4 done when Phase E lands; skill `blackletter-project-workflow` gets the bridge entry (rusqlite read pattern, user_version guard, vault config key).

## Risks, tradeoffs, open questions

1. **Schema coupling to shale v7.** Accepted: the schema is shale's public query surface (queries-plan rules), versioned, drop-and-rebuild. Guard = empty layer + stderr line. Escape hatch: `shale-mcp run_query` if the schema churns fast.
2. **Two writers.** Blackletter never writes; `query_only = ON` makes accidental writes impossible at the connection level.
3. **WAL growth.** Mitigated by short transactions + connection-dropped-before-return contract (A4.4).
4. **Tag vocabulary drift** (`#character` vs `#npc`, `#quote` not a kind): mapping is one function (A3); the census of unknown tags is visible in the CLI (`wiki query` shows tags). Revisit after a month of use.
5. **Open question — campaign scoping by folder-name prefix** is heuristic (vault `Endara/` ↔ campaign dir `Endara`). Locked for v1 as above with the unscoped fallback; revisit if a campaign is renamed.
6. **Open question — note rows in `a`-add flows** (add an NPC note to a sheet?) deliberately out of scope; notes aren't grants.
7. **Deferred:** shale-side write-back (rulings as notes via pending-edit queue), `#quote`/`#dice` kinds, block-ref-precise citations beyond heading/line, full-text search over note bodies beyond the build-time haystack.

## Verification gate (every phase)

`cargo test --workspace && cargo clippy --workspace && cargo fmt --all --check` green; GUI phases additionally get the live-check ritual (session backup, launch, grim, restore) per the skill.
