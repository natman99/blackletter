---
name: blackletter-wiki-dsl
description: "Query the rules wiki with the filter DSL and lenses."
version: 0.1.0
author: Blackletter maintainers, Hermes Agent
license: MIT
platforms: [linux, macos]
metadata:
  hermes:
    tags: [wiki, dsl, search, facets, campaign-notes]
    related_skills: [blackletter-cli, blackletter-mcp-for-agents, blackletter-corpus-packs]
---

# Blackletter Wiki DSL

One index, every kind: SRD and pack rows plus (when a campaign is attached)
notes-vault pages. Three frontends share it — the GUI wiki tab (`w`, filter bar
plus facet chips), `blackletter_cli wiki query`, and the MCP `wiki_query` tool.
Free text ANDs with the typed filters; a row must match **all** of them.

## Grammar

Space-separated terms; a quoted phrase is one free-text term; `key:value` sets a
facet. Values with spaces need quotes.

| Key | Values |
|---|---|
| `kind:` | `spell`, `feat`, `feature`, `item`/`equipment`, `magic item`, `race`, `subrace`, `class`, `subclass`, `background`, `trait`, `condition`, `skill`, `rule section`, `monster`, and the notes kinds `npc`, `character`, `location`, `event`, `group`, `lore`, `dungeon` |
| `level:` | `3`, `<=3`, `>=6`, `1..4` (spell level; `>=` tops out at 9) |
| `class:` / `school:` / `dmg:` / `dc:` / `category:` / `property:` / `size:` / `rarity:` / `weapon:` / `wrange:` / `armor:` | lowercase names, repeatable (OR within the key) |
| `cast:` | `action`, `bonus-action`, `reaction`, `longer` |
| `comp:` | `v`, `s`, `m` |
| `attack:` | `attack`, `save`, `neither` |
| `range:` | `self`, `touch`, `short`, `long` |
| `duration:` (`dur:`) | `instant`, `concentration`, `timed` |
| `conc:` (`concentration:`), `ritual:`, `attunement:` | `yes` / `no` |
| `prereq:` | `none`, `str13`, `int` (ability, optional score minimum) |
| `cost:` / `weight:` | max, `<=50` or `50` |
| `ac:` / `speed:` | min, `>=18` or `18` |
| `die:` (`hitdie:`) | hit-die sides, e.g. `d10` or `10` |
| `cr:` | challenge rating: `3`, `1/2`, `<=1/2`, `>=10`, `1..3` (fractions `1/8 1/4 1/3 1/2 3/4`) |
| `type:` | creature type or subtype, lowercase, repeatable (`undead`, `dragon`, `devil`) |
| `visibility:` | `public` hides pack-tagged DM-only rows (the Player Window stance); `dm` shows everything (default). Tagged by a pack's `visibility.json` sidecar |
| `owned:` / `eligible:` | `yes` / `no` — **sheet lenses**, see below |

Examples:

```
kind:spell level:<=2 concentration:yes "fire"
kind:feat prereq:str13
kind:magic item attunement:no rarity:rare
kind:monster size:huge speed:>=40
kind:monster cr:1..3 type:undead
owned:yes kind:monster
```

A bad key fails with the full valid-key list in the error — that message is the
reference when the DSL refuses.

## Sheet Lenses

`owned:yes` / `eligible:yes` are relative to a character sheet, so they need one
attached: the GUI's open sheet, or `--sheet <file>` on the CLI/MCP. `owned`
covers the sheet's spells, feats, features, languages/tool/weapon/armor
proficiencies, and the **monster rows its companions stand inside** (a thrall
owns the zombie block); `eligible` adds prereq satisfaction (score, level,
proficiency, spellcasting, and campaign feats the sheet already has).

## Campaign Notes

With a vault attached (`--vault <shale-vault-root>`, or the GUI's open campaign),
notes pages become rows: a page's **tags** decide its kind (`type: npc`,
`type: location`, …), its **wiki links** become edges, and its frontmatter
(`cr`, `ac`, `hp`, `gold`, `weight`, `value`, `rarity`, `attunement`, `tags`)
becomes facets. `kind:npc` finds the NPCs; `owned:yes kind:item` finds tagged
inventory.

Read a page with `wiki show`:

```bash
blackletter_cli wiki show --vault "<vault-root>" 'character:<Path/To/Note.md>'
```

The target is the row id's `<kind>:<path>` half — the kind is decorative, the
path is vault-relative.

## Detail Pane Semantics (GUI)

- `w` from any list opens the row; `Enter` follows a link, `Backspace` goes back.
- A row shows its **source layer** (SRD / pack / library / notes) and, when
  ruled, a HOUSE RULE badge with `field = value — citation` lines.
- A monster row renders its full stat block (size/type/alignment, AC with the
  armor note, HP with the dice formula, speeds, six scores with modifiers, saves,
  immunities, condition immunities, senses with passive Perception, CR with XP
  and proficiency bonus, traits, actions, reactions, legendary actions).
- A spell row's pickability against the open sheet is computed, not printed from
  prose.

## Pitfalls

- Free text ANDs with facets: `kind:spell "fire ball"` can miss a row whose name
  is `fireball`. Prefer one token, or drop the phrase and use `school:evocation`.
- `kind:item` is shared between corpus equipment and campaign inventory pages —
  check the row's layer, not the kind, to tell them apart.
- Notes kinds are campaign-only: without a vault those `kind:` values return
  nothing rather than erroring.
- The CLI/MCP index has no sheet by default, so lenses fail with a message naming
  `--sheet` instead of returning an empty list.

## Verification

1. The query prints a row count and the expected row (`wiki query … --json` for
   machine-readable rows).
2. A typo'd key fails loudly with the valid-key list — if it silently returns
   nothing, the term was parsed as free text, so quote or rename it.
3. For a lens, the same query with `--sheet` returns rows and without it errors.
