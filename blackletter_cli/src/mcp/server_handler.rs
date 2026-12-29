//! The `ServerHandler` impl (thin async wrappers over the value-level
//! helpers).

use super::*;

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
