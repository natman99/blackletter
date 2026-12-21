# Character Workshop — roadmap plan

**Goal:** grow the Workshop tab (ctrl-4, `15fd7c8`) from "the wizard's new home" into an IDE for character builds: theorycraft on reproducible `BuildSpec`s, inspect every grant's provenance, stage what-ifs without touching the live sheet, and run the math the table actually argues about.

**Positioning (settled):** the Workshop is an **off-table theorycrafting and staging surface**. It may read anything; it mutates the live sheet only through an explicit *commit* (which goes through one undo snapshot, same as level-up today). The Sheet tab stays the single source of table truth. No fifth global tab for now — Workshop gets internal sub-tabs (`[`/`]` walk them, matching the wizard's step chords), and the "Forge" ideas stay CLI/MCP-first (the agent already authors via `library_add`; a GUI pack editor is a maybe-never).

**No in-app LLM, ever.** Agent review stays out of the app: the agent reads sheets/specs with `blackletter_cli` and answers over MCP. Where a feature below says "MCP value," that means *exposing the engine's answer as a tool*, not calling a model.

---

## What already exists (verified 2026-12-04)

| Asset | Where | Workshop use |
| --- | --- | --- |
| Reproducible `BuildSpec` + execute | `blackletter_types/src/build/{mod,execute,validate}.rs` | the planner's data model — a build is a spec, not a form |
| Per-level ledger + expect-diff | `blackletter_cli/src/ledger.rs` (`diff(c, e)`) | level scrubber + assertions |
| Sheet-vs-sheet diff | `blackletter_cli/src/suite.rs:124`, `Command::Diff` | A/B branch compare |
| `--suite` / `--expect` | `blackletter_cli/src/suite.rs`, main.rs | build regression, pinned assertions |
| Grant resolution | `Character::modifiers()` (`sheet/mod.rs:347`), `sheet/grant.rs`, `sheet/source/` | provenance tree/timeline |
| Level-up plan + view | `sheet/levelup.rs`, `blackletter/src/levelup_view.rs` | workshop mode #2 (re-host from scrim overlay) |
| Rhai (feature-gated) | `#[cfg(feature = "rhai")]` across sheet types | scratchpad + scripted rotations |
| Spell-slot math incl. multiclass | `sheet/spell_slots.rs` | planner slot-jump display |
| Turn-legality checks | MCP `cast_sequence` / `slot_status` / `concentration_check` | turn sequencer (engine side exists) |
| Workshop tab | `root.rs` `Mode::Workshop` | the shell: focus model, empty state, draft survival |
| Provenance tracking plan | `.hermes/plans/2026-11-27_195500-provenance-tracking.md` | feeds the grant inspector |

Standing constraints (unchanged): headless-first engine; framework-free crates; lean dependencies; GUI tests never read external files; every phase ends green at `test + clippy + fmt`; committed code never references paths outside the repo.

---

## Reconciled feature map

The two brainstorm dumps overlapped heavily; merged rows note what folded into what.

### 1. Planner (sub-tab A) — spec-first, 1–20

- **Level scrubber.** Horizontal rail over the ledger: scrub 1→20, see sheet state at each milestone; grants, ASIs, feats, and spell-slot jumps highlighted at their level; multiclass entry gates flagged where unmet. *(scrubber + ledger view merged)*
- **A/B branches + live diff.** Fork the current spec into ephemeral branches (War Caster vs +2 CON at 8; Paladin 6/Sorc 2 vs Paladin 8); render the existing diff machinery side-by-side, deltas only (AC, HP, saves, slots); commit the winner or discard. *(absorbs "declarative spec view" — editing a branch's spec JSON re-resolves the whole 1–20 with broken downstream choices flagged inline)*
- **Prerequisite radar.** Reachable classes/subclasses/feats with *near-misses* ("1 STR from Heavy Armor Master", "13 CHA for a Warlock dip") so ASIs plan two levels ahead. *(absorbs my multiclass planner — the slot math is the same engine call)*
- **Build assertions.** Pin invariants (`ac >= 19`, `has_spell("Counterspell")`) to a character; they ride the existing `--expect` format and turn red in the status bar when any edit breaks them. *(GUI surface for machinery that already exists)*

### 2. Inspector (sub-tab B) — where everything comes from

- **Grant tree + timeline (one feature, not two).** Click any derived number (AC, initiative, a skill, a save) → expand the `modifiers()` chain that produced it: base, race, feature, item, condition — each node `w`-jumpable to its wiki entry. The same data rendered as a **per-level timeline**: "level 4: subclass X, feat Y (house-rule retrained)". Forgetting where a bonus comes from is the #1 table dispute; this kills it. *(merges external "provenance/grant tree" with my "build provenance timeline" — one data source, two views)*
- **Character linter ("Clippy for 5e").** Static audit over sheet + corpus: unmet prereqs, spell-count violations, concentration jams (N of M prepared spells compete), shutdown sensitivity (% of kit bricked by Silence / blindness / antimagic), mono-element and single-save spellbooks, hand/component legality (weapon + shield + War Caster → which spells need an object interaction, and the exact free sequence). *(merges my "validation panel" with the external kit-bottleneck audit — same pass)*
- **Off-turn reaction matrix.** Every reaction on the sheet grouped by trigger ("enemy moves", "ally hit", "spell within 60 ft"). Cheap, table-facing, lives as a Sheet pop-over later.
- **Vision/lighting bands.** Bright/dim/darkness distance bands from darkvision, Devil's Sight, torches, Skulker — with the silent penalties (dim-light −5 passive) spelled out. Corpus + senses math, no new engine subsystem.

### 3. Staging (sub-tab C) — what-ifs that never touch the sheet

- **What-if toggles.** One mechanism: a scratch copy of the character with toggleable overlays — hypothetical magic items (attunement pressure 3/3, carrying capacity), conditions/buffs (Poisoned, Bless, Haste, Exhaustion 2 → saves/AC/speed/`can_cast` shifts). *(merges external "attunement & gear sandbox" + "condition & buff stress tester" + my "loadout editor" — all three are `modifiers()` overlays on a scratch sheet)*
- **Named prep loadouts.** Save/swap whole configurations — *Dungeon Crawl*, *Social Intrigue*, *Boss Fight* — bundling prepared spells, equipped gear, active invocations. Diff two loadouts to see what utility you're trading before the long rest. A loadout is a named bundle of the toggles above; commit applies one to the live sheet (undo snapshot). **Explicitly requested — keep in early phases.**
- **Turn sequencer.** Queue Action/Bonus/Reaction against the existing legality checks (bonus-action spellcasting rule, concentration conflicts) — the engine side already answers this over MCP (`cast_sequence`); the GUI is a board, not a new engine.

### 4. Crucible (sub-tab D) — combat math

- **DPR & save DC distributions.** Exact closed-form attack/save distributions (they're binomial — no Monte Carlo needed for single attacks; keep MC only for multi-round rotations) across AC 10–25 / save ±12; mark crossover points (where −5/+10 goes negative-EV, where Hex beats Bless).
- **Concentration & panic matrix.** Incoming-damage input → exact odds of holding concentration / staying conscious / death-overflow, with Shield / Absorb Elements / War Caster / Lucky / Aura of Protection toggles (reuses the staging overlay mechanism).
- **Attrition curve.** 6-encounter/2-short-rest pacing against slots, hit dice, and class meters (`sheet/meter.rs` exists: ki, rage, superiority, sorcery) → which encounter runs dry. Nova-vs-sustain is one attrition comparison, not a separate feature. *(folded in)*
- **Rhai scratchpad.** Split pane against the live scratch sheet for feature-interaction tests and custom rotation snippets; output pinnable as a read-only metric card. The scratchpad is also how Crucible rotations get defined — one scripting surface, not two.

### 5. Workshop modes (not a sub-tab)

- **Level-up mode.** Re-host `levelup_view` from scrim overlay into the tab (it's already step-shaped; the scrim/focus hacks die in the move). Party bench: campaign dir already lists characters — bench view (level/class/HP/AC/saves) + bulk "level the party" falls out of the mode.
- **Draft persistence.** Save wizard drafts into the campaign (`drafts/`, same guard-rail voice: unreadable ⇒ ignored, never repaired) so a draft survives restarts, not just tab switches.

### Parked (deliberately)

- **Logistics** (container tree, drop-pack, restock manifests, downtime crafting): sheet/campaign scope, not workshop scope; revisit when the sheet gets an inventory overhaul. Drop-pack *toggle* may later ride the staging overlay.
- **Minion/form bench**: needs a stat-block-as-character model first; valuable but its own plan.
- **GUI homebrew editor**: the agent authors via `library_add` + watcher already; a GUI editor duplicates that.
- **Party coverage matrix**: cheap and DM-valuable — but it's a *campaign* view; ship it as an MCP/CLI tool first (`blackletter_cli coverage`), GUI later if it earns one.
- **Agent review**: out by ruling; CLI + MCP give the agent everything it needs.

---

## MCP value multipliers

Features that become much stronger exposed as tools (engine answers, agent does the talking):

1. `lint` — agent audits every character in the campaign after a corpus/house-rule edit ("your homebrew broke Wash's multiclass prereq").
2. `grants <stat>` — provenance as a query: "where does Aldric's +3 initiative come from?" answered from the same tree the Inspector draws.
3. `dpr` / `panic` — table questions mid-session without opening the GUI.
4. `loadout apply <name>` — agent preps the session's loadout before play.
5. `coverage` — party QA (the parked GUI feature's first home).

These ride the existing `blackletter_cli`/MCP server; each is a thin wrapper over the same engine calls the GUI draws from — build the engine call once, surface it twice.

---

## Phasing

**Phase 1 — Planner slice (the vertical slice).** Scrubber + A/B diff + assertions, no Crucible, no linter:
1. Workshop sub-tab frame (`[`/`]` walk sub-tabs; Planner/Inspector/Staging placeholders). ✅
2. Load the open character's `BuildSpec` + ledger; render the 1–20 rail with per-level grant highlights (ledger data already exists per level). ✅
3. Branch model: fork spec in memory, edit a level's choices, re-execute via `build/execute.rs`, flag downstream breakage with valid options (validate.rs already produces these errors). ✅ (2026-12-05: rail cursor `j/k`; `a` ASI w/ ability cycling, `t` ASI→feat w/ feat cycling, `s` subclass cycling; `r` re-executes on the background executor with a visible computing state)
4. Side-by-side delta view reusing `suite::diff` field-by-field output; commit-branch button → one undo snapshot on the sheet. ✅
5. Assertions: `<stem>-expect.json` pin/unpin from the GUI; status-bar red line on break (diff() already formats mismatches). ✅ (2026-12-05: `x`/`shift-x`; the Expect format moved into the engine — `blackletter_types::build::expect` — so the CLI suite and the GUI share one implementation. Committed `35241a4`.)

**Phase 2 — Inspector.** Grant tree (modifiers() chain → wiki `w` jumps) + per-level timeline view; then the linter pass (prereqs/counts first, kit-bottleneck audits second).

**Phase 3 — Staging + loadouts.** Scratch-sheet overlay mechanism; item/condition toggles; named loadouts (save/swap/diff/commit); turn sequencer board over the existing legality checks.

**Phase 4 — Crucible.** Closed-form distributions first; panic matrix reusing staging overlays; attrition over `meter.rs`; Rhai scratchpad last (it's the rotation-definition layer for the rest).

**Phase 5 — Modes.** Level-up re-host into the tab; draft persistence; party bench.

Each phase ends green at the standard gates and gets a live-shot pass for anything focus/render-related (the harness doesn't reproduce focus races — see skill notes).

---

## Risks & open questions

- **Spec coverage:** RESOLVED (2026-12-05, `713b654` + `7d78058`). `build::execute::spec_from_sheet` reconstructs a spec from any sheet whose `spec` field is empty (pre-`713b654` saves, imported sheets), unwinding ASI bumps from score bases so rebuilds don't double-count ability increases. The Planner flags the fallback with a `reconstructed` marker and the status line "spec reconstructed from the sheet — treat the rebuild as a theory" — reconstruction recovers a spec that rebuilds *a* matching character, not necessarily one that reproduces hand-edits made outside the level-up flow. That caveat is the honest limit, not a hole.
- **Ledger completeness:** scrubber assumes per-level snapshots exist for levels 1–20; verify the ledger covers retroactive levels for pre-existing characters.
- **Diff noise:** field-by-field diff of two branches will flood on HP/slots churn — the delta view needs a "meaningful changes" filter (AC, saves, slots, features) before it's usable.
- **Distribution vs Monte Carlo:** keep single-attack math exact (binomial); reserve MC for multi-round rotations, and cap trials so the GUI never blocks (background executor).
- **Sub-tab chords:** `[`/`]` are wizard step keys — fine in Workshop mode (different key context), but the tray must show the sub-tab hint.
