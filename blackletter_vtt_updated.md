# Blackletter Table — Master Technical Specification & Build Plan (v2.1)

> v2.1 integrates `blackletter_vtt/blackletter_table_vtt_addendum_ledgerslip_spec.md`
> (comparative VTT analysis: Roll20, Foundry, FG, Beyond, GME, Tableplop, TTS,
> TaleSpire, Let's Role, Role): Clipboard Slabs, Ledger Clocks, quick-play
> ergonomics, `.blmod` bundles, and the unified `LedgerSlip` system. The addendum
> file remains the detailed reference; this master plan is authoritative where
> they differ (resolved deltas are marked *(v2.1)*).

## 1. Product Vision & Core Principles

**Blackletter Table** is a local-first, bring-your-own-content, self-hostable 5e Virtual Tabletop and integrated architectural map drafter built in Rust and Bevy 0.20, sharing its rules engine and design language with Blackletter. It scales seamlessly from a zero-network Discord screen share to an always-on multiplayer server without forcing DMs or players into subscription ecosystems.

### Core UX Invariants ("Aircraft HUD, Not a Video Game")

* **Soft warnings, never hard locks:** Movement over speed, spent spell slots, and action-economy conflicts surface as visual badges or amber path colors, never disabled buttons. The sole hard lock is optional wall collision for players to prevent accidental fog spoilers.
* **Preview and stage, never silently mutate:** Damage, AoE hazards, and resource deductions follow a **Compute → Preview → One-Key Commit** loop so 5e interrupt windows (*Shield*, *Silvery Barbs*, resistances) are never bypassed.
* **No focus-stealing modals:** Concentration DCs, expiring zones, and roll requests appear as non-blocking action chips on the HUD or status rail.
* **Unstructured escape hatches & universal undo:** Every derived stat accepts inline overrides; every state mutation is an atomic command on a server-backed undo stack (`u`).
* **Asymmetric friction:** Players get gentle guardrails and zero-install browser access; DMs get noclip god mode, raw number editing, and one-key overrides.

### Four-Tool Ecosystem Boundaries

| Tool | Role | Owns | Explicitly Excludes |
| --- | --- | --- | --- |
| **`blackletter_types` + `blackletter_server`** | Authoritative Core | 5e rules/grant graph, corpus packs, SQLite WAL state, permission projection, Rhai table scripts, HTTP/WS/`iroh`/MCP endpoints. | Rendering, UI layout, prose editing. |
| **Bevy VTT (`blackletter_vtt`)** | Live Spatial Table & Map Drafter | Dual-screen rendering, Laser-Cut Draft Mode, `.wesl` SDF/fog/grading shaders, 5-ft tactical maps, AoE zones, pathfinding, encounter staging, combat log, whispers, permission masks. | Multi-tab character building, long-form Markdown editing. |
| **Blackletter (GPUI)** | Character & Corpus Workbench | Full character sheets, Workshop `BuildSpec` branching/diffing, Wiki DSL, `Staging`/`Inspector` prep, live 2-way combat sync. | Tactical battlemaps, fog shaders. |
| **Shale (GPUI)** | Canonical Lore Vault | Campaign Markdown vault, room/NPC/faction graph, block refs (`^id`), `.shq` queries, live window driving via `.shale/mcp.lock`, hunk-by-hunk review of agent edits. | Initiative, statblocks, battlemaps. |
| **Calmwater (GPUI)** | DM Co-Pilot & Malleable Brain | Hybrid local/frontier AI assistance over MCP, post-session compaction of VTT event logs into Shale pending edits, pop-out Rhai campaign widgets. | Authoritative combat state, canonical lore storage.

 |

---

## 2. Visual Identity & Design Language ("The Typeset Ledger")

Blackletter Table extends Blackletter's locked visual grammar directly onto the 2D tactical canvas: precision over ornament, zero soft shadows, zero painted textures, zero motion, and hierarchy driven purely by hairline rules, controlled surface stepping, and tabular typography (**Allo Variable** for body, **JetBrains Mono** for coordinates, stats, and keycaps).

### 2.1 Shared Theme Crate (`blackletter_theme`)

Extract Blackletter's three WCAG AA-verified palettes—**Slate**, **Gold** (Charcoal & Gold), and **Light** (Iron-Gall Ink & Vellum)—into a UI-agnostic crate with `From` adapters for GPUI (`gpui::Hsla`), Bevy 0.20 (`bevy::color::Color` / `LinearRgba`), and CSS variables for `blackletter_web`. Extend `Palette` with four map-specific tokens governed by the same contrast test suite:

* `wall_ink`: Architectural wall stroke (`#1c1a17` ink in `Light`, tuned light charcoal/ivory in `Gold`/`Slate`).
* `hatch_ink`: Lower-alpha stroke for optional crosshatching and elevation hachures.
* `fog_unexplored` / `fog_explored`: Opaque void and explored-shroud fills (`bg` in dark themes; warm dark charcoal `#3a352e` in `Light` so fog boundaries remain unmistakable on paper).
* `light_warm`: Soft torch/brazier tint derived from `accent_hover` for `.uvtt` dynamic light radii.

### 2.2 Signature Native Style: Laser-Cut 2.1D + Strict Rubrication

* **Laser-Cut Architecture:** Keep the camera strictly top-down orthographic 2D for pure grid honesty, but extrude walls upward by a crisp uniform 4–6px architectural cap using two flat matte surface steps (`raised` top face outlined by a hairline cut edge, darker vertical bevel face beneath—zero fuzzy drop shadows). Render stairs, pillars, and elevation tiers as stacked matte cardstock layers with fine hairline hachure ticks along drop-offs.
* **Strict Rubrication:** Drafted floors, walls, and vector props stay monochrome ink and surface steps. Color enters the canvas *exclusively* through the locked semantic vocabulary: `accent` gold for active turn, selection, interactive doors, and pins; `danger` for hostiles/hazards; `arcane` for active spells; `party` for PCs; `warn` for concentration and difficult terrain.


* **The Drafting-Table Frame:** Zero-gutter docked panes with 1px `border` dividers, pinned JetBrains Mono coordinate rails (`A B C` / `01 02 03`), a 40% `border()` dot grid inside rooms, and crisp architectural dimension lines (`|<--- 30 ft --->|`) during movement or AoE measurement.


* **Flat Cased Overlays & Redacted Fog:** AoE templates render as 15%-alpha semantic tints with a 1px solid border. Unexplored fog renders as solid `fog_unexplored` (no blurry smoke), explored-but-unseen terrain steps down to `room_fill_visited`, and the DM screen draws a 1px `accent` survey contour along the exact player sight boundary.



### 2.3 Seamless Compatibility With Imported Maps

* **Museum-Mat Chrome:** Docked hairline panes and pinned coordinate rails frame full-color imported maps cleanly without competing visual ornaments.
* **1px Cartographic Casings:** Tactical paths, token rings, and AoE borders carry a 1px solid `bg` outer knock-out stroke (no drop shadows), and floating readouts (`30 ft`, `CONC`, `AC 18`) sit inside solid `surface_alt` pills with a 1px `border_strong` rule so overlays stay legible over busy painted textures.
* **Non-Destructive Quad Grading:** Every imported map quad exposes a per-scene 3-mode `.wesl` grading toggle without modifying source files:
1. `Original` — untouched source artwork.
2. `Tactical Mute` — dials back saturation (~20–25%) and compresses highlights so tokens and AoEs pop off busy painted terrain.
3. `Ink Plate` — remaps luminance directly into the active `Palette` (`bg` → `room_fill` → `text`), converting black-and-white Dyson or scanned book maps into native Charcoal & Gold or Vellum Light in one click.



---

## 3. Workspace & Crate Architecture

```text
workspace/
├── blackletter_theme/      # NEW: UI-agnostic Palette + MapTokens + WCAG contrast tests
├── blackletter_types/      # Upgraded headless 5e engine (tactical metadata, sync revisions, visibility)
├── blackletter_dungeon/    # Existing macro room-as-tile exploration graph (+ tactical_link)
├── blackletter_map/        # NEW: Pure-Rust CSG floor carver (i_overlay), SDF baker, .uvtt/Donjon/Watabou I/O
├── blackletter_protocol/   # NEW: Serde wire contract (ClientCommand, ServerMessage, Projection)
├── blackletter_table/      # NEW: Headless VTT state machine, 3D A* pathfinder, permissions, Rhai host
├── blackletter_server/     # NEW: Single-writer actor loop, SQLite WAL, axum HTTP/WS, iroh P2P, MCP
├── blackletter_web/        # NEW: Sub-100KB HTML5 Canvas/SVG player client (embedded via rust-embed)
├── blackletter_vtt/        # NEW: Native Bevy 0.20 tabletop + Draft Mode (pure bevy_ui/widgets/feathers)
├── blackletter/            # Existing GPUI character workbench (live WS sync + Staging/Inspector)
└── blackletter_cli/        # Existing CLI (pack-manifest, encounter-check, `serve` headless daemon)

```

### Three-Tier Deployment Ladder

All frontends talk to one `TableBackend` trait:

1. **Local / Discord Stream (Default):** `blackletter_vtt` embeds `blackletter_server` in-process and opens two OS windows—DM Cockpit (`RenderLayers::layer(0).with(1)`) and Player Window (`RenderLayers::layer(0)`)—for HDMI TV output or Discord window capture.
2. **Session Host:** Embedded `axum` HTTP/WS server (`rust-embed` web client) + optional `iroh` 1.0 P2P endpoint, with zero-config browser sharing via Cloudflare Quick Tunnel (`cloudflared tunnel --url http://localhost:8080`).
3. **Always-On Daemon (`blackletter_cli serve`):** Headless server with zero Bevy renderer dependencies for out-of-session Blackletter sheet editing, Workshop planning, and campaign Wiki browsing.

---

## 4. Core Subsystems Specification

### 4.1 Concurrency, Live Sync & Zero-Data-Loss Guarantees

* **Single-Writer Actor Loop:** `TableState` is owned exclusively (`&mut TableState`) by one dedicated task—never `Arc<RwLock<_>>`. All inputs (WS clients, `iroh` peers, local Bevy DM actions, Blackletter GPUI sync, corpus reloads) enter a bounded `tokio::sync::mpsc` channel, execute serially, commit to disk, and fan out `StateDelta`s via `tokio::sync::broadcast`.
* **Idempotency Keys (`op_id: Uuid`):** Every `ClientCommand` carries a client-generated `op_id` checked against a bounded per-session ring buffer so reconnect retries never double-apply damage or spell slots.
* **Split Revisions (Live Two-Way Blackletter Sync):**
* `combat_revision`: Mutated via commutative semantic deltas (`AdjustHp { delta }`, `SetTempHp`, `SpendSlot`, `ToggleCondition`, `UseConsumable`). Full sheet JSON is never sent during combat.
* `build_revision`: Structural edits (Workshop `BuildSpec` commits, inventory/feat edits) use Compare-and-Swap (`expected_build_revision`). Mismatches reject cleanly and return current state for Blackletter's field-by-field diff.


* **Crash-Safe Persistence:** Every accepted command writes an immutable row (`seq`, `op_id`, `payload`) to **SQLite in WAL mode** before broadcasting. Periodic human-readable JSON exports to the campaign folder use atomic `write(.tmp) → fsync → rename → fsync(dir)`.
* **Immutable Corpus Hot-Reload:** Disk edits to `<campaign root>/corpus` are parsed, validated, and Rhai-compiled into an `Arc<CorpusBundle>` on a background task. Validation failures abort without touching live state; successes submit `Command::SwapCorpus(Arc<CorpusBundle>)` between commands.
* **Transactional Rhai Execution:** State-mutating scripts run strictly on `blackletter_server` with `set_max_operations` and call-depth watchdogs, emitting a `Vec<TableMutation>` batch that discards atomically on error.

### 4.2 Rigid Permission, Deception & Projection Engine

Every observable field resolves `(Viewer, Target, FieldKey) -> FieldPolicy<T>` (`Hidden`, `Exact`, `Coarse`, `Frozen(T)`, `Decoy(T)`).

* **Zero-Leak Wire Invariant:** `Decoy(42)` and `Exact` (when true value is 42) serialize to identical wire enums (`HpView::Number(42)`). No `is_decoy` metadata crosses the network, and combat log entries filter through the same `Viewer` projection so damage math never leaks masked HP.
* **5-Tier Specificity Cascade:** Table Default → Scene/Encounter Policy → Target Actor Override → Active Effect/Mask (or dynamic Rhai predicate) → Pairwise Rule (`Viewer -> Target`).
* **DM Ergonomics:** Inline masked readouts (`7/42 [decoy: 42/42]`) and hotkey `V` for instant **View-As Preview** (`DM / PublicScreen / Player A / Player B`).

### 4.3 Integrated Draft Mode & `.wesl` Shader Pipeline

* **Macro-to-Micro Bridge:** `blackletter_dungeon` stays a room-as-tile exploration graph. Rooms hold an optional `tactical_link` (standalone battlemap or floor-wide camera bookmark), support one-key **"Seed Room"** generation with pre-punched doors matching macro exits, and receive automatic enemy/loot clear write-backs after combat.
* **30-Second Improv Flow (`InputMode::Draft`):**
* **Boolean Floor Carving (`i_overlay`):** Drag rooms/corridors/polygons to union walkable floor space; hold `Alt` to subtract pillars, alcoves, or caves. The outer perimeter *is* the `.uvtt` wall polyline.
* **Single-Key Brushes:** `r` Room (live `30 × 20 ft` readout), `c` Corridor (`[`/`]` width 5/10/15 ft), `p` Polygon/Cave, `d` Portal Snap (`Tab` cycles Door / Double / Window-Portcullis / Secret / Archway), `z` Zone Paint, `i` Eyedropper.
* **Snap & Zero-Export Play:** 5-ft grid snap default (`Ctrl` for 2.5-ft/freeform); `Esc` exits straight to `TableNormal`, immediately baking walls into fog, A* collision, and cover raycasts.
* **Clipboard Slabs (`bl-slab:`) *(v2.1)*:** One `MapSlab` primitive in `blackletter_map` unifies prop prefabs, copy-paste, and reusable room libraries: floor CSG ops, wall/door edge overrides, vector stamps, point lights, `Zone`s, and optional Layer 1 encounter anchors, all relative to a grid-snapped `(0, 0)` origin. `Ctrl+Shift+C`/`Ctrl+Shift+V` round-trips a compressed base64 `bl-slab:...` string (Discord-shareable); the identical struct saves as readable JSON/TOML under `<campaign>/templates/`. Pasting renders a live monochrome ghost; committing unions overlapping floors and snaps flush walls/doors. Doors tagged as `Connector`s enable edge-to-edge snapping and let the dungeon generator pull custom templates. *(v2.1 resolution: while a slab ghost is armed, `r` rotates 90° and `f` mirrors — the brush keys are suspended for that transient placement state, keeping the modal `InputMode` contract intact.)*
* **Treasure-Coupled Templates *(v2.1)*:** Templates may bundle optional `LootParcel`/`NoteSlip` seeds (see §4.6) that drop into the DM Staging Pile when the room is stamped.


* **Deep Prep & Decoration Tools:**
* **Drafting Power Tools:** Spline/Path tool (roads, rivers, fences, cliffs), Wall-Snap Auto-Rotation for props, Smart Scatter Brush (randomized rotation/scale + spacing), reusable Prefabs/Clusters, X/Y/radial Symmetry mode, Layer Locking, Elevation Contours (`±ft` feeding 3D A* and one-way ledges), multi-floor Onion-Skinning (20% ghost below), and auto-fading Overhead roof/canopy polygons.
* **Tactical Vector Stamps (~60–100 duotone SVGs):** Auto-recolor with the active `Palette` and carry optional tactical presets—pillars/statues auto-attach `TerrainWall` + Cover; braziers/sconces auto-attach `.uvtt` point lights; tables/rubble auto-tag `DifficultTerrain` + Half Cover; stairs link to other floors. Plus BYO local PNG/WebP stamp and tracing-underlay support.
* **Dynamic States & Starters:** Toggleable **Phase Layers / Map Variants** (e.g., Intact vs. Collapsed Bridge, updating both visuals and A* live), Global Ambient Light dial (`Daylight` / `Dusk` / `Night` / `Pitch Black`), built-in parameterized dungeon/cave generator, **Donjon & Watabou JSON importers**, and auto-incrementing Room Number stamps (`01`, `4B`) bindable to Shale `^id` blocks.
* **Universal I/O:** Full `.uvtt` / `.dd2vtt` / `.df2vtt` import & export, Crop/Region export box, and **Tiled 1-Inch = 5-ft Printer-Friendly PDF Export** using Iron-Gall Ink & Vellum.


* **Zero-Idle `.wesl` Shader Pipeline:**
* CSG floor polygons bake into an `R16Float` SDF texture (~8 px/tile, updated via sub-ms CPU EDT on dirty bounds) + an optional `R8Uint` tile-metadata texture (4 bits `FloorStyle`, 4 bits `elevation_ft`).
* `draft_map.wesl` renders Laser-Cut 2.1D walls, 1px `fwidth`-crisp dot grids, and elevation hachures in one quad pass (with optional alternate shader modes like Crosshatch if desired) and **zero `time` uniforms**, keeping GPU usage at 0% at rest under `WinitSettings::desktop_app()`.
* `fog_of_war.wesl` samples one shared `R8Unorm` fog mask across two quads (`Layer 0` solid/shroud vs. `Layer 1` `scrim` + 1px `accent` boundary contour), supporting **Shared Manual** (default), **Party Union LoS**, and **Per-Player LoS**.



### 4.4 Tactical Rules, Encounters, Dice & Table Flow

* **Spatial `Zone`s & `EffectLink`s:** Parametric shapes (auto-populated from corpus `area_of_effect`) or painted masks, parentable to tokens for moving auras, bound via `EffectLink` to `Concentration` or `Status` for automatic DC prompts and one-key teardown.
* **Weighted 3D A* & Cover:** Configurable diagonals (`5-5-5`, `5-10-5`, Euclidean), non-stacking difficult terrain, $\Delta z$ elevation, corner-to-corner Half (+2) / Three-Quarters (+5) cover raycasts, and live movement hazard rollups (`30 ft • 3× 2d4 piercing`).
* **Spatial Encounter Presets:** Built via the `wiki` DSL, staged on `Layer 1` with live party-aware math (CR/XP + action economy + lethality checks) and inline overrides; one key Activates initiative and reveals to `Layer 0`.
* **Optional/Physical Dice & Right-Click Reactions:** Every `RollSpec` supports Digital RNG, Physical Raw-Die Face, Physical Final Total, or Announce-Only. DMs get non-blocking `RollRequest` chips (hidden DCs), silent `RollAs` PC checks, and a pinned **DM Passive Strip**. Right-clicking a `RollCard` opens a context menu of valid `RollTrigger` reactions (*Silvery Barbs*, *Cutting Words*, *Flash of Genius*, *Lucky*), validated server-side against `reactions_remaining`, 3D range, sightline, and slots—with Legal / Rule Blocker / Pending DM states.
* **Communication:** Campaign-configurable whispers (badged, never on `PublicScreen`), language-gated messages/handouts, Contested Check cards, tile Pings, DM Camera Pull, and ephemeral whiteboard drawings.
* **Ledger Clocks *(v2.1)*:** Native 4/6/8/12-segment progress rings (flat hairline rules, `accent`/`warn` fills) on the HUD rail for ritual countdowns, alarm levels, and chases. Completing the final segment fires a one-line Rhai hook: a Phase Layer swap (*Dry* → *Flooded*), a Silent slip update (§4.6), or a staged `Layer 1` encounter activation. Clock state lives in `blackletter_table` (commutative delta, same as everything else).
* **Quick-Play Ergonomics *(v2.1)*:** One-key token light toggle (`L`: torch/lantern/light spell, LoS + `.uvtt` lighting recompute on the spot); a numeric action bar (`1–9`) pinning frequent rolls, spells, or Rhai macros; and the anonymous X-Card/Pause on a dedicated key (`h` — halt; `/` stays pure search, and the web client shows a literal on-screen X button for touch). A non-blocking alert chip straight to the DM from native and web clients.

### 4.5 Corpus Sync, Rhai, Open Assets & Bevy UI

* **Hash-First Corpus Sync:** Server partitions `<campaign root>/corpus` into `Public` vs. `DmOnly`/`Unlockable` packs hashed with `blake3`, serving missing packs over HTTP (`GET /corpus/<hash>.json.zst`) and pushing live `CorpusPatch` unlocks.
* **Rhai Superpowers:** Live DM `:` REPL, scripted traps/lair actions (`on_enter`, `on_round_start`, `on_interact`), dynamic permission predicates, and portable `house_rules.rhai` packs.
* **Open-Licensed Starter Bundle:** Ship `game-icons.net` (CC-BY 3.0) SVGs for conditions, AoEs, and fallback monster tokens, plus a small CC-BY/CC0 demo pack (Dyson Logos maps, CC-BY SRD starter tokens, Kenney CC0 props, and sample `.uvtt` test fixtures) while leaving paid/personal-use libraries strictly in the user's BYO campaign folder.
* **Bevy 0.20 Keyboard-Native UI:** Built strictly on `bevy_ui` + `bevy_ui_widgets` + `bevy_feathers` with modal `InputMode`/`InputFocus` routing (`TableNormal`, `Draft`, `TextInsert`, `CommandPalette`, `MeasureAoE`, `FogBrush`), fixed collapsible drawers (no docking), capped `/` search results (top 50), windowed combat log (last ~100 cards), explicit clipboard yank (`y`), and `cargo-dist` cross-platform releases.


### 4.6 The `LedgerSlip` System (Notes, Items, Loot & Decks) *(v2.1)*

One tactile object — flat `surface_alt` cards, 1px `border_strong` hairline, title header, semantic tags (`DRACONIC`, `DECOY`, `IMAGE`, `DECK`) — carries notes, items, loot caches, and card decks on DM `Layer 1`. No document browser inside Bevy. Full detail: `blackletter_vtt/blackletter_table_vtt_addendum_ledgerslip_spec.md`; the shape:

* **Payloads:** `Note { source: ShaleBlock | AdHoc, language_gate }`, `Item { item_ref, qty, identified, decoy_view }`, `LootParcel { items, coins, claim_mode }`, `Deck { cards, draw_mode }` (shuffled clue/rumor/loot pools — Tarokka, Deck of Many Things).
* **DM Staging Pile & delivery:** corner stack on the DM canvas; drag onto a token or initiative portrait to deliver/grant (via `combat_revision` delta); ghost drop zones `[ ALL PLAYERS ]` (through `FieldPolicy` + language gates) and `[ PUBLIC SCREEN ]` (read-only modal on `Layer 0`); `LootParcel` drop-on-map spawns a monochrome chest marker that adjacent players click to claim. Delivered slips carry recipient pips (`A`, `B`, `ALL`, `PUBLIC`).
* **Random distribution:** deal *N* to one PC (drag or right-click → Deal Random), round-robin unique deals to the party, shuffle/peek/draw with or without replacement, remaining-count badge (`7/12`). Every dealt card becomes a normal tracked slip (full `FieldPolicy`, gating, `Retract`).
* **Dual-channel updates:** every mutation carries an `UpdateNotice` — `Silent` (payload swap, zero toast/pip: "The Living Tome"), `Subtle` (unread pip only), `Announced { force_open }` (HUD chip + optional modal). Rubricated revisions highlight newly revealed lines (`accent`/`danger`); players keep a personal **Marginalia** column that never touches the DM's canonical text.
* **Instant Retract (kill-switch):** `HandoutCommand::Retract { slip_id, target}` → WAL + `HandoutRetracted` broadcast; every client closes open modals, purges the cached payload, removes the ledger entry, and reverses granted item deltas. The slip stays in the pile for flag fixes and re-send.
* **Persistent player inboxes:** receipt state binds to the authenticated `PlayerId`, not the connection: `(player_id, slip_id, delivered_at_seq, last_read_rev, unread)` + notification history in SQLite WAL; `SessionHydrate` restores slips/unreads/pending chips on reconnect; `AckRead` clears pips across VTT and Blackletter GPUI.
* **Player journals:** received handouts (read-only, live), personal notebooks (Player + DM visible by default, badged, one-click party share), shared party journals (Quest Log / Loot Ledger / NPC Tracker) synced as CRDTs (`yrs` native, `yjs` web, update logs in WAL — offline typing merges cleanly). Flattened to `<campaign>/journals/*.md` (atomic temp-fsync-rename) for Calmwater's post-session compaction.

**Shale sync rides the existing bridge, not a new one *(v2.1 resolution)*:** the addendum's "headless `shale-core` watcher" is replaced by the established Shale contract (`docs/campaign-notes.md`): Shale owns the vault's data plane and maintains `<vault>/.shale/shale.db`; `blackletter_types::campaign::CampaignIndex` is the one read-only reader (rusqlite, `query_only`, schema-version-gated, empty-layer-on-any-problem). The server's auto-staging is a poll of that index — the `props` table already stores arbitrary frontmatter keys generically, so `vtt_handout: true / scene: crypt-4b / language: draconic / update_channel: silent` are one `SELECT note, value FROM props WHERE key = 'vtt_handout'` away; the bridge gains a props accessor, not a second reader. Diffing `(path, modified_at)` rows detects saves; note bodies come from the `.md` files exactly as the wiki view reads them. Staging state stays in server WAL — nothing ever writes to the vault.

**The live-update loop is the corpus reloader's twin *(v2.1)*:** `blackletter_server/src/reload.rs` already establishes the pattern — a background poller, never on the actor loop, cheap no-op checks, mutations submitted through the single-writer. Handout staging copies it exactly:

* **Poll (~1–2s, background task):** reload the campaign layer (short-lived `query_only` connection per the bridge contract) and diff two queries against the last snapshot — `props WHERE key = 'vtt_handout'` (the staged set) and `notes(path, modified_at)` (saves). New row → stage a slip; bumped `modified_at` → patch it; vanished row or vanished prop → unstage, and if already delivered, emit `Retract`.
* **Content from the file, never the DB:** the index stores no bodies; re-read the `.md` via the bridge's `body()` (frontmatter stripped) *after* seeing the `modified_at` bump — Shale indexes after the save completes, so the file is already final. Block-scoped slips (`crypt-f2.md#^room-4b`) extract the `^block-id` text from that body; the index has no blocks table and needs none at note sizes.
* **Per-line diffing is ours:** the DB says *that* a note changed, not *what lines*. The server keeps the last-staged payload in WAL, diffs old payload vs. new body on each patch — feeding the rubricated-revision highlights and the `Silent`/`Subtle`/`Announced` channel choice.
* **Delivery stays in the actor loop:** the poller only submits `TableMutation`s (stage/patch/retract), same as `Command::SwapCorpus` — WAL, `op_id` dedup, and broadcast come free.
* **Accepted costs:** polling latency (Shale's index delay + interval — fine for handouts, same trade the corpus reloader made); a stale index when Shale isn't running shows the last-indexed state (the empty-layer contract covers the degenerate cases).
* **Props behavior — verified against Shale's source (`crates/core/src/db/index.rs`, `frontmatter.rs`):** every frontmatter key gets a `props` row (`for prop in &note.props` inserts all of them, not a whitelist); keys are stored *exactly as authored* (case kept, no folding — so the note must spell `vtt_handout` exactly, and the bridge query should match case-insensitively or the vocabulary doc should pin the spelling); scalars carry `ordinal = NULL`, list items get per-item ordinals (so `language: [draconic, infernal]` is two rows); bools store as `"true"/"false"` text with `kind = 'bool'`; nested/unreadable structures still get a row (`kind = 'nested'`, indexed for the census, never rewritten). Shale's `SCHEMA_VERSION` is 7 — matching the bridge's pinned version.

---

## 5. Phased Implementation Plan

### Phase 0: Shared Theme & Core Upgrades (`blackletter_theme`, `blackletter_types`, `blackletter_dungeon`)

* Extract `blackletter_theme` with `Slate`/`Gold`/`Light`, `MapTokens`, WCAG AA contrast gates, and GPUI/Bevy adapters.
* Add normalized `area_of_effect`, round-normalized `duration`, `zone_tags`, `roll_triggers`, stable UUIDs, split `combat_revision`/`build_revision`, `unidentified`/decoy item views, `visibility` corpus tags, `blake3` manifests, and token defaults to `blackletter_types`.
* Add `tactical_link` pointers to `blackletter_dungeon`.
* **Exit Gate:** Existing Blackletter GPUI app and `blackletter_cli --suite` pass with zero regressions and verified contrast tests.

### Phase 1: Headless Engine & Map Compiler (`blackletter_map`, `blackletter_protocol`, `blackletter_table`, `blackletter_server`)

* Build `blackletter_map` with `i_overlay` CSG floor carving, sub-ms CPU SDF baking, `.uvtt`/`.dd2vtt`/`.df2vtt` import & export, and Donjon/Watabou importers.
* Implement `TableState`, `Zone`/`EffectLink`, 5-tier `FieldPolicy` projection, 3D weighted A* + cover raycasts, single-writer actor loop, `op_id` deduplication, SQLite WAL event log, atomic JSON export, and `Arc<CorpusBundle>` off-loop hot-reload.
* **`MapSlab` codec *(v2.1)*:** the slab struct (floor CSG ops, wall/door edge overrides, stamps, lights, zones, Layer 1 anchors, `Connector`-tagged doors) plus its compressed base64 `bl-slab:` text codec and JSON/TOML disk form, headless and round-trip tested.
* **Exit Gate:** `proptest` simulation suite proves zero lost updates, zero duplicate ops, zero decoy wire leaks, and deterministic SQLite WAL state replay.

### Phase 2: Dual-Window Bevy VTT & Laser-Cut Draft Mode (Local / Discord Stream MVP)

* Stand up `blackletter_vtt` on Bevy 0.20 (`WinitSettings::desktop_app()`, dual OS windows on `RenderLayers` `0+1` and `0`, modal `InputMode` routing, pinned JetBrains Mono coordinate rails, and bottom hotkey tray).
* Implement `draft_map.wesl` (Laser-Cut 2.1D walls + 40% dot grid + elevation hachures), `fog_of_war.wesl` (dual-screen mask + 1px gold DM contour), and the 3-mode imported-map grading shader (`Original`, `Tactical Mute`, `Ink Plate`).
* Wire core Draft Mode brushes (`r`/`c`/`p`/`d`/`z`), token movement with live A* distance/hazard preview, pings, camera pull, and universal undo (`u`).
* **Slab paste in Draft Mode *(v2.1)*:** `Ctrl+Shift+C`/`Ctrl+Shift+V` ghost placement (`r` rotate / `f` mirror while armed), floor union + flush wall/door snapping on commit.
* **One-key token light toggle (`L`) *(v2.1)*.**
* **Exit Gate:** Playable end-to-end local/Discord-stream session with live Laser-Cut improv drafting, `.uvtt` import, and spoiler-free Player Window output.

### Phase 3: Encounters, Zones, Dice, Reactions & Deep Draft Polish

* Build Layer 1 Encounter Presets with party-aware math, inline overrides, and one-key activation.
* Wire corpus-driven AoE brushes, moving token auras, `EffectLink` concentration prompts/teardown, optional/physical dice, Roll Requests, `RollAs`, DM Passive Strip, right-click `RollCard` reactions (*Silvery Barbs*, etc.), and `FieldPolicy`/`Decoy` UI with `V` View-As preview.
* Add Draft Mode deep-prep tools: Spline Paths, Wall-Snap Auto-Rotation, Smart Scatter, Prefabs, Symmetry mode, Phase Layers, Onion-Skinning, Tactical Vector Stamps, and Tiled 1-Inch PDF export.
* **Saved Room Templates *(v2.1)*:** `<campaign>/templates/` library (the `MapSlab` JSON/TOML form), `/` picker, `Connector` edge-to-edge snapping, generator pulls, and treasure-coupled `LootParcel`/`NoteSlip` seeds that drop into the Staging Pile on stamp.
* **Ledger Clocks + numeric action bar *(v2.1)*:** `Clock` state (commutative segment deltas) + Rhai completion hooks in `blackletter_table`; HUD rings and the `1–9` action bar in `blackletter_vtt`.
* **`LedgerSlip` core (§4.6) *(v2.1)*:** slip payloads, DM Staging Pile, drag-to-deliver, ghost drop zones, `LootParcel` map markers + claim flow, `Deck` shuffle/deal, dual-channel `UpdateNotice`, Instant Retract, and the Shale frontmatter auto-stager (poll of the existing read-only `CampaignIndex` bridge + a props accessor — no new Shale reader). Improv stickies (`Shift+N`) and paste-to-spawn (`Ctrl+V`).
* **Exit Gate:** Full combat encounter featuring *Spike Growth* hazards, concentration tracking, decoy HP masking, right-click *Silvery Barbs*, and a live Phase Layer terrain swap — plus a dealt-from deck, a clock-triggered Phase swap, and a retracted handout leaving no client cache.

### Phase 4: Networking, Thin Web Client & Two-Way Blackletter Sync

* Expose `axum` HTTP/WS server with bearer-token auth, strict sheet ACLs, `CorpusManifest` hash sync, whispers, and language-gated chat.
* Build and embed `blackletter_web` (HTML5 Canvas/SVG player view using synced `blackletter_theme` CSS tokens) via `rust-embed`.
* Add live WebSocket sync, one-key Roll/Cast bridge, and `Staging`/`Inspector` Workshop sub-tabs to Blackletter (GPUI), plus `blackletter_cli serve`.
* **Player-side slip persistence *(v2.1)*:** `PlayerId`-bound inbox + notification history in WAL, `SessionHydrate`/`AckRead`, and the Handout Ledger tray in the VTT.
* **Journal Tab + CRDT party journals *(v2.1)*:** standard (non-vim) editor in Blackletter GPUI and `blackletter_web`; `yrs`/`yjs` shared journals with WAL-persisted update logs; periodic flatten to `<campaign>/journals/*.md` for Calmwater compaction.
* **Touch-friendly `blackletter_web` + X-Card button *(v2.1)*:** phone/tablet layout for at-the-table players; the anonymous X-Card/Pause (`h` native, literal on-screen X button on web) as a DM alert chip in both clients.
* **Exit Gate:** Remote browser player, native Blackletter GPUI player, and DM Bevy host stay synchronized live with zero silent overwrites — including a slip delivered offline and hydrated on reconnect.

### Phase 5: Rhai Superpowers, Shale/Calmwater Bridges & Distribution

* Wire transactional Rhai execution into `blackletter_server` for the `:` REPL, traps/lair actions, dynamic permission predicates, and `house_rules.rhai`.
* Connect DM Map Pins and auto-numbered rooms to Shale over `.shale/mcp.lock` (jumping directly to `^id` blocks) and expose `blackletter_server` MCP endpoints so Calmwater can read live encounters, stage prep to `Layer 1`, and compact session event logs into Shale's pending-edit queue.
* **Portable Adventure Bundles (`.blmod`) *(v2.1)*:** single export/import archive (via `blackletter_cli`) bundling the `blackletter_dungeon` graph, linked `.uvtt`/Draft scenes, room templates, Layer 1 encounters, and local corpus overrides.
* **Session Folio PDF *(v2.1)*:** Iron-Gall Ink & Vellum tiled 1-inch = 5-ft battlemat PDFs paired with delivered handouts and flattened party journals into one archival zine export.

* Add `iroh` 1.0 P2P transport, Party Union / Per-Player LoS fog modes, and `cargo-dist` GitHub Release automation.
* **Exit Gate:** Cross-platform releases build on tag; full four-tool session runs seamlessly across Bevy VTT, Shale, Blackletter, and Calmwater.
