# Blackletter Table — Technical Specification & Build Plan

## 1. Product Vision & Design Principles

**Blackletter Table** is a local-first, bring-your-own-content, self-hostable 5e Virtual Tabletop built in Rust and Bevy 0.20, sharing its mechanical core with `blackletter_types`. It replaces the fragmented "Obsidian + Roll20/Foundry + D&D Beyond" stack with a fast, keyboard-native desktop cockpit that scales seamlessly from a zero-network Discord screen share to an always-on multiplayer campaign server.

### Core UX Invariants ("Aircraft HUD, Not a Video Game")

* **Soft warnings, never hard locks:** Movement over speed, spent spell slots, or action-economy conflicts surface as visual badges or amber path colors, never disabled buttons. The sole hard lock is optional wall collision for players so they cannot accidentally spoil fog of war.
* **Preview and stage, never silently mutate:** Damage, AoE hazards, and resource deductions follow a **Compute → Preview → One-Key Commit** loop so 5e interrupt windows (*Shield*, *Silvery Barbs*, resistances) are never steamrolled.
* **No focus-stealing modals:** Triggers (Concentration DCs, expiring zones, roll requests) appear as non-blocking action chips on the HUD or status rail.
* **Unstructured escape hatches & universal undo:** Every derived stat accepts inline ad-hoc overrides; every state mutation is an atomic command on a server-backed undo stack (`u`).
* **Asymmetric friction:** Players get gentle guardrails and zero-install access; DMs get noclip god mode, raw number editing, and one-key overrides.

### Ecosystem Boundaries (Four-Tool Split)

| Component | Role | Owns | Does Not Own |
| --- | --- | --- | --- |
| **`blackletter_types` + `blackletter_server`** | Authoritative Core | 5e rules/grant graph, corpus packs, SQLite WAL state, permission projection, Rhai table scripts, HTTP/WS/`iroh` endpoints. | Rendering, UI layout, prose editing. |
| **Bevy VTT (`blackletter_vtt`)** | Live Spatial Table | Dual-screen rendering, WESL fog shaders, 5-ft tactical maps, AoE zones, pathfinding, encounter staging, combat log, whispers, permission masks. | Deep multi-tab character building, long-form Markdown editing. |
| **Blackletter (GPUI)** | Character & Corpus Workbench | Full character sheets, Workshop `BuildSpec` branching/diffing, Wiki DSL, `Staging`/`Inspector` prep, live 2-way combat sync. | Tactical battlemaps, fog shaders. |
| **Shale (GPUI)** | Canonical Lore Vault | Campaign Markdown files, room/NPC/faction graph, block refs (`^id`), `.shq` queries, live window driving via `.shale/mcp.lock`, hunk-by-hunk review of agent edits. | Initiative, statblocks, battlemaps. |
| **Calmwater (GPUI)** | DM Co-Pilot & Malleable Brain | Hybrid local/frontier AI assistance over MCP, post-session compaction of VTT event logs into Shale pending edits, pop-out Rhai campaign widgets. | Authoritative combat state, canonical lore storage. |

---

## 2. Workspace & Crate Architecture

```text
workspace/
├── blackletter_types/       # Existing headless 5e engine (upgraded with tactical/sync metadata)
├── blackletter_dungeon/     # Existing macro room-as-tile exploration graph (links to tactical maps)
├── blackletter_scripting/   # Existing Rhai bindings over blackletter_types (shared by CLI + server)
├── blackletter_theme/       # NEW (v2 fold): UI-agnostic Palette + MapTokens + WCAG AA contrast gates
├── blackletter_map/         # NEW (v2 fold): pure-Rust CSG floor carver, SDF baker, map format I/O
├── blackletter_protocol/    # NEW: Pure-Rust serde wire contract (ClientCommand, ServerMessage, Projection)
├── blackletter_table/       # NEW: Pure-Rust headless VTT state machine, pathfinder, permissions
├── blackletter_server/      # NEW: Single-writer actor loop, SQLite WAL, axum HTTP/WS, iroh P2P
├── blackletter_web/         # NEW: Sub-100KB HTML5 Canvas/SVG player client (embedded via rust-embed)
├── blackletter_vtt/         # NEW: Native Bevy 0.20 tabletop app (bevy ui + ui_widgets + bevy_feathers)
├── blackletter/             # Existing GPUI character workbench (adds live WS sync + Staging/Inspector)
└── blackletter_cli/         # Existing CLI (adds pack-manifest, encounter-check, `serve` daemon, MCP)

```

Notes on the existing crates:

* **`blackletter_scripting`** stays the single home of Rhai type bindings over
  `blackletter_types`. `blackletter_table`/`blackletter_server` depend on it
  rather than defining a second Rhai host; the server adds the transactional
  execution wrapper (caps, mutation batching) on top of it.
* **MCP follows Shale's pattern: the CLI owns the MCP surface.**
  `blackletter_cli mcp` (rmcp over stdio) remains the only MCP server agents
  connect to. When a `blackletter_server` is running, the CLI binds its tools
  over HTTP/WS to it for live table state; with no server it answers from the
  corpus alone, exactly as today. `blackletter_server` itself exposes
  HTTP/WS endpoints, **not** an MCP endpoint.
* **Two separate SQLite databases.** The existing `campaign` feature in
  `blackletter_types` is a read-only bridge over *Shale's* `shale.db`
  (query-only, never a second writer — that contract stands unchanged).
  The VTT event log is a **new, server-owned** database (campaign folder,
  WAL mode) with no relationship to Shale's index.
* **Build isolation (done 2026-12-21).** `blackletter_vtt` is a **sibling
  workspace** (main workspace `exclude`s it): Bevy's recommended dev
  profile — `opt-level = 1` for our crates, `opt-level = 3` for
  dependencies, plus bevy's `dynamic_linking` feature — applies only
  there, so engine builds never touch the headless crates' test loops
  and `cargo test` in the main workspace never builds the Bevy graph.
  Bevy, axum, and iroh stay confined to the leaf VTT crates
  (`blackletter_vtt`, `blackletter_server`, `blackletter_web`); the
  headless crates (`blackletter_types`, `blackletter_table`,
  `blackletter_protocol`) must stay rendering-dependency-free.
  `blackletter_server`/`blackletter_web` join the VTT workspace when
  they land (Phase 1/4) — same reason.

### The Three-Tier Deployment Ladder

All clients talk to a single `TableBackend` abstraction, allowing identical UI code to run in three modes:

1. **Local / Discord Stream (Default):** `blackletter_vtt` spawns an in-process `blackletter_server` and two OS windows—DM Cockpit and Player Window—for HDMI TV output or Discord window capture.
2. **Session Host:** The embedded `axum` server (HTTP/WS + `rust-embed` web client) and optional `iroh` P2P endpoint open on demand. Ad-hoc remote browser play uses a zero-config Cloudflare Quick Tunnel (`cloudflared tunnel --url http://localhost:8080`).
3. **Always-On Daemon (`blackletter_cli serve`):** Runs `blackletter_server` headlessly on a home server or VPS with zero Bevy rendering dependencies, enabling out-of-session Blackletter sheet editing, Workshop planning, and campaign Wiki browsing.

---

## 3. Core Subsystems Specification

### 3.1 Concurrency, Sync & Zero-Data-Loss Guarantees

* **Single-Writer Actor Loop:** `TableState` is owned exclusively (`&mut TableState`) by one dedicated task—never wrapped in `Arc<RwLock<_>>`. All inputs (WS clients, `iroh` peers, local Bevy DM actions, Blackletter GPUI sync, corpus reloads) enter a single bounded `tokio::sync::mpsc` channel as typed `Command`s, execute serially, commit to disk, and fan out `StateDelta`s via `tokio::sync::broadcast`.
* **Idempotency Keys:** Every `ClientCommand` carries a client-generated `op_id: Uuid`. The server maintains a bounded per-session ring buffer of applied `op_id`s so reconnect retries never double-apply damage or spell slots.
* **Split Revisions (Two-Way Live Blackletter Sync):**
  * `combat_revision`: Mutated via commutative semantic deltas (`AdjustHp { delta }`, `SetTempHp`, `SpendSlot`, `ToggleCondition`, `UseConsumable`). Never sends full sheet JSON during combat.
  * `build_revision`: Structural edits (Workshop `BuildSpec` commits, inventory/feat changes) require Compare-and-Swap (`expected_build_revision`). On mismatch, the server rejects the write and returns current state for Blackletter's field-by-field diff.
* **Crash-Safe Persistence:** Every accepted command writes an immutable row (`seq`, `op_id`, `payload`) to the server-owned SQLite database in WAL mode before broadcasting. Periodic human-readable JSON exports to the campaign folder use atomic `write(.tmp) → fsync → rename → fsync(dir)`.
* **Immutable Corpus Hot-Reload:** Disk edits to `<campaign root>/corpus` are parsed, validated via `blackletter_types` checks, and Rhai-compiled into an `Arc<CorpusBundle>` on a background task. Validation failures abort cleanly without touching live state; successes submit `Command::SwapCorpus(Arc<CorpusBundle>)` between commands so torn reads are impossible.
* **Transactional Rhai Execution:** All state-mutating Rhai scripts run exclusively on `blackletter_server` (bindings from `blackletter_scripting`) with strict `set_max_operations` and call-depth caps. Scripts emit a `Vec<TableMutation>` (or run on a scratchpad); any runtime error discards the entire batch.

### 3.2 Rigid Permission, Deception & Projection Engine

Every observable field resolves `(Viewer, Target, FieldKey) -> FieldPolicy<T>`:

```rust
pub enum FieldPolicy<T> {
    Hidden,      // Omitted from projection
    Exact,       // Real authoritative value
    Coarse,      // Quantized (e.g., Healthy / Bloodied / Critical / Downed)
    Frozen(T),   // Stale snapshot from last valid sight
    Decoy(T),    // DM- or illusion-supplied fabricated value
}
```

* **Zero-Leak Wire Invariant:** `Decoy(42)` and `Exact` (when true value is 42) serialize to the identical wire enum (`HpView::Number(42)`). No `is_decoy` metadata ever crosses the network.
* **5-Tier Specificity Cascade (Lowest → Highest):**
  1. Table Default (by relationship: `Self`, `Ally`, `Enemy`, `Neutral`, `PublicScreen`)
  2. Scene / Encounter Policy
  3. Target Actor Override
  4. Active Effect / Mask (linked to a spell/status or dynamic server-side Rhai predicate)
  5. Pairwise Rule (`Viewer -> Target`, e.g., Alice passed Insight on Bob)
* **Governed Fields:** `Hp`, `TempHp`, `Ac`, `Conditions`, `Concentration`, `Initiative`, `DeathSaves`, `DisplayName`, `TokenArt`, `Size`, `Disposition`, `FullSheet`, `SpellSlots`, `Inventory`, `TokenPresence`, `ZonePresence`, `WallDoorState`.
* **Derived-Leak Prevention:** Combat log entries pass through the same `Viewer` filter so damage totals never expose a masked HP pool.
* **DM Ergonomics:** Masked fields display inline indicators in the DM cockpit (`7/42 [decoy: 42/42]`), and hotkey `V` cycles live **View-As Preview** (`DM / PublicScreen / Player A / Player B`).

### 3.3 Spatial Maps, Zones, Pathfinding & Fog of War

* **Macro-to-Micro Bridge:** `blackletter_dungeon` remains a room-as-tile exploration graph; rooms hold an optional `tactical_link` pointing to a standalone battlemap or a camera region on a floor-wide map, with automatic enemy/loot write-back when an encounter clears.
* **Three-Tier Tactical Map Pipeline:**
  1. **Tactical Sketch / Draft Mode (v2 fold):** Fast architectural drawing for 20-second improv fights, as a first-class `InputMode::Draft`. Boolean floor carving (drag rooms/corridors/polygons to union walkable floor; `Alt` subtracts pillars/alcoves) with the outer perimeter *becoming* the `.uvtt` wall polyline; single-key brushes `r` Room (live `30 × 20 ft` readout), `c` Corridor (`[`/`]` width 5/10/15 ft), `p` Polygon/Cave, `d` Portal Snap (`Tab` cycles Door / Double / Window-Portcullis / Secret / Archway), `z` Zone Paint, `i` Eyedropper. 5-ft grid snap default (`Ctrl` for 2.5-ft/freeform); `Esc` exits straight to `TableNormal`, immediately baking walls into fog, A\* collision, and cover raycasts. Carving is CSG polygons baked to an `R16Float` SDF texture (~8 px/tile, sub-ms CPU EDT on dirty bounds) + optional `R8Uint` tile-metadata (4 bits floor style, 4 bits elevation), rendered by one `draft_map.wesl` quad pass with **zero `time` uniforms** (0% GPU at rest under `desktop_app()`). The carver/SDF/format-I/O logic lives headless in `blackletter_map` (new crate), not in Bevy.
  2. **Universal Map Import (`.dd2vtt` / `.uvtt` / `.df2vtt`, plus Donjon & Watabou JSON — v2 fold):** One-pass ingestion of backdrop art, grid PPI, wall polylines, portals (doors), and light sources. **DONE 2026-12-21** for `.dd2vtt`/`.uvtt` (parser + app wiring + backdrop); **DONE 2026-12-21** in `blackletter_map::io` for `.df2vtt` (same JSON contract, filename-only difference — the parser sniffs the document, not the extension) and the `.uvtt`/`.dd2vtt` **export** writers (round-trip tested); Watabou import lands in `blackletter_map::watabou` — **DONE 2026-12-22**, pinned against a real OPD 1.2.7 export (`blackletter_map/tests/fixtures/watabou.json`: signed cell-unit rects + dir-typed doors + water cells; door `type` ints preserved but not interpreted — the type table is undocumented). Donjon import lands in `blackletter_map::donjon` — **DONE 2026-12-22**, pinned against a real export (`tests/fixtures/donjon.json`: self-describing `cell_bit` mask table + direct cell grid; rows flipped to y-up, doors→portals, stairs→`Cell.z`).
  3. **Raw Image + 2-Point Grid Align:** Fast calibration for arbitrary PNG/WebP maps (the backdrop quad already carries the offset/scale the align tool adjusts).
* **Non-Destructive Imported-Map Grading (v2 fold):** Every imported map quad exposes a per-scene 3-mode `.wesl` grading toggle, never touching source files: `Original`; `Tactical Mute` (−20–25% saturation, compressed highlights so tokens/AoEs pop off painted terrain); `Ink Plate` (luminance remapped into the active palette — `bg` → `room_fill` → `text` — turning scanned book maps into native Charcoal & Gold or Vellum Light in one click).
* **Wall Sub-Types & Senses:** Opaque walls, windows/portcullises (block movement, allow sight), one-way walls (cliffs/arrow slits), and terrain walls (pillars), paired with 5e senses (Darkvision, Blindsight, Truesight) and overhead auto-fading roofs.
* **Spatial `Zone`s & `EffectLink`s:**
  * Geometry: Parametric shapes (`Sphere`, `Cone`, `Line`, `Cube`, `Cylinder`, auto-populated from spell `area_of_effect`) or painted `TileMask`/polygons. Zones can parent to `Token`s for moving auras (*Spirit Guardians*, *Darkness*).
  * Composable Tags: `DifficultTerrain`, `Obscurement(Light | Heavy)`, `MovementHazard`, `TurnTrigger`, `Visibility` (supporting camouflaged zones like *Spike Growth*).
  * `EffectLink`: Binds zones, statuses, and permission masks to `Concentration` or `Status(EffectId)` for automatic Concentration DC prompts and one-key teardown on break/expiry.
* **Weighted 5e A\* Pathfinding & Cover:** Configurable diagonals (`5-5-5`, `5-10-5`, Euclidean), non-stacking difficult terrain, wall/door/enemy blocking, 3D elevation distance ($\Delta z$), corner-to-corner Half (+2) / Three-Quarters (+5) cover raycasts, and live move previews with hazard rollups (`30 ft cost • 3× 2d4 piercing`).
* **Per-Screen Fog of War (Bevy 0.20):** One shared fog mask `Handle<Image>` sampled by two map-sized `.wesl` `Material2d` quads—translucent tint + contours on the DM camera, opaque/mist on the Player camera. Per-scene `FogMode` supports **Shared Manual** (default), **Party Union LoS**, and opt-in **Per-Player LoS** (with optional shared explored terrain / restricted live tokens; per-player modes need per-viewer mask textures, not the single shared one).

### 3.4 Encounters, Optional Dice, Reactions & Communication

* **Spatial Encounter Presets:** Built via the `wiki` DSL (`kind:monster cr:1..3 type:undead` — the `cr:`/`type:` facets landed in the wiki engine 2026-12-21), staged on the DM camera with live party-aware math (CR/XP + action economy ratio + lethality/save checks) and inline instance overrides (HP/AC/minion tweaks). One hotkey **Activates** the encounter (grouped or individual initiative, stealth ambushes, reveal to the player camera).
* **Optional & Physical Dice:** Every check generates a `RollSpec` resolved per player preference: **Digital RNG**, **Physical Raw-Die Face** (player types `17`, app adds modifiers & flags crits), **Physical Final Total** (`=23`), or **Announce-Only**.
* **Roll Requests & Direct DM Rolls:** DMs can fire non-blocking `RollRequest` chips with hidden server-side DCs (showing live Pass/Fail checklists + "Roll Remaining"), **or** silently invoke `RollAs(actor_id, check, DmOnly)` against any PC's `blackletter_types` sheet. A pinned **DM Passive Strip** displays party AC and Passive Perception/Insight/Investigation.
* **Structured `RollCard`s & Right-Click Reactions:** Right-clicking a `RollCard` queries the player's sheet for matching `RollTrigger`s (*Silvery Barbs*, *Cutting Words*, *Flash of Genius*, *Lucky*, *Bardic Inspiration*).
  * Tracks `reactions_remaining: u8` per actor (resets on creature's turn start; gated by incapacitating conditions).
  * Server validates 3D range, sightline raycast, spell slots, and prevents double-cast race conditions.
  * Three-state menu badge: **Legal**, **Rule Blocker** (configurable Strict "Request DM Override" vs. Advisory warning), and **Pending DM** (stages *Silvery Barbs* without burning the slot until the DM confirms the target actually succeeded).
  * Note: *Silvery Barbs* (TTB), *Cutting Words* / *Flash of Genius* (XGE) are non-SRD — the Phase 3 exit gate runs against the detailed corpus pack already installed on this system, not the vendored SRD.
* **Whispers, Languages & Table Flow:** Campaign-configurable DM whisper visibility (default visible, explicitly badged in compose bar, never shown on `PublicScreen`), language-gated messages/handouts using `blackletter_types` languages, Contested Check cards, color-coded tile Pings, DM Camera Pull, Show-to-Players Handouts, and ephemeral whiteboard drawings.

### 3.5 Corpus Sync, Rhai Superpowers & Distribution

* **Hash-First Corpus Sync:** Server partitions `<campaign root>/corpus` into `Public` vs. `DmOnly`/`Unlockable` packs, hashes each with `blake3`, and sends a `CorpusManifest` on connect. Clients fetch only missing packs over HTTP (`GET /corpus/<hash>.json.zst`) and merge over the vendored SRD. Unlocking a secret item/lore entry pushes a `CorpusPatch` live.
* **Rhai Table Superpowers:** Live DM `:` REPL for batch encounter operations, scripted dungeon traps/lair actions (`on_enter`, `on_round_start`, `on_interact`), dynamic permission predicates, portable `house_rules.rhai` packs, and state-aware macros.
* **Zero-Friction Distribution:** Players default to the embedded HTML5 web client (zero OS warnings, zero installs); native binaries ship via `cargo-dist` GitHub Releases (portable zip/exe + optional `axoupdater`), with `iroh` invite tickets for zero-port-forward native P2P.

### 3.6 Bevy 0.20 Keyboard-Native UI Architecture

* **Pure Built-In UI:** `bevy::ui` + the `ui` feature collection (which carries `bevy::ui_widgets` and `ui_picking`) + `bevy_feathers` (versioned with Bevy, 0.20.1) with `WinitSettings::desktop_app()`. Editor widgets — `ListBox`, `Popover`, `ScrollArea`, `ModalDialog` — come from `bevy_feathers`; `EditableText`/`TextInput` are core `bevy::ui`; `Button`/`ButtonNode`-style primitives come from `bevy::ui_widgets` (the prelude `ui::Interaction`/`widget::Button` are deprecated in 0.20 — use `ui_widgets::Button` with `Hovered`/`Pressed`/`Activate` observers). Clipboard yank bindings use the `bevy_clipboard` feature's `Clipboard` resource (carried by `default_platform`).
* **Dual-Window Mechanism (Bevy 0.20):** Two `Window`s, each with its own camera; `RenderLayers` selects what each camera draws (DM camera sees layers 0+1, Player camera sees layer 0 only). `RenderLayers` is per-camera-within-a-scene, not per-window — the window↔camera binding is explicit, and the fog quads sample per-camera mask textures. Stability/perf rules: both windows share one GPU surface set (images, fog masks, glyph atlases) via `Handle`s — no duplicated textures; the Player window renders the same scene graph minus DM-layer entities, so a session costs one scene, two cameras; `WinitSettings::desktop_app()` keeps both windows event-driven (idle windows cost ~0 CPU, which matters for the HDMI-TV case); window creation order and restore geometry are persisted so a monitor unplug never loses the cockpit.
* **Modal Input Routing:** Hard `InputMode` state (`TableNormal`, `TextInsert`, `CommandPalette`, `MeasureAoE`, `FogBrush`) tied to `InputFocus` so text entry never leaks hotkeys and `Esc` always returns to `TableNormal`. Bottom tray dynamically renders only active keys for the current mode.
* **UI Guardrails:** Fixed collapsible drawers (no docking), capped `/` search results (top 50), windowed combat log (last ~100 cards), explicit yank bindings (`y`) to the OS clipboard via `bevy_clipboard`.

### 3.7 Visual Identity & Theme System (v2 fold)

* **`blackletter_theme` crate (UI-agnostic):** `Palette` (UI tokens: `bg`, `surface`, `surface_alt`, `border`, `border_strong`, `text`, `text_dim`, `text_faint`, `accent`, `accent_dim`, `success`, `warning`, `danger`, `info`) + `MapTokens` (map vocabulary: `room_fill`, `room_stroke`, `corridor_fill`, `wall_dark`, `wall_light`, `grid`, `grid_major`, `hatch`, `fog`, `fog_dm_scrim`, `token_ring`, `aoe_fill`, `aoe_stroke`, `ping`, `preview_ok`, `preview_bad`). Three built-in palettes — **Charcoal & Gold** (default dark), **Vellum Light** (projector/daylight), **High Contrast** — each WCAG AA-gated by a unit test (≥4.5:1 body text, ≥3:1 large text/UI against every surface; `accent` ≥3:1 against `bg`/`surface`/`surface_alt`). Palettes are pure data: the same tokens feed `bevy_ui` styles, `.wesl` shader uniforms, and the web client (exported as CSS custom properties).
* **Museum-Mat Chrome:** Docked hairline panes and pinned coordinate rails frame full-color imported maps cleanly without competing visual ornaments.
* **1px Cartographic Casings:** Tactical paths, token rings, and AoE borders carry a 1px solid `bg` outer knock-out stroke (no drop shadows); floating readouts (`30 ft`, `CONC`, `AC 18`) sit inside solid `surface_alt` pills with a 1px `border_strong` rule so overlays stay legible over busy painted textures.
* **Coordinate Rails & Hotkey Tray:** Pinned A–Z / 1–20 rails (letter/number headers, 1px `border` rules, `text_faint` glyphs) around the viewport; the bottom tray renders only the active mode's keys.
* **Modal vocabulary update:** `InputMode` gains `Draft` alongside v1's `TableNormal`, `TextInsert`, `CommandPalette`, `MeasureAoE`, `FogBrush` (the current build's `Table`/`Inspect` split is the seed; the full set lands with the cockpit UI).

---

## 4. Phased Implementation Plan

### Phase 0: Shared Core Upgrades (`blackletter_types` & `blackletter_dungeon`)

* **DONE 2026-12-21.** `area_of_effect` was **already normalized** in the
  database layer; landed since: round-normalized `duration`
  (`sheet::spells::duration`, `Spell::duration_norm()` computed not
  stored), `zone_tags` (`ZoneTag`, six tags fixed against SRD text),
  and `roll_triggers` (`feature::triggers::RollTrigger` on `Feature`).
* **DONE 2026-12-21.** Split `combat_revision`/`build_revision`
  (serde(default), back-compat tested), `unidentified`/`identified_by`
  item fields, `visibility` corpus tags (`Visibility` enum, pack
  `visibility.json` sidecar, `visibility:public|dm` DSL key), `blake3`
  manifest hashing (`database::manifest::CorpusManifest`), and token
  defaults (`TokenDefaults`: art hash, footprint, light — senses
  deliberately NOT duplicated, the sheet's `senses` stays the source)
  in `blackletter_types`. Optional `tactical_link` room pointers in
  `blackletter_dungeon`. Stable IDs: recommendation recorded below
  (UUID for table-side refs, slug for corpus lookups) — the wire
  protocol work in Phase 1 is where it lands.
* **ID strategy (decision needed before Phase 1):** the corpus is keyed on
  5e-database slugs (`index`) and sheets reference rows by name
  (`grants::name_eq`); the VTT needs stable IDs that survive corpus edits,
  pack merges, and decoy renames. Options:
  1. **Slug-as-ID, namespaced** (`pack:spell:fireball`): zero migration,
     human-readable in logs and the Rhai REPL, but collides across packs
     (pack-wins merge already defines precedence) and breaks when a pack
     author renames a row.
  2. **Content hash (blake3 of the row) as ID:** collision-free and
     already needed for `CorpusManifest`, but any edit to a row changes
     its ID — wrong for persistent table state that references actors.
  3. **Opaque UUID minted at first sight, slug kept as alias:** server
     mints a UUID the first time a row enters a campaign, persists the
     slug↔UUID map in the event log; renames and pack upgrades re-point
     the alias, table state never breaks. Cost: one mapping table and a
     resolution step at load.
  Recommendation: **(3) for table-side actor/zone references, (1) for
  corpus-side lookups** — the wire protocol carries UUIDs, the wiki DSL
  and Rhai REPL keep slugs, and `blackletter_types` gains only an
  optional `id` field defaulted empty for existing sheets (pins and
  expect files stay byte-stable).
* **Exit Gate:** Existing Blackletter GPUI app and `blackletter_cli --suite` pass with zero regressions.

### Phase 1: Authoritative Headless Engine (`blackletter_protocol`, `blackletter_table`, `blackletter_server`)

* **DONE 2026-12-21.** `ClientCommand` (op_id envelope + split-revision CAS), `ServerMessage`/`PlayerProjection` (viewer-resolved; hidden tokens are absence, not a flag), `RollSpec`/`RollMethod`/`RollCard`, and `SheetDelta` semantic deltas (no payload variant can carry a sheet) in `blackletter_protocol`.
* **DONE 2026-12-21.** `Encounter`/`Token` (the `TableState` mirror; semantic-delta applier with SRD temp-HP order), `Zone` (authored `ZoneTag`s, feet-based coverage), `EffectLink`, the 5-tier `FieldPolicy` projection engine (`policy.rs` — policy never crosses the wire; `Decoy(42)`/`Exact(42)` byte-identity is a test), weighted 5e A* (three diagonal modes, non-stacking difficult terrain, no corner-cutting), and the `.dd2vtt`/`.uvtt` parser in `blackletter_table`. **Correction (2026-12-21):** Δz is *not* applied — `grid::Cell.z` exists but `path.rs` never reads it, so step cost is 2D only. Elevation-aware cost lands with Draft Mode's elevation contours (Phase 2 open item below). **Resolved 2026-12-23:** `step_cost` now takes both cells and charges *relative* climb (`(to.z - from.z).max(0) * 5`); the original single-cell version would have charged the destination's absolute height. A* tests pin cliff/gap routing.
* **DONE 2026-12-21.** Single-writer `TableActor` (dedup ring → CAS → WAL append before apply → apply), bounded per-session `op_id` rings + UNIQUE(op_id) schema dedup, server-owned SQLite WAL event log, atomic `write(.tmp)→fsync→rename→fsync(dir)` JSON exporter, and `Arc<CorpusBundle>` manifest-gated hot-reloader in `blackletter_server` (lives inside the `blackletter_vtt` sibling workspace — cargo requires members under the workspace dir; transport-free core so the sim runs headless).
* **Exit Gate: DONE 2026-12-21.** `blackletter_server/tests/sim_gate.rs` — three proptest properties: zero lost updates / zero duplicate ops (per-token revision == applied-delta count; replays move nothing), zero decoy wire leaks (parsed-wire numeric compare; the fuzzer caught a substring-check false-positive), exact WAL-replay reconstruction (crash → reopen → re-seed → replay == pre-crash world + seq). Clean at 512 cases.

### Phase 2: Local Dual-Window Bevy VTT (Discord Stream / TV Playable MVP)

* **DONE 2026-12-21.** `blackletter_vtt` on Bevy 0.20.1 with `WinitSettings::desktop_app()`, two OS windows (DM cockpit camera layers 0+1, Player camera layer 0 — spoiler-free by construction: hidden tokens and DM previews live on layer 1), in-proc `LocalSession` feeding the single-writer `TableActor` + WAL, and `InputMode`/`InputFocus` modal keybindings (Tab toggles; board hotkeys freeze in Inspect).
* **DONE 2026-12-21.** Map rendering: `.uvtt`/`.dd2vtt` import via `blackletter_table::mapfile` (backdrop from disk — the asset server's assets/-relative resolution doesn't fit campaign-adjacent art), Tactical Sketch fallback, fog-of-war as one shared-texture `.wesl` `Material2d` quad (R8 texel-per-cell, nearest sampling, `Pickable::IGNORE`, quad sized/anchored to the map extent). Click-to-move with live A* distance/hazard preview (other tokens' spaces difficult per SRD; server re-validates — the mirror never mutates table state). Pings (`x`, expanding ring both windows), camera pull (`c`), universal undo (`u`): server-backed snapshot stack (`TokenSnapshot` exact restore — temp-HP absorption is not invertible by negation), restores logged as `UndoState` so WAL replay lands the live state. 2-point image align deferred to the cockpit UI work.
* **Exit Gate: DONE 2026-12-21.** Dual-window run on the agent display: both windows created, uvtt fixture loaded (10x10, 12 blocked cells), fog quad matched the map extent (pixel-diff: veil covers exactly the map area), user confirmed the fog reads correctly on their desktop.
* **Wayland/niri multi-window throttle (2026-12-22, upstream):** niri throttles off-screen windows, and bevy's single winit event loop updates *all* windows in lockstep — one throttled (off-screen or scrolled-out) window drags the whole app's frame rate down. Repro: two windows, one scrolled offscreen in niri's tiling layout → both choke; scroll them both onscreen → heals. (Earlier symptom read as "stale reactive focus bookkeeping" was this; the size threshold was just which window ended up offscreen.) Current stance: focused update mode `Continuous` (vsync-capped), unfocused 10Hz low-power — revisit if power draw matters. Real-use escape hatch: run the player client as a **separate app instance** against the planned local server (each process gets its own event loop, immune to the other's compositor throttle) — another reason the local-server split earns its keep.

* **Phase 2 addendum (v2 fold — open):** the visual-identity and Draft Mode items folded in from the v2.0 spec, slotted here and into Phase 3 where they fit v1's phasing:
  * `blackletter_theme` crate (see §3.7) — extract the three palettes + map tokens with WCAG gates; prerequisite for the shader work below.
  * `blackletter_map` crate + Draft Mode (`InputMode::Draft`, CSG carving, SDF bake, `draft_map.wesl` Laser-Cut 2.1D walls, dot grid, elevation hachures feeding Δz-aware A\* — which also closes the `Cell.z` gap noted in Phase 1). **DONE 2026-12-22 (core):** `b` enters Draft; `r`/`c`/`p`/`d` brushes (room drag, corridor with `[`/`]` width, click polygon, portal cell), `Alt`-drag subtract, `u` draft-local undo; carving folds into `TableMap.cells` (walls in A* immediately; `to_cells` now grows the scan box one cell so the wall ring itself is blocked); one `draft_map.wesl` quad (DM layer) over the R16Float SDF — laser-cut band + accent hairline + dot grid, zero time uniforms. Follow-ups: `z` zone paint (done 2026-12-22), `i` eyedropper (done 2026-12-23: portal/zone/floor pick with pill feedback, `sample_cell` pure + tested), elevation hachures + Δz A\* (done 2026-12-23: `e` Elevate brush — drag raises one 5-ft level, Alt-drag lowers, folds into `Cell.z`; `step_cost` charges *relative* Δz so plateaus are flat and cliffs route to gaps, pinned by A\* tests; `draft_map.wesl` renders cardstock steps + drop-off hachures from a 48×48 R8Unorm elevation texture in the same pass), 2.5-ft/freeform snap, `.uvtt` export of the carving (done 2026-12-22; elevation export into the uvtt extension block is open).
  * 3-mode imported-map grading shader (`Original` / `Tactical Mute` / `Ink Plate`). **DONE 2026-12-21** (`grade.rs`/`grade.wesl`): backdrop is now a `Material2d<BackdropMaterial>` quad (source image untouched); `g` cycles modes per scene, `t` cycles the three palettes and re-pushes the Ink Plate ramp (`bg`→`room_fill`→`text`) into every backdrop. `theme.rs` holds the `ActiveTheme` resource over the `blackletter_theme` palettes. WESL pipeline compiles clean on Vulkan/RTX (runtime-verified); interactive key verification deferred to the user's desktop (agent-display input injection is broken).
  * Coordinate rails + bottom hotkey tray + 1px casings/readout pills (§3.7). **DONE 2026-12-22:** `chrome.rs` lands camera-tracked rails — each bar reads *its own* camera's transform/projection + window size, so labels scroll with the camera, pitch = `CELL_PX / zoom` (bevy ortho scale is world-units-per-LOGICAL-px; DPI-independent), labels thin out below 20px pitch, and the two windows label independently. Labels are true signed grid coords (not A/B/C — the sketch grid runs negative; a called-out coord must mean one thing). Mode-aware hotkey tray (TABLE/INSPECT + active-mode key chips, rebuilt on Tab), per-window via `UiTargetCamera`, all colors from `ActiveTheme`; `t` rebuilds chrome on theme change. `overlay.rs` lands the cartographic language: `cased_quad` (1px `bg` knock-out stroke as a z-behind child sprite — used by path previews, reused later by AoE), a `token_ring` selection ring with casing, and the cursor-following readout pill (hover cell · path cost ft · selected label + HP) in a solid `surface_alt` pill with a 1px `border_strong` rule, DM-side only.
  * Two-quad fog with the 1px `accent` DM contour (§3.3's original spec). **DONE 2026-12-21:** one shared R8 fog texture, three texel states (0 unexplored / 128 explored / 255 in-view); player quad (layer 0) = opaque void + explored mist; DM quad (layer 1, cockpit camera only) = `fog_dm_scrim` veil over unexplored + light veil over explored + 1px `accent` survey contour on the explored/unexplored boundary (texel-fixed width, ~7 world px; screen-constant 1px would need a zoom uniform). `v` toggles the in-view circle; theme `t` re-skins both quads. Per-player LoS modes still need per-viewer masks (Phase 3 vision).

### Phase 3: Encounters, Zones, Dice, Reactions & Masks

* Build spatial Encounter Presets on the DM camera with party-aware math, inline overrides, and one-key activation (wiki DSL `kind:monster cr:1..3 type:undead` presets).
* Wire AoE brushes (auto-loaded from corpus), moving token auras, `EffectLink` concentration prompts/teardown, and corner-to-corner cover raycasts.
* Implement optional/physical dice modes, Roll Requests, `RollAs` DM rolls, DM Passive Strip, `RollCard` right-click reaction menus (*Silvery Barbs* etc., from the installed detailed corpus pack), and the live `FieldPolicy` / `Decoy` UI with `V` View-As preview.
* **Exit Gate:** Full combat encounter featuring *Spike Growth* movement hazards, concentration tracking, decoy HP masking, and a right-click *Silvery Barbs* resolution.
* **DONE 2026-12-23 (exit gate + core).** Zones: corpus `zone_tags` seam (`blackletter_types`), `PlaceZone`/`EndZone` actor handlers (slug in, tags out; shape clamps), VTT zone brush + mirror rendering, round tick (`n`) ages/expires timed zones. Concentration: `EffectLink` cascade — damage to a concentrating caster emits the 2014 CON prompt (DC = max(10, half damage)), `y` breaks and tears down linked zones in one key. Dice: `RequestRoll` resolves Digital server-side (`StdRng`; seeded in tests, OS entropy in prod), results ride a server-generated `RecordRoll` WAL row so replay rebuilds identical cards without re-rolling; `SubmitPhysicalRoll` honors the player attestation (app adds mods, flags crits). Reactions: right-click a token (or `x`) opens the corpus reaction menu; `ResolveReaction` verifies the row is a reaction, spends a slot at the row's level, forces the reroll (Silvery Barbs). Masks: `SetDecoy` (`h` authors a full-HP mask, Shift+H clears) with the DM's `[decoy: 42/42]` annotation and body-disc marker; `m` cycles live View-As preview (DM/PublicScreen/Player) through the same `hp_policy` the wire uses. Exit gate: `blackletter_server/tests/exit_gate.rs` — the scripted encounter end-to-end, reconstructed by WAL replay. **Key deviation (user-approved):** the plan's `V` was already bound to the fog sight toggle and `b` to Draft; View-As preview rides `m` ("mask"), decoy authoring `h`. **Deferred within Phase 3:** spatial Encounter Presets (wiki DSL), moving token auras, corner-to-corner cover raycasts (the supercover walk in `grid.rs` is the geometry; no cover verdict wired), `RollAs` DM rolls, DM Passive Strip, and the player-side physical-dice input path (the protocol variant exists; the UI lands with Phase 4's player client).

### Phase 4: Networking, Thin Web Client & Two-Way Blackletter Sync

* Expose `axum` HTTP/WS server with campaign-scoped bearer tokens, strict sheet ACLs, `CorpusManifest` hash sync, whispers, and language-gated chat.
* Build and embed `blackletter_web` (HTML5 Canvas/SVG player view, token movement, roll chips, physical dice input, whispers) via `rust-embed`.
* Add the live WebSocket sync adapter, one-key Roll/Cast bridge, and `Staging`/`Inspector` Workshop sub-tabs to Blackletter (GPUI).
* Add `blackletter_cli serve` for always-on headless hosting.
* **Exit Gate:** Remote browser player, native Blackletter GPUI player, and DM Bevy host stay synchronized live with zero silent overwrites and isolated character sheets.

### Phase 5: Rhai Superpowers, Ecosystem Bridges & Distribution

* Wire transactional Rhai execution (bindings from `blackletter_scripting`) into `blackletter_server` for the DM `:` REPL, scripted traps/lair actions, dynamic permission predicates, and `house_rules.rhai` packs.
* Add DM Map Pin integration driving Shale over `.shale/mcp.lock` (jumping to `^id` blocks), and extend `blackletter_cli mcp` to bind its tools over HTTP to a running `blackletter_server` so Calmwater can read live encounter state, stage prep to the DM layer, and compact session event logs into Shale's pending-edit queue.
* Add `iroh` (1.x, current stable) P2P transport for native clients, optional Party Union / Per-Player LoS fog modes, and `cargo-dist` GitHub Release workflows.
* **Exit Gate:** Cross-platform release artifacts built automatically on git tag; live session runs cleanly across Bevy VTT, Shale, Blackletter, and Calmwater with zero-config remote player access.
