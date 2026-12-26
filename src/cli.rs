//! Command-line interface: clap types only, no behaviour.

use std::num::NonZeroUsize;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::suite::Target;

// RUST NOTE: clap's derive turns this struct into a command-line parser.
// Doc comments become the --help text.
/// Unit tests for AI agents.
#[derive(Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

// RUST NOTE: an `enum` is a type that is exactly one of several variants.
// Each variant here is a subcommand, and can carry its own data.
#[derive(Subcommand)]
pub enum Command {
    /// Run every scenario in a suite file and grade the answers.
    Run(RunArgs),
}

#[derive(clap::Args)]
pub struct RunArgs {
    /// Path to the suite YAML file.
    pub suite: PathBuf,
    /// Seconds to wait for each model call (agent or judge) before failing that scenario.
    #[arg(long, default_value_t = 120)]
    pub timeout: u64,
    /// Scenarios to run at once. A local Ollama usually serves one request at a
    /// time, so values above 1 mainly help with hosted models and HTTP agents.
    // RUST NOTE: NonZeroUsize makes `--jobs 0` impossible: clap rejects it
    // when parsing, so the rest of the code never has to check.
    #[arg(long, short, default_value = "1")]
    pub jobs: NonZeroUsize,
    /// Print each agent answer and the judge's evidence for every rule.
    #[arg(long, short)]
    pub verbose: bool,
    /// Where run history and the HTML report are kept.
    #[arg(long, default_value = ".evalforge")]
    pub history_dir: PathBuf,
    /// Don't save this run, compare it, or write a report.
    #[arg(long)]
    pub no_save: bool,
    /// Which `local`/`ci` blocks of the suite to use. Default: `ci` when the
    /// CI environment variable is set (as CI services do), else `local`.
    #[arg(long, value_enum)]
    pub target: Option<Target>,
}
