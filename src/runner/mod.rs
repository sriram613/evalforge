//! The `run` command: load the suite, run scenarios with bounded
//! concurrency, print results as they arrive, then save history and the
//! HTML report.

mod output;
mod scenario;

use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use futures::stream::{self, StreamExt};
use rig_core::{DynModel, operation::Completion};

use self::scenario::Runner;
use crate::agent::Agent;
use crate::cli::RunArgs;
use crate::grading::Judge;
use crate::history::{Baseline, Change, History, RunRecord};
use crate::suite::{AgentKind, ModelSpec, Suite, Target};
use crate::{provider, report};

/// Returns Ok(true) when every scenario passed.
pub async fn run(args: RunArgs) -> Result<bool> {
    let env = |name: &str| std::env::var(name).ok();
    let (target, why) = Target::detect(args.target, &env);
    let suite = Suite::load(&args.suite, target)?;
    let kind = suite.agent.kind()?;
    let agent_label = kind.label();
    let judge_kind = suite.judge.judge_kind()?;
    let judge_label = judge_kind.label();
    // RUST NOTE: a closure can be passed where a function is expected; this
    // one captures `env`. The provider module is the only place that knows
    // individual providers.
    let second_kind = suite
        .second_judge
        .as_ref()
        .map(|j| j.judge_kind())
        .transpose()?;
    let second_label = second_kind.as_ref().map(AgentKind::label);
    let make_model = |spec: &ModelSpec| provider::build(spec, &env);
    let runner = Runner {
        agent: Agent::new(kind, make_model, provider::failure_hint)
            .context("setting up the agent")?,
        judge: build_judge(judge_kind, make_model).context("setting up the judge")?,
        second_judge: second_kind
            .map(|k| build_judge(k, make_model))
            .transpose()
            .context("setting up the second judge")?,
        timeout: Duration::from_secs(args.timeout),
    };

    // Local and CI runs of a split suite use different models, so comparing
    // one with the other would report changes that are just the model.
    let history_target = suite.targeted.then_some(target);
    let history =
        (!args.no_save).then(|| History::new(&args.history_dir, &args.suite, history_target));
    let previous = history.as_ref().and_then(History::latest);
    let baseline = Baseline::new(previous.as_ref());

    let suite_name = args
        .suite
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut record = RunRecord::new(suite_name, agent_label.clone(), judge_label.clone());
    record.target = history_target.map(|t| t.to_string());
    record.second_judge = second_label.clone();

    let target_note = match history_target {
        Some(t) => format!(" · target {t} ({why})"),
        None => String::new(),
    };
    let second_note = match &second_label {
        Some(l) => format!(" · second judge {l}"),
        None => String::new(),
    };
    println!(
        "Running {} scenarios{target_note} · agent {agent_label} · judge {judge_label}{second_note} · {} at a time",
        suite.scenarios.len(),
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

/// A model judge gets structured output; `http` and `command` judges are
/// reached like agents.
fn build_judge(
    kind: AgentKind,
    make_model: impl Fn(&ModelSpec) -> Result<DynModel<Completion>>,
) -> Result<Judge> {
    Ok(match kind {
        AgentKind::Model { model, .. } => Judge::Model {
            failure: format!(
                "call to {} failed{}",
                model.label(),
                provider::failure_hint(&model)
            ),
            model: make_model(&model)?,
        },
        other => Judge::Agent(Agent::new(other, make_model, provider::failure_hint)?),
    })
}
