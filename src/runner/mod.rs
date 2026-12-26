//! The `run` command: load the suite, run scenarios with bounded
//! concurrency, print results as they arrive, then save history and the
//! HTML report.

mod output;
mod scenario;

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures::stream::{self, StreamExt};
use rig_core::providers::ollama::Ollama;

use self::scenario::Runner;
use crate::agent::Agent;
use crate::cli::RunArgs;
use crate::history::{Baseline, Change, History, RunRecord};
use crate::report;
use crate::suite::Suite;

/// Returns Ok(true) when every scenario passed.
pub async fn run(args: RunArgs) -> Result<bool> {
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
    let baseline = Baseline::new(previous.as_ref());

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
    match baseline.started_at() {
        Some(at) => println!("Comparing with previous run at {at}\n"),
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

    let width = suite
        .scenarios
        .iter()
        .map(|s| s.name.chars().count())
        .max()
        .unwrap_or(0);
    let mut regressions = Vec::new();
    let mut fixed = 0;
    while let Some(scenario) = results.next().await {
        let change = baseline.change(&scenario.name, scenario.status);
        match change {
            Some(Change::Regressed) => regressions.push(scenario.name.clone()),
            Some(Change::Fixed) => fixed += 1,
            _ => {}
        }
        output::print_row(&scenario, change, width, args.verbose);
        record.scenarios.push(scenario);
    }
    record.seconds = started.elapsed().as_secs_f64();

    output::print_summary(&record, previous.is_some(), &regressions, fixed);

    if let Some(history) = &history {
        history.save(&record)?;
        let html = report::render(&record, &baseline)?;
        let path = history.report_path();
        std::fs::write(&path, html).with_context(|| format!("cannot write {}", path.display()))?;
        println!("  Report: {}", path.display());
    }

    Ok(record.passed() == record.scenarios.len())
}
