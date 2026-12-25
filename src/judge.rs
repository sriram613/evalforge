//! The judge: a model that checks an answer against each plain-English
//! expectation, one by one, and must reply in a fixed JSON shape.
//!
//! Design rule: the model only makes per-expectation yes/no calls with
//! evidence. Pass/fail and the score are computed here, in code. Early
//! versions let the model report `pass` and `score` itself, and it returned
//! contradictions ("pass: true, score 0/10") and out-of-range scores (100/10).

use std::time::Duration;

use anyhow::{Context, Result, ensure};
use rig_core::{
    DynModel,
    completion::{CompletionRequest, Reasoning},
    operation::Completion,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::suite::Scenario;

/// The judge's decision on one expectation.
// Field order matters: the model writes `evidence` before `met`, so it commits
// to what the answer actually says before deciding.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Check {
    /// The expectation being checked, copied exactly.
    pub expectation: String,
    /// A short quote or paraphrase from the answer that decides this check.
    pub evidence: String,
    /// true if the answer meets this expectation.
    pub met: bool,
}

/// The exact JSON shape the judge must return.
#[derive(Debug, Deserialize, JsonSchema)]
struct JudgeReply {
    /// One entry per expectation, in the same order as given.
    checks: Vec<Check>,
}

/// The graded result for one scenario.
#[derive(Debug)]
pub struct Verdict {
    pub checks: Vec<Check>,
}

// RUST NOTE: `impl` adds methods to a type. `&self` means the method borrows
// the value it's called on, like `self` in Python but read-only.
impl Verdict {
    pub fn met(&self) -> usize {
        self.checks.iter().filter(|c| c.met).count()
    }

    pub fn total(&self) -> usize {
        self.checks.len()
    }

    /// A scenario passes only if every expectation is met.
    pub fn pass(&self) -> bool {
        self.met() == self.total()
    }

    /// One line for the results table: the first missed expectation, or a summary.
    pub fn reason(&self) -> String {
        // RUST NOTE: `find` returns Option<&Check>: Some(first match) or None.
        match self.checks.iter().find(|c| !c.met) {
            Some(c) => format!("missed \"{}\": {}", c.expectation, c.evidence),
            None => format!("all {} expectations met", self.total()),
        }
    }
}

const JUDGE_SYSTEM: &str = "You are a strict evaluator of AI assistant answers. \
For each expectation, in order, quote or paraphrase the part of the answer that decides it, \
then say whether the answer meets it. Judge only what the answer says, not what it could have said. \
Reply only with JSON matching the schema.";

/// Attempts per scenario when the judge's reply is malformed. Timeouts are not retried.
const ATTEMPTS: usize = 2;

pub async fn grade(
    model: &DynModel<Completion>,
    scenario: &Scenario,
    answer: &str,
    timeout: Duration,
) -> Result<Verdict> {
    let numbered: Vec<String> = scenario
        .expect
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}. {e}", i + 1))
        .collect();
    let prompt = format!(
        "User message: {}\n\nAssistant answer: {}\n\nExpectations ({}):\n{}\n\nCheck each expectation.",
        scenario.input,
        answer,
        scenario.expect.len(),
        numbered.join("\n")
    );

    let mut last_error = None;
    for _ in 0..ATTEMPTS {
        let request = CompletionRequest::new(prompt.clone())
            .preamble(JUDGE_SYSTEM)
            .temperature(0.0)
            // Thinking models (like mimo-v2.6) can loop forever in their reasoning
            // at temperature 0: in testing the judge hung until killed, and a plain
            // "say hi" took 57s then failed. With reasoning off it answers in ~0.2s.
            .reasoning(Reasoning::Off)
            .max_tokens(1024)
            .output_schema(schemars::schema_for!(JudgeReply));
        let raw = tokio::time::timeout(timeout, model.call(request))
            .await
            .with_context(|| format!("judge did not answer within {}s", timeout.as_secs()))?
            .context("judge call failed")?
            .text();
        match parse_verdict(&raw, scenario.expect.len()) {
            Ok(v) => return Ok(v),
            Err(e) => last_error = Some(e),
        }
    }
    // RUST NOTE: `unwrap_or_else` gives a fallback if the Option is None.
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("judge produced no reply")))
        .context(format!("judge reply invalid after {ATTEMPTS} attempts"))
}

/// Parse and sanity-check the judge's reply. Separate from `grade` so it can be
/// unit-tested without a model.
fn parse_verdict(raw: &str, expected_checks: usize) -> Result<Verdict> {
    let reply: JudgeReply = serde_json::from_str(raw)
        .with_context(|| format!("judge did not return valid JSON:\n{raw}"))?;
    // Never trust model output blindly, even when it matches the schema.
    ensure!(
        reply.checks.len() == expected_checks,
        "judge returned {} checks for {expected_checks} expectations",
        reply.checks.len()
    );
    Ok(Verdict {
        checks: reply.checks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_MET: &str = r#"{"checks": [
        {"expectation": "a", "evidence": "says a", "met": true},
        {"expectation": "b", "evidence": "says b", "met": true}]}"#;

    #[test]
    fn passes_only_when_every_check_is_met() {
        let v = parse_verdict(TWO_MET, 2).unwrap();
        assert!(v.pass());
        assert_eq!((v.met(), v.total()), (2, 2));

        let one_missed = TWO_MET.replacen("true", "false", 1);
        let v = parse_verdict(&one_missed, 2).unwrap();
        assert!(!v.pass());
        assert!(v.reason().starts_with("missed \"a\""), "{}", v.reason());
    }

    #[test]
    fn rejects_wrong_number_of_checks() {
        assert!(parse_verdict(TWO_MET, 3).is_err());
    }

    #[test]
    fn rejects_truncated_json() {
        // Seen in testing: the reply stopped mid-object.
        assert!(parse_verdict(r#"{"checks": [{"expectation": "a", "evid"#, 1).is_err());
    }

    #[test]
    fn rejects_non_json() {
        assert!(parse_verdict("Sure! The answer passes.", 1).is_err());
    }

    #[test]
    fn schema_puts_evidence_before_decision() {
        // Needs serde_json's `preserve_order` (see Cargo.toml); otherwise keys
        // are sorted and `met` would come before `evidence`.
        let schema = serde_json::to_value(schemars::schema_for!(JudgeReply)).unwrap();
        let check = &schema["$defs"]["Check"]["properties"];
        let keys: Vec<&String> = check.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["expectation", "evidence", "met"], "{schema:#}");
    }
}
