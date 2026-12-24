---
name: blackletter-cli
description: "Drive the blackletter CLI: builds, checks, lookups, pins."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [cli, corpus, validation, agent-tools]
    related_skills: [blackletter-build-testing, blackletter-corpus-packs, blackletter-mcp-for-agents, blackletter-wiki-dsl]
---

# Blackletter CLI

`blackletter_cli` is the headless surface: build characters, validate JSON,
query the corpus, serve it to agents. The GUI is a separate binary
(`blackletter`) and is never a substitute for the CLI in scripts or tests.

## When to Use

- Building or rebuilding a character sheet from a spec.
- Validating specs, sheets, or a corpus pack before trusting them.
- Answering "what does this class get / which spell is this / what must my spec
  answer" without opening the GUI.
- Diffing sheets, dumping a ledger, checking a regression pin.

Don't use for: the build-suite workflow as a whole (see
`blackletter-build-testing`), pack authoring (`blackletter-corpus-packs`).

## Corpus Resolution

Every command loads the SRD from, in order: `$BLACKLETTER_SRD_DIR` → the
vendored `srd/2014/en` beside the repo → the dev clone. Then `--pack <dir>`
layers merge over it **in the order given** (later pack wins per index), then
`--overrides <file>` layers apply over the packs.

**Pitfall:** an installed (cargo) CLI has no vendored SRD beside it, so export
`BLACKLETTER_SRD_DIR=<repo>/srd/2014/en` or run from the repo dir. The failure
is at SRD load, **before argument parsing**, so it reads like a bad flag when it
isn't.

## Quick Reference

```bash
blackletter_cli schema <kind>          # JSON Schema (…character, build)
blackletter_cli template <kind>        # starter instance of a sheet type
blackletter_cli pack-template <kind>   # starter PACK row (spell, levels, feature,
                                       # feat, subclass, class, background, race, trait)
blackletter_cli check [PATHS…] --as <kind> --pack
blackletter_cli build <spec> [--out f] [--pack d]… [--overrides f]… [--seed n]
                      [--expect f] [--suite] [--coverage] [--write-expect]
                      [--json-summary] [--verbose]
blackletter_cli ledger <sheet> [--expect f] [--pack d]… [--overrides f]…
blackletter_cli recap <table-events.db>   # VTT session log as ledger text,
                                          # starred rows leading (read-only:
                                          # safe while the VTT is running)
blackletter_cli diff <a> <b>
blackletter_cli print <sheet> [--pack d]
blackletter_cli lookup <term> [--pack d]… [--overrides f]…
blackletter_cli spells <class> [--level n] [--exclude a,b] [--subclass s] [--pack d]…
blackletter_cli skills <class> [--pack d]…
blackletter_cli prompts <class|race|background> [--pack d]…
blackletter_cli wiki query '<dsl>' [--json] [--pack d]… [--overrides f]… [--vault dir]
blackletter_cli wiki show --vault <dir> '<kind>:<note path>'
blackletter_cli house-rules [FILES…] [--pack d]
blackletter_cli mcp [--pack d]… [--overrides f]… [--vault dir] [--library f] [--sheet f]
```

`check --pack` with **no paths** validates the system corpus dir
(`$XDG_CONFIG_HOME/blackletter/corpus`) — a bare `check --pack` is not a no-op.

## Ergonomics That Save Loops

- **`prompts <class>`** prints every choice a spec must answer with exact
  candidate indexes. Run it before writing a spec, not after the validator
  complains.
- **`spells <class> --subclass <sub> --exclude <picked>`** gives the legal
  known-spell candidates minus what's taken; expanded-table entries are flagged
  `*` and are auto-granted (never pick them).
- **`build --json-summary`** prints exactly the snapshot JSON to stdout (progress
  to stderr): `hp_total/ac_total/subclass/scores/languages/spells/meters/levels`.
  Pipeable; no digging through meters maps.
- **`build --write-expect`** generates or refreshes a regression pin; with
  `--suite` it rewrites every spec's pin in one corpus load.
- **`ledger <sheet> --expect <pin>`** verifies a saved sheet against a pin
  without rebuilding it.
- **`lookup <term>`** substring-searches every corpus table by name or index —
  the way to find the exact index a spec field needs.

## Error Text Is The Verification Signal

The CLI refuses with close candidates, always: unknown spell indexes append the
five nearest legal same-level spells from that class's list; unknown kinds name
the valid ones; `wiki query 'colour:red'` names the valid DSL keys;
`house-rules` names every unresolvable target in one pass. Read the whole error
before editing — it usually lists every problem at once.

## Pitfalls

- `--suite` treats every `*.json` in the directory as a spec; expect files must
  be named `<stem>-expect.json` or the spec passes vacuously (an orphan expect
  is a hard failure).
- `check --pack` only validates the tables registered in the checker; a pack
  table that isn't registered parses at load but is never checked — see
  `blackletter-corpus-packs`.
- `print`/`ledger` resolve feature and spell names through the corpus, so pass
  the same `--pack` layers the sheet was built with, or lookups miss.
- Companion numbers are **derived** from the corpus at query time: any command
  that checks them (`ledger --expect`, `build --expect`) needs the pack that
  defines the companion row.
- The GUI autosaves sheets; a sheet you built with `build` and then opened in the
  GUI may have drifted. Rebuild for a clean sheet.

## Verification

A command did what you think when: exit code 0 **and** the named output exists
(`--out` path, `--json-summary` parses, `check` reports the file count it
parsed). For a suite run, the completion criterion is in
`blackletter-build-testing`.
