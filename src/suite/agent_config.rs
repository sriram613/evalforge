//! The `agent:` and `judge:` sections: what to call and how to reach it,
//! parsed loosely from YAML (`AgentConfig`) and then into the strict `AgentKind`.

use std::collections::{BTreeMap, HashSet};

use anyhow::{Result, bail};
use serde::Deserialize;

use super::model_spec::{ModelSpec, Provider};
use super::target::Target;

/// The agent under test, or the judge. Set exactly one of `model`, `http`
/// or `command`, either directly or in `local`/`ci` blocks.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    /// A model, prompted directly (with `system` as its instructions).
    // RUST NOTE: `Option<T>` is either `Some(value)` or `None`; there is no null.
    // `#[serde(default)]` means a missing key becomes `None` instead of an error.
    #[serde(default)]
    pub model: Option<String>,
    /// Where `model` runs. Defaults to Ollama.
    #[serde(default)]
    pub provider: Option<Provider>,
    /// The provider's endpoint, for self-hosted servers, Azure, or a remote Ollama.
    #[serde(default)]
    pub base_url: Option<String>,
    /// `${NAME}` of the variable holding the API key. Defaults per provider.
    #[serde(default)]
    pub api_key: Option<String>,
    /// AWS region, for Bedrock. Defaults to the AWS configuration.
    #[serde(default)]
    pub region: Option<String>,
    /// Azure API version. Defaults to rig's current one.
    #[serde(default)]
    pub api_version: Option<String>,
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
    /// Settings used on a developer's machine (see `Target`).
    // RUST NOTE: a struct can't contain itself directly (its size would be
    // infinite); `Box` puts the inner copy on the heap behind a pointer.
    #[serde(default)]
    pub local: Option<Box<AgentConfig>>,
    /// Settings used in CI.
    #[serde(default)]
    pub ci: Option<Box<AgentConfig>>,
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
        model: ModelSpec,
        system: Option<String>,
        tools: Vec<MockTool>,
    },
    Http(HttpAgent),
    Command(Vec<String>),
}

impl AgentConfig {
    pub fn has_split(&self) -> bool {
        self.local.is_some() || self.ci.is_some()
    }

    /// These settings for `target`: the chosen block merged with the
    /// settings outside it. A setting may be in one place, not both, so it
    /// is always clear which value wins.
    pub fn for_target(&self, target: Target, role: &str) -> Result<AgentConfig> {
        if !self.has_split() {
            return Ok(self.clone());
        }
        let (Some(local), Some(ci)) = (&self.local, &self.ci) else {
            bail!("{role}: a local/ci split needs both a `local` and a `ci` block");
        };
        let block = match target {
            Target::Local => local,
            Target::Ci => ci,
        };
        if block.has_split() {
            bail!("{role}.{target} cannot contain another local/ci split");
        }
        let mut out = AgentConfig {
            local: None,
            ci: None,
            ..self.clone()
        };
        // RUST NOTE: a small macro repeats the same code for each field name;
        // `stringify!` turns the field name into text for the error.
        macro_rules! merge {
            ($($field:ident),*) => {$(
                if let Some(v) = &block.$field {
                    if out.$field.is_some() {
                        bail!("{role}: `{}` is set both outside and inside the `{target}` block", stringify!($field));
                    }
                    out.$field = Some(v.clone());
                }
            )*};
        }
        merge!(
            model,
            provider,
            base_url,
            api_key,
            region,
            api_version,
            system,
            http,
            command
        );
        if !block.tools.is_empty() {
            if !out.tools.is_empty() {
                bail!("{role}: `tools` is set both outside and inside the `{target}` block");
            }
            out.tools = block.tools.clone();
        }
        Ok(out)
    }

    /// The validated agent under test.
    pub fn kind(&self) -> Result<AgentKind> {
        self.kind_for("agent")
    }

    /// The validated judge: like an agent, but EvalForge writes its prompt
    /// and it gets no tools.
    pub fn judge_kind(&self) -> Result<AgentKind> {
        if self.system.is_some() || !self.tools.is_empty() {
            bail!("judge takes no `system` or `tools`; EvalForge writes the judge's instructions");
        }
        self.kind_for("judge")
    }

    fn kind_for(&self, role: &str) -> Result<AgentKind> {
        // RUST NOTE: matching on a tuple of references checks every combination
        // at once; `_` matches anything.
        match (&self.model, &self.http, &self.command) {
            (Some(model), None, None) => {
                let mut names = HashSet::new();
                for t in &self.tools {
                    if !names.insert(t.name.as_str()) {
                        bail!("{role}.tools has two tools named '{}'", t.name);
                    }
                }
                let spec = ModelSpec {
                    provider: self.provider.unwrap_or_default(),
                    name: model.clone(),
                    base_url: self.base_url.clone(),
                    api_key: self.api_key.clone(),
                    region: self.region.clone(),
                    api_version: self.api_version.clone(),
                };
                spec.validate(role)?;
                Ok(AgentKind::Model {
                    model: spec,
                    system: self.system.clone(),
                    tools: self.tools.clone(),
                })
            }
            (None, Some(http), None) => {
                self.model_only(role, "http")?;
                for (field, pointer) in [
                    ("output_pointer", Some(&http.output_pointer)),
                    ("tool_calls_pointer", http.tool_calls_pointer.as_ref()),
                ] {
                    if let Some(p) = pointer
                        && !p.is_empty()
                        && !p.starts_with('/')
                    {
                        bail!("{role}.http.{field} must start with '/', got '{p}'");
                    }
                }
                Ok(AgentKind::Http(http.clone()))
            }
            (None, None, Some(cmd)) => {
                self.model_only(role, "command")?;
                if cmd.is_empty() {
                    bail!("{role}.command is empty; give the program and its arguments as a list");
                }
                Ok(AgentKind::Command(cmd.clone()))
            }
            (None, None, None) => bail!("{role} needs one of `model`, `http` or `command`"),
            _ => bail!("{role} must set only one of `model`, `http` or `command`"),
        }
    }

    /// `system`, `tools` and the model settings configure a model; other
    /// agents have their own.
    fn model_only(&self, role: &str, kind: &str) -> Result<()> {
        if self.system.is_some() {
            bail!(
                "{role}.system only applies to `model` agents; a {kind} agent has its own prompt"
            );
        }
        if !self.tools.is_empty() {
            bail!("{role}.tools only applies to `model` agents; a {kind} agent has its own tools");
        }
        let model_settings = [
            ("provider", self.provider.is_some()),
            ("base_url", self.base_url.is_some()),
            ("api_key", self.api_key.is_some()),
            ("region", self.region.is_some()),
            ("api_version", self.api_version.is_some()),
        ];
        if let Some((field, _)) = model_settings.iter().find(|(_, set)| *set) {
            bail!(
                "{role}.{field} only applies with `model`; a {kind} agent is reached its own way"
            );
        }
        Ok(())
    }
}

impl AgentKind {
    /// Short label for output and reports.
    pub fn label(&self) -> String {
        match self {
            AgentKind::Model { model, .. } => model.label(),
            AgentKind::Http(h) => h.url.clone(),
            AgentKind::Command(c) => c.join(" "),
        }
    }
}
