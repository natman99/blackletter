Blackletter
===

Blackletter is an implementation of Dungeons and Dragons 5e mechanics in Rust 🚀.

Everything is typed end-to-end: the same `blackletter_types` structs back the
GUI, the CLI, the wiki index, and the scripting layer. The 2014 SRD is vendored
in-repo under `srd/`; campaign content rides in as corpus *packs* (5e-bits
shaped JSON dirs) merged over the SRD, and homebrew lives in a per-campaign
library file.

## Documentation

- **`docs/user-guide.md`** — playing with Blackletter: the app's four modes
  and their keys, the Workshop planner and its assertion pins, the CLI
  build/suite workflow, packs, house rules, and agent (MCP) access.
- `docs/library.md` — the homebrew/library + agent scraping contract.
- `docs/campaign-notes.md` — the Shale campaign-vault bridge.
- `docs/design-language.md` — the app's visual design system.

## Project Layout

### Blackletter Types
The home of the core logic — a headless rules engine, no UI anywhere in it.

- Statically typed using Rust's type system. Nearly all mechanics covered and customizable.
- Character sheets: classes (incl. multiclass entry gates), subclasses, races/subraces,
  backgrounds, feats, features/traits, spells and spellbooks, inventory (plain + magic
  items), conditions, meters/slots, ability scores, proficiencies, XP.
- `Character::modifiers()` resolves the whole grant graph; builds are reproducible
  and diffable.
- `wiki` module: a headless search index over every reference entry (spells, feats,
  features, items, magic items, races, subraces, classes, subclasses, backgrounds,
  traits, conditions, skills, rule sections) with a faceted filter AST and a small
  query DSL. The GUI Wiki tab, the CLI `wiki` command, and agents all speak the
  same grammar against the same index.
- Types implement serde, JsonSchema, and Rhai bindings under the respective
  `serde`, `schema` and `rhai` features.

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
- `print <sheet.json>` — human-readable dump of a saved sheet.
- `wiki '<dsl>' [--json] [--pack <dir>]` — query the wiki index headlessly; the
  exact DSL the GUI's Wiki bar speaks
  (e.g. `kind:spell class:wizard level:<=3 school:evocation conc:yes`). Text rows
  for humans, `--json` for agents, parse errors exit nonzero.
- `lookup <term>` / `spells <class> [--level N] [--exclude a,b]` / `skills <class>`
  — substring search across every corpus table; a class's spell list; a class's
  proficiency prompts and candidates.
- `mcp [--pack <dir>]... [--sheet <sheet.json>]` — serve the corpus as an MCP
  (Model Context Protocol) stdio server for agents. Tools: `wiki_query`,
  `wiki_show` (full entry + link graph), `lookup`, `spells`, `skills`, plus the
  decidable-rules slice — `cast_sequence` (turn action-economy legality,
  including a minion command or summon and which action its definition row
  charges), `concentration_check`, `slot_table`, and with `--sheet`,
  `slot_status` + `can_cast` + `companion_status` (known/prepared, slots
  left, concentration conflicts, condition blockers, what the sheet's
  companions can do — re-read per call, so GUI autosaves are live). With
  `--sheet`, `wiki_query`'s `owned:` / `eligible:` lenses work headlessly
  too. Newline-delimited
  JSON-RPC on stdin/stdout; point Hermes/Miko at
  `blackletter_cli mcp --pack <corpus> --sheet <character>` and the agent sees
  the same rules surface, homebrew campaign rows included.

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
- Guided pickers for class/race/level-up choices; every row is reachable by key.
- Rhai scripting against the live sheet (see below).
- `w` on a spell/item/feature/condition row jumps the Wiki tab to that entry.

**Wiki** — browse and filter every reference entry in the loaded corpus + library:
- Facet chips are the primary filter surface (school, level, class, casting time,
  concentration/ritual, attunement, rarity, range, and more — all clickable).
- A DSL bar mirrors the chips: whatever the chips set, the bar prints; parse
  errors never clobber a good filter.
- Vim-ish modes: normal mode by default (`j`/`k` scroll, `i` focuses the last-used
  text bar, `tab` toggles search ↔ DSL, `p` pins, `f2` adds the entry to the
  sheet, `[`/`]` cycle the kind rail); `esc` returns to normal mode.
- Cross-links and backlinks between entries; pinned entries live as jump chips
  with their x inside the bubble.
- Sheet-aware: entries show an "on this character" badge, and adding is previewed
  as a modifier delta before anything touches the sheet. With a sheet open, the
  chip panel gains a `sheet` row: `owned` filters to what the character has,
  `eligible` to what they could take right now (class spell lists — and
  cross-class grants like Magical Secrets, Clockwork Magic, Divine Soul, or
  Eldritch Knight's school-restricted wizard list — at open slot levels, feat
  prerequisites, class features at reached levels). `owned` also answers
  for the monster block a companion on the sheet stands inside — a thrall
  row owns the zombie block. Same as DSL tokens `owned:yes` /
  `eligible:me`.
- Class/subclass entries render the full 1–20 progression matrix.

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

### Blackletter Dungeon
Headless dungeon-map model: rooms, doors, floors, pathfinding, saves. Ported
from the standalone `dungeon-tracker` app (the old GUI was left behind).

### Blackletter Scripting
Integration with [rhai](https://rhai.rs/) for building characters in a scripting language.

- Create a character from rhai script
- Script against a sheet in real time to calculate feature interactions and rolls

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
```bash
cargo build
```
To install the Blackletter ui to path (what you probably want)
```bash
cargo install --path blackletter --locked
```
