//! The agent under test: a model, an HTTP endpoint, or a program.
//! Each takes one user message and returns one answer string.

use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use rig_core::{DynModel, completion::CompletionRequest, operation::Completion};
use tokio::io::AsyncWriteExt;

use crate::suite::{AgentKind, HttpAgent};

/// A ready-to-call agent. Built once per run and shared by all scenarios.
pub enum Agent {
    Model {
        model: DynModel<Completion>,
        system: Option<String>,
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
            AgentKind::Model { model, system } => Agent::Model {
                model: make_model(&model),
                system,
            },
            AgentKind::Http(config) => Agent::Http {
                client: http_client(&config, |name| std::env::var(name).ok())?,
                config,
            },
            AgentKind::Command(argv) => Agent::Command(argv),
        })
    }

    /// Send one user message to the agent and return its reply.
    pub async fn ask(&self, input: &str, timeout: Duration) -> Result<String> {
        // RUST NOTE: `tokio::time::timeout` races the call against a timer. It
        // returns Err(Elapsed) if the timer wins, so we get two layers of Result:
        // the outer `?` handles the timeout, the inner one the call's own error.
        tokio::time::timeout(timeout, self.ask_inner(input))
            .await
            .with_context(|| format!("agent did not answer within {}s", timeout.as_secs()))?
    }

    async fn ask_inner(&self, input: &str) -> Result<String> {
        match self {
            Agent::Model { model, system } => ask_model(model, system.as_deref(), input).await,
            Agent::Http { client, config } => ask_http(client, config, input).await,
            Agent::Command(argv) => ask_command(argv, input).await,
        }
    }
}

async fn ask_model(
    model: &DynModel<Completion>,
    system: Option<&str>,
    input: &str,
) -> Result<String> {
    let mut request = CompletionRequest::new(input)
        .temperature(0.7)
        .max_tokens(1024);
    // RUST NOTE: `if let Some(x) = ...` runs the block only when there is a value.
    if let Some(system) = system {
        request = request.preamble(system);
    }
    let response = model
        .call(request)
        .await
        .context("agent call failed — is Ollama running? (`brew services start ollama`)")?;
    Ok(response.text())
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

async fn ask_http(client: &reqwest::Client, config: &HttpAgent, input: &str) -> Result<String> {
    // RUST NOTE: `serde_json::json!` builds a JSON value with Rust expressions inside.
    let mut body = serde_json::Map::new();
    body.insert(config.input_field.clone(), serde_json::json!(input));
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
    extract_answer(&text, &config.output_pointer)
}

/// Pull the answer out of a JSON response with a JSON Pointer ("/output").
/// An empty pointer means the whole body is the answer, as plain text.
fn extract_answer(body: &str, pointer: &str) -> Result<String> {
    if pointer.is_empty() {
        return Ok(body.to_string());
    }
    let json: serde_json::Value = serde_json::from_str(body)
        .with_context(|| format!("agent response is not JSON: {}", truncate(body, 300)))?;
    // RUST NOTE: `.ok_or_else` turns an Option into a Result, building the error
    // only if it's needed.
    let value = json.pointer(pointer).ok_or_else(|| {
        anyhow!(
            "agent response has nothing at {pointer}: {}",
            truncate(body, 300)
        )
    })?;
    // A string answer is used as is; anything else (number, object) as JSON text.
    Ok(match value.as_str() {
        Some(s) => s.to_string(),
        None => value.to_string(),
    })
}

async fn ask_command(argv: &[String], input: &str) -> Result<String> {
    // RUST NOTE: slice patterns split a slice into its first item and the rest.
    let [program, args @ ..] = argv else {
        bail!("agent command is empty");
    };
    let mut child = tokio::process::Command::new(program)
        .args(args)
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
            headers: [("Authorization".to_string(), "Bearer ${NOPE}".to_string())].into(),
        };
        let err = http_client(&config, |_| None).unwrap_err().to_string();
        assert!(err.contains("NOPE"), "{err}");
    }
}
