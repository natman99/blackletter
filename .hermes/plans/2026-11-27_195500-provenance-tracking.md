# Provenance Tracking Implementation Plan

> **For Hermes:** implement this plan phase-by-phase (blackletter-project-workflow skill loaded first).

**Goal:** every number and entry on a character sheet knows where it came from, so revocation (level-down, removing a feat/item/class) is exact and the UI can show "where did this stat / spell / feature come from".

**Architecture:** a per-subsystem **provenance ledger** pattern: each mutation that a level (or grant) causes is recorded with its mechanical origin, and revocation consumes the ledger entry instead of guessing from the level number. Publication source (`sheet::source::Source`, already on Feature/Feat/Race via the `Grant` trait) stays separate from **mechanical origin** (new `Origin` enum: which class level / race / item / manual edit produced this).

**Tech stack:** `blackletter_types` (engine, serde/schemars derives), `blackletter` GPUI sheet view. SRD 2014 semantics; verify against `Wiki/02 classes.md` ASI levels and vendored `5e-SRD-Levels.json`.

---

## Current context (as of 2026-11-27)

- The `Grant` trait (`blackletter_types/src/sheet/grant.rs`) already carries `grant_source()` for feats/features/race/background/items/traits — publication provenance exists for *grants*.
- `Character::asi_grants: Vec<AsiGrant>` (added 2026-11-27, `sheet/mod.rs`) is the first mechanical-origin ledger: `{ class_index, level, deltas, feat }`, recorded by `apply_level_up`, consumed by `revoke_asi_for_level`; `-` (level-down) consults it via `SheetView::change_level`; the Abilities tab annotates `STR 12 (+1) [ASI +2]`.
- `ctrl-z` (SheetDoc snapshot undo) already reverts whole level-ups; the ledger is for *semantic* revocation, not history.
- NOT yet tracked (the gaps this plan closes): HP gained per level, class/subclass feature grants' mechanical origin, spell origins, proficiency origins, manual `+/-` score edits.

## Design decisions

1. **`Origin` enum** in `blackletter_types/src/sheet/source/mod.rs`:
   ```rust
   pub enum Origin {
       ClassLevel { class_index: String, level: i64 },
       Subclass { class_index: String, subclass_index: String, level: i64 },
       Race { race: String },
       Background { background: String },
       Item { item: String },
       Feat { feat: String },
       Manual,
   }
   ```
   `Source` stays "which book"; `Origin` is "which sheet decision". Both `serde(default)` when attached.
2. **Ledgers over retro-derivation.** Don't try to recompute what a level granted at revoke time (rolled HP, feat choices, user-picked spells are not derivable). Record at apply time; revoke consumes.
3. **Honest failure.** No ledger entry ⇒ revoke reports "nothing recorded for that level" and changes nothing (sheets predating the ledger degrade honestly, per the session-parse lesson).

## Phase 1 — ASI ledger (DONE 2026-11-27)

`AsiGrant` + `apply_level_up` recording + `revoke_asi_for_level` + `tag_asi_feat` + `change_level` consumption + Abilities-tab `[ASI +N]` annotation. Tests: `asi_grants_are_recorded_and_revoked_per_level`, `asi_feat_tag_revokes_with_the_level` (engine), `level_down_revokes_asi_bumps_from_the_ledger`, `level_down_revokes_an_asi_swap_feat` (UI keystroke). 129/129 types + 74/74 bin green.

## Phase 2 — HP + feature grants per level

**Objective:** `-` also revokes the HP gained at that level and the class/subclass features granted there.

1. `Character.hp_gains: Vec<HpGain { class_index, level, amount }>`, recorded in `apply_level_up` (the rolled-or-fixed `hp_gain`), `serde(default)`. `revoke_asi_for_level` grows into `revoke_level_grants(class_index, level)` consuming HP + ASI + feat together; subtract HP from `health.max`/`current` (clamp `current <= max`).
2. Tag features at grant time: `apply_level_up` and `grant_subclass_features` set `Feature.source = Source::Single("SRD (2014)")` already — add `origin: Option<Origin>` to `feature::Feature` (serde default) and set `ClassLevel`/`Subclass` origins there. Revoke: remove features whose origin is exactly that class+level (NOT features the level merely re-grants idempotently — only rows where `Levels.json` lists them at that level).
3. Report line: "fighter is level 3 (revoked: +7 HP, ASI STR -2, feature 'Improved Critical')".
4. Tests: engine round-trip 1→4→3 for HP/features; UI keystroke test; multiclass case (two classes, revoke only the selected class's entry — key by `class_pos`+index, see Risks).

## Phase 2 — HP + feature grants per level (DONE 2026-11-27)

Superseded the Phase-1 `AsiGrant` with one ledger per level entered: `Character::level_grants: Vec<LevelGrant { class_pos, class_index, level, hp, feature_names, subclass_feature_names, deltas, feat }>`. `apply_level_up` records every level it applies (re-record = idempotent re-apply); `grant_subclass_features` takes `class_pos` and appends features granted at exactly that level; `tag_level_feat` records the ASI-swap feat; `revoke_level_grants(class_pos, level)` consumes HP + features + bumps + feat in one call (and `prune_grant_meters` drops orphaned charge meters — also wired into `remove_grant`, fixing the pre-existing orphan-meter bug on the manual shift-d path). Sheet `-` calls it unconditionally on level-down and names everything in the status line. **class_pos keying** per user ruling; `M` (RemoveClass) now refuses to remove the FIRST class ("select a later class to remove it") and calls `shift_class_pos_after_removal` so the ledger follows the stack. Tests: 4 engine (hp/features/ASI/subclass revoke, ledger shift) + 2 UI keystroke (`level_down_revokes_hp_and_granted_features`, `the_first_class_can_never_be_removed`). 131/131 types + 76/76 bin green. NOTE: the rename asi_grants→level_grants means sheets saved during Phase-1 testing have no ledger entries — `-` on those levels revokes nothing and says so.

## Phase 3 — Spell provenance

**Objective:** every `sheet::Spell` knows its origin; the Spells tab shows it; level-down revokes level-granted spells.

1. Add `Spell.origin: Option<Origin>` (`sheet/spells/spell.rs`, serde default). Set it in: the wizard's multi-pick (`ClassLevel`), the Spells-section picker (`ClassLevel` of the casting class or `Manual`), feat-granted spells (`Feat`), `Effect::Spell` absorption (`Item`/`Feat`).
2. Spells tab row: name + origin suffix (`[wizard 3]`), expanded view shows full origin + publication source.
3. Level-down: `plan.spells_known_gain > 0` at the level being left ⇒ find spells with `origin = ClassLevel{class, level}`; if the user learned more than the granted count (e.g. re-picked elsewhere), refuse and report which spells are ambiguous rather than guessing.
4. Tests: engine origin round-trip; UI test wizard→level-up→level-down.

## Phase 4 — unified `revert_class_level`

**Objective:** one engine entry point: `Character::revert_class_level(&corpus, class_pos, to_level)` loops `revoke_level_grants` down the range, resyncs PB/slots, and refuses (reporting the first un-revocable thing) rather than half-reverting. `-` and any future "remove class" flow call it. Multi-level `-` becomes atomic (one `try_edit`).

## Phase 5 — provenance display everywhere

**Objective:** "show where every stat and spell came from."

1. Abilities tab: expanded score row lists contributing origins (race bonus, each ASI grant with class+level, items).
2. Features/Feats/Spells/Inventory expanded rows (enter): origin + `Source` line.
3. Basic tab class rows: show what each level granted (from the ledgers) — doubles as a level-up audit trail for the DM.

## Risks, tradeoffs, open questions

- **Multiclass same-class twice** (fighter 2/fighter 3): ledgers keyed by `class_index` collide. Fix before Phase 2: key by `class_pos` (stable while classes aren't removed) + store `class_index` for display. Decide before Phase 2 — flag for user.
- **Manual edits muddy revocation:** manual `+/-` on a base score isn't ledgered; revoke only subtracts ledgered deltas (floor base ≥ 1). Document in the Abilities help line.
- **Old sheets:** no ledger entries ⇒ level-down revokes nothing but still changes the level; report says so. Alternative (backfill from Levels.json fixed values) is wrong for rolled HP and feat swaps — don't.
- **Idempotent re-grants:** subclass features re-grant at later levels (`has_grant` skip); origin tagging must record only the level that first granted it.
- Keep every new field `#[cfg_attr(feature = "serde", serde(default))]` — schema drift silently wipes session.json (2021-11-21 lesson).

## Verification (every phase)

`cargo test -p blackletter_types --all-features && cargo test -p blackletter && cargo clippy -p blackletter`, then `cargo build -p blackletter` and a live pass: fighter to 4 (ASI bumps), `-` back to 3, check status line + Abilities tab annotation + summary card mods recompute.
