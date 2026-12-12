# Companions & Minions — Implementation Plan

> **For Hermes:** implement directly (this session holds the design context); commit per task.

**Goal:** model owner-linked creatures (drake companion, steel defender, later familiars/beast companions/thralls) as first-class sheet entities with owner-derived stats, mutable HP, and typed command economy.

**Architecture:** a companion is *derived stats + stored state*. The definition lives in a new corpus table (`5e-SRD-Companions.json`) whose AC/HP/to-hit values are formulas over the owner (level, PB, ability mods, spell save DC). The sheet stores only identity + HP + meters + summon state; everything else recomputes at query time, exactly like `Modifiers` treats expertise/senses. Grants ride the existing feature-effect pipeline via a new `Effect::Companion { index }`, refreshed/pruned on level change the way `refresh_racial_trait_grants` / `prune_grant_meters` already work.

**Tech stack:** Rust 2024 (no `unsafe`), strict 2014 rules, serde/schemars opt-in features, existing pack-merge + expect-suite machinery.

## Decisions (user-approved 2026-12-12)

1. **Vendor `5e-SRD-Monsters.json`** into `srd/2014/en/` (CC-BY; 334 rows, 1.34 MB) — unlocks SRD-backed minions and later DM-side monsters.
2. **Companion HP is mutable sheet state** (damage/death/revive are real).
3. **First slice = engine core + executor grants + expect pins.** GUI rows, MCP tools, dungeon tokens are follow-ups (Phase 3).

## Rules sources (verified, cite in rows)

- **Steel Defender** — TCE p.19 (`url: "tce:p19"`): Medium construct; AC 15; HP 2 + Int mod + 5×artificer level (d8s = level); Speed 40; 14/12/14/4/10/6; saves Dex +1+PB, Con +2+PB; skills Athletics +2+PB, Perception +0+PB×2; immune poison; immune charmed/exhaustion/poisoned; darkvision 60, passive Perception 10+PB×2; PB = owner's; Vigilant (can't be surprised); Actions: Force-Empowered Rend (owner's spell attack mod to hit, 1d8+PB force), Repair 3/day (2d8+PB, self or construct/object ≤5 ft); Reaction: Deflect Attack. Economy: shares owner initiative, acts immediately after owner; only Dodge unless owner spends a bonus action; free actions while owner incapacitated. Mending heals 2d6; death within 1 hour → action + smith's tools + expend a 1st+ slot → returns after 1 minute at full HP. New defender at end of a long rest (smith's tools); old one perishes; perishes if owner dies.
- **Drake Companion** — Fizban's Treasury of Dragons (`url: "fiz:p16"`; NOT in TCE): Small dragon; AC 14+PB; HP 5 + 5×ranger level (d10s = level); Speed 40 (fly = walk at drakewarden 7, size grows to Medium, mountable); 16/12/15/8/14/8; saves Dex +1+PB, Wis +2+PB; immunity by Draconic Essence (acid/cold/fire/lightning/poison, chosen at summon); darkvision 60, passive Perception 12; speaks Draconic; PB = owner's. Bite +3+PB, 1d6+PB piercing (+1d6 essence at 7). Reaction Infused Strikes: +1d6 essence when a visible creature within 30 ft hits a target. Summon: action, ≤30 ft, 1/long rest unless a 1st+ slot is spent; lasts until 0 HP / re-summon / owner death. Drake's Breath (drakewarden 11): 30-ft cone 8d6 (10d6 at 15), Dex save vs owner's spell save DC, 1/long rest unless a 3rd+ slot.
- Same leash wording covers beast-master companions (PHB/TCE p.61) and find familiar — the `CommandRule` below is not drake-specific.

---

## Status (2026-12-12)

Phase 0 and Phase 1 are LANDED: engine 57d385e (monsters vendored in 63dbb84),
corpus repo d3746b0 (pin normalization) + b92a15b (companion rows). Suite
160/160, coverage gates full, workspace tests green, 13 new engine tests.

Phase 2 is PARTLY landed. The `stat_block: Own | Monster(index)` seam is in
(engine d2680ba): a monster-backed companion reads AC/HP/speed/size/scores/
saves/skills/senses/immunities and its action list off the vendored Monsters
row, while the companion row keeps the owner link, command rule, meters and
level gates. The TCE primal companion is in as the first companion *choice*
(engine fb0f1d6, corpus 92a43f0): `Effect::CompanionChoice { options }` +
`choices.companions` + `resolve_companion_choices`, pinned at AC 19 / 105 HP
for a level-20 beast-master with Beast of the Land.

Spell-granted minions are in too (engine 1a98d7b, corpus 60bbb79): a
definition row can name the spell that creates it (`spell:
"find-familiar"`), and every row sharing that spell index is one form of
that spell's choice. The pick is OPT-IN — no pick means the character
never cast the ritual, which is the honest reading, not a hole.
`Companion.spell` records the provenance, so the prune rule follows the
spell (level down past the slot and the thrall is gone) while
feature-granted companions still follow the feature. Find familiar's
fifteen SRD forms are monster-backed rows (owl = AC 11 / 1 HP / fly 60
straight off the table), with `cannot_attack` suppressing the block's
Bite. Pinned in `web_familiar_spec`.

Familiar form changes and restricted forms are in (engine 84829be, corpus
418f610): `change_familiar_form` swaps the row in place (one familiar at a
time; the new block brings a new HP pool, so the old body's wounds go with
it), and `choose_familiar_type` re-makes the celestial/fey/fiend choice the
spell asks for each cast — stored like the drake's essence, never a build
choice. `requires_feature` opens a form (imp/quasit/sprite/pseudodragon need
Pact of the Chain) and `cast_via` names the features that supply the casting;
Pact Magic slots count only on the feature route. Expect pins gained
`creature_type`.

Phase 3's first surface is in too (engine 36dd498): the MCP tool
`companion_status` reports every companion on the attached sheet with its
derived numbers — AC, current/max HP plus the damage behind them, speeds,
size, creature type, saves, skills, passive Perception, immunities,
darkvision, granting route, on-field state, command and summon rules,
meters, traits, and the level-gated action list. Verified live over stdio
against both a Pact of the Chain warlock (imp: Tiny fiend, AC 13, fly 40,
darkvision 120, Deception +4, no actions) and a drakewarden 8 (AC 17 /
45 HP, off-field, Summon Drake 1/1, Bite + Magic Fang, no Drake's Breath).

The spellbook-entry gap is closed: `DatabaseFeature.spells` (the same
level-gated group shape a trait uses, plus a `prepared` flag for "you
always have it prepared") and `build::refresh_feature_spell_grants` put
feature-granted spells on the sheet, stamped with `Spell::from_feature` so
the pass prunes its own entries and never touches a class-learned spell.
The Pact of the Chain row now carries the grant, and its prose is the SRD's
own text again (the pack paraphrase had a typo and had dropped the
forgo-an-attack rule). The pack row also went back to the SRD's name —
"Pact of the Chain", with `parent: Pact Boon` carrying the subfeature link
instead of a name prefix.

Phase 2's slot-spend/count piece is in (engine 219d91d, corpus bca1093):
`cast_minion_spell` spends one slot per creature (animate dead picks "a
pile of bones or a corpse" — one casting per corpse), `release_minion`
shrinks the horde, `reassert_control` is the SRD's maintenance casting, and
the cap (`max_count`, enforced across every minion the same spell granted)
is what stops the fifth thrall. `refresh_companions` reads the sheet's
concentration, so a broken concentration empties a summoning. CommandRule
gained `BonusActionCommand { range_ft }` for animate dead's control.

Still open: group summons (conjure minor elementals is ONE casting for a
whole group, so its rows need a per-casting flag rather than the
one-slot-per-creature rule), and animate dead's 24-hour control window is
a campaign fact — the sheet has no clock, so the engine records the
control and the re-casting, not the deadline.

One design change from the plan, made while writing the tests: the sheet stores
`damage_taken`, not `hp_current`. Current hit points are derived as
`hp_max - damage_taken`, so a level-up grows the pool while a wounded drake
stays wounded by exactly the same amount — storing current HP would have
required storing the old maximum too.

Also found while pinning: expect files were not deterministic. `serde_json`'s
Map sorts keys unless `preserve_order` is enabled, and that feature arrived
only through schemars, so a CLI build without it rewrote every pin in sorted
order; and the snapshot iterated `Meters` (a HashMap), so pin key order
depended on the process hash seed. Both fixed (workspace Cargo.toml pins
`preserve_order`; the snapshot sorts meter names).

Validator trap worth remembering: a companion choice validator that walks
`corpus.levels` filtered by class index demands the pick from every ranger,
including drakewarden. Use `levels_for(class, None)` plus
`levels_for(class, Some(sub))` — the walk the level-up flow takes.

## Phase 0 — vendor the SRD monster table

### Task 0.1: copy the file
```bash
cp 5e-database/src/2014/en/5e-SRD-Monsters.json srd/2014/en/
```
Verify: `python3 -c "import json;print(len(json.load(open('srd/2014/en/5e-SRD-Monsters.json'))))"` → `334`.

### Task 0.2: `DatabaseMonster` mirror
Create `blackletter_types/src/database/monster.rs` — faithful raw mirror (strings for size/type/alignment so a corpus quirk never fails the load, `#[serde(default)]` everywhere, serde/schemars gated like `database/item.rs`). Fields needed now: `index, name, size, r#type, alignment, armor_class (Vec<{type,value}>), hit_points, hit_dice, speed (BTreeMap<String,String>), strength..charisma, proficiencies (Vec<{value, proficiency: Reference}>), damage_{vulnerabilities,resistances,immunities}, condition_immunities, senses (BTreeMap<String,String>), languages, challenge_rating, proficiency_bonus, traits/actions/reactions (Vec<{name,desc,attack_bonus,damage}>), url`.
Register: `blackletter_types/src/database/mod.rs` (`pub mod monster;`), `Corpus.monsters: Vec<DatabaseMonster>`, read in `Corpus::load`, `merge_by_index` in `merge_dir`, index in `build_indexes`, accessor `Corpus::monster(index)`.

### Task 0.3: test
In `blackletter_types/src/database/corpus.rs` tests: extend `corpus_loads_all_tables` with `assert!(c.monsters.len() > 300)` and add `monster("wolf")` resolving with AC 13 / 11 HP.
Run: `cargo test -p blackletter_types --features serde,schema,rhai` → all ok.
Commit: `feat(corpus): vendor SRD monsters table`.

---

## Phase 1 — companion core (engine + pins)

### Task 1.1: formula type
`blackletter_types/src/database/companion.rs`:
```rust
pub enum StatTerm {
    Flat(i64),
    OwnerLevel { per: i64 },     // 5 * ranger level
    OwnerProficiency,            // PB
    OwnerAbility(Score),         // Int mod for the defender's HP
    OwnerSpellSaveDc,
    OwnerSpellAttack,
}
pub type StatFormula = Vec<StatTerm>;   // summed; empty = 0
```
plus `pub fn eval(formula: &StatFormula, owner: &Character) -> i64` (uses the owner's existing PB / ability-modifier / spell-save-DC helpers — confirm exact names in `sheet/mod.rs` before writing).
Test: drake AC formula `[Flat(14), OwnerProficiency]` at level 8 (PB +3) = 17; drake HP `[Flat(5), OwnerLevel{per:5}]` at 8 = 45; defender HP `[Flat(2), OwnerAbility(Int), OwnerLevel{per:5}]` at 20 with Int 20 = 112.

### Task 1.2: definition row
Same file — `DatabaseCompanion`:
```rust
pub struct DatabaseCompanion {
    pub index: String, pub name: String,
    pub class: Reference, pub level: i64, pub url: String,
    pub size: String, pub creature_type: String,
    pub ac: StatFormula, pub hp: StatFormula,
    pub speed: i64, pub fly_at_level: Option<i64>, pub grows_at_level: Option<i64>,
    pub ability_scores: [i64; 6],           // str,dex,con,int,wis,cha
    pub saves: Vec<CompanionBonus>,         // {Score, base, plus_pb}
    pub skills: Vec<CompanionBonus>,        // {Skill, base, pb_multiple}
    pub damage_immunities: Vec<DamageType>,
    pub essence_determines_immunity: bool,
    pub condition_immunities: Vec<ConditionKind>,
    pub darkvision_ft: i64, pub passive_perception: StatFormula,
    pub languages: Vec<String>,
    pub traits: Vec<CompanionTrait>,        // {name, desc, Vigilant flag}
    pub actions: Vec<CompanionAction>,      // {name, kind, to_hit: Option<StatFormula>, damage: Option<DamageFormula>, desc}
    pub reactions: Vec<CompanionAction>,
    pub command: CommandRule,               // LeashAfterOwner { .. } | OwnInitiative
    pub summon: Option<SummonRule>,         // {action, limit_meter, slot_override}
    pub meters: Vec<Meter>,                 // companion-scoped resources (summon 1/LR, Repair 3/day)
}
```
Wire into `Corpus` (field, load, merge, index, accessor) exactly as Task 0.2 did for monsters. `check --pack` must accept the new file (`blackletter_cli` check table list).

### Task 1.3: sheet state
`blackletter_types/src/sheet/companion.rs`:
```rust
pub struct Companion {
    pub index: String, pub name: String, pub owner_class_pos: usize,
    pub essence: Option<DamageType>,
    pub hp_current: i64,
    pub summoned: bool,
    pub meters: Meters,
}
pub struct Companions { pub inner: Vec<Companion> }
pub struct CompanionStats {   // computed, never stored
    pub ac: i64, pub hp_max: i64, pub speed: i64, pub fly: Option<i64>,
    pub ability_scores: AbilityScores, pub saves: BTreeMap<Score, i64>,
    pub skills: BTreeMap<Skill, i64>, pub passive_perception: i64,
    pub pb: i64,
}
impl CompanionStats { pub fn from_def(def: &DatabaseCompanion, c: &Companion, owner: &Character) -> Self }
```
`Character.companions: Companions` with `#[serde(default)]` (old sheets keep loading).
**Ripple (known trap):** `blackletter_scripting/src/lib.rs:100` and `:207` destructure `Character` exhaustively — add `companions: _` to both patterns and `companions: Default::default()` to the rebuild initializer.

### Task 1.4: grant effect
`blackletter_types/src/sheet/feature/mod.rs`: `Effect::Companion { index: String }`.
`blackletter_types/src/build/mod.rs` (or wherever `refresh_racial_trait_grants` lives): `refresh_companion_grants(corpus, &mut character)` — for every granted feature carrying `Effect::Companion`, ensure exactly one `Companion` exists (idempotent, seed `hp_current = hp_max`, `summoned` per `SummonRule`), and prune companions whose granting feature is no longer granted (level-down), mirroring `prune_grant_meters`. Call it after EVERY level-up path: batch executor AND GUI `sheet_view` level-up (same call sites as `refresh_racial_trait_grants`).

### Task 1.5: pack rows (private corpus repo `~/Documents/Coding/blackletter-corpus/corpus/`)
Create `5e-SRD-Companions.json` with `drake-companion` and `steel-defender` rows carrying the stat blocks above (citations `fiz:p16` / `tce:p19`). Patch the existing feature rows' `effects`:
- `drake-companion` → `[{"Companion":"drake-companion"}]`
- `steel-defender` → `[{"Companion":"steel-defender"}]`
- `drake-s-breath` → `[{"Meter":{...1/long rest...}}]` (owner-scoped; existing meter machinery)
- `bond-of-fang-and-scale` → prose stays; the row's level 7 is what `fly_at_level`/`grows_at_level` encode on the companion row.
Verify with `blackletter_cli check --pack ~/.config/blackletter/corpus` → merges clean.

### Task 1.6: expect pin
`blackletter_types/src/build/expect.rs`: `Expect.companions: BTreeMap<String, CompanionExpect>` (`{ac, hp_max, meters}` subset check, `#[serde(default)]` + skipped when empty so the other 158 expects don't churn). Snapshot writer emits it.
Regenerate for the two flagship specs:
```bash
target/debug/blackletter_cli build ~/.config/blackletter/specs/rnd_17_ranger-drakewarden_spec.json --write-expect --pack ~/.config/blackletter/corpus --pack ~/Documents/Campaign/corpus --seed 42
target/debug/blackletter_cli build ~/.config/blackletter/specs/web_battlesmith_spec.json --write-expect ...
```
Expected pins: drakewarden 8 → ac 17, hp_max 45; battlesmith 20 → ac 15, hp_max 112, Repair 3.

### Task 1.7: engine tests
- `drake_companion_stats_scale_with_owner_level` (level 8 vs 20: AC 17→20, HP 45→105).
- `steel_defender_hp_uses_owner_int_and_level` (Int 20, level 20 → 112).
- `companion_grant_refresh_prunes_on_level_down` (level-down removes the companion; level-up restores it, HP re-seeded).
- `companion_hp_survives_round_trip` (serde round trip keeps hp_current; derived stats do not get stored).

### Task 1.8: gates + commits
```bash
cargo fmt && cargo test --workspace --features blackletter_types/serde,blackletter_types/schema,blackletter_types/rhai
cargo clippy --workspace --all-targets --features blackletter_types/serde,blackletter_types/schema,blackletter_types/rhai   # baseline 49 warnings
target/debug/blackletter_cli build ~/.config/blackletter/specs --suite --coverage --pack ~/.config/blackletter/corpus --pack ~/Documents/Campaign/corpus --seed 42
```
Engine commit `feat(sheet): owner-linked companions with derived stat blocks`; corpus commit for the pack rows + regenerated expects. Update skill `references/subclass-test-coverage.md`.

---

## Phase 2 (next) — monster-backed minions
`Companion.stat_block: Own | Monster(index)`; find familiar (beast CR ≤ 1 choice), TCE Beast Master's Companion (wolf/spider/etc. + the p.61 optional features), animate dead (zombie/skeleton, thrall command rules), conjure/summon spells (duration + concentration gates). Reuses `CommandRule` + meters.

## Phase 3 (later) — surfaces
DONE: MCP `companion_status` (36dd498); the sheet's **Companions section** (GUI): one row per companion with derived AC/HP/size/type pills and an on-the-field badge, a drawer with the whole derived block (abilities, saves, skills, immunities, darkvision, the command rule in words, summoning cost, meters with their level gate, and the actions available at the owner's current level), plus the live controls — space summon/dismiss, `+`/`-` current hit points, `m`/`M` horde count (a spell minion's +1 is another casting, so the cap and the slot pool refuse it), `t` spirit type or essence, `g` adopt a new form (only forms this caster may take), `u`/`z` companion-scoped charges. Verified live on the headless display: the chain warlock's imp (AC 13, 10 hp, Tiny fiend → wounded to 5, spirit type cycled to Celestial, form changed to Quasit with a fresh 7 hp pool), the grave cleric's horde (x4, fifth refused with "Animate Dead grants control of up to 4 at a time; this caster already holds 4"), and the drake (Summon Drake 1/long rest, Bite +6 to hit, 1d6+3 piercing). PASS-2 (user testing feedback): charges ride the ROW (`Drake Companion · Summon Drake 1/1 — AC 17`), not just the drawer; `+` reaches the companion stepper (it was missing from `on_level_up`'s section allow-list, so `+` reported "+ does nothing on this tab" while `-` wounded); `T`/`G` cycle the spirit type, essence, and familiar form BACKWARDS (`shift-t`/`shift-g`); and `w` on a companion row opens the MONSTER block the sheet is standing in — which needed Monster rows to be wiki entries at all: `WikiEntry::Monster`, the corpus ingest loop, `find_entry`, and prose (`monster_detail`) that prints the SRD block (kind/alignment, AC with the book's annotation and no "(dex)", hp + dice, speeds in the row's own text, scores with modifiers, saves/skills, immunities, senses with the row's printed passive, languages, CR as a fraction, then special abilities / actions / reactions / legendary actions). 335 SRD monster rows index; `kind:monster` filters them; a formula-backed companion (drake, steel defender, the druid's beasts) has no monster row, so `w` falls back to a kind-agnostic name search a campaign `#monster` note can answer. `Corpus::build_indexes` is now `pub`: appending rows to a loaded corpus without it leaves them invisible to every index-backed lookup (that silently ate a test fixture's companion row). Verified live: the drake row's charge pill 1/1 → 0/1 (`u`) → 1/1 (`z`), `S-t` essence cycle, `-`/`=` 45→43→44 hp, and `w` on the animated zombie landing on the Zombie entry with the full block. PASS-3 (rules surface): `cast_sequence` takes the turn's MINION actions too — `commands` and `summons` by companion index or name — and charges each to the action its DEFINITION ROW says: animate dead's `BonusActionCommand` and a leashed companion are bonus-action demands, a drake summon is an action demand, `OwnInitiative` costs the owner nothing. The bonus-action SPELL rule stays spell-only — a command is not a casting, so fireball + a thrall command is legal and the tool says so in a note. One bonus action commands a whole horde, but two different rows each demanding one is two bonus actions and gets refused. `find_companion` reuses the spell resolution ladder (index, name, one substring, edit-distance candidates). And `owned:yes` now answers for monsters: a monster row is owned when a companion on the sheet stands inside it. The hop needs the corpus (companion definition -> `stat_block: Monster(index)`), and `lens_matches` is feature-free, so the caller carries the answer: `Corpus::owned_monsters(&sheet) -> BTreeSet<String>` feeds a new `SheetLens` beside the character in `SheetContext`, which is what `apply`/`apply_owned` now take. That also un-gated the MCP: `wiki_query` with `--sheet` answers `owned:`/`eligible:` headlessly (live: `owned:yes kind:monster` on the summoner demo returns exactly the Zombie block). REMAINING: dungeon-tracker tokens linked to the owner — the tracker has ONE party marker (`Dungeon::party_position: Option<RoomId>`) and no per-entity token layer to link a companion to, so this item is a design decision (occupancy per room? per-token grid positions? saves + GUI) before it is code.

## Risks / notes
- `Character` field ripple into `blackletter_scripting` (two destructures + one rebuild init).
- Keep the companions pin empty-skipped or all 160 expects churn.
- Essence is a *runtime* summon choice, not a build choice — do not add a spec field for it.
- Infusions stay out of scope (noted, not modeled).
- The drake's summon limit ("1/long rest unless a 1st+ slot") is a meter plus a documented slot-spend override; the engine has no slot-spend-as-resource primitive yet — model the meter now, note the override in `desc`.
