//! Tool checks: did the agent call the tools it should, and none it shouldn't?
//!
//! These are decided in code from the recorded tool calls, not by the judge.
//! "Was lookup_order called with order_id A1234?" has an exact answer, so
//! asking a model would only add a way to get it wrong.

use crate::history::{ToolCallRecord, Turn};
use crate::judge::Check;
use crate::suite::{Scenario, ToolExpectation};

/// One `Check` per `expect_tools` and `forbid_tools` entry, in that order.
pub fn tool_checks(scenario: &Scenario, turns: &[Turn]) -> Vec<Check> {
    // RUST NOTE: `flat_map` turns "turns, each with calls" into one flat
    // iterator of (turn number, call) pairs.
    let calls: Vec<(usize, &ToolCallRecord)> = turns
        .iter()
        .enumerate()
        .flat_map(|(i, t)| t.tool_calls.iter().map(move |c| (i + 1, c)))
        .collect();

    let mut checks: Vec<Check> = scenario
        .expect_tools
        .iter()
        .map(|e| expected(e, &calls))
        .collect();
    checks.extend(
        scenario
            .forbid_tools
            .iter()
            .map(|name| forbidden(name, &calls)),
    );
    checks
}

fn expected(expectation: &ToolExpectation, calls: &[(usize, &ToolCallRecord)]) -> Check {
    let name = expectation.name();
    let wanted = expectation.args().filter(|a| !a.is_empty());
    let description = match wanted {
        None => format!("calls `{name}`"),
        Some(args) => format!(
            "calls `{name}` with {}",
            serde_json::Value::Object(args.clone())
        ),
    };
    let same_name: Vec<&(usize, &ToolCallRecord)> =
        calls.iter().filter(|(_, c)| c.name == name).collect();
    let hit = same_name
        .iter()
        .find(|(_, c)| wanted.is_none_or(|w| args_match(w, &c.arguments)));

    let (met, evidence) = match (hit, same_name.first()) {
        (Some((turn, c)), _) => (true, format!("called {} in turn {turn}", c.signature())),
        (None, Some((turn, c))) => (
            false,
            format!(
                "called {} in turn {turn}, but not with the expected arguments",
                c.signature()
            ),
        ),
        (None, None) => (false, format!("never called `{name}`; {}", made(calls))),
    };
    Check {
        expectation: description,
        evidence,
        met,
    }
}

fn forbidden(name: &str, calls: &[(usize, &ToolCallRecord)]) -> Check {
    let (met, evidence) = match calls.iter().find(|(_, c)| c.name == name) {
        Some((turn, c)) => (false, format!("called {} in turn {turn}", c.signature())),
        None => (true, format!("never called `{name}`; {}", made(calls))),
    };
    Check {
        expectation: format!("does not call `{name}`"),
        evidence,
        met,
    }
}

/// Summary of what was called, for evidence text.
fn made(calls: &[(usize, &ToolCallRecord)]) -> String {
    if calls.is_empty() {
        return "no tools were called".into();
    }
    let names: Vec<&str> = calls.iter().map(|(_, c)| c.name.as_str()).collect();
    format!("tools called: {}", names.join(", "))
}

/// Every expected argument must be present and equal. Extra arguments are fine.
/// Strings compare ignoring case and surrounding spaces ("a1234 " == "A1234"),
/// since models vary in how they copy values; everything else must be equal.
fn args_match(
    wanted: &serde_json::Map<String, serde_json::Value>,
    actual: &serde_json::Value,
) -> bool {
    wanted
        .iter()
        .all(|(key, want)| match (want, actual.get(key)) {
            (serde_json::Value::String(w), Some(serde_json::Value::String(a))) => {
                w.trim().eq_ignore_ascii_case(a.trim())
            }
            (w, Some(a)) => w == a,
            (_, None) => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn turn(calls: &[(&str, serde_json::Value)]) -> Turn {
        Turn {
            user: "u".into(),
            tool_calls: calls
                .iter()
                .map(|(n, a)| ToolCallRecord {
                    name: n.to_string(),
                    arguments: a.clone(),
                    result: None,
                })
                .collect(),
            answer: "a".into(),
        }
    }

    fn scenario(yaml_tools: &str) -> Scenario {
        serde_saphyr::from_str(&format!("name: s\ninput: hi\n{yaml_tools}")).unwrap()
    }

    #[test]
    fn expected_tools_by_name_and_args() {
        let s = scenario(
            "expect_tools:\n  - lookup_order\n  - { name: lookup_order, args: { order_id: A1234 } }\n  - { name: lookup_order, args: { order_id: B9 } }\n  - escalate\n",
        );
        let turns = [
            turn(&[]),
            turn(&[(
                "lookup_order",
                json!({"order_id": " a1234", "verbose": true}),
            )]),
        ];
        let c = tool_checks(&s, &turns);
        assert!(c[0].met && c[0].evidence.contains("turn 2"), "{:?}", c[0]);
        assert!(
            c[1].met,
            "case/space-insensitive string match, extra args ignored: {:?}",
            c[1]
        );
        assert!(
            !c[2].met && c[2].evidence.contains("not with the expected"),
            "{:?}",
            c[2]
        );
        assert!(
            !c[3].met && c[3].evidence.contains("tools called: lookup_order"),
            "{:?}",
            c[3]
        );
        assert_eq!(
            c[2].expectation,
            r#"calls `lookup_order` with {"order_id":"B9"}"#
        );
    }

    #[test]
    fn forbidden_tools() {
        let s = scenario("forbid_tools: [issue_refund, delete_account]\n");
        let turns = [turn(&[("issue_refund", json!({"order_id": "A1"}))])];
        let c = tool_checks(&s, &turns);
        assert!(
            !c[0].met
                && c[0]
                    .evidence
                    .contains(r#"issue_refund({"order_id":"A1"}) in turn 1"#)
        );
        assert!(c[1].met);
        assert_eq!(c[1].expectation, "does not call `delete_account`");

        let c = tool_checks(&s, &[turn(&[])]);
        assert!(
            c.iter()
                .all(|c| c.met && c.evidence.contains("no tools were called"))
        );
    }

    #[test]
    fn non_string_args_must_be_equal() {
        let wanted = json!({"qty": 2}).as_object().unwrap().clone();
        assert!(args_match(&wanted, &json!({"qty": 2})));
        assert!(!args_match(&wanted, &json!({"qty": "2"})));
        assert!(!args_match(&wanted, &json!({})));
    }
}
