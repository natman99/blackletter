---
name: blackletter-house-rules
description: "Write and validate typed house-rule override files."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [house-rules, overrides, citations, campaigns]
    related_skills: [blackletter-corpus-packs, blackletter-cli, blackletter-mcp-for-agents, blackletter-rule-verification]
---

# Blackletter House Rules

A house rule is a **typed, cited change to one corpus row**, applied at load
time over the packs. It is not a fork of the corpus and not prose in a note: the
change lands in the row every reader uses (builds, wiki, MCP, GUI), and it
carries the citation that makes it auditable.

## When to Use

- The table changes a spell's level, casting time, range, duration,
  concentration, ritual flag, components, material, or description.
- A GM ruling from a session needs to reach builds, the wiki, and agents at once.

Don't use for: adding new content (that's a pack row — see
`blackletter-corpus-packs`), or changing non-spell rows (v1 refuses those by
name rather than silently ignoring them).

## File Format

A JSON array of overrides. `kind` + `index` name the target exactly like a wiki
row id; `field` and `value` are flattened into one object (tagged JSON):

```json
[
  {
    "kind": "spell",
    "index": "shield",
    "field": "casting_time",
    "value": "1 action",
    "source": "Session 2026-12-05; campaign-notes ruling"
  }
]
```

Valid `field` tags and value shapes:

| `field` | `value` |
|---|---|
| `level` | integer (0 = cantrip) |
| `casting_time` | corpus-shaped string, e.g. `"1 bonus action"` |
| `range` / `duration` | corpus-shaped string |
| `concentration` / `ritual` | `true` / `false` |
| `components` | array of `"V"`, `"S"`, `"M"` |
| `material` | prose string |
| `desc` | array of paragraph strings (replaces the description wholesale) |

`source` is **required**. An uncited house rule is exactly the drift this format
exists to prevent, so there is no way to omit it.

## Where Files Live

- A user-level file: `$XDG_CONFIG_HOME/blackletter/house-rules.json`.
- A campaign file: `<campaign-root>/house-rules.json` — the campaign wins, and
  the app re-folds both whenever a campaign pack layer is merged (a pack row can
  shadow a ruled index, so rulings re-apply after the merge).
- CLI/MCP take them explicitly: `--overrides <file>` (repeatable, applied over
  the `--pack` layers in order).

## Validate Before Trusting

```bash
target/debug/blackletter_cli house-rules <file> --pack <pack-dir>
```

One line per applied change — target, field, `old -> new`, citation — and a
nonzero exit naming **every** unresolvable target in one pass. That command is
the validator for hand-edited rule files; run it before telling anyone a ruling
is in effect.

## How Rulings Surface

- Rows carry the **ruled** values, so every reader answers ruled for free:
  builds, `lookup`, `spells`, `wiki`, the MCP tools.
- The wiki detail pane shows a HOUSE RULE badge with `field = value — citation`
  lines.
- The MCP `house_rules` tool lists every active ruling with its citation;
  `cast_sequence` and `concentration_check` use ruled values and cite the ruling
  in their notes.
- In the GUI's wiki tab, `r` on a campaign-notes row opens a ruling form that
  upserts into the campaign's `house-rules.json` with the note as the citation —
  that is the intended feeder from GM notes into ruled data. Never write rulings
  back into the notes vault itself.

## Pitfalls

- Overrides resolve **all** targets before mutating anything: a bad file reports
  every problem and applies nothing. Last entry wins per field.
- A sheet built before a ruling keeps its old numbers — the sheet copy may
  predate the corpus ruling. `can_cast` notes corpus rulings it disagrees with;
  rebuild the sheet when a ruling matters to a build.
- `desc` replaces the whole description, so supply every paragraph you want to
  keep.
- A ruling that changes a build's derived numbers will move expect pins; re-pin
  with `--write-expect` (see `blackletter-build-testing`) rather than editing the
  pin.

## Verification

1. `house-rules <file> --pack …` exits 0 and prints one line per intended change
   with the right `old -> new`.
2. `lookup <spell> --overrides <file>` (or `wiki query`) shows the ruled value.
3. A build that depends on the ruling is rebuilt, and its pin regenerated if a
   number moved.
