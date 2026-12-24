# The Log as Structured Event Ledger — adaptation to repo state

Adapted from the user's plan (2026-12-23). The repo already implements a
large part of it; this doc maps plan → reality, corrects what doesn't fit,
and sequences the rest. Commit refs are current as of `2817f7c`.

---

## 1. What already exists (plan → repo)

| Plan concept | Repo reality |
| --- | --- |
| Canonical append-only stream (`seq` in SQLite WAL) | **Built.** `blackletter_server/src/wal.rs`: every accepted command appends `(seq, op_id, payload)` before broadcast; exit gate proves exact replay reconstruction. |
| Non-destructive reverts (`Reverted { target }`, dim + UNDONE pill) | **Built, client side.** `Undo {}` emits `MessageBody::Undone { op_id }`; the log strikes the reverted entry (`↩` + dim). WAL rows are never deleted. |
| `Vec<LogSpan>` (never formatted text) | **Built as `LogSegment`** (`src/log.rs`): `Text` \| `Entity { kind, id, label }`. `EntityKind::{Token, Spell}` live; `Creature, Item` reserved. |
| Zero-breakage deep links (stable ids, not names) | **Built.** Segments carry `TokenId`/slug strings; `FromStr` on id newtypes (`3900a4d`) round-trips them. |
| Click entity → select on field | **Built for tokens** (`on_log_row`: token segment click selects). Camera-pan-if-offscreen: not built. |
| Roll rows as reaction entry point, last-5 window | **Built** (`ReactionTarget`, `recent_roll_ops(5)`). |
| Per-viewer secrecy of entity names | **Partly built, different shape.** The zero-leak invariant resolves policy *server-side before broadcast* (`hp_policy`, viewer-resolved projections). Bodies carry `TokenId`, never labels — the client resolves labels from its mirror, which already holds the viewer-resolved decoy view. So decoy renaming of log spans works for free; what's missing is *entry-level* secrecy (DmOnly bodies: whispers, hidden ticks) — that's Phase 4 fan-out, see §3. |
| Undo/redo as events | **Half.** Undo exists (`Undo {}` → snapshot restore → `Undone` body, replay-exact). **Redo does not exist** in the actor. |

## 2. Corrections where the plan doesn't fit the repo

1. **`inverse_ops: Vec<TableMutation>` — don't.** The actor's undo is
   snapshot/restore (`TokenSnapshot`, protocol `commands.rs:163`): push
   the pre-mutation snapshot, `UndoState` restores it, replay reproduces
   it exactly (tested). `TableMutation` is a *plan* type; Rhai is not
   wired into the actor at all (Phase 4), so inverse-op synthesis has no
   producer yet. Keep snapshots; when Rhai lands, its mutation batch
   becomes one undo group, not a new undo mechanism.

2. **`tx_id` — adopt, and let it do double duty.** Add `tx_id: Option<Uuid>`
   to `ClientCommand`. Undo pops the newest *group* (all snapshots sharing
   a tx_id restore atomically). The same `tx_id` is the collapse key for
   the ledger UI: an AoE that sends N `ApplySheetDelta` commands renders
   under one parent row (the plan's `parent_seq` — but client-side
   grouping by `tx_id` needs no new protocol field beyond the id itself).
   **Real gap this exposes: zones are not undoable today.** The snapshot
   push is token-scoped (`actor.rs:630`); `PlaceZone` has `token: None`,
   so zone placements never enter the undo stack. Fix: encounter-scoped
   snapshots (or a zone snapshot variant) when tx groups land.

3. **`visibility` is not a stored field — it's the projection.** The plan
   stores `Public | Players(..) | DmOnly` per entry. The repo's invariant
   is the opposite: the actor decides per-session *at fan-out* what bodies
   a session receives; a session never receives what it can't see, so the
   client log needs no visibility column (absence, not a flag — same as
   hidden tokens). Entry-level secrecy arrives as new `MessageBody`
   variants (whisper, hidden tick) with per-session routing in Phase 4.
   `Players(Vec<PlayerId>)`: `PlayerId` doesn't exist; identity today is
   `SessionId`. Phase 4 mints player identity; until then, DM-only is
   the only tier and it's structural (the player window's projection).

4. **`seq` on client entries: keep as-is.** Client `LogEntry` already
   stamps the WAL `seq` on confirm (pending rows carry `u64::MAX` until
   the `Applied` ack). Linkage uses `op_id` (client-minted, stable);
   `seq` is display/audit truth. Don't re-key the client log on seq.

5. **`vtt://session/log` MCP resource: replay, don't materialize.** The
   WAL is the ledger; the exit gate already proves replay == live bodies.
   The resource replays rows, collects the projected `MessageBody` stream,
   and renders spans — starred rows weighted. No second log table, no
   sync problem. Cost: `blackletter_cli` (main workspace) needs a
   rusqlite dep (or a `blackletter_server` re-export) — **decision D3**.

6. **Layout: the plan's right-rail dock fits the chrome model; the
   floating panel was a first cut.** Chrome is absolute-positioned bands
   (deliberate — flex columns let short windows push the tray off-screen,
   `chrome.rs:288`). Docking the ledger under the inspector drawer means
   the log joins the `INSPECTOR_PX` band: `bottom = TRAY_PX`, `top` under
   the inspector header, hairline splitter as a drag handle (Phase 4
   polish; ship the fixed split first). Collapsed state: reuse the
   existing `RollToast` as the 2-line transient strip — it already exists.

7. **Rubrication bar: adopt, with the design-language's meanings, not the
   plan's ad-hoc set.** `docs/design-language.md` §colors fixes the
   vocabulary: `danger` = loss/error, `arcane` = spellcasting/references,
   `accent` = action/selection/rolls, `warning` = attention, `party` =
   who-not-how. Map: Move→`text_faint`, Zone/Spell→`arcane`,
   Roll/Reaction→`accent`, Rejected/Undo→`danger`, Round/Conc→`warning`.
   2px left bar as a child node (the gpui lesson: no `border_l_*` — in
   Bevy it's a 2px child `Node` with `BackgroundColor`, same pattern as
   the design-language's selection cursor).

8. **Virtual scrolling: defer.** The panel is capped at 200 rows
   (`LOG_CAP`); the archive is the WAL. Pagination belongs to the MCP
   recap path, not the live panel. Revisit if the cap ever bites.

9. **Entity kinds the plan names that don't exist yet** — `Condition`,
   `Zone` (as an entity ref), `Npc`, `Shop`, `Slip`: no protocol/table
   types for any of them. Reserve the enum variants; build them when
   their subsystems land (Slips/NPCs/Shop are the dungeon-crawl side,
   `blackletter_dungeon`).

10. **Hover popovers: 0.20 has the primitive.** `bevy_ui_widgets` ships
    `popover.rs` — hover/click popovers with positioning. The cross-
    highlight reticle reuses the existing `Ping` ring visual. No new
    widget needed.

## 3. Sequenced phases

### Phase 3b — ledger core (local app, no transport)
Exit gate: a scripted turn (move → zone → damage → roll → reaction)
renders as one grouped, rubricated, filterable ledger; `u` reverts the
whole group; the MCP-free parts of the plan's ASCII mockup work.

1. **DONE 2026-07-30.** `tx_id` on `ClientCommand` + grouped undo (atomic
   multi-snapshot pop) + **zone undoability** (encounter-scoped snapshot).
   Redo: push popped groups onto a redo stack; `Redo {}` command, `Redone`
   body. Exit gate: `scripted_turn_reverts_as_one_tx_group` (one `u`
   reverts move+zone+damage; replay rebuilds the merged group).
2. **DONE 2026-07-30.** Span upgrade: `Coord { x, y }` (click → ping the
   cell), `Roll { expr, total, nat }` (mono breakdown on hover),
   `Delta { amount, tone }` (damage/heal coloring); `round: Option<u32>`
   stamping (the client tracks the round from `RoundAdvanced`);
   rubrication bar per §2.7.
3. **DONE 2026-07-30** (Apply/Half/Break wired; Reveal awaits the Phase 4
   secrecy bodies). Inline actions: `LogInlineAction::{Apply, Half,
   Reveal, Break}` on concentration-prompt entries → wire to existing
   commands (`ApplySheetDelta`, `BreakConcentration`); committed actions
   flip to a muted checkmark (the entry records the action's op_id).
4. **DONE 2026-07-30.** Filter pills (`ALL / CMB / ROL / DM`-tier) +
   filter-by-selected-token (client-side, entries carry actor id + kind).
5. **DONE 2026-07-30.** Right-rail dock under the inspector + hairline
   splitter (fixed split first); collapsed → `RollToast` strip.
6. **DONE 2026-07-30.** Hover: token spans → `Ping` reticle + status
   tooltip; spell spans → corpus summary popover (`popover.rs`).

### Phase 4 — secrecy, players, chat (with the transport)
0. **DONE 2026-07-30.** The transport itself: `blackletter_transport`
   crate (v2 workspace) — session hub owning the actor thread, session
   registry, per-viewer fan-out; WS front-end (tokio-tungstenite 0.30);
   `AuthHook` / `CustomHandler` / `CustomFilter` seams (bearer tokens,
   iroh, and campaign custom content land behind them). Gates: 8
   byte-identity zero-leak tests + 5 hub gates + 1 WS loopback.
   Commit e42cf76.
1. **Partly DONE 2026-07-30** (the HP/zone/whisper half): per-viewer
   projection at fan-out re-renders HP through `hp_policy` (decoy bytes
   ≡ exact bytes), hidden zones absent-not-flagged, whispers routed by
   session, `DecoySet` DM-only (players get a plain `TokenHp`). Span
   *names* (decoy labels resolved into ledger spans for players) still
   ride the local ledger's projection — the fan-out bodies carry views,
   not spans.
2. **DONE 2026-07-30.** `Whispered { sessions, from, text }` is the
   internal routing body (the actor's `Say` arm emits it pre-gate); the
   fan-out converts it — recipients get `Chat { whisper: true }`,
   everyone else NOTHING. Hidden-tick entries: not yet (needs the
   per-turn tick model).
3. **Partly DONE 2026-07-30** (the guardrail half, transport-free):
   `TableActor.dm_session` refuses `Undo`/`Redo`/`StarEntry` from any
   other session (`NotPermitted`). Player identity (`PlayerId` ↔
   sessions) rides the transport.
4. Footer command input: `/r`, `/w @`, `: rhai` (the plan's DM REPL,
   plan §Phase 4) — chat is a new `MessageBody` family; spans make chat
   clickable for free (`@`/`#` autocomplete mints entity spans).

### Phase 4b — recap surface
1. **DONE 2026-07-30.** `vtt://session/log` MCP resource (`--vtt-log`):
   WAL replay → ledger text, starred rows leading; plus the
   `blackletter_cli recap <db>` subcommand. D3 resolved: rusqlite in
   the CLI — the schema lives in the shared `blackletter_wal` crate
   (writer + reader, no drift; neither calls the other).
2. **DONE 2026-07-30.** Bookmarks: `StarEntry { seq }` WAL command
   (DM-only via the 4.3 guardrail), surfaced as ★ rows; the recap
   weights them.

## 4. Decisions (board)

- **D1** Undo stays snapshot/restore + `tx_id` groups (not inverse_ops).
- **D2** Secrecy stays projection-time (no stored visibility field);
  entry-level secrecy arrives as new per-session bodies in Phase 4.
- **D3** MCP recap replays the WAL; needs rusqlite in `blackletter_cli`
  (main workspace) — needs explicit approval to add the dep.
- **D4** Ledger docks in the right rail under the inspector (replacing
  the floating panel), fixed split first, draggable hairline later.
