//! Headless CLI for Blackletter. The ratatui TUI lived here until
//! 2026-11-29 (the GPUI app replaced it; git history keeps the TUI).
//! This CLI is the human/agent harness: type contracts (`schema`),
//! JSON validation (`check`), and end-to-end character builds (`build`).

mod build_cmd;
mod calibrate;
mod check;
mod kinds;
mod ledger;
mod mcp;
mod packtpl;
mod print;
mod query;
mod recap;
mod suite;

use anyhow::Context as _;
use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Blackletter: headless D&D 5e rules-engine CLI")]
struct Cli {
    #[command(subcommand)]
    subcommand: Command,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Print the JSON Schema for a Blackletter type.
    Schema { kind: kinds::Kind },
    /// Print a starter JSON instance of a type.
    Template { kind: kinds::Kind },
    /// Print a starter skeleton for a corpus PACK row (all required
    /// fields pre-filled; these row types have no JSON Schema).
    PackTemplate { kind: packtpl::PackRowKind },
    /// Validate JSON files (or a --pack corpus dir) against typed structs.
    Check {
        paths: Vec<PathBuf>,
        /// Kind to validate against; inferred from content when omitted.
        #[arg(long = "as")]
        kind: Option<kinds::Kind>,
        /// Validate as a corpus content pack (5e-SRD-*.json filenames)
        /// merged over the vendored SRD, with a reference-integrity
        /// sweep. With no paths, checks the SYSTEM corpus dir
        /// (~/.config/blackletter/corpus).
        #[arg(long)]
        pack: bool,
    },
    /// Build an end-to-end character from a BuildSpec JSON.
    Build {
        spec: PathBuf,
        /// Output sheet path (default: <name-slug>.json in the cwd).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Extra corpus pack dirs, merged over the SRD in order.
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
        /// Seed for deterministic HP rolls.
        #[arg(long)]
        seed: Option<u64>,
        /// Expectations JSON (hp_total / scores / subclass / per-level
        /// grants); the build fails on any mismatch.
        #[arg(long)]
        expect: Option<PathBuf>,
        /// Batch mode: SPEC is a directory; build every *.json in it,
        /// verifying a sibling <stem>-expect.json when present.
        #[arg(long, conflicts_with = "out")]
        suite: bool,
        /// With --suite: dump each built sheet.
        #[arg(long)]
        verbose: bool,
        /// After a successful build, write a <stem>-expect.json next
        /// to the SPEC pinning the sheet (hp/ac/scores/languages/
        /// spells/meters/per-level grants) in the suite's expect
        /// format — regression-pin generation. With --suite, rewrites
        /// every spec's expect file in one pass (single corpus load).
        #[arg(long)]
        write_expect: bool,
        /// Print the same snapshot JSON (see --write-expect) to stdout.
        #[arg(long)]
        json_summary: bool,
        /// With --suite: report which corpus subclass indexes no spec
        /// exercises; fail the run if any are uncovered.
        #[arg(long)]
        coverage: bool,
    },
    /// Print the level-by-level grant ledger of a character sheet.
    Ledger {
        sheet: PathBuf,
        /// Expectations JSON to diff against; exits nonzero on mismatch.
        #[arg(long)]
        expect: Option<PathBuf>,
        /// Extra corpus pack dirs, merged over the SRD in order. Companion
        /// pins are DERIVED, so checking them needs the pack that defines
        /// the companion.
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
    },
    /// Compare two character sheets field-by-field.
    Diff { a: PathBuf, b: PathBuf },
    /// Query the wiki index with the GUI's filter grammar (the same DSL
    /// the Wiki tab's bar speaks), or print one campaign note's body.
    Wiki {
        #[command(subcommand)]
        action: WikiAction,
    },
    /// Search every corpus table by name/index substring.
    Lookup {
        term: String,
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
    },
    /// List a class's spell list (optionally up to --level).
    Spells {
        class: String,
        #[arg(long)]
        level: Option<i64>,
        /// Drop these spells from the output (comma-separated or
        /// repeated) — dedupes the list against already-picked spells.
        #[arg(long, value_delimiter = ',')]
        exclude: Vec<String>,
        /// Fold this subclass's expanded table into the list (XGE:
        /// expanded spells count as class spells for you; table-only
        /// entries are flagged `*`).
        #[arg(long)]
        subclass: Option<String>,
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
    },
    /// List the choice prompts a BuildSpec must answer for a class,
    /// race, or background: starting-equipment and proficiency prompts
    /// with their exact candidate indexes, race ability/skill options,
    /// background languages. INDEX matches class/race/background
    /// indexes or names.
    Prompts {
        index: String,
        #[arg(long)]
        pack: Vec<PathBuf>,
        #[arg(long)]
        overrides: Vec<PathBuf>,
    },
    /// List a class's proficiency prompts and their candidates.
    Skills {
        class: String,
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
    },
    /// List and validate house-rules override files: one line per
    /// applied change (target, field, old -> new, citation). Exits
    /// nonzero, naming every unresolvable target, when a file has
    /// problems — this is the validator for hand-edited rule files.
    HouseRules {
        files: Vec<PathBuf>,
        /// Extra corpus pack dirs, merged over the SRD in order.
        #[arg(long)]
        pack: Vec<PathBuf>,
    },
    /// Serve the corpus as an MCP (Model Context Protocol) stdio server
    /// for agents: wiki_query / wiki_show / lookup / spells / skills,
    /// plus library_add/update/remove with --library.
    /// Speaks newline-delimited JSON-RPC on stdin/stdout; the corpus is
    /// loaded once at startup.
    Mcp {
        /// Extra corpus pack dirs, merged over the SRD in order.
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
        /// Shale vault root: enables the campaign_query/campaign_show
        /// tools over the campaign-notes layer (read-only).
        #[arg(long)]
        vault: Option<PathBuf>,
        /// Library JSON (the custom-content library). Enables the
        /// library_add/update/remove write tools; the file is re-read
        /// when it changes on disk, so GUI saves and agent writes stay
        /// visible to each other.
        #[arg(long)]
        library: Option<PathBuf>,
        /// Character sheet to attach for the state-shaped tools
        /// (slot_status / can_cast). Re-read on every call, so GUI
        /// autosaves show up immediately.
        #[arg(long)]
        sheet: Option<PathBuf>,
        /// VTT event log (the campaign folder's table-events.db):
        /// unlocks the vtt://session/log resource (plan §Phase 4b-1).
        /// Read-only — safe while the VTT is running.
        #[arg(long)]
        vtt_log: Option<PathBuf>,
    },
    /// Render a VTT session's event log (table-events.db) as ledger
    /// text, with starred rows leading (plan §Phase 4b-1). Read-only:
    /// safe while the VTT is running.
    Recap {
        /// The event log path (the campaign folder's table-events.db).
        db: PathBuf,
    },
    /// Print a human-readable dump of a character sheet JSON.
    Print {
        sheet: PathBuf,
        /// Corpus pack dirs (for feature/spell lookups in the dump).
        #[arg(long)]
        pack: Vec<PathBuf>,
    },
    /// Monster Workshop surfaces (monster-workshop-plan.md): the
    /// offline balance fit and the headless evaluator.
    Monster {
        #[command(subcommand)]
        action: MonsterAction,
    },
}

#[derive(clap::Subcommand)]
enum MonsterAction {
    /// Fit the balance weights over the SRD monster corpus (two-stage
    /// ridge, offline, deterministic) and print the report card; with
    /// --emit, write the generated `workshop/fitted.rs`.
    Calibrate {
        #[arg(long)]
        emit: Option<PathBuf>,
    },
    /// Evaluate a MonsterSpec JSON (the Workshop editor's document)
    /// and print the BalanceReport the telemetry rail shows. With
    /// --sheet, overlay that character as the party.
    Evaluate {
        spec: PathBuf,
        #[arg(long)]
        sheet: Vec<PathBuf>,
    },
}

#[derive(clap::Subcommand)]
enum WikiAction {
    /// Run a DSL query, e.g. 'kind:spell class:wizard level:<=3 conc:yes'.
    Query {
        /// DSL text.
        query: String,
        /// Emit JSON rows instead of a text table.
        #[arg(long)]
        json: bool,
        #[arg(long)]
        pack: Vec<PathBuf>,
        /// House-rules JSON files, applied over the packs in order.
        #[arg(long)]
        overrides: Vec<PathBuf>,
        /// Shale vault root: merge the campaign-notes layer (read-only,
        /// unscoped) into the index before querying.
        #[arg(long)]
        vault: Option<PathBuf>,
    },
    /// Print a campaign note's body. TARGET is <kind>:<note path>,
    /// e.g. character:Endara/Wash.md (the kind/index of a campaign
    /// row from `wiki query --vault`).
    Show {
        target: String,
        /// Shale vault root holding the note.
        #[arg(long)]
        vault: PathBuf,
    },
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.subcommand {
        Command::Schema { kind } => {
            println!("{}", kinds::schema_json(kind)?);
            Ok(())
        }
        Command::Template { kind } => {
            println!("{}", kinds::template_json(kind)?);
            Ok(())
        }
        Command::PackTemplate { kind } => {
            println!("{}", packtpl::template(kind));
            Ok(())
        }
        Command::Check { paths, kind, pack } => check::run(&paths, kind, pack),
        Command::Build {
            spec,
            out,
            pack,
            overrides,
            seed,
            expect,
            suite,
            verbose,
            write_expect,
            json_summary,
            coverage,
        } => {
            if suite {
                suite::run(
                    &spec,
                    &pack,
                    &overrides,
                    seed,
                    verbose,
                    write_expect,
                    coverage,
                )
            } else {
                build_cmd::run(
                    &spec,
                    &build_cmd::BuildFlags {
                        out: out.as_deref(),
                        packs: &pack,
                        overrides: &overrides,
                        seed,
                        expect: expect.as_deref(),
                        write_expect,
                        json_summary,
                    },
                )
            }
        }
        Command::Ledger {
            sheet,
            expect,
            pack,
            overrides,
        } => {
            let c = read_sheet(&sheet)?;
            ledger::dump(&c);
            if let Some(e) = expect {
                let corpus = suite::load_corpus(&pack, &overrides)?;
                let text = std::fs::read_to_string(&e).with_context(|| format!("reading {e:?}"))?;
                ledger::verify(&corpus, &c, &ledger::parse_expect(&text)?)?;
            }
            Ok(())
        }
        Command::Diff { a, b } => suite::diff(&a, &b),
        Command::Wiki { action } => match action {
            WikiAction::Query {
                query,
                json,
                pack,
                overrides,
                vault,
            } => {
                let corpus = suite::load_corpus(&pack, &overrides)?;
                // Unscoped by design (B3): the CLI shows the whole vault;
                // the GUI is what scopes to the open campaign folder.
                let campaign = vault
                    .as_deref()
                    .map(blackletter_types::campaign::CampaignIndex::load);
                query::wiki(&corpus, &query, json, campaign.as_ref())
            }
            WikiAction::Show { target, vault } => {
                let campaign = blackletter_types::campaign::CampaignIndex::load(&vault);
                query::wiki_show(&campaign, &target)
            }
        },
        Command::Lookup {
            term,
            pack,
            overrides,
        } => {
            let corpus = suite::load_corpus(&pack, &overrides)?;
            query::lookup(&corpus, &term);
            Ok(())
        }
        Command::Spells {
            class,
            level,
            exclude,
            subclass,
            pack,
            overrides,
        } => {
            let corpus = suite::load_corpus(&pack, &overrides)?;
            query::spells(&corpus, &class, level, &exclude, subclass.as_deref())
        }
        Command::Prompts {
            index,
            pack,
            overrides,
        } => {
            let corpus = suite::load_corpus(&pack, &overrides)?;
            query::prompts(&corpus, &index)
        }
        Command::Skills {
            class,
            pack,
            overrides,
        } => {
            let corpus = suite::load_corpus(&pack, &overrides)?;
            query::skills(&corpus, &class)
        }
        Command::HouseRules { files, pack } => {
            let mut corpus = suite::load_corpus(&pack, &[])?;
            let report = suite::apply_overrides(&mut corpus, &files)?;
            for a in &report {
                println!(
                    "{} ({}): {} {} -> {}  [{}]",
                    a.index,
                    a.kind.label(),
                    a.field,
                    a.old,
                    a.new,
                    a.source
                );
            }
            println!("{} house rule(s) applied.", report.len());
            Ok(())
        }
        Command::Mcp {
            pack,
            overrides,
            vault,
            sheet,
            library,
            vtt_log,
        } => mcp::run(&pack, &overrides, sheet, vault, library, vtt_log),
        Command::Recap { db } => {
            let text = recap::recap_file(&db)?;
            println!("{text}");
            Ok(())
        }
        Command::Print { sheet, pack } => {
            let _pack = pack; // reserved: pack-aware names in a future dump refinement
            let c = read_sheet(&sheet)?;
            print::dump(&c);
            Ok(())
        }
        Command::Monster { action } => match action {
            MonsterAction::Calibrate { emit } => {
                let corpus = blackletter_types::database::corpus::Corpus::load_vendored()?;
                let f = calibrate::fit(&corpus)?;
                println!(
                    "fit over {} monster rows: def = {:+.3} + {:+.3}*ln(hp) + {:+.3}*AC, \
                     off = {:+.3} + {:+.3}*ln(dpr) + {:+.3}*atk",
                    corpus.monsters.len(),
                    f.def_const,
                    f.def_hp,
                    f.def_ac,
                    f.off_const,
                    f.off_dpr,
                    f.off_attack
                );
                println!(
                    "tag budgets (CR): adv={:+.2} legres={:+.2} regen={:+.2} burst={:+.2} fly={:+.2} burrow={:+.2} swim={:+.2} rider={:+.2}",
                    f.tags[0],
                    f.tags[1],
                    f.tags[2],
                    f.tags[3],
                    f.tags[4],
                    f.tags[5],
                    f.tags[6],
                    f.tags[7]
                );
                println!("corpus MAE: {:.2} CR", f.mae);
                if let Some(path) = emit {
                    std::fs::write(&path, calibrate::emit_fitted_rs(&f))
                        .with_context(|| format!("writing {}", path.display()))?;
                    println!("emitted {}", path.display());
                }
                Ok(())
            }
            MonsterAction::Evaluate { spec, sheet } => {
                let spec: blackletter_types::workshop::MonsterSpec =
                    serde_json::from_str(&std::fs::read_to_string(&spec)?)
                        .with_context(|| format!("parsing {}", spec.display()))?;
                let chars: Vec<blackletter_types::sheet::Character> = sheet
                    .iter()
                    .map(read_sheet)
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let party = blackletter_types::workshop::PartySnapshot::from_characters(&chars);
                let report = blackletter_types::workshop::evaluate_monster(
                    &spec,
                    &blackletter_types::workshop::fitted_weights(),
                    &party,
                );
                println!(
                    "{}: CR {:.1} (target {:.1}) = off {:.1} / def {:.1}, trait adj {:+.1}",
                    spec.name,
                    report.computed_cr,
                    spec.target_cr,
                    report.offensive_cr,
                    report.defensive_cr,
                    report.trait_cr_adjust
                );
                println!(
                    "HP {} -> {} EHP, AC {} eff, DPR {dpr:.1}/rd, Atk/DC {atk:.1} eff",
                    report.raw_hp,
                    report.effective_hp,
                    report.effective_ac,
                    dpr = report.dpr_3_round,
                    atk = report.effective_attack_or_dc
                );
                for w in report.warnings {
                    println!("warn: {w:?}");
                }
                Ok(())
            }
        },
    }
}

pub(crate) fn read_sheet(sheet: &PathBuf) -> anyhow::Result<blackletter_types::Character> {
    let text = std::fs::read_to_string(sheet).with_context(|| format!("reading {sheet:?}"))?;
    let de = &mut serde_json::Deserializer::from_str(&text);
    serde_path_to_error::deserialize(de)
        .map_err(|e| anyhow::anyhow!("{}: {}", e.path(), e))
        .with_context(|| format!("{sheet:?} is not a character sheet"))
}
