# Blackletter Table — Specification Addendum: PGC, Rhai Item State, MCP, Personalization, Perception & Campaign Architecture

*Scope: Additions following comparative review (Player Uploads & PGC Security, Rhai Scripting & Stateful Items, MCP Integration, Player Personalization, Dynamic Perception & Callouts, Out-of-Combat Scenes & Cards, Semi-Structured Shale Extraction, and Campaign/Config Architecture). Received from an external reviewer who had not seen the codebase; the master plan (`blackletter_vtt_updated.md`, v2.2 fold) is authoritative where they differ — see the *(v2.2 resolution)* notes there. This file is the detailed reference.*

---

## 1. Player-Generated Content (PGC) & Avatar Upload Pipeline

All binary uploads bypass the WebSocket and single-writer actor loop, entering through a dedicated `axum` HTTP pipeline that decodes, sanitizes, and re-encodes untrusted bytes before they touch disk or any client.

### 1.1 Avatar Upload Flow

1. **Endpoint & Auth:** `POST /api/actors/:actor_id/avatar`, authenticated via `PlayerId` bearer token and actor-ownership ACL (owning player or DM). Router enforces `DefaultBodyLimit::max(5 * 1024 * 1024)` (5 MB).
2. **Optional Client Crop:** Clients (`blackletter_web` / Blackletter GPUI) may submit a `{ x, y, size }` crop rectangle alongside the file from a circular preview widget.
3. **Off-Loop Sanitization (`tokio::task::spawn_blocking`):**
   * Ignore client filename and `Content-Type`; sniff magic bytes and strictly allow-list **`PNG`, `JPEG`, and `WebP`**.
   * Enforce `image::Limits` (`max_image_width: 4096`, `max_image_height: 4096`, `max_alloc: 64 MiB`) prior to decoding to prevent decompression bombs.
   * Apply EXIF orientation, crop, resize (`256×256` or `512×512`), and re-encode to **WebP** from raw pixel buffers—stripping EXIF/GPS metadata, malformed chunks, and polyglot payloads.
4. **Content-Addressed Commit:**
   * Hash re-encoded bytes with `blake3`; write atomically to `<campaign>/assets/uploads/<hash>.webp`.
   * Dispatch `ClientCommand::SetActorAvatar { actor_id, asset_hash }` to the single-writer actor loop.
   * Serve via `GET /assets/uploads/<hash>.webp` with `Content-Type: image/webp`, `X-Content-Type-Options: nosniff`, and `Cache-Control: public, max-age=31536000, immutable`.
5. **Canvas Integration:** Clipped inside the standard flat semantic ring (`party` / `accent` / `danger`) with a 1px `bg` knock-out casing. Includes an optional DM toggle (**`Rubricate Avatars`**) applying a lightweight shader luminance/desaturation pass so full-color portraits harmonize with monochrome Laser-Cut maps.

### 1.2 Supported PGC Types & Caps

| PGC Type | Spec & Limits |
| --- | --- |
| **Token Avatars** | `256×256` or `512×512` WebP, 1 active per actor. |
| **Full Portraits** | `512×768` WebP for Blackletter sheet headers and spotlight cards. |
| **Alternate Forms / Summons** | Up to 6–8 extra token hashes per character (Wild Shape, Familiar, Echo) with one-click form swap. |
| **Journal Images** | Max `1024px` long edge WebP attached via `attachment_hash` to personal/shared `yrs` journals. |
| **Player `1–9` Macros** | Declarative `RollSpec` / dice expressions only—never arbitrary scripts. |
| **Canvas Drawings & Pings** | Ephemeral strokes with vertex caps (max 256 points/stroke), stroke count/TTL caps, and rate limits. |

### 1.3 Security Invariants

* **Hard-Ban Player SVGs:** Never accept or serve `image/svg+xml` from players (prevents same-origin Stored XSS / bearer token theft). SVG stamps remain strictly DM/corpus-side.
* **Strict Markdown & CSP:** `blackletter_web` strips raw HTML, disallows `javascript:`/`data:` URIs, and serves under a strict `Content-Security-Policy`.
* **Path Safety:** Client filenames are discarded; disk paths derive solely from hex `blake3` digests.
* **Quotas & Orphan GC:** Enforce per-`PlayerId` upload rate limits (e.g., 5/min) and storage quotas (e.g., 25–50 MB). Startup/session-end GC deletes unreferenced `<hash>.webp` files.
* **DM Moderation:** Campaign setting `player_uploads: Enabled | DmApproval | Disabled` plus a one-click **`Reset to Monogram`** override on any actor.

---

## 2. Embedded Rhai Scripting & Persistent Item/Feature State

Rhai automates deterministic table rules, traps, clocks, and item mechanics via a **Read-Only Snapshot + Transactional Intent Buffer** pattern. Scripts never receive `&mut TableState`; they query an immutable snapshot (`ctx`) and push typed `TableMutation`s onto a buffer (`cmd`) that the server validates and commits atomically under a single `combat_revision` (preserving universal undo `u`).

### 2.1 Sandbox & Engine Surface

* **Hard Sandboxing:** Construct via `Engine::new_raw()` + explicit standard packages with Cargo feature `no_module` (zero filesystem, network, or `import` access). Enforce `set_max_operations`, `set_max_call_levels`, `set_max_expr_depths`, and string/array/map size limits.
* **Lifecycle Hooks:** `on_enter(actor, zone)`, `on_exit(actor, zone)`, `on_turn_start(actor)`, `on_round_start(round)`, `on_interact(actor, object)`, `on_clock_tick(clock, filled, max)`, `eval_policy(viewer, target, field)`.
* **Read-Only Queries (`ctx`):** `distance_ft`, `has_los`, `actors_in_zone`, `elevation_at`, actor stats/conditions/passives/languages/inventory, and deterministic server RNG `roll(expr)`.
* **Preview-First Intents (`cmd`):** `stage_damage`, `request_save`, `spawn_aoe_preview`, `propose_dm_action`, `toggle_phase_layer`, `tick_clock`, `set_door`, `reveal_layer1`, `deliver_slip`, `update_policy`, `notify_dm`.
* **DM Authoring:** Supports campaign `scripts/house_rules.rhai` packs and a live `:` DM REPL. **Rhai is strictly DM-only**; players may trigger hooks via gameplay but never submit or edit scripts.

### 2.2 Item & Feature State: Definition vs. Instance Split

Corpus definitions remain immutable inside `Arc<CorpusBundle>` (with Rhai hook ASTs pre-compiled on load). Mutable runtime state lives on actor instances in SQLite WAL:

```rust
pub struct ItemInstance {
    pub instance_id: Uuid,
    pub def_id: String,                            // Points into Arc<CorpusBundle>
    pub equipped: bool,
    pub attuned: bool,
    pub charges: Option<ResourcePool>,             // First-class charges -> auto PipMeter UI
    pub charges_policy: FieldPolicy,               // Exact | Hidden | Decoy
    pub custom_state: BTreeMap<String, StateEntry>,// Bounded KV bag (max 16 keys, 256B strings)
}

pub struct ResourcePool {
    pub current: i32,
    pub max: i32,
    pub recharge: RechargePolicy, // ShortRest | LongRest | Dawn | Dusk | Manual
}

pub struct StateEntry {
    pub value: StateVal,          // Int(i64) | Float(f64) | Bool(bool) | Str(String)
    pub visibility: StateVisibility,
}

pub enum StateVisibility {
    DmOnly,                       // Default for script-written state; stripped before wire
    OwnerVisible,                 // Rendered on wielding player's sheet/tooltip
    Gated(SenseGate),             // e.g., [spell:identify], [arcana 16], [truesight]
}
```

*(Actor features use an identical `BTreeMap<FeatureId, FeatureState>` containing `ResourcePool` + `custom_state`.)*

* **Item & Feature Hooks:** `on_use`, `on_hit`, `on_dawn`, `on_rest`, `on_equip`, `on_unequip`, `on_attune`.
* **Zero Wire Leakage for Hidden State:** `DmOnly` (and failed `Gated`) keys are stripped during server-side per-viewer projection. Mutations that only modify `DmOnly` state **do not broadcast** empty `combat_revision` packets to players, preventing DevTools/network-tab spoilers while still recording a silent SQLite WAL audit entry for DM undo (`u`).
* **DM Inspector:** Displays `DM ONLY` hairline badges on hidden keys, supports inline editing of charges/state, and provides a one-click visibility toggle (`DM Only` → `Gated` → `Owner`).

---

## 3. MCP Integration (`rmcp` SDK)

An MCP surface for Calmwater and local agents under a strict **Read-Freely / Stage-Only-Writes** boundary — an agent can never directly deal damage, reveal `Layer 0` fog, or deliver handouts to players.

| Kind | Identifier | Behavior |
| --- | --- | --- |
| **Resource** | `vtt://scene/current` | Active map geometry, rooms, phase layers, clocks, and `Layer 0`/`1` positions. |
| **Resource** | `vtt://combat/state` | Initiative order, HP/conditions, active `Zone`s, `EffectLink`s, reactions remaining. |
| **Resource** | `vtt://session/log?since={seq}` | Filtered WAL event stream for live recap or post-session compaction. |
| **Tool** | `stage_encounter` | Spawns monsters/props onto **DM `Layer 1` only**. |
| **Tool** | `stage_ledger_slip` | Drops a draft `Note`, `Item`, or `LootParcel` slip into the DM Staging Pile. |
| **Tool** | `propose_table_action` | Queues a non-blocking DM approval chip (e.g., clock tick, phase-layer swap). |
| **Tool** | `query_tactical_geometry` | Runs authoritative server-side 3D A* distance, cover, and LoS calculations. |
| **Prompt** | `session_recap_diff` | Combines WAL digest + flattened `yrs` party journals for Shale `.shale/pending-edits/` diffs. |

---

## 4. Player Personalization (Zero CSS/JS)

Stored on the authenticated `PlayerId` profile in SQLite WAL; strictly declarative and palette-safe:

* **Client-Side Viewport Prefs:** Theme choice (`Slate` / `Gold` / `Light`), font scale (`90%` / `100%` / `115%`), high-contrast border boost, grid style (dot / hairline / off), compact initiative rail, per-category mechanical audio mutes.
* **Table-Visible Character Flair:**
  * 4–6 shader-rendered **architectural token ring styles** (*Plain Hairline*, *Double Engraved*, *Notched Compass*, *Corner Diamonds*, *Dashed Arcane*) preserving the 1px `bg` knock-out casing.
  * Curated monochrome **Heraldic Crest** from `game-icons.net` used on hover cards, combat logs, and custom **Map Pings**.
  * Character **Epithet** subtitle and custom mono-caps **Crit / Fumble** roll card callout text.
* **Functional Shortcuts:** Custom `1–9` declarative `RollSpec` hotbar, personal handout bookmarks/marginalia tags, and saved camera bookmarks (`F1`, `F2`, etc.).

---

## 5. Dynamic Perception, Player Callouts & DM Overrides

### 5.1 Expanded Perception Axes

Attach `DiscoverySpec` predicates to tokens, portals (secret doors), phase layers (illusory walls), zones, props, and NPC footnotes:

* **Special Senses:** *Truesight* pierces `Decoy`; *Tremorsense* / *Blindsight* project `Coarse` radar markers (size + tile, no portrait/name).
* **Passives:** *Investigation* reveals secret door seams/traps; *Insight* appends private behavioral footnotes to NPC cards; *Arcana / Religion / Nature* identifies spell `Zone`s and lore tags.
* **Detection Spells:** Active *Detect Magic*, *Divine Sense*, or *See Invisibility* renders flat 1px `arcane`/`warn` halos on tagged entities within range, clearing automatically when concentration drops.
* **Tracking:** *Survival* / tag-gated floor overlay paths (tracks, tripwires).

### 5.2 Player Callout Button (`[ Call Out ]`, Hotkey `C`)

* **Private-Sight Indicator:** Anything visible strictly due to a personal `FieldPolicy` match displays a dashed `accent` hairline and an **`ONLY YOU`** pill on hover (with source, e.g., `PASSIVE 17` or `DETECT MAGIC`).
* **Callout Actions:** **`[ Call Out to Party ]`** or **`[ Point Out to Ally ▾ ]`** fires the player's Heraldic Ping and executes `CalloutBehavior`:

```rust
pub struct DiscoverySpec {
    pub auto_reveal: Option<SenseGate>,
    pub callout_behavior: CalloutBehavior,
    pub revealed_to: Vec<PlayerId>,
}

pub enum CalloutBehavior {
    ShareExact,         // Traps, secret doors, mundanely hidden foes -> revealed to allies
    DropGhostMarker,    // Invisible foes, Tremorsense, Detect Magic -> round-stamped LKP ghost marker
    ShareFootnoteOnly,  // Insight/Arcana -> posts Ledger card to party log
    DmApprove,          // Queues non-blocking DM approval chip before revealing
}
```

* **Soft Guardrails:** If the actor is `Silenced` or inside a *Silence* zone, the button displays a `warn` badge (`SILENCED — gesture only?`) without hard-locking the action.

### 5.3 Tier-0 DM Overrides & Roll-to-Reveal

* **Tier-0 Override:** Top of the specificity cascade (`DmOverride(RevealTarget)`). Every hidden entity exposes **`Reveal to All`**, **`Reveal to [Player ▾]`**, and **`Re-hide`** in the DM cockpit — overriding failed passives, missing spells, or Rhai predicates.
* **Roll-to-Reveal:** Right-clicking a hidden entity triggers **`Request Roll (Perception / Investigation)`**. The resulting `RollCard` in the DM log includes a one-click **`[ Reveal Linked Object ]`** button for immediate reveals or fail-forward rulings.

---

## 6. Out-of-Combat Scenes, NPC Spotlights & Shop Ledgers

### 6.1 `SceneMode` Extensions

* **`TacticalGrid`:** Standard 5-ft Laser-Cut 2.1D / `.uvtt` combat scene.
* **`Backdrop` (TotM):** Gridless atmospheric plate with optional pinned PC/NPC portrait rail.
* **`WorldMap` / `TownHub`:** Gridless or hex map with macro travel ruler (miles/days), Party Marker token, and clickable pins linked to sub-scenes, Shale blocks, NPC Cards, or Shops.
* **`Landing`:** Flat Ledger resting dashboard (in-world date, active Clocks, party portraits, recent `LedgerSlip`s).

### 6.2 NPC Spotlight & Shop Ledger Cards

* **NPC Spotlight Card:** Flat `surface_alt` modal pushed via the standard `LedgerSlip` drag-to-player / `[ ALL PLAYERS ]` / `[ PUBLIC SCREEN ]` flow. Displays portrait, name, epithet, faction badge, public blurb, and `FieldPolicy`-gated footnotes. Persists in players' corner Handout Ledger under an `NPCs` filter.
* **Shop Ledger Card:** Tabular `LootParcel` with unit prices, stock counts, and weight.
* **Atomic Checkout:** Player purchases route through the single-writer actor loop to atomically verify coins and remaining stock, deduct currency, grant the item via `combat_revision`, and log a receipt.
* **DM Controls:** Live price multiplier slider (e.g., `0.85×` / `1.25×`), per-item `DM Approval` toggle, and `FieldPolicy`-gated "backroom" stock rows.

---

## 7. Semi-Structured Shale Extraction & Inline `[gate]` Grammar

`blackletter_server` parses opt-in Shale notes (`pulldown-cmark` + `serde_yaml`) into strict `VttCardSpec` structs (`Npc`, `Location`, `Shop`). **Bevy never receives or renders raw Markdown.**

* **Recognized Frontmatter:** `vtt_type: npc | location | shop`, `title`, `epithet`, `faction`, `portrait`, `location`, `keeper`, `price_mod`, `scene`.
* **Recognized Headings:** `## Public` (or any paragraph with `^vtt-public`), `## Footnotes`, `## Stock` (Markdown table: `Item | Price | Stock | Gate`), `## Exits`, `## Residents`. All other headings (e.g., `## DM Notes`) are completely ignored and never leave disk.
* **Plain-Text Stripping & Safe Reload:** AST walker flattens allowed sections to plain text (stripping HTML/code blocks). Parse errors keep the last valid card live and emit a non-blocking DM warning chip (`filename.md line N`).
* **Unified Inline `[gate]` Grammar (`SenseGate`):**
  * Passives/Skills: `[insight 15]`, `[investigation 16]`, `[arcana 14]`
  * Senses/Spells: `[truesight]`, `[blindsight]`, `[tremorsense]`, `[spell:detect-magic]`
  * Languages/Tags: `[lang:draconic]`, `[tag:thieves-guild]`, `[faction:watchers]`
  * Hard Lock: `[dm-only]`
  * Combinators: `|` (OR) and `&` (AND), e.g., `[insight 15 | tag:thieves-guild]`

---

## 8. Asset Resolution, Campaign Layout & Configuration Tiers

### 8.1 Asset Path Resolution Order

For paths referenced in Shale notes (e.g., `portrait: assets/mara.webp`):

1. **Note-relative** (`./...`)
2. **Vault-relative** (`<vault>/...`)
3. **Campaign-explicit** (`campaign://...`)

Paths are canonicalized, checked against root-escape traversal (`..`), hashed via `blake3`, and served strictly as `/assets/<hash>.webp`.

### 8.2 Campaign Folder Structure

```text
my-campaign/
├── campaign.toml              # Campaign manifest, rules, vault_path, upload & fog defaults
├── vault/                     # Default Shale vault (optional if campaign.toml points externally)
│   ├── .shale/                # Shale metadata, mcp.lock, pending-edits/
│   ├── npcs/                  # vtt_type: npc
│   ├── locations/             # vtt_type: shop | location
│   ├── handouts/              # vtt_handout: true
│   └── assets/                # Author-managed portraits, scans, regional maps
├── corpus/                    # BYO 5e packs (monsters, spells, items)
├── maps/                      # Native Draft Mode (.blmap) & imported .uvtt/.dd2vtt
├── templates/                 # Saved MapSlab room templates & prefabs
├── scripts/                   # Campaign Rhai scripts (house_rules.rhai, items/, traps/)
├── journals/                  # Periodically flattened player .md logs
├── assets/
│   ├── stamps/                # Custom DM vector/PNG stamps
│   └── uploads/               # Sanitized player uploads (<blake3>.webp)
└── .blackletter/              # Runtime/derived state (exclude WAL/cache/secrets from Git)
    ├── state.sqlite           # Authoritative SQLite WAL (events, sessions, inbox, yrs CRDT)
    ├── secrets.toml           # Local DM bearer token & iroh key (mode 0600, never synced)
    ├── snapshots/             # Atomic JSON backups
    └── cache/                 # Baked SDF textures, blake3 corpus manifests
```

### 8.3 Three-Tier Configuration Split

1. **Machine / User Global** (`~/.config/blackletter/config.toml` or `%APPDATA%\blackletter\config.toml`): Local UI theme, font scale, keybind overrides, audio mutes, `PresentMode` override, global `MapSlab` template path, default port.
2. **Campaign** (`<campaign>/campaign.toml`): Title, `vault_path`, diagonal math (`5-5-5` / `5-10-5`), default fog mode, `player_uploads` policy, whisper transparency, enabled `scripts/`.
3. **Live Runtime & Player State** (`<campaign>/.blackletter/state.sqlite`): `PlayerId` tokens, player personalization, persistent handout inbox & unread state, `yrs` journal CRDTs, item/feature instance state, and combat/map events.
