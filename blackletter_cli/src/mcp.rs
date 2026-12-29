//! MCP server (roadmap item 1): the wiki engine and corpus resolvers
//! answered as MCP tools over stdio, so agents (Hermes, Miko) query the
//! same rules surface a human gets from `wiki`/`lookup`/`spells`. The
//! corpus is loaded once at startup; the protocol is newline-delimited
//! JSON-RPC on stdin/stdout, so NOTHING else may print to stdout —
//! server chatter goes to stderr.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Context as _;
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{
        CallToolResult, ContentBlock, ErrorData, ListResourcesResult, PaginatedRequestParams,
        ReadResourceRequestParams, ReadResourceResponse, ReadResourceResult, Resource,
        ResourceContents, ServerConfig,
    },
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use blackletter_types::{
    Character, Item,
    build::BuildSpec,
    build::execute::{edit_distance, execute_build, spec_from_sheet},
    campaign::CampaignIndex,
    database::companion::{ActionKind, CommandRule, DatabaseCompanion},
    database::corpus::Corpus,
    database::grants::name_eq,
    database::spell::DatabaseSpell,
    library::Library,
    sheet::diff::diff_characters,
    sheet::{
        background::Background,
        class::{CastingMechanic, ClassType},
        feat::Feat,
        feature::Feature,
        race::Race,
        spells::Spell,
        traits::Trait,
    },
    spell_slots::{CasterProgression, full_caster_slots, pact_magic},
    wiki::facets::{CastingBucket, casting_bucket},
    wiki::{
        OwnedIndex, SheetContext, SheetLens, WikiIndex, WikiKind, apply_owned, find_entry,
        parse_dsl,
    },
};

use crate::{query, suite};

/// Rows one `wiki_query` returns unless the caller asks otherwise.
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WikiQueryRequest {
    #[schemars(
        description = "filter DSL: bare words are substring matches; key: filters are kind:spell|feat|feature|item|magic item|race|subrace|class|subclass|background|trait|condition, level:1 or level:<=3, class:wizard, school:evocation, conc:yes, ritual:yes, cast:action|bonus-action|reaction|longer, comp:v|s|m, dmg:fire, dc:con, attack:attack|save|neither, range:self|touch|short|long, duration:instant|concentration|timed, prereq:str13 or prereq:none, category:, weapon:, wrange:, armor:, property:, cost:<=500, weight:<=50, ac:>=15, rarity:rare, attunement:yes, size:medium, speed:>=30, die:8, cr:1..3 or cr:1/2 or cr:<=1/4, type:undead"
    )]
    pub query: String,
    #[serde(default)]
    #[schemars(description = "max rows to return (default 50, cap 200)")]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WikiShowRequest {
    #[schemars(description = "entry kind, e.g. spell, feat, feature, item, magic item, class...")]
    pub kind: String,
    #[schemars(description = "the canonical index/slug from a wiki_query row, e.g. 'fire-bolt'")]
    pub index: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TermRequest {
    #[schemars(description = "substring to search for in names and indexes")]
    pub term: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SpellsRequest {
    #[schemars(description = "class index, e.g. wizard, cleric, ranger")]
    pub class: String,
    #[serde(default)]
    #[schemars(description = "highest spell level to list (0-9; default 9)")]
    pub level: Option<i64>,
    #[serde(default)]
    #[schemars(description = "drop spells matching these substrings (already-picked dedupe)")]
    pub exclude: Vec<String>,
    #[serde(default)]
    #[schemars(description = "subclass index: fold its expanded table into the list (flagged *)")]
    pub subclass: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClassRequest {
    #[schemars(description = "class index, e.g. wizard, fighter")]
    pub class: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SpellRequest {
    #[schemars(description = "spell name or index, e.g. 'Fire Bolt' or 'fire-bolt'")]
    pub spell: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ConcentrationRequest {
    #[schemars(description = "the spell currently being concentrated on")]
    pub current: String,
    #[schemars(description = "the spell about to be cast")]
    pub new: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CastSequenceRequest {
    #[schemars(description = "the spells cast this turn, in cast order")]
    pub casts: Vec<String>,
    /// Minions the owner commands this turn (companion index or name).
    /// A command is an ACTION like any other, and the books disagree on
    /// which one — the definition row's `command` rule decides.
    #[serde(default)]
    #[schemars(
        description = "minions commanded this turn (companion index or name), e.g. animate-dead-zombie"
    )]
    pub commands: Vec<String>,
    /// Minions brought onto the field this turn: the summon's action
    /// cost comes from the definition row's `summon.action`.
    #[serde(default)]
    #[schemars(
        description = "minions summoned this turn (companion index or name), e.g. drake-companion"
    )]
    pub summons: Vec<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SlotTableRequest {
    #[schemars(description = "class index, e.g. wizard, paladin, warlock")]
    pub class: String,
    #[schemars(description = "class level, 1-20")]
    pub level: i64,
}

// Workshop tools (workshop plan): headless build/branch/diff math.
// Deliberately NOT connected to the live desktop app — agent and app
// meet only through sheet files, and both sides guard writes: this
// server refuses to replace an existing file unless `overwrite` is
// explicit, and the app refuses to save over a file that changed on
// disk under it. Neither can silently clobber the other.

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct BuildRequest {
    #[schemars(description = "the full BuildSpec JSON (schema: `blackletter_cli schema build`)")]
    pub spec: Value,
    #[schemars(
        description = "seed for HP rolls; pass the SAME seed to keep A/B branches comparable"
    )]
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TwoSpecRequest {
    pub spec_a: Value,
    pub spec_b: Value,
    #[serde(default)]
    pub seed: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SheetRequest {
    #[schemars(
        description = "the full character-sheet JSON (schema: `blackletter_cli schema character`)"
    )]
    pub character: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TwoSheetRequest {
    pub sheet_a: Value,
    pub sheet_b: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct SaveSheetRequest {
    #[schemars(description = "destination path for the sheet JSON")]
    pub path: String,
    pub character: Value,
    #[schemars(description = "must be true to replace an EXISTING file (write-conflict guard)")]
    #[serde(default)]
    pub overwrite: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CampaignQueryRequest {
    #[serde(rename = "match", default)]
    #[schemars(
        description = "case-folded substring over note title, aliases, and tags; empty lists every note"
    )]
    pub note_match: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct CampaignShowRequest {
    #[schemars(
        description = "vault-relative note path from a campaign_query row, e.g. 'Endara/Wash.md'"
    )]
    pub path: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LibraryAddRequest {
    #[schemars(
        description = "entry kind: spell | item | feat | race | background | feature | trait"
    )]
    pub kind: String,
    #[schemars(
        description = "the full entry JSON for that kind (schema: `blackletter_cli schema <kind>`); its `name` keys the library"
    )]
    pub data: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LibraryUpdateRequest {
    #[schemars(
        description = "entry kind: spell | item | feat | race | background | feature | trait"
    )]
    pub kind: String,
    #[schemars(description = "the library key to replace (current name of the entry)")]
    pub name: String,
    #[schemars(
        description = "the replacement entry JSON; data.name becomes the new key (rename allowed)"
    )]
    pub data: Value,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct LibraryRemoveRequest {
    #[schemars(
        description = "entry kind: spell | item | feat | race | background | feature | trait"
    )]
    pub kind: String,
    #[schemars(description = "the library key to remove")]
    pub name: String,
}

fn hash_bytes(bytes: &[u8]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// The seven Library maps, addressed by the tool's `kind` string.
#[derive(Debug, Clone, Copy)]
enum LibKind {
    Spell,
    Item,
    Feat,
    Race,
    Background,
    Feature,
    Trait,
}

impl LibKind {
    fn parse(s: &str) -> Option<Self> {
        Some(match s.to_lowercase().as_str() {
            "spell" => Self::Spell,
            "item" => Self::Item,
            "feat" => Self::Feat,
            "race" => Self::Race,
            "background" => Self::Background,
            "feature" => Self::Feature,
            "trait" => Self::Trait,
            _ => return None,
        })
    }
}

fn unknown_kind(kind: &str) -> String {
    format!(
        "unknown kind {kind:?} (spell, item, feat, race, background, feature, trait) —          entry schema for each: `blackletter_cli schema <kind>`"
    )
}

/// Every Library entry type carries a `name` that keys its map.
trait Named: Sized {
    fn entry_name(&self) -> &str;
}
impl Named for Spell {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Item {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Feat {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Race {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Background {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Feature {
    fn entry_name(&self) -> &str {
        &self.name
    }
}
impl Named for Trait {
    fn entry_name(&self) -> &str {
        &self.name
    }
}

fn added(kind: &str, name: &str) -> Value {
    json!({"kind": kind, "name": name, "index": format!("custom:{name}")})
}

fn add_entry<T: Named + serde::de::DeserializeOwned>(
    kind: &str,
    map: &mut BTreeMap<String, T>,
    data: Value,
) -> Result<Value, String> {
    let entry: T =
        serde_json::from_value(data).map_err(|e| format!("{kind:?} JSON failed to parse: {e}"))?;
    let name = entry.entry_name().to_string();
    if map.contains_key(&name) {
        return Err(format!(
            "{kind} {name:?} is already in the library — use library_update to replace it"
        ));
    }
    map.insert(name.clone(), entry);
    Ok(added(kind, &name))
}

fn update_entry<T: Named + serde::de::DeserializeOwned>(
    kind: &str,
    name: &str,
    map: &mut BTreeMap<String, T>,
    data: Value,
) -> Result<Value, String> {
    if !map.contains_key(name) {
        return Err(format!(
            "no {kind} {name:?} in the library — use library_add, or check the exact name"
        ));
    }
    let entry: T =
        serde_json::from_value(data).map_err(|e| format!("{kind:?} JSON failed to parse: {e}"))?;
    map.remove(name);
    let new_name = entry.entry_name().to_string();
    map.insert(new_name.clone(), entry);
    Ok(added(kind, &new_name))
}

fn remove_entry(
    kind: &str,
    name: &str,
    map: &mut BTreeMap<String, impl Sized>,
) -> Result<Value, String> {
    if map.remove(name).is_none() {
        return Err(format!("no {kind} {name:?} in the library"));
    }
    Ok(json!({"removed": name}))
}

fn dispatch_add(k: LibKind, kind: &str, lib: &mut Library, data: Value) -> Result<Value, String> {
    match k {
        LibKind::Spell => add_entry(kind, &mut lib.spells, data),
        LibKind::Item => add_entry(kind, &mut lib.items, data),
        LibKind::Feat => add_entry(kind, &mut lib.feats, data),
        LibKind::Race => add_entry(kind, &mut lib.races, data),
        LibKind::Background => add_entry(kind, &mut lib.backgrounds, data),
        LibKind::Feature => add_entry(kind, &mut lib.features, data),
        LibKind::Trait => add_entry(kind, &mut lib.traits, data),
    }
}

fn dispatch_update(
    k: LibKind,
    kind: &str,
    name: &str,
    lib: &mut Library,
    data: Value,
) -> Result<Value, String> {
    match k {
        LibKind::Spell => update_entry(kind, name, &mut lib.spells, data),
        LibKind::Item => update_entry(kind, name, &mut lib.items, data),
        LibKind::Feat => update_entry(kind, name, &mut lib.feats, data),
        LibKind::Race => update_entry(kind, name, &mut lib.races, data),
        LibKind::Background => update_entry(kind, name, &mut lib.backgrounds, data),
        LibKind::Feature => update_entry(kind, name, &mut lib.features, data),
        LibKind::Trait => update_entry(kind, name, &mut lib.traits, data),
    }
}

fn dispatch_remove(k: LibKind, kind: &str, name: &str, lib: &mut Library) -> Result<Value, String> {
    match k {
        LibKind::Spell => remove_entry(kind, name, &mut lib.spells),
        LibKind::Item => remove_entry(kind, name, &mut lib.items),
        LibKind::Feat => remove_entry(kind, name, &mut lib.feats),
        LibKind::Race => remove_entry(kind, name, &mut lib.races),
        LibKind::Background => remove_entry(kind, name, &mut lib.backgrounds),
        LibKind::Feature => remove_entry(kind, name, &mut lib.features),
        LibKind::Trait => remove_entry(kind, name, &mut lib.traits),
    }
}

pub struct RulesTools {
    corpus: Arc<Corpus>,
    /// The custom-content library, mirrored to `library_path`. Mutexes
    /// because the write tools mutate through `&self` handlers; the
    /// stdio server is sequential, so no real contention.
    library: Mutex<Library>,
    index: Mutex<OwnedIndex>,
    /// `--library`: the library.json to read/write. None = the write
    /// tools refuse and reads see an empty library.
    library_path: Option<PathBuf>,
    /// Hash of the library file as last loaded — the change detector
    /// for read-modify-write (the GUI saves the same file).
    library_hash: Mutex<u64>,
    /// Optional sheet for the state-shaped tools (slot_status, can_cast).
    /// Re-read on every call so GUI autosaves show up immediately.
    sheet_path: Option<PathBuf>,
    /// Campaign-notes layer from `--vault` (E1): read-only Shale bridge,
    /// empty (guard-rails) when the index is missing or foreign-schema.
    campaign: Option<CampaignIndex>,
    /// The VTT event log (`--vtt-log`, plan §Phase 4b-1): unlocks the
    /// `vtt://session/log` resource. Read-only — safe while the VTT
    /// runs (WAL mode); the recap re-reads on every request, so the
    /// ledger an agent sees is current to the last committed row.
    vtt_log: Option<PathBuf>,
    // Required by the #[tool_router] macro convention; the generated
    // handlers rebuild via Self::tool_router(), so the field itself
    // reads as unused.
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl RulesTools {
    fn new(
        packs: &[PathBuf],
        overrides: &[PathBuf],
        sheet: Option<PathBuf>,
        vault: Option<PathBuf>,
        library_path: Option<PathBuf>,
        vtt_log: Option<PathBuf>,
    ) -> anyhow::Result<Self> {
        let corpus = Arc::new(suite::load_corpus(packs, overrides)?);
        let library = match &library_path {
            Some(p) => Library::load(p)?,
            None => Library::default(),
        };
        let campaign = vault.as_deref().map(CampaignIndex::load);
        let index = WikiIndex::build(&corpus, &library, campaign.as_ref()).into_owned();
        if let Some(p) = &sheet {
            // Fail fast at startup on an unreadable sheet; per-call reads
            // then stay honest.
            crate::read_sheet(p)?;
        }
        let me = Self {
            corpus,
            library: Mutex::new(library),
            index: Mutex::new(index),
            library_path,
            library_hash: Mutex::new(0),
            sheet_path: sheet,
            campaign,
            vtt_log,
            tool_router: Self::tool_router(),
        };
        // Seed the change detector with the file's current state.
        let seed = me
            .library_path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .map(|b| hash_bytes(&b))
            .unwrap_or(0);
        *me.library_hash.lock().expect("library hash lock") = seed;
        Ok(me)
    }

    /// Re-read the library file if it changed on disk (the desktop app
    /// saves it on every change), rebuilding the wiki index only when
    /// it did. An unreadable file keeps the last good library — never
    /// a silent reset.
    fn refresh_library(&self) {
        let Some(path) = &self.library_path else {
            return;
        };
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(_) => return, // missing file: keep what we have
        };
        let hash = hash_bytes(&bytes);
        {
            let mut stored = self.library_hash.lock().expect("library hash lock");
            if *stored == hash {
                return;
            }
            *stored = hash;
        }
        let lib: Library = match serde_json::from_slice(&bytes) {
            Ok(l) => l,
            Err(e) => {
                eprintln!(
                    "blackletter mcp: {} unreadable ({e}) — keeping the last good library",
                    path.display()
                );
                return;
            }
        };
        *self.library.lock().expect("library lock") = lib;
        let lib = self.library.lock().expect("library lock");
        let rebuilt = WikiIndex::build(&self.corpus, &lib, self.campaign.as_ref()).into_owned();
        drop(lib);
        *self.index.lock().expect("index lock") = rebuilt;
    }

    fn save_library(&self, lib: &Library) -> Result<(), String> {
        let Some(path) = &self.library_path else {
            return Err(
                "no library configured — start the server with --library <path>".to_string(),
            );
        };
        lib.save(path)
            .map_err(|e| format!("saving {} failed: {e}", path.display()))
    }

    /// The write-tool body: refresh, mutate the right map, save, and
    /// let the next refresh rebuild the index from the saved file.
    fn library_write(
        &self,
        run: impl FnOnce(&mut Library) -> Result<Value, String>,
    ) -> Result<Value, String> {
        if self.library_path.is_none() {
            return Err(
                "no library configured — start the server with --library <path>".to_string(),
            );
        }
        self.refresh_library();
        let out = {
            let mut lib = self.library.lock().expect("library lock");
            run(&mut lib)?
        };
        let lib = self.library.lock().expect("library lock");
        self.save_library(&lib)?;
        drop(lib);
        self.refresh_library();
        Ok(out)
    }

    fn library_add_value(&self, kind: &str, data: Value) -> Result<Value, String> {
        self.library_write(|lib| match LibKind::parse(kind) {
            Some(k) => dispatch_add(k, kind, lib, data),
            None => Err(unknown_kind(kind)),
        })
    }

    fn library_update_value(&self, kind: &str, name: &str, data: Value) -> Result<Value, String> {
        self.library_write(|lib| match LibKind::parse(kind) {
            Some(k) => dispatch_update(k, kind, name, lib, data),
            None => Err(unknown_kind(kind)),
        })
    }

    fn library_remove_value(&self, kind: &str, name: &str) -> Result<Value, String> {
        self.library_write(|lib| match LibKind::parse(kind) {
            Some(k) => dispatch_remove(k, kind, name, lib),
            None => Err(unknown_kind(kind)),
        })
    }

    #[tool(
        description = "Add a custom entry to the persistent library (the second content source beside the SRD corpus; this is how an agent lands scraped homebrew). kind: spell|item|feat|race|background|feature|trait; data: the full entry JSON — the exact schema is `blackletter_cli schema <kind>`. The entry's name keys the library; an existing key is refused (use library_update). Saves the library file and the row shows up in wiki_query/wiki_show as custom immediately. NOTE: the desktop app also saves this file — prefer scraping while it is closed. Requires --library."
    )]
    fn library_add(&self, Parameters(req): Parameters<LibraryAddRequest>) -> CallToolResult {
        match self.library_add_value(&req.kind, req.data) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Replace the library entry keyed by `name` with the entry in `data` (data.name becomes the key — renaming is allowed). Unknown names are refused (use library_add). Same schema notes as library_add. Requires --library."
    )]
    fn library_update(&self, Parameters(req): Parameters<LibraryUpdateRequest>) -> CallToolResult {
        match self.library_update_value(&req.kind, &req.name, req.data) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Remove the library entry keyed by `name` (kind: spell|item|feat|race|background|feature|trait). Requires --library."
    )]
    fn library_remove(&self, Parameters(req): Parameters<LibraryRemoveRequest>) -> CallToolResult {
        match self.library_remove_value(&req.kind, &req.name) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Search the D&D 5e rules corpus (SRD + campaign packs) with the wiki filter DSL. Bare words substring-match name/index/description; combine with key: filters. owned:yes / eligible:yes read the sheet attached with --sheet — including the monsters the sheet's companions stand inside (a thrall row owns the zombie block). Returns ranked rows {kind, index, name, summary} plus the total match count — feed an index into wiki_show for the full entry."
    )]
    fn wiki_query(&self, Parameters(req): Parameters<WikiQueryRequest>) -> CallToolResult {
        match self.wiki_query_value(&req.query, req.limit) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Fetch one corpus entry in full by kind + canonical index (from a wiki_query row): name, summary, detail lines (stats and rules prose), outgoing links, and backlinks (what references this entry)."
    )]
    fn wiki_show(&self, Parameters(req): Parameters<WikiShowRequest>) -> CallToolResult {
        match self.wiki_show_value(&req.kind, &req.index) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Substring search across every corpus table (spells, features, feats, subclasses, classes, races, subraces, backgrounds, equipment). One 'kind index level/owner' line per hit. Use when the exact name is fuzzy."
    )]
    fn lookup(&self, Parameters(req): Parameters<TermRequest>) -> CallToolResult {
        tool_text(query::lookup_lines(&self.corpus, &req.term).join("\n"))
    }

    #[tool(
        description = "List a class's spell list grouped by spell level (cantrips = 0), flagging (con)/(ritual). `exclude` drops spells matching substrings — dedupes the list against spells already picked."
    )]
    fn spells(&self, Parameters(req): Parameters<SpellsRequest>) -> CallToolResult {
        match query::spells_text(
            &self.corpus,
            &req.class,
            req.level,
            &req.exclude,
            req.subclass.as_deref(),
        ) {
            Ok(t) => tool_text(t),
            Err(e) => tool_error(e.to_string()),
        }
    }

    #[tool(
        description = "List a class's proficiency prompts: each prompt's description, how many to choose, and its candidate indexes — plus the fixed proficiencies. Answers 'what skills does a <class> get'."
    )]
    fn skills(&self, Parameters(req): Parameters<ClassRequest>) -> CallToolResult {
        match query::skills_text(&self.corpus, &req.class) {
            Ok(t) => tool_text(t),
            Err(e) => tool_error(e.to_string()),
        }
    }

    #[tool(
        description = "Spell-slot state of the attached character sheet: remaining/total for each spell-slot and pact-slot meter, caster level, and what is currently concentrated on. Requires the server to run with --sheet."
    )]
    fn slot_status(&self) -> CallToolResult {
        match self.slot_status_value() {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Every companion/minion on the attached sheet with its DERIVED numbers recomputed from the corpus: AC, current/max hit points (and how many of them the owner controls, against
                    the rule's cap), speeds (walk/fly/swim/climb), size, creature type (a familiar is a celestial/fey/fiend, not a beast), saves, skills, passive Perception, damage and condition immunities, darkvision, what grants it (class feature or spell), whether it is on the field, its command rule (whose initiative, whether a bonus action is needed), its companion-scoped meters, and the actions it has at the owner's current level (a familiar has none — it can't attack; a monster-backed minion plays its monster block). Requires --sheet."
    )]
    fn companion_status(&self) -> CallToolResult {
        match self.companion_status_value() {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Decide whether the attached sheet can cast a spell RIGHT NOW: known/prepared, slot availability at each castable level, concentration conflict with whatever is active, condition blockers, material cost. Answers with reasons, not vibes. Requires --sheet."
    )]
    fn can_cast(&self, Parameters(req): Parameters<SpellRequest>) -> CallToolResult {
        match self.can_cast_value(&req.spell) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Does casting `new` break concentration on `current`? Pure SRD rule over corpus spell data: only a new spell that itself requires concentration ends the old one."
    )]
    fn concentration_check(
        &self,
        Parameters(req): Parameters<ConcentrationRequest>,
    ) -> CallToolResult {
        match self.concentration_check_value(&req.current, &req.new) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Check a turn for legality (in order): one action / one bonus action / one reaction per turn, the bonus-action-spell cantrip rule, long casting times can't share a turn, and which concentration ends up active. Also takes the turn's minion actions — `commands` (companion index/name) and `summons` — and charges each to the action its definition row says (animate dead's command is a bonus action; a drake summon is an action; a familiar needs no action to keep it leashed). A command is not a casting, so it never trips the bonus-action spell rule. Returns legal + problems + notes."
    )]
    fn cast_sequence(&self, Parameters(req): Parameters<CastSequenceRequest>) -> CallToolResult {
        match self.cast_sequence_value(&req.casts, &req.commands, &req.summons) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Spell slots for a single class at a level (multiclass caster-level math applied): slots by spell level for full/half/third casters, or warlock pact magic (slot count + level, short-rest restore)."
    )]
    fn slot_table(&self, Parameters(req): Parameters<SlotTableRequest>) -> CallToolResult {
        match self.slot_table_value(&req.class, req.level) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "List every HOUSE RULE in force (campaign override files folded over the corpus): target index, field, ruled value, citation. The corpus answers already use ruled values; call this to know WHERE a value diverges from the SRD and which ruling says so."
    )]
    fn house_rules(&self) -> CallToolResult {
        tool_json(self.house_rules_value())
    }

    #[tool(
        description = "Search the campaign-notes layer (the GM's Shale-indexed vault: NPCs, locations, session notes) with a case-folded substring over title/aliases/tags. Returns rows {kind, path, title, aliases} — feed a path into campaign_show. Needs the server started with --vault; without it the tool answers {\"campaign\": \"no vault configured\"}."
    )]
    fn campaign_query(&self, Parameters(req): Parameters<CampaignQueryRequest>) -> CallToolResult {
        match self.campaign_query_value(&req.note_match) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Read one campaign note's markdown body (frontmatter stripped) by its vault-relative path, e.g. 'Endara/Wash.md'. Read-only: blackletter never writes to the vault."
    )]
    fn campaign_show(&self, Parameters(req): Parameters<CampaignShowRequest>) -> CallToolResult {
        match self.campaign_show_value(&req.path) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Validate a BuildSpec WITHOUT building: shape problems plus corpus problems (unknown indexes, missing subclass/ASI/spell picks at each level). Returns {valid, problems}. The spec schema prints with `blackletter_cli schema build`. Headless: never touches the running app."
    )]
    fn validate_build(&self, Parameters(req): Parameters<BuildRequest>) -> CallToolResult {
        match serde_json::from_value::<BuildSpec>(req.spec.clone()) {
            Err(e) => tool_error(format!("spec JSON: {e}")),
            Ok(spec) => {
                let mut problems = spec.validate();
                problems.extend(blackletter_types::build::validate::validate_spec(
                    &self.corpus,
                    &spec,
                ));
                tool_json(json!({"valid": problems.is_empty(), "problems": problems}))
            }
        }
    }

    #[tool(
        description = "Build a character from a BuildSpec and return the FULL sheet JSON, with the spec stored on the sheet so the app's Planner can branch from it later. Seeded HP rolls (same seed = comparable A/B). Headless: writes nothing."
    )]
    fn build_character(&self, Parameters(req): Parameters<BuildRequest>) -> CallToolResult {
        match self.build_character_value(&req.spec, req.seed) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "A/B branch diff: build two BuildSpecs with the SAME seed and return the meaningful changes between the resulting characters (level, class stack, scores, saves, AC, HP, slots, feats, features, spells...). The heavy math is engine-side; the answer is a compact delta table. Headless."
    )]
    fn diff_builds(&self, Parameters(req): Parameters<TwoSpecRequest>) -> CallToolResult {
        let a = match self.build_character_value(&req.spec_a, req.seed) {
            Ok(v) => v,
            Err(e) => return tool_error(format!("spec_a: {e}")),
        };
        let b = match self.build_character_value(&req.spec_b, req.seed) {
            Ok(v) => v,
            Err(e) => return tool_error(format!("spec_b: {e}")),
        };
        match self.diff_sheets_value(&a, &b) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Reconstruct the BuildSpec a character sheet was built from (sheets saved without a stored spec): identity, class stack, scores, picks, progression — re-executing the spec reproduces the sheet's numbers. Returns {spec: <BuildSpec JSON>}, or {spec: null} when reconstruction is impossible. Headless."
    )]
    fn reconstruct_spec(&self, Parameters(req): Parameters<SheetRequest>) -> CallToolResult {
        match serde_json::from_value::<Character>(req.character.clone()) {
            Err(e) => tool_error(format!("sheet JSON: {e}")),
            Ok(c) => {
                let spec = spec_from_sheet(&self.corpus, &c);
                tool_json(json!({"spec": spec}))
            }
        }
    }

    #[tool(
        description = "Diff two character-sheet JSONs directly (no rebuild): meaningful changes only — the same delta table the Planner shows. Headless."
    )]
    fn diff_sheets(&self, Parameters(req): Parameters<TwoSheetRequest>) -> CallToolResult {
        match self.diff_sheets_value(&req.sheet_a, &req.sheet_b) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }

    #[tool(
        description = "Save a character sheet JSON to a path: the JSON is re-validated through the engine type first, then written atomically (temp+rename). WRITE-CONFLICT GUARD: an existing path is REFUSED unless overwrite:true, and the desktop app refuses to save over a file that changed on disk under it — so an agent write and an open app sheet cannot silently clobber each other. Not connected to the live app."
    )]
    fn save_character(&self, Parameters(req): Parameters<SaveSheetRequest>) -> CallToolResult {
        match self.save_character_value(&req.path, &req.character, req.overwrite.unwrap_or(false)) {
            Ok(v) => tool_json(v),
            Err(e) => tool_error(e),
        }
    }
}

impl RulesTools {
    /// The wiki query answered as JSON — the `wiki` CLI's headless shape.
    fn wiki_query_value(&self, text: &str, limit: Option<usize>) -> Result<Value, String> {
        self.refresh_library();
        let filter = parse_dsl(text).map_err(|e| e.message)?;
        // `owned:` / `eligible:` read the attached sheet. The monster
        // hop needs the corpus: a companion row on the sheet points at a
        // monster row, and only the corpus can follow it.
        let sheet_char = if filter.lens.is_some() {
            Some(self.sheet()?)
        } else {
            None
        };
        let ctx = sheet_char.as_ref().map(|c| SheetContext {
            c,
            lens: SheetLens {
                owned_monsters: self.corpus.owned_monsters(c),
            },
        });
        let index = self.index.lock().expect("index lock");
        let hits = apply_owned(&index, &filter, ctx);
        let cap = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let rows: Vec<Value> = hits
            .iter()
            .take(cap)
            .map(|&i| {
                let r = index.row(i);
                json!({
                    "kind": r.id.kind.label(),
                    "index": r.id.index,
                    "name": r.name,
                    "summary": r.summary,
                })
            })
            .collect();
        Ok(json!({"total": hits.len(), "returned": rows.len(), "rows": rows}))
    }

    /// The full entry behind one index, with the link graph around it.
    fn wiki_show_value(&self, kind: &str, index: &str) -> Result<Value, String> {
        self.refresh_library();
        let lib = self.library.lock().expect("library lock");
        let idx = self.index.lock().expect("index lock");
        let Some(k) = WikiKind::from_key(kind) else {
            return Err(format!(
                "unknown kind {kind:?} (try spell, feat, feature, item, magic item, race, \
                 subrace, class, subclass, background, trait, condition)"
            ));
        };
        let Some(entry) = find_entry(&self.corpus, &lib, k, index) else {
            // Same CLI error philosophy: name close candidates, ranked
            // by edit distance (typos are longer OR shorter than the
            // real index — substring alone misses them).
            let mut near: Vec<(usize, &str)> = idx
                .rows()
                .iter()
                .filter(|r| r.id.kind == k)
                .map(|r| {
                    let d = edit_distance(&index.to_lowercase(), &r.id.index.to_lowercase())
                        .min(edit_distance(&index.to_lowercase(), &r.name.to_lowercase()));
                    (d, r.id.index.as_str())
                })
                .collect();
            near.sort();
            near.truncate(5);
            let hint = if near.is_empty() {
                String::new()
            } else {
                let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
                format!("; close candidates: {}", list.join(", "))
            };
            return Err(format!("no {} entry {index:?}{hint}", k.label()));
        };
        let links: Vec<String> = idx
            .find(k, index)
            .map(|i| {
                idx.row(i)
                    .links_out
                    .iter()
                    .map(|(k2, i2)| format!("{}:{i2}", k2.label()))
                    .collect()
            })
            .unwrap_or_default();
        let backlinks: Vec<String> = idx
            .backlinks(&(k, index.to_string()))
            .iter()
            .map(|&i| {
                let r = idx.row(i as usize);
                format!("{}:{}", r.id.kind.label(), r.id.index)
            })
            .collect();
        let house = self.house_rule_notes_json(index);
        Ok(json!({
            "kind": k.label(),
            "index": index,
            "name": entry.name(),
            "summary": entry.summary(),
            "detail": entry.detail(),
            "links": links,
            "backlinks": backlinks,
            "house_rules": house,
        }))
    }

    /// Structured house-rule notes on one index (empty when none).
    fn house_rule_notes_json(&self, index: &str) -> Vec<Value> {
        self.corpus
            .house_rules
            .get(index)
            .map_or_else(Vec::new, |notes| {
                notes
                    .iter()
                    .map(|n| json!({"field": n.field, "value": n.value, "source": n.source}))
                    .collect()
            })
    }

    /// The same notes as prose, for the `notes` arrays of the
    /// decidable-rules tools.
    fn house_rule_notes(&self, index: &str) -> Vec<String> {
        self.corpus
            .house_rules
            .get(index)
            .map_or_else(Vec::new, |notes| {
                notes
                    .iter()
                    .map(|n| {
                        format!(
                            "house rule on {index}: {} = {} [{}]",
                            n.field, n.value, n.source
                        )
                    })
                    .collect()
            })
    }

    fn house_rules_value(&self) -> Value {
        let rules: Vec<Value> = self
            .corpus
            .house_rules
            .iter()
            .map(|(index, notes)| {
                json!({
                    "index": index,
                    "rules": notes.iter().map(|n| json!({
                        "field": n.field, "value": n.value, "source": n.source,
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({"count": rules.len(), "rules": rules})
    }

    /// E1: the campaign layer answers, or the honest no-vault object —
    /// the tool stays listed either way (an absent vault is a config
    /// state, not a caller mistake).
    fn campaign_query_value(&self, needle: &str) -> Result<Value, String> {
        let Some(ci) = self.campaign.as_ref().filter(|ci| !ci.notes().is_empty()) else {
            return Ok(json!({"campaign": "no vault configured"}));
        };
        let needle = needle.trim().to_lowercase();
        let rows: Vec<Value> = ci
            .notes()
            .iter()
            .filter(|n| {
                needle.is_empty()
                    || n.title.to_lowercase().contains(&needle)
                    || n.aliases.iter().any(|a| a.to_lowercase().contains(&needle))
                    || n.tags.iter().any(|t| t.contains(&needle))
            })
            .map(|n| {
                json!({
                    "kind": n.kinds.first().map_or("note", |k| {
                        WikiKind::from_campaign_kind(*k).label()
                    }),
                    "path": n.path,
                    "title": n.title,
                    "aliases": n.aliases,
                })
            })
            .collect();
        Ok(json!({"total": ci.notes().len(), "returned": rows.len(), "rows": rows}))
    }

    fn campaign_show_value(&self, path: &str) -> Result<Value, String> {
        let Some(ci) = self.campaign.as_ref().filter(|ci| !ci.notes().is_empty()) else {
            return Ok(json!({"campaign": "no vault configured"}));
        };
        let Some(note) = ci.note_at(path.trim()) else {
            return Err(format!("no campaign note {path:?} in this vault"));
        };
        let Some(body) = ci.body(note) else {
            return Err(format!("note body unreadable: {}", note.path));
        };
        Ok(json!({"path": note.path, "body": body}))
    }

    /// Resolve a spell from the corpus: exact index, display name
    /// (name_eq-tolerant), unique substring — else an error naming
    /// edit-distance close candidates.
    fn find_spell(&self, want: &str) -> Result<&DatabaseSpell, String> {
        let lower = want.to_lowercase();
        if let Some(s) = self.corpus.spells.iter().find(|s| s.index == lower) {
            return Ok(s);
        }
        if let Some(s) = self.corpus.spells.iter().find(|s| name_eq(&s.name, want)) {
            return Ok(s);
        }
        let subs: Vec<&DatabaseSpell> = self
            .corpus
            .spells
            .iter()
            .filter(|s| s.index.contains(&lower) || s.name.to_lowercase().contains(&lower))
            .collect();
        if subs.len() == 1 {
            return Ok(subs[0]);
        }
        let mut near: Vec<(usize, &str)> = self
            .corpus
            .spells
            .iter()
            .map(|s| (edit_distance(&lower, &s.index), s.index.as_str()))
            .collect();
        near.sort();
        near.truncate(5);
        let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
        Err(format!(
            "no spell {want:?}; close candidates: {}",
            list.join(", ")
        ))
    }

    /// Companion definition by index or display name, same resolution
    /// ladder as `find_spell` (exact index, exact name, one substring,
    /// then edit-distance candidates).
    fn find_companion(&self, want: &str) -> Result<&DatabaseCompanion, String> {
        let lower = want.to_lowercase();
        if let Some(d) = self.corpus.companions.iter().find(|d| d.index == lower) {
            return Ok(d);
        }
        if let Some(d) = self
            .corpus
            .companions
            .iter()
            .find(|d| name_eq(&d.name, want))
        {
            return Ok(d);
        }
        let subs: Vec<&DatabaseCompanion> = self
            .corpus
            .companions
            .iter()
            .filter(|d| d.index.contains(&lower) || d.name.to_lowercase().contains(&lower))
            .collect();
        if subs.len() == 1 {
            return Ok(subs[0]);
        }
        let mut near: Vec<(usize, &str)> = self
            .corpus
            .companions
            .iter()
            .map(|d| (edit_distance(&lower, &d.index), d.index.as_str()))
            .collect();
        near.sort();
        near.truncate(5);
        let list: Vec<&str> = near.into_iter().map(|(_, i)| i).collect();
        Err(format!(
            "no companion {want:?}; close candidates: {}",
            list.join(", ")
        ))
    }

    /// Slots left at one level: the `spell_slot_N` plus `pact_slot_N`
    /// meters (the engine's `spend_spell_slot` prefers pact, mirrors that
    /// availability here).
    fn slot_remaining(c: &Character, level: i64) -> u32 {
        [format!("spell_slot_{level}"), format!("pact_slot_{level}")]
            .iter()
            .filter_map(|n| c.meters.meters.get(n))
            .map(|m| m.slot_number.saturating_sub(m.spent))
            .sum()
    }

    fn slot_total(c: &Character, level: i64) -> u32 {
        [format!("spell_slot_{level}"), format!("pact_slot_{level}")]
            .iter()
            .filter_map(|n| c.meters.meters.get(n))
            .map(|m| m.slot_number)
            .sum()
    }

    /// The attached sheet, re-read per call so GUI autosaves are live.
    fn sheet(&self) -> Result<Character, String> {
        let path = self
            .sheet_path
            .as_ref()
            .ok_or("no character sheet attached — start the server with `mcp --sheet <path>`")?;
        crate::read_sheet(path).map_err(|e| e.to_string())
    }

    fn slot_status_value(&self) -> Result<Value, String> {
        let c = self.sheet()?;
        let mut names: Vec<&String> = c
            .meters
            .meters
            .keys()
            .filter(|n| n.starts_with("spell_slot_") || n.starts_with("pact_slot_"))
            .collect();
        names.sort();
        let slots: Vec<Value> = names
            .iter()
            .map(|n| {
                let m = &c.meters.meters[*n];
                json!({
                    "meter": n,
                    "total": m.slot_number,
                    "spent": m.spent,
                    "remaining": m.slot_number.saturating_sub(m.spent),
                    "restore": if m.restore.short_rest { "short or long rest" } else { "long rest" },
                })
            })
            .collect();
        Ok(json!({
            "name": c.name,
            "caster_level": c.caster_level(),
            "slots": slots,
            "concentrating": c.concentrating.as_ref().map(|k| json!({
                "spell": k.spell_name, "save_dc": k.save_dc,
            })),
        }))
    }

    fn companion_status_value(&self) -> Result<Value, String> {
        let c = self.sheet()?;
        let out: Vec<Value> = c
            .companions
            .companions
            .iter()
            .map(|companion| {
                let def = self.corpus.companion(&companion.index).ok_or(format!(
                    "no companion definition row for {:?}",
                    companion.index
                ))?;
                let stats = blackletter_types::sheet::companion::CompanionStats::compute(
                    &self.corpus,
                    def,
                    companion,
                    &c,
                );
                let actions: Vec<Value> = blackletter_types::sheet::companion::actions_available(
                    &self.corpus,
                    def,
                    companion,
                    &c,
                )
                .iter()
                .map(|a| {
                    json!({
                        "name": a.name,
                        "kind": format!("{:?}", a.kind),
                        "meter": a.meter,
                        "damage": a.damage.iter().map(|d| json!({
                            "dice": d.dice,
                            "type": d.damage_type,
                            "healing": d.healing,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
                let meters: Vec<Value> = companion
                    .meters
                    .meters
                    .values()
                    .map(|m| {
                        json!({
                            "meter": m.name,
                            "total": m.slot_number,
                            "spent": m.spent,
                            "remaining": m.slot_number.saturating_sub(m.spent),
                        })
                    })
                    .collect();
                Ok(json!({
                    "index": companion.index,
                    "name": companion.name,
                    "granted_by": match &companion.spell {
                        Some(s) => format!("spell {s}"),
                        None => format!("{} class feature", def.class.name),
                    },
                    "summoned": companion.summoned,
                    "count": companion.count,
                    "max_count": def.max_count,
                    "command": format!("{:?}", def.command),
                    "summon_rule": def.summon.as_ref().map(|s| json!({
                        "action": format!("{:?}", s.action),
                        "range_ft": s.range_ft,
                        "meter": s.meter,
                        "slot_override": s.slot_override,
                        "recreate_on_long_rest": s.recreate_on_long_rest,
                    })),
                    "ac": stats.ac,
                    "hp_current": stats.hp_current,
                    "hp_max": stats.hp_max,
                    "damage_taken": companion.damage_taken,
                    "speed": stats.speed,
                    "fly": stats.fly,
                    "swim": stats.swim,
                    "climb": stats.climb,
                    "size": stats.size,
                    "creature_type": stats.creature_type,
                    "spirit_type": companion.spirit_type,
                    "primal_bond": stats.primal_bond,
                    "proficiency_bonus": stats.pb,
                    "saves": stats.saves.iter()
                        .map(|(s, v)| format!("{s:?} {v:+}")).collect::<Vec<_>>(),
                    "skills": stats.skills.iter()
                        .map(|(s, v)| format!("{s:?} {v:+}")).collect::<Vec<_>>(),
                    "passive_perception": stats.passive_perception,
                    "darkvision_ft": stats.darkvision_ft,
                    "damage_immunities": stats.damage_immunities.iter()
                        .map(|d| format!("{d:?}")).collect::<Vec<_>>(),
                    "condition_immunities": stats.condition_immunities.iter()
                        .map(|d| format!("{d:?}")).collect::<Vec<_>>(),
                    "meters": meters,
                    "actions": actions,
                    "traits": def.traits.iter()
                        .map(|t| json!({"name": t.name, "desc": t.desc})).collect::<Vec<_>>(),
                }))
            })
            .collect::<Result<_, String>>()?;
        Ok(json!({
            "name": c.name,
            "concentrating_on": c.concentrating.as_ref().map(|k| k.spell_name.clone()),
            "companions": out,
        }))
    }

    fn can_cast_value(&self, want: &str) -> Result<Value, String> {
        let c = self.sheet()?;
        let sp = c
            .spells
            .spells
            .values()
            .find(|s| s.name == want || name_eq(&s.name, want));
        let Some(sp) = sp else {
            let hint = match self.find_spell(want) {
                Ok(cs) => format!(" (the corpus has {}, but it is not on this sheet)", cs.name),
                Err(_) => String::new(),
            };
            return Ok(json!({
                "can": false, "spell": want,
                "reasons": [format!("{want:?} is not on the sheet's spellbook{hint}")],
            }));
        };
        let mut reasons: Vec<String> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        if !c.can_take_actions() {
            reasons.push("a condition blocks your actions — you can't cast".to_string());
        }
        if !sp.prepared
            && matches!(
                c.casting_mechanic(),
                Some(CastingMechanic::Prepared | CastingMechanic::PreparedWithSpellbook)
            )
        {
            reasons.push(format!("{} is not prepared", sp.name));
        }
        let castable: Vec<i64> = if sp.level == 0 {
            vec![0]
        } else {
            (sp.level..=9)
                .filter(|l| Self::slot_remaining(&c, *l) > 0)
                .collect()
        };
        if sp.level > 0 && castable.is_empty() {
            reasons.push(format!("no slots left at level {} or above", sp.level));
        }
        if let Some(cur) = &c.concentrating
            && sp.concentration
        {
            notes.push(format!(
                "casting {} ends concentration on {}",
                sp.name, cur.spell_name
            ));
        }
        if sp.material.is_some() && !c.can_afford_material(sp) {
            reasons.push(format!(
                "cannot afford the material component (purse: {})",
                c.purse.display()
            ));
        }
        // The sheet copy predates later rulings; surface the corpus row's
        // house rules so the caller knows the sheet may be stale.
        if let Ok(cs) = self.find_spell(&sp.name) {
            notes.extend(self.house_rule_notes(&cs.index));
        }
        let slots: Vec<Value> = (1..=9)
            .filter(|l| Self::slot_total(&c, *l) > 0)
            .map(|l| json!({"level": l, "remaining": Self::slot_remaining(&c, l)}))
            .collect();
        Ok(json!({
            "can": reasons.is_empty(),
            "spell": sp.name,
            "level": sp.level,
            "casting_time": sp.cast_time,
            "concentration": sp.concentration,
            "components": sp.components.iter().map(|comp| comp.to_string()).collect::<Vec<_>>(),
            "reasons": reasons,
            "notes": notes,
            "castable_levels": castable,
            "slots": slots,
            "save_dc": c.spell_save_dc(sp),
            "attack_bonus": c.spell_attack_bonus(sp),
        }))
    }

    fn concentration_check_value(&self, current: &str, new: &str) -> Result<Value, String> {
        let cur = self.find_spell(current)?;
        let nw = self.find_spell(new)?;
        let mut notes = self.house_rule_notes(&cur.index);
        notes.extend(self.house_rule_notes(&nw.index));
        Ok(json!({
            "current": {"name": cur.name, "concentration": cur.concentration},
            "new": {"name": nw.name, "concentration": nw.concentration, "casting_time": nw.casting_time},
            "house_rules": notes,
            "breaks": nw.concentration,
            "why": if nw.concentration {
                format!("{} requires concentration — casting it ends concentration on {}", nw.name, cur.name)
            } else {
                format!("{} does not require concentration — concentration on {} continues", nw.name, cur.name)
            },
        }))
    }

    fn cast_sequence_value(
        &self,
        casts: &[String],
        commands: &[String],
        summons: &[String],
    ) -> Result<Value, String> {
        if casts.is_empty() && commands.is_empty() && summons.is_empty() {
            return Err("name at least one cast, command, or summon for the turn".to_string());
        }
        let spells: Vec<&DatabaseSpell> = casts
            .iter()
            .map(|c| self.find_spell(c))
            .collect::<Result<_, _>>()?;
        let bucket: Vec<CastingBucket> = spells
            .iter()
            .map(|s| casting_bucket(&s.casting_time))
            .collect();
        use CastingBucket::*;
        let mut problems: Vec<String> = Vec::new();
        let mut notes: Vec<String> = Vec::new();

        let idx = |b: CastingBucket| -> Vec<usize> {
            bucket
                .iter()
                .enumerate()
                .filter(|(_, x)| **x == b)
                .map(|(i, _)| i)
                .collect()
        };
        let actions = idx(Action);
        let bonus = idx(BonusAction);
        let reactions = idx(Reaction);

        // Minion actions ride the same economy: a command or a summon is
        // an action like any other, and WHICH one is the definition row's
        // rule (`command` / `summon.action`), never a guess.
        let commanded: Vec<&DatabaseCompanion> = commands
            .iter()
            .map(|c| self.find_companion(c))
            .collect::<Result<_, _>>()?;
        let summoned: Vec<&DatabaseCompanion> = summons
            .iter()
            .map(|s| self.find_companion(s))
            .collect::<Result<_, _>>()?;
        let mut bonus_demands: Vec<String> = bonus
            .iter()
            .map(|&i| format!("{} (spell)", spells[i].name))
            .collect();
        let mut action_demands: Vec<String> =
            actions.iter().map(|&i| spells[i].name.clone()).collect();
        for d in &commanded {
            match &d.command {
                CommandRule::BonusActionCommand { range_ft } => bonus_demands.push(format!(
                    "command {} (one bonus action covers any or all of them within {range_ft} ft.)",
                    d.name
                )),
                CommandRule::LeashAfterOwner => {
                    bonus_demands.push(format!("direct {} beyond Dodge", d.name));
                }
                CommandRule::OwnInitiative => notes.push(format!(
                    "{} acts on its own initiative — commanding it costs the owner nothing",
                    d.name
                )),
            }
        }
        for d in &summoned {
            let Some(rule) = &d.summon else {
                notes.push(format!(
                    "{} has no summon action; it is simply in service",
                    d.name
                ));
                continue;
            };
            match rule.action {
                ActionKind::Action => action_demands.push(format!("summon {}", d.name)),
                ActionKind::Bonus => bonus_demands.push(format!("summon {}", d.name)),
                ActionKind::Reaction => {
                    notes.push(format!("summoning {} needs its trigger (reaction)", d.name))
                }
                ActionKind::Special => {
                    notes.push(format!("summoning {} has a special action cost", d.name))
                }
            }
            if let Some(m) = &rule.meter {
                notes.push(format!(
                    "the free summon of {} is gated by the {m} charge",
                    d.name
                ));
            }
        }
        if action_demands.len() >= 2 {
            problems.push(format!(
                "{} action-cost demands this turn — one action per turn (barring Action Surge): {}",
                action_demands.len(),
                action_demands.join("; ")
            ));
        }
        if bonus_demands.len() >= 2 {
            problems.push(format!(
                "{} bonus-action demands this turn — one bonus action per turn: {}",
                bonus_demands.len(),
                bonus_demands.join("; ")
            ));
        }
        if bonus.len() == 1 {
            for (i, s) in spells.iter().enumerate() {
                if i == bonus[0] {
                    continue;
                }
                if !(s.level == 0 && bucket[i] == Action) {
                    problems.push(format!(
                        "bonus-action spell rule: after {} (bonus action), the only other \
                         spell this turn may be a cantrip with a 1-action casting time — {} breaks it",
                        spells[bonus[0]].name, s.name
                    ));
                }
            }
        }
        // Worth saying out loud, because the shape is easy to get wrong:
        // the bonus-action SPELL rule restricts spells after a bonus-action
        // SPELL. A command is not a casting, so commanding a minion next to
        // a leveled spell is legal — the cost is the bonus action, not a
        // spell restriction.
        if !commanded.is_empty() && spells.iter().any(|s| s.level > 0) {
            notes.push(
                "a minion command is not a casting, so it never trips the bonus-action spell rule"
                    .to_string(),
            );
        }
        if reactions.len() >= 2 {
            problems.push(
                "two reaction casts — one reaction until the start of your next turn".to_string(),
            );
        } else if reactions.len() == 1 {
            notes.push(format!(
                "{} needs its trigger and spends your reaction",
                spells[reactions[0]].name
            ));
        }
        if casts.len() > 1 {
            for (i, s) in spells.iter().enumerate() {
                if bucket[i] == Longer {
                    problems.push(format!(
                        "{} has a casting time longer than an action — it cannot share a turn \
                         with another cast (and casting it demands concentration until it's done)",
                        s.name
                    ));
                }
            }
        }
        for s in &spells {
            notes.extend(self.house_rule_notes(&s.index));
        }
        let mut active: Option<&str> = None;
        for s in &spells {
            if s.concentration {
                if let Some(prev) = active {
                    notes.push(format!("casting {} ends concentration on {}", s.name, prev));
                }
                active = Some(s.name.as_str());
            }
        }
        Ok(json!({
            "legal": problems.is_empty(),
            "casts": spells.iter().map(|s| json!({"name": s.name, "casting_time": s.casting_time, "level": s.level})).collect::<Vec<_>>(),
            "commands": commanded.iter().map(|d| json!({"name": d.name, "command_rule": format!("{:?}", d.command)})).collect::<Vec<_>>(),
            "summons": summoned.iter().map(|d| json!({"name": d.name, "summon_action": d.summon.as_ref().map(|s| format!("{:?}", s.action))})).collect::<Vec<_>>(),
            "problems": problems,
            "notes": notes,
            "concentration_after": active,
        }))
    }

    fn slot_table_value(&self, class: &str, level: i64) -> Result<Value, String> {
        if self.corpus.class(class).is_none() {
            return Err(format!("corpus has no class {class:?}"));
        }
        let level = level.clamp(1, 20);
        let ct = ClassType::from(class.to_lowercase());
        use CasterProgression::*;
        let slots_at = |caster_level: i64| -> Value {
            json!(
                full_caster_slots(caster_level)
                    .iter()
                    .map(|(l, n)| json!({"slot_level": l, "count": n}))
                    .collect::<Vec<_>>()
            )
        };
        Ok(match ct.caster_progression() {
            None => json!({"class": class, "level": level, "progression": "none",
                "note": "this class has no spellcasting"}),
            Full => json!({"class": class, "level": level, "progression": "full",
                "caster_level": level, "slots": slots_at(level)}),
            Half => json!({"class": class, "level": level, "progression": "half",
                "caster_level": (level + 1) / 2, "slots": slots_at((level + 1) / 2)}),
            Third => json!({"class": class, "level": level, "progression": "third",
                "caster_level": (level + 2) / 3, "slots": slots_at((level + 2) / 3)}),
            Pact => match pact_magic(level) {
                Some((count, slot_level)) => json!({"class": class, "level": level,
                    "progression": "pact",
                    "pact_magic": {"slots": count, "slot_level": slot_level,
                        "restore": "short rest"},
                    "note": "warlock slots are all one level; Mystic Arcanum (11+) is cast \
                             without a slot"}),
                Option::None => json!({"class": class, "level": level, "progression": "pact",
                    "note": "no pact magic at this level"}),
            },
        })
    }
}

fn tool_text(msg: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(msg)])
}

impl RulesTools {
    fn build_character_value(&self, spec: &Value, seed: Option<u64>) -> Result<Value, String> {
        let spec: BuildSpec =
            serde_json::from_value(spec.clone()).map_err(|e| format!("spec JSON: {e}"))?;
        let mut c = execute_build(&self.corpus, &spec, seed).map_err(|e| format!("{e:#}"))?;
        // The sheet carries its own recipe (workshop plan).
        c.spec = Some(spec);
        serde_json::to_value(&c).map_err(|e| e.to_string())
    }

    fn diff_sheets_value(&self, a: &Value, b: &Value) -> Result<Value, String> {
        let a: Character = serde_json::from_value(a.clone()).map_err(|e| e.to_string())?;
        let b: Character = serde_json::from_value(b.clone()).map_err(|e| e.to_string())?;
        serde_json::to_value(diff_characters(&a, &b)).map_err(|e| e.to_string())
    }

    fn save_character_value(
        &self,
        path: &str,
        character: &Value,
        overwrite: bool,
    ) -> Result<Value, String> {
        // Re-validate through the engine type: a malformed agent write
        // never lands on disk. Character's serde is lenient (defaults
        // everywhere), so also demand the identity fields a real sheet
        // must carry — `{"nope": 1}` must not save as a blank sheet.
        if character.get("name").and_then(Value::as_str).is_none()
            || character.get("classes").is_none()
        {
            return Err(
                "character JSON must carry name and classes (schema:                  `blackletter_cli schema character`)"
                    .into(),
            );
        }
        let c: Character = serde_json::from_value(character.clone()).map_err(|e| e.to_string())?;
        let target = std::path::Path::new(path);
        if target.exists() && !overwrite {
            return Err(format!(
                "{path} already exists — pass overwrite:true to replace it, or save under a new name                  (the desktop app may have this sheet open; it will refuse to clobber this write,                  but two agents overwriting each other is on you)"
            ));
        }
        let json = serde_json::to_string_pretty(&c).map_err(|e| e.to_string())?;
        let tmp = target.with_extension("json.tmp");
        std::fs::write(&tmp, &json).map_err(|e| format!("writing {tmp:?}: {e}"))?;
        std::fs::rename(&tmp, target).map_err(|e| format!("renaming into {path}: {e}"))?;
        Ok(json!({
            "saved": path,
            "name": c.name,
            "level": c.classes.total_level(),
        }))
    }
}

fn tool_json(v: Value) -> CallToolResult {
    // Compact, not pretty: agents parse JSON fine and tokens are precious.
    CallToolResult::success(vec![ContentBlock::text(v.to_string())])
}

fn tool_error(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

/// The plan's recap URI (plan §Phase 4b-1).
const VTT_LOG_URI: &str = "vtt://session/log";

/// The recap resource's logic lives here (value-level, like the
/// tool helpers): the ServerHandler impl stays a thin async wrapper.
impl RulesTools {
    /// The advertised resources (empty without `--vtt-log`, polite
    /// like the vault tools). Value-level so the test needs no live
    /// service (RequestContext requires a real Peer).
    pub(crate) fn vtt_log_resources(&self) -> Vec<Resource> {
        if self.vtt_log.is_some() {
            vec![
                Resource::new(VTT_LOG_URI, "session-log")
                    .with_title("VTT session log")
                    .with_description(
                        "The tactical table's event ledger (plan \u{a7}Phase 4b-1): replayed \
                     from the WAL, starred rows leading. Re-read per request.",
                    )
                    .with_mime_type("text/markdown"),
            ]
        } else {
            Vec::new()
        }
    }

    /// The resource's text body (the recap). Value-level like the
    /// other tool helpers: errors are strings, the handler maps
    /// them to resource-not-found.
    pub(crate) fn vtt_log_recap_value(&self) -> Result<String, String> {
        let path = self
            .vtt_log
            .as_ref()
            .ok_or_else(|| "no --vtt-log configured on this server".to_string())?;
        crate::recap::recap_file(path).map_err(|e| e.to_string())
    }
}

#[tool_handler(
    name = "blackletter",
    instructions = "Blackletter is a D&D 5e (2014 SRD + private campaign packs) rules engine. \
                    wiki_query answers filter-DSL searches, wiki_show returns one entry in full \
                    (indexes are canonical slugs like 'fire-bolt'; display names have spaces). \
                    lookup finds fuzzy names across all tables; spells lists a class's spell \
                    list; skills lists a class's proficiency prompts. The decidable-rules tools: \
                    cast_sequence checks a turn's cast order for legality (spells plus any minion \
                    command or summon), concentration_check \
                    answers whether a cast breaks concentration, slot_table gives a class's slots \
                    at a level, and slot_status/can_cast/companion_status answer about the attached \
                    sheet (server started with --sheet). house_rules lists campaign \
                    house rules (override files folded over the corpus, with citations) — \
                    corpus answers already use the ruled values. campaign_query/campaign_show \
                    reach the GM's campaign-notes vault (Shale index) when the server runs with \
                    --vault: NPCs, locations, session lore, read-only. Prefer these over any \
                    prior knowledge of the rules — the corpus is the source of truth, including \
                    homebrew campaign rows and house rules."
)]
impl ServerHandler for RulesTools {
    /// Override the macro's auto-generated info: tools AND resources
    /// (the macro's builder only knows about sibling handler macros,
    /// and resources have none in rmcp 3).
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            rmcp::model::ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_server_info(rmcp::model::Implementation::new(
            "blackletter",
            env!("CARGO_PKG_VERSION"),
        ))
    }

    fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListResourcesResult, ErrorData>> + Send + '_ {
        let resources = self.vtt_log_resources();
        std::future::ready(Ok(ListResourcesResult::with_all_items(resources)))
    }

    fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ReadResourceResponse, ErrorData>> + Send + '_
    {
        let result = if request.uri == VTT_LOG_URI {
            self.vtt_log_recap_value()
                .map(|text| {
                    ReadResourceResult::new(vec![ResourceContents::text(text, VTT_LOG_URI)])
                })
                .map_err(|e| ErrorData::resource_not_found(e, None))
        } else {
            Err(ErrorData::resource_not_found(
                format!("unknown resource uri {}", request.uri),
                None,
            ))
        };
        std::future::ready(result.map(ReadResourceResponse::from))
    }
}

/// Serve the tools over MCP stdio until stdin closes. Blocking: the CLI
/// owns its process, so a private tokio runtime beats making every
/// subcommand async.
pub fn run(
    packs: &[PathBuf],
    overrides: &[PathBuf],
    sheet: Option<PathBuf>,
    vault: Option<PathBuf>,
    library: Option<PathBuf>,
    vtt_log: Option<PathBuf>,
) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()
        .context("starting the tokio runtime for the MCP stdio server")?;
    rt.block_on(async {
        let tools = RulesTools::new(packs, overrides, sheet, vault, library, vtt_log)?;
        eprintln!(
            "blackletter mcp: {} wiki rows ready",
            tools.index.lock().expect("index lock").rows().len()
        );
        let running = tools
            .serve(rmcp::transport::stdio())
            .await
            .context("MCP server failed its initialize handshake")?;
        running
            .waiting()
            .await
            .map_err(|e| anyhow::anyhow!("MCP server loop ended: {e}"))?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools() -> RulesTools {
        RulesTools::new(&[], &[], None, None, None, None).expect("the vendored SRD loads")
    }

    #[test]
    fn campaign_tools_are_listed_and_polite_without_a_vault() {
        let names: Vec<String> = RulesTools::tool_router()
            .list_all()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect();
        assert!(names.iter().any(|n| n == "campaign_query"), "{names:?}");
        assert!(names.iter().any(|n| n == "campaign_show"), "{names:?}");
        let t = tools();
        assert_eq!(
            t.campaign_query_value("wash").unwrap()["campaign"],
            "no vault configured"
        );
        assert_eq!(
            t.campaign_show_value("Endara/Wash.md").unwrap()["campaign"],
            "no vault configured"
        );
    }

    fn wizard_spec(level: u64) -> Value {
        let mut known: Vec<String> = [
            "magic-missile",
            "shield",
            "detect-magic",
            "burning-hands",
            "charm-person",
            "feather-fall",
        ]
        .map(String::from)
        .to_vec();
        let mut cantrips: Vec<String> = ["fire-bolt", "light", "mage-hand"]
            .map(String::from)
            .to_vec();
        let mut progression = json!({"levels": []});
        if level >= 5 {
            known.extend(
                [
                    "acid-arrow",
                    "alarm",
                    "blur",
                    "find-familiar",
                    "invisibility",
                    "levitate",
                    "expeditious-retreat",
                    "mirror-image",
                    "misty-step",
                    "web",
                ]
                .map(String::from),
            );
            cantrips.push("mending".to_string());
            progression = json!({"levels": [{"level": 4, "asi": {"int": 2}}]});
        }
        json!({
            "name": "Testey",
            "race": "elf",
            "subrace": "high-elf",
            "classes": [{"class": "wizard", "levels": level, "subclass": "evocation"}],
            "background": "acolyte",
            "scores": {"str": 8, "dex": 14, "con": 15, "int": 16, "wis": 12, "cha": 10},
            "choices": {
                "skills": ["arcana", "history"],
                "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
            },
            "spells": {"cantrips": cantrips, "known": known},
            "progression": progression
        })
    }

    #[test]
    fn workshop_build_carries_its_spec_and_diffs_cleanly() {
        let t = tools();
        let a = t.build_character_value(&wizard_spec(1), Some(7)).unwrap();
        assert_eq!(a["name"], "Testey");
        assert!(a["spec"].is_object(), "the sheet carries its recipe");
        let b = t.build_character_value(&wizard_spec(5), Some(7)).unwrap();
        let d = t.diff_sheets_value(&a, &b).unwrap();
        let rows = d.as_array().unwrap();
        assert!(rows.iter().any(|r| r["field"] == "level"), "{d}");
        // Reconstructing a spec-less sheet reproduces the build.
        let mut bare = a.clone();
        bare["spec"] = json!(null);
        let c: Character = serde_json::from_value(bare).unwrap();
        let rec = blackletter_types::build::execute::spec_from_sheet(&t.corpus, &c)
            .expect("reconstructable");
        let a2 = t
            .build_character_value(&serde_json::to_value(&rec).unwrap(), Some(7))
            .unwrap();
        let d2 = t.diff_sheets_value(&a, &a2).unwrap();
        assert!(d2.as_array().unwrap().is_empty(), "rebuild matches: {d2}");
    }

    #[test]
    fn save_character_guards_existing_paths_and_malformed_json() {
        let t = tools();
        let dir = std::env::temp_dir().join(format!("bl_mcp_save_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let built = t.build_character_value(&wizard_spec(1), Some(7)).unwrap();
        let path = dir.join("testey.json");
        let saved = t
            .save_character_value(path.to_str().unwrap(), &built, false)
            .unwrap();
        assert_eq!(saved["name"], "Testey");
        // Conflict guard: existing path refused without overwrite:true.
        let e = t
            .save_character_value(path.to_str().unwrap(), &built, false)
            .unwrap_err();
        assert!(e.contains("already exists"), "{e}");
        t.save_character_value(path.to_str().unwrap(), &built, true)
            .expect("explicit overwrite allowed");
        // Malformed JSON never touches disk.
        let bad = dir.join("bad.json");
        assert!(
            t.save_character_value(bad.to_str().unwrap(), &json!({"nope": 1}), false)
                .is_err()
        );
        assert!(!bad.exists(), "re-validated before written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_vtt_log_resource_lists_reads_and_weights_stars() {
        // Plan §Phase 4b-1: --vtt-log unlocks vtt://session/log;
        // without it the server lists nothing (polite, like the
        // vault tools). The read goes through the recap (WAL replay
        // -> ledger text, starred rows leading). Value-level helpers
        // carry the logic (the repo's convention); the trait
        // handlers are thin wrappers over them.
        let dir = std::env::temp_dir().join(format!("bl_mcp_vttlog_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("table-events.db");
        {
            let conn = blackletter_wal::open(&path).unwrap();
            let tok = blackletter_protocol::ids::TokenId::new_v4();
            let dmg = blackletter_wal::append(
                &conn,
                &blackletter_protocol::commands::ClientCommand {
                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: blackletter_protocol::commands::CommandPayload::ApplySheetDelta {
                        token: tok,
                        delta: blackletter_protocol::deltas::SheetDelta::AdjustHp {
                            amount: -7,
                            temp: 0,
                        },
                    },
                },
            )
            .unwrap();
            blackletter_wal::append(
                &conn,
                &blackletter_protocol::commands::ClientCommand {
                    op_id: blackletter_protocol::ids::OpId::new_v4(),
                    expected_build_revision: None,
                    expected_combat_revision: None,
                    tx_id: None,
                    payload: blackletter_protocol::commands::CommandPayload::StarEntry { seq: dmg },
                },
            )
            .unwrap();
        }
        let t = RulesTools::new(&[], &[], None, None, None, Some(path.clone()))
            .expect("server with --vtt-log");

        // get_info advertises BOTH capabilities (the macro's builder
        // only knows tools; the override adds resources).
        let info = t.get_info();
        assert!(
            info.capabilities.resources.is_some(),
            "resources advertised"
        );
        assert!(info.capabilities.tools.is_some(), "tools still advertised");

        // The advertised list names the plan's URI.
        let listed = t.vtt_log_resources();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].uri, VTT_LOG_URI);

        // The read: recap text with the ledger line and the star.
        let text = t.vtt_log_recap_value().unwrap();
        assert!(
            text.contains("damage -7"),
            "the ledger line renders: {text}"
        );
        assert!(text.contains('\u{2605}'), "the bookmark leads: {text}");

        // Without --vtt-log: nothing advertised, the read refuses.
        let bare = RulesTools::new(&[], &[], None, None, None, None).unwrap();
        assert!(
            bare.vtt_log_resources().is_empty(),
            "no --vtt-log, no resources"
        );
        let err = bare.vtt_log_recap_value().unwrap_err();
        assert!(err.contains("--vtt-log"), "{err}");

        // A log path that vanished since startup: a clean error, not
        // a panic (the recap's own guard).
        std::fs::remove_dir_all(&dir).ok();
        let err = t.vtt_log_recap_value().unwrap_err();
        assert!(err.contains("no event log"), "{err}");
    }

    #[test]
    fn campaign_query_and_show_answer_from_a_fixture_vault() {
        let dir = std::env::temp_dir().join(format!("bl_mcp_vault_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        blackletter_types::campaign::fixture::create_fixture_vault(&dir).expect("fixture vault");
        let t = RulesTools::new(&[], &[], None, Some(dir.clone()), None, None)
            .expect("server with --vault");
        let v = t.campaign_query_value("wash").unwrap();
        let rows = v["rows"].as_array().unwrap();
        assert!(
            rows.iter()
                .any(|r| r["path"] == "Endara/Wash.md" && r["kind"] == "character"),
            "{v}"
        );
        let d = t.campaign_show_value("Endara/Wash.md").unwrap();
        assert_eq!(d["path"], "Endara/Wash.md");
        assert!(d["body"].as_str().unwrap().contains("Wash Ranger"), "{d}");
        let e = t.campaign_show_value("Endara/nope.md").unwrap_err();
        assert!(e.contains("nope.md"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A house-rules file in the per-test temp dir.
    fn override_file(tag: &str, json: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bl_mcp_overrides_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("house-rules.json");
        std::fs::write(&path, json).unwrap();
        path
    }

    #[test]
    fn wiki_query_answers_ranked_rows() {
        let t = tools();
        let v = t
            .wiki_query_value("kind:spell class:wizard level:1", None)
            .unwrap();
        assert!(v["total"].as_u64().unwrap() >= 5);
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), v["returned"].as_u64().unwrap() as usize);
        assert!(rows.iter().all(|r| r["kind"] == "spell"));
    }

    #[test]
    fn wiki_query_needs_an_attached_sheet_for_its_lenses() {
        // The lens is no longer GUI-only: with `--sheet` attached,
        // `owned:yes` answers headlessly. With no sheet, it says which
        // flag to pass rather than guessing.
        let t = tools();
        let e = t.wiki_query_value("owned:yes", None).unwrap_err();
        assert!(e.contains("--sheet"), "{e}");
    }

    #[test]
    fn wiki_query_names_valid_keys_on_a_bad_filter() {
        let t = tools();
        let e = t.wiki_query_value("colour:red", None).unwrap_err();
        assert!(e.contains("kind:"), "{e}");
    }

    #[test]
    fn wiki_show_returns_detail_and_names_close_candidates() {
        let t = tools();
        let v = t.wiki_query_value("fire bolt", None).unwrap();
        let idx = v["rows"][0]["index"].as_str().unwrap().to_string();
        let d = t.wiki_show_value("spell", &idx).unwrap();
        assert_eq!(d["kind"], "spell");
        assert!(!d["detail"].as_array().unwrap().is_empty());
        let e = t.wiki_show_value("spell", "fireballl").unwrap_err();
        assert!(e.contains("close candidates"), "{e}");
    }

    #[test]
    fn spells_skills_and_lookup_answer_text() {
        let t = tools();
        let s = query::spells_text(&t.corpus, "wizard", Some(1), &[], None).unwrap();
        assert!(s.contains("--- wizard level 0 ---"), "{s}");
        let sk = query::skills_text(&t.corpus, "wizard").unwrap();
        assert!(sk.contains("choose"), "{sk}");
        let l = query::lookup_lines(&t.corpus, "firebolt");
        assert!(l[0].starts_with("no corpus rows"), "{l:?}");
        let l = query::lookup_lines(&t.corpus, "fire bolt");
        assert!(l.iter().any(|x| x.starts_with("spell")), "{l:?}");
    }

    #[test]
    fn cast_sequence_enforces_the_action_economy() {
        let t = tools();
        // Bonus-action spell + leveled spell: the classic illegal pair.
        let v = t
            .cast_sequence_value(&["healing word".into(), "fireball".into()], &[], &[])
            .unwrap();
        assert_eq!(v["legal"], false, "{v}");
        // Bonus-action spell + cantrip: legal.
        let v = t
            .cast_sequence_value(&["healing word".into(), "fire bolt".into()], &[], &[])
            .unwrap();
        assert_eq!(v["legal"], true, "{v}");
        // Reaction + action: legal, with the trigger note.
        let v = t
            .cast_sequence_value(&["shield".into(), "fireball".into()], &[], &[])
            .unwrap();
        assert_eq!(v["legal"], true, "{v}");
        assert!(
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().contains("reaction")),
            "{v}"
        );
        // Two reactions, two actions, and a long cast sharing the turn:
        // all illegal.
        for pair in [
            ["feather fall".to_string(), "shield".to_string()],
            ["fireball".to_string(), "fireball".to_string()],
            ["identify".to_string(), "fire bolt".to_string()],
        ] {
            let v = t.cast_sequence_value(&pair, &[], &[]).unwrap();
            assert_eq!(v["legal"], false, "{pair:?} -> {v}");
        }
    }

    #[test]
    fn cast_sequence_tracks_the_concentration_chain() {
        let t = tools();
        let v = t
            .cast_sequence_value(&["hypnotic pattern".into(), "web".into()], &[], &[])
            .unwrap();
        assert_eq!(v["concentration_after"], "Web");
        assert!(
            v["notes"].as_array().unwrap().iter().any(|n| n
                .as_str()
                .unwrap()
                .contains("ends concentration on Hypnotic Pattern")),
            "{v}"
        );
        // A non-concentration cast never ends the chain.
        let v = t
            .cast_sequence_value(&["hypnotic pattern".into(), "shield".into()], &[], &[])
            .unwrap();
        assert_eq!(v["concentration_after"], "Hypnotic Pattern");
    }

    /// Minion rows for the turn-legality tests: three command economies in
    /// one corpus — a thrall whose command is a bonus action, a drake
    /// summoned with an action, and a familiar that needs no action to keep
    /// leashed. The pack's real rows carry the same rules; these are the
    /// minimal shape so the test doesn't depend on a pack.
    fn with_minion_rows(t: &mut RulesTools) {
        let mut corpus = (*t.corpus).clone();
        for row in [
            r#"{"index":"gym-zombie","name":"Gym Zombie","spell":"animate-dead","max_count":4,"command":{"BonusActionCommand":{"range_ft":60}}}"#,
            r#"{"index":"gym-drake","name":"Gym Drake","command":"LeashAfterOwner","summon":{"action":"Action","range_ft":30,"meter":"Summon Drake"}}"#,
            r#"{"index":"gym-im","name":"Gym Imp","command":"OwnInitiative","cannot_attack":true}"#,
        ] {
            corpus.companions.push(serde_json::from_str(row).unwrap());
        }
        // Rows appended after load stay invisible to every index-backed
        // lookup until the maps are rebuilt.
        corpus.build_indexes();
        t.corpus = Arc::new(corpus);
    }

    #[test]
    fn a_minion_command_costs_the_bonus_action() {
        let mut t = tools();
        with_minion_rows(&mut t);
        // Animate dead's command is a bonus action, so it collides with a
        // bonus-action spell.
        let v = t
            .cast_sequence_value(&["healing word".into()], &["gym-zombie".into()], &[])
            .unwrap();
        assert_eq!(v["legal"], false, "{v}");
        assert!(
            v["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p.as_str().unwrap().contains("bonus-action demands")),
            "{v}"
        );
        // One bonus action commands a whole horde, but two DIFFERENT
        // minions each demanding one is two bonus actions.
        let v = t
            .cast_sequence_value(&[], &["gym-zombie".into(), "gym-drake".into()], &[])
            .unwrap();
        assert_eq!(v["legal"], false, "{v}");
    }

    #[test]
    fn a_command_is_not_a_casting() {
        let mut t = tools();
        with_minion_rows(&mut t);
        // The bonus-action SPELL rule restricts spells after a bonus-action
        // SPELL. A command is not a casting, so a leveled spell plus a
        // thrall command is a legal turn.
        let v = t
            .cast_sequence_value(&["fireball".into()], &["gym-zombie".into()], &[])
            .unwrap();
        assert_eq!(v["legal"], true, "{v}");
        assert!(
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().contains("not a casting")),
            "{v}"
        );
    }

    #[test]
    fn summoning_a_minion_costs_the_action_its_row_says() {
        let mut t = tools();
        with_minion_rows(&mut t);
        // The drake's summon is an action, so it competes with an action spell.
        let v = t
            .cast_sequence_value(&["fireball".into()], &[], &["gym-drake".into()])
            .unwrap();
        assert_eq!(v["legal"], false, "{v}");
        // Alone it is legal, and the free summon rides the meter.
        let v = t
            .cast_sequence_value(&[], &[], &["gym-drake".into()])
            .unwrap();
        assert_eq!(v["legal"], true, "{v}");
        assert!(
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().contains("Summon Drake")),
            "{v}"
        );
    }

    #[test]
    fn a_minion_on_its_own_initiative_costs_the_owner_nothing() {
        let mut t = tools();
        with_minion_rows(&mut t);
        let v = t
            .cast_sequence_value(&["fireball".into()], &["gym-im".into()], &[])
            .unwrap();
        assert_eq!(v["legal"], true, "{v}");
        assert!(
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().contains("own initiative")),
            "{v}"
        );
    }

    #[test]
    fn a_minion_name_resolves_fuzzily_and_says_so_when_it_cannot() {
        let mut t = tools();
        with_minion_rows(&mut t);
        // The same resolution ladder as spells: a partial name is enough
        // when only one row contains it.
        let v = t
            .cast_sequence_value(&[], &["gym-zombi".into()], &[])
            .unwrap();
        assert_eq!(v["commands"][0]["name"], "Gym Zombie", "{v}");
        // And a name that matches nothing names the near misses rather
        // than silently picking one.
        let e = t
            .cast_sequence_value(&[], &["gym-golem".into()], &[])
            .unwrap_err();
        assert!(e.contains("gym-zombie") && e.contains("gym-drake"), "{e}");
    }

    #[test]
    fn concentration_check_is_pure_rule_over_corpus_data() {
        let t = tools();
        let v = t
            .concentration_check_value("hypnotic pattern", "counterspell")
            .unwrap();
        assert_eq!(v["breaks"], false, "{v}");
        let v = t
            .concentration_check_value("hypnotic pattern", "web")
            .unwrap();
        assert_eq!(v["breaks"], true, "{v}");
        let e = t
            .concentration_check_value("hypnotic patern", "web")
            .unwrap_err();
        assert!(e.contains("close candidates"), "{e}");
    }

    #[test]
    fn slot_table_covers_every_progression() {
        let t = tools();
        let v = t.slot_table_value("wizard", 5).unwrap();
        assert_eq!(v["progression"], "full");
        assert_eq!(v["slots"][0]["count"], 4);
        assert_eq!(v["slots"][2]["slot_level"], 3);
        let v = t.slot_table_value("paladin", 5).unwrap();
        assert_eq!(v["caster_level"], 3);
        let v = t.slot_table_value("warlock", 3).unwrap();
        assert_eq!(v["pact_magic"]["slots"], 2);
        assert_eq!(v["pact_magic"]["slot_level"], 2);
        let v = t.slot_table_value("barbarian", 3).unwrap();
        assert_eq!(v["progression"], "none");
        assert!(t.slot_table_value("bard", 0).is_ok()); // clamps to 1
        assert!(t.slot_table_value("wizardd", 5).is_err());
    }

    /// A level-5 evoker built through the real executor, written to a
    /// temp sheet for the state-shaped tools.
    fn wizard_sheet(prepare: bool) -> tempfile::NamedTempFile {
        let spec = serde_json::json!({
            "name": "Test Wizard",
            "race": "human",
            "classes": [{"class": "wizard", "levels": 5, "subclass": "evocation"}],
            "background": "acolyte",
            "scores": {"str": 8, "dex": 14, "con": 14, "int": 16, "wis": 12, "cha": 10},
            "choices": {
                "skills": ["arcana", "history"],
                "equipment": ["quarterstaff", "component-pouch", "scholars-pack", "emblem"]
            },
            "progression": {"levels": [{"level": 4, "asi": {"int": 2}}]},
            "spells": {
                "cantrips": ["fire-bolt", "light", "mage-hand", "acid splash"],
                "known": [
                    "detect-magic", "mage-armor", "magic-missile", "shield", "sleep",
                    "thunderwave", "hypnotic-pattern", "web", "fireball", "counterspell",
                    "blight", "dimension-door", "cloudkill", "wall-of-force"
                ]
            }
        });
        let spec: blackletter_types::build::BuildSpec = serde_json::from_value(spec).unwrap();
        let corpus = suite::load_corpus(&[], &[]).unwrap();
        let mut c = blackletter_types::build::execute::execute_build(&corpus, &spec, Some(42))
            .expect("the wizard spec builds");
        // A fresh wizard's book is unprepared (faithful SRD semantics —
        // can_cast says so); the caller decides whether to simulate the
        // day's preparation.
        if prepare {
            for sp in c.spells.spells.values_mut() {
                sp.prepared = true;
            }
        }
        let mut f = tempfile::NamedTempFile::new().unwrap();
        std::io::Write::write_all(&mut f, &serde_json::to_vec(&c).unwrap()).unwrap();
        f
    }

    #[test]
    fn can_cast_refuses_an_unprepared_book_and_names_the_rule() {
        let sheet = wizard_sheet(false);
        let t =
            RulesTools::new(&[], &[], Some(sheet.path().to_path_buf()), None, None, None).unwrap();
        let v = t.can_cast_value("fireball").unwrap();
        assert_eq!(v["can"], false, "{v}");
        assert!(
            v["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r.as_str().unwrap().contains("not prepared")),
            "{v}"
        );
    }

    #[test]
    fn can_cast_and_slot_status_answer_about_the_sheet() {
        let sheet = wizard_sheet(true);
        let t =
            RulesTools::new(&[], &[], Some(sheet.path().to_path_buf()), None, None, None).unwrap();
        let v = t.slot_status_value().unwrap();
        assert_eq!(v["caster_level"], 5);
        let l3 = v["slots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["meter"] == "spell_slot_3")
            .unwrap();
        assert_eq!(l3["remaining"], 2, "{v}");
        let v = t.can_cast_value("fireball").unwrap();
        assert_eq!(v["can"], true, "{v}");
        assert_eq!(v["castable_levels"], serde_json::json!([3]));
        let v = t.can_cast_value("Fire Bolt").unwrap();
        assert_eq!(v["can"], true, "{v}");
        assert_eq!(v["castable_levels"], serde_json::json!([0]));
        let v = t.can_cast_value("wish").unwrap();
        assert_eq!(v["can"], false);
        assert!(
            v["reasons"][0]
                .as_str()
                .unwrap()
                .contains("not on the sheet"),
            "{v}"
        );
    }

    #[test]
    fn can_cast_notices_spent_slots_and_active_concentration() {
        let sheet = wizard_sheet(true);
        // Spend both 3rd-level slots and start concentrating on Hypnotic
        // Pattern — the sheet file is the state, exactly as the GUI leaves it.
        let mut doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(sheet.path()).unwrap()).unwrap();
        doc["meters"]["meters"]["spell_slot_3"]["spent"] = serde_json::json!(2);
        doc["concentrating"] = serde_json::json!({"spell_name": "Hypnotic Pattern", "save_dc": 14});
        std::fs::write(sheet.path(), serde_json::to_string(&doc).unwrap()).unwrap();
        let t =
            RulesTools::new(&[], &[], Some(sheet.path().to_path_buf()), None, None, None).unwrap();
        let v = t.can_cast_value("fireball").unwrap();
        assert_eq!(v["can"], false, "{v}");
        assert!(
            v["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r.as_str().unwrap().contains("no slots left")),
            "{v}"
        );
        let v = t.can_cast_value("web").unwrap();
        assert_eq!(v["can"], true, "{v}"); // 2nd-level slot is open
        assert!(
            v["notes"].as_array().unwrap().iter().any(|n| n
                .as_str()
                .unwrap()
                .contains("ends concentration on Hypnotic Pattern")),
            "{v}"
        );
        // Counterspell is 3rd level — spent slots block it — but as a
        // non-concentration cast it carries no concentration note.
        let v = t.can_cast_value("counterspell").unwrap();
        assert_eq!(v["can"], false, "{v}");
        assert!(
            v["reasons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r.as_str().unwrap().contains("no slots left")),
            "{v}"
        );
        assert!(v["notes"].as_array().unwrap().is_empty(), "{v}");
    }

    #[test]
    fn house_rules_tool_and_wiki_show_carry_the_citation() {
        let f = override_file(
            "list",
            r#"[{"kind":"spell","index":"fireball","field":"level","value":4,"source":"GM ruling 2024-06-12"}]"#,
        );
        let t = RulesTools::new(&[], &[f], None, None, None, None).unwrap();
        let v = t.house_rules_value();
        assert_eq!(v["count"], 1);
        assert_eq!(v["rules"][0]["index"], "fireball");
        assert_eq!(v["rules"][0]["rules"][0]["field"], "level");
        assert_eq!(v["rules"][0]["rules"][0]["source"], "GM ruling 2024-06-12");
        let d = t.wiki_show_value("spell", "fireball").unwrap();
        assert_eq!(d["house_rules"][0]["value"], "4");
        // The ruled value is what the entry itself shows.
        assert!(
            d["detail"]
                .as_array()
                .unwrap()
                .iter()
                .any(|l| l.as_str().unwrap().contains("4")),
            "{d}"
        );
    }

    #[test]
    fn cast_sequence_respects_a_ruled_casting_time() {
        // Baseline: fireball (action) + shield (reaction) is a legal
        // turn. Rule fireball's casting time to a bonus action and the
        // bonus-action-spell rule bites: shield is no longer a cantrip.
        let t = tools();
        let base = t
            .cast_sequence_value(&["fireball".into(), "shield".into()], &[], &[])
            .unwrap();
        assert_eq!(base["legal"], true, "{base}");
        let f = override_file(
            "cast",
            r#"[{"kind":"spell","index":"fireball","field":"casting_time","value":"1 bonus action","source":"GM ruling"}]"#,
        );
        let t = RulesTools::new(&[], &[f], None, None, None, None).unwrap();
        let v = t
            .cast_sequence_value(&["fireball".into(), "shield".into()], &[], &[])
            .unwrap();
        assert_eq!(v["legal"], false, "{v}");
        assert!(
            v["problems"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p.as_str().unwrap().contains("bonus-action spell rule")),
            "{v}"
        );
        // The ruling itself is surfaced with its citation.
        assert!(
            v["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().contains("house rule on fireball")),
            "{v}"
        );
    }

    #[test]
    fn concentration_check_follows_a_ruling() {
        let t = tools();
        let base = t.concentration_check_value("bless", "fireball").unwrap();
        assert_eq!(base["breaks"], false);
        let f = override_file(
            "conc",
            r#"[{"kind":"spell","index":"fireball","field":"concentration","value":true,"source":"house rule"}]"#,
        );
        let t = RulesTools::new(&[], &[f], None, None, None, None).unwrap();
        let v = t.concentration_check_value("bless", "fireball").unwrap();
        assert_eq!(v["breaks"], true);
        assert!(
            v["house_rules"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().contains("house rule on fireball")),
            "{v}"
        );
    }

    fn spell_json(name: &str, level: i64) -> Value {
        // Agents build `data` from `blackletter_cli schema spell`; the
        // test starts from the type's Default and overrides, same shape.
        let mut v = serde_json::to_value(blackletter_types::sheet::spells::Spell::default())
            .expect("spell serializes");
        v["name"] = json!(name);
        v["level"] = json!(level);
        v["desc"] = json!("Custom test spell.");
        v
    }

    #[test]
    fn library_write_tools_roundtrip_and_wiki_visibility() {
        let dir = std::env::temp_dir().join(format!("bl_mcp_lib_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("library.json");
        let t = RulesTools::new(&[], &[], None, None, Some(path.clone()), None)
            .expect("server with --library");

        // Add: a minimal custom spell lands and is echoed with its index.
        let v = t
            .library_add_value("spell", spell_json("Fireball of Doom", 4))
            .expect("add ok");
        assert_eq!(v["index"], "custom:Fireball of Doom");
        assert!(path.exists(), "the library file was written");

        // Duplicate add refuses and names library_update.
        let err = t
            .library_add_value("spell", spell_json("Fireball of Doom", 4))
            .expect_err("duplicate refused");
        assert!(err.contains("library_update"), "{err}");

        // The wiki sees it as a custom row immediately.
        let hits = t
            .wiki_query_value(r#"kind:spell "fireball of doom""#, None)
            .expect("query");
        assert_eq!(hits["total"], 1, "{hits}");
        assert_eq!(hits["rows"][0]["index"], "custom:Fireball of Doom");

        // Update: replace with a rename; the old key is gone.
        let v = t
            .library_update_value("spell", "Fireball of Doom", spell_json("Doomfire", 5))
            .expect("update ok");
        assert_eq!(v["index"], "custom:Doomfire");
        let hits = t
            .wiki_query_value(r#"kind:spell "doomfire""#, None)
            .expect("query");
        assert_eq!(hits["total"], 1, "{hits}");
        assert!(
            hits["rows"][0]["summary"]
                .as_str()
                .unwrap()
                .contains("Level 5"),
            "{hits}"
        );

        // Unknown update/remove names refuse.
        assert!(
            t.library_update_value("spell", "Nope", spell_json("Nope", 1))
                .is_err()
        );
        assert!(t.library_remove_value("spell", "Nope").is_err());

        // Remove: gone from wiki and from disk.
        t.library_remove_value("spell", "Doomfire")
            .expect("remove ok");
        let hits = t
            .wiki_query_value(r#"kind:spell "doomfire""#, None)
            .expect("query");
        assert_eq!(hits["total"], 0);
        let on_disk: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(on_disk["spells"].get("Doomfire").is_none());

        // Bad JSON names the parse failure; bad kind names the kinds.
        let err = t
            .library_add_value("spell", json!({"level": 4}))
            .expect_err("missing fields");
        assert!(err.contains("failed to parse"), "{err}");
        let err = t
            .library_add_value("potion", json!({}))
            .expect_err("bad kind");
        assert!(err.contains("unknown kind"), "{err}");

        // External edit (the GUI saving the same file) shows up on the
        // next read — the server re-reads when the file changes.
        let mut lib = blackletter_types::library::Library::default();
        lib.spells.insert(
            "Externally Added".into(),
            blackletter_types::sheet::spells::Spell {
                name: "Externally Added".into(),
                level: 1,
                ..Default::default()
            },
        );
        lib.save(&path).unwrap();
        let hits = t
            .wiki_query_value(r#"kind:spell "externally added""#, None)
            .expect("query");
        assert_eq!(hits["total"], 1, "external save picked up");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn library_write_tools_are_polite_without_a_library() {
        let t =
            RulesTools::new(&[], &[], None, None, None, None).expect("server without --library");
        for r in [
            t.library_add_value("spell", json!({"name": "X"})),
            t.library_update_value("spell", "X", json!({"name": "X"})),
            t.library_remove_value("spell", "X"),
        ] {
            let err = r.expect_err("writes refuse without --library");
            assert!(err.contains("--library"), "{err}");
        }
    }
}
