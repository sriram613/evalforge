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

/// The agent under test. Set exactly one of `model`, `http` or `command`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// An Ollama model, prompted directly (with `system` as its instructions).
    // RUST NOTE: `Option<T>` is either `Some(value)` or `None`; there is no null.
    // `#[serde(default)]` means a missing key becomes `None` instead of an error.
    #[serde(default)]
    pub model: Option<String>,
    /// System prompt; only used with `model`.
    #[serde(default)]
    pub system: Option<String>,
    /// An agent behind an HTTP endpoint.
    #[serde(default)]
    pub http: Option<HttpAgent>,
    /// An agent run as a program: the message on stdin, the answer on stdout.
    #[serde(default)]
    pub command: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpAgent {
    /// Endpoint that receives a POST per scenario.
    pub url: String,
    /// JSON field the message is sent in: `{"<input_field>": "..."}`.
    #[serde(default = "default_input_field")]
    pub input_field: String,
    /// JSON Pointer to the answer in the response, e.g. "/output" or
    /// "/choices/0/message/content". See RFC 6901.
    #[serde(default = "default_output_pointer")]
    pub output_pointer: String,
    /// Extra request headers, typically auth. `${NAME}` is replaced with the
    /// environment variable NAME, so secrets stay out of the suite file.
    /// Header values are never printed or saved in run history.
    // RUST NOTE: BTreeMap is a sorted map; sorted keys keep behaviour predictable.
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
}

/// Replace every `${NAME}` in `value` with the environment variable NAME.
/// `lookup` is a parameter (not `std::env::var` directly) so tests don't
/// have to mutate the real process environment.
pub fn expand_env(value: &str, lookup: &impl Fn(&str) -> Option<String>) -> Result<String> {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    // RUST NOTE: `while let` loops as long as the pattern matches.
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            bail!("unclosed `${{` in header value");
        };
        let name = &after[..end];
        match lookup(name) {
            Some(v) => out.push_str(&v),
            None => bail!("environment variable {name} is not set (used in agent.http.headers)"),
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn default_input_field() -> String {
    "input".into()
}
fn default_output_pointer() -> String {
    "/output".into()
}

/// The validated form of `AgentConfig`: exactly one kind of agent.
// RUST NOTE: an enum with data in each variant makes the illegal state
// ("both a model and a URL") impossible to represent after validation.
#[derive(Debug, Clone)]
pub enum AgentKind {
    Model {
        model: String,
        system: Option<String>,
    },
    Http(HttpAgent),
    Command(Vec<String>),
}

impl AgentConfig {
    pub fn kind(&self) -> Result<AgentKind> {
        // RUST NOTE: matching on a tuple of references checks every combination
        // at once; `_` matches anything.
        match (&self.model, &self.http, &self.command) {
            (Some(model), None, None) => Ok(AgentKind::Model {
                model: model.clone(),
                system: self.system.clone(),
            }),
            (None, Some(http), None) => {
                self.no_system("http")?;
                if !http.output_pointer.is_empty() && !http.output_pointer.starts_with('/') {
                    bail!(
                        "agent.http.output_pointer must start with '/', got '{}'",
                        http.output_pointer
                    );
                }
                Ok(AgentKind::Http(http.clone()))
            }
            (None, None, Some(cmd)) => {
                self.no_system("command")?;
                if cmd.is_empty() {
                    bail!("agent.command is empty; give the program and its arguments as a list");
                }
                Ok(AgentKind::Command(cmd.clone()))
            }
            (None, None, None) => bail!("agent needs one of `model`, `http` or `command`"),
            _ => bail!("agent must set only one of `model`, `http` or `command`"),
        }
    }

    fn no_system(&self, kind: &str) -> Result<()> {
        if self.system.is_some() {
            bail!("agent.system only applies to `model` agents; a {kind} agent has its own prompt");
        }
        Ok(())
    }
}

impl AgentKind {
    /// Short label for output and reports.
    pub fn label(&self) -> String {
        match self {
            AgentKind::Model { model, .. } => model.clone(),
            AgentKind::Http(h) => h.url.clone(),
            AgentKind::Command(c) => c.join(" "),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeConfig {
    pub model: String,
}

#[derive(Debug, Clone, Deserialize)]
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
    // that can be viewed as a path. Functions without `self` are called as
    // `Suite::load(...)`, similar to a static method.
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
        self.agent.kind()?;
        if self.scenarios.is_empty() {
            bail!("suite has no scenarios");
        }
        let mut seen = std::collections::HashSet::new();
        // RUST NOTE: `.iter()` borrows each item without moving it out of the Vec.
        for s in self.scenarios.iter() {
            if s.expect.is_empty() {
                bail!("scenario '{}' has no `expect` rules", s.name);
            }
            // Names identify scenarios across runs, so duplicates would make
            // regression tracking ambiguous.
            if !seen.insert(s.name.as_str()) {
                bail!("duplicate scenario name '{}'", s.name);
            }
        }
        Ok(())
    }
}

// RUST NOTE: tests live next to the code. `cargo test` compiles and runs them.
#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Result<Suite> {
        let suite: Suite = serde_saphyr::from_str(yaml)?;
        suite.validate()?;
        Ok(suite)
    }

    const SCENARIO: &str = "
judge: { model: m }
scenarios:
  - name: s
    input: hi
    expect: [x]
";

    #[test]
    fn rejects_scenario_without_expectations() {
        let err = parse(
            &SCENARIO
                .replace("[x]", "[]")
                .replace("judge", "agent: { model: m }\njudge"),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("no `expect` rules"), "{err}");
    }

    #[test]
    fn rejects_typo_in_key() {
        let yaml = format!(
            "agent: {{ model: m }}{}",
            SCENARIO.replace("expect:", "expects:")
        );
        assert!(parse(&yaml).is_err());
    }

    #[test]
    fn accepts_each_agent_kind() {
        for agent in [
            "agent: { model: m, system: be nice }",
            "agent: { http: { url: 'http://localhost:8000/chat' } }",
            "agent: { command: [python3, bot.py] }",
        ] {
            let suite = parse(&format!("{agent}{SCENARIO}")).unwrap();
            suite.agent.kind().unwrap();
        }
    }

    #[test]
    fn http_defaults() {
        let suite = parse(&format!("agent: {{ http: {{ url: u }} }}{SCENARIO}")).unwrap();
        let AgentKind::Http(h) = suite.agent.kind().unwrap() else {
            panic!("expected http agent");
        };
        assert_eq!(
            (h.input_field.as_str(), h.output_pointer.as_str()),
            ("input", "/output")
        );
    }

    #[test]
    fn rejects_zero_or_two_agent_kinds() {
        for agent in [
            "agent: {}",
            "agent: { model: m, command: [x] }",
            "agent: { command: [] }",
            "agent: { command: [x], system: s }",
            "agent: { http: { url: u, output_pointer: output } }",
        ] {
            assert!(parse(&format!("{agent}{SCENARIO}")).is_err(), "{agent}");
        }
    }

    #[test]
    fn expands_env_vars_in_headers() {
        let env = |name: &str| (name == "KEY").then(|| "s3cret".to_string());
        assert_eq!(expand_env("Bearer ${KEY}", &env).unwrap(), "Bearer s3cret");
        assert_eq!(expand_env("no vars", &env).unwrap(), "no vars");
        let err = expand_env("Bearer ${MISSING}", &env)
            .unwrap_err()
            .to_string();
        assert!(err.contains("MISSING") && !err.contains("s3cret"), "{err}");
        assert!(expand_env("Bearer ${KEY", &env).is_err());
    }

    #[test]
    fn rejects_duplicate_names() {
        let yaml = format!(
            "agent: {{ model: m }}{SCENARIO}  - name: s\n    input: again\n    expect: [y]\n"
        );
        let err = parse(&yaml).unwrap_err().to_string();
        assert!(err.contains("duplicate"), "{err}");
    }
}
