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
mod library;
mod requests;
mod resources;
mod server_handler;
#[cfg(test)]
mod tests;
mod values_build;
mod values_sheet;
mod values_wiki;
pub(super) use library::*;
pub use requests::*;
use requests::{DEFAULT_LIMIT, MAX_LIMIT};
pub use server_handler::run;
pub(super) use values_build::*;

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
