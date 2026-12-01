# Blackletter Wiki Tab Implementation Plan (merged v2)

> **For Hermes:** Use subagent-driven-development skill to implement this plan task-by-task.

**Goal:** A third top-level tab ("Wiki") that browses and richly filters every reference entry blackletter knows about (spells, feats, features, items, magic items, races, classes, subclasses, backgrounds, traits, conditions, skills, rule sections — SRD corpus + campaign pack + custom library), with cross-links, **full-GUI faceted filtering (clickable value chips — the primary interface; an optional query DSL mirrors it for power users)**, class 1–20 progression matrices, sheet-aware eligibility with non-mutating effect previews, and the same headless engine exposed through `blackletter_cli` for agents.

**Architecture (merged):** Headless-first, three layers.
1. **Engine (`blackletter_types::wiki`)** — `WikiIndex::build(&Corpus, &Library)` precomputes, once per corpus change: typed `WikiEntry` refs (never flattened into lossy docs), search haystacks, a typed `FacetBag` per row (facets extracted at build time — filtering is field access, not per-keystroke string parsing), and the forward/back link graph. `WikiFilter` is the single typed AST for filtering; the query DSL (`kind:spell class:wizard level:<=3 conc:no "fire"`) is its textual syntax, parsed and printed bidirectionally so DSL tokens and facet chips stay in sync. GPUI, CLI, and later MCP/agents query this one engine.
2. **GUI (`blackletter/src/wiki_view/`)** — three-pane keyboard-first workspace: kind rail, DSL bar + facet chips + results list, detail pane (statblock or 1–20 class matrix). `Mode::Wiki` tab.
3. **Glue** — `w` on a sheet row opens the matching entry (kind+name match; sheet types carry no corpus index yet); `a` adds a wiki entry to the open sheet via the existing `apply_pick` import path; `owned:`/`eligible:` lenses and a non-mutating `Modifiers` delta preview against the live sheet.

**Tech stack:** Rust 2024, gpui (Zed tag v1.25.3), `blackletter_types` corpus/library/grant types, clap (already a CLI dep). No new crates.

**Worktree:** this plan lives in `~/Documents/Coding/Rust/blackletter-wiki` (branch `feature/wiki`, CoW-cloned `target/` so builds are warm while the other agent works in `main`). The `5e-database` symlink here is dev-only — never `git add -A` in a worktree (skill pitfall: gitignore's `5e-database/` doesn't match the symlink).

---

## Merge notes (v1 plan × `~/Downloads/blackletter_wiki_system_architecture.html`)

**Adopted from the HTML spec:** engine-first `WikiIndex` with precomputed facet bags and link graph; the `key:value` query DSL with bidirectional chip sync — **demoted to an optional power-user layer by user ruling (2026-12-01): the GUI facet UI is the primary interface; text filters are hard for most users to learn, so every filter must be fully reachable by mouse/chips alone and the DSL must never be required**; weighted field ranking (name > tags > desc); `ClassProgressionView` 1–20 matrix with subclass overlay + compare column + class header block + spell-list pivot; `eligible:`/`owned:` sheet lenses; non-mutating `Modifiers` delta preview (verified: `sheet/grant.rs:133` `Modifiers`, `Character::modifiers()` at `sheet/mod.rs:347`); pin-and-compare tray; saved queries as plain-text files; `blackletter_cli wiki query/show --json` agent bridge; layer-tagged IDs (`Srd(Edition) | Pack | Custom` — the HTML missed the `custom:` library layer that already exists in-repo).

**Kept from v1 (gaps in the HTML spec):** exact gpui wiring and the repo's hard-won pitfalls (the HTML's `Tab` navigation key is invalid on this stack — tab cannot be cleanly rebound, use `[`/`]`); `w`/`a` routing through the existing `WeakEntity<RootView>` + `apply_pick`; the Phase-A corpus tables the HTML only name-drops (magic items/skills/rule sections are vendored but unparsed); session `StoredMode` alias discipline; tray-legend-only + keyboard-first rulings; edition-tagging data rule; live-check checklist phase; digit-cycle facet UX (HTML has mouse chips only).

**Rejected/deferred with reason:** inverted bitsets + trigram fuzzy — the corpus is ~1.1k rows; linear scan over precomputed facet bags is microseconds (their own funnel says ~1,500 docs). Documented as the scaling path, not built. Virtualized list — same reason. Hover-popover peek modal from the sheet — deferred; `w`-jump is the requirement, and `Space w` chords don't fit this app's single-key culture (`Space` is already ToggleRow). File-watcher hot-reload — the repo rebuilds the effective corpus on campaign open (`refresh_campaign_corpus`); the wiki index rebuilds there, no watcher.

---

## Current context / assumptions

Verified against the code at 475f90b:

- **Tabs**: `RootView::tab()` (`blackletter/src/root.rs:729-743`) over `Mode { Sheet, Dungeon }` (`root.rs:48-53`); center render match `root.rs:784-809`; chords `ctrl-1`/`ctrl-2` at `root.rs:37-38`. Session persists `StoredMode` (`blackletter/src/session.rs`) — silent-parse-reset pitfall (8524bce): keep old variants' serde spellings, update `From<StoredMode> for Mode` in lockstep.
- **Corpus** (`blackletter_types/src/database/corpus.rs`): 13 parsed tables (spells 319, feats 1, features 407, equipment 237, races 9, subraces 4, classes 12, subclasses 12, backgrounds 1, traits 38, conditions 15, levels 290, equipment-categories 39) with by-index accessors. **Vendored but unparsed:** `5e-SRD-Magic-Items.json` (362), `5e-SRD-Skills.json` (18), `5e-SRD-Rule-Sections.json` (33). Layering: base SRD → system pack (`~/.config/blackletter/corpus`) → campaign pack (`<campaign>/corpus`), campaign wins on duplicate index (`merge_dir`, `corpus.rs:142`).
- **Filtering today**: picker `refilter()` (`blackletter/src/picker.rs:198-224`) — token-AND over lowercase haystack, name-prefix ranked first. `picker.rs::srd_rows` (269+) already composes the meta lines the wiki reuses.
- **Sheet rows carry no corpus index**: `sheet::Spell` etc. have `name` + `source: Option<Source>`; `apply_pick` (`sheet_view/mod.rs:1996`, private) imports by corpus index or `custom:<name>`. Sheet→wiki matching is kind+name (case-insensitive, hyphen-folded), Library fallback. `index: Option<String>` on sheet types = later provenance upgrade (open question, deferred).
- **Non-mutating effect engine exists**: `Modifiers` (`sheet/grant.rs:133-171`: ac, initiative, score/save/skill bonuses, proficiencies, resistances, meters, armor_bases, health_bonus_per_level…), `Modifiers::absorb(&dyn Grant)` (`:175`), `Character::modifiers()` folds features (`sheet/mod.rs:347`); equipped items contribute. Delta preview = clone character → absorb candidate grant → diff.
- **SheetView holds `root: WeakEntity<RootView>`** (`sheet_view/mod.rs:267`); free sheet keys `w`, `b` (checked against the `bind!` list, `sheet_view/mod.rs:84-126`).
- **Standing rulings:** keyboard-first (mouse is convenience); bottom tray is the ONLY hotkey legend, never shows dead keys; status bar is the only feedback channel; demand-driven frames, no UI-thread work.
- **gpui v1.25.3 lessons:** focus incoming entity BEFORE dropping the focused one; focused Field needs the full FieldOwner handler set; child overlays don't shield ancestors — swap contexts at the root while the DSL field owns printables; bind symbols as characters; tests spell `escape` not `esc`; `min_h_0` on every scroll-viewport ancestor; new actions need `actions!` + `KeyBinding` + `.on_action` all three; `tab` is not rebindable.

---

## Phase A — engine: finish the corpus tables

### Task A1: `MagicItem` database type
**Files:** Create `blackletter_types/src/database/magic_item.rs`; modify `database/mod.rs`.
Mirror the JSON (verified shape): `index`, `name`, `equipment_category: Reference`, `rarity: { name }`, `variants: Vec<Reference>`, `variant: bool`, `desc: Vec<String>`, `image: String` (serde default, may be absent). Derive `Debug, Clone, PartialEq` + serde/schemars; copy the exact container attrs from `item.rs`.
**Verify:** `cargo test -p blackletter_types` green.

### Task A2: `Skill` and `RuleSection` database types
**Files:** Create `database/skill.rs` (`index`, `name`, `desc: Vec<String>`, `ability_score: Reference` — verified JSON key is `ability_score`, not `ability`), `rule_section.rs` (`index`, `name`, `url`, `desc: String` — verified: ONE markdown blob per entry, not a vec; store raw, strip `#`/`**` at render).

### Task A3: load + index the three tables
**Files:** modify `database/corpus.rs`.
- New fields `magic_items: Vec<MagicItem>`, `skills: Vec<Skill>`, `rule_sections: Vec<RuleSection>`.
- Load in `Corpus::load` from the vendored filenames (same pattern as existing tables); index in `CorpusIndexes.by_index` so `has_index` and the pack `check` reference sweep see them.
- Accessors `magic_item()/skill()/rule_section()`; `merge_dir` upserts them like the rest (campaign rows win).

**Tests:** `load_vendored` → 362/18/33; `skill("acrobatics")`, `magic_item("adamantine-armor")`, `rule_section("the-order-of-combat")` resolve; pack dir overriding one magic-item index replaces it (existing merge harness).
**Commit:** `feat(corpus): parse magic items, skills, rule sections`

---

## Phase B — engine: the headless wiki index (all logic, no gpui)

### Task B1: identity + entry types
**Files:** Create `blackletter_types/src/wiki/mod.rs`, `wiki/entry.rs`; export from `lib.rs` under the `serde` feature gate (it borrows corpus rows, which are serde-gated).

```rust
pub enum WikiKind { Spell, Feat, Feature, Item, MagicItem, Race, Subrace,
    Class, Subclass, Background, Trait, Condition, Skill, RuleSection }

/// Provenance layer, edition-tagged (data rule: never mix editions untagged).
pub enum SourceLayer { Srd(Edition), Pack, Custom }

pub struct WikiId { pub kind: WikiKind, pub index: String, pub layer: SourceLayer }

/// One browsable row. Borrows the corpus where possible; library entries
/// borrow the Library (a custom spell *is* a sheet::Spell, no conversion).
pub enum WikiEntry<'a> {
    Spell(&'a DatabaseSpell), Feat(&'a DatabaseFeat), Feature(&'a DatabaseFeature),
    Item(&'a Equipment), MagicItem(&'a MagicItem), Race(&'a database::Race),
    Subrace(&'a DatabaseSubrace), Class(&'a DatabaseClass), Subclass(&'a DatabaseSubclass),
    Background(&'a Background), Trait(&'a DatabaseTrait), Condition(&'a database::Condition),
    Skill(&'a Skill), RuleSection(&'a RuleSection),
    CustomSpell(&'a crate::sheet::spells::Spell), /* …one per library table… */
}
```

Methods: `id()` (library rows get `custom:` index + `SourceLayer::Custom`), `name()`, `summary()` (one-line list subtitle — the picker's label recipe), `detail()` (desc paragraphs + meta lines; lift the exact meta strings from `picker.rs::srd_rows` into shared `meta_lines()` helpers so picker and wiki never drift).

### Task B2: `FacetBag` — facets precomputed at build time
**Files:** Create `wiki/facets.rs`.

Per-kind typed facet structs:
- **Spell**: level, school, class indexes, subclass indexes, concentration, ritual, casting-time bucket (Action|BonusAction|Reaction|Longer), components (V/S/M), costly-material flag, damage types, save score, attack-vs-save kind, AoE shape, range bucket (SelfTouch|<=60|>60), duration bucket (Instant|Concentration|Timed), healing flag.
- **Feat**: prereq abilities + min scores, has-structured-effects flag. **Feature**: class, subclass, level, parent, has-prereqs.
- **Item**: category, weapon category/range, armor category, properties, cost gp, weight lb, AC, damage type. **MagicItem**: rarity, attunement.
- **Race**: size, speed, ability bonuses. **Class**: hit die, saves, casting ability. **Subclass**: parent class. **Trait**: races. **Skill**: ability.

Bucket parsers (`"1 action"`→Action, `"1 minute"`→Longer, range `"Self"|"Touch"|"<N> feet"`→bucket) get their own unit tests **against the actual SRD strings pulled from `srd/2014/en/5e-SRD-Spells.json`** — never from memory.

### Task B3: `WikiIndex::build(&Corpus, &Library)`
**Files:** Create `wiki/index.rs`.

One pass producing `Vec<WikiRow { id, entry, hay: String, facets: FacetBag, links_out: Vec<WikiRef> }>` (doc-id = row index) plus `backlinks: HashMap<WikiRef, Vec<u32>>`. Links from the relationships the corpus encodes: spell→classes/subclasses that grant it (reverse scan `class_spell_list` / `subclass.spells`), damage type, save; feature→class/subclass/parent/children; feat→prereq abilities; item→category/properties; magic item→variants/category; race→traits/subraces; subrace→parent; class→subclasses + casting ability; subclass→parent + granted spells/features; trait→races; background→its feature; skill→ability; condition→keyword scan of spell/feature desc prose (the "condition graph"). Rebuild whenever the effective corpus changes (`RootView::refresh_campaign_corpus`) — ~1.1k rows, instant; no file watcher.
**Tests:** row counts per kind; fireball `links_out` include `classes/wizard`; backlink `conditions/blinded` ← `light` (verify prose against JSON); campaign-pack row shadows the same-index SRD row and records `layer = Pack`.

### Task B4: `WikiFilter` AST + predicates
**Files:** Create `wiki/filter.rs`.

```rust
#[derive(Clone, Default, PartialEq)]
pub struct WikiFilter {
    pub kind: Option<WikiKind>,        // None = All (cross-kind text search)
    pub text: String,                  // token-AND over hay (picker recipe)
    pub facets: FacetQuery,            // typed per-kind queries (mirrors FacetBag)
    pub sheet: Option<SheetLens>,      // owned:/eligible: (Phase G)
    pub sources: Vec<SourceLayer>,     // empty = any
}
```

`matches(&WikiIndex, doc, &filter)` — kind gate, token-AND, then typed facet conjunctions against the precomputed `FacetBag` (field access, no string parsing at query time). Ranking (stable sort): name-prefix 0, name-contains 1, index-contains 2, else 3 — weighted field order (name > tags > desc); no trigrams/bitsets at this size; inverted bitsets documented in-code as the post-5k-row scaling path.
**Tests:** per-facet include/exclude on real SRD rows (fireball: L3 evocation, 8d6 fire, Dex save, no conc, no ritual, 1 action; shield: reaction — verify against JSON first); query+facet AND; `kind=None` cross-kind.

### Task B5: query DSL — textual syntax for `WikiFilter`
**Files:** Create `wiki/dsl.rs`.

Grammar: whitespace-separated tokens; bare tokens → `text`; `key:value`, `key:<=N`, `key:N..M` map onto facet fields (`kind:spell class:wizard level:<=3 conc:no ritual:yes school:evocation dmg:fire dc:dex cast:bonus_action prereq:str13 rarity:rare attunement:no owned:yes eligible:me source:campaign`); quoted span → text. Unknown key → error naming valid keys + close candidates (the CLI's error philosophy). `parse(&str) -> Result<WikiFilter, DslError>` and `WikiFilter::print() -> String` — **round-trip property test**: `parse(print(f)) == f` for generated filters. This makes chip↔DSL sync (Task E2) trivial: chips mutate the AST, the bar re-prints it; typing parses into the same AST.
**Commit:** `feat(wiki): headless wiki index, facet bags, filter DSL`

---

## Phase C — the Wiki tab exists

### Task C1: `Mode::Wiki` + session persistence
**Files:** `blackletter/src/root.rs` (enum, `ModeWiki` action, `ctrl-3`, `on_mode_wiki`), `blackletter/src/session.rs` (`StoredMode::Wiki`; old variants keep their serde spellings — parse failure silently wipes the session).
`set_mode` (`root.rs:180-207`): Wiki branch → `ensure_wiki` → `window.focus(...)` **unconditionally** (the 2026-11-29 mouse-tab bug was exactly this).

### Task C2: `RootView.wiki: Option<Entity<WikiView>>` + `ensure_wiki`
Built with `corpus.clone()`, `library.clone()`, root backref (same shape as `sheet_view::build`). Corpus-scoped like the sheet: `open_campaign` (`root.rs:678-679`) also drops `self.wiki = None`; `refresh_campaign_corpus` triggers the wiki's `WikiIndex` rebuild.

### Task C3: tab bar + placeholder
Third `self.tab("Wiki", …)`; render-match arms for Wiki; empty state "Wiki — the SRD corpus was not found" when `corpus.is_none()`. The `tab()` click match (`root.rs:738-741`) becomes exhaustive over three labels (today everything-not-"Sheet" routes to Dungeon).
**Tests (TestAppContext):** `ctrl-3` switches + focuses; clicking the tab focuses (assert window focus is the wiki's); session round-trip; `mode_change_persists_to_the_session_file` extended.
**Commit:** `feat(wiki): Wiki mode tab, ctrl-3, session persistence`

---

## Phase D — WikiView: three-pane workspace

### Task D1: skeleton
**Files:** Create `blackletter/src/wiki_view/{mod.rs, list.rs, detail.rs}` — plain `div` rows like the picker, no custom paint v1.
Layout: left kind rail (All + 14 kinds with counts); center = DSL bar (`Field`) + facet chip rows + results list (`overflow_y_scroll`, `min_h_0` chain); right = detail pane. Bottom tray = context legend (list mode vs field mode differ — no dead keys).
`WIKI_CTX = "Wiki"`; `wiki_keys()` bound in `main.rs` next to the other key tables. Actions: `WikiUp/WikiDown` (+ `j`/`k` in list mode), `WikiFilterFocus` (`/`), `WikiClearQuery` (backspace), `WikiClearFacets` (`0`), `WikiCycleFacet1..9` (`1..9`), `WikiFollowLink1..9` (`shift-1..9`, Phase F), `WikiBack`/`WikiForward` (`b`/`shift-b`), `WikiPrevKind`/`WikiNextKind` (`[`/`]`), `WikiAddToSheet` (`a`, Phase G), `WikiPin` (`p`, Phase J).
**Critical (picker lesson):** while the DSL Field is focused, printables belong to the Field — render `FieldElement` at the view root when active, wire the FULL FieldOwner handler set (copy the picker's verbatim; `FieldBackspace/Delete/DeleteWordBack/Left/Right` are explicit on_actions; `field_key_actions!` alone is not enough), and gate printable-key actions on `!field_focused`.

### Task D2: list rendering
Row = summary line + kind badge (All mode) + source/edition badge; `text_ellipsis` + `nowrap`; real `ScrollHandle` + `scroll_to_item` (long lists; the sheet's `scrollable()` recipe applies).

### Task D3: detail pane
Name header, `kind · index · layer(edition)` line, meta lines from `WikiEntry::detail()`, desc paragraphs, spell `higher_level` block, feat prerequisite block. `Effect::Custom` prose renders fold-out style only (never double-print — check `Effect`'s `Display` before string-filtering, grant_rows lesson).
**Tests:** fixture corpus (or `Corpus::load_vendored()` — in-repo `srd/` is allowed); row counts per kind; selection movement; DSL text narrows rows; detail shows selected entry's name. Filter-text tests use `simulate_input` (picker lesson); bindings are character strings.
**Commit:** `feat(wiki): three-pane list + detail browser`

---

## Phase E — filtering UI: GUI chips (primary) ⇄ DSL (optional)

**User ruling (2026-12-01):** the GUI facet interface is the primary filter surface — complex text syntax is hard for most users to learn. Every filter must be fully settable by mouse alone; the DSL bar is a convenience mirror, never a gate.

### Task E1: clickable value chips (the primary surface)
Each facet group applicable to the current kind renders as a labeled row of **value chips** — every allowed value visible as its own chip, wrapping to multiple rows when long (schools, damage types, class lists):
- **Multi-select groups** (levels, schools, classes, damage types, components, properties, rarities…): click a chip to toggle membership; selected chips highlight; the group's `Any` chip (always first) clears it.
- **Tri-state groups** (concentration, ritual, attunement, has-save…): three chips `Any | Yes | No`, click to set.
- **Range groups** (cost ≤, weight ≤, min AC, min speed, level range): stepper chips (`−`/`+` by a sensible step; clicking the value opens the Field for an exact number).
- A `Clear all` chip at the top of the facet block resets every group.
Keyboard accelerators ride on top (list mode only): digit `N` cycles the Nth visible group (Any→v1→v2→…→Any; multi groups cycle membership), `0` clears all. Tray legend maps digits→groups live. Chips are `div().id().cursor_pointer().on_click(...)` — same click pattern as the tab bar/picker rows; gpui click handlers need no focus.

### Task E2: DSL bar as a mirror (optional)
The bar always shows the current filter printed from the AST (`WikiFilter::print`), so chip clicks visibly append `conc:no`-style tokens — users can *see* the syntax without being asked to learn it. Typing is optional power-user input, parsed on Enter/blur into the same AST; invalid tokens keep the last-good filter and the status bar names the bad token + valid keys (B5 errors). `/` focuses the bar; Esc leaves field mode without clearing; backspace in list mode clears the text.

### Task E3: kind rail
Click or `[`/`]` (Prev/NextKind — NOT tab, not rebindable on this stack; wiki has its own context so the sheet's `[`/`]` don't collide). Selecting a kind re-renders its facet set.
**Tests:** chip click toggles the AST value and re-ranks rows (drive the click handler in TestAppContext); digit-cycle state machine; typing `conc:no` lights the chip; bad token keeps last-good filter + status line; `Clear all` empties every group.
**Commit:** `feat(wiki): GUI facet chips as primary filter UI, DSL bar mirror`

---

## Phase F — cross-links, backlinks, history

### Task F1: link rows
Detail pane renders `links_out` + backlinks as numbered rows (1-9 visible; `.` paginates). `shift-<N>` follows link N; click works. Following pushes history.

### Task F2: back/forward
`Vec<WikiId>` + cursor; `b`/`shift-b` walk it (Shale jump-chain style). `w`-from-sheet pushes too, so `b` returns to where you were.
**Tests:** fireball links include wizard + `damage/fire`; backlink list on `conditions/blinded` includes `light`; follow→back→forward round-trip in TestAppContext.
**Commit:** `feat(wiki): cross-links, backlinks, jump history`

---

## Phase G — sheet ↔ wiki + sheet-aware lenses

### Task G1: `w` = open matching entry
**Files:** `sheet_view/mod.rs` (action `OpenWikiItem`, bind `"w"`), `root.rs` (`open_wiki_for(kind, name, …)`).
Routing by section (tray legend for Spells/Inventory/Features gains `w wiki`): Spells→Spell; Inventory→Item then MagicItem fallback; Features→Feature then Feat then Trait (grant rows are heterogeneous); Basic→race/subrace on the race row, class on `class_sel`.
Match: case-insensitive hyphen-folded name within the kind's tables (corpus first — pack rows already replaced same-index SRD rows — then Library by name). No match: status `no wiki entry for "<name>" — opened <kind> list`, wiki opens with kind selected + name in the bar (near-misses visible). Match: entry selected, detail shown, history pushed.
**Tests:** engine-built sheet fixture (never hand-write sheet JSON — skill rule); `w` on Magic Missile → mode Wiki, selection = that spell's index; custom library spell → `custom:` entry; no-match status line.

### Task G2: `a` = add wiki entry to the open sheet
`WikiAddToSheet` → root → new `pub(crate) SheetView::wiki_add(kind, index, cx)` wrapper over private `apply_pick` (`sheet_view/mod.rs:1996`, already routes corpus vs `custom:` and reports to status). Non-addable kinds (RuleSection/Skill/Condition) refused with a status line. No open sheet → status message.
**Tests:** wiki `a` on a spell grows the sheet's spell count; status names it.

### Task G3: `owned:` / `eligible:` lenses
Engine-side (`wiki/filter.rs`): `SheetLens` evaluated against a borrowed `&Character` — owned = on the sheet (spellbook/features/inventory); eligible = class spell list + slot level ≥ spell level, feat prereqs met, feature class/level reachable. UI: rail toggle + DSL tokens `owned:yes` / `eligible:me`. The view keeps a read-only `Character` snapshot refreshed on sheet switch — query-time borrow, no live coupling.
**Tests:** headless: wizard sheet → `eligible:me kind:spell` excludes cleric-only spells and above-slot-level spells; STR-15 fighter matches `prereq:str13` feats.
**Commit:** `feat(wiki): w-jump from sheet rows, add-to-sheet, owned/eligible lenses`

---

## Phase H — class & subclass 1–20 progression matrices

### Task H1: `ClassProgressionView` joiner (engine)
**Files:** Create `blackletter_types/src/wiki/progression.rs`.
Pre-joined at index build: per class, rows 1–20 merging `Levels.json` (PB, HP die, slot columns where present, ASI marks) with `level_features(class, level)` names; optional subclass overlay injecting subclass features at their unlock levels (read from data — e.g. champion at 3/7/10/15/18 — never hardcoded) plus subclass granted spells. Plain data output (`Vec<ProgressionRow>`), gpui-free.
**Tests:** all 12 SRD classes build 20 rows; wizard L1 row includes "Spellcasting: Wizard" (SRD feature names are qualified); champion overlay lands features at 3/7/10/15/18.

### Task H2: class detail page
Header block above the matrix: hit die, saving throws, proficiencies, starting-equipment `ChoiceOption` trees (reuse `database/options.rs` as prose), multiclass prereqs. Subclass switcher row (+ "none"); compare toggle adds a parallel subclass column. Spell-list pivot key `s`: rewrites the DSL bar to `kind:spell class:<slug>` (or subclass-expanded list). Matrix cells expand inline without losing scroll position.
**Commit:** `feat(wiki): 1-20 class progression matrices with subclass overlay`

---

## Phase I — non-mutating effect delta preview

### Task I1: `preview_delta(character, entry) -> Vec<DeltaLine>`
**Files:** engine `wiki/preview.rs`.
Clone the `Character`, build a transient grant from the wiki entry (pack feats with structured `effects`, library entries), `Modifiers::absorb` it, diff old vs new `Character::modifiers()` + effective scores/AC/max HP/initiative/speed/saves. Render in the detail pane as `AC 16 → 17`, `Initiative +2 → +7`, `STR 15 (+2) → 16 (+3)`. **Must not dirty sheet autosave** — pure function on a clone; the sheet view is never touched. SRD-prose-only feats (no structured effects) show "no mechanical effects modeled" rather than a fake delta.
**Tests:** Tough on a L4 sheet → max HP +8 line; Resilient(CON) → save +2 + score line; previewing leaves `save_if_dirty()` false.
**Commit:** `feat(wiki): dry-run feat/feature deltas against the active sheet`

---

## Phase J — pin/compare tray + saved queries

### Task J1: pin up to 3, aligned comparison
`p` pins the selected entry (max 3, FIFO); `shift-p` unpins. Comparison strip aligns rows horizontally per kind: spells → level/school/casting/range/duration/concentration/save/damage/scaling; feats → prereqs/effect summary; items → cost/AC/damage/weight/properties.

### Task J2: saved queries
Named `WikiFilter`s as plain JSON — user-level `$XDG_CONFIG_HOME/blackletter/queries.json` (session.rs path helper), campaign-level `<campaign>/queries.json` (campaign wins on name collision — same layering philosophy as corpus packs). Rail section "Saved"; `y` saves the current filter (name via Field), picking one applies it. `WikiFilter` derives serde (already serde-gated).
**Commit:** `feat(wiki): pin/compare tray and saved smart queries`

---

## Phase K — CLI bridge (the agent surface)

### Task K1: `blackletter_cli wiki query|show`
**Files:** `blackletter_cli/src/…` (follow the existing `lookup|spells|skills` subcommand shape).
`wiki query "<dsl>" [--json]` → ranked rows (id, name, summary, score); `wiki show <kind> <index> [--json]` → full entry incl. facets + links. Same engine as the GUI — deterministic output; DSL parse errors name valid keys/close candidates. `--pack <dir>` layers packs like `check`. This is the MCP/agent roadmap item: agents inspect exact SRD + campaign rules through the same filter DSL.
**Tests:** CLI integration tests via `CARGO_BIN_EXE_blackletter_cli`: `wiki query 'kind:spell class:wizard level:<=1 ritual:yes' --json` returns the expected SRD indexes; campaign pack override visible with `--pack`.
**Commit:** `feat(cli): wiki query/show subcommands over the headless engine`

---

## Phase L — badges + live check

### Task L1: source + edition badges
Every row/detail shows `SRD(2014)` | `pack` | `custom`. `Corpus` records pack-sourced indexes at merge time (`BTreeSet<String>` touched by `merge_dir`) so the layer tag is exact. Header shows the corpus edition; a future 2024 corpus is a separate tagged `Corpus`, never merged untagged (data rule).

### Task L2: live check (hand the user the checklist, don't grind screenshots)
`cargo build -p blackletter` FIRST (stale-binary pitfall), launch with `WAYLAND_DISPLAY=wayland-1 XDG_RUNTIME_DIR=/run/user/1000`, re-grep the niri window ID per launch. Numbered checklist:
1. Third tab "Wiki"; click and `ctrl-3` both focus it (keyboard works immediately after a mouse click).
2. Rail → Spells: 319 rows. Type `conc:no ritual:yes` → chips light up in sync; digits cycle level/school; `0` clears; a bad token keeps the last-good filter and the status names it.
3. Fireball detail: 8d6 fire, Dex save, higher-level block; links show wizard; `shift-1` follows; `b` returns.
4. Class page: Fighter 1–20 matrix; switch to Champion → accented rows at 3/7/10/15/18; `s` pivots the bar to `kind:spell class:fighter`; Wizard shows slot columns.
5. Sheet Spells tab, `w` on Magic Missile → wiki opens it; custom library spell → `custom:` entry; wiki `a` on a feat → Features tab gains it, status confirms.
6. With a sheet open: `eligible:me` filters spells to the class list; a structured-effects feat shows `AC 16 → 17`-style deltas; returning to the sheet shows it NOT dirty (no autosave write).
7. `p` pins three spells; comparison strip aligns rows.
8. Tray legend changes between list/field mode; never shows dead keys.
9. Restart: session restores Wiki mode; opening a campaign rebuilds the index (pack rows badge as `pack`).
10. `blackletter_cli wiki query 'kind:spell class:cleric level:<=1' --json` matches the GUI list.

---

## Risks, tradeoffs, open questions

- **Name matching (sheet→wiki) is fuzzy by design.** Pack rows could collide on name. Upgrade path: `index: Option<String>` on `sheet::Spell/Feature/Feat/Item` (serde default; picker/wizard set it at import) — **open question for the user:** add it now as part of G1 or defer to the provenance pass? Recommend defer; name matching suffices for v1.
- **`sheet_view/mod.rs` is 6,000 lines.** `w` touches only the action list, `bind!`, and one small handler; move to a helper module past ~40 lines.
- **DSL scope creep.** Grammar is `key:value` tokens + quoted text, nothing else — no booleans, no nesting, no fuzzy operators. `WikiFilter` is the AST; the DSL is print/parse only. A token that can't map to a facet is text.
- **Facet digits vs. the DSL field.** Digits cycle facets only in list mode; while the Field is focused they type. Tray legend states the mode (no-dead-keys ruling).
- **Rule-section desc is markdown** — strip `#`/`**` at render; no markdown crate.
- **Feats/backgrounds are SRD-thin (1 each).** The wiki makes that visible; that's the non-SRD pack workflow's cue, not a wiki bug.
- **Performance:** ~1.1k rows scanned per keystroke over precomputed facet bags = microseconds; ranking is a stable sort on rank keys. Inverted bitsets/virtualization documented as the post-5k-row path, not built.
- **Session compat:** `StoredMode::Wiki` must not break old session files (existing variants keep their serde spellings).
- **Delta-preview honesty:** covers only grants with structured `effects` (pack feats, library entries); prose-only SRD feats say so plainly.

---

## Ideas beyond this plan (follow-up candidates)

1. **Monsters** — `5e-SRD-Monsters.json` exists in the dev clone, not vendored/parsed; read-only stat-block view needs no engine model; later, encounter building from dungeon mode.
2. **2024 edition parity + diff** — dev clone has the 2024 SRD; load as a second tagged corpus, per-index diff view ("what changed in 2014's shield?"), gated by the edition-tagging rule.
3. **House-rule overlay** — roadmap item 3 (`Override { spell, field, value, source }`): the wiki page is where "what did WE rule" badges join to the corpus with doc_id citation.
4. **Roll buttons** — spell/weapon detail rolls into the sheet's dice tray (roll engine + tray both exist).
5. **Condition/damage-type hub pages** — the F1 backlink graph generalized into browsable hubs ("everything that blinds", "everything that grants fire resistance").
6. **GM loot tools** — 362 magic items with rarity/attunement filters already in-plan; random-by-rarity draw + loot-table export.
7. **Recents** — the jump-history stack doubles as a landing-page recents list.
8. **Inline peek popover from the sheet** — deferred from the HTML spec; revisit once `w`-jump proves out (needs its own context-swap design; `Space` is taken).
