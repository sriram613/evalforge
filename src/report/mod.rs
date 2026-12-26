//! Render a run (and its comparison with the previous run) as one HTML file.

use anyhow::{Context, Result};
use minijinja::{Environment, Value, value::Serde};
use serde::Serialize;

use crate::history::{Baseline, Change, RunRecord, ScenarioRecord};

// RUST NOTE: `include_str!` embeds the file into the binary at compile time,
// so the installed tool needs no template files next to it.
const TEMPLATE: &str = include_str!("report.html");

// RUST NOTE: the lifetime `'a` says these views borrow from a RunRecord and
// can't outlive it. The compiler enforces that.
#[derive(Serialize)]
struct Row<'a> {
    scenario: &'a ScenarioRecord,
    change: Change,
}

#[derive(Serialize)]
struct View<'a> {
    run: &'a RunRecord,
    previous_at: Option<&'a str>,
    rows: Vec<Row<'a>>,
    passed: usize,
    total: usize,
    met: usize,
    expectations: usize,
    regressions: usize,
    fixed: usize,
}

pub fn render(run: &RunRecord, baseline: &Baseline) -> Result<String> {
    let rows: Vec<Row> = run
        .scenarios
        .iter()
        .map(|s| Row {
            scenario: s,
            // On a first run there are no change badges; the template hides them.
            change: baseline
                .change(&s.name, s.status)
                .unwrap_or(Change::Unchanged),
        })
        .collect();
    let count = |c: Change| rows.iter().filter(|r| r.change == c).count();
    let view = View {
        run,
        previous_at: baseline.started_at(),
        passed: run.passed(),
        total: run.scenarios.len(),
        met: run
            .scenarios
            .iter()
            .flat_map(|s| &s.checks)
            .filter(|c| c.met)
            .count(),
        expectations: run.scenarios.iter().map(|s| s.checks.len()).sum(),
        regressions: count(Change::Regressed),
        fixed: count(Change::Fixed),
        rows,
    };

    let mut env = Environment::new();
    // The ".html" name turns on HTML auto-escaping: agent answers are untrusted
    // text and must never be injected into the page as markup.
    env.add_template("report.html", TEMPLATE)?;
    env.get_template("report.html")?
        .render(Value::from(Serde(&view)))
        .context("cannot render HTML report")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{Check, ToolCallRecord, Turn};
    use crate::history::Status;

    fn scenario(name: &str, status: Status, answer: &str) -> ScenarioRecord {
        ScenarioRecord {
            name: name.into(),
            turns: vec![Turn {
                user: "q".into(),
                tool_calls: vec![ToolCallRecord {
                    name: "lookup".into(),
                    arguments: serde_json::json!({"id": "<b>"}),
                    result: Some("found".into()),
                }],
                answer: answer.into(),
            }],
            status,
            checks: vec![Check::new(
                "rule".into(),
                "ev".into(),
                status == Status::Pass,
            )],
            error: None,
            second_judge_error: None,
            seconds: 1.0,
        }
    }

    #[test]
    fn marks_regressions_and_escapes_answers() {
        let mut prev = RunRecord::new("demo".into(), "a".into(), "j".into());
        prev.scenarios = vec![
            scenario("refund", Status::Pass, "ok"),
            scenario("tone", Status::Fail, "x"),
        ];
        let mut run = prev.clone();
        run.scenarios = vec![
            scenario("refund", Status::Fail, "<script>alert(1)</script>"),
            scenario("tone", Status::Pass, "fine"),
            scenario("brand new", Status::Pass, "hi"),
        ];

        let html = render(&run, &Baseline::new(Some(&prev))).unwrap();
        assert!(html.contains(r#"class="badge c-regressed""#));
        assert!(
            !html.contains("<script>alert(1)</script>"),
            "answer was not escaped"
        );
        assert!(html.contains("&lt;script&gt;"));
        // Tool calls are shown, with their arguments escaped too.
        assert!(html.contains("lookup("), "{html}");
        assert!(
            !html.contains(r#""<b>""#),
            "tool arguments were not escaped"
        );
    }

    #[test]
    fn renders_first_run_without_comparison() {
        let mut run = RunRecord::new("demo".into(), "a".into(), "j".into());
        run.scenarios = vec![scenario("refund", Status::Pass, "ok")];
        let html = render(&run, &Baseline::new(None)).unwrap();
        assert!(html.contains("nothing to compare yet"));
        // No change badges at all on a first run (the CSS still names the classes).
        assert!(!html.contains(r#"class="badge c-"#));
    }
}
