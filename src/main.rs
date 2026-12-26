//! EvalForge: unit tests for AI agents.
//!
//!   evalforge run examples/support-bot.yaml
//!
//! For each scenario: ask the agent, have the judge grade the answer, print a
//! table, compare with the previous run, and write an HTML report.
//! Exits with code 1 if any scenario fails, so CI can block a bad change.

// RUST NOTE: `mod x;` tells the compiler to include the file src/x.rs as module `x`.
mod agent;
mod checks;
mod history;
mod judge;
mod report;
mod suite;

use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use futures::stream::{self, StreamExt};
use rig_core::{DynModel, operation::Completion, providers::ollama::Ollama};

use crate::agent::Agent;
use crate::history::{Change, History, RunRecord, ScenarioRecord, Status};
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
    /// time, so values above 1 mainly help with hosted models and HTTP agents.
    // RUST NOTE: NonZeroUsize makes `--jobs 0` impossible: clap rejects it
    // when parsing, so the rest of the code never has to check.
    #[arg(long, short, default_value = "1")]
    jobs: NonZeroUsize,
    /// Print each agent answer and the judge's evidence for every rule.
    #[arg(long, short)]
    verbose: bool,
    /// Where run history and the HTML report are kept.
    #[arg(long, default_value = ".evalforge")]
    history_dir: PathBuf,
    /// Don't save this run, compare it, or write a report.
    #[arg(long)]
    no_save: bool,
}

/// Everything a scenario needs, bundled so it can be borrowed by many tasks.
struct Runner {
    agent: Agent,
    judge_model: DynModel<Completion>,
    timeout: Duration,
}

impl Runner {
    async fn run(&self, scenario: &Scenario) -> ScenarioRecord {
        let t = Instant::now();
        let mut record = ScenarioRecord {
            name: scenario.name.clone(),
            turns: Vec::new(),
            status: Status::Error,
            checks: Vec::new(),
            error: None,
            seconds: 0.0,
        };
        // RUST NOTE: an async block is a future we can `.await` right here;
        // `?` inside it returns early from the block, not from `run`.
        let result: Result<()> = async {
            let mut session = self.agent.session(&scenario.tool_results);
            let messages = scenario.messages();
            for (i, message) in messages.iter().enumerate() {
                let turn = session.send(message, self.timeout).await.with_context(|| {
                    // Only worth saying which turn when there is more than one.
                    if messages.len() > 1 {
                        format!("turn {}", i + 1)
                    } else {
                        "agent".into()
                    }
                })?;
                record.turns.push(turn);
            }
            if !scenario.expect.is_empty() {
                let transcript = judge::transcript(&record.turns);
                record.checks = judge::grade(
                    &self.judge_model,
                    &scenario.expect,
                    &transcript,
                    self.timeout,
                )
                .await?;
            }
            record
                .checks
                .extend(checks::tool_checks(scenario, &record.turns));
            record.status = if record.checks.iter().all(|c| c.met) {
                Status::Pass
            } else {
                Status::Fail
            };
            Ok(())
        }
        .await;
        if let Err(e) = result {
            record.error = Some(format!("{e:#}"));
            // Keep the turns that completed, but no half-finished verdict.
            record.checks.clear();
        }
        record.seconds = t.elapsed().as_secs_f64();
        record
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
    let kind = suite.agent.kind()?;
    let agent_label = kind.label();
    let ollama = Ollama::new();
    // RUST NOTE: `.into()` converts the concrete Ollama model into the
    // provider-agnostic DynModel, so agent.rs and judge.rs don't care which
    // provider is behind it.
    let runner = Runner {
        agent: Agent::new(kind, |model| ollama.completion(model).into())?,
        judge_model: ollama.completion(&suite.judge.model).into(),
        timeout: Duration::from_secs(args.timeout),
    };

    let history = (!args.no_save).then(|| History::new(&args.history_dir, &args.suite));
    let previous = history.as_ref().and_then(History::latest);
    let before: HashMap<&str, Status> = previous
        .iter()
        .flat_map(|p| p.scenarios.iter().map(|s| (s.name.as_str(), s.status)))
        .collect();

    let suite_name = args
        .suite
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut record = RunRecord::new(suite_name, agent_label.clone(), suite.judge.model.clone());

    println!(
        "Running {} scenarios · agent {agent_label} · judge {} · {} at a time",
        suite.scenarios.len(),
        suite.judge.model,
        args.jobs
    );
    match &previous {
        Some(p) => println!("Comparing with previous run at {}\n", p.started_at),
        None if history.is_some() => {
            println!("No previous run of this suite; this one becomes the baseline\n")
        }
        None => println!(),
    }

    let started = Instant::now();
    // RUST NOTE: a Stream is the async version of an iterator. `buffered(n)`
    // keeps up to n scenarios in flight at once but yields results in the
    // original order, so the table always reads top to bottom like the file.
    // No threads are spawned: the futures borrow `runner` and run concurrently
    // on this task while each one waits on the network.
    let mut results = stream::iter(&suite.scenarios)
        .map(|scenario| runner.run(scenario))
        .buffered(args.jobs.get());

    let mut regressions = Vec::new();
    let mut fixed = 0;
    while let Some(scenario) = results.next().await {
        let change = previous
            .as_ref()
            .map(|_| history::change(before.get(scenario.name.as_str()).copied(), scenario.status));
        match change {
            Some(Change::Regressed) => regressions.push(scenario.name.clone()),
            Some(Change::Fixed) => fixed += 1,
            _ => {}
        }
        print_row(&scenario, change, args.verbose);
        record.scenarios.push(scenario);
    }
    record.seconds = started.elapsed().as_secs_f64();

    let errors = record
        .scenarios
        .iter()
        .filter(|s| s.status == Status::Error)
        .count();
    let met = record
        .scenarios
        .iter()
        .flat_map(|s| &s.checks)
        .filter(|c| c.met)
        .count();
    let total: usize = record.scenarios.iter().map(|s| s.checks.len()).sum();
    println!(
        "\n  {}/{} scenarios passed · {met}/{total} expectations met · {errors} errors · {:.1}s",
        record.passed(),
        record.scenarios.len(),
        record.seconds
    );
    if previous.is_some() {
        if regressions.is_empty() {
            println!("  No regressions · {fixed} fixed since last run");
        } else {
            println!(
                "  {} REGRESSED since last run: {} · {fixed} fixed",
                regressions.len(),
                regressions.join(", ")
            );
        }
    }

    if let Some(history) = &history {
        history.save(&record)?;
        let html = report::render(&record, previous.as_ref())?;
        let path = history.report_path();
        std::fs::write(&path, html)?;
        println!("  Report: {}", path.display());
    }

    Ok(record.passed() == record.scenarios.len())
}

fn print_row(s: &ScenarioRecord, change: Option<Change>, verbose: bool) {
    let tag = match change {
        Some(Change::Regressed) => "  ⬇ REGRESSED",
        Some(Change::Fixed) => "  ⬆ fixed",
        Some(Change::New) => "  (new)",
        _ => "",
    };
    match s.status {
        Status::Error => println!(
            "  ⚠️  {:<18} error  {:>5.1}s  {}{tag}",
            s.name,
            s.seconds,
            s.error.as_deref().unwrap_or("unknown error")
        ),
        status => {
            let mark = if status == Status::Pass { "✅" } else { "❌" };
            let met = s.checks.iter().filter(|c| c.met).count();
            // RUST NOTE: `find` returns Option<&Check>: Some(first match) or None.
            let reason = match s.checks.iter().find(|c| !c.met) {
                Some(c) => format!("missed \"{}\": {}", c.expectation, c.evidence),
                None => format!("all {} expectations met", s.checks.len()),
            };
            println!(
                "  {mark} {:<18} {met}/{}  {:>5.1}s  {reason}{tag}",
                s.name,
                s.checks.len(),
                s.seconds
            );
        }
    }
    if !verbose {
        return;
    }
    let multi = s.turns.len() > 1;
    for (i, turn) in s.turns.iter().enumerate() {
        if multi {
            println!("       turn {}: {}", i + 1, turn.user);
        }
        for c in &turn.tool_calls {
            match &c.result {
                Some(r) => println!("         ⚙ {} → {r}", c.signature()),
                None => println!("         ⚙ {}", c.signature()),
            }
        }
        println!("       answer:");
        for line in turn.answer.trim().lines() {
            println!("         │ {line}");
        }
    }
    for c in &s.checks {
        let mark = if c.met { "✓" } else { "✗" };
        println!("       {mark} {}", c.expectation);
        println!("           evidence: {}", c.evidence);
    }
    println!();
}
