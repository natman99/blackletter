# Blackletter Visual Design Language — v1.1 (DECISIONS LOCKED)

Status: **locked for implementation.** All open questions resolved 2026-12-01
(see §11). Your v1 draft is the base; everything in it is adopted unless
noted. Gap-fills and gpui capability rulings are marked **[rule]**. Token
names are real `theme.rs` fns where they exist; proposed additions are marked
*(new)*. v0's governance sections (WCAG contract, semantic vocabulary,
accessibility floor) survive intact.

---

## 1. Ethos — The Typeset Ledger (adopted verbatim)

Precision over ornament; spatial restraint; one focal language: the selected
item is always the same burnished-gold cue. No shadows, no textures, no
filigree. Hierarchy = hairline rules + typographic weight + tabular alignment
+ controlled surface stepping.

**[rule] Governance stays:** every fg/bg pair this doc creates must pass the
WCAG gate test in `theme.rs` (4.5 text / 3.0 graphics / 1.5 structure,
adjacent-surface step ≥ 1.10). The doc describes intent; the test is the
contract. Never encode meaning by color alone (pips pair with `(3/5)` text,
badges carry words, errors carry text).

---

## 2. Layout, grid & chrome (adopted; gpui notes added)

- **4px base unit** (4/8/12/16/24). gpui spacing is already 4-multiples —
  formalize as a `DesignTokens` const module (spacing, sizes, radii) that all
  three tabs import.
- **Top bar 36px:** flat `surface()` strip + 1px bottom `border()`.
  D20 nib mark far left at 20×20: `assets/blackletter-transparent.svg` —
  it's `fill="currentColor"`, so gpui's `svg()` element tints it with the
  live theme: mark draws in `accent()` (gold nib on the surface strip).
  **[rule]** Prerequisite: the app has no gpui `AssetSource` yet — add a
  ~20-line path-based one in main.rs (no new crates; lean-deps rule).
  `assets/blackletter-solid.svg` stays for the desktop/GitHub icon only,
  never in-app.
  Tabs: active = 2px bottom `accent()` bar + `text()`; inactive `dim()`,
  hover `accent_hover()`. No pill fills.
- **Docked panes:** 1px `border()` hairline dividers between columns; no
  floating rounded cards, no inter-pane gutters (replaces v0's floating-card
  model — the chip panel and rail/list lose their rounded margins and dock).
  Surface stepping still applies *within* the dock: rail/list = `surface()`,
  detail = `surface_alt()`. Modals/pickers are the one place a card floats:
  `surface_alt()` + 1px `border_strong()` over `scrim()` — extend this to
  picker/ASI/level-up/class cards for a uniform card edge.
- **Bottom chrome 24px + 24px:** hotkey tray above the status bar
  (`surface()`, flush to window edges). **[locked] overflow policy:** the
  tray lists **view-specific keys only** (Spells shows cast/slot/expand keys;
  the globals — ctrl-1/2/3, ctrl-s, ctrl-z, ctrl-t, ctrl-O — are stable and
  live behind a new `?` help overlay listing all bindings). Keycaps mono
  `subtext()`, labels `muted()`. Layout is `min-h 24px` with clean wrapping,
  so even a long view-key set degrades to two lines instead of clipping at
  narrow widths. The `?` overlay is a Phase 1 deliverable. Status bar left: mode badge +
  campaign/character; right: theme name + transient feedback.
  **[locked]** Mode badge: `good()` in INSERT, `muted()` in NORMAL (gold
  stays reserved for action/selection). Bottom chrome grows 22px → 48px:
  accepted.

---

## 3. Typography (adopted, with two gpui reality checks)

| Role | Spec | gpui status |
| --- | --- | --- |
| Entry/section title | 18px/600, -0.01em | size/weight ✓; **letter-spacing unsupported** in pinned gpui — skip negative tracking |
| Pane/group header | 11px/600 caps | **[locked]** no tracking at all — thin-space injection breaks string search/copy and renders unevenly across fontconfig stacks; 11px/600 caps + `muted()` carries the hierarchy alone |
| Body/rows | 13px, 1.45 prose, 28px fixed rows | ✓ |
| Numeric/stat/modifier | 13px mono, tabular, right-aligned | ✓ — mono is tabular by nature; `FontFeatures([("tnum",1)])` available for sans numerals |
| Meta/chips/keys | 11px/500, 20px chips | ✓ |

**[superseded 2026-12-02, user request] Fonts:** mono = **JetBrains Mono**
everywhere (`design::MONO` — fields, picker, wizard, forms, dungeon
canvas, keycaps). Sans/body = **Allo** (OFL, user-supplied; the variable
face's registered family is **"Allo Variable"**, `design::SANS`, set on
the app root div and inherited). A missing family degrades through
gpui's built-in fallback stack (ends in Noto Sans/DejaVu), never a
crash. The font pack ships weights 400-900 (reissued pack), so body text
renders true Regular.

---

## 4. Component primitives (adopted; my rulings where the draft was silent)

- **Selection cursor:** `raised()` fill + 2px left `accent()` bar (as a child
  div — `border_l_*` helpers don't exist in pinned gpui). Replaces today's
  fill-only `raised()` rows. The left bar gives the j/k scroll an instant
  vertical track.
- **Buttons:**
  - Primary: `accent()` fill + `accent_text()`, 4px radius. **One per view.**
  - Secondary: 1px `border_strong()`, **transparent fill**, `text()`.
    **[rule]** Pin button migrates from its current surface-fill to this.
  - Destructive: **[rule]** keep the arm-twice pattern; armed state swaps
    text + border to `danger()`. No danger fills — a red bar isn't ledger.
- **Chips:** 22px h, 4px r. Off: `surface_alt()` + 1px `border()`. On:
  `raised()` + 1px `accent()` border + `accent()` text.
  **[rule]** WCAG test gains "accent text on raised" per palette; if a
  palette fails the floor, that palette's chip-on text falls back to `text()`
  + accent border only.
- **Badges:** pill (`rounded_full` ✓ exists), 18px, 11px caps, semantic-color
  text on a 15%-alpha tint of the same color *(new: `tint()` helper in
  theme.rs returning Hsla with alpha)*. OWNED=`good`, ELIGIBLE=`arcane`,
  CONC=`warn`. Provenance tags (SRD/pack/custom) stay Ghost.
- **PipMeter:** one component. Available = 8px filled circle (`arcane()`
  spell slots, `accent()` class resources); spent = 1.5px `border_strong()`
  ring. Right-aligned fixed column + `(3/5)` counter. Replaces the `●/○`
  text pips in `row_pips` with custom paint (dungeon precedent).
- **Inputs:** the existing FieldElement pattern is the standard — a
  `room_fill()` box with a 1px bottom edge: `room_border()` at rest,
  `accent()` while focused (implemented in `field.rs` paint; every
  search/DSL/wizard field already shares it). Caret/selection stay
  `select()`. Placeholder `faint()`, typed `text()`, errors `danger()`
  `text_xs`.
- **Hover [rule]:** secondary buttons border `border()`→`border_strong()`;
  list rows hover one surface step (`surface_alt()` on a `surface()` pane);
  tabs/links → `accent_hover()` text. Gold text-hover stays reserved for
  tabs/links.
- **Disabled [rule]:** `disabled()` text, no fill change, no pointer, no
  handler.
- **Disclosure drawers:** expanded prose in `surface()` inset + 2px left
  `border_strong()` rule, 8×12 padding (adopted).
- **Action rows (`+ add …`):** 1px `border()` top divider, `subtext()` label,
  `accent()` `+` glyph (adopted).

---

## 5. Tab polish (adopted as written)

**Sheet:** one left gutter for every list row, **[locked] 28px** — the
proficiency ◆/◇ centers inside it (no separate 16px gutter), so the left edge
of every row title sits on the same vertical rail across Skills, Spells,
Features, and Conditions; SUMMARY rail
with AC/HP two-col stat header (20px mono) over a hairline divider; 28px
left status gutter (K/P/C pills, ◆ proficiency dot,
`warn()` active-condition dot — all inside the same 28px rail) — kill
inline `*`/`[c]`/`[k]`/`[P]` markers; merge slot meters into `CANTRIPS` /
`LEVEL n` headers with right-aligned pips + counter; casting subheader
(mono stats left, legend muted right); `conc`/`ritual` as right-aligned 18px
pills (`warn`/`arcane`); feature deltas (`Int +1`) as right-aligned mono
`good()` badges; active conditions bold + `warn()` gutter dot + `1 rd` pill,
mirrored as compact chips in SUMMARY under Exhaustion.

**Wiki:** metadata (`Level 2 Evocation · 1 action`) to a second muted line —
rows become uniform 2-line (36px; the virtualized `uniform_list` measures row
0, so every row must match — accepted, all rows uniform); facet
labels right-aligned in a fixed 88px column; DSL bar spans center+right
panes with a mono `>` prefix.

**Dungeon:** node contrast rule — never invert a node without inverting its
foreground; encode as per-state palette fields (`room_fill`/`room_text` for
visited/unvisited/active) so both themes hold the WCAG floors; 24px dot grid
on canvas at 40% `border()` alpha (custom paint; this replaces v0's "fifth
map surface" question — no new token needed); room inspector docked top-right
with 1px `border_strong()`, labeled badge rows (Traps/Enemies/Loot/Status)
instead of `trap:-` shorthand.

---

## 6. Semantic vocabulary (locked, from v0)

`accent` = action/selection only. `arcane` = spellcasting & references.
`good` = healing/owned/insert. `danger` = loss/error/armed-destructive.
`warn` = concentration/attunement/temp-HP/active-condition (finally gets
live uses). `party` = map tokens. `select` = caret/selection. New meanings
enter only as `theme.rs` tokens + WCAG pairs, never inline rgb.

---

## 7. Motion

None. Keyboard-first; animation is latency. (v0 ruling, your draft agrees.)

---

## 8. Accessibility floor (extended)

Existing floors + every new pair this doc introduces goes into
`every_palette_holds_wcag_contrast_floors`: accent-text-on-raised (chips),
badge text-on-tint, `accent` left-bar vs both panel fills (3:1 graphics),
dot-grid vs canvas (decorative — exempt). Hit targets: chips ≥ 22px, rows
≥ 28px.

---

## 9. gpui capability audit (pinned v1.25.3)

| Spec | Status |
| --- | --- |
| `rounded_full` pills, 4px radii | ✓ |
| uniform `border_1` + `border_color` | ✓ (in use) |
| 2px left edge bar | ✓ via child div (no `border_l_*` helpers) |
| `font_features` (tnum) | ✓ raw tag list |
| letter-spacing | ✗ — dropped entirely (locked) |
| alpha tints | ✓ Hsla (scrim precedent) |
| dot grid / pip circles | ✓ custom paint (dungeon precedent) |
| JetBrains Mono | ✓ installed |
| Inter / IBM Plex Sans | ✗ not installed — staying on system sans (locked) |

---

## 10. Implementation order (all closed 2026-12-02)

0. ✅ `design.rs`: spacing/size/radius consts + `tint()` helper.
1. ✅ Shell: 36px top bar + nib mark (AssetSource), underline tabs, hairline
   pane dividers, hotkey tray (view-keys only) + 24px status bar, mode badge,
   `?` help overlay with the full binding list.
2. ✅ Primitives: selection cursor (2px bar), chip/badge/secondary-button
   specs, PipMeter (rounded_full divs — no custom paint needed), input
   focus underline (already in FieldElement; doc corrected to match).
3. ✅ Sheet sub-views (ba06bf2): unified 28px status gutter, conc/ritual
   pills, trailing stat columns, SUMMARY AC/HP stat header (20px mono over
   a hairline), slot meters merged into CANTRIPS / LEVEL n headers
   (right-aligned pips + counter; slot rows are gone — casting spends,
   `z` restores), drawer primitive on all expanded prose, `+ add …`
   action rows.
4. ✅ Wiki: 2-line rows, 88px label column. Still open: full-width DSL
   bar (deferred — user's 360px alignment request wins for now).
5. ✅ Dungeon (46b8e1c): node states are palette fill+ink PAIRS
   (room_text / *_visited / *_active — Light inverts active nodes and
   the ink inverts with them); 24px dot grid at 40% border() alpha
   (one batched path/frame); room inspector docked top-right,
   surface_alt + border_strong, labeled TRAPS/ENEMIES/LOOT/STATUS
   badge rows.
6. ✅ Sweep (d144df6 + 46b8e1c): hover on rows/chips/rail (surface step,
   border step, accent_hover text); disabled already honored (wizard
   granted rows use `disabled()` text); card edges on all modals
   (landed with the primitives phase); WCAG test extended — node pairs,
   badge-on-tint (RGB-blended, 4.5), accent left bar vs panel fills
   (3.0), dot grid exempt as decorative; palettes re-tuned to hold the
   tint floor (slate arcane, gold/Light good+warn+arcane).

## 11. Decisions (locked 2026-12-01)

1. **Fonts:** system sans + JetBrains Mono. No installs.
   **[revised 2026-12-02]** Allo (user-supplied, OFL, installed to
   ~/.local/share/fonts) is the body face; JetBrains Mono is the only
   mono family named in code.
2. **Bottom chrome:** 24px hotkey tray + 24px status bar. Accepted.
3. **Icons:** `assets/blackletter-transparent.svg` (currentColor) in-app,
   tinted by the live theme (`accent()` for the nib mark);
   `assets/blackletter-solid.svg` for desktop/GitHub only. Needs a
   path-based gpui `AssetSource` (Phase 1 prerequisite).
4. **NORMAL mode badge:** `muted()`; INSERT `good()`.
5. **Wiki rows:** uniform 2-line, 36px.

## 12. Implementation starts here

Phase 0 (`DesignTokens` + `tint()`) → Phase 1 (shell + AssetSource + nib
mark) per §10. No open questions remain.
