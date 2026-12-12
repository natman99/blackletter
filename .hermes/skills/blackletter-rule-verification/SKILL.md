---
name: blackletter-rule-verification
description: "Check rules claims against the SRD, never from memory."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [rules-integrity, srd, 2014, verification]
    related_skills: [blackletter-corpus-packs, blackletter-cli, blackletter-build-testing]
---

# Blackletter Rule Verification

Blackletter implements **strict 2014 D&D 5e**. Never implement, pin, or explain
behavior from memory of the rules — the corpus in this repo is the source, and
edition drift is the project's most expensive class of bug.

## The Rule

Before asserting a rule (in code, a spec, a pack row, a test name, or a reply to
the user), look it up in the corpus and quote what the row says. If the corpus
disagrees with your memory, the corpus wins until proven wrong — and proving it
wrong requires the printed rule, not a preference.

Prerequisites and restrictions are where this bites hardest: a prerequisite that
exists in a later printing of the same subclass is **not** a 2014 prerequisite.
Never add a race, ability, or feature gate you have not seen written down.

## Where The Sources Are

- **Vendored SRD JSON** (`srd/2014/en/5e-SRD-*.json`) — CC-BY/OGL, in-repo, and
  the first place to look. Query it directly:

  ```bash
  python3 - <<'EOF'
  import json
  rows = json.load(open("srd/2014/en/5e-SRD-Subclasses.json"))
  for r in rows:
      if r["index"] == "<index>":
          print(json.dumps(r, indent=2)[:2000])
  EOF
  ```

  Same pattern for `5e-SRD-Features.json` (grep the `parent` field to find a
  subclass's feature tree), `5e-SRD-Levels.json` (the level-by-level grant
  table), `5e-SRD-Spells.json`, `5e-SRD-Monsters.json`.
- **The CLI** for the engine's own answer: `lookup <term>`, `wiki query`,
  `spells <class>`, `prompts <class>`, `schema <kind>`.
- **Campaign notes / SRD notes in a vault** for prose context, read through the
  wiki (`--vault`) rather than by hand-parsing files.
- **The printed book** for non-SRD content. If the text isn't available, say so
  and ship the part that is verifiable; label the rest as unverified prose
  rather than encoding a guess as logic.

## Verifying A Claim About The Engine

1. **State the claim narrowly.** "Feature X lands at level N" beats "X works".
2. **Get the data.** The corpus row(s) plus the engine's own output — a build
   spec through `build --json-summary`, or `ledger <sheet>` — not a reading of
   the source code.
3. **Print the row, not an aggregate.** When reporting a parse or mapping
   problem, show the single offending row verbatim. Aggregate counts ("100
   malformed speeds") get challenged because they can't be eyeballed, and they
   hide that the shape is consistent.
4. **Check the data before blaming the parser.** A "bad parse" is usually a
   corpus row that disagrees with its neighbors. Confirm the row's shape against
   the SRD's own convention first; if the source really is inconsistent, model
   the inconsistency (raw-text passthrough) instead of forcing a type.
5. **Pin it.** A verified rule becomes a suite spec with an expect file (see
   `blackletter-build-testing`), so the rule stays verified.

## Reporting Shape

When a verification contradicts something already shipped, report:

- the exact corpus text (quoted),
- what the engine currently does,
- what 2014 says,
- the fix, and whether it needs a pack row, an engine change, or both.

Say plainly when something is unverified: "I could not find the printed text for
this; it ships as prose only, with no logic behind it." Never present a
reconstruction as a rule.

## Pitfalls

- 2024-edition phrasing in a bug report or user request is not license to
  implement it. Confirm which printing is meant before writing logic.
- SRD prose and pack prose can differ for the same index (a pack row upserts the
  SRD row). Quote the layer the engine actually serves — the wiki prints the
  source layer for exactly this reason.
- A test that encodes a remembered rule is a bug factory: derive the expectation
  from the corpus row and name the test after the rule, not the fix.
- Don't "fix" SRD data to be tidy; downstream consumers expect the source's
  shape.

## Verification

The claim is verified when: the corpus text is quoted, the engine's output is
shown from a real command, and (for anything that changes behavior) a suite spec
pins it with `suite: N specs, 0 failed`.
