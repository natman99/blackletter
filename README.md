Blackletter
===

Blackletter is an implementation of Dungeons and Dragons 5e mechanics in Rust :rocket:. 

## Project Layout

### Blackletter Types
The home of the core logic.
Should be usable for single classed builds.

Statically typed using Rust's type system. Nearly all mechanics covered and customizable.

- Types implement serde, JsonSchema, and Rhai bindings under the respective `serde`, `schema` and `rhai` features.

### Blackletter Cli
Headless CLI — the harness for humans and AI agents writing Blackletter types and builds.
- `schema <kind>` / `template <kind>` — JSON Schema and starter JSON for every type (spell, item, race, class, character, build, ...).
- `check [--as <kind>] [--pack <dir>] <file>...` — validate JSON against the typed structs, with field paths; `--pack` validates a whole corpus pack and sweeps reference integrity.
- `build <spec.json> [--out sheet.json] [--seed N]` — end-to-end character from a declarative BuildSpec (race/subrace, class stack with multiclass entry gates, subclass, background, scores, skill/language/equipment picks, spells, ASI/feat per level); every unresolvable choice is a hard error naming the valid options.
- `print <sheet.json>` — human-readable dump of a saved sheet.

### Blackletter Scripting
Integration with (rhai)[https://rhai.rs/] for building characters in a scripting language.

- Create a character from rhai script
- Script against a sheet in real time to calculate feature interactions and rolls.

- [ ] Add rhai docs
  - For now, examples can be found in src/tests.rs

```rust
name = "Bob";
classes[0].set_level(2);
classes[0].set_class("warlock");
classes[0].subclass = "cool subclass";
ability_scores.str = 14;
health.max = 42;
let i = spell("Cool Spell");
i.damage();
i.component("V");
i.desc("Cool spell goes boom");
i.cast_time("1 action");
i.level = 2;
i.ritual = true;
i.ranged();
i.damage("2d4", "fire");
spells.add(i);
```

### Blackletter
The GUI culmination of all the projects.

- [ x ] Hot reloading
  - Hot reloading preserves consumable resources and health across changes.
- [ x ] Basic character information 
- [ ] Inventory (partial)
- [ ] Spells + Meters
- [ x ] Integration with [blackletter_scripting](#blackletter-scripting)

## Platform support
- Should work on most Linux distributions
  - Install rust toolchain
  - Follow errors for missing system packages
- Windows 
  - Install rust toolchain
- Mac Os
  - Probably works, but untested

## Building
1. Clone this repo.
2. This.
This project uses info from the D&D Srd. Clone it before building.
```bash
git clone https://github.com/5e-bits/5e-database
cargo build
```
Or this.
To install Blackletter ui to path (what you probably want)
```bash
git clone https://github.com/5e-bits/5e-database
cargo install --path blackletter --locked
```
