# Blackletter Table — Master Technical Specification & Build Plan (v2.2)

> v2.1 integrates `blackletter_vtt/blackletter_table_vtt_addendum_ledgerslip_spec.md`
> (comparative VTT analysis: Roll20, Foundry, FG, Beyond, GME, Tableplop, TTS,
> TaleSpire, Let's Role, Role): Clipboard Slabs, Ledger Clocks, quick-play
> ergonomics, `.blmod` bundles, and the unified `LedgerSlip` system. The addendum
> file remains the detailed reference; this master plan is authoritative where
> they differ (resolved deltas are marked *(v2.1)*).
>
> v2.2 integrates `blackletter_vtt/blackletter_table_vtt_addendum_pgc_spec.md`
> (external reviewer pass: PGC/avatar upload security, Rhai-driven item &
> feature instance state, an agent-facing MCP surface, player personalization,
> dynamic perception + player callouts, out-of-combat scene modes and shop
> ledgers, semi-structured Shale card extraction, and the campaign/config
> folder architecture). The reviewer had not seen the codebase — exact code,
> type names, and key assignments in that file are indicative, not binding;
> reconciled deltas are marked *(v2.2)* and this plan stays authoritative.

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

*(Token reconciliation, 2026-12-23: the shipped `blackletter_theme` crate names differ from the design vocabulary above — design `warn` is `Palette::warning` in code (GPUI's helper fn is `warn()`); `wall_ink`/`hatch_ink`/`fog_unexplored`/`fog_explored`/`light_warm`/`room_fill_visited` are NOT crate fields — the shipped equivalents are `MapTokens::wall_dark`/`wall_light`, `hatch`, `fog`, `fog_dm_scrim`. The `L` light discs (32c5631) draw with a **hardcoded** warm tint `srgba(0.95, 0.80, 0.45)` in `mirror.rs::spawn_light_discs` — not a theme token at all, and `theme_cycle` can't re-skin them. When the four extra tokens land, add them to `Palette`/`MapTokens` with the WCAG gates, replace the hardcoded disc colors with `light_warm`, and treat the design names as the spec, the crate fields as the implementation.)*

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

### 4.7 Player-Generated Content (PGC) & Upload Pipeline *(v2.2)*

Binary uploads never touch the actor loop's bytes — they enter through the `axum` HTTP surface (Phase 4) as a **spawn_blocking sanitize → content-addressed commit → typed command** pipeline, the same off-loop shape as the corpus reloader:

* **Flow:** `POST /api/actors/:actor_id/avatar` behind the `PlayerId` bearer + actor-ownership ACL, `DefaultBodyLimit` 5 MB. Filename and `Content-Type` are ignored; magic-byte sniffing allow-lists PNG/JPEG/WebP only; `image::Limits` (4096×4096, 64 MiB alloc) guard decompression bombs; EXIF orientation applied, optional client `{x, y, size}` crop honored, resize to 256/512², **re-encode to WebP from raw pixels** (strips EXIF/GPS, malformed chunks, polyglot payloads). `blake3` of the re-encoded bytes names the file: atomic write to `<campaign>/assets/uploads/<hash>.webp`, then `SetActorAvatar { actor_id, asset_hash }` goes through the single-writer like any other command. Serving: `GET /assets/uploads/<hash>.webp` with `nosniff` + immutable cache headers.
* **Caps:** token avatars 256/512² WebP (1 active/actor); full portraits 512×768; 6–8 alternate-form hashes per character (Wild Shape/Familiar/Echo, one-click swap); journal images ≤1024px attached by `attachment_hash`; player `1–9` macros are declarative `RollSpec` only — never scripts; canvas strokes capped (256 points, count/TTL, rate limits).
* **Hard security invariants:** player SVGs are banned outright (stored-XSS/bearer theft; SVG stamps stay DM/corpus-side); web client strips raw HTML, kills `javascript:`/`data:` URIs, strict CSP; disk paths derive only from hex digests; per-`PlayerId` rate limits (5/min) + storage quotas (25–50 MB) + orphan-GC at startup/session end; campaign policy `player_uploads: Enabled | DmApproval | Disabled` and a one-click **`Reset to Monogram`** DM override.
* **Canvas integration:** uploads clip inside the standard flat semantic ring with the 1px `bg` casing; optional DM **`Rubricate Avatars`** toggle (luminance/desaturation shader pass) so full-color portraits harmonize with monochrome Laser-Cut maps — the same harmonization instinct as Ink Plate grading, applied to tokens.

### 4.8 Stateful Items & Features: Definition vs. Instance *(v2.2)*

The corpus stays immutable in `Arc<CorpusBundle>` (Rhai hook ASTs pre-compiled at load, per the existing hot-reload contract); mutable runtime state lives on **actor instances** in the server WAL as `ItemInstance { instance_id, def_id, equipped, attuned, charges: Option<ResourcePool>, charges_policy, custom_state: BTreeMap<String, StateEntry> }` plus an identical `FeatureState` map. *(v2.2 resolution: `def_id` follows the Phase 0 ID strategy — namespaced corpus slug (`pack:item:bag-of-holding`), not a fresh UUID; the instance's own `instance_id` is the UUID. `charges_policy` reuses the shipped `FieldPolicy` vocabulary (`Exact`/`Approx`/`Hidden`/`Decoy`/`Full` — the code's names, not the addendum's `Coarse`/`Frozen`), and `StateEntry` visibility is `DmOnly | OwnerVisible | Gated(SenseGate)` (§4.11).)*

* **`ResourcePool { current, max, recharge: ShortRest | LongRest | Dawn | Dusk | Manual }`** is first-class: charges render automatically as flat PipMeters everywhere (sheet, tooltip, roll cards).
* **Zero wire leakage for hidden state:** `DmOnly` (and failed `Gated`) keys are stripped in per-viewer projection; a mutation touching *only* hidden state still commits to WAL (audit + undo `u`) but **suppresses the player broadcast** — no empty `combat_revision` packet leaks timing/spoilers into DevTools. *(v2.2 refinement of the "every command broadcasts" rule: WAL write unconditional, broadcast conditional on the projected payload being non-empty for at least one viewer.)*
* **DM Inspector:** `DM ONLY` hairline badges, inline edit of charges/state, one-click visibility cycle (`DM Only → Gated → Owner`).
* Hooks (`on_use`, `on_hit`, `on_equip`, `on_attune`, `on_rest`, `on_dawn`) ride the Rhai surface in §4.5; the sandbox contract (read-only `ctx` snapshot + transactional `cmd` intent buffer, `Engine::new_raw` + `no_module`, operation/depth/size caps) lands with the Phase 5 Rhai wiring, bindings staying in `blackletter_scripting`. Rhai is strictly DM-authored; players trigger hooks through play, never submit scripts.

### 4.9 Dynamic Perception, Callouts & Tier-0 DM Overrides *(v2.2)*

* **`DiscoverySpec`** attaches to tokens, portals (secret doors), phase layers (illusory walls), zones, props, and NPC footnotes: `auto_reveal: Option<SenseGate>` + `callout_behavior` + `revealed_to: Vec<PlayerId>`. Perception axes: Truesight pierces `Decoy`; Blindsight/Tremorsense project `Approx`-grade radar markers (size + tile, no identity); Investigation/Insight/Arcana-style passives reveal seams, footnotes, and zone lore; concentration detection spells (*Detect Magic*, *Divine Sense*, *See Invisibility*) draw flat 1px `arcane`/`warn` halos that clear with concentration; Survival reveals tag-gated track overlays.
* **Callout (`C`, shift of the camera-pull key):** anything visible *only* to me via a personal policy match shows a dashed `accent` hairline + **`ONLY YOU`** hover pill (with source: `PASSIVE 17`, `DETECT MAGIC`). `[ Call Out to Party ]` / `[ Point Out to Ally ▾ ]` fires my Heraldic Ping and runs `CalloutBehavior`: `ShareExact` (traps/secret doors/mundane hidden foes), `DropGhostMarker` (round-stamped LKP marker for invisible/sense-only intel), `ShareFootnoteOnly` (Ledger card to party log), `DmApprove` (non-blocking chip first). Silenced actors get a `warn` badge, not a lock — soft-warning invariant. *(v2.2 resolution, corrected 2026-12-23: the current input path reads `ButtonInput<KeyCode>`, which fires `KeyC` identically for `c` and `C` — shift does not distinguish it. Keeping `C` requires a `KeyboardInput` observer that checks shift state (standard in Bevy 0.20, but a new pattern for this codebase); if that proves clumsy, fall back to `q`, which is unbound. The modal-input tray shows the key contextually either way so the two `c`-keys don't confuse.)*
* **Tier-0 DM override joins the cascade** (§4.2) above the 5 tiers as `DmOverride`: every hidden entity exposes `Reveal to All` / `Reveal to [Player ▾]` / `Re-hide` in the cockpit, overriding passives, spells, and Rhai predicates. **Roll-to-Reveal:** right-click a hidden entity → `Request Roll (Perception/Investigation)` → the DM-log `RollCard` carries a one-click `[ Reveal Linked Object ]`.
* `revealed_to` keys on `PlayerId` (the persistent identity from §4.6 inboxes), not the ephemeral `SessionId` the current projection engine uses — the Phase 4 auth work introduces `PlayerId` and the projection engine adopts it for identity-bound state.

### 4.10 Scene Modes, NPC Spotlights & Shop Ledgers *(v2.2)*

* **`SceneMode`:** `TacticalGrid` (the 5-ft default), `Backdrop` (gridless TotM plate + optional portrait rail), `WorldMap`/`TownHub` (gridless/hex, macro travel ruler in miles/days, Party Marker token, clickable pins → sub-scenes, Shale blocks, NPC cards, shops), `Landing` (resting dashboard: in-world date, active Clocks, party portraits, recent slips). Scene mode is table state, not a client toggle — it selects which quads/rails chrome renders.
* **NPC Spotlight Card** is a `LedgerSlip` variant (§4.6): portrait, name, epithet, faction badge, public blurb, `FieldPolicy`-gated footnotes; delivered through the same drag/`[ ALL PLAYERS ]`/`[ PUBLIC SCREEN ]` flow and kept in the player Handout Ledger under an `NPCs` filter.
* **Shop Ledger Card:** tabular `LootParcel` (unit price, stock, weight). **Atomic checkout** runs through the single-writer: verify coins + stock, deduct currency, grant item via `combat_revision`, log receipt — no inventory race. DM controls: live price multiplier, per-item DM-approval toggle, `SenseGate`-gated backroom rows.

### 4.11 Semi-Structured Shale Card Extraction & the `[gate]` Grammar *(v2.2)*

Opt-in Shale notes become strict `VttCardSpec` structs (`Npc | Location | Shop`) server-side (`pulldown-cmark` + `serde_yaml`); **Bevy never receives or renders raw Markdown.** Recognized frontmatter (`vtt_type`, `title`, `epithet`, `faction`, `portrait`, `keeper`, `price_mod`, `scene`); recognized headings `## Public` (or a `^vtt-public` block), `## Footnotes`, `## Stock` (Markdown table `Item | Price | Stock | Gate`), `## Exits`, `## Residents` — everything else (`## DM Notes`) never leaves disk. AST walker flattens allowed sections to plain text; parse errors keep the last valid card live and emit a DM warning chip (`filename.md line N`). This rides the same poll-and-diff loop as the handout auto-stager (the corpus-reloader twin, §4.6) — same `props`/`modified_at` queries, same WAL staging state.

* **Unified inline `[gate]` grammar = `SenseGate`**, the one predicate language shared by `DiscoverySpec.auto_reveal`, `StateVisibility::Gated` (§4.8), shop backroom rows, and slip gating: passives `[insight 15]`, senses `[truesight]`/`[blindsight]`/`[tremorsense]`, spells `[spell:detect-magic]`, languages/tags/factions `[lang:draconic]`/`[tag:thieves-guild]`/`[faction:watchers]`, hard lock `[dm-only]`, combinators `|` and `&`. It parses once in `blackletter_table` and serializes inside existing protocol types — no second gate vocabulary anywhere.

### 4.12 Campaign Folder & Configuration Tiers *(v2.2)*

One campaign folder is the whole unit of backup/rsync/Git:

```text
my-campaign/
├── campaign.toml        # manifest: rules, vault_path, fog + player_uploads policy, enabled scripts
├── vault/               # Shale vault (or campaign.toml points elsewhere) — Shale owns this data plane
├── corpus/  maps/  templates/  scripts/  journals/
├── assets/{stamps,uploads}/   # DM stamps; sanitized player uploads (<blake3>.webp)
└── .blackletter/        # runtime, gitignored: state.sqlite (WAL), secrets.toml (0600),
                         # snapshots/ (atomic JSON exports), cache/ (baked SDFs, blake3 manifests)
```

*(v2.2 resolution: this matches what the code already does — the WAL and JSON exports are campaign-adjacent and server-owned; the layout names the existing pieces and adds `vault/`, `scripts/`, `assets/uploads/`. `vault/` stays Shale's data plane: the server reads it through the read-only `CampaignIndex` bridge only, never writes.)*

* **Three config tiers:** (1) **machine/user** `~/.config/blackletter/config.toml` — theme, font scale, keybinds, audio mutes, `PresentMode` override, global template path, default port (today's `TableConfig` TOML is the seed of this tier and migrates into it); (2) **campaign** `campaign.toml` — title, `vault_path`, diagonal math, fog default, `player_uploads`, whisper transparency, enabled scripts; (3) **live runtime** `state.sqlite` — `PlayerId` profiles + personalization, handout inbox, `yrs` journals, item/feature instance state, combat/map events. Precedence is strictly 3 > 2 > 1 for overlapping keys, and only declarative values cross tiers.
* **Asset resolution** for paths in Shale notes (`portrait: assets/mara.webp`): note-relative → vault-relative → `campaign://`-explicit; canonicalized, `..`-escape-checked, `blake3`-hashed, served as `/assets/<hash>.webp` only.

### 4.13 Player Personalization — Declarative, Palette-Safe *(v2.2)*

Stored on the authenticated `PlayerId` profile in WAL; strictly declarative, zero user-supplied CSS/JS:

* **Viewport prefs:** theme (`Slate`/`Gold`/`Light`), font scale (90/100/115%), high-contrast border boost, grid style (dot/hairline/off), compact initiative rail, per-category mechanical audio mutes.
* **Table-visible flair:** 4–6 shader-rendered architectural token ring styles (*Plain Hairline*, *Double Engraved*, *Notched Compass*, *Corner Diamonds*, *Dashed Arcane*) — all keep the 1px `bg` knock-out casing; a curated monochrome **Heraldic Crest** from `game-icons.net` (already the vendored CC-BY set, §4.5) used on hover cards, combat logs, and custom Map Pings; character **Epithet** subtitle; custom mono-caps Crit/Fumble roll-card callout text.
* **Functional shortcuts:** the `1–9` hotbar (§4.4) bound per-player to declarative `RollSpec`s, handout bookmarks/marginalia tags (§4.6), and saved camera bookmarks (`F1`/`F2`…) — a natural extension of the existing `FocusAnchor` camera work.
* *(v2.2 resolution: ring styles land as variants on the existing `token_ring` overlay primitive rather than new shaders; crests are pre-vetted vendored icons, not player uploads — they ride the corpus/stamps path, not the §4.7 upload pipeline.)*

### 4.14 Agent MCP Surface — Vocabulary, Not a New Endpoint *(v2.2)*

The addendum proposes an `rmcp` MCP server inside `blackletter_server`. *(v2.2 resolution: the §2 architecture note stands — the CLI owns the agent-facing MCP surface (`blackletter_cli mcp`, rmcp over stdio), and the server exposes plain HTTP/WS. The addendum's table is adopted as the **tool/resource vocabulary** for the CLI's live-bound mode, not as a second MCP endpoint.)* The boundary is **Read-Freely / Stage-Only-Writes**:

* **Resources:** `vtt://scene/current` (geometry, rooms, phase layers, clocks, Layer 0/1 positions), `vtt://combat/state` (turn order, HP/conditions, zones, `EffectLink`s, reactions remaining), `vtt://session/log?since={seq}` (filtered WAL stream).
* **Tools:** `stage_encounter` (Layer 1 only), `stage_ledger_slip` (DM Staging Pile), `propose_table_action` (DM approval chip — clock tick, phase swap), `query_tactical_geometry` (authoritative A*/cover/LoS).
* **Prompt:** `session_recap_diff` (WAL digest + flattened `yrs` journals → Shale `pending-edits/` diff).
* An agent can never deal damage, reveal Layer 0 fog, or deliver handouts; every write is a stage or a proposal the DM commits.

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
* **Perception & reveal toolkit *(v2.2, §4.9)*:** `DiscoverySpec` on tokens/portals/zones/props, `SenseGate` parsing in `blackletter_table` (the shared `[gate]` grammar, §4.11), sense-graded `Approx` projections (Truesight pierces Decoy; Blindsight/Tremorsense get identity-free radar), the Tier-0 `DmOverride` cascade entry with `Reveal to All / Player / Re-hide`, Roll-to-Reveal right-click → `[ Reveal Linked Object ]`, and the player Callout (`C`) with `CalloutBehavior` + `ONLY YOU` pills. (The `PlayerId`-keyed half of `revealed_to` waits for Phase 4 auth; the DM-side overrides land now.)
* **Scene modes + NPC/Shop cards *(v2.2, §4.10)*:** `SceneMode` state (`TacticalGrid`/`Backdrop`/`WorldMap`/`Landing`), NPC Spotlight slips, Shop Ledger cards with atomic single-writer checkout and gated backroom rows. Shale `VttCardSpec` extraction (§4.11) rides the same poll loop as the handout auto-stager.
* **Exit Gate:** Full combat encounter featuring *Spike Growth* hazards, concentration tracking, decoy HP masking, right-click *Silvery Barbs*, and a live Phase Layer terrain swap — plus a dealt-from deck, a clock-triggered Phase swap, a retracted handout leaving no client cache, and a *Secret Door* revealed one way by a passive and another way by a player Callout.

### Phase 4: Networking, Thin Web Client & Two-Way Blackletter Sync

* Expose `axum` HTTP/WS server with bearer-token auth, strict sheet ACLs, `CorpusManifest` hash sync, whispers, and language-gated chat.
* Build and embed `blackletter_web` (HTML5 Canvas/SVG player view using synced `blackletter_theme` CSS tokens) via `rust-embed`.
* Add live WebSocket sync, one-key Roll/Cast bridge, and `Staging`/`Inspector` Workshop sub-tabs to Blackletter (GPUI), plus `blackletter_cli serve`.
* **Player-side slip persistence *(v2.1)*:** `PlayerId`-bound inbox + notification history in WAL, `SessionHydrate`/`AckRead`, and the Handout Ledger tray in the VTT.
* **Journal Tab + CRDT party journals *(v2.1)*:** standard (non-vim) editor in Blackletter GPUI and `blackletter_web`; `yrs`/`yjs` shared journals with WAL-persisted update logs; periodic flatten to `<campaign>/journals/*.md` for Calmwater compaction.
* **Touch-friendly `blackletter_web` + X-Card button *(v2.1)*:** phone/tablet layout for at-the-table players; the anonymous X-Card/Pause (`h` native, literal on-screen X button on web) as a DM alert chip in both clients.
* **PGC & avatar upload pipeline *(v2.2, §4.7)*:** the `axum` sanitize route (magic-byte allow-list PNG/JPEG/WebP, `image::Limits`, EXIF-stripping re-encode to WebP, `blake3` content-addressed `assets/uploads/`, `SetActorAvatar` through the actor loop), player quotas/rate limits + orphan GC, `player_uploads` campaign policy, `Reset to Monogram`, and the `Rubricate Avatars` token shader pass. Player SVGs banned at the router.
* **Player personalization *(v2.2, §4.13)*:** `PlayerId`-scoped declarative prefs in WAL (theme, font scale, grid style, rail density, audio mutes), token ring style choices, Heraldic Crest + epithet flair, custom Crit/Fumble callout text, `1–9` `RollSpec` hotbar, camera bookmarks. Zero CSS/JS — palette tokens only.
* **Config tier split *(v2.2, §4.12)*:** `~/.config/blackletter/config.toml` (migrating today's `TableConfig` TOML in), `<campaign>/campaign.toml`, and `state.sqlite` runtime state; asset path resolution (note-relative → vault → `campaign://`) with escape checks and hash-named serving.
* **Exit Gate:** Remote browser player, native Blackletter GPUI player, and DM Bevy host stay synchronized live with zero silent overwrites — including a slip delivered offline and hydrated on reconnect, and a player avatar upload that survives a server restart by hash alone.

### Phase 5: Rhai Superpowers, Shale/Calmwater Bridges & Distribution

* Wire transactional Rhai execution into `blackletter_server` for the `:` REPL, traps/lair actions, dynamic permission predicates, and `house_rules.rhai`. *(v2.2: adopt the reviewer's sandbox contract — `Engine::new_raw` + explicit packages + `no_module`, operation/call-depth/expr-depth/string-size caps, read-only `ctx` snapshot + typed `cmd` intent buffer committed atomically under one `combat_revision`; bindings stay in `blackletter_scripting`. Hook set: `on_enter`/`on_exit`/`on_turn_start`/`on_round_start`/`on_interact`/`on_clock_tick`/`eval_policy`.)*
* **Item & feature instance state *(v2.2, §4.8)*:** `ItemInstance`/`FeatureState` on actor instances in WAL (definition-vs-instance split against the immutable `Arc<CorpusBundle>`), first-class `ResourcePool` charges with recharge policies + auto PipMeter UI, bounded `custom_state` KV bag with `DmOnly`/`OwnerVisible`/`Gated(SenseGate)` visibility, hidden-state-only mutations suppressing player broadcasts while still hitting WAL, and the DM Inspector's badges/inline edits/visibility cycle.
* Connect DM Map Pins and auto-numbered rooms to Shale over `.shale/mcp.lock` (jumping directly to `^id` blocks), and extend `blackletter_cli mcp`'s live-bound mode with the §4.14 vocabulary — `vtt://scene/current`, `vtt://combat/state`, `vtt://session/log?since={seq}` resources; `stage_encounter`, `stage_ledger_slip`, `propose_table_action`, `query_tactical_geometry` tools; `session_recap_diff` prompt — so Calmwater can read live encounters, stage prep to `Layer 1`, and compact session event logs into Shale's pending-edit queue. *(v2.2 resolution: the addendum's server-hosted rmcp endpoint is rejected — one MCP surface, the CLI's; the server grows the HTTP/WS endpoints it reads over, which Phase 4 builds anyway.)*
* **Portable Adventure Bundles (`.blmod`) *(v2.1)*:** single export/import archive (via `blackletter_cli`) bundling the `blackletter_dungeon` graph, linked `.uvtt`/Draft scenes, room templates, Layer 1 encounters, and local corpus overrides.
* **Session Folio PDF *(v2.1)*:** Iron-Gall Ink & Vellum tiled 1-inch = 5-ft battlemat PDFs paired with delivered handouts and flattened party journals into one archival zine export.

* Add `iroh` 1.0 P2P transport, Party Union / Per-Player LoS fog modes, and `cargo-dist` GitHub Release automation.
* **Exit Gate:** Cross-platform releases build on tag; full four-tool session runs seamlessly across Bevy VTT, Shale, Blackletter, and Calmwater.
