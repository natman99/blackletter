# User guide

Blackletter is a D&D 5e (2014) character engine with three surfaces that all
read the same rules core: a **desktop app** (sheets, campaign dungeons, a
rules wiki, a build planner), a **CLI** (headless builds, regression suites,
lookups), and an **MCP server** (so a local agent can answer rules questions
against your exact corpus). Everything below is what a player or DM actually
needs to run a campaign with it.

## Getting started

```
cargo build --release                          # bins land in target/release/
./target/release/blackletter                   # the desktop app
./target/release/blackletter ~/Sheets/Wizzo.json   # open one sheet straight into the Sheet tab
```

- The app remembers the campaign and the sheets you had open, and reopens
  the most recent one at startup (`~/.config/blackletter/session.json`).
- `ctrl-n` starts a new campaign (pick a directory — the campaign folder is
  where its `characters/`, `dungeons/`, `corpus/` and `house-rules.json`
  live), `ctrl-o` opens an existing one, `ctrl-shift-n` creates a character
  through the build wizard, `ctrl-p` switches between the party's characters.
- `ctrl-1` Sheet · `ctrl-2` Dungeon · `ctrl-3` Wiki · `ctrl-4` Workshop.
  `ctrl-t` cycles the theme. `?` opens the live help overlay for whatever
  view has focus.
- Content beyond the SRD rides in as **corpus packs**: directories of
  5e-bits-shaped JSON merged over the vendored SRD. The app loads
  `~/.config/blackletter/corpus` (the system pack) and then the open
  campaign's `corpus/` folder, so a copied or synced campaign carries its
  own content; campaign rows win on duplicate indexes. The CLI takes the
  same directories via `--pack`. Homebrew entries (scraped or hand-written)
  live in the **library** file (`~/.config/blackletter/library.json`) — see
  `docs/library.md`. Table tweaks live in **house-rules** override files,
  the same two layers (`house-rules.json` in the config dir, then the
  campaign's); `blackletter_cli house-rules` validates them and names every
  unresolvable target.

## The Sheet tab

The sheet is the live artifact: everything the engine granted is there, and
play-state operations mutate it (each mutation is one `ctrl-z` undo).

| key | what |
|---|---|
| `[` `]` | walk the section rail: Basic, Abilities, Skills & Saves, Combat, Spells, Inventory, Features & Feats, Conditions, Notes |
| `j` `k` | move; `enter` expand a row's description; `space` toggle proficiency on a row |
| `+` `=` / `-` | section-aware: in Basic, level up / down (the flow is below); in Abilities, nudge the selected score; in Combat, exhaustion |
| `m` / `shift-m` | add / remove a class (multiclass entry gates and prerequisites are enforced) |
| `d` / `f` | quick damage / heal |
| `z` | restore a spell slot; `u` use a feature charge |
| `s` / `shift-s` | short rest / long rest (a long rest refills the pools and returns half your spent hit dice, rounded up — Xanathar's optional variant, not the PHB's "all of them") |
| `a` `v` `c` `x` | attack / save / check / damage rolls in the tray |
| `r` | death-save roll |
| `t` | cycle damage type on an attack row |
| `shift-r` | swap a prepared spell for another you know |
| `/` | picker: add spells, items, feats by search |
| `w` | jump any row to its Wiki entry |
| `shift-d` | delete a granted row; `n` add a custom one |
| `e` | rename (Basic tab only); `ctrl-s` save; `ctrl-z` / `ctrl-shift-z` undo / redo |

### Leveling up

`+` opens the level-up overlay and walks the steps the plan cannot decide
for you:

1. **HP** — `r` rolls the die, `f` takes the fixed average, both plus your
   CON modifier (the racial bump included). `enter` advances.
2. **Subclass** — only when the level is the class's archetype level. `j`/`k`
   pick from the class's traditions; the list is filtered by race
   prerequisite, so a human is never offered the Battlerager path.
3. **Confirm** — `enter` applies. `esc` at any point cancels the whole level.

If the level grants an ASI, the level does not apply until that choice is
made: the feat picker opens with an ASI row at the top (pick a feat instead,
or take the ASI row), and the ASI menu takes `j`/`k` to move between scores,
`h`/`l` to bump (up to +2 total, and the 20 cap counts your racial score),
`r` to reset, `enter` to apply.

`-` steps the selected class entry down one (never below 1) and revokes
exactly what that level granted — HP, ASI bumps, features — read off the
per-level ledger. A pre-ledger sheet has nothing to revoke and the status
line says so. The Planner's `-` is different: it peels the last level off
the whole sequence, and an entry that reaches 0 drops out.

## The Workshop tab — the Planner

The Workshop has three sub-tabs, cycled with `[` `]`: **Planner** (live),
**Inspector** (provenance tree and linter — a placeholder that says so), and
**Staging** (what-ifs and prep loadouts — same). Everything below is the
Planner.

The Planner is spec-first character planning: it loads the open sheet's
`BuildSpec` (reconstructing one if the sheet predates specs — the status line
says when it's doing that), and lets you fork a **branch**, edit it, and
re-execute the whole build to see what would change. Nothing touches the
sheet until you commit.

| key | what |
|---|---|
| `f` | fork the current spec into a branch |
| `+` `=` / `-` | raise / lower the branch's level in the focused class |
| `j` `k` | move the rail cursor (the rail follows the branch while one is open) |
| `a` | make the cursor level an ASI; repeat presses cycle which ability gets the +2 |
| `t` | swap that ASI for a feat; repeat presses cycle through the corpus's feats (prereq violations surface when you re-execute, naming what's wrong) |
| `s` | cycle the cursor level's class entry through its subclass options |
| `r` | re-execute the branch on the background executor (the view shows a computing state; the GUI thread never builds) |
| `c` / `d` | commit the branch to the sheet (one undo snapshot there) / discard it |
| `x` / `shift-x` | pin the sheet's current state as an assertion file / clear it |

The diff panel shows the branch against the sheet field-by-field — the same
output the CLI suite prints — so a multiclass experiment answers "what do I
give up and where" before you spend the level.

### Assertions (regression pins for your characters)

`x` writes `<sheet-stem>-expect.json` beside the sheet file: HP total,
scores, AC, languages, spells, feats, skills, proficiencies, meters, and
per-level grants. The planner's assertion line then re-checks the sheet on
every load — green means the pin holds, red names the first broken
expectation. This is the same file format the CLI suite uses, so a pin made
in the GUI is verifiable from the command line and vice versa.

## The Wiki tab

The full rules corpus (SRD + your packs + your library + campaign notes via
the Shale bridge — see `docs/campaign-notes.md`).

| key | what |
|---|---|
| `j` `k` | walk entries; `[` `]` walk the kind rail (Spells, Feats, Features, Items…) |
| `i` | insert/edit mode: type into the detail fields to write a library entry (or amend one); `esc` leaves it, `ctrl-s` saves |
| `tab` | hop between the search bar and the filter (DSL) bar |
| `f2` | add the selected entry to the open sheet (some kinds — races, classes — don't go on a sheet and say so) |
| `p` | pin an entry; `r` record a ruling against it (`ctrl-s` writes it) |

The filter bar speaks the same grammar as `blackletter_cli wiki query`.

## The Dungeon tab

A 28mm-ready map editor for the campaign folder (`ctrl-,` / `ctrl-.` cycle
dungeons). `?` prints the full list in-app; the shape of it:

| key | what |
|---|---|
| `h j k l y u b n` | move the cursor 8-way; `shift` + those selects the door that way |
| `d` + direction | place a door (auto-creates the room); `d` + `,` `.` stairs |
| `t` `s` `c` `^L` | door: trap / secret / open / lock DC |
| `t s c x e o` | room: trap / secret / searched / exit / enemies / loot |
| `space` | party here; `shift-T` jump to the party; `g` jump to the entrance |
| `p` / `shift-P` | route party→cursor / cursor→entrance |
| `,` `.` `[` `]` | switch floors; `^=` `^-` zoom, `=0` reset and center |
| `enter` / `shift-O` | rename a room / edit its notes |
| `delete` | remove the selected door (or the cursor's room) |
| `ctrl-z` `ctrl-s` | undo / save |

## The CLI: builds, suites, and regression testing

```
blackletter_cli build spec.json --pack ~/my/corpus --seed 42 --out sheet.json
```

`build` runs the same engine the wizard runs: it validates the spec against
the corpus (prereqs, counts, prompts), rolls deterministic HP from `--seed`,
and fails loudly on anything illegal.

The **suite** is the DM's regression harness. Keep a directory of spec files;
each gets a sibling `<stem>-expect.json` pin:

```
blackletter_cli build specs/ --pack A --pack B --seed 42 --suite --coverage
blackletter_cli build specs/ --pack A --pack B --seed 42 --suite --write-expect   # re-pin
```

Any corpus or rules change that shifts a build's output fails the suite with
a field-by-field diff instead of silently changing your characters.
`--coverage` additionally fails if any subclass/feat/race/subrace in the
corpus is exercised by no spec.

Other verbs worth knowing: `ledger` (per-level grant breakdown of a sheet),
`diff` (two sheets, field-by-field), `lookup` / `spells` / `skills` /
`prompts` (corpus questions, exact candidate indexes included), `wiki`
(the GUI's filter DSL from the shell), `print` (human dump of a sheet),
`check` (validate a pack or JSON against the typed structs),
`template` / `pack-template` / `schema` (starter files), `house-rules`
(validate override files), `mcp` (serve the corpus to agents).

## Agents

`blackletter_cli mcp --pack A --library lib.json` serves the corpus over
stdio MCP: `wiki_query`, `wiki_show`, `lookup`, `spells`, `skills`, plus
library write tools. `--vault <dir>` adds the read-only campaign-notes tools
(`campaign_query`, `campaign_show`); `--sheet <file>` attaches a character
for the state-shaped tools (`slot_status`, `can_cast`, `companion_status`)
and for the wiki's `owned:` / `eligible:` lenses, and is re-read on every
call, so the app's autosaves show up immediately. That's what gives a
local assistant the same ground truth the app shows — see `docs/library.md`
for the scraping contract.
