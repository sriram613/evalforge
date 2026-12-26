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

use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Parser, Subcommand};
use futures::stream::{self, StreamExt};
use rig_core::{DynModel, operation::Completion, providers::ollama::Ollama};

use crate::suite::{Scenario, Suite};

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
    Run(RunArgs),
}

#[derive(clap::Args)]
struct RunArgs {
    /// Path to the suite YAML file.
    suite: PathBuf,
    /// Seconds to wait for each model call (agent or judge) before failing that scenario.
    #[arg(long, default_value_t = 120)]
    timeout: u64,
    /// Scenarios to run at once. A local Ollama usually serves one request at a
    /// time, so values above 1 mainly help with hosted models.
    // RUST NOTE: NonZeroUsize makes `--jobs 0` impossible: clap rejects it
    // when parsing, so the rest of the code never has to check.
    #[arg(long, short, default_value = "1")]
    jobs: NonZeroUsize,
    /// Print each agent answer and the judge's evidence for every rule.
    #[arg(long, short)]
    verbose: bool,
}

/// What happened in one scenario.
struct Outcome {
    name: String,
    /// The agent's reply, if we got one (shown with --verbose).
    answer: Option<String>,
    // RUST NOTE: Result inside a struct: either a verdict, or the error that
    // stopped us getting one. One broken scenario shouldn't hide the others.
    verdict: Result<judge::Verdict>,
    seconds: f64,
}

/// Everything a scenario needs, bundled so it can be borrowed by many tasks.
struct Runner {
    agent_model: DynModel<Completion>,
    judge_model: DynModel<Completion>,
    system: Option<String>,
    timeout: Duration,
}

impl Runner {
    async fn run(&self, scenario: &Scenario) -> Outcome {
        let t = Instant::now();
        let answer = agent::ask(
            &self.agent_model,
            self.system.as_deref(),
            &scenario.input,
            self.timeout,
        )
        .await;
        // RUST NOTE: `match` on a Result moves the value out: the Ok arm owns the
        // answer String, the Err arm owns the error.
        let (answer, verdict) = match answer {
            Ok(answer) => {
                let verdict =
                    judge::grade(&self.judge_model, scenario, &answer, self.timeout).await;
                (Some(answer), verdict)
            }
            Err(e) => (None, Err(e)),
        };
        Outcome {
            name: scenario.name.clone(),
            answer,
            verdict,
            seconds: t.elapsed().as_secs_f64(),
        }
    }
}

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
        Command::Run(args) => run(args).await,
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
async fn run(args: RunArgs) -> Result<bool> {
    let suite = Suite::load(&args.suite)?;
    let ollama = Ollama::new();
    // RUST NOTE: `.into()` converts the concrete Ollama model into the
    // provider-agnostic DynModel, so agent.rs and judge.rs don't care which
    // provider is behind it.
    let runner = Runner {
        agent_model: ollama.completion(&suite.agent.model).into(),
        judge_model: ollama.completion(&suite.judge.model).into(),
        system: suite.agent.system.clone(),
        timeout: Duration::from_secs(args.timeout),
    };

    println!(
        "Running {} scenarios · agent {} · judge {} · {} at a time\n",
        suite.scenarios.len(),
        suite.agent.model,
        suite.judge.model,
        args.jobs
    );

    let started = Instant::now();
    // RUST NOTE: a Stream is the async version of an iterator. `buffered(n)`
    // keeps up to n scenarios in flight at once but yields results in the
    // original order, so the table always reads top to bottom like the file.
    // No threads are spawned: the futures borrow `runner` and run concurrently
    // on this task while each one waits on the network.
    let mut results = stream::iter(&suite.scenarios)
        .map(|scenario| runner.run(scenario))
        .buffered(args.jobs.get());

    let mut outcomes = Vec::new();
    while let Some(outcome) = results.next().await {
        print_row(&outcome, args.verbose);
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

fn print_row(o: &Outcome, verbose: bool) {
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
        Err(e) => println!("  ⚠️  {:<18} error  {:>5.1}s  {e:#}", o.name, o.seconds),
    }
    if !verbose {
        return;
    }
    if let Some(answer) = &o.answer {
        println!("       answer:");
        for line in answer.trim().lines() {
            println!("         │ {line}");
        }
    }
    if let Ok(v) = &o.verdict {
        for c in &v.checks {
            let mark = if c.met { "✓" } else { "✗" };
            println!("       {mark} {}", c.expectation);
            println!("           evidence: {}", c.evidence);
        }
    }
    println!();
}
