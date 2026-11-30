//! Headless CLI for Blackletter. The ratatui TUI lived here until
//! 2026-11-29 (the GPUI app replaced it; git history keeps the TUI).
//! This CLI is the human/agent harness: type contracts (`schema`),
//! JSON validation (`check`), and end-to-end character builds (`build`).

mod build_cmd;
mod check;
mod kinds;
mod print;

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
    /// Validate JSON files (or a --pack corpus dir) against typed structs.
    Check {
        paths: Vec<PathBuf>,
        /// Kind to validate against; inferred from content when omitted.
        #[arg(long = "as")]
        kind: Option<kinds::Kind>,
        /// Validate as a corpus content pack (5e-SRD-*.json filenames)
        /// merged over the vendored SRD, with a reference-integrity sweep.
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
        /// Seed for deterministic HP rolls.
        #[arg(long)]
        seed: Option<u64>,
    },
    /// Print a human-readable dump of a character sheet JSON.
    Print {
        sheet: PathBuf,
        /// Corpus pack dirs (for feature/spell lookups in the dump).
        #[arg(long)]
        pack: Vec<PathBuf>,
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
        Command::Check { paths, kind, pack } => check::run(&paths, kind, pack),
        Command::Build {
            spec,
            out,
            pack,
            seed,
        } => build_cmd::run(&spec, out.as_deref(), &pack, seed),
        Command::Print { sheet, pack } => {
            let _pack = pack; // reserved: pack-aware names in a future dump refinement
            let text =
                std::fs::read_to_string(&sheet).with_context(|| format!("reading {sheet:?}"))?;
            let de = &mut serde_json::Deserializer::from_str(&text);
            let c: blackletter_types::Character = serde_path_to_error::deserialize(de)
                .map_err(|e| anyhow::anyhow!("{}: {}", e.path(), e))
                .with_context(|| format!("{sheet:?} is not a character sheet"))?;
            print::dump(&c);
            Ok(())
        }
    }
}
