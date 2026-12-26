//! The agent under test: a model, an HTTP endpoint, or a program.
//! A `Session` holds one scenario's conversation; each `send` is one user
//! message in, one `Turn` (tool calls and answer) out.

mod command;
mod http;
mod model;

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use rig_core::{
    DynModel,
    completion::{Message, ToolDefinition, message::ToolName},
    operation::Completion,
};
use serde_json::{Value, json};

use crate::domain::Turn;
use crate::suite::{AgentKind, HttpAgent, MockTool, ModelSpec, expand_env, result_text};

/// A ready-to-call agent. Built once per run and shared by all scenarios.
pub enum Agent {
    Model {
        model: DynModel<Completion>,
        system: Option<String>,
        tools: Vec<MockTool>,
        /// The same tools in the form rig sends to the model, built once.
        definitions: Vec<ToolDefinition>,
        /// Prefix for a failed call's error, naming the model and a likely fix.
        failure: String,
    },
    Http {
        client: reqwest::Client,
        config: HttpAgent,
    },
    Command(Vec<String>),
}

impl Agent {
    // RUST NOTE: the closure parameter lets the caller decide how to build a
    // model (see the `provider` module) without this module knowing providers.
    // `failure_hint` likewise comes from the caller.
    pub fn new(
        kind: AgentKind,
        make_model: impl Fn(&ModelSpec) -> Result<DynModel<Completion>>,
        failure_hint: impl Fn(&ModelSpec) -> String,
    ) -> Result<Agent> {
        Ok(match kind {
            AgentKind::Model {
                model,
                system,
                tools,
            } => {
                // RUST NOTE: collecting an iterator of Results into
                // Result<Vec<_>> stops at the first error.
                let definitions = tools
                    .iter()
                    .map(|t| {
                        let name = ToolName::new(t.name.clone())
                            .map_err(|_| anyhow!("a tool in agent.tools has an empty name"))?;
                        Ok(ToolDefinition::new(
                            name,
                            &t.description,
                            t.parameters.clone(),
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                Agent::Model {
                    failure: format!("call to {} failed{}", model.label(), failure_hint(&model)),
                    model: make_model(&model)?,
                    system,
                    tools,
                    definitions,
                }
            }
            AgentKind::Http(mut config) => {
                let env = |name: &str| std::env::var(name).ok();
                // `${NAME}` in the URL lets CI point at a staging endpoint.
                config.url = expand_env(&config.url, &env).context("in http.url")?;
                Agent::Http {
                    client: http::client(&config, env)?,
                    config,
                }
            }
            AgentKind::Command(argv) => Agent::Command(argv),
        })
    }

    /// Start a fresh conversation. `tool_results` overrides mock tool results
    /// for this scenario only.
    // RUST NOTE: the lifetime `'a` ties the session to the agent and the
    // overrides it borrows: the compiler won't let it outlive either.
    pub fn session<'a>(&'a self, tool_results: &'a BTreeMap<String, Value>) -> Session<'a> {
        Session {
            agent: self,
            tool_results,
            turns: Vec::new(),
            messages: Vec::new(),
        }
    }
}

pub struct Session<'a> {
    agent: &'a Agent,
    tool_results: &'a BTreeMap<String, Value>,
    /// Completed turns: the history sent to HTTP and command agents.
    turns: Vec<Turn>,
    /// A model agent's full conversation as rig messages, including tool
    /// calls and results, so later turns can use what tools returned.
    messages: Vec<Message>,
}

impl Session<'_> {
    /// Send one user message and return the agent's turn.
    pub async fn send(&mut self, input: &str, timeout: Duration) -> Result<Turn> {
        // RUST NOTE: `tokio::time::timeout` races the call against a timer. It
        // returns Err(Elapsed) if the timer wins, so we get two layers of Result:
        // the outer `?` handles the timeout, the inner one the call's own error.
        let turn = tokio::time::timeout(timeout, self.send_inner(input))
            .await
            .with_context(|| format!("agent did not answer within {}s", timeout.as_secs()))??;
        self.turns.push(turn.clone());
        Ok(turn)
    }

    async fn send_inner(&mut self, input: &str) -> Result<Turn> {
        let (answer, tool_calls) = match self.agent {
            Agent::Model {
                model,
                system,
                tools,
                definitions,
                failure,
            } => {
                let mock = |name: &str| {
                    self.tool_results
                        .get(name)
                        .or_else(|| tools.iter().find(|t| t.name == name).map(|t| &t.returns))
                        .map(result_text)
                };
                model::ask(
                    model,
                    failure,
                    system.as_deref(),
                    definitions,
                    &mut self.messages,
                    mock,
                    input,
                )
                .await?
            }
            Agent::Http { client, config } => http::ask(client, config, &self.turns, input).await?,
            Agent::Command(argv) => (command::ask(argv, &self.turns, input).await?, Vec::new()),
        };
        Ok(Turn {
            user: input.to_string(),
            tool_calls,
            answer,
        })
    }
}

/// Earlier turns as `[{"role": "user", "content": ...}, {"role": "assistant", ...}]`.
fn history_json(turns: &[Turn]) -> Value {
    let messages: Vec<Value> = turns
        .iter()
        .flat_map(|t| {
            [
                json!({ "role": "user", "content": t.user }),
                json!({ "role": "assistant", "content": t.answer }),
            ]
        })
        .collect();
    Value::Array(messages)
}

/// Shorten long text for error messages, on a character boundary.
fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

/// A one-message session, for tests in this module and its submodules.
#[cfg(test)]
impl Agent {
    async fn ask(&self, input: &str, timeout: Duration) -> Result<String> {
        let none = BTreeMap::new();
        Ok(self.session(&none).send(input, timeout).await?.answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_on_char_boundary() {
        assert_eq!(truncate("₹₹₹₹", 2), "₹₹…");
        assert_eq!(truncate("ok", 5), "ok");
    }
}
