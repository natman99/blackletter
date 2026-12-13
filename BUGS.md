# Blackletter engine & corpus bugs found building Gerad (2026-12-12)

Found while building the Gerad sheet (Bard 4 Eloquence / Cleric 1 Peace,
Courtier) from player notes. None of these were introduced by the Courtier
row added to the campaign corpus; the suite was re-run after that change
(163 specs, only the pre-existing `aldric_spec` failure, see D).

## A. Starting feats never apply their `AbilityScoreBonus` effect (engine)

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

## B. Multiclass-entry HP uses the level-up formula (engine)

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

## C. `telekinetic` feat row: garbled description + unmodeled Mage Hand (campaign pack)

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

## D. `aldric_spec` fails the suite: `jar-of-dirt` undefined (campaign pack, pre-existing)

`specs/aldric_spec.json` purchases `jar-of-dirt`, which exists in no pack
layer on this machine (not in the campaign corpus, not in the vendored SRD).
The spec's own commit (7327810) says "WIP: Clockwork edition pending", so
this is a known work-in-progress, not a regression. Suite result after the
Courtier row was added: 163 specs, 1 failed (this one), coverage
subclass 118/118, feat 54/54, race 15/15, subrace 8/8.

Proposed fix: add the `jar-of-dirt` equipment row to the campaign corpus or
drop the purchase from the spec.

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
