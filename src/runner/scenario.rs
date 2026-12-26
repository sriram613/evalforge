//! Run one scenario: send each user message, then grade the exchange.

use std::time::{Duration, Instant};

use anyhow::{Context, Result};

use crate::agent::Agent;
use crate::grading::{self, Judge};
use crate::history::{ScenarioRecord, Status};
use crate::suite::Scenario;

/// Everything a scenario needs, bundled so it can be borrowed by many tasks.
pub(super) struct Runner {
    pub(super) agent: Agent,
    pub(super) judge: Judge,
    pub(super) second_judge: Option<Judge>,
    pub(super) timeout: Duration,
}

impl Runner {
    pub(super) async fn run(&self, scenario: &Scenario) -> ScenarioRecord {
        let t = Instant::now();
        let mut record = ScenarioRecord {
            name: scenario.name.clone(),
            turns: Vec::new(),
            status: Status::Error,
            checks: Vec::new(),
            error: None,
            second_judge_error: None,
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
                let transcript = grading::transcript(&record.turns);
                let grade =
                    |judge| grading::grade(judge, &scenario.expect, &transcript, self.timeout);
                // RUST NOTE: `tokio::join!` waits for both futures at once,
                // so a hosted second judge doesn't add its latency on top.
                let (primary, second) = tokio::join!(grade(&self.judge), async {
                    match &self.second_judge {
                        Some(judge) => Some(grade(judge).await),
                        None => None,
                    }
                });
                record.checks = primary?;
                match second {
                    Some(Ok(checks)) => grading::attach_second(&mut record.checks, checks),
                    Some(Err(e)) => record.second_judge_error = Some(format!("{e:#}")),
                    None => {}
                }
            }
            record
                .checks
                .extend(grading::tool_checks(scenario, &record.turns));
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
