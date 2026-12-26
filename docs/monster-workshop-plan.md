# Monster Workshop — plan

Status: **complete** (Phases 1-5 + Step A bands; commits 40cd968..d4df05c).
Mockup: `BALANCE TELEMETRY` right rail, three-pane Typeset Ledger,
`Monsters` sub-tab under Workshop (`ctrl-4`, `[`/`]` sub-tabs).

Shipped: `workshop/{monster,weights,from_srd,party,fitted}.rs` (pure, GPUI-free);
`blackletter_cli monster calibrate --emit` (two-stage ridge over the 334-row
SRD, corpus MAE 1.40 CR, per-CR median/IQR bands baked into `fitted.rs`);
`blackletter_cli monster evaluate [--sheet]`; the GUI `Monsters` sub-tab
(templates, SRD clone picker, row editor, live telemetry, `ctrl-s` export to
`<campaign>/corpus/` — validated by `check --pack` and the importer
round-trip).

## Shape of the feature

One pure evaluator, three frontends. The balance engine lives in
`blackletter_types::workshop::monster` (serde-gated, GPUI-free) so the GUI
tab, `blackletter_cli`, and the MCP server all call the same
`evaluate_monster(spec, weights, party) -> BalanceReport`.

```
blackletter_types/src/workshop/
  mod.rs        MonsterSpec + typed levers + evaluate_monster + BalanceReport
  weights.rs    BalanceWeights consts (baked from the calibration fit)
  from_srd.rs   DatabaseMonster -> MonsterSpec (prose -> typed tags)
  party.rs      PartySnapshot from &[&Character] (non-mutating)
blackletter_cli calibrate   offline ridge fit over the SRD corpus -> weights.rs
blackletter/src/monster_workshop.rs   the GUI tab
```

## Phase 1 — data model + evaluator (pure)

- `MonsterSpec`: index/name/target_cr/size/type/abilities/AC+source/HP dice
  (`sheet::Roll` reused as the dice expression — it already parses `10d10+30`
  and round-trips through serde)/speeds/`DefenseProfile`/traits/actions/
  legendary actions.
- `DefenseProfile`: resistances/immunities/vulnerabilities as `DamageDefense`
  (the 13 `DamageType`s plus `NonmagicalBps`, `NonmagicalBpsUnsilvered`,
  `NonmagicalBpsUnadamantine`, `DamageFromSpells` — the SRD spells these as
  prose strings; the workshop types them), condition immunities
  (`sheet::ConditionKind`), save proficiencies.
- `TraitEffect` enum = the priced levers (AdvantageOnAttacks, EffectiveAcBonus,
  MagicResistance, LegendaryResistance(n), Regeneration, DeathBurst, Flight,
  Burrow, Swim, Flyby, PackTactics-style riders, CustomProseOnly = flagged
  unpriced).
- `MonsterAction`: kind (MeleeAttack / RangedAttack / SaveAoe / Multiattack /
  Recharge / SpellLike), to_hit, save (ability, DC), damage roll, recharge
  die, targets_assumed, rider condition.
- `evaluate_monster`: offensive CR from DPR + accuracy, defensive CR from
  EHP + AC, split, combined; `BalanceWarning`s (GlassCannon, Skew,
  UnpricedTrait, HardRider, PartyOneShotRisk, PartyResistanceReality).
- EHP pricing: damage-type prevalence weights × tier decay; condition
  immunities and save defenses as effective-AC / effective-save bumps;
  legendary resistances as EHP by tier.

## Phase 2 — calibration pipeline (offline, no ML crate)

`blackletter_cli calibrate [--pack ...] [--emit <file.rs>]`:

1. Feature extraction per SRD row: raw HP, AC, max to-hit, max DC, 3-round
   optimal DPR (multiattack + expected recharge uptime, 2 targets for AoEs),
   plus binary/count features for the known trait/defense tags.
2. Stage 1: fit log(CR+0.25) on [log HP, AC, log DPR, max(Atk, DC−8)] —
   closed-form ridge on a 5×5 normal-equation system in plain Rust (no numpy,
   no crate). Also emit per-CR median/IQR bounds for percentile warnings.
3. Stage 2: regress stage-1 residuals on the tag matrix (ridge α≈1.0);
   coefficients become EHP multipliers / eff-AC bumps / eff-attack bumps.
4. `--emit` writes `weights.rs` (plain f32 consts). Bake the fitted table in
   and keep the hand-written defaults as the fallback.

Tests pin the fit's determinism (fixed corpus → fixed constants) and a few
known SRD rows (aboleth, goblin, shadow, tarrasque) land within tolerance of
their printed CR.

## Phase 3 — GUI `Monsters` sub-tab

- `WorkshopTab::Monsters` in `root.rs` (sub bar, `[`/`]` cycle, focus, tray
  keys, placeholder removal).
- Left rail: templates (Brute/Skirmisher/Controller/Boss), `clone from SRD`
  (`/` opens the existing `Picker` over the monster table), campaign monsters.
- Center: structured editor — `FieldElement` for name/AC/HP/speed, chips for
  defenses (`+ add defense`), typed trait rows with their priced-lever pill,
  `+ add action` rows. `enter` edits the cursor row, `+/-` tweak numbers.
- Right rail: BALANCE TELEMETRY — computed CR vs target with a `warn` delta
  pill, Offensive/Defensive CR, EFFECTIVE LEDGER (raw → effective HP/AC/DPR/
  Atk-DC), PARTY MATCHUP (per-character one-shot risk, party-specific BPS
  value). Re-evaluated on every keystroke: ~30 flops, no executor needed.
- Design language: docked panes, hairlines, 28px rows, 2px left accent cursor,
  chips 22px, badges with words + `warn()`/`danger()`/`good()` tints, no
  color-only meaning.

## Phase 4 — export & ecosystem

- `ctrl-s` exports a valid `5e-SRD-Monsters.json`-shaped row into
  `<campaign>/corpus/5e-SRD-Monsters.json` (read-modify-write by index, so
  the campaign pack keeps its other rows). No campaign → status-bar refusal.
- The row then flows for free: wiki browse, `blackletter_cli check --pack`,
  MCP `lookup`/`wiki_query`, companions' `Monster(index)`.
- CLI: `blackletter_cli monster evaluate <file.json> [--sheet ...]` prints the
  same report the GUI rail shows.

## Commit ladder

1. `workshop: MonsterSpec + typed levers`
2. `workshop: evaluate_monster + BalanceReport`
3. `workshop: DatabaseMonster -> MonsterSpec tag mapping`
4. `cli: calibrate — two-stage ridge fit over the SRD corpus`
5. `workshop: bake fitted weights_2014 table`
6. `workshop: party overlay (non-mutating PartySnapshot)`
7. `gui: Monsters sub-tab — rails, editor, telemetry`
8. `gui: export to campaign corpus + cli monster evaluate`
