//! A test suite: which agent to test, which model judges, and the scenarios.
//! Loaded from a YAML file like `examples/support-bot.yaml`.

use std::collections::{BTreeMap, HashSet};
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
    /// Mock tools the model may call; only used with `model`.
    #[serde(default)]
    pub tools: Vec<MockTool>,
    /// An agent behind an HTTP endpoint.
    #[serde(default)]
    pub http: Option<HttpAgent>,
    /// An agent run as a program: the message on stdin, the answer on stdout.
    #[serde(default)]
    pub command: Option<Vec<String>>,
}

/// A fake tool: the model sees its name, description and parameters, and
/// gets `returns` back when it calls it. Nothing real is executed, so a
/// test can offer an `issue_refund` tool and check it is never called.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockTool {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments. Defaults to "no arguments".
    #[serde(default = "no_parameters")]
    pub parameters: serde_json::Value,
    /// What the tool returns. A string is passed as is; anything else
    /// (a YAML map or list) is sent as JSON.
    pub returns: serde_json::Value,
}

fn no_parameters() -> serde_json::Value {
    serde_json::json!({ "type": "object", "properties": {} })
}

/// Render a tool result for the model: strings as is, other values as JSON.
pub fn result_text(value: &serde_json::Value) -> String {
    match value.as_str() {
        Some(s) => s.to_string(),
        None => value.to_string(),
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpAgent {
    /// Endpoint that receives a POST per user message.
    pub url: String,
    /// JSON field the message is sent in: `{"<input_field>": "..."}`.
    #[serde(default = "default_input_field")]
    pub input_field: String,
    /// JSON Pointer to the answer in the response, e.g. "/output" or
    /// "/choices/0/message/content". See RFC 6901.
    #[serde(default = "default_output_pointer")]
    pub output_pointer: String,
    /// JSON field that carries earlier turns in multi-turn scenarios, as
    /// `[{"role": "user"|"assistant", "content": "..."}]`. Only sent when
    /// there are earlier turns.
    #[serde(default = "default_history_field")]
    pub history_field: String,
    /// JSON Pointer to a list of tool calls the agent made, so tool checks
    /// work over HTTP. Each item needs a `name`; `arguments` and `result`
    /// are optional.
    #[serde(default)]
    pub tool_calls_pointer: Option<String>,
    /// Extra request headers, typically auth. `${NAME}` is replaced with the
    /// environment variable NAME, so secrets stay out of the suite file.
    /// Header values are never printed or saved in run history.
    // RUST NOTE: BTreeMap is a sorted map; sorted keys keep behaviour predictable.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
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
fn default_history_field() -> String {
    "history".into()
}

/// The validated form of `AgentConfig`: exactly one kind of agent.
// RUST NOTE: an enum with data in each variant makes the illegal state
// ("both a model and a URL") impossible to represent after validation.
#[derive(Debug, Clone)]
pub enum AgentKind {
    Model {
        model: String,
        system: Option<String>,
        tools: Vec<MockTool>,
    },
    Http(HttpAgent),
    Command(Vec<String>),
}

impl AgentConfig {
    pub fn kind(&self) -> Result<AgentKind> {
        // RUST NOTE: matching on a tuple of references checks every combination
        // at once; `_` matches anything.
        match (&self.model, &self.http, &self.command) {
            (Some(model), None, None) => {
                let mut names = HashSet::new();
                for t in &self.tools {
                    if !names.insert(t.name.as_str()) {
                        bail!("agent.tools has two tools named '{}'", t.name);
                    }
                }
                Ok(AgentKind::Model {
                    model: model.clone(),
                    system: self.system.clone(),
                    tools: self.tools.clone(),
                })
            }
            (None, Some(http), None) => {
                self.model_only("http")?;
                for (field, pointer) in [
                    ("output_pointer", Some(&http.output_pointer)),
                    ("tool_calls_pointer", http.tool_calls_pointer.as_ref()),
                ] {
                    if let Some(p) = pointer
                        && !p.is_empty()
                        && !p.starts_with('/')
                    {
                        bail!("agent.http.{field} must start with '/', got '{p}'");
                    }
                }
                Ok(AgentKind::Http(http.clone()))
            }
            (None, None, Some(cmd)) => {
                self.model_only("command")?;
                if cmd.is_empty() {
                    bail!("agent.command is empty; give the program and its arguments as a list");
                }
                Ok(AgentKind::Command(cmd.clone()))
            }
            (None, None, None) => bail!("agent needs one of `model`, `http` or `command`"),
            _ => bail!("agent must set only one of `model`, `http` or `command`"),
        }
    }

    /// `system` and `tools` configure a model; other agents have their own.
    fn model_only(&self, kind: &str) -> Result<()> {
        if self.system.is_some() {
            bail!("agent.system only applies to `model` agents; a {kind} agent has its own prompt");
        }
        if !self.tools.is_empty() {
            bail!("agent.tools only applies to `model` agents; a {kind} agent has its own tools");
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
    /// One user message. Use either this or `conversation`.
    #[serde(default)]
    pub input: Option<String>,
    /// Several user messages, sent one after another; the agent answers each.
    #[serde(default)]
    pub conversation: Option<Vec<String>>,
    /// Plain-English rules, checked by the judge against the whole exchange.
    #[serde(default)]
    pub expect: Vec<String>,
    /// Tools the agent must call, checked in code (no judge involved).
    #[serde(default)]
    pub expect_tools: Vec<ToolExpectation>,
    /// Tools the agent must never call, checked in code.
    #[serde(default)]
    pub forbid_tools: Vec<String>,
    /// Per-scenario tool results, overriding a mock tool's `returns`.
    #[serde(default)]
    pub tool_results: BTreeMap<String, serde_json::Value>,
}

/// `- lookup_order` or `- { name: lookup_order, args: { order_id: A1234 } }`.
// RUST NOTE: `untagged` tries each variant in order and keeps the first that
// fits, so YAML can use either the short or the long form.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ToolExpectation {
    Name(String),
    Detailed {
        name: String,
        /// Arguments that must match exactly. Unlisted arguments are ignored.
        #[serde(default)]
        args: serde_json::Map<String, serde_json::Value>,
    },
}

impl ToolExpectation {
    pub fn name(&self) -> &str {
        match self {
            ToolExpectation::Name(n) | ToolExpectation::Detailed { name: n, .. } => n,
        }
    }

    pub fn args(&self) -> Option<&serde_json::Map<String, serde_json::Value>> {
        match self {
            ToolExpectation::Name(_) => None,
            ToolExpectation::Detailed { args, .. } => Some(args),
        }
    }
}

impl Scenario {
    /// The user messages to send, in order.
    pub fn messages(&self) -> Vec<&str> {
        match (&self.input, &self.conversation) {
            (Some(i), _) => vec![i.as_str()],
            (None, Some(c)) => c.iter().map(String::as_str).collect(),
            (None, None) => Vec::new(),
        }
    }

    fn has_tool_checks(&self) -> bool {
        !self.expect_tools.is_empty()
            || !self.forbid_tools.is_empty()
            || !self.tool_results.is_empty()
    }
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
        let kind = self.agent.kind()?;
        if self.scenarios.is_empty() {
            bail!("suite has no scenarios");
        }
        let mut seen = HashSet::new();
        // RUST NOTE: `.iter()` borrows each item without moving it out of the Vec.
        for s in self.scenarios.iter() {
            // Names identify scenarios across runs, so duplicates would make
            // regression tracking ambiguous.
            if !seen.insert(s.name.as_str()) {
                bail!("duplicate scenario name '{}'", s.name);
            }
            // RUST NOTE: a closure that captures `s`, used to prefix errors.
            let fail = |msg: String| anyhow::anyhow!("scenario '{}': {msg}", s.name);
            match (&s.input, &s.conversation) {
                (Some(_), Some(_)) => {
                    return Err(fail("set `input` or `conversation`, not both".into()));
                }
                (None, None) => return Err(fail("needs `input` or `conversation`".into())),
                (None, Some(c)) if c.is_empty() => {
                    return Err(fail("`conversation` is empty".into()));
                }
                _ => {}
            }
            if s.expect.is_empty() && s.expect_tools.is_empty() && s.forbid_tools.is_empty() {
                return Err(fail("has no `expect` rules or tool checks".into()));
            }
            if s.has_tool_checks() {
                validate_tool_checks(&kind, s).map_err(|e| fail(e.to_string()))?;
            }
        }
        Ok(())
    }
}

/// Tool checks need an agent whose tool calls EvalForge can see, and for
/// mock tools, every name must be declared (so a typo can't silently pass a
/// `forbid_tools` check).
fn validate_tool_checks(kind: &AgentKind, s: &Scenario) -> Result<()> {
    match kind {
        AgentKind::Model { tools, .. } => {
            let declared: HashSet<&str> = tools.iter().map(|t| t.name.as_str()).collect();
            let used = s
                .expect_tools
                .iter()
                .map(ToolExpectation::name)
                .chain(s.forbid_tools.iter().map(String::as_str))
                .chain(s.tool_results.keys().map(String::as_str));
            for name in used {
                if !declared.contains(name) {
                    bail!("tool '{name}' is not declared in agent.tools");
                }
            }
            Ok(())
        }
        AgentKind::Http(h) => {
            if !s.tool_results.is_empty() {
                bail!("`tool_results` only works with mock tools on a `model` agent");
            }
            if h.tool_calls_pointer.is_none() {
                bail!("tool checks on an http agent need agent.http.tool_calls_pointer");
            }
            Ok(())
        }
        AgentKind::Command(_) => {
            bail!(
                "tool checks need a `model` agent with `tools`, or an `http` agent with `tool_calls_pointer`"
            )
        }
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

    const TOOLS: &str = "
agent:
  model: m
  tools:
    - name: lookup_order
      description: Look up an order
      parameters: { type: object, properties: { order_id: { type: string } } }
      returns: { status: delivered }
    - name: issue_refund
      description: Refund an order
      returns: ok
judge: { model: m }
";

    #[test]
    fn rejects_scenario_without_expectations() {
        let err = parse(&format!(
            "agent: {{ model: m }}{}",
            SCENARIO.replace("[x]", "[]")
        ))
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
            (
                h.input_field.as_str(),
                h.output_pointer.as_str(),
                h.history_field.as_str()
            ),
            ("input", "/output", "history")
        );
        assert!(h.tool_calls_pointer.is_none());
    }

    #[test]
    fn rejects_zero_or_two_agent_kinds() {
        for agent in [
            "agent: {}",
            "agent: { model: m, command: [x] }",
            "agent: { command: [] }",
            "agent: { command: [x], system: s }",
            "agent: { http: { url: u, output_pointer: output } }",
            "agent: { http: { url: u, tool_calls_pointer: calls } }",
            "agent: { command: [x], tools: [{ name: t, description: d, returns: r }] }",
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

    #[test]
    fn parses_conversations_and_tool_checks() {
        let yaml = format!(
            "{TOOLS}scenarios:
  - name: refund flow
    conversation: [I want a refund, order A1234]
    expect_tools:
      - lookup_order
      - {{ name: lookup_order, args: {{ order_id: A1234 }} }}
    forbid_tools: [issue_refund]
    tool_results:
      lookup_order: {{ status: delivered, days_since_delivery: 45 }}
"
        );
        let suite = parse(&yaml).unwrap();
        let s = &suite.scenarios[0];
        assert_eq!(s.messages(), ["I want a refund", "order A1234"]);
        assert_eq!(s.expect_tools[0].name(), "lookup_order");
        assert!(s.expect_tools[0].args().is_none());
        assert_eq!(s.expect_tools[1].args().unwrap()["order_id"], "A1234");
        // A YAML map becomes JSON text; a string stays as is.
        let AgentKind::Model { tools, .. } = suite.agent.kind().unwrap() else {
            panic!("expected model agent");
        };
        assert_eq!(result_text(&tools[0].returns), r#"{"status":"delivered"}"#);
        assert_eq!(result_text(&tools[1].returns), "ok");
        assert_eq!(tools[1].parameters["type"], "object");
    }

    #[test]
    fn rejects_bad_tool_checks() {
        let cases = [
            // typo in a tool name must not silently pass
            (format!("{TOOLS}scenarios:\n  - name: s\n    input: hi\n    forbid_tools: [issue_refnud]\n"), "not declared"),
            (format!("{TOOLS}scenarios:\n  - name: s\n    input: hi\n    conversation: [a]\n    expect: [x]\n"), "not both"),
            (format!("{TOOLS}scenarios:\n  - name: s\n    conversation: []\n    expect: [x]\n"), "empty"),
            (
                "agent: { command: [x] }\njudge: { model: m }\nscenarios:\n  - name: s\n    input: hi\n    expect_tools: [t]\n".into(),
                "tool checks need",
            ),
            (
                "agent: { http: { url: u } }\njudge: { model: m }\nscenarios:\n  - name: s\n    input: hi\n    expect_tools: [t]\n".into(),
                "tool_calls_pointer",
            ),
        ];
        for (yaml, want) in cases {
            let err = parse(&yaml).unwrap_err().to_string();
            assert!(err.contains(want), "{want}: {err}");
        }
    }
}
