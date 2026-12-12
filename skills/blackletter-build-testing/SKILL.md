---
name: blackletter-build-testing
description: "Author, pin, and run the engine's build regression suite."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [testing, regression, build-specs, expect-pins]
    related_skills: [blackletter-cli, blackletter-corpus-packs, blackletter-rule-verification]
---

# Blackletter Build Testing

Every engine behavior is proven by a **BuildSpec** built end-to-end to a level-20
sheet and checked against a pinned **expect** file. The suite is a directory of
specs; the CLI builds all of them in one corpus load and diffs each sheet
against its pin. This skill covers that loop — not the CLI's other surfaces
(see `blackletter-cli`) and not pack authoring (see `blackletter-corpus-packs`).

## When to Use

- Verifying an engine change (grants, slots, meters, companions, leveling).
- Adding coverage for a subclass, feat, race, or subrace the suite doesn't reach.
- Repairing the suite after the validator gets stricter.
- Pinning a character built in the GUI as a regression assertion.

Don't use for: one-off theorycraft (keep those specs out of the suite dir),
or rules questions (see `blackletter-rule-verification`).

## Canonical Invocation

Run from the repo root so the vendored SRD resolves (`srd/2014/en`):

```bash
target/debug/blackletter_cli build <specs-dir> --suite --coverage \
  --pack "$XDG_CONFIG_HOME/blackletter/corpus" --pack "<campaign-root>/corpus" \
  --seed 42
```

- **Two pack layers.** The system pack holds non-SRD rules content; the campaign
  pack holds campaign-only rows (items, custom spells). Running with one layer
  reports a **false failure** — a campaign-layer row looks like a dangling
  reference. Both layers, always.
- **`--seed` matters only for specs with `"hp": "rolled"`.** Fixed-HP specs are
  seed-independent.
- **Never substitute the GUI binary** (`target/debug/blackletter`): it blocks in
  an event poll with ~0 CPU and looks like a slow suite. The CLI is
  `blackletter_cli`.

Completion criterion: the run prints `suite: N specs, 0 failed` plus four
coverage lines (`subclass 118/118`, `feat 54/54`, `race 15/15`, `subrace 8/8`
at the time of writing), and `--coverage` means it **fails** if any corpus
subclass index is unexercised.

## The Spec Loop

1. **Ask what the spec must answer.**
   `terminal(command="target/debug/blackletter_cli prompts <class> --pack …")`
   lists every choice prompt with exact candidate indexes (equipment,
   proficiencies, languages, race options). `skills <class>` lists proficiency
   prompts; `spells <class> --subclass <sub> --exclude a,b,c` lists the pickable
   list minus what's already taken.
2. **Write the spec** (`schema build` prints the JSON Schema; `template build`
   a starter). Feed the validator's error text rather than guessing: it names
   every unmet prompt in one pass.
3. **Build it:** `build <spec> --out <sheet> --pack …`.
4. **Pin it:** `build <spec> --write-expect` writes `<stem>-expect.json` beside
   the spec in the suite's expect format.
5. **Re-run the suite** and confirm `0 failed`.

Completion criterion: the new spec is in the suite count, its expect file is
named exactly `<spec-stem>-expect.json`, and the suite is green.

## Expect Format

Only the keys **present** in the pin are verified — an expect file that omits
`spells` silently pins nothing about spells.

| Key | Semantics |
|---|---|
| `hp_total`, `ac_total` | exact totals |
| `scores` | **effective** (base + modifiers) minimums, e.g. `{"int": 20}` — plain ints, not `{base,bonus}` maps |
| `subclass` | index or name on the first class entry |
| `languages`, `spells`, `feats`, `skills`, `proficiencies` | subset checks (all listed names must appear) |
| `meters` | name → **exact** slot count; the signal that a resource pool actually materialized |
| `companions` | name/index → derived `ac`, `hp_max`, `creature_type`, `meters` — the pin that catches a companion formula stopping its scaling |
| `levels` | per class level: `class_pos`, `features[]`, `subclass_features[]`, `feat`, `asi` (exact deltas), `hp` (exact delta) |

Expect scores are read from the `ledger` dump line, not the sheet's base values.
A new derived block needs `--write-expect` regeneration or it goes unpinned.

## Pin Determinism

Pins are committed JSON, so they must be byte-stable:

- `serde_json`'s `preserve_order` feature is pinned in the workspace `Cargo.toml`.
  Flipping it through feature unification silently rewrites every expect file in
  sorted order — a 155-file diff that hides the real change.
- Any pinned key drawn from a `HashMap` must be sorted before serialization.
- **Canonical check:** run `build --suite --write-expect` twice; the second run
  must leave `git status` clean for the specs dir.

## Naming And Vacuous Passes

- The expect file must be `<spec-stem>-expect.json`. A misnamed expect is never
  read and the spec passes **vacuously** — this once hid weeks of unchecked
  specs.
- The suite hard-fails on an orphan `*-expect.json` no spec claims.
- A spec with no expect file also passes vacuously. Write one.

## Coverage Discipline

`--coverage` names the subclass indexes no spec exercises, so the specs dir *is*
the coverage ledger: one spec per subclass, named for it. Don't re-test a
subclass that already has a spec unless the engine or its pack rows changed. New
specs live in the specs dir with their expect file; theorycraft specs (build
research) go in a scratch dir so the suite count never churns.

## Suite Repair After New Strictness

When the validator gains a rule and the suite breaks, script the spec fixes
rather than hand-editing dozens of files (redistribute ASI overflow to a dump
score, shave a base score when every dump is maxed, top under-filled ASI maps
back to exactly 2), then re-pin with `build --suite --write-expect`. Any script
that mirrors validator math must read the **merged** corpus (SRD ∪ pack, pack
wins) — reading only the pack misses SRD racial bonuses and rewrites specs wrong.

## Pitfalls

- `--suite` builds every `*.json` in the directory: keep non-spec JSON out of it.
- Multiclass specs carry only the first class's starting-equipment picks; paired
  choose-1 prompts ("martial weapon AND shield") need both bundle members.
- `progression.level_order` takes N-1 entries (levels 2..N): entry 0 needs
  levels-1 mentions, every other entry its FULL levels (its first mention is the
  entry).
- Expanded-table spells are auto-granted; `known` picks must come from the bare
  class list, never the expanded table.
- Expect mismatch output auto-dumps the level-by-level grant ledger — read that
  before re-reading the spec.
- A saved sheet can be checked without rebuilding:
  `ledger <sheet.json> --expect <pin> --pack …` (companion pins are derived, so
  they need the pack that defines the companion).

## Verification

1. `build <specs-dir> --suite --coverage --pack … --pack … --seed 42` →
   `suite: N specs, 0 failed` + coverage lines.
2. `build <specs-dir> --suite --write-expect …` twice → `git status` clean.
3. Every spec you touched has a matching `<stem>-expect.json`
   (`search_files target='files' pattern='*-expect.json'`).
