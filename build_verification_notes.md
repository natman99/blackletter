# Blackletter build-verification notes

Findings from feeding online builds (tabletopbuilds.com basic-build series) through
`blackletter_cli build`. Each entry was found by an actual build, not by reading code.
Fixed = landed in the engine (see commits c7b3461..7365dd2); Open = still true.

## Bugs found & fixed

1. **Racial CON bonus double-counted in level-1 HP.** `build_character` computed the
   inline CON mod as `modifier(base) + bonus` instead of `modifier(base + bonus)`.
   Human/hill-dwarf L1 HP was +1 too high. (fixed)
2. **Subclass features only granted at the archetype-pick level.** Subclass `Levels`
   rows carry features at 7/10/15/18 etc.; `grant_subclass_features` was only called
   when the pick happened. Battle Master maneuvers at 7/10/15 and champion's Improved
   Critical at 15 never landed. Fixed in the CLI executor AND the GUI level-up flow
   (`sheet_view/mod.rs`). Pinned by `subclass_features_land_at_their_own_levels`. (fixed)
3. **`FULL_CASTER_TABLE` rows 18–20 were wrong** — 8th/9th-level slots dropped
   (L18 `[..,1,1,1,0]`, L19/L20 missing both). A level-20 wizard had no 8th/9th slots.
   Pinned by `full_caster_high_levels_phb`. (fixed)
4. **Equipment prompts matched zero picks when an option was a `counted_reference`.**
   `options.rs` `flatten()` skipped counted_reference items, so the fighter's
   "(a) a light crossbow and 20 bolts or (b) two handaxes" prompt resolved to nothing. (fixed)
5. **Background `TryFrom` hard-errored on non-skill proficiency refs.** SRD soldier's
   bare `"tools"` ref and pack backgrounds' tool refs (custom sailor) made the whole
   background fail to convert. Now skills are mechanical and the rest land via
   `Proficiencies::add_index`. (fixed)
6. **Feat effects were prose-only.** `DatabaseFeat` had no effects field, so Resilient's
   +1, Alert's +5 initiative, Tough's HP, and Lucky's points did nothing mechanically.
   Added the pack-only `DatabaseFeat.effects` seam (externally-tagged `Effect` JSON);
   `Feat::try_from_database` wraps them in the sheet feature. (fixed)
7. **`Effect::HealthBonusPerLevel` was inert everywhere** — Modifiers explicitly ignored
   it and `HitPoints::fixed` only reads the class-row `health_bonus_per_level`. Tough
   granted zero HP. Now summed in `Modifiers` and applied by the executor as
   `sum × character level` (Tough is retroactive on acquisition). (fixed)
8. **CLI print showed base scores next to effective modifiers** ("DEX 19 (+5)" looked
   broken; racial +1s live in the grant layer). Now prints effective totals. (fixed)
9. **Variant human couldn't pick its +1s.** Race rows only had fixed `ability_bonuses`.
   Added `ability_bonus_options` (race row) + `choices.ability_bonuses` (spec); the
   picks also feed the CON-mod HP math. (fixed)
10. **Vendored SRD rogue Levels rows have a scrambled ASI column** (5e-database data
    bug): cumulative `ability_score_bonuses` went 3→2 at L11, 4→3 at L13, 5→4 at L17,
    6→5 at L20. `plan_level_up` derives the delta by subtracting the previous row, so
    the rogue build panicked `unexpected ASI delta -1`. Fixed the 7 rows in `srd/`
    against the PHB (ASI at 4/8/10/12/16/19); pinned by
    `vendored_srd_class_levels_have_monotonic_asi_columns`. Rogue was the only
    affected class. (fixed)
11. **Level-1 subclass prompts were never offered.** Warlock's Otherworldly Patron
    (and cleric's Domain) prompt at character level 1, but the executor's level loop
    plans from level 2 — the warlock built to 20 with an empty subclass and zero fiend
    features. Added an L1 plan pass per class entry; Fiend features now land at
    6/10/14 (Dark One's Blessing at 1). (fixed)
12. **Equipment prompts double-consumed picks.** Greedy matching assigned one pick to
    every prompt whose candidates contained it — the warlock's `club` matched both
    "(a) light crossbow… or (b) any simple weapon" and the later "any simple weapon"
    prompt, overshooting `choose`. Per-prompt matching now caps at `choose`. (fixed)
13. **Proficiency picks were fed into every prompt, including tools prompts.** The
    monk's artisan's-tools/instrument prompt received `acrobatics` and errored.
    Rewritten as one skills+tools pool routed by candidate membership; specs gained
    `choices.tools` (e.g. `["alchemists-supplies"]`). (fixed)
14. **`validate()` rejected feature-pick entries at non-ASI levels.** The warlock's
    invocation picks at 2/5/7 and sorcerer's at 3/17 errored "needs feat or asi".
    Entries carrying `features` are now legal anywhere; conversely an entry at an ASI
    level that allocates neither `asi` nor `feat` is now a hard error instead of
    silently wasting the ASI. (fixed)
15. **Pack subclass/feature rows with `class.index: "classes/barbarian"` were
    invisible** to the resolver — Path of the Zealot never appeared in the barbarian's
    subclass options. The corpus index keys on the bare class index (`"barbarian"`).
    Pack fix; worth a `check` sweep when authoring rows. (fixed, pack-side)
16. **`skill_from_index` choked on multi-word SRD skill indexes.** The SRD's own
    proficiency index for Animal Handling is `skill-animal-handling`, but
    `Skill::from_str` wants the squashed form — any background carrying it
    hard-errored `unknown skill proficiency`. Now hyphens/underscores are squashed. (fixed)
17. **Level-1 subclass FEATURES were never granted for the first class.**
    `build_character` sets the subclass (warlock patron, cleric domain) but not the
    subclass's L1 Levels-row features — Dark One's Blessing and Warding Flare were
    absent even after fix #11. The executor's L1 pass is now idempotent: it always
    grants L1 subclass features when the class prompts at 1. (fixed)
18. **Hand-authored spell rows must match the typed schema exactly.** A fresh
    thorn-whip cantrip (TCE; absent from this SRD dump) needed: `school` as a struct
    ref (not a string), required `ritual`/`casting_time`/`subclasses`, `components`
    as bare `["V","S","M"]` with the material text in a separate `material` field,
    and NO `damage`/`dc` for attack-roll spells. The merge error names the field and
    line, so iterating is fast. (pack-side)
19. **The artificer article's skill list is wrong** — Perception is not an artificer
    class-skill option (History/Investigation/Medicine/Persuasion/Religion/Sleight of
    Hand only). The proficiency prompt caught it; spec swapped to Religion. (article)
20. **Pack artillerist Levels rows sat at 9/15** for Explosive Cannon / Fortified
    Position; TCE says 10/14. Fixed pack-side. (fixed, pack-side)

### Found by the new `check --pack` lints (2026-11-30)

- **18 TCE/XGE feature rows had `subclass.index: "subclasses/<name>"`** (shadow-magic,
  phantom, path-of-the-zealot, way-of-mercy, college-of-eloquence, circle-of-the-
  shepherd, battle-master, fiend…). The grant resolver keys on the BARE index, so
  those subclass features were silently never granted — the XGE-subclass builds
  "verified" on HP/scores were quietly missing their tradition features
  (Physician's Touch, Hurl Through Hell, …). The new prefix lint surfaced all 18
  in one `check --pack` run; fixed in the corpus repo. Re-verified: grants now land
  (monk L6 Physician's Touch, L11 Flurry of Healing and Harm; warlock L6 Dark One's
  Own Luck, L14 Hurl Through Hell).
- **Suite specs swapped two article-error spells** so the regression suite builds:
  sorcerer absorb-elements → magic-missile, warlock find-familiar → armor-of-agathys
  (both are wizard-list spells the articles misattributed; see findings above).
- **Regression suite is live**: `build specs/ --suite --pack corpus/ --seed 42`
  builds all 13 TTB specs and diffs each against its `<stem>-expect.json`
  (hp_total / effective scores / subclass). 13/13 green; HP matches the article
  checks exactly (224/138/175/122/163/205/151/176/168/143/171/159/163).

### Deferred: Tasha's expanded spell lists

Several "article spell-list errors" are actually the OPTIONAL Tasha's expanded-spell-
list rule (e.g. speak with dead on the Great Old One warlock via invocation-adjacent
expanded lists). Supporting that needs an engine change (subclass-granted spell lists
on Levels/feature rows) plus more scraping. Deferred by decision — the engine's
"not on the X spell list" hard error stays the verification signal meanwhile.

## Quirks (engine conventions, not bugs)

- **Levels rows carry CUMULATIVE `cantrips_known`/`spellcasting_known`**, not deltas;
  wizard spellbook gains are special-cased (6 at L1 via the spellbook, then deltas).
- **Wizard `known` is validated `>=` the table** (extra spells from scrolls/tome are
  legal); every other class must match `==`.
- **SRD grants a generic parent feature alongside the specific one** — "Martial
  Archetype" + "Combat Superiority (4 uses)", "Arcane Tradition feature" + "Portentous".
  Both appear in `level_grants`; that's the SRD row shape, not a double-grant bug.
- **`level_grants[].deltas` serialize as tuples** `["dex", 2]`, not objects.
- **Language parsing needs alias handling** — "elven/dwarvish/orc" map to Elvish/
  Dwarvish/Orcish; unknown names silently become `Language::Other` (still loud at the
  spec layer, which validates against the corpus language list).
- **CON increases from feats apply from the NEXT level up** (plan re-reads
  `ability_modifier_for(Con)` each level-up) — matches PHB sequencing: the L4 feat
  choice doesn't retro-boost L4's own HP.
- **Spec references are name-keyed** (index or display name, dashes≈spaces); errors
  list close candidates. That's the coverage signal for "can blackletter express this?"
- **The engine caught errors in the source articles**: TTB's warlock lists
  *speak with dead* (it comes from the Whispers of the Grave invocation, not the
  warlock list) and TTB's sorcerer lists *demiplane* (warlock/wizard only). The
  "not on the X spell list" hard error is exactly this signal working.
- **SRD 2014 spell names ≠ PHB names**: Melf's acid arrow is `acid-arrow` in this
  corpus, and several names carry curly apostrophes ("Melf’s minute meteors").
  Name-keyed matching surfaces close candidates rather than guessing.

## Pack-data pitfalls (runtime corpus, never committed)

- **This 5e-database 2014 dump is not the full PHB**: no sailor background, no Light
  Domain subclass, and several spells the articles assume are missing or class-listed
  differently (ensnaring strike; faerie fire / counterspell / command / fly /
  mirror-image / blade-ward absent from the bard lists; dominate beast and wall of
  thorns not on the ranger list). Every one surfaced as a loud resolver error; Light
  Domain was added as pack rows (subclass + Levels 1/2/6/8/17 + features).

- Spell rows fail at LOAD (not write) if missing `subclasses: []`; race
  `ability_bonuses` entries need the `bonus` field.
- Several vendored XGE/TCE pack spells shipped with `classes: []` → "not on the
  Wizard spell list" (absorb-elements, synaptic-static, scatter found; ~90 more
  classless rows still in the pack — audit when used).
- Fighting styles are modeled as named feature rows in `choices.features`
  ("Fighting Style: Archery"); the generic parent comes from class Levels rows.

## Open / still true

- ~~**GUI level-up flow does not apply `HealthBonusPerLevel` feats** (Tough) to max
  HP.~~ **FIXED (engine):** `Character::sync_health_bonuses()` reconciles max HP
  against the absorbed modifier sum (`hpl x total character level`), tracking the
  applied amount in `HitPoints::health_bonus_applied` so it is idempotent and
  reverses on revoke. Wired into `apply_level_up`, `revoke_level_grants`, the GUI
  level-up/multiclass closures, manual feature adds, and the CLI executor (which
  now shares the same sync instead of its own post-pass).
- ~~**Background languages are not modeled.**~~ **FIXED (engine):** language
  resolution now collects SLOTS from race `language_options`, the subrace's
  extra-language trait, and background `language_options`; a non-empty spec
  selection must fill every slot exactly, and restricted pools (`options_array`)
  must be satisfiable from the picks. `resource_list` pools accept any known
  language. Corpus side: custom-charlatan (2), custom-guild-artisan (1), and
  custom-shadow-touched (1) rows gained `language_options`; all 13 specs now
  carry the articles' full language lists (cleric prints Common, Infernal,
  Abyssal, Primordial — matches the article).
- **human-variant race row had the wrong language pool.** It copied the SRD
  standard-human restricted list, but the PHB variant human's extra language is
  "of your choice" — the ranger article's Elvish pick failed the pool lint.
  Corpus row switched to `resource_list` (any).
- ~~**AC is not computed from equipment.**~~ **FIXED (engine):** armor rows now
  synthesize an `Effect::ArmorClassBase{base, dex_cap}` Feature on the `Item`
  (shield → `Effect::AcBonus(2)`), starting-equipment armor/shields arrive equipped,
  and `armor_class_total` treats `dex_cap Some(0)` as "Dex modifier does not apply
  at all" (negative Dex no longer lowers heavy-armor AC). Paladin chain mail +
  shield prints AC 18; unequipping the shield drops it to 16 (unit-tested).
- **`multiple` option bundles were silently broken.** `expand_categories` never
  recursed into a `multiple` group's children, so the paladin's "(a) martial weapon
  AND a shield" bundle offered no weapon candidates — the TTB paladin spec's
  longsword was unmatched and the build silently took the *other* alternative.
  Fixed: recursion + `Candidate.bundle` group tags; a bundle counts as ONE
  selection against `choose` (executor, validator, build gate, and GUI wizard all
  use `ChoiceOption::counted_selections`), and sibling picks in the same bundle
  are pulled into the grant. TTB paladin spec now names `longsword` explicitly.
- **No artificer in the SRD corpus** (12 classes only). The TTB artificer link needed a
  full class pack: class row, 20 Levels rows (half-caster slot table = ranger's; ASI at
  4/8/12/16/19), 8 class features, subclass refs to the existing pack rows, and
  artificer-shadowed cantrips. Built ✓.
- **GUI wizard has no language slots (finding 21).** The wizard grants only the
  race row's fixed `languages`; race `language_options` (variant human),
  background `language_options` (acolyte's 2), and the half-elf extra-language
  trait are never prompted there — the CLI executor covers them, the GUI draft
  path doesn't. Needs a language picker wired to `language_slots()`; deferred.
- **Suite expectations now pin `ac_total` + `languages`** (subset check) alongside
  hp/scores/subclass — locks the equipment-AC and language-slot engine work
  against regression. Bite-tested: corrupting the paladin's pins fails the suite.
- **Expanded spell lists are engine data now (finding 22, fixed).** Subclass rows
  carry a structured `spells` field (5e-database shape: prereq class-level +
  spell reference); `Character::grant_subclass_spells` grants them retroactively
  at subclass pick and every level-up, prepared for Prepared casters, in-book for
  spellbook/known casters. An expanded spell that doesn't resolve in the corpus is
  a HARD error everywhere (executor bail, batch validator, `check --pack` lint,
  GUI level-up report) — never a silent skip. The pack's 26 `*-add-spells` prose
  tables were parsed into structured lists (tools/structure_expanded_spells.py);
  14 missing PHB/XGE spells (smites, auras, Hadar, …) added as pack spell rows
  (tools/add_expanded_list_spells.py); Light Domain list transcribed and
  cross-checked. Shadow Magic and Circle of the Shepherd have NO expanded list
  (XGE subclasses grant spells via features) — earlier "missing list" worries
  were unfounded. Suite now pins the devotion/fiend/light expanded lists via
  `spells` subset expectations; bite-tested.
- - `Effect::Custom` is display-only by design — feats like Sharpshooter/Crossbow
  Expert/Great Weapon Master keep their options as prose; attack routines can't use
  them mechanically.

## Verified builds (TTB basic-build series)

fighter ✓ wizard ✓ warlock ✓ sorcerer ✓ rogue ✓ barbarian ✓ monk ✓ ranger ✓ paladin ✓
druid ✓ cleric ✓ bard ✓ artificer ✓ — all 13 links, level-20, level-by-level grants
checked against the articles (subclass features land at their own levels, ASI/feat
cadence matches). Artificer needed a full class pack (see below); HP 163, INT 20.
Warlock Pact Magic verified: 4 slots at 5th level by L20 via `pact_magic()`.

## Advanced flagship + RPGBOT favorites arc (2026-12-01, suite 29/29)

Six TTB flagships (clockwork sorc, twilight cleric, eloquence bard, shepherd druid,
watchers paladin, gloomstalker ranger) + all ten RPGBOT favorite builds verified
end-to-end, including the 6-class gloomstalker stack and 3-class dips interleaved
mid-build via `progression.level_order`.

### Engine bugs found + fixed (blackletter ee94db4, 521749c)
- **Multiclass entry dropped HP/L1 features**: a non-first class entry used to
  hand-grant L1 features and skip `apply_level_up`, silently losing the entry's
  HP and its `level_grants` row. Entries now park at level 0 and walk the normal
  level-up path (521749c).
- **CON-raising starting feats didn't feed L1 HP**: `build_character` computes L1
  HP before feats land; `apply_starting_feats` now adjusts health by the CON-mod
  delta (Custom Lineage + Resilient (Con) builds were 1 HP/level light).
- **Racial ability-bonus CHOICES replaced fixed bonuses**: `build_character` did
  `race.ability_bonuses = picked` when the race row had `ability_bonus_options`,
  so half-elf lost its fixed +2 Cha (variant human hid it — empty fixed list).
  Now `extend` (ee94db4).

### Modeling gaps (open; each is a HARD error or silent prose, never a fake success)
- **Magical Secrets** (eloquence bard) inexpressible: wall-of-force-class picks
  substituted with same-level bard-list spells; suite pins the substitutions.
- **Mystic Arcanum** (warlock 6th-9th spells) not sheet spells; **Pact Boon**,
  **Spell Mastery/Signature Spells**, invocation **retraining** are prose —
  specs grant final-state invocation picks instead of retrain chains.
- **Racial cantrips/traits** (high-elf Sword Burst, satyr Faerie Fire/Magic
  Resistance, warforged Integrated Protection) are prose; they never consume
  class cantrip slots but also never do anything mechanically.
- **Shopping is not modeled**: several articles "take the money, buy scale mail".
  AC pins reflect the engine's starting package, not the article's purchase.
- **Armor-proficiency feats don't affect AC** (Moderately Armored): AC derives
  from equipment items only. **Unarmored Defense** (monk/barbarian) likewise
  unmodeled — pins are 10+Dex (Launch Pad AC 15).
- **Variable-ASI feats proliferate as variant rows** (crusher-str, telekinetic-int,
  skill-expert-str, resilient-*, fey-touched-*): works, but an engine-side
  "choose one score +1" effect parameter would collapse ~8 rows into 4.
- **Bonus-skill routing collides**: variant human's bonus skill and the class
  skill prompt share candidates; giving 3 skill picks to a warlock spec errors
  "choose 2 got 3" because the human pick routes into the class prompt. Specs
  must keep race-bonus skills disjoint from class-skill options.

### Article errors (engine truth wins; specs corrected, articles not)
- Elven Accuracy and Moderately Armored "+1s" are the 2024 versions; 2014 grants
  no ASI (hexblade Cha caps at 19, fathomless Con chain shifts).
- Wrathful Leaps' ability table says "+2 Str" from Satyr; MMoT Satyr is +2 Dex.
- Hexblade article lists 8 invocation pickups at W20; the class table has 7
  (Witch Sight at 18 has no slot).
- 5e-database data bugs hit again: warlock list missing shadow-of-moil /
  synaptic-static / black-tentacles (shadowed with +warlock rows); barbarian
  starting equipment has NO pack option (handaxes-or-simple-weapon); warlock
  row carries TWO simple-weapon prompts (needs two weapon picks); SRD
  black-tentacles wizard-only.

### CLI improvement ideas (all built, engine `23fb8e5`)
- `check --pack` with no paths now defaults to the SYSTEM corpus dir
  (`~/.config/blackletter/corpus`, same ProjectDirs spot as the GUI).
- Spell-pick list errors (validator AND executor) now append the five
  nearest legal same-level class-list spells (edit-distance ranked) —
  verified: "spell Web (level 2) is not on the Warlock spell list;
  nearest level-2 warlock-list options: Shatter, Darkness, Enthrall,
  Misty Step, Suggestion".
- `spells <class> --level N --exclude a,b,c` drops already-picked
  spells from the listing (index or name, case-insensitive).
- On `--expect` mismatch (single build AND suite), the `level_grants`
  ledger now auto-dumps before the error — no separate `ledger` run.
- Corpus row `custom-cloistered-scholar` shadow-fixed (corpus
  `184769c`): History + Arcana, not the criminal copy-paste.

### Verified (this arc)
clockwork ✓ twilight ✓ eloquence ✓ shepherd ✓ watchers ✓ gloomstalker ✓ |
bardadin ✓ i-got-a-rock ✓ tam-bush ✓ launch-pad ✓ totembreaker ✓ dioscuri ✓
hexblade ✓ wrathful-leaps ✓ fathomless ✓ self-insert(scribes) ✓
— 29 specs, 0 failed, seed 42, `blackletter_types` 90 tests green.

## Modeling-gaps fix arc (2026-12-01, suite 29/29)

Every gap from the favorites arc list, fixed engine-first:

1. **Unarmored Defense** (engine `5345aef`) — `DatabaseFeature` gained a
   typed `effects` array; SRD barbarian/monk UD rows grant
   `AbilityAcBonus` Con/Wis; all four grant paths fold row effects onto
   the sheet. AC formula rebuilt: WORN armor (new `Grant::worn_armor`,
   shields stay flat bonuses) wins outright and suppresses UD; while
   unarmored the best formula wins — plain 10, Mage Armor's 13, or
   10 + UD scores — and the ability bonus never stacks onto armor or
   Mage Armor. Pins moved: launchpad 15→20, tambush 15→17,
   ttb_barbarian 12→15, ttb_monk 15→20. Also fixed pre-existing test
   drift: multiclass `level_grants` is 3 since entry-park (521749c).
2. **Shopping** (engine `4426b53`) — `choices.purchases` resolves
   corpus equipment rows and equips armor/shields, so bought scale
   mail + shield drive AC. Gold deliberately NOT charged: a guide's
   list is bought over the leveling journey (hexblade AC 18,
   fathomless AC 17 — the articles' intended values, now pinned).
3. **Mystic Arcanum** (engine `00f388c`) — `spells.mystic_arcanum`,
   validated positionally (pick i must be level 6+i, warlock list,
   count from warlock level 11/13/15/17); each lands as a known spell
   + `mystic_arcanum_<index>` 1/long-rest meter. fathomless + hexblade
   specs carry the articles' picks.
4. **Magical Secrets** — `spells.magical_secrets` is the cross-class
   escape hatch (class-list check bypassed by design); count validated
   (2 at bard 6/10/14, +2 eloquence at 11). adv_eloquence + ttb_bard
   carry the 8 article picks (wall of force, find greater steed,
   heroes' feast, mass suggestion, forcecage, mirage arcana,
   simulacrum, magic jar).
5. **Spell Mastery / Signature Spells** — `spells.spell_mastery` /
   `spells.signature_spells`: validated against the spellbook and
   spell level (1-2 / exactly 3); signature spells get
   `signature_<index>` 1/long-rest meters; both annotate the granted
   feature with a Custom effect. scribes spec carries the article
   picks (silvery barbs + web; fireball + tongues).
6. **Wizard spellbook excess was a real bug** — excess `known` picks
   validated but were silently NOT granted (per-entry slices used the
   minimum). Now granted onto the last wizard entry, so Mastery can
   name copied-in spells.
7. **Invocation retraining** — `LevelChoice.replace_features` renounces
   a named feature before the level's grants; hard error if the name
   isn't a current grant. hexblade: Fiendish Vigor @W2 → Improved Pact
   Weapon @W3, exactly as the article. (Spell retraining needs nothing:
   the spec's known list is final-state.)
8. **Racial traits** — `DatabaseTrait` gained typed `effects`;
   build_character wraps them as the trait's feature. The 7 missing
   satyr/warforged trait rows landed (integrity findings now zero);
   warforged Integrated Protection carries `ArmorClassBase(13)` —
   scribes AC 12→15, pinned.
9. **Racial cantrips** — `choices.race_cantrips`, validated against a
   cantrip trait on the race/subrace row; lands outside the class
   cantrip budget. (No verified spec needed one — hexblade's booming
   blade is a class pick — but high-elf-style builds can now express
   it.)
10. **Pact Boon** — `pact-of-the-talisman` feature row added (SRD has
    blade + chain); fathomless picks it at W3 via
    `progression.levels[].features`.

Corpus additions (e664e31): pact-of-the-talisman, mirage-arcana spell,
soul-cage shadow +Warlock class (5e-database ships it classless), 7
trait rows.

### Deliberately NOT changed
- **Armor-proficiency feats vs AC**: the feat grants the proficiency;
  the AC comes from the armor, which `purchases` now covers. The
  engine has no armor-proficiency gate on wearing (proficiency bits
  exist on `proficiencies` but nothing checks them at equip) — noted,
  not built.
- **Variant-ASI row proliferation** (crusher-str, resilient-*, ...):
  per-row variant rows work; collapsing them needs a spec-side feat
  choice parameter — content-authoring ergonomics, not expressiveness.
- **Bonus-skill routing collision**: spec-authoring rule (keep
  race-bonus skills disjoint from class skill options), already in
  the pack skill.

### Verified (this arc)
suite 29/29 seed 42; `blackletter_types` 161 tests green (2 new UD
tests, 1 purchases test); workspace tests green; pack check: 0
integrity findings.

## Subclass-coverage arc (2026-12-01, suite 63/63)

Wikidot class-page audit vs merged corpus found 35 missing published
subclasses; UA excluded per policy (artificer Archivist exists on
wikidot only as `-ua`, so artificer was already complete) → 34 added,
all from wikidot subclass pages (PHB/SCAG/DMG/VRGR/EGW/Bigby; blanket
approval covered VRGR + Bigby). Corpus commits e5b6e7d + witch-bolt
follow-up: 34 subclass rows, 191 feature rows, 141 level rows, 10
spell rows (9 expanded-list spells + `witch-bolt`, an SRD staple the
vendored dump omitted).

### Engine facts learned (no engine changes this arc)
- **New subclasses need Levels rows.** The subclass option gate is
  `levelup.rs` `levels_for(class, subclass).first() == level` — a
  subclass with no Levels.json rows is never offered, even though
  `corpus.rs` auto-links it into the class row. One row per
  grant-level, features array = that level's feature refs.
- **Expanded-spell convention** (mirrors twilight-domain): a label
  feature row (`<sub>-domain-spells` / `-oath-spells` /
  `-expanded-spell-list`) + an `Add Spells` row at the first subclass
  level; the actual grants come from the structured `spells[]` on the
  subclass row, prerequisite-keyed by `<class>-<level>`.
- Feature index collisions with SRD (`extra-attack`,
  `bonus-proficiency`, …) are resolved by suffixing the subclass
  index; the pack check sweep catches misses.

### Data-source caveats (recorded in tools/add_missing_subclasses.py)
- wikidot's banneret page omits Bonus Proficiencies + Mount; the
  four-elements page omits Elemental Discipline (11) + Empty Body
  (17) and keeps Elemental Attunement on the disciplines subpage.
  Those rows were written from PHB/SCAG text by hand.
- wikidot's PHB/EGW wizard-school pages carry **no expanded spell
  list tables** — school lists stay unmodeled. The engine doesn't
  need them (wizard spellbook picks are independent), so this is a
  known cosmetic gap, not a build blocker.

### Coverage probes
34 `sub_*_spec.json` level-3 one-level-per-subclass builds + expect
pins (hp_total, subclass, scores, languages) now live in the corpus
specs/ — suite grew 29 → 63 and every published non-UA subclass is
build-verified. Expect `scores` pins must include the spec's
`ability_bonuses` (ledger verify adds `mods.score_bonus` on top of
the sheet's base+bonus).


## Web-builds arc (2026-12-05, suite 78/78)

14 `web_*` specs (tabletop-builds Genie/Celestial/PsiWarrior/RuneKnight/
Soulknife/Bladesinger/BattleSmith/Alchemist/Drunken/AstralSelf/Creation/
Stars/Grave/Order clerics-monks-sorcerers) built 1→20, meters pinned.

1. **Meter scaling is data, not code** — `Meter` gained `pb_multiple`
   (Blade Song/Giant's Might = PB×2, Psionic Power = PB×2) and
   `scale_offset` (Healing Light = warlock level + 1); `level_scaled`
   now matches the SUBCLASS index too, not just the class. New
   subclass resources need only pack rows.
2. **Expanded-table eligibility, engine-wide** — the gap: known-pick
   and Mystic Arcanum validation checked the bare CLASS list, so
   Genie's Wish (and any expanded-table spell for any subclass) was
   rejected. Fixed with one `Corpus::class_spell_list_with_expanded`
   helper used by every spell-eligibility check (XGE: expanded spells
   "count as <class> spells for you"). No per-subclass patches.
   Mystic Arcanum picks now also validate in `validate_spec` (all
   spec errors report in one pass, not mid-executor).
3. **CLI ergonomics** (this arc):
   - `prompts <class|race|background>` — dumps every choice prompt a
     spec must answer, with exact candidate indexes (equipment prompts
     were only discoverable by failing builds before).
   - `spells <class> --subclass <sub>` — folds the expanded table into
     the listing, table-only entries flagged `*` (MCP `spells` tool
     gained the same `subclass` arg).
   - `build --write-expect` — snapshot the built sheet into the
     suite's expect format next to the spec (regression-pin
     generation; multiclass same-level stacks omit the levels block).
   - `build --json-summary` — stdout is EXACTLY the snapshot JSON
     (dump/progress to stderr), directly pipeable.
