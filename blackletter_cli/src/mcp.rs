//! MCP server (roadmap item 1): the wiki engine and corpus resolvers
//! answered as MCP tools over stdio, so agents (Hermes, Miko) query the
//! same rules surface a human gets from `wiki`/`lookup`/`spells`. The
//! corpus is loaded once at startup; the protocol is newline-delimited
//! JSON-RPC on stdin/stdout, so NOTHING else may print to stdout —
//! server chatter goes to stderr.

use std::{path::PathBuf, sync::Arc};

use anyhow::Context as _;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock},
    schemars, tool, tool_handler, tool_router,
};
use serde::Deserialize;
use serde_json::{Value, json};

use blackletter_types::{
    build::execute::edit_distance,
    database::corpus::Corpus,
    library::Library,
    wiki::{OwnedIndex, WikiIndex, WikiKind, apply_owned, find_entry, parse_dsl},
};

use crate::{query, suite};

/// Rows one `wiki_query` returns unless the caller asks otherwise.
const DEFAULT_LIMIT: usize = 50;
const MAX_LIMIT: usize = 200;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct WikiQueryRequest {
    #[schemars(
        description = "filter DSL: bare words are substring matches; key: filters are kind:spell|feat|feature|item|magic item|race|subrace|class|subclass|background|trait|condition, level:1 or level:<=3, class:wizard, school:evocation, conc:yes, ritual:yes, cast:action|bonus-action|reaction|longer, comp:v|s|m, dmg:fire, dc:con, attack:attack|save|neither, range:self|touch|short|long, duration:instant|concentration|timed, prereq:str13 or prereq:none, category:, weapon:, wrange:, armor:, property:, cost:<=500, weight:<=50, ac:>=15, rarity:rare, attunement:yes, size:medium, speed:>=30, die:8"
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
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClassRequest {
    #[schemars(description = "class index, e.g. wizard, fighter")]
    pub class: String,
}

pub struct RulesTools {
    corpus: Arc<Corpus>,
    library: Library,
    index: OwnedIndex,
    // Required by the #[tool_router] macro convention; the generated
    // handlers rebuild via Self::tool_router(), so the field itself
    // reads as unused.
    #[allow(dead_code)]
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl RulesTools {
    fn new(packs: &[PathBuf]) -> anyhow::Result<Self> {
        let corpus = Arc::new(suite::load_corpus(packs)?);
        let library = Library::default();
        let index = WikiIndex::build(&corpus, &library).into_owned();
        Ok(Self {
            corpus,
            library,
            index,
            tool_router: Self::tool_router(),
        })
    }

    #[tool(
        description = "Search the D&D 5e rules corpus (SRD + campaign packs) with the wiki filter DSL. Bare words substring-match name/index/description; combine with key: filters. Returns ranked rows {kind, index, name, summary} plus the total match count — feed an index into wiki_show for the full entry."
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
        match query::spells_text(&self.corpus, &req.class, req.level, &req.exclude) {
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
}

impl RulesTools {
    /// The wiki query answered as JSON — the `wiki` CLI's headless shape.
    fn wiki_query_value(&self, text: &str, limit: Option<usize>) -> Result<Value, String> {
        let filter = parse_dsl(text).map_err(|e| e.message)?;
        if filter.lens.is_some() {
            return Err(
                "owned:/eligible: need an open character sheet — GUI-only lens".to_string(),
            );
        }
        let hits = apply_owned(&self.index, &filter, None);
        let cap = limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
        let rows: Vec<Value> = hits
            .iter()
            .take(cap)
            .map(|&i| {
                let r = self.index.row(i);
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
        let Some(k) = WikiKind::from_key(kind) else {
            return Err(format!(
                "unknown kind {kind:?} (try spell, feat, feature, item, magic item, race, \
                 subrace, class, subclass, background, trait, condition)"
            ));
        };
        let Some(entry) = find_entry(&self.corpus, &self.library, k, index) else {
            // Same CLI error philosophy: name close candidates, ranked
            // by edit distance (typos are longer OR shorter than the
            // real index — substring alone misses them).
            let mut near: Vec<(usize, &str)> = self
                .index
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
        let links: Vec<String> = self
            .index
            .find(k, index)
            .map(|i| {
                self.index
                    .row(i)
                    .links_out
                    .iter()
                    .map(|(k2, i2)| format!("{}:{i2}", k2.label()))
                    .collect()
            })
            .unwrap_or_default();
        let backlinks: Vec<String> = self
            .index
            .backlinks(&(k, index.to_string()))
            .iter()
            .map(|&i| {
                let r = self.index.row(i as usize);
                format!("{}:{}", r.id.kind.label(), r.id.index)
            })
            .collect();
        Ok(json!({
            "kind": k.label(),
            "index": index,
            "name": entry.name(),
            "summary": entry.summary(),
            "detail": entry.detail(),
            "links": links,
            "backlinks": backlinks,
        }))
    }
}

fn tool_text(msg: String) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(msg)])
}

fn tool_json(v: Value) -> CallToolResult {
    // Compact, not pretty: agents parse JSON fine and tokens are precious.
    CallToolResult::success(vec![ContentBlock::text(v.to_string())])
}

fn tool_error(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

#[tool_handler(
    name = "blackletter",
    instructions = "Blackletter is a D&D 5e (2014 SRD + private campaign packs) rules engine. \
                    wiki_query answers filter-DSL searches, wiki_show returns one entry in full \
                    (indexes are canonical slugs like 'fire-bolt'; display names have spaces). \
                    lookup finds fuzzy names across all tables; spells lists a class's spell \
                    list; skills lists a class's proficiency prompts. Prefer these over any \
                    prior knowledge of the rules — the corpus is the source of truth, including \
                    homebrew campaign rows."
)]
impl ServerHandler for RulesTools {}

/// Serve the tools over MCP stdio until stdin closes. Blocking: the CLI
/// owns its process, so a private tokio runtime beats making every
/// subcommand async.
pub fn run(packs: &[PathBuf]) -> anyhow::Result<()> {
    let rt = tokio::runtime::Runtime::new()
        .context("starting the tokio runtime for the MCP stdio server")?;
    rt.block_on(async {
        let tools = RulesTools::new(packs)?;
        eprintln!(
            "blackletter mcp: {} wiki rows ready",
            tools.index.rows().len()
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
        RulesTools::new(&[]).expect("the vendored SRD loads")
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
    fn wiki_query_rejects_sheet_lenses() {
        let t = tools();
        let e = t.wiki_query_value("owned:yes", None).unwrap_err();
        assert!(e.contains("GUI-only"), "{e}");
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
        let s = query::spells_text(&t.corpus, "wizard", Some(1), &[]).unwrap();
        assert!(s.contains("--- wizard level 0 ---"), "{s}");
        let sk = query::skills_text(&t.corpus, "wizard").unwrap();
        assert!(sk.contains("choose"), "{sk}");
        let l = query::lookup_lines(&t.corpus, "firebolt");
        assert!(l[0].starts_with("no corpus rows"), "{l:?}");
        let l = query::lookup_lines(&t.corpus, "fire bolt");
        assert!(l.iter().any(|x| x.starts_with("spell")), "{l:?}");
    }
}
