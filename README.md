Blackletter
===

Blackletter is an implementation of Dungeons and Dragons 5e mechanics in Rust 🚀.

Everything is typed end-to-end: the same `blackletter_types` structs back the
GUI, the CLI, the wiki index, the scripting layer, and the virtual tabletop.
The 2014 SRD is vendored in-repo under `srd/`; campaign content rides in as
corpus *packs* (5e-bits shaped JSON dirs) merged over the SRD, and homebrew
lives in a per-campaign library file. Strict 2014 rules — the 2024 revision
is not implemented and never will be mixed in.

The repo is a **two-workspace** project:

- the **main workspace** — the headless rules engine plus the GPUI workbench,
  the CLI, and every headless VTT crate (no Bevy anywhere in its test loops);
- **`blackletter_vtt/`** — its own workspace, because Bevy 0.20.1 wants an
  o3-for-dependencies profile the engine crates must never pay for. Path
  deps cross the two workspaces normally.

## Documentation

- **`docs/user-guide.md`** — playing with Blackletter: the app's four modes
  and their keys, the Workshop planner and its assertion pins, the CLI
  build/suite workflow, packs, house rules, and agent (MCP) access.
- **`blackletter_vtt_updated.md`** — the VTT master plan (v2.2): the
  four-tool ecosystem, sync/state model, and phase checklist with done-dates.
- `docs/blackletter-vtt-plan.md` — the original VTT plan; `docs/log-ledger-plan.md`
  — the table log-as-ledger plan.
- `docs/library.md` — the homebrew/library + agent scraping contract.
- `docs/campaign-notes.md` — the Shale campaign-vault bridge.
- `docs/design-language.md` — the visual design system (both GPUI apps and
  the VTT's `bevy_ui`/WESL shaders draw from the same tokens).

## Project Layout

### Blackletter Types
The home of the core logic — a headless rules engine, no UI anywhere in it.

- Statically typed using Rust's type system. Nearly all mechanics covered and customizable.
- Character sheets: classes (incl. multiclass entry gates), subclasses, races/subraces,
  backgrounds, feats, features/traits, spells and spellbooks, inventory (plain + magic
  items), conditions, meters/slots, ability scores, proficiencies, XP.
- **Purse** (`sheet::purse`): full 2014 coinage — `cp/sp/ep/gp/pp` stored as
  actual coins (integers, copper as the common denominator; no gp floats).
  `pay_cp` makes *smart change* (break the smallest covering coin, change
  back in the largest that fit); `break_down`/`consolidate_all` are the
  coinage rituals; gems & art objects ride as `Treasure` rows; every
  payment, sale, and conversion lands in a capped transaction ledger.
  Consumed material components pay through the same path. Old saves'
  `"gold": N` migrates into the purse at load.
- `Character::modifiers()` resolves the whole grant graph; builds are reproducible
  and diffable. Level grants carry provenance (`LevelGrant`), so a level-down
  revokes exactly what the level added — including re-granting a superseded
  feature tier (Bardic Inspiration (d8) at 5 comes back down to (d6) at 4).
- `wiki` module: a headless search index over every reference entry (spells, feats,
  features, items, magic items, races, subraces, classes, subclasses, backgrounds,
  traits, conditions, skills, rule sections — plus the read-only Shale campaign
  layer) with a faceted filter AST and a small query DSL. The GUI Wiki tab, the
  CLI `wiki` command, and agents all speak the same grammar against the same index.
  - `wiki::lineage` precomputes each entry's canonical breadcrumb
    (Class › Sorcerer › Clockwork Soul › Restore Balance; Spell › Evocation ›
    Level 3 › Fireball) and per-tier sibling lists at `WikiIndex::build` time —
    zero runtime cost, no click history.
  - `wiki::markdown` is a dependency-free block-tree renderer (headings,
    emphasis, lists, fenced code, tables) for wiki prose, SRD `desc`
    paragraphs, and campaign notes.
  - Item costs are exact copper end-to-end (`Cost::to_cp`): the SRD prices
    47 equipment rows in sp/cp, and nothing silently reads them as gp.

### Blackletter
The GUI culmination of all the projects (GPUI). Four tabs: **ctrl-1** Sheet,
**ctrl-2** Dungeon, **ctrl-3** Wiki, **ctrl-4** Workshop. Sessions (mode,
campaign, character) restore on launch; the status bar is the app's only
feedback channel, and every tab's bottom tray lists only the hotkeys that
work on screen.

**Sheet** — the character sheet, keyboard-first:
- Hot reloading of the campaign/library files; consumables and HP survive reloads.
- Full character: scores, saves/skills, features, spellbook with slot meters and
  casting, inventory with equip/attune, conditions, XP and proficiency.
- Eleven sections in the rail (Basic, Abilities, Skills, Combat, Spells,
  Inventory, **Purse**, Companions, Features, Conditions, Notes). The Purse
  tab: five coin rows (nudge with `+/-`, break one coin with `space`, set
  exact with `enter`), gems & art objects (`n` add, `s` sell, `D` delete),
  `a` add coins and `x` spend with shorthand like `15g 5s` (smart change
  breaks coins as needed), `c` consolidates full stacks, and a live LEDGER
  of the last transactions.
- Dice tray on the Combat tab: `a` attack, `v` save, `c` check, `x` damage
  (advantage via `a`/`d` suffix), with a last-5 roll log; `d`/`f` quick
  damage/heal; `z` restores the last spent slot/charge — in the Spells
  section it restores the tier your cursor sits in — and refunds the last
  hit die on the hit-die row; `s`/`S` short/long rest.
- Guided pickers for class/race/level-up choices; every row is reachable by key.
- Rhai scripting against the live sheet (see below).
- `w` on a spell/item/feature/condition/class row jumps the Wiki tab to that entry.

**Wiki** — browse and filter every reference entry in the loaded corpus +
library + (read-only) Shale campaign vault. Redesigned around a 36px query
strip and a collapsible facet drawer, so the reading column keeps the window:
- One query strip: the live DSL mirror with active filters as removable
  chips inline; `f` opens/closes the full clickable facet drawer (with an
  active-filter count badge when collapsed).
- **Structural breadcrumbs** on every entry (`u` jumps to the parent tier;
  a `▾` chevron on any segment opens a sibling popover — every Sorcerer
  subclass, every Clockwork Soul feature by unlock level); `shift-h`/
  `shift-l` step through siblings in level order without leaving the
  detail pane. Chronological history stays separate: `ctrl-o`/`ctrl-i`
  walk the jump list.
- 3-pane layout: kind rail (SAVED smart queries from `queries.json` /
  CORPUS kinds / VAULT kinds, so campaign notes never blur into 5e rules),
  results list, and a detail column with a tabular stat strip, markdown
  prose, and a 240px context rail (lineage & siblings tree, non-mutating
  sheet-delta preview with `F2` Add-to-Sheet, links & backlinks).
- **Pin strip** (`p`, up to 3 entries) and a **comparison matrix** (`v`):
  schema-aligned diff across pinned entries — Action, Range, Duration,
  Save/DC, Damage, sheet delta — with `d` dimming identical rows; a class
  entry renders the 1–20 progression ledger with a subclass overlay picker.
- Prose renders through the markdown block tree (SRD paragraphs, tables,
  pack text, and campaign notes all typeset the same way).
- Sheet-aware: `owned:` / `eligible:` lenses (class spell lists, cross-class
  grants like Magical Secrets or Eldritch Knight's restricted list, feat
  prerequisites, monster blocks a companion stands inside), previewed
  modifier deltas before anything touches the sheet.
- Vim-ish modes: normal mode by default (`j`/`k` scroll, `i` focuses the
  text bar, `s` saves the current query, `shift-s` on a class row pivots
  to its spell list, `r` rules, `[`/`]` cycle the kind rail); `esc` backs
  out of popover → drawer → normal.

**Dungeon** — headless dungeon model (`blackletter_dungeon`) with a GUI: rooms,
doors, floors, vertical links, enemy/loot/trap states, pathfinding, saves.

**Workshop** — the character-planning bench (`[`/`]` walk sub-tabs). The
**Planner** loads the open sheet's `BuildSpec` (reconstructing one when the
sheet predates specs), forks in-memory branches, edits level choices
(`a` ASI, `t` ASI→feat, `s` subclass, `+`/`-` level, `j`/`k` rail cursor),
re-executes the whole build on the background executor, and diffs the branch
against the sheet field-by-field before `c` commits it as one undo snapshot.
`x` pins the sheet as a `<stem>-expect.json` assertion (the same format the
CLI suite verifies); the assertion line re-checks on every sheet load.
Inspector and Staging are placeholders until their phases.

### Blackletter Cli
Headless CLI — the harness for humans and AI agents writing Blackletter types and builds.

- `schema <kind>` / `template <kind>` — JSON Schema and starter JSON for every type
  (spell, item, race, class, character, build, ...).
- `pack-template <row-kind>` — starter skeleton for a corpus PACK row (pre-filled
  required fields; pack row types have no JSON Schema).
- `check [--as <kind>] [--pack <dir>] <file>...` — validate JSON against the typed
  structs, with field paths; `--pack` validates a whole corpus pack and sweeps
  reference integrity. With no paths it checks the system corpus
  (`~/.config/blackletter/corpus`).
- `build <spec.json> [--out sheet.json] [--seed N] [--pack <dir>]... [--expect <json>] [--suite]`
  — end-to-end character from a declarative BuildSpec (race/subrace, class stack with
  multiclass entry gates, subclass, background, scores, skill/language/equipment
  picks, spells including expanded-table replacements, ASI/feat per level); every
  unresolvable choice is a hard error naming the valid options. `--expect` verifies a
  build against assertions (hp/scores/subclass/AC/languages/spells/meters/per-level
  grants); `--suite` builds a whole directory, verifying a sibling
  `<stem>-expect.json` when present. Pack dirs merge over the SRD in order; the GUI
  additionally auto-merges `<campaign root>/corpus` last, so a synced campaign folder
  carries its own homebrew rows.
- `ledger <sheet.json> [--expect <json>]` — the level-by-level grant ledger of a
  saved sheet, diffable against expectations.
- `diff <a.json> <b.json>` — field-by-field sheet comparison.
- `print <sheet.json>` — human-readable dump of a saved sheet (purse included).
- `wiki '<dsl>' [--json] [--pack <dir>] [--vault <shale root>]` — query the wiki
  index headlessly; the exact DSL the GUI's Wiki bar speaks
  (e.g. `kind:spell class:wizard level:<=3 school:evocation conc:yes`,
  `cost:<=25` in gp or `cost:<=50sp` with a unit). Text rows for humans,
  `--json` for agents, parse errors exit nonzero. `wiki show <note>` prints
  one campaign note's body.
- `lookup <term>` / `spells <class> [--level N] [--exclude a,b]` / `skills <class>`
  — substring search across every corpus table; a class's spell list; a class's
  proficiency prompts and candidates.
- `prompts <class-index>` — a class's choice prompts (what a level-up asks).
- `house-rules <files...> [--pack <dir>]` — list and validate house-rules
  override files: one line per typed diff actually applied.
- `mcp [--pack <dir>]... [--sheet <sheet.json>] [--vault <shale root>] [--vtt-log <table-events.db>]`
  — serve the corpus as an MCP (Model Context Protocol) stdio server for
  agents. Tools: `wiki_query`, `wiki_show` (full entry + link graph),
  `lookup`, `spells`, `skills`, plus the decidable-rules slice —
  `cast_sequence` (turn action-economy legality, including a minion command
  or summon and which action its definition row charges),
  `concentration_check`, `slot_table`, and with `--sheet`,
  `slot_status` + `can_cast` + `companion_status` (known/prepared, slots
  left, concentration conflicts, condition blockers, what the sheet's
  companions can do — re-read per call, so GUI autosaves are live). With
  `--sheet`, `wiki_query`'s `owned:` / `eligible:` lenses work headlessly
  too. `--vault` adds the read-only `campaign_query` / `campaign_show`
  tools over the Shale campaign-notes layer; `--vtt-log` exposes the
  tactical table's session log as the `vtt://session/log` *resource*
  (starred rows lead). Newline-delimited JSON-RPC on stdin/stdout; point
  Hermes/Miko/Calmwater at `blackletter_cli mcp --pack <corpus> --sheet
  <character>` and the agent sees the same rules surface, homebrew campaign
  rows included.
- `recap <table-events.db>` — the VTT session log replayed from the WAL as
  ledger text (bookmarks first); reads the same schema the server writes.

### The Table (VTT) stack
The virtual tabletop lives across several crates — headless authority first,
rendering as a thin shell (the plan: `blackletter_vtt_updated.md`).

- **`blackletter_table`** (main workspace) — the headless authoritative table
  model: weighted 5e A* pathfinding (configurable diagonals, difficult
  terrain, walls, no corner-cutting, Δz), spatial zones with authored tags
  and concentration-bound teardown groups, the 5-tier `FieldPolicy`
  projection engine, and the `Encounter`/`Token` state machine with a
  semantic-delta applier (temp-HP absorption, death saves, slot bookkeeping).
- **`blackletter_protocol`** (main workspace) — the wire contract: JSON
  messages with idempotency (`op_id` dedup), compare-and-swap build edits,
  semantic deltas only, and *resolved views* — the zero-leak rule means a
  decoy HP value and the true one serialize to identical bytes; there is no
  `is_decoy` bit to leak, by construction.
- **`blackletter_map`** (main workspace) — the headless map compiler: CSG
  floor carving, CPU signed-distance-field baking, R8 tile metadata, and
  `.uvtt`/`.dd2vtt`/`.df2vtt` import *and export*.
- **`blackletter_wal`** (main workspace) — the event log's storage layer:
  server-owned SQLite in WAL mode, every accepted command written
  (`seq`, `op_id`, payload) *before* it broadcasts; crash recovery is
  replay. One schema, shared by the writer (server) and readers (CLI recap).
- **`blackletter_theme`** (main workspace) — the UI-agnostic palette + map
  tokens with WCAG AA gates (Charcoal & Gold, Vellum Light, High Contrast);
  the same tokens feed the VTT's `bevy_ui` chrome and its WESL shader
  uniforms (linearized at the uniform boundary).
- **`blackletter_vtt/blackletter_server`** — the single-writer actor core:
  one `TableActor` thread owns all table state; commands arrive over
  channels; WAL-before-broadcast; `op_id` dedup; grouped undo/redo
  (`tx_id`: an N-command turn undoes as one); DM-only guardrails; corpus
  hot-reload off the loop; deterministic proptest suite, all headless.
- **`blackletter_vtt/blackletter_transport`** — the network layer: a
  transport-agnostic session hub with per-viewer fan-out, the zero-leak
  projection enforcement point (every body re-rendered per viewer before it
  crosses a socket), and a WebSocket front-end (the plan's embedded web
  client); iroh P2P is a second front-end over the same hub, later.
- **`blackletter_vtt`** (own workspace) — the Bevy 0.20.1 app: dual OS
  windows (DM + player) with per-camera `RenderLayers`, the local session
  embedding the actor core in-process, the render-side *mirror* (the Bevy
  world mirrors table state, never owns it), fog-of-war and imported-map
  grading shaders (WESL), Draft Mode map authoring over the CSG carver
  (rooms, corridors, polygons, portal snap, zone paint), the initiative
  rail, dice + reaction surface (reaction-menu from corpus rows, server-
  rolled d20s, physical-roll attestation, Silvery Barbs-style forced
  rerolls), View-As preview tiers with decoy authoring, and the table log
  panel (the interaction record doubles as the reaction entry point).
  Dev-loop notes: dynamic linking (`bevy_dylib`) needs `LD_LIBRARY_PATH`
  pointing at the *current* build's dylib dir — see `scratch/run-vtt.sh`.

### Blackletter Dungeon
Headless dungeon-map model: rooms, doors, floors, pathfinding, saves. Ported
from the standalone `dungeon-tracker` app (the old GUI was left behind).

### Blackletter Scripting
Integration with [rhai](https://rhai.rs/) for building characters in a scripting language.

- Create a character from rhai script
- Script against a sheet in real time to calculate feature interactions and rolls
- `gold` stays a plain gp scalar for scripts; coins of other denominations,
  gems, and the purse ledger ride through a script round-trip untouched.

- [ ] Add rhai docs
  - For now, examples can be found in src/tests.rs

```rust
name = "Bob";
classes[0].set_level(2);
classes[0].set_class("warlock");
classes[0].subclass = "cool subclass";
ability_scores.str = 14;
health.max = 42;
let i = spell("Cool Spell");
i.damage();
i.component("V");
i.desc("Cool spell goes boom");
i.cast_time("1 action");
i.level = 2;
i.ritual = true;
i.ranged();
i.damage("2d4", "fire");
spells.add(i);
```

## Platform support
- Should work on most Linux distributions
  - Install rust toolchain
  - Follow errors for missing system packages
- Windows
  - Install rust toolchain
- Mac Os
  - Probably works, but untested

## Building
1. Clone this repo. The SRD is vendored under `srd/` — no external data clone
   needed. That includes `srd/2014/en/5e-SRD-Monsters.json` (334 rows, CC-BY),
   which the companion/minion layer resolves against: a monster-backed
   companion (`stat_block: Monster(index)`) reads its AC, hit points, speeds,
   ability scores, saves, skills, senses, immunities and action list straight
   off that table, so it is required, not optional. Companion *definition*
   rows themselves are pack content (`5e-SRD-Companions.json` in a corpus
   pack) — non-SRD stat blocks never land in `srd/`. The layer runs end to
   end: engine and CLI (build specs, expect pins, `prompts`), a Companions
   tab on the sheet (wound and heal a minion, cycle its form or essence,
   summon charges on the row, `w` into its monster block), and
   `companion_status` over MCP.

Main workspace (engine, GUI, CLI — never builds Bevy):
```bash
cargo build
cargo test          # engine + GUI + headless VTT crates
```
To install the Blackletter ui to path (what you probably want)
```bash
cargo install --path blackletter --locked
```
The VTT app builds in its own workspace (Bevy 0.20.1, dynamic linking):
```bash
cd blackletter_vtt && cargo build
```
