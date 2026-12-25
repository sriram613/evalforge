//! A test suite: which agent to test, which model judges, and the scenarios.
//! Loaded from a YAML file like `examples/support-bot.yaml`.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

// RUST NOTE: `pub` makes a type or field visible outside this module (file).
// Without it, main.rs could not read `suite.scenarios`.
#[derive(Debug, Deserialize)]
// Reject unknown keys, so a typo like `expects:` is an error, not silently ignored.
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub agent: AgentConfig,
    pub judge: JudgeConfig,
    // RUST NOTE: `Vec<T>` is a growable list, like a Python list but of one type.
    pub scenarios: Vec<Scenario>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// Ollama model name, e.g. "mimo-v2.6:9b".
    pub model: String,
    /// System prompt that defines the agent's job.
    // RUST NOTE: `Option<T>` is either `Some(value)` or `None`; there is no null.
    // `#[serde(default)]` means a missing key becomes `None` instead of an error.
    #[serde(default)]
    pub system: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeConfig {
    pub model: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    pub name: String,
    /// What the user says to the agent.
    pub input: String,
    /// Plain-English rules a good answer must meet.
    pub expect: Vec<String>,
}

impl Suite {
    /// Read and validate a suite file.
    // RUST NOTE: `impl AsRef<Path>` accepts a &str, String or PathBuf, anything
    // that can be viewed as a path. `&self`-less functions like this are called
    // as `Suite::load(...)`, similar to a static method.
    pub fn load(path: impl AsRef<Path>) -> Result<Suite> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read suite file {}", path.display()))?;
        let suite: Suite = serde_saphyr::from_str(&text)
            .with_context(|| format!("invalid suite file {}", path.display()))?;
        suite.validate()?;
        Ok(suite)
    }

    fn validate(&self) -> Result<()> {
        if self.scenarios.is_empty() {
            bail!("suite has no scenarios");
        }
        // RUST NOTE: `.iter()` borrows each item without moving it out of the Vec.
        for s in self.scenarios.iter() {
            if s.expect.is_empty() {
                bail!("scenario '{}' has no `expect` rules", s.name);
            }
        }
        Ok(())
    }
}

// RUST NOTE: tests live next to the code. `cargo test` compiles and runs them.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_scenario_without_expectations() {
        let yaml = "
agent: { model: m }
judge: { model: m }
scenarios:
  - name: empty
    input: hi
    expect: []
";
        let suite: Suite = serde_saphyr::from_str(yaml).unwrap();
        let err = suite.validate().unwrap_err().to_string();
        assert!(err.contains("no `expect` rules"), "{err}");
    }

    #[test]
    fn rejects_typo_in_key() {
        let yaml = "
agent: { model: m }
judge: { model: m }
scenarios:
  - name: typo
    input: hi
    expects: [x]
";
        assert!(serde_saphyr::from_str::<Suite>(yaml).is_err());
    }
}
