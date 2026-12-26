//! An HTTP agent: POST each user message (plus earlier turns) as JSON and
//! read the answer, and optionally tool calls, back with JSON Pointers.

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use super::{history_json, truncate};
use crate::domain::{ToolCallRecord, Turn};
use crate::suite::{HttpAgent, expand_env, result_text};

/// Build the HTTP client with the configured headers, env vars expanded.
/// Done once, at startup, so a missing variable fails the run immediately.
pub(super) fn client(
    config: &HttpAgent,
    env: impl Fn(&str) -> Option<String>,
) -> Result<reqwest::Client> {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
    let mut headers = HeaderMap::new();
    for (name, raw) in &config.headers {
        let value = expand_env(raw, &env).with_context(|| format!("in header '{name}'"))?;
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

pub(super) async fn ask(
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::agent::Agent;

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
            client: client(&config, env).unwrap(),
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
        let err = format!("{:#}", client(&config, |_| None).unwrap_err());
        assert!(err.contains("NOPE"), "{err}");
    }
}
