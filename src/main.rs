//! EvalForge: unit tests for AI agents.
//!
//!   evalforge run examples/support-bot.yaml
//!
//! For each scenario: ask the agent, grade the reply, print a table, compare
//! with the previous run, and write an HTML report. Exits with code 1 if any
//! scenario fails, so CI can block a bad change. See AGENTS.md for the module map.

// RUST NOTE: `mod x;` includes src/x.rs, or src/x/mod.rs for a folder module.
mod agent;
mod cli;
mod domain;
mod grading;
mod history;
mod provider;
mod report;
mod runner;
mod suite;

use std::process::ExitCode;

use clap::Parser;

use crate::cli::{Cli, Command};

#[tokio::main]
async fn main() -> ExitCode {
    // Rust ignores SIGPIPE by default, so `evalforge run x | head` panicked with
    // "failed printing to stdout: Broken pipe" once head closed the pipe.
    // Restoring the default makes the process exit quietly, like other CLI tools.
    // RUST NOTE: `unsafe` marks code the compiler can't check, here a raw C call.
    // It is sound because we only reset SIGPIPE to the OS default and install
    // no handler of our own. The setting is process-wide, which is what we want.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }

    let cli = Cli::parse();
    // RUST NOTE: `match` must handle every variant; the compiler checks this.
    let result = match cli.command {
        Command::Run(args) => runner::run(args).await,
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            // `{:#}` prints the error with its full context chain.
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}
