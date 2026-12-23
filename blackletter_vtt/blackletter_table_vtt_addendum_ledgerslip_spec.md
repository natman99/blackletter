# Blackletter Table — VTT Addendum & `LedgerSlip` Specification

This addendum captures all features, extensions, and architectural refinements added following the comparative VTT analysis (Roll20, FoundryVTT, Fantasy Grounds, Beyond Tabletop, Game Master Engine, Tableplop, Tabletop Simulator, TaleSpire, Let's Role, and Role).

---

## 1. Core Additions Inspired by Other VTTs

### 1.1 Clipboard "Slabs" (`bl-slab:`) & Saved Room Templates
Unify prop prefabs, clipboard sharing, and reusable room libraries under a single `MapSlab` primitive in `blackletter_map`:
* **Local-Origin Geometry:** Stores floor CSG ops, wall/door edge overrides, tactical vector stamps, point lights, `Zone`s, and optional Layer 1 encounter anchors relative to a grid-snapped `(0, 0)` origin.
* **Clipboard & Disk Modes:** Copy-paste selected rooms as compressed, base64-encoded `bl-slab:...` text strings (`Ctrl+Shift+C` / `Ctrl+Shift+V`) for instant sharing over Discord, or save the exact same struct as readable JSON/TOML in `<campaign>/templates/`.
* **Live Ghost Placement & Snapping:** Pasting or picking a template from `/` renders a live monochrome ghost (`r` rotate 90°, `f` mirror). Committing unions overlapping floors and snaps flush walls/doors automatically. Tagging doors as `Connector`s enables edge-to-edge Lego snapping and lets the built-in dungeon generator pull custom templates.
* **Treasure-Coupled Templates:** Templates can bundle optional `LootParcel` or `NoteSlip` seeds that automatically drop into the DM Staging Pile when the room is stamped.

### 1.2 Segmented & Wired Ledger Clocks
* **Ledger Clocks:** Native 4-, 6-, 8-, and 12-segment progress rings rendered in flat hairline rules (`accent` / `warn` fills) on the HUD rail for ritual countdowns, dungeon alarm levels, or chases.
* **Wired Rhai Hooks:** Completing a clock's final segment can trigger a one-line Rhai hook—previewing a **Phase Layer swap** (*Dry* → *Flooded*), firing a **Silent Tome Update**, or activating a staged `Layer 1` encounter.

### 1.3 Quick-Play Ergonomics
* **One-Key Token Light Toggle (`L`):** Immediately toggles a selected token's torch, lantern, or light spell, recalculating `.uvtt` lighting and LoS on the spot.
* **Numeric Action Bar (`1–9`):** Compact pinned shortcut rail for frequent rolls, spells, or Rhai macros.
* **Touch-Friendly `blackletter_web`:** Mobile/tablet-friendly layout so in-person players at a physical table can join on a phone or iPad to move tokens, view handouts, and log physical rolls.
* **Anonymous Safety Tools (`/xcard`):** Discreet X-Card / Pause button in both native and web clients that sends a non-blocking alert chip directly to the DM.

### 1.4 Portable Adventure Bundles (`.blmod`) & Session Folio PDF
* **Adventure Bundles (`.blmod`):** Single export/import archive bundling a `blackletter_dungeon` graph, linked `.uvtt`/Draft Mode scenes, room templates, Layer 1 encounters, and local corpus overrides.
* **Printable "Session Folio" PDF:** Pairs **Iron-Gall Ink & Vellum** tiled 1-inch = 5-ft battlemat PDFs with delivered handouts and party journals into a clean, archival zine export.

---

## 2. Unified `LedgerSlip` System (Notes, Items, Loot & Random Deals)

Instead of building a document browser inside Bevy, notes, items, loot caches, and card decks all share one tactile **`LedgerSlip`** object on DM `Layer 1`—flat `surface_alt` cards with a 1px `border_strong` hairline edge, title header, and semantic tags (`DRACONIC`, `DECOY`, `IMAGE`, `DECK`).

```rust
pub enum HandoutSource {
    ShaleBlock { path: String, block_id: Option<String> },
    AdHoc { title: String, body: String },
}

pub enum SlipPayload {
    Note {
        source: HandoutSource,
        language_gate: Option<String>,
    },
    Item {
        item_ref: Uuid,
        qty: u32,
        identified: bool,
        decoy_view: Option<ItemDecoy>,
    },
    LootParcel {
        title: String,
        items: Vec<ParcelItem>,
        coins: Coins,
        claim_mode: ClaimMode,
    },
    /// Shuffled pool of clues, rumors, loot, or index cards (Tarokka, Deck of Many Things)
    Deck {
        title: String,
        cards: Vec<SlipPayload>,
        draw_mode: DrawMode, // WithoutReplacement | WithReplacement
    },
}
```

### 2.1 DM Staging Pile & Drag-to-Deliver
* **Corner Pile:** Prepped slips for the active scene collect in a neat, draggable stack in the corner of the DM canvas. Delivered slips display small recipient pips (`A`, `B`, `ALL`, `PUBLIC`) along the bottom edge.
* **Drag-to-Player:** Drag a slip onto a PC token or initiative-rail portrait to deliver a note or grant an item directly via `combat_revision` delta.
* **Ghost Drop Zones:** Picking up a slip reveals two hairline targets at the top of the viewport:
  * **`[ ALL PLAYERS ]`** — Runs through `FieldPolicy` and language gates and delivers to every PC.
  * **`[ PUBLIC SCREEN ]`** — Opens a clean read-only modal on `Layer 0` (Discord stream / TV window).
* **Drop-on-Map (`LootParcel`):** Dropping a `LootParcel` onto a `Layer 0` floor tile spawns a monochrome chest/cache marker (switching visually between full and empty) that adjacent players click to claim items or split coins.

### 2.2 Random Distribution / Shuffle-Deal
* **Random Clue & Loot Pools:** Load any list of clues, rumors, secret objectives, or items into a `Deck` slip (either from a Shale list/frontmatter block or an ad-hoc list).
* **Flexible Dealing:**
  * **Deal $N$ to One Player:** Drag the `Deck` slip onto a PC token (or right-click → `Deal Random...`) to draw $N$ random entries directly to that player.
  * **Deal Round-Robin to Party:** Drag onto `[ ALL PLAYERS ]` to shuffle and deal 1 (or $N$) unique entries to each PC without duplicates (e.g., handing out distinct tavern rumors or secret motives).
  * **Deck Controls:** Shuffle in the corner pile, peek at the top card on `Layer 1`, draw with or without replacement, and track remaining count (`7/12`) on the slip badge. Every dealt card becomes a normal tracked slip with full `FieldPolicy`, language-gating, and `Retract` support.

### 2.3 Zero-Menu Shale Sync & Improv Sticky Notes
* **Passive Frontmatter Auto-Staging:** No new menus or buttons in Shale. `blackletter_server` watches the campaign vault via headless `shale-core`. Saving a note with frontmatter auto-stages it in the matching scene's Staging Pile:
  ```yaml
  vtt_handout: true
  scene: crypt-4b
  language: draconic
  update_channel: silent
  ```
* **Paste-to-Spawn (`Ctrl+V`):** Paste a Shale block ref (`crypt-f2.md#^altar-inscription`) or plain text onto the Bevy canvas to spawn a slip immediately.
* **Lightweight Improv Stickies (`Shift+N`):** Spawns a plain-text title + short body slip on `Layer 1` for quick riddles or passwords (strictly no Markdown toolbar or full text editor in Bevy). Exported to `<campaign>/journals/adhoc-slips.md` at session end.

### 2.4 Instant Retract (Hard Kill-Switch)
Clicking an active recipient pip (or **Retract All**) dispatches `HandoutCommand::Retract { slip_id, target }`:
* Immediately updates SQLite WAL and broadcasts `ServerMessage::HandoutRetracted { slip_id }`.
* Every targeted client (`blackletter_web`, Blackletter GPUI, and `Layer 0` `PublicScreen`) **instantly closes any open modal** showing that slip, purges the cached payload from memory, removes it from the player's ledger, and reverses any granted item delta.
* The slip remains intact in the DM Staging Pile so flags (`language`, `Decoy`) can be fixed and re-sent.

---

## 3. Dual-Channel Updates: Silent vs. Announced

Every slip mutation carries an explicit `UpdateNotice` channel:

```rust
pub enum UpdateNotice {
    Silent,                         // Swaps payload in background; zero toast, zero unread pip
    Subtle,                         // Lights up corner Ledger unread pip; no toast or modal
    Announced { force_open: bool }, // Fires HUD action chip (+ optional modal reveal)
}
```

* **Silent Channel ("The Living Tome"):** Updates `content_rev` in SQLite WAL and pushes the new projected payload quietly. Clients swap the cached text with **no badge, toast, or sound**—players only discover the change when they next open the tome. Configurable per-note via Shale frontmatter (`update_channel: silent`).
* **Announced Channel (Dramatic Reveals):** Fires a non-blocking HUD chip (`Updated: Tome of the Ashen Lord`), lights up the `accent` gold unread pip, and optionally opens the modal.
* **Rubricated Revisions & Marginalia:** Announced or newly translated updates can optionally highlight newly revealed lines in `accent` gold or `danger` crimson. Players also get a personal **Marginalia** column attached to any received slip for theories/notes without touching the DM's canonical text.

---

## 4. Persistent Player Sessions & Collaborative Journals

### 4.1 Persistent Per-Player Inbox (SQLite WAL)
* Bind receipt state to the authenticated **`PlayerId`** (bearer token / login) rather than ephemeral WebSocket connections.
* Store `(player_id, slip_id, delivered_at_seq, last_read_rev, unread: bool)` and a persistent **Notification History** (pending `RollRequest`s, whispers, item grants, handout reveals) in SQLite WAL.
* On reconnect or browser refresh, `SessionHydrate` restores all authorized slips, unread counts, and pending chips. Opening a slip in `blackletter_web` sends `AckRead { slip_id, rev }`, clearing the unread pip in Blackletter (GPUI) as well.

### 4.2 Player Handout Ledger & Non-Vim Journal Editor
* **Player Handout Ledger (VTT):** Received slips land in a compact corner tray (`HANDOUTS · 4`) mirroring the DM Staging Pile, lighting up in `accent` gold on new announced arrivals for quick read-only reference mid-combat.
* **Standard Non-Vim Editor (Blackletter GPUI & `blackletter_web`):** Full **Journal Tab** with familiar standard editing controls (no vim bindings required) containing:
  1. **Received Handouts** (read-only, synced live with updates and retractions).
  2. **Personal Notebooks** (default **Player + DM Visible**, explicitly badged `Visible to DM`, with a one-click `Share with Party` toggle).
  3. **Shared Party Journals** (Quest Log, Loot Ledger, NPC Tracker).
* **Wi-Fi-Safe CRDT Sync (`yrs` + `yjs`):** Shared party journals use `yrs` (Rust) in Blackletter GPUI / `blackletter_server` and `yjs` (JS) in `blackletter_web`, persisted as compact CRDT update logs in SQLite WAL. Players can keep typing offline if Wi-Fi drops and merge cleanly down to the character on reconnect.
* **Loop-Back to Calmwater & Shale:** `blackletter_server` periodically flattens CRDT journals into plain `.md` files in `<campaign>/journals/` (atomic temp-fsync-rename) so Calmwater can compare party notes against canonical DM notes during post-session compaction.

---

## 5. Updated Phase Integration Map

| Feature | Target Phase | Implementation Home |
| :--- | :--- | :--- |
| **Clipboard Slabs (`bl-slab:`)** | **Phase 1 & 2** | `blackletter_map` codec (P1); `Ctrl+Shift+C`/`V` ghost placement in Draft Mode (P2). |
| **One-Key Token Light (`L`)** | **Phase 2** | `blackletter_vtt` + `blackletter_table`. |
| **Saved Room Templates & Treasure Coupling** | **Phase 3** | `<campaign>/templates/`, `/` picker, `Connector` snapping, slab-bundled `LedgerSlip`s. |
| **Segmented & Wired Ledger Clocks + `1–9` Bar** | **Phase 3** | `Clock` state + Rhai hooks in `blackletter_table`; HUD rings & action bar in `blackletter_vtt`. |
| **`LedgerSlip` Pile, Random `Deck` Deal, Dual-Channel Updates & Retract** | **Phase 3 & 4** | Core state, SQLite WAL `PlayerId` inbox, Shale frontmatter watcher, and `Deck` shuffle/deal in `blackletter_server` (P3); Bevy drag-to-deliver & stickies (P3); `blackletter_web` & Blackletter GPUI Journal Tab + `yrs`/`yjs` CRDTs (P4). |
| **Mobile `blackletter_web` + `/xcard`** | **Phase 4** | Responsive touch layout in `blackletter_web`; anonymous DM pause chip in `blackletter_protocol`. |
| **Adventure Bundles (`.blmod`) & Session Folio PDF** | **Phase 5** | `blackletter_cli` & `blackletter_server` archive/export pipelines. |