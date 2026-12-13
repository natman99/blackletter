# Blackletter engine & corpus bugs found building Gerad (2026-12-12)

Found while building the Gerad sheet (Bard 4 Eloquence / Cleric 1 Peace,
Courtier) from player notes. None of these were introduced by the Courtier
row added to the campaign corpus; the suite was re-run after that change
(163 specs, only the pre-existing `aldric_spec` failure, see D).

**Status (2026-12-13): all four triaged; A, C, D fixed and pinned by tests;
B verified NOT a bug (2014 rule, see entry). Two GUI bugs found while
reproducing the fighter level-up report are fixed too (E, F).**

## A. Starting feats never apply their `AbilityScoreBonus` effect (engine) — FIXED (was already fixed; now pinned)

**Severity: wrong sheet numbers.** A level-1 feat from a non-level source
(variant human's bonus feat) is pushed onto the sheet with its typed
`AbilityScoreBonus` effect attached, but the effect is never folded into the
ability scores.

- Symptom: Gerad's Telekinetic (+1 CHA) is on the sheet with
  `{"AbilityScoreBonus": {"score": "Cha", "bonus": 1}}`, yet CHA reads 19
  (15 base + 2 racial + 2 ASI) instead of 20.
- Minimal repro: rules-as-written Bard 4 with Telekinetic and ASI +2 CHA
  (`scratch` probe: base 15 CHA, expected 20, sheet says 19).
- Location: `blackletter_types/src/build/execute.rs:1359` `apply_starting_feats`
  — it only re-syncs the CON modifier for level-1 HP; the score bonuses
  themselves are not applied. The grant path that does handle the effect is
  `blackletter_types/src/sheet/grant.rs:199`.
- Proposed fix: in `apply_starting_feats`, apply each feat row's
  `Effect::AbilityScoreBonus` to the sheet scores (the CON re-sync then
  becomes a special case of the same pass).
- **Resolution:** the probe predates `e839fc7` ("every derived number reads
  the grant layer's score bonuses"). Re-probed on HEAD: the fold works —
  the CLI build summary reads CHA 20 (+5) for the exact repro, and the
  validator's 20-cap counts the feat bonus. The proposed fix would have
  double-counted (bonuses ride the grant layer by design; `ability_scores`
  is what the player wrote). Pinned by
  `build::execute::tests::a_starting_feats_score_bonus_reaches_effective_scores`.

## B. Multiclass-entry HP uses the level-up formula (engine) — NOT A BUG (2014 rule)

**Severity: HP off by one per multiclass dip.** PHB 2014 multiclassing,
"Hit Points at 1st Level in this class": half the hit die + CON modifier.
The engine instead uses the fixed *leveling* formula (die/2 + 1 + CON).

- Symptom: Gerad's Cleric 1 entry grants HP +7 (4+1+2) instead of +6 (4+2);
  sheet total 35 vs PHB 34.
- Location: `blackletter_types/src/sheet/levelup.rs` (`hp_fixed =
  hit_die_max/2 + 1 + con_mod`), consumed unconditionally at
  `blackletter_types/src/build/execute.rs:1958` for class-entry levels.
- Proposed fix: at a class-entry level (class level 1 gained after the first
  class), use `hit_die_max/2 + con_mod` when `hp: "fixed"`.
- **Resolution:** checked against the SRD (`Wiki/03 beyond1st.md:75`):
  "You gain the hit points from your new class as described for levels
  after 1st. You gain the 1st-level hit points for a class only when you
  are a 1st-level character." The engine's die/2 + 1 + CON is the 2014
  rule; Gerad's 35 was right. The `die/2 + CON` entry formula is the 2024
  book's rule, which AGENTS.md forbids. No change.

## C. `telekinetic` feat row: garbled description + unmodeled Mage Hand (campaign pack) — FIXED

**Severity: cosmetic + missing cantrip.** In
`blackletter-corpus/corpus/5e-SRD-Feats.json`:

1. The `telekinetic` row's `desc` contains a corrupted line:
   `"STRIDE A A UNICO NSPIRES HER"` (TCE p.76 has no such sentence).
2. The Mage Hand cantrip grant ("You learn the mage hand cantrip...") is
   modeled only as a `Custom` prose effect, so Mage Hand never lands on a
   sheet that takes the feat. Per the corpus convention, feature-granted
   spells should ride the row as a typed spell grant.

Proposed fix: delete the garbled line; model Mage Hand as a spell-grant
effect on the feat row.

- **Resolution:** all four `telekinetic*` rows (Cha/Int/Wis variants) got
  the garbled line deleted and a typed `spells` group granting `mage-hand`
  (prereq level 1); the `Custom` shove prose was corrected to the printed
  rule (the old text claimed 1d8+Cha damage — TCE's shove is a Strength
  save, 5 feet, no damage). This needed a small engine seam: `DatabaseFeat`
  now carries `spells: Vec<TraitSpellGroup>` and
  `refresh_feature_spell_grants` matches held names against the Feats
  table too (feats ride `c.feats`, not `c.features.inner`). Pinned by
  `build::companion_refresh_tests::a_feat_row_grants_its_spell_group_to_the_sheet`;
  end-to-end probe shows `Mage Hand` on the sheet with
  `from_feature: "Telekinetic"`, pruned when the feat goes.

## D. `aldric_spec` fails the suite: `jar-of-dirt` undefined (campaign pack, pre-existing) — RESOLVED

`specs/aldric_spec.json` purchases `jar-of-dirt`, which exists in no pack
layer on this machine (not in the campaign corpus, not in the vendored SRD).
The spec's own commit (7327810) says "WIP: Clockwork edition pending", so
this is a known work-in-progress, not a regression. Suite result after the
Courtier row was added: 163 specs, 1 failed (this one), coverage
subclass 118/118, feat 54/54, race 15/15, subrace 8/8.

Proposed fix: add the `jar-of-dirt` equipment row to the campaign corpus or
drop the purchase from the spec.

- **Resolution:** the campaign corpus now defines `jar-of-dirt` (plus the
  other Aldric trinkets: `scarf-stolen-corash-nobleman`,
  `vial-of-the-headmasters-blood`, `wand-of-smiles`). Suite re-run:
  163 specs, 0 failed.

## E. Fighter level-up from the sheet menu skips the Martial Archetype pick (GUI) — FIXED

Reported live: on a sheet at fighter 3, `-` (level down) then `+` (level
up) — the level-up overlay's SUBCLASS step never reappears, so the
archetype is silently skipped forever.

- Root cause: `change_level` (`-`) revokes the level grants through the
  ledger but left `class.subclass` set. `plan_level_up` with a non-empty
  subclass returns no `subclass_options`, so the overlay omits the step.
- Fix: when a level-down peels the character below the archetype's level
  (`levels_for(class, subclass).first().level > next`), clear the subclass
  pick so the next level-up re-prompts it. Peeling a level *above* the
  archetype level keeps the pick.
- Pinned by `level_down_past_the_archetype_unpicks_the_subclass`
  (pick champion at 3, `-` to 2 clears it, `+` re-prompts and re-applies).
- The forward path (1→2→3 with `+`) was verified live and prompts correctly;
  the skip only reproduced through the level-down sequence.

## F. Clicking the Workshop tab opens the Dungeon tab (GUI) — FIXED

The tab-bar click handler's catch-all mapped every unrecognized tab label
to `Mode::Dungeon`, so the Workshop tab opened the dungeon tracker. The
handler now dispatches Dungeon and Workshop explicitly.

## Also noted (not bugs)

- Courtier background (SCAG p.145) was missing from the corpus; added as a
  `courtier` row in `blackletter-corpus/corpus/5e-SRD-Backgrounds.json`
  (validated with `check --pack`, suite-clean).
- Background languages are unmodeled by the engine: Gerad's Courtier
  languages (Elvish, Draconic) are flavor; only the variant-human language
  slot (Elvish) is mechanical.
- Gerad's house rules (two extra ASIs at Bard 2/3, Expertise ×3, variant
  human single +2) live as pack rows in this campaign's `corpus/` layer —
  house-rules override files are spell-only (v1), so pack upserts are the
  supported seam.
