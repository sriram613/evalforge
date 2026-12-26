//! Run history: every run is saved as JSON, and each new run is compared with
//! the previous run of the same suite to find regressions.
//!
//! Layout (default dir `.evalforge`):
//!   .evalforge/<suite-name>/runs/<timestamp>.json
//!   .evalforge/<suite-name>/report.html
//! A suite with `local`/`ci` blocks keeps each target apart, in
//! `<suite-name>-local/` and `<suite-name>-ci/`, since they use different models.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::suite::Target;

/// Bump when the file format changes incompatibly.
/// v2: `input`/`answer` replaced by `turns`, which also hold tool calls.
const FORMAT_VERSION: u32 = 2;

mod baseline;
mod record;

pub use baseline::{Baseline, Change};
pub use record::{RunRecord, ScenarioRecord, Status};

/// Where this suite's history lives.
pub struct History {
    dir: PathBuf,
}

impl History {
    pub fn new(root: &Path, suite_path: &Path, target: Option<Target>) -> Self {
        // RUST NOTE: `file_stem` is the file name without extension, as an
        // OsStr (OS strings may not be valid UTF-8), hence `to_string_lossy`.
        let name = suite_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "suite".into());
        let name = match target {
            Some(t) => format!("{name}-{t}"),
            None => name,
        };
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
    fn saves_and_finds_latest_run() {
        let root = std::env::temp_dir().join(format!("evalforge-test-{}", std::process::id()));
        let history = History::new(&root, Path::new("examples/demo.yaml"), None);
        let ci = History::new(&root, Path::new("examples/demo.yaml"), Some(Target::Ci));
        assert!(ci.report_path().ends_with("demo-ci/report.html"));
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
        std::fs::write(
            history.runs_dir().join("99999999-old.json"),
            r#"{"version": 1}"#,
        )
        .unwrap();
        assert!(history.latest().is_none());
        assert!(history.report_path().ends_with("demo/report.html"));
        std::fs::remove_dir_all(root).unwrap();
    }
}
