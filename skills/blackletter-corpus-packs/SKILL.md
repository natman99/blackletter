---
name: blackletter-corpus-packs
description: "Author and validate corpus content packs for the engine."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [corpus, packs, data, validation]
    related_skills: [blackletter-cli, blackletter-build-testing, blackletter-rule-verification, blackletter-house-rules]
---

# Blackletter Corpus Packs

Rules content that isn't in the SRD ships as a **content pack**: a directory of
`5e-SRD-*.json` files merged over the vendored SRD at load time. This skill
covers authoring and validating those rows.

## The Legal Rule (read first)

- The SRD is CC-BY/OGL and is **vendored in-repo** under `srd/2014/en/`
  (including `5e-SRD-Monsters.json`). Vendoring SRD data is legitimate.
- Content from owned books (TCE, XGE, TCE subclasses, and anything scraped from
  a book you own) is a **runtime-only private corpus**. It lives in a separate
  private pack repo and is loaded with `--pack`. It **never** goes into the
  blackletter repo, never into `srd/`, never into committed fixtures or tests.
- Campaign content (custom items, campaign-specific rulings) is a second pack
  layer, also private.

If a task seems to require committing scraped rows to this repo, stop and ask.

## Pack Layout And Merge Order

A pack dir contains files named exactly like the SRD's:

```
5e-SRD-Spells.json        5e-SRD-Subraces.json     5e-SRD-Conditions.json
5e-SRD-Equipment.json     5e-SRD-Backgrounds.json  5e-SRD-Monsters.json
5e-SRD-Feats.json         5e-SRD-Traits.json       5e-SRD-Companions.json
5e-SRD-Levels.json        5e-SRD-Classes.json      5e-SRD-Features.json
5e-SRD-Subclasses.json    5e-SRD-Races.json
```

Missing files are skipped. Rows are **UPSERTED by index**: a pack row whose
index already exists **replaces** that row in its table. Layer order is
`--pack` order — the system pack first, the campaign pack last, so the campaign
wins on a shared index.

Consequence worth internalizing: shadowing an SRD row to add one field means
re-supplying **every** field you want to keep. Copy the SRD row's `desc`
verbatim; a paraphrase silently becomes the rules text users see.

## Authoring A Row

1. **Start from a skeleton:**
   `terminal(command="target/debug/blackletter_cli pack-template <kind>")`
   prints a pack row with all required fields pre-filled (pack row types have no
   JSON Schema, so this is the shape of record).
2. **Use bare indexes in references.** A `subclass.index` written as
   `"subclasses/foo"` is invisible to the grant resolver: the feature silently
   never lands on a sheet, with no error. Prefixes are a lint failure for a
   reason.
3. **Don't collide with an SRD index** unless shadowing is the intent. New
   content indexes should be namespaced by source where natural
   (`clockwork-magic`, `beast-of-the-land`).
4. **Keep prose fidelity to the printed rule.** Feature/subclass links use the
   row's `parent` field, not a name prefix — subfeatures land on a sheet named
   `"Parent: Subfeature"`, and gates that match feature names must tolerate that.
5. **Model resources as data, not prose.** Charge pools are `Effect::Meter` rows;
   scaling is pack data (`scale_table` tiers, `level_scaled`, `pb_multiple`,
   `scale_offset`). A prose-only resource ("2 uses per rest") that isn't an
   explicit meter row never materializes.
6. **Feature-granted spells ride the feature row** (level-gated spell groups, with
   the always-prepared flag where the rule says so) — not a separate grant, so
   they prune when the feature goes. Feat rows carry the same `spells` seam
   (2026-12-13): `refresh_feature_spell_grants` matches held names against the
   Feats table too, so a feat like Telekinetic grants its cantrip with
   `from_feature` provenance (the prereq `index` there is total character level).
7. **Companion/minion definitions** are pack rows too (`5e-SRD-Companions.json`):
   `stat_block: "Own"` for formula-backed creatures or
   `{"Monster": "<index>"}` for monster-backed ones, plus typed `command` and
   `summon` rules. The monster rows they point at are SRD data.

## JSON Style

- Rewriting a pack file with a script: `json.dump(..., ensure_ascii=False)`.
  The default escapes em-dashes and curly apostrophes to `\uXXXX` and bloats the
  diff past review.
- Some SRD scalars are inconsistently spelled across rows (a speed as `"40 ft."`
  or a bare number). They go through a raw-text deserializer — never force-parse
  them into a typed field, and never "fix" the source text.
- Pack files are data, not code: no comments, no trailing commas, one row object
  per entry in a top-level array.

## Validation

```bash
target/debug/blackletter_cli check --pack <pack-dir>
```

Parses every present `5e-SRD-*.json` into its row type, merges over the SRD, and
runs a reference-integrity sweep: dangling references, duplicate indexes, and
prefixed-index lints. With no path it checks the system corpus dir.

**Gap to know:** the checker validates a fixed list of tables. A pack table the
checker doesn't register (for example magic items, skills, rule sections,
equipment categories) parses at load but is **never validated** — a typo there
surfaces as a missing row at runtime, not as a check failure. When a new table
is added to the corpus loader, it must also be registered in the checker's pack
table list.

Then prove the row is reachable:

```bash
target/debug/blackletter_cli lookup '<row name>' --pack <pack-dir>
target/debug/blackletter_cli wiki query 'kind:feature <name>' --pack <pack-dir>
```

and, if it changes a build, re-run the suite (see `blackletter-build-testing`) —
a pack change that moves a derived number must be re-pinned with `--write-expect`,
not hand-edited into the pin.

## Pitfalls

- A pack row that shadows an SRD row also shadows its **layer stamp**: the wiki
  prints it as pack content, which is right — the text on screen is yours.
- Expect pins only check keys present in the pin, so a new derived block needs
  regeneration or it silently goes unpinned.
- Anything that mirrors validator math must read the **merged** corpus; reading
  only the pack misses SRD racial bonuses and rewrites specs wrong.
- Never point committed code, tests, or fixtures at a pack dir: pack paths are
  machine-local by design. Repo tests use the vendored SRD only.

## Verification

1. `check --pack <dir>` exits 0 and reports the rows it parsed.
2. `lookup` / `wiki query` with the same `--pack` finds the new row by name and
   by index.
3. The suite is green with both pack layers; any pin that moved was moved by
   `--write-expect`, and a second regeneration run leaves the specs dir clean.
4. `git status` in the engine repo shows **no** pack JSON — pack content lives in
   the private pack repo.
