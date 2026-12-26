//! The `agent:` section: which agent to test and how to reach it, parsed
//! loosely from YAML (`AgentConfig`) and then into the strict `AgentKind`.

use std::collections::{BTreeMap, HashSet};

use anyhow::{Result, bail};
use serde::Deserialize;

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
