//! A model agent: prompt a model (any provider), answer its tool calls from the
//! suite's mock tools, and loop until it replies in text.

use anyhow::{Context, Result, bail};
use rig_core::{
    DynModel,
    completion::{
        CompletionRequest, Message, OnUnsupported, ToolDefinition,
        message::{ToolCall, ToolResultContent},
    },
    operation::Completion,
};
use serde_json::{Value, json};

use crate::domain::ToolCallRecord;

/// A model that keeps calling tools without ever answering is stuck; stop it.
const MAX_TOOL_ROUNDS: usize = 8;

/// Ask the model, answering its tool calls with mock results until it replies
/// in text. `messages` is the conversation so far and is extended in place.
pub(super) async fn ask(
    model: &DynModel<Completion>,
    failure: &str,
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
            .max_tokens(1024)
            // Some hosted models reject a temperature; skip it rather than fail.
            .on_unsupported(OnUnsupported::Ignore);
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
            .with_context(|| failure.to_string())?;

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
                arguments: match &call.function.invalid_arguments {
                    Some(raw) => Value::String(raw.clone()),
                    None => Value::Object(call.function.arguments.clone()),
                },
                result: Some(result),
            });
        }
        messages.push(Message::tool_results(results));
    }
    bail!("agent was still calling tools after {MAX_TOOL_ROUNDS} rounds without answering")
}
