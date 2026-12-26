//! Run history: every run is saved as JSON, and each new run is compared with
//! the previous run of the same suite to find regressions.
//!
//! Layout (default dir `.evalforge`):
//!   .evalforge/<suite-name>/runs/<timestamp>.json
//!   .evalforge/<suite-name>/report.html

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::judge::Check;

/// Bump when the file format changes incompatibly.
/// v2: `input`/`answer` replaced by `turns`, which also hold tool calls.
const FORMAT_VERSION: u32 = 2;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunRecord {
    pub version: u32,
    pub suite: String,
    /// Local time the run started, RFC 3339.
    pub started_at: String,
    pub agent: String,
    pub judge: String,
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
    pub seconds: f64,
}

/// One user message, the tools the agent called while handling it, and its reply.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    pub user: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    pub answer: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub name: String,
    pub arguments: serde_json::Value,
    /// What the tool returned, when known (always for mock tools).
    pub result: Option<String>,
}

impl ToolCallRecord {
    /// `lookup_order({"order_id":"A1234"})`
    pub fn signature(&self) -> String {
        format!("{}({})", self.name, self.arguments)
    }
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

impl RunRecord {
    pub fn new(suite: String, agent: String, judge: String) -> Self {
        RunRecord {
            version: FORMAT_VERSION,
            suite,
            started_at: chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            agent,
            judge,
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
pub fn change(before: Option<Status>, after: Status) -> Change {
    match (before, after) {
        (None, _) => Change::New,
        (Some(Status::Pass), Status::Pass) => Change::Unchanged,
        (Some(Status::Pass), _) => Change::Regressed,
        (Some(_), Status::Pass) => Change::Fixed,
        (Some(_), _) => Change::Unchanged,
    }
}

/// Where this suite's history lives.
pub struct History {
    dir: PathBuf,
}

impl History {
    pub fn new(root: &Path, suite_path: &Path) -> Self {
        // RUST NOTE: `file_stem` is the file name without extension, as an
        // OsStr (OS strings may not be valid UTF-8), hence `to_string_lossy`.
        let name = suite_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "suite".into());
        History {
            dir: root.join(name),
        }
    }

    pub fn report_path(&self) -> PathBuf {
        self.dir.join("report.html")
    }

    fn runs_dir(&self) -> PathBuf {
        self.dir.join("runs")
    }

    /// The most recent saved run, if any. Unreadable files are skipped with a
    /// warning rather than failing the new run.
    pub fn latest(&self) -> Option<RunRecord> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.runs_dir())
            .ok()?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
            .collect();
        // Timestamped names sort chronologically as plain strings.
        files.sort();
        for path in files.iter().rev() {
            match load(path) {
                Ok(Some(run)) => return Some(run),
                Ok(None) => {
                    // Everything older is older still; don't warn file by file.
                    eprintln!(
                        "note: previous runs use an older EvalForge format; this run starts a new baseline"
                    );
                    return None;
                }
                Err(e) => eprintln!("warning: skipping unreadable history file: {e:#}"),
            }
        }
        None
    }

    pub fn save(&self, run: &RunRecord) -> Result<PathBuf> {
        let dir = self.runs_dir();
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("cannot create {}", dir.display()))?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S%.3f");
        let path = dir.join(format!("{stamp}.json"));
        let json = serde_json::to_string_pretty(run)?;
        std::fs::write(&path, json).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(path)
    }
}

/// Ok(None) means the file is from another format version.
fn load(path: &Path) -> Result<Option<RunRecord>> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    // Read the version first: an old file won't fit today's struct.
    #[derive(Deserialize)]
    struct Header {
        version: u32,
    }
    let header: Header = serde_json::from_str(&text)
        .with_context(|| format!("invalid run file {}", path.display()))?;
    if header.version != FORMAT_VERSION {
        return Ok(None);
    }
    let run = serde_json::from_str(&text)
        .with_context(|| format!("invalid run file {}", path.display()))?;
    Ok(Some(run))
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
    fn saves_and_finds_latest_run() {
        let root = std::env::temp_dir().join(format!("evalforge-test-{}", std::process::id()));
        let history = History::new(&root, Path::new("examples/demo.yaml"));
        assert!(history.latest().is_none());

        let mut first = RunRecord::new("demo".into(), "a".into(), "j".into());
        first.seconds = 1.0;
        history.save(&first).unwrap();
        // Distinct millisecond timestamps.
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut second = first.clone();
        second.seconds = 2.0;
        history.save(&second).unwrap();

        assert_eq!(history.latest().unwrap().seconds, 2.0);

        // A newer file in an older format ends the search: new baseline.
        std::fs::write(history.runs_dir().join("99999999-old.json"), r#"{"version": 1}"#).unwrap();
        assert!(history.latest().is_none());
        assert!(history.report_path().ends_with("demo/report.html"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
