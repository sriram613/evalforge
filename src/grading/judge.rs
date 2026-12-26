//! The judge: checks an answer against each plain-English expectation, one
//! by one, and must reply in a fixed JSON shape. Usually a model (any
//! provider); can also be an HTTP endpoint or program that replies with JSON.
//!
//! Design rule: the model only makes per-expectation yes/no calls with
//! evidence. Pass/fail and the score are computed in code. Early
//! versions let the model report `pass` and `score` itself, and it returned
//! contradictions ("pass: true, score 0/10") and out-of-range scores (100/10).

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use rig_core::{
    DynModel,
    completion::{CompletionRequest, OnUnsupported, Reasoning},
    operation::Completion,
};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::agent::Agent;
use crate::domain::{Check, SecondOpinion, Turn};

/// Who grades.
pub enum Judge {
    Model {
        model: DynModel<Completion>,
        /// Prefix for a failed call's error, naming the model and a likely fix.
        failure: String,
    },
    /// An HTTP endpoint or program, reached like an agent: it receives the
    /// whole judge prompt (instructions and JSON shape included) as one
    /// message and must answer with the JSON.
    Agent(Agent),
}

/// The exact JSON shape the judge must return.
#[derive(Debug, Deserialize, JsonSchema)]
struct JudgeReply {
    /// One entry per expectation, in the same order as given.
    checks: Vec<Check>,
}

const JUDGE_SYSTEM: &str = "You are a strict evaluator of AI assistant answers. \
For each expectation, in order, quote or paraphrase the part of the answer that decides it, \
then say whether the answer meets it. Judge only what the answer says, not what it could have said. \
Reply only with JSON matching the schema.";

/// Attempts per scenario when the judge's reply is malformed. Timeouts are not retried.
const ATTEMPTS: usize = 2;

/// What the judge reads. A single turn without tools keeps the original
/// two-part prompt; anything longer becomes a labelled transcript.
pub fn transcript(turns: &[Turn]) -> String {
    if let [turn] = turns
        && turn.tool_calls.is_empty()
    {
        return format!(
            "User message: {}\n\nAssistant answer: {}",
            turn.user, turn.answer
        );
    }
    let mut out = String::from(
        "Conversation. Expectations apply to the whole conversation. \
Tool calls are shown in [brackets]; tool results are facts the assistant could see.\n",
    );
    for turn in turns {
        out.push_str(&format!("\nUser: {}\n", turn.user));
        for c in &turn.tool_calls {
            match &c.result {
                Some(r) => out.push_str(&format!("[assistant called {} -> {r}]\n", c.signature())),
                None => out.push_str(&format!("[assistant called {}]\n", c.signature())),
            }
        }
        out.push_str(&format!("Assistant: {}\n", turn.answer));
    }
    out
}

/// One check per expectation, decided by the judge.
pub async fn grade(
    judge: &Judge,
    expectations: &[String],
    transcript: &str,
    timeout: Duration,
) -> Result<Vec<Check>> {
    let numbered: Vec<String> = expectations
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}. {e}", i + 1))
        .collect();
    let prompt = format!(
        "{transcript}\n\nExpectations ({}):\n{}\n\nCheck each expectation.",
        expectations.len(),
        numbered.join("\n")
    );

    let mut last_error = None;
    for _ in 0..ATTEMPTS {
        let raw = match judge {
            Judge::Model { model, failure } => {
                let request = CompletionRequest::new(prompt.clone())
                    .preamble(JUDGE_SYSTEM)
                    .temperature(0.0)
                    // Thinking models (like mimo-v2.6) can loop forever in their reasoning
                    // at temperature 0: in testing the judge hung until killed, and a plain
                    // "say hi" took 57s then failed. With reasoning off it answers in ~0.2s.
                    .reasoning(Reasoning::Off)
                    .max_tokens(1024)
                    .output_schema(schemars::schema_for!(JudgeReply))
                    // A hosted model that can't turn reasoning off, or rejects a
                    // temperature, still judges; the setting is skipped.
                    .on_unsupported(OnUnsupported::Ignore);
                tokio::time::timeout(timeout, model.call(request))
                    .await
                    .with_context(|| format!("judge did not answer within {}s", timeout.as_secs()))?
                    .with_context(|| format!("judge {failure}"))?
                    .text()
            }
            Judge::Agent(agent) => {
                let none = BTreeMap::new();
                agent
                    .session(&none)
                    .send(&text_prompt(&prompt), timeout)
                    .await
                    .context("judge call failed")?
                    .answer
            }
        };
        match parse_checks(&raw, expectations.len()) {
            Ok(checks) => return Ok(checks),
            Err(e) => last_error = Some(e),
        }
    }
    // RUST NOTE: `unwrap_or_else` gives a fallback if the Option is None.
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("judge produced no reply")))
        .context(format!("judge reply invalid after {ATTEMPTS} attempts"))
}

/// Attach a second judge's verdicts to the primary judge's checks, rule by
/// rule. Both lists have one check per expectation, in order (`parse_checks`
/// guarantees it), so they line up by position.
pub fn attach_second(primary: &mut [Check], second: Vec<Check>) {
    for (check, other) in primary.iter_mut().zip(second) {
        check.second = Some(SecondOpinion {
            met: other.met,
            evidence: other.evidence,
        });
    }
}

/// The whole prompt as one message, for judges with no system prompt or
/// structured output: instructions, the JSON shape, then the task.
fn text_prompt(prompt: &str) -> String {
    let schema = serde_json::to_string(&schemars::schema_for!(JudgeReply)).unwrap_or_default();
    format!(
        "{JUDGE_SYSTEM}\n\nReply with one JSON object matching this JSON Schema, and nothing else:\n{schema}\n\n{prompt}"
    )
}

/// Parse and sanity-check the judge's reply. Separate from `grade` so it can be
/// unit-tested without a model.
fn parse_checks(raw: &str, expected_checks: usize) -> Result<Vec<Check>> {
    // Models without structured output often wrap the JSON in a ```json
    // fence or a sentence; fall back to the outermost {...}.
    let reply: JudgeReply = serde_json::from_str(raw)
        .or_else(|e| match (raw.find('{'), raw.rfind('}')) {
            (Some(start), Some(end)) if start < end => serde_json::from_str(&raw[start..=end]),
            _ => Err(e),
        })
        .with_context(|| format!("judge did not return valid JSON:\n{raw}"))?;
    // Never trust model output blindly, even when it matches the schema.
    ensure!(
        reply.checks.len() == expected_checks,
        "judge returned {} checks for {expected_checks} expectations",
        reply.checks.len()
    );
    Ok(reply.checks)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_MET: &str = r#"{"checks": [
        {"expectation": "a", "evidence": "says a", "met": true},
        {"expectation": "b", "evidence": "says b", "met": true}]}"#;

    #[test]
    fn parses_each_check() {
        let checks = parse_checks(TWO_MET, 2).unwrap();
        assert!(checks.iter().all(|c| c.met));

        let one_missed = TWO_MET.replacen("true", "false", 1);
        let checks = parse_checks(&one_missed, 2).unwrap();
        assert!(!checks[0].met && checks[1].met);
    }

    #[test]
    fn rejects_wrong_number_of_checks() {
        assert!(parse_checks(TWO_MET, 3).is_err());
    }

    #[test]
    fn rejects_truncated_json() {
        // Seen in testing: the reply stopped mid-object.
        assert!(parse_checks(r#"{"checks": [{"expectation": "a", "evid"#, 1).is_err());
    }

    #[test]
    fn accepts_json_wrapped_in_a_fence() {
        let wrapped = format!("Here you go:\n```json\n{TWO_MET}\n```");
        assert_eq!(parse_checks(&wrapped, 2).unwrap().len(), 2);
    }

    #[test]
    fn text_prompt_carries_instructions_and_schema() {
        let p = text_prompt("TASK");
        assert!(p.starts_with(JUDGE_SYSTEM) && p.contains("\"evidence\"") && p.ends_with("TASK"));
    }

    #[test]
    fn second_opinion_lines_up_by_rule() {
        let mut primary = parse_checks(TWO_MET, 2).unwrap();
        let second = parse_checks(&TWO_MET.replacen("true", "false", 1), 2).unwrap();
        attach_second(&mut primary, second);
        assert!(primary[0].disagrees() && !primary[1].disagrees());
        assert_eq!(primary[0].second.as_ref().unwrap().evidence, "says a");
        // The primary verdict is untouched.
        assert!(primary[0].met);
    }

    #[test]
    fn rejects_non_json() {
        assert!(parse_checks("Sure! The answer passes.", 1).is_err());
    }

    #[test]
    fn transcript_formats() {
        use crate::domain::ToolCallRecord;
        let single = Turn {
            user: "hi".into(),
            tool_calls: vec![],
            answer: "hello".into(),
        };
        // Unchanged from the single-turn prompt used before conversations existed.
        assert_eq!(
            transcript(std::slice::from_ref(&single)),
            "User message: hi\n\nAssistant answer: hello"
        );

        let with_tool = Turn {
            user: "order A1?".into(),
            tool_calls: vec![ToolCallRecord {
                name: "lookup_order".into(),
                arguments: serde_json::json!({"order_id": "A1"}),
                result: Some("delivered".into()),
            }],
            answer: "It was delivered.".into(),
        };
        let t = transcript(&[single, with_tool]);
        assert!(t.contains("User: hi\nAssistant: hello\n"), "{t}");
        assert!(
            t.contains(r#"[assistant called lookup_order({"order_id":"A1"}) -> delivered]"#),
            "{t}"
        );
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
