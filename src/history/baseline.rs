//! Comparing a run with the previous one: which scenarios regressed, which
//! were fixed. The one place this is decided; terminal output and the HTML
//! report both ask a `Baseline`.

use std::collections::HashMap;

use serde::Serialize;

use super::record::{RunRecord, Status};

/// How one scenario moved between the previous run and this one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    /// Passed before, not now. The case this whole feature exists for.
    Regressed,
    /// Did not pass before, passes now.
    Fixed,
    /// Not in the previous run.
    New,
    /// Same pass/not-pass outcome as before.
    Unchanged,
}

/// Compare one scenario's status with the previous run's, if there was one.
fn change(before: Option<Status>, after: Status) -> Change {
    match (before, after) {
        (None, _) => Change::New,
        (Some(Status::Pass), Status::Pass) => Change::Unchanged,
        (Some(Status::Pass), _) => Change::Regressed,
        (Some(_), Status::Pass) => Change::Fixed,
        (Some(_), _) => Change::Unchanged,
    }
}

/// The previous run, indexed for lookups by scenario name.
pub struct Baseline<'a> {
    previous: Option<&'a RunRecord>,
    before: HashMap<&'a str, Status>,
}

impl<'a> Baseline<'a> {
    /// `None` means a first run: nothing to compare with.
    pub fn new(previous: Option<&'a RunRecord>) -> Self {
        let before = previous
            .iter()
            .flat_map(|p| p.scenarios.iter().map(|s| (s.name.as_str(), s.status)))
            .collect();
        Baseline { previous, before }
    }

    /// When the previous run started, if there was one.
    pub fn started_at(&self) -> Option<&'a str> {
        self.previous.map(|p| p.started_at.as_str())
    }

    /// How a scenario moved since the previous run; `None` on a first run.
    pub fn change(&self, name: &str, status: Status) -> Option<Change> {
        self.previous
            .map(|_| change(self.before.get(name).copied(), status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_changes() {
        use Status::*;
        assert_eq!(change(None, Pass), Change::New);
        assert_eq!(change(Some(Pass), Pass), Change::Unchanged);
        assert_eq!(change(Some(Pass), Fail), Change::Regressed);
        assert_eq!(change(Some(Pass), Error), Change::Regressed);
        assert_eq!(change(Some(Fail), Pass), Change::Fixed);
        assert_eq!(change(Some(Error), Pass), Change::Fixed);
        assert_eq!(change(Some(Fail), Error), Change::Unchanged);
    }

    #[test]
    fn baseline_compares_by_name() {
        use super::super::record::ScenarioRecord;
        let scenario = |name: &str, status| ScenarioRecord {
            name: name.into(),
            turns: vec![],
            status,
            checks: vec![],
            error: None,
            second_judge_error: None,
            seconds: 0.0,
        };
        let mut prev = RunRecord::new("s".into(), "a".into(), "j".into());
        prev.scenarios = vec![scenario("refund", Status::Pass)];

        let first = Baseline::new(None);
        assert_eq!(first.change("refund", Status::Fail), None);

        let b = Baseline::new(Some(&prev));
        assert_eq!(b.change("refund", Status::Fail), Some(Change::Regressed));
        assert_eq!(b.change("other", Status::Pass), Some(Change::New));
        assert!(b.started_at().is_some());
    }
}
