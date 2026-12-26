//! What a saved run looks like on disk (JSON). Changing these types changes
//! the file format: bump `FORMAT_VERSION` in `history/mod.rs` when you do.

use serde::{Deserialize, Serialize};

use super::FORMAT_VERSION;
use crate::domain::{Check, Turn};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub version: u32,
    pub suite: String,
    /// Local time the run started, RFC 3339.
    pub started_at: String,
    pub agent: String,
    pub judge: String,
    /// "local" or "ci" when the suite has `local`/`ci` blocks. Added after
    /// format v2 shipped; optional so older v2 files still load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// The second judge's label, when the suite has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_judge: Option<String>,
    pub seconds: f64,
    pub scenarios: Vec<ScenarioRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScenarioRecord {
    pub name: String,
    /// The exchange so far. On an error, holds the turns completed before it.
    pub turns: Vec<Turn>,
    pub status: Status,
    pub checks: Vec<Check>,
    pub error: Option<String>,
    /// Why the second judge gave no verdicts for this scenario. Its failure
    /// never fails the scenario: the primary judge's verdict stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_judge_error: Option<String>,
    pub seconds: f64,
}

// RUST NOTE: `Copy` lets a small value be duplicated implicitly, like an int.
// `PartialEq` enables `==`. `rename_all` stores the variants as "pass" etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Fail,
    Error,
}

impl ScenarioRecord {
    /// Rules where the second judge reached the other verdict.
    pub fn disagreements(&self) -> usize {
        self.checks.iter().filter(|c| c.disagrees()).count()
    }
}

impl RunRecord {
    pub fn new(suite: String, agent: String, judge: String) -> Self {
        RunRecord {
            version: FORMAT_VERSION,
            suite,
            started_at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            agent,
            judge,
            target: None,
            second_judge: None,
            seconds: 0.0,
            scenarios: Vec::new(),
        }
    }

    pub fn passed(&self) -> usize {
        self.scenarios
            .iter()
            .filter(|s| s.status == Status::Pass)
            .count()
    }
}
