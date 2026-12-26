//! Terminal output: one row per scenario (more with --verbose) and the summary.

use crate::history::{Change, RunRecord, ScenarioRecord, Status};

/// Print one scenario's result. `width` aligns the name column.
pub(super) fn print_row(s: &ScenarioRecord, change: Option<Change>, width: usize, verbose: bool) {
    let tag = match change {
        Some(Change::Regressed) => "  ⬇ REGRESSED",
        Some(Change::Fixed) => "  ⬆ fixed",
        Some(Change::New) => "  (new)",
        _ => "",
    };
    let split = match s.disagreements() {
        0 => String::new(),
        1 => "  ⚖ judges split on 1 rule".into(),
        n => format!("  ⚖ judges split on {n} rules"),
    };
    match s.status {
        Status::Error => println!(
            "  ⚠️  {:<width$} error  {:>5.1}s  {}{tag}",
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
                "  {mark} {:<width$} {met}/{}  {:>5.1}s  {reason}{tag}{split}",
                s.name,
                s.checks.len(),
                s.seconds
            );
        }
    }
    if verbose {
        print_details(s);
    }
}

fn print_details(s: &ScenarioRecord) {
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
        if let Some(second) = c.second.as_ref().filter(|_| c.disagrees()) {
            let verdict = if second.met { "met" } else { "missed" };
            println!(
                "           ⚖ second judge says {verdict}: {}",
                second.evidence
            );
        }
    }
    if let Some(e) = &s.second_judge_error {
        println!("       ⚖ second judge failed: {e}");
    }
    println!();
}

/// How often the two judges agreed, and on which rules they didn't.
fn print_agreement(run: &RunRecord, second: &str) {
    // RUST NOTE: `move` makes the inner closure own its copy of `s` (a
    // reference), so it can outlive the outer closure's call.
    let graded: Vec<_> = run
        .scenarios
        .iter()
        .flat_map(|s| s.checks.iter().map(move |c| (s, c)))
        .filter(|(_, c)| c.second.is_some())
        .collect();
    let split: Vec<_> = graded.iter().filter(|(_, c)| c.disagrees()).collect();
    let failed = run
        .scenarios
        .iter()
        .filter(|s| s.second_judge_error.is_some())
        .count();
    let mut line = format!(
        "  Second judge {second} agreed on {}/{} rules",
        graded.len() - split.len(),
        graded.len()
    );
    if failed > 0 {
        line.push_str(&format!(" · failed on {failed} scenarios (see -v)"));
    }
    println!("{line}");
    for (s, c) in split {
        println!(
            "    ⚖ \"{}\" ({}): too vague or borderline to trust one verdict",
            c.expectation, s.name
        );
    }
}

/// The closing summary lines.
pub(super) fn print_summary(run: &RunRecord, compared: bool, regressions: &[String], fixed: usize) {
    let errors = run
        .scenarios
        .iter()
        .filter(|s| s.status == Status::Error)
        .count();
    let met = run
        .scenarios
        .iter()
        .flat_map(|s| &s.checks)
        .filter(|c| c.met)
        .count();
    let total: usize = run.scenarios.iter().map(|s| s.checks.len()).sum();
    println!(
        "\n  {}/{} scenarios passed · {met}/{total} expectations met · {errors} errors · {:.1}s",
        run.passed(),
        run.scenarios.len(),
        run.seconds
    );
    if let Some(second) = &run.second_judge {
        print_agreement(run, second);
    }
    if !compared {
        return;
    }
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
