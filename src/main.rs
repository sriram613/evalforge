//! EvalForge: unit tests for AI agents.
//!
//!   evalforge run examples/support-bot.yaml
//!
//! For each scenario: ask the agent, have the judge grade the answer, print a table.
//! Exits with code 1 if any scenario fails, so CI can block a bad change.

// RUST NOTE: `mod x;` tells the compiler to include the file src/x.rs as module `x`.
mod agent;
mod judge;
mod suite;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Parser, Subcommand};
use rig_core::{DynModel, operation::Completion, providers::ollama::Ollama};

use crate::suite::Suite;

// RUST NOTE: clap's derive turns this struct into a command-line parser.
// Doc comments become the --help text.
/// Unit tests for AI agents.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

// RUST NOTE: an `enum` is a type that is exactly one of several variants.
// Each variant here is a subcommand, and can carry its own data.
#[derive(Subcommand)]
enum Command {
    /// Run every scenario in a suite file and grade the answers.
    Run {
        /// Path to the suite YAML file.
        suite: PathBuf,
        /// Seconds to wait for each model call (agent or judge) before failing that scenario.
        #[arg(long, default_value_t = 120)]
        timeout: u64,
    },
}

/// What happened in one scenario.
struct Outcome {
    name: String,
    // RUST NOTE: Result inside a struct: either a verdict, or the error that
    // stopped us getting one. One broken scenario shouldn't hide the others.
    verdict: Result<judge::Verdict>,
    seconds: f64,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    // RUST NOTE: `match` must handle every variant; the compiler checks this.
    let result = match cli.command {
        Command::Run { suite, timeout } => run(suite, Duration::from_secs(timeout)).await,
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

/// Returns Ok(true) when every scenario passed.
async fn run(path: PathBuf, timeout: Duration) -> Result<bool> {
    let suite = Suite::load(&path)?;
    let ollama = Ollama::new();
    // RUST NOTE: `.into()` converts the concrete Ollama model into the
    // provider-agnostic DynModel, so agent.rs and judge.rs don't care which
    // provider is behind it.
    let agent_model: DynModel<Completion> = ollama.completion(&suite.agent.model).into();
    let judge_model: DynModel<Completion> = ollama.completion(&suite.judge.model).into();

    println!(
        "Running {} scenarios · agent {} · judge {}\n",
        suite.scenarios.len(),
        suite.agent.model,
        suite.judge.model
    );

    let started = Instant::now();
    let mut outcomes = Vec::new();

    // Sequential for now. Running scenarios in parallel comes in a later step.
    for scenario in &suite.scenarios {
        let t = Instant::now();
        // RUST NOTE: an `async` block is a small piece of async code we can
        // `.await`. Inside it, `?` returns early from the block, not from `run`.
        let verdict = async {
            let system = suite.agent.system.as_deref();
            let answer = agent::ask(&agent_model, system, &scenario.input, timeout).await?;
            judge::grade(&judge_model, scenario, &answer, timeout).await
        }
        .await;
        let outcome = Outcome {
            name: scenario.name.clone(),
            verdict,
            seconds: t.elapsed().as_secs_f64(),
        };
        print_row(&outcome);
        outcomes.push(outcome);
    }

    // RUST NOTE: iterator chains: filter keeps matching items, count counts them.
    let passed = outcomes
        .iter()
        .filter(|o| matches!(&o.verdict, Ok(v) if v.pass()))
        .count();
    let errors = outcomes.iter().filter(|o| o.verdict.is_err()).count();
    // RUST NOTE: `fold` walks the iterator carrying an accumulator, here a
    // (met, total) pair summed across every graded scenario.
    let (met, total) = outcomes
        .iter()
        .filter_map(|o| o.verdict.as_ref().ok())
        .fold((0, 0), |(m, t), v| (m + v.met(), t + v.total()));

    println!(
        "\n  {passed}/{} scenarios passed · {met}/{total} expectations met · {errors} errors · {:.1}s",
        outcomes.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(passed == outcomes.len())
}

fn print_row(o: &Outcome) {
    match &o.verdict {
        Ok(v) => {
            let mark = if v.pass() { "✅" } else { "❌" };
            println!(
                "  {mark} {:<18} {}/{}  {:>5.1}s  {}",
                o.name,
                v.met(),
                v.total(),
                o.seconds,
                v.reason()
            );
        }
        Err(e) => println!("  ⚠️  {:<24} error  {:>5.1}s  {e:#}", o.name, o.seconds),
    }
}
