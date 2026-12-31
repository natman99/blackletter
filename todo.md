Agents can check off items with ~~crossout~~ and should append the commit hash and date after a finished item

vtt: ~~Check on picking when we have more ui - currently using a work-around that bypasses the picking backend for bevy~~ re-checked 2026-12-23: UI chrome DOES use the picking backend (Activate events, Pickable::IGNORE on roots); only table clicks stay geometric (press-vs-release semantics + two-camera render-layer filtering still block sprites there). Revisit when per-window selection/player input lands

vtt: ~~look at `PresentMode::Mailbox` and `AutoNoVsync` (if not supported by nvidia driver) to fix niri's offscreen throttling bug~~ cda8470 2026-12-23 (Mailbox on both windows; bevy 0.20.1's chooser falls back Mailbox->Immediate->Fifo with a log line, verified in vendored sources)

vtt: ~~draft mode pill doesn't update state when pressing new states until the mouse moves to reset it~~ 99f6137 2026-12-22

global: check on blackletter's vault reading once vtt live updating is added - make blackletter auto-update items from the vault?

Expand blackletter corpus system to have vtt assets + base assets all in one pack?

~~Vtt: on a token's turn, show its starting position and absolute distance (in movement tiles) from that (for revisions or corrections)~~ f691754 2026-12-23 (ghost pip at selection-time cell + `turn N ft` in the pill)

~~Vtt: add absolute distance number for measuring spells~~ f691754 2026-12-23 (selected-token -> cursor grid_distance in the pill; amber + `(no LoS)` when a wall breaks the line — soft warning, no hard block, per the plan's UX invariant)
~~Vtt: moving over tokens doesn't display a yellow path even though they count as difficult terrain to move through~~ aeb9a62 2026-12-23 (draw_preview was reading TableMap; the difficult flag lives in the per-preview grid — now harvested into MovePreview.difficult, regression-tested)

~~Vtt: fix hotkeys on player window - remove buttons that shouldn't work, and also many buttons just affect the DM window from the player window~~ c35998e 2026-12-30 (InputOwner tracks keyboard ownership from window focus first in the frame; every DM-side hotkey/pointer/wheel system gates on dm_owns_keyboard via run_if; camera_input + pull_key stay focus-routed by design; the broadcast tray advertises only what it responds to, brush buttons ride the DM tray only; headless test pins both directions)

Vtt: Phase 3a live zones — ~~zone_tags seam on DatabaseSpell (pack rows author them, kebab-case FromStr grammar)~~ 61ab2bb 2026-12-23; ~~PlaceZone/EndZone actor handlers (tags resolved server-side from the corpus slug, client-minted ZoneId survives WAL replay, shape clamp, duration->rounds cap)~~ 7171b65 2026-12-23; ~~z/[ ]/q zone brushes + ghost preview + mirror ZoneView stacks (aoe_fill/aoe_stroke shared materials, hidden=DM layer) + config packs= layered corpus~~ 039807c 2026-12-23. Fixture: test-assets/campaign-pack shadows spike-growth with difficult-terrain/movement-hazard/hidden. NOT yet verified interactively: the headless gui display delivers pointer events but not key events (wlrctl focus fails) — drive z/q by hand on the real desktop.

~~Vtt: zone tethering + effects sidebar (concentration links)~~ 3e4f634/318f45b/4d2b896/9f8163d/6ad5dcc 2026-12-31 — ~~LinkZone command (2014 exclusive concentration: the actor drops the caster's old concentration first, tears its zones down, logs it; ZoneLinked + ConcentrationSet bodies; undo captures both casters; WAL replay shares apply_link)~~; ~~map badges per placed zone (zoom-compensated chip, 1px casing + role border, click select, x chip / Delete removes)~~; ~~drag badge -> dashed arcane hairline -> drop on token (map body or rail row) links it (one gesture: release without movement stays the click)~~; ~~standing tethers, hover-gated (caster / badge / line / rail row)~~; ~~sidebar split into CREATURES + EFFECTS sections (structural containers, so a roster rebuild can't sink creature rows below effects rows)~~. Same caveat as Phase 3a: the headless display delivers pointer but not key events — drive the badge click + drag by hand on the real desktop.

Global: make installer script + desktop/app launcher shortcuts for Linux + Windows. Add icon to Windows executable(s)

gui: remove duplicated theme crate (merge to blackletter_theme)

~~Global: split up monolithic files in the codebase~~ done 

vtt: side portrait bar: single click -> select, double click -> focus camera on target (not the same as DM focus call, viewport-owned camera only)

scripting: do a full audit and upgrade - fix sub-optimal apis and add in apis for new features that changed

~~vtt: MASSIVE refactor - move everything into its own plugins, do NOT have massive main file handling every last system and resource~~ a35d69a 2026-12-30 (per-module Plugins own resources/observers/shaders; app.rs owns the layer contract, Boot startup sets, and the Update frame pipeline; main() is bootstrap-only; boot verified headlessly)

vtt: start using BEVY TESTS to make sure bevy plugins start and run: remove runtime crashes

vtt: shaders go in assets/shaders, not dumped in src/

vtt: visual polish of zone shader & distance display

Global: update skills to match new features and api changes

gui: add ability to directly add ASI in feat add menu 

vtt + gui: in gui app rolls go to vtt logs if connected

wiki: typing in the search bar doesn't scroll to the new item if the focused item changes

Global: make sure PB scaling meters and bonuses scale properly when leveling up

workshop:  undo redo in monster workshop

gui: clear display preview when all apps close
