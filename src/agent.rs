//! The agent under test: a model, an HTTP endpoint, or a program.
//! A `Session` holds one scenario's conversation; each `send` is one user
//! message in, one `Turn` (tool calls and answer) out.

use std::collections::BTreeMap;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use rig_core::{
    DynModel,
    completion::{
        CompletionRequest, Message, ToolDefinition,
        message::{ToolCall, ToolName, ToolResultContent},
    },
    operation::Completion,
};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::history::{ToolCallRecord, Turn};
use crate::suite::{AgentKind, HttpAgent, MockTool, result_text};

/// A model that keeps calling tools without ever answering is stuck; stop it.
const MAX_TOOL_ROUNDS: usize = 8;

/// A ready-to-call agent. Built once per run and shared by all scenarios.
pub enum Agent {
    Model {
        model: DynModel<Completion>,
        system: Option<String>,
        tools: Vec<MockTool>,
        /// The same tools in the form rig sends to the model, built once.
        definitions: Vec<ToolDefinition>,
    },
    Http {
        client: reqwest::Client,
        config: HttpAgent,
    },
    Command(Vec<String>),
}

impl Agent {
    // RUST NOTE: the closure parameter lets the caller decide how to build a
    // model (Ollama today, other providers later) without this module knowing.
    pub fn new(
        kind: AgentKind,
        make_model: impl Fn(&str) -> DynModel<Completion>,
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
                    model: make_model(&model),
                    system,
                    tools,
                    definitions,
                }
            }
            AgentKind::Http(config) => Agent::Http {
                client: http_client(&config, |name| std::env::var(name).ok())?,
                config,
            },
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
            } => {
                let mock = |name: &str| {
                    self.tool_results
                        .get(name)
                        .or_else(|| tools.iter().find(|t| t.name == name).map(|t| &t.returns))
                        .map(result_text)
                };
                ask_model(
                    model,
                    system.as_deref(),
                    definitions,
                    &mut self.messages,
                    mock,
                    input,
                )
                .await?
            }
            Agent::Http { client, config } => ask_http(client, config, &self.turns, input).await?,
            Agent::Command(argv) => (ask_command(argv, &self.turns, input).await?, Vec::new()),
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

/// Ask the model, answering its tool calls with mock results until it replies
/// in text. `messages` is the conversation so far and is extended in place.
async fn ask_model(
    model: &DynModel<Completion>,
    system: Option<&str>,
    definitions: &[ToolDefinition],
    messages: &mut Vec<Message>,
    mock: impl Fn(&str) -> Option<String>,
    input: &str,
) -> Result<(String, Vec<ToolCallRecord>)> {
    messages.push(Message::user(input));
    let mut records = Vec::new();
    for _ in 0..MAX_TOOL_ROUNDS {
        // rig takes the last message as the prompt and the rest as history.
        let (prompt, earlier) = messages.split_last().context("empty conversation")?;
        let mut request = CompletionRequest::new(prompt.clone())
            .messages(earlier.iter().cloned())
            .temperature(0.7)
            .max_tokens(1024);
        // RUST NOTE: `if let Some(x) = ...` runs the block only when there is a value.
        if let Some(system) = system {
            request = request.preamble(system);
        }
        if !definitions.is_empty() {
            request = request.tools(definitions.iter().cloned());
        }
        let response = model
            .call(request)
            .await
            .context("agent call failed — is Ollama running? (`brew services start ollama`)")?;

        let calls: Vec<ToolCall> = response.tool_calls().cloned().collect();
        if let Some(reply) = response.message() {
            messages.push(reply);
        }
        if calls.is_empty() {
            return Ok((response.text(), records));
        }
        let mut results = Vec::new();
        for call in &calls {
            let name = call.function.name.as_str();
            // A model may invent a tool name; tell it so, as a real runtime would.
            let result = mock(name)
                .unwrap_or_else(|| json!({ "error": format!("unknown tool {name}") }).to_string());
            results.push(call.result(vec![ToolResultContent::text(result.clone())]));
            records.push(ToolCallRecord {
                name: name.to_string(),
                arguments: Value::Object(call.function.arguments.clone()),
                result: Some(result),
            });
        }
        messages.push(Message::tool_results(results));
    }
    bail!("agent was still calling tools after {MAX_TOOL_ROUNDS} rounds without answering")
}

/// Build the HTTP client with the configured headers, env vars expanded.
/// Done once, at startup, so a missing variable fails the run immediately.
fn http_client(
    config: &HttpAgent,
    env: impl Fn(&str) -> Option<String>,
) -> Result<reqwest::Client> {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
    let mut headers = HeaderMap::new();
    for (name, raw) in &config.headers {
        let value = crate::suite::expand_env(raw, &env)?;
        let name = HeaderName::from_bytes(name.as_bytes())
            .with_context(|| format!("invalid header name '{name}'"))?;
        // The error deliberately omits the value: it may hold a secret.
        let mut value = HeaderValue::from_str(&value)
            .map_err(|_| anyhow!("header '{name}' has an invalid value (not shown)"))?;
        // Keeps the value out of reqwest's own debug output.
        value.set_sensitive(true);
        headers.insert(name, value);
    }
    reqwest::Client::builder()
        .default_headers(headers)
        .build()
        .context("cannot build HTTP client")
}

async fn ask_http(
    client: &reqwest::Client,
    config: &HttpAgent,
    history: &[Turn],
    input: &str,
) -> Result<(String, Vec<ToolCallRecord>)> {
    let mut body = serde_json::Map::new();
    body.insert(config.input_field.clone(), json!(input));
    if !history.is_empty() {
        body.insert(config.history_field.clone(), history_json(history));
    }
    let response = client
        .post(&config.url)
        .json(&body)
        .send()
        .await
        .with_context(|| format!("cannot reach agent at {}", config.url))?;
    let status = response.status();
    let text = response
        .text()
        .await
        .context("cannot read agent response")?;
    if !status.is_success() {
        bail!("agent returned HTTP {status}: {}", truncate(&text, 300));
    }
    parse_reply(
        &text,
        &config.output_pointer,
        config.tool_calls_pointer.as_deref(),
    )
}

/// Pull the answer (and tool calls, if configured) out of an HTTP response.
/// An empty `output_pointer` means the whole body is the answer, as plain text.
fn parse_reply(
    body: &str,
    output_pointer: &str,
    tool_calls_pointer: Option<&str>,
) -> Result<(String, Vec<ToolCallRecord>)> {
    if output_pointer.is_empty() && tool_calls_pointer.is_none() {
        return Ok((body.to_string(), Vec::new()));
    }
    let json: Value = serde_json::from_str(body)
        .with_context(|| format!("agent response is not JSON: {}", truncate(body, 300)))?;
    let answer = if output_pointer.is_empty() {
        body.to_string()
    } else {
        // RUST NOTE: `.ok_or_else` turns an Option into a Result, building the
        // error only if it's needed.
        let value = json.pointer(output_pointer).ok_or_else(|| {
            anyhow!(
                "agent response has nothing at {output_pointer}: {}",
                truncate(body, 300)
            )
        })?;
        result_text(value)
    };
    let calls = match tool_calls_pointer {
        Some(p) => tool_calls_from(&json, p)?,
        None => Vec::new(),
    };
    Ok((answer, calls))
}

/// Read tool calls from a JSON list. Accepts `{name, arguments, result}`
/// (also `args`, `output`) and the OpenAI shape `{function: {name, arguments}}`,
/// where `arguments` may be a JSON string. Nothing at the pointer means no calls.
fn tool_calls_from(json: &Value, pointer: &str) -> Result<Vec<ToolCallRecord>> {
    let Some(list) = json.pointer(pointer) else {
        return Ok(Vec::new());
    };
    let Some(items) = list.as_array() else {
        bail!("agent response has {list} at {pointer}, expected a list of tool calls");
    };
    // RUST NOTE: `find_map` returns the first Some produced by the closure.
    let field = |item: &Value, paths: &[&str]| paths.iter().find_map(|p| item.pointer(p)).cloned();
    items
        .iter()
        .map(|item| {
            let name = field(item, &["/name", "/function/name"])
                .and_then(|v| v.as_str().map(String::from))
                .ok_or_else(|| anyhow!("tool call without a name at {pointer}: {item}"))?;
            let arguments = match field(item, &["/arguments", "/args", "/function/arguments"]) {
                // Many APIs send arguments as a JSON-encoded string.
                Some(Value::String(s)) => serde_json::from_str(&s).unwrap_or(Value::String(s)),
                Some(v) => v,
                None => json!({}),
            };
            let result = field(item, &["/result", "/output"]).map(|v| result_text(&v));
            Ok(ToolCallRecord {
                name,
                arguments,
                result,
            })
        })
        .collect()
}

/// Run the program once per user message. Earlier turns are passed in the
/// EVALFORGE_HISTORY environment variable as JSON (`[]` on the first turn).
async fn ask_command(argv: &[String], history: &[Turn], input: &str) -> Result<String> {
    // RUST NOTE: slice patterns split a slice into its first item and the rest.
    let [program, args @ ..] = argv else {
        bail!("agent command is empty");
    };
    let mut child = tokio::process::Command::new(program)
        .args(args)
        .env("EVALFORGE_HISTORY", history_json(history).to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // If we time out and drop the future, don't leave the program running.
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start agent command `{}`", argv.join(" ")))?;

    // RUST NOTE: `take()` moves the stdin handle out of the child, so we own it
    // and can close it to signal end of input.
    let mut stdin = child.stdin.take().context("agent stdin unavailable")?;
    let write = async move {
        // RUST NOTE: an `async move` block is a future that owns `stdin`;
        // when it finishes, `stdin` is dropped, which closes the pipe.
        match stdin.write_all(input.as_bytes()).await {
            // A program may exit without reading its input. That's its
            // business: report its exit status below, not a "broken pipe".
            Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => Err(e),
            _ => Ok(()),
        }
    };
    // Write and read at the same time. Doing them one after the other can
    // deadlock on large messages: we block writing stdin while the program
    // blocks writing stdout that nobody is reading yet.
    // RUST NOTE: `tokio::join!` polls both futures concurrently and waits for both.
    let (written, output) = tokio::join!(write, child.wait_with_output());
    let output = output.context("agent command failed")?;
    written.context("cannot write to agent stdin")?;
    if !output.status.success() {
        bail!(
            "agent command exited with {}: {}",
            output.status,
            truncate(String::from_utf8_lossy(&output.stderr).trim(), 300)
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Shorten long text for error messages, on a character boundary.
fn truncate(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Agent {
        /// One-message session, for tests.
        async fn ask(&self, input: &str, timeout: Duration) -> Result<String> {
            let none = BTreeMap::new();
            Ok(self.session(&none).send(input, timeout).await?.answer)
        }
    }

    fn extract_answer(body: &str, pointer: &str) -> Result<String> {
        Ok(parse_reply(body, pointer, None)?.0)
    }

    #[test]
    fn reads_tool_calls_in_both_shapes() {
        let body = r#"{"output": "done", "calls": [
            {"name": "lookup_order", "arguments": {"order_id": "A1"}, "result": "delivered"},
            {"function": {"name": "escalate", "arguments": "{\"reason\": \"angry\"}"}}
        ]}"#;
        let (answer, calls) = parse_reply(body, "/output", Some("/calls")).unwrap();
        assert_eq!(answer, "done");
        assert_eq!(calls[0].signature(), r#"lookup_order({"order_id":"A1"})"#);
        assert_eq!(calls[0].result.as_deref(), Some("delivered"));
        assert_eq!(
            calls[1].arguments["reason"], "angry",
            "string arguments are decoded"
        );
        assert!(calls[1].result.is_none());

        // Missing list = no calls; wrong type or nameless call = error.
        assert!(
            parse_reply(r#"{"output":"x"}"#, "/output", Some("/calls"))
                .unwrap()
                .1
                .is_empty()
        );
        assert!(parse_reply(r#"{"output":"x","calls":3}"#, "/output", Some("/calls")).is_err());
        assert!(parse_reply(r#"{"output":"x","calls":[{}]}"#, "/output", Some("/calls")).is_err());
    }

    #[tokio::test]
    async fn command_agent_gets_history() {
        // Echoes the history it was given, so the second turn proves the first was passed.
        let agent = Agent::Command(vec![
            "sh".into(),
            "-c".into(),
            "cat >/dev/null; printf %s \"$EVALFORGE_HISTORY\"".into(),
        ]);
        let none = BTreeMap::new();
        let mut session = agent.session(&none);
        let first = session.send("hi", Duration::from_secs(5)).await.unwrap();
        assert_eq!(first.answer, "[]");
        let second = session.send("again", Duration::from_secs(5)).await.unwrap();
        let history: Value = serde_json::from_str(&second.answer).unwrap();
        assert_eq!(
            history,
            json!([{"role": "user", "content": "hi"}, {"role": "assistant", "content": "[]"}])
        );
    }

    #[test]
    fn extracts_answer_by_pointer() {
        let body = r#"{"choices":[{"message":{"content":"hello"}}]}"#;
        assert_eq!(
            extract_answer(body, "/choices/0/message/content").unwrap(),
            "hello"
        );
        assert_eq!(
            extract_answer(r#"{"output": 42}"#, "/output").unwrap(),
            "42"
        );
        assert_eq!(extract_answer("plain text", "").unwrap(), "plain text");
        assert!(extract_answer(r#"{"output":"x"}"#, "/answer").is_err());
        assert!(extract_answer("not json", "/output").is_err());
    }

    #[test]
    fn truncates_on_char_boundary() {
        assert_eq!(truncate("₹₹₹₹", 2), "₹₹…");
        assert_eq!(truncate("ok", 5), "ok");
    }

    #[tokio::test]
    async fn command_agent_round_trip() {
        // `tr` uppercases stdin: proves input goes in and output comes back.
        let agent = Agent::Command(vec!["tr".into(), "a-z".into(), "A-Z".into()]);
        let answer = agent.ask("hello", Duration::from_secs(5)).await.unwrap();
        assert_eq!(answer, "HELLO");
    }

    #[tokio::test]
    async fn command_agent_reports_failure_and_timeout() {
        let fails = Agent::Command(vec![
            "sh".into(),
            "-c".into(),
            "echo boom >&2; exit 3".into(),
        ]);
        let err = format!(
            "{:#}",
            fails.ask("x", Duration::from_secs(5)).await.unwrap_err()
        );
        assert!(err.contains("boom"), "{err}");

        // Exits without reading stdin; a large message makes the write hit the
        // closed pipe reliably. The exit status must win over "broken pipe".
        let big = "x".repeat(1 << 20);
        let ignores_input = Agent::Command(vec!["sh".into(), "-c".into(), "exit 4".into()]);
        let err = format!(
            "{:#}",
            ignores_input
                .ask(&big, Duration::from_secs(5))
                .await
                .unwrap_err()
        );
        assert!(
            err.contains("exited with") && !err.contains("pipe"),
            "{err}"
        );

        // A large message echoed back: would deadlock with write-then-read.
        let cat = Agent::Command(vec!["cat".into()]);
        assert_eq!(
            cat.ask(&big, Duration::from_secs(5)).await.unwrap().len(),
            big.len()
        );

        let slow = Agent::Command(vec!["sleep".into(), "5".into()]);
        let err = format!(
            "{:#}",
            slow.ask("x", Duration::from_millis(200)).await.unwrap_err()
        );
        assert!(err.contains("did not answer"), "{err}");
    }

    #[tokio::test]
    async fn http_agent_round_trip() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        // A one-shot fake HTTP server on a random local port.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/chat", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let body = r#"{"reply":{"text":"pong"}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
                body.len()
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            request
        });

        let config = HttpAgent {
            url,
            input_field: "message".into(),
            output_pointer: "/reply/text".into(),
            history_field: "history".into(),
            tool_calls_pointer: None,
            headers: [("Authorization".to_string(), "Bearer ${TOKEN}".to_string())].into(),
        };
        let env = |name: &str| (name == "TOKEN").then(|| "t0k".to_string());
        let agent = Agent::Http {
            client: http_client(&config, env).unwrap(),
            config,
        };
        let answer = agent.ask("ping", Duration::from_secs(5)).await.unwrap();
        assert_eq!(answer, "pong");
        let request = server.await.unwrap().to_lowercase();
        assert!(request.contains(r#"{"message":"ping"}"#), "{request}");
        assert!(request.contains("authorization: bearer t0k"), "{request}");
    }

    #[test]
    fn missing_header_env_var_fails_fast() {
        let config = HttpAgent {
            url: "http://x".into(),
            input_field: "input".into(),
            output_pointer: "/output".into(),
            history_field: "history".into(),
            tool_calls_pointer: None,
            headers: [("Authorization".to_string(), "Bearer ${NOPE}".to_string())].into(),
        };
        let err = http_client(&config, |_| None).unwrap_err().to_string();
        assert!(err.contains("NOPE"), "{err}");
    }
}
