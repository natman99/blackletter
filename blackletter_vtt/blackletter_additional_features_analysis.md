Your architecture already covers the hard, differentiating problems (multi-window shaders, transactional state, Shale integration, dynamic perception). What's left are mostly **"muscle memory" table stakes**—small ergonomic habits DMs and players carry over from Roll20, Foundry, and Owlbear Rodeo that make a new VTT feel broken on night one if they're missing.

---

## 1. High-Friction "Muscle Memory" Blockers

If a DM or player switches to Blackletter Table for a session, these are the everyday habits they will reach for instinctively:

* **Raw Image Import + 30-Second Grid Calibration:** Native Draft Mode and `.uvtt` are great, but most DMs still grab static PNG/JPG battlemaps from Patreon or Reddit and drop them straight onto the board. You need a dead-simple **Grid Aligner** (drag-and-drop image → set columns/rows or draw a 3×3 calibration box over the map's baked-in grid + 1px X/Y nudge) so a flat image is playable in under a minute.
* **Zero-Account Link-to-Join (`blackletter_web`):** Requiring players to create accounts or install software is the #1 onboarding blocker for one-shots and casual tables. Let players open a single invite link, pick their character (or enter a name), and auto-mint/persist their `PlayerId` session token in browser storage with zero signup flow.
* **Table Pause (`Spacebar`):** Foundry's single most-missed feature when DMs try other VTTs. Tapping `Space` locks all player token movement (with a quiet `PAUSED` badge on the top bar) while you read boxed text, place a trap, or adjudicate a surprise round—preventing players from wandering into fog mid-narration.
* **Inline Token Math (`-12`, `+5`) & Quick HUD:** Clicking a token and typing `-12` or `+5` directly into an inline HP box (Roll20's bubble math / Foundry's token HUD), plus one-click elevation adjustment (`+20 ft` flying badge) and quick status toggles without opening a sheet or side panel.
* **Drag Waypoints, Multi-Select & Multi-Tile Sizing:**
* Dragging a token and tapping `Space` / right-click to drop **waypoints** around corners while seeing live remaining speed (`20 / 30 ft`).
* **Box-selecting** multiple tokens to move the whole party down a corridor together.
* Native **multi-tile footprints** (`2×2` Large, `3×3` Huge, `4×4` Gargantuan, plus Tiny) and token rotation/facing.


* **Force Camera Pan (`Shift+Ping`) & "Pull Party to Scene":** Holding `Shift` on a ping to snap every connected viewport to a specific tile (e.g., the boss kicking open the door), plus a one-click ribbon/button to pull all players onto a new map simultaneously.
* **Blind GM Rolls (`/blind`) & Quick Chat Dice (`/r 1d20+5`):** Players expect to type `/r 4d6kh3` directly in the log/command bar without opening a sheet, and DMs rely heavily on **Blind Rolls** (player clicks Stealth/Perception/Death Save → only the DM sees the die result, preventing accidental metagaming).

---

## 2. Obvious Functional Gaps Still Unspecified

These aren't instant blockers, but they come up in almost every 5e campaign and slot cleanly into your existing primitives:

* **Token-Attached Moving Auras:** You have static `Zone`s (*Web*, *Rubble*), but 5e relies heavily on **moving auras** (*Spirit Guardians*, *Aura of Protection*, *Darkness* cast on a shield). Allowing a `Zone` to bind its origin to an `ActorId` so it travels with the token—and fires `on_enter` Rhai triggers as it sweeps across enemies—covers a huge chunk of 5e combat.
* **Manual Fog-of-War Brush / Polygon Tool:** Even with dynamic LoS shaders, DMs constantly need a simple manual fog brush/rectangle/polygon to reveal or re-hide areas on gridless World Maps, Theater-of-the-Mind backdrops, or whenever a wall seam acts up mid-combat.
* **Auto-Numbering & 2-Second "Scratchpad" Tokens:** Dropping 6 copies of a Skeleton onto a map should auto-tag them (`S1–S6`) with optional rolled HP variance. Equally important: a quick **"Generic Token"** spawn (Name + HP + AC + Size) for unprepped improv NPCs without authoring a corpus entry first.
* **Expanded Wall Sub-Types in Draft Mode:** Alongside solid walls, doors, secret doors, and `TerrainWall` (pillars), include **Windows** (blocks movement, allows sight), **One-Way Walls** (balconies, cliffs, arrow slits), and **Invisible Walls** (*Wall of Force*, pits—blocks movement, not sight).
* **"On Deck" Turn Alerts:** Beyond highlighting the active turn, send a quiet **"You're On Deck"** ping to the *next* player in initiative (plus an optional non-punitive turn timer). It's one of the highest-impact quality-of-life features for keeping 5e combat brisk.
* **Weighted Rollable Tables (`1d100`):** You already have `Deck`s (draw without replacement for clues/Tarokka), so adding standard weighted Rollable Tables (random encounters, Wild Magic Surge, loot tables) with one-click roll-to-`LedgerSlip` is almost free.
* **Staircase / Portal Scene Transitions:** Marking a staircase or doorway region so walking a token onto it prompts (or automatically executes) a jump to Floor 2 or a linked sub-scene.
* **Character / Statblock Quick-Import:** Rebuilding existing character sheets and monsters from scratch is one of the biggest reasons groups stay stuck on Roll20 or Foundry. Even with a strict BYO-content philosophy, a clean CLI/JSON importer (or a plain-text statblock parser) removes the migration wall.
* **Explicit Stance on Ambient Audio:** Foundry and Roll20 ship built-in audio playlists and positional ambient sounds (crackling hearths, rain). You don't need to build a full audio mixer if your group uses Discord/Kenku FM—just decide upfront whether to skip audio completely, add a minimal per-scene local ambient loop, or emit a `scene_mood_changed` webhook/MCP event so external audio tools stay in sync.

---

### Priority Triage for Adoption

| Priority | Features |
| --- | --- |
| **Must-Have for Session 1** | Static PNG/JPG Grid Calibrator, Zero-Account Invite Link, `Spacebar` Pause, Inline `-12`/`+5` Token HP Math, Box-Select + Waypoints, Multi-Tile Sizes, `Shift+Ping` Force Pan, Blind GM Rolls, Manual Fog Brush. |
| **High-Value Polish** | Moving Token Auras, Auto-Numbered / Scratchpad Tokens, Window & One-Way Walls, "On Deck" Turn Alerts, Weighted Rollable Tables, Staircase Transitions. |
| **Explicit Scope Calls** | Ambient Audio (skip vs. webhook), 3D Dice (likely skip to preserve the crisp Ledger aesthetic, though worth noting some players miss them), and External JSON Import tools. |

